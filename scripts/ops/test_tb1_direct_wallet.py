"""Unsigned direct wallet checks. No live funds or real signing."""
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import time
import unittest
from unittest.mock import Mock, patch

from paid_direct_genesis import CARRIAGE, WIRE_SIZE
from test_tb1_direct_allocation import lane, h
from testnet12_tb1_edge_worker import direct_wallet as w, direct_fees as fees, direct_launch as launch, direct_preflight


class FeeChecks(unittest.TestCase):
    def setUp(self):
        self.native = dict(tb1CarriageVersion=2,tb1CarriageCapacity=dict(version=2,
            compute=dict(join=66834,start=23520),transient=dict(join=224496,start=51240)))
        self.fixed = dict(registrations=[dict(feeCapSompi=n) for n in [1085425]+[835426]*3],
                          cumulativeCapSompi=3591703)
        def grant(n):
            return dict(capSompi=n,availableSompi=n+1)
        self.seats = [dict(join=grant(835425),registration=grant(1 if i else 250000)) for i in range(4)]

    def test_price_once_with_three_unspent_mandates(self):
        for version in (2,3):
            self.native['tb1CarriageVersion']=self.native['tb1CarriageCapacity']['version']=version
            totals = fees.check(self.native,self.fixed,self.seats)
            self.assertEqual(totals['estimatedSpendSompi'],3591700)
            self.assertEqual(totals['payments']['start'],dict(compute=18529,transient=31276,feeSompi=250000))
        self.assertIsNone(fees.check({},{}))

    def test_mandates_and_change_are_individually_required(self):
        for i in range(4):
            bad = deepcopy(self.fixed)
            bad['registrations'][i]['feeCapSompi']-=1
            with self.assertRaises(ValueError):
                fees.check(self.native,bad)
            for field in ('join','registration'):
                for key in ('capSompi','availableSompi'):
                    seats = deepcopy(self.seats)
                    seats[i][field][key]-=1
                    with self.assertRaises(ValueError):
                        fees.check(self.native,self.fixed,seats)
        with self.assertRaises(ValueError):
            fees.check(self.native,dict(self.fixed,cumulativeCapSompi=3591702))

    def test_smaller_reservation_stops_before_any_quote(self):
        for axis in ('compute','transient'):
            for name in ('join','start'):
                native = deepcopy(self.native)
                native['tb1CarriageCapacity'][axis][name]=1
                with self.assertRaises(ValueError):
                    fees.check(native,self.fixed)


class Wallet(unittest.TestCase):
    def setUp(self):
        self.root=Path(self.enterContext(TemporaryDirectory())).resolve()
        nodes=[dict(ports=dict(borsh=p),argv=[f'--rpclisten-borsh=127.0.0.1:{p}']) for p in range(32001,32009)]
        self.cfg=dict(session='dummy',network='devnet-1',clock=dict(mode='wall'),workerBinary=dict(sha256='b'*64),
                      sourceCommit='a'*40,verification=dict(planSha256='c'*64),nodeBinary=dict(sha256='d'*64))
        self.prepared=dict(launch=self.cfg,topology=dict(profile=['devnet-1','manifest','pin'],node=nodes))
        self.book=dict(launchSha256=w.f.pin(self.prepared),session='dummy',identity=dict(genesis=h(10)),
                       lanes=[lane(i) for i in range(4)])
        self.wire=b'MSKPDW12'+bytes(WIRE_SIZE-8)+CARRIAGE.pack(2,10000,1000,50000,0,1,2,3,1,3,10,50,100,50)

    def test_reject_substituted_profile_endpoint_or_seat(self):
        for case in ('endpoint','session','network','seat'):
            prepared,book=deepcopy((self.prepared,self.book))
            if case=='endpoint':
                prepared['topology']['node'][1]['ports']['borsh']+=1
            elif case=='seat':
                book['lanes'][2]['seat']=1
            else:
                prepared['launch'][case]='other'
            book['launchSha256']=w.f.pin(prepared)
            with self.assertRaises(ValueError):
                w.commands(self.root,prepared,book)

    def test_only_exact_wallet_paths_in_native_parser(self):
        paths=['wallet quote-send','wallet send']*12
        data=dict(mode='parse-only-v1',commit=self.cfg['sourceCommit'],paths=paths)
        with patch.object(launch,'executable',return_value='dummy'), patch.object(launch,'pinned',return_value='dummy'), \
             patch.object(w.subprocess,'run') as run:
            run.return_value=SimpleNamespace(stdout=w.canonical(data),stderr=b'',returncode=0)
            review=w.inspect(self.root,self.prepared,self.book)
            self.assertEqual(review['paths'],paths)
            self.assertEqual(run.call_args.args[0],['dummy','--check-argv'])
            args=w.f.json_bytes(run.call_args.kwargs['input'])
            self.assertEqual(sum('--key-stdin' in row for row in args),12)
            paths.reverse()
            run.return_value.stdout=w.canonical(data)
            with self.assertRaises(ValueError):
                w.inspect(self.root,self.prepared,self.book)

    def test_no_key_or_execution_for_changed_owner(self):
        argv, (cwd,owner,_) = list(w.commands(self.root,self.prepared,self.book).items())[1]
        with patch.object(launch,'executable',return_value='dummy'),patch('testnet12_tb1_paired_wallet._execute') as run:
            invoke=w._invoke(self.root,self.prepared,self.book,Mock())
            with self.assertRaises(ValueError):
                invoke(['dummy',*argv],cwd=cwd,key_path=owner.with_name('other.seed'))
            run.assert_not_called()

    def setup_guard(self):
        self.clock=SimpleNamespace(operation=None,lock=SimpleNamespace(closed=False),until=time.monotonic()+20,
                bound=dict(session='dummy',genesis=h(10)),prep=dict(started=1),check=Mock())
        self.pin=w.f.pin(self.book)
        self.inputs=dict(verification=self.root/'ledger',approved_sha256=self.pin,guard=Mock(),clock=self.clock)
        self.native=dict(genesis=h(10))
        self.enterContext(patch.object(launch,'profile',return_value=(None,self.wire)))
        self.enterContext(patch.object(launch,'space'))
        self.enterContext(patch.object(w.time,'time_ns',return_value=10000*10**6))
        self.advance=self.enterContext(patch.object(w.allocation,'advance'))

    def test_verified_handoff_reuses_one_allocation_and_suite(self):
        from tb1_session import create, ready_for_launch
        from tb1_paid_limits import SessionClock
        from testnet12_tb1_edge_worker.direct_fleet import check_preparation
        from paid_direct_genesis import RESERVED_VERSION
        ledger = self.root/'verification.json'
        doc = create(self.cfg['session'],self.cfg['sourceCommit'],self.cfg['nodeBinary']['sha256'])
        doc['profile'] = 'synthetic '+self.cfg['sourceCommit']
        for row in doc['cases']+doc['tb1']:
            row['plan'] = 'synthetic'
        w.retained(ledger,w.canonical(doc))
        self.cfg.update(genesis=h(10), manifestSha256='7'*64,
                        verification=launch.fresh_eight_plan(ledger,self.cfg['sourceCommit']))
        self.book.update(launchSha256=w.f.pin(self.prepared))
        w.retained(self.root/'direct-predecessor-launch.json',w.canonical(self.prepared))
        native=dict(genesis=h(10),tb1CarriageVersion=RESERVED_VERSION)
        spec=dict(selectedSeries=True,sessionSeconds=7200,preparationSeconds=3000)
        approval=w.f.pin(self.book)
        start=time.monotonic()-30
        args=dict(verification=ledger,approved_sha256=approval,first_paid_final=spec,started=start)
        with patch.object(w.allocation,'plan',return_value=self.book), patch.object(launch,'profile',return_value=(None,None)), \
                patch.object(w,'_funding_deadline',return_value=time.time_ns()//1_000_000+50000):
            with self.assertRaisesRegex(ValueError,'budget'):
                w.open_preparation(self.root,native,**dict(args,approved_sha256='9'*64))
            owner=w.open_preparation(self.root,native,**args)
        self.addCleanup(owner.lock.close)
        manifest=dict(self.cfg,firstPaidFinal=spec,directService=dict(candidateIndex=0))
        w.retained(self.root/'direct-allocation.json',w.canonical(self.book))
        w.retained(self.root/'direct-paid-launch.json',w.canonical(manifest))
        digest=w.f.pin(manifest)
        launch._handoff(self.root,owner,manifest,digest,self.book['launchSha256'],approval)
        owner.lock.close()
        self.assertEqual(ledger.read_bytes(),w.canonical(doc))
        bound=self.root/'direct-verification.json'
        report=ready_for_launch(bound,manifest,launch_digest=digest)
        self.assertEqual((len(report['groups']['NOT_RUN']),len(report['tb1']['NOT_RUN'])),(46,6))
        clock=SessionClock(bound,manifest,digest,time.monotonic())
        self.addCleanup(clock.lock.close)
        observer=SimpleNamespace(clock=clock,ledger=bound,digest=digest)
        check_preparation(self.root,observer)
        self.assertLessEqual(clock.until,start+3000.001)
        (self.root/'direct-allocation.json').write_bytes(b'{}')
        with self.assertRaises(ValueError):
            check_preparation(self.root,observer)

    def test_missing_supply_or_expired_calendar_never_touches_wallet(self):
        self.setup_guard()
        self.assertEqual(w.last_proposal(self.wire),50009490)
        with self.assertRaises(ValueError):
            w.fund_predecessor(self.root,self.native,**self.inputs)
        with patch.object(direct_preflight,'require_supply'),patch.object(w.time,'time_ns',return_value=50009490*10**6):
            with self.assertRaisesRegex(ValueError,'expired W12'):
                w.fund_predecessor(self.root,self.native,**self.inputs)
        self.advance.assert_not_called()

    def test_reconcile_all_receipts_without_renewing_clock(self):
        self.setup_guard()
        report=dict(session='dummy',binarySha256='d'*64,tb1=dict(NOT_RUN=list(launch.GROUPS)))
        for obj,name,value in [(direct_preflight,'require_supply',None),(launch,'fresh_eight_plan',self.cfg['verification']),
                               (launch,'audit',report),(w.allocation,'plan',self.book),(w,'inspect',dict(paths=['p']*24)),
                               (w,'_invoke',Mock()),(w.time,'sleep',None)]:
            self.enterContext(patch.object(obj,name,return_value=value))
        def save(name,data):
            w.retained(self.root/name,w.canonical(data))
        save('direct-predecessor-launch.json',self.prepared)
        confirmed=dict(planSha256=self.pin,kind='confirmed',receipts=list(range(12)))
        save('direct-allocation-confirmed.json',confirmed)
        self.advance.side_effect=[w.Pending(),dict(kind='await-selection',planSha256=self.pin),confirmed]
        self.assertEqual(w.fund_predecessor(self.root,self.native,**self.inputs),confirmed)
        self.assertEqual(self.advance.call_count,3)
        self.clock.prep['started']=2
        with self.assertRaises(ValueError):
            w.fund_predecessor(self.root,self.native,**self.inputs)
        self.assertEqual(self.advance.call_count,3)


class Predecessor(unittest.TestCase):
    """Exercise process ownership without spawning nodes or opening wallets."""
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.logs = self.root/'direct-predecessor-run'
        self.local = launch.local
        self.enterContext(patch.object(self.local,'node_stack_prefix',return_value=[]))
        self.enterContext(patch.object(self.local,'free_ports'))
        self.connect = self.enterContext(patch.object(self.local,'connect',return_value=[str(i) for i in range(8)]))
        self.enterContext(patch.object(w.shutil,'disk_usage',return_value=SimpleNamespace(free=40<<30,total=400<<30)))
        nodes = [dict(ports={k:32000+10*i+j for j,k in enumerate(launch.PORTS)}) for i in range(8)]
        self.specs = dict(topology=dict(node=nodes),specs=[dict(argv=['dummy'],environment={},cwd=str(self.root))]*8)
        self.children = [Mock(pid=i+500) for i in range(8)]
        for child in self.children:
            child.poll.return_value = None
            child.wait.return_value = 0
        self.spawn = self.enterContext(patch.object(w.subprocess,'Popen',side_effect=self.children))
        self.fund=Mock(return_value=dict(confirmed=True))

    def run_stage(self):
        return w._run_nodes(self.root,self.specs,dict(genesis=h(10)),Mock(),self.fund)

    def test_stop_all_eight_before_return_and_refuse_repeat(self):
        self.assertEqual(self.run_stage(),dict(confirmed=True))
        self.assertEqual(self.connect.call_args.kwargs['count'],8)
        self.assertEqual(self.connect.call_args.args[0]['ports'][7][2],32072)
        self.assertEqual(w.pay._read(self.logs/'stopped.json')['exits'],[0]*8)
        for child in self.children:
            child.send_signal.assert_called_once_with(w.signal.SIGINT)
            child.wait.assert_called_once()
        with self.assertRaises(FileExistsError):
            self.run_stage()
        self.fund.assert_called_once()
        self.assertEqual(self.spawn.call_count,8)

    def test_replay_never_connects_and_keeps_predecessor_logs(self):
        from testnet12_tb1_edge_worker import direct_bootstrap
        self.logs.mkdir(mode=0o700)
        self.specs['kind']='w10-p2-prefix-v1'
        with patch.object(direct_bootstrap,'wait_replay',return_value='anchor') as replay:
            self.assertEqual(self.run_stage(),'anchor')
            replay.assert_called_once()
        self.connect.assert_not_called()
        self.fund.assert_not_called()
        self.assertEqual(list(self.logs.iterdir()),[])
        self.assertEqual(w.pay._read(self.root/'direct-prefix-run'/'stopped.json')['exits'],[0]*8)

    def test_follow_restricted_to_verified_first_process(self):
        from testnet12_tb1_edge_worker import direct_bootstrap
        self.specs.update(kind='w10-p2-prefix-v1')
        self.specs['specs']=[dict(row,argv=list(row['argv'])) for row in self.specs['specs']]
        self.specs['specs'][1]['argv'].append('--prefix-follow')
        with self.assertRaisesRegex(ValueError,'recipient'):
            self.run_stage()
        self.spawn.assert_not_called()
        self.specs['specs'][1]['argv'].pop()
        self.specs['specs'][0]['argv'].append('--prefix-follow')
        def replay(layout,native,check,callback):
            return callback(check,[],[])
        with patch.object(direct_bootstrap,'wait_replay',side_effect=replay):
            self.run_stage()
        self.assertEqual([c.kwargs['stdin'] for c in self.spawn.call_args_list],
                         [w.subprocess.PIPE]+[w.subprocess.DEVNULL]*7)
        self.assertIs(self.fund.call_args.args[-1],self.children[0].stdin)
        self.connect.assert_not_called()

    def test_start_failure_stops_only_owned_nodes_before_wallet(self):
        self.spawn.side_effect=[*self.children[:3], OSError('launch failed')]
        with self.assertRaisesRegex(OSError,'launch failed'):
            self.run_stage()
        self.assertEqual(w.pay._read(self.logs/'stopped.json')['pids'],[500,501,502])
        self.connect.assert_not_called()
        self.fund.assert_not_called()
        for child in self.children[:3]:
            child.wait.assert_called_once()
        for child in self.children[3:]:
            child.send_signal.assert_not_called()

    def test_stop_during_connection_never_funds(self):
        def stop(*args,**kwargs):
            (self.root/'STOP').touch()
        self.connect.side_effect=stop
        with self.assertRaisesRegex(ValueError,'stopped'):
            self.run_stage()
        self.fund.assert_not_called()
        self.assertEqual(w.pay._read(self.logs/'stopped.json')['exits'],[0]*8)

    def test_unclean_shutdown_blocks_checkpoint(self):
        self.children[5].wait.return_value=1
        with self.assertRaisesRegex(ValueError,'unclean'):
            self.run_stage()
        self.assertTrue(w.pay._read(self.logs/'stopped.json')['issues'])
        for child in self.children:
            child.wait.assert_called_once()

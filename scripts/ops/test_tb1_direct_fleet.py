"""Local read and permission tests only. No real ledger, network or signatures."""
from copy import deepcopy
import json
from pathlib import Path
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch
from tempfile import TemporaryDirectory
import time

from test_tb1_direct_preflight import h, scenario
from testnet12_tb1_edge_worker import direct_fleet as fleet


def position_error(reason, **changes):
    detail = dict(parent=h(301),code='NativeUnavailable',retry='AfterStateChange',message=reason,
                  root=None,claim=None,case_id=None,sources=[reason])
    detail.update(changes)
    return fleet.WsRpcError('getPalwFenceSchedule',dict(message=json.dumps(dict(misakaRpcErrorV1=detail))))


class DirectFleet(TestCase):
    def setUp(self):
        self.nodes = list(range(8))
        self.seats = scenario(60)['registrations']
        self.native = dict(network='devnet-1',genesis=h(400),build=dict(sourceCommit='a'*40),
            consensusParamsId='b'*64,consensusScheduleId='c'*64,manifestSha256='d'*64,
            capacityPolicy=h(404),coinbaseSpendMaturity=5,tb1Generation=dict(rules=dict(activation_daa=1)),
            tb1DirectService=dict(configuration=h(401),assignment=h(402),rulesId=h(405)))
        self.view = dict(self.native,action='status',readOnly=True,signed=False,submitted=False,
            sourceCommit='a'*40,block=h(301),pinnedBlock=h(301),parent=h(300),committedParent=h(300),
            committedRoot=h(302),stateRoot=h(303),committedParentStateRoot=h(303),configuration=h(401),
            assignment=h(402),rulesId=h(405),registrationCut=h(298),virtualDaa=7,daa=6,parentDaa=5,registrations=[None]*4,
            legacyRecoveryUsed=False,historicalOnly=False,start=None)
        self.rows = [dict(self.view,importEpoch=i) for i in self.nodes]
        self.coins = []
        for s in self.seats:
            for key in ('join','registration'):
                p = s[key]
                p['matureDaa'] = 6
                self.coins.append(dict(outpoint=f"{p['transactionId']}:{p['index']}",present=True,
                    isCoinbase=True,amount=100,scriptVersion=0,scriptHex='76c440'+s['payer']+'88a6',
                    blockDaaScore=1))

    def rpc(self,i,method,args=None):
        if method == 'getPalwAcceptanceReads':
            self.assertEqual(args,dict(reserveBlocks=[],outpoints=[p['outpoint'] for p in self.coins]))
            return dict(sink=self.rows[i]['block'],virtualDaa=self.rows[i]['virtualDaa'],
                        available=True,reserveBalances=[],outpoints=deepcopy(self.coins))
        return dict(genesisHash=h(400),consensusParamsId='b'*64,consensusScheduleId='c'*64,
                    p2pId=f'peer-{i}',sink=self.rows[i]['block'],isSynced=True)

    def test_w14_market_needs_eight_matching_selected_listings(self):
        listing = dict(root=h(5),model=h(6),daa=20,elapsedMs=240001,openedMs=1500,settledRounds=2)
        records = [(dict(peer=str(i)),dict(tip=h(7),listing=deepcopy(listing),virtualDaa=21)) for i in self.nodes]
        peers = list(map(str,self.nodes))
        def read():
            return fleet.market_opening(records,peers,dict(minimalGc2Activation=dict(activationDaa=20)),h(6),h(7))
        self.assertEqual(read()['cycle'],2)
        for key,value in [('tip',h(10)),('virtualDaa',22),('listing',dict(listing,root=h(8)))]:
            with patch.dict(records[-1][1],{key:value}),self.assertRaises(fleet.Pending):
                read()
        with patch.dict(records[-1][0],peer='0'),self.assertRaises(ValueError):
            read()
        for _,row in records:
            row['listing']['daa'] = 19
        with self.assertRaises(fleet.Pending):
            read()

    def snapshot(self):
        return fleet.snapshot(lambda i,*args:self.rows[i],self.native,h(301))

    def test_import_epoch_is_local_but_committed_root_is_common(self):
        rows,view = self.snapshot()
        self.assertEqual(view,self.view)
        self.assertEqual(rows,self.rows)
        self.rows[7]['committedRoot'] = h(700)
        with self.assertRaises(ValueError):
            self.snapshot()

    def test_handed_over_receipt_is_not_resident_authority(self):
        for row in self.rows:
            row['historicalOnly'] = True
        with self.assertRaises(ValueError):
            self.snapshot()
        with self.assertRaisesRegex(ValueError,'historical'):
            fleet.direct_setup.action(self.native,self.rows[0])

    def test_no_cross_peer_mixing(self):
        self.assertEqual(fleet.common_tip(self.nodes,self.native,self.rpc)[1],h(301))
        with self.assertRaises(ValueError):
            fleet.common_tip([0]*8,self.native,self.rpc)
        self.rows[6]['block'] = h(299)
        with self.assertRaises(fleet.Pending):
            fleet.common_tip(self.nodes,self.native,self.rpc)
        with self.assertRaises(fleet.Pending):
            fleet.selected_fees(self.nodes,self.view,self.seats,self.rpc)

    def test_reject_unpaid_or_changed_maturity_at_any_seat(self):
        fee = fleet.selected_fees(self.nodes,self.view,self.seats,self.rpc)
        self.assertEqual(fee[3]['registration']['acceptingDaa'],1)
        for changed in (dict(present=False),dict(amount=101),dict(isCoinbase=1),
                        dict(blockDaaScore=2),dict(scriptHex=self.coins[0]['scriptHex'])):
            def rpc(*args):
                result = self.rpc(*args)
                if args[0] == 7:
                    result['outpoints'][7].update(changed)
                return result
            with self.assertRaises(ValueError):
                fleet.selected_fees(self.nodes,self.view,self.seats,rpc)
        self.coins[4]['blockDaaScore'] = 2
        with self.assertRaisesRegex(ValueError,'maturity'):
            fleet.selected_fees(self.nodes,self.view,self.seats,self.rpc)

    def test_four_previews_bind_both_payer_inputs_per_seat(self):
        self.view['seats'] = fleet.selected_fees(self.nodes,self.view,self.seats,self.rpc)
        fixed = dict(startUntilDaa=15,serviceUntilDaa=88,evidenceUntilDaa=100,exposureSompi=100)
        def review(i,*args):
            self.assertNotIn('--approved',args)
            return dict(signed=False,submitted=False,approval=h(500+i),action='register',seat=i,
                genesis=h(400),configuration=h(401),assignment=h(402),registrations=[h(0)]*4,
                pinnedBlock=h(301),committedParent=h(300),candidateDaa=7,startUntilExclusive=15,
                serviceUntilExclusive=88,evidenceUntilExclusive=100,exposureSompi=100,
                joinInput=self.view['seats'][i]['join']['point'],joinFeeCap=50,
                startInput=self.view['seats'][i]['registration']['point'],startFeeCap=50)
        args = Path('/unused'),self.native,self.view,fixed,self.seats
        self.assertEqual(fleet.previews(*args,review),[h(500+i) for i in range(4)])
        with self.assertRaisesRegex(ValueError,'mandate'):
            fleet.previews(*args,lambda i,*a:dict(review(i,*a),startFeeCap=51))
        self.view['registrations'][0] = dict(id=h(100))
        with self.assertRaisesRegex(ValueError,'lost original'):
            fleet.previews(*args,review)

    def test_initial_position_requires_selected_post_state_and_local_epoch(self):
        self.view.update(blue=11)
        self.native.update(tb1CarriageVersion=2,tb1CarriageRulesId=h(411),
                           tb1CarriageCapacity=dict(stage=[100000,260000,16384,134217728,4194304,9437184],
                                                   compute=dict(join=66834,start=23520),
                                                   transient=dict(join=224496,start=51240)))
        q = dict(rules=h(411),configuration=h(401),assignment=h(402),parent=h(301),root=h(412),
                 edge=4,acceptingEdge=5,blue=13,daa=7,starting=False,untilDaa=15,
                 registrations=[h(0)]*4,startPayer=None,envelope=[66834,224496,12,76000,75000,18543])
        q['remaining'] = q['envelope'].copy()
        kind = 'register'
        changed = {}
        def observe(i,name,key):
            self.assertEqual((name,key),('tb1-initial-position-v1',h(301)+'/'+kind))
            row = dict(kind=name,version=1,readOnly=True,found=True,selectedBlock=h(301),
                       selectedDaa='6',selectedBlue='11',nativePostStateRoot=h(412),state=deepcopy(q),
                       importEpoch=str(i),virtualGeneration=str(i+1),genesis=h(400),consensusParamsId='b'*64,
                       consensusScheduleId='c'*64,nativeMinimalActivation=h(420),configuredMinimalActivation=h(420))
            if i==7:
                row.update(changed)
            return row
        def read():
            return fleet.initial_position(SimpleNamespace(observe=observe),self.native,self.rows,self.view,
                                          dict(startUntilDaa=15),self.seats,kind)
        self.assertEqual(read()[0],q)
        changed.update(importEpoch='8')
        with self.assertRaises(fleet.Pending):
            read()
        changed.clear()
        changed.update(state=dict(q,edge=5,acceptingEdge=6))
        with self.assertRaises(ValueError):
            read()
        changed.clear()
        for key,value in [('root',h(303)),('edge',3),('acceptingEdge',True),('daa',15),('blue',11),
                          ('remaining',[66833,*q['remaining'][1:]]),('envelope',[0]*6)]:
            old = q[key]
            q[key] = value
            with self.assertRaises(ValueError):
                read()
            q[key] = old
        kind = 'start'
        self.view['registrations'] = [dict(id=h(800+i)) for i in range(4)]
        q.update(starting=True,registrations=[r['id'] for r in self.view['registrations']])
        q['envelope'][:2]=[23520,51240]
        with self.assertRaises(ValueError):
            read()
        debit = self.seats[0]['registration']
        q.update(startPayer={k:debit[k] for k in ('transactionId','index')})
        self.assertEqual(read()[0],q)

    def test_w12_unsigned_position_wait_requires_exact_native_diagnostic(self):
        reason = 'live SCHEDULE or Court load occupies the W12 initial position'
        for message in (reason, 'another service needs the initial marker',
                        'resident observation selected point or import epoch advanced',
                        'candidate clock changed during resident preview',
                        'virtual UTXO publication changed during resident observation',
                        'operation would block'):
            self.assertTrue(fleet._position_wait(position_error(message),h(301)))
        for change in (dict(code='Corrupt'),dict(retry='AfterRecovery'),dict(parent=h(302)),
                       dict(claim=h(801)),dict(sources=['wrong owner'])):
            self.assertFalse(fleet._position_wait(position_error(reason,**change),h(301)))
        for unknown in (reason+'!', 'unavailable initial payment or unstable registration',
                        'initial payment conflict or unavailable SCHEDULE', 'inactive GC2',
                        'initial capacity requires active Minimal and a healthy selected branch'):
            self.assertFalse(fleet._position_wait(position_error(unknown),h(301)))
        error = position_error(reason)
        self.assertFalse(fleet._position_wait(fleet.WsRpcError('getBlock',error.error),h(301)))
        for bad in (None, reason, {}, {'message':reason},
                    {'message':error.error['message'].replace('"parent":','"parent":null,"parent":')}):
            self.assertFalse(fleet._position_wait(fleet.WsRpcError(error.method,bad),h(301)))

    def test_w12_position_wait_does_not_sign_cache_a_tip_or_hide_peer_failure(self):
        obj = fleet.Fleet.__new__(fleet.Fleet)
        obj.guard = lambda:None
        obj.nodes,obj.native,obj.rpc,obj.seats = self.nodes,self.native,self.rpc,self.seats
        obj.fixed = dict(openDaa=6,startUntilDaa=8)
        obj.last = None
        reads = []
        def observe(i,name,key):
            reads.append((i,name,key))
            if i==7 and fatal:
                raise position_error('invalid TB1 control budget, parent or invoice',code='Corrupt',retry='AfterRecovery')
            raise position_error('live SCHEDULE or Court load occupies the W12 initial position')
        def cli(i,*args):
            self.assertEqual(args[-2:],('--action','status'))
            return self.rows[i]
        cli.observe = observe
        with patch.object(obj,'grants') as grants, patch.object(fleet.direct_setup,'drive') as drive:
            for version in (2,3):
                self.native.update(tb1CarriageVersion=version)
                fatal = False
                for _ in range(2):
                    reads.clear()
                    with self.assertRaises(fleet.Pending):
                        obj.step(cli)
                    self.assertIsNone(obj.last)
                    self.assertEqual(sorted(reads),[(i,'tb1-initial-position-v1',h(301)+'/register') for i in self.nodes])
                fatal = True
                with self.assertRaises(fleet.WsRpcError):
                    obj.step(cli)
            for row in self.rows:
                row['virtualDaa'] = obj.fixed['startUntilDaa']
            reads.clear()
            with self.assertRaisesRegex(ValueError,'expired W12 start'):
                obj.step(cli)
            self.assertFalse(reads)
            grants.assert_not_called()
            drive.assert_not_called()

    def test_w12_position_read_does_not_renew_preparation_deadline(self):
        def rpc(*args):
            raise position_error('another service needs the initial marker')
        cli = fleet.LocalCli([0],['test'],rpc,lambda:None,10,per_edge=True)
        with patch.object(fleet.time,'monotonic',side_effect=[9,10]):
            with self.assertRaisesRegex(ValueError,'expired'):
                cli.observe(0,'tb1-initial-position-v1',h(301)+'/start')

    def test_w12_only_exact_unsigned_previews_retry_a_moving_clock(self):
        node = dict(ports=dict(borsh=9988))
        args = ([node],['test'],None,lambda:None,time.monotonic()+5)
        cli = fleet.LocalCli(*args,per_edge=True)
        old = fleet.LocalCli(*args)
        with patch.object(fleet.subprocess,'run') as run:
            run.return_value.returncode = 1
            for kind in ('register','start'):
                command = ('mining','tb1-direct','--pinned-block',h(301),'--action',kind,'--setup','setup.json')
                for stderr in (b'error: selected tip changed during template review\n',
                               b'error: TB1 candidate changed before fee signature or transmission\n'):
                    run.return_value.stderr = stderr
                    with self.assertRaises(fleet.Pending):
                        cli(0,*command)
                    with self.assertRaises(RuntimeError):
                        old(0,*command)
                    with self.assertRaises(RuntimeError):
                        cli(0,*command,'--approved',h(501),'--output-packet','packet')
                    run.return_value.stderr = stderr+b'invalid grant'
                    with self.assertRaises(RuntimeError):
                        cli(0,*command)

    def test_selected_start_receipt_uses_carrier_and_its_original_child(self):
        self.view['registrations'] = [dict(stable=True,id=h(200+i)) for i in range(4)]
        self.view['start'] = dict(block=h(100),acceptedChild=h(101),selectedRoot=h(102),
            paymentAuthority=h(103),reservations=h(104),transactionId=h(105),registrations=[h(200+i) for i in range(4)])
        result = fleet.receipt(self.view)
        self.assertEqual((result['parent'],result['child'],result['root']),(h(100),h(101),h(102)))
        self.view['registrations'][3]['stable'] = False
        with self.assertRaises(ValueError):
            fleet.receipt(self.view)

    def test_missing_original_transaction_never_recreated(self):
        with TemporaryDirectory() as tmp:
            obj = fleet.Fleet.__new__(fleet.Fleet)
            obj.network = Path(tmp)
            target = obj.network/'node-1/keys/direct-register-transaction.json'
            target.parent.mkdir(parents=True)
            with self.assertRaises(ValueError):
                obj.local_transaction(0,'register',dict(transactionId=h(888)),h(889))
            self.assertFalse(target.exists())

    def test_retry_only_pending_read(self):
        cli = fleet.LocalCli([dict(ports=dict(borsh=9988))],['test'],None,lambda:None,time.monotonic()+5)
        with patch.object(fleet.subprocess,'run') as run:
            run.return_value.returncode = 1
            run.return_value.stderr = b'awaiting the selected child of a pending direct control'
            with self.assertRaises(fleet.Pending):
                cli(0,'mining','tb1-direct','--action','status')
            with self.assertRaises(RuntimeError):
                cli(0,'mining','tb1-direct','--action','register')
            run.return_value.stderr = b'invalid authority'
            with self.assertRaises(RuntimeError):
                cli(0,'mining','tb1-direct','--action','status')

    def test_timeout_never_retries_an_unpublished_signature_or_confirms_a_relay(self):
        from tempfile import TemporaryDirectory
        cli = fleet.LocalCli([dict(ports=dict(borsh=9988))],['test'],None,lambda:None,time.monotonic()+5)
        with patch.object(fleet.subprocess,'run',side_effect=fleet.subprocess.TimeoutExpired('test',1)), TemporaryDirectory() as tmp:
            packet = fleet.Path(tmp)/'result.packet'
            args = ('mining','tb1-direct','--action','register','--approved',h(500),'--output-packet',str(packet))
            with self.assertRaises(fleet.subprocess.TimeoutExpired):
                cli(0,*args)
            packet.touch()
            with self.assertRaises(fleet.Pending):
                cli(0,*args)
            with self.assertRaises(fleet.direct_setup.RelayPending):
                cli(0,'mining','submit-paid-hex64','--packet',str(packet))
            with self.assertRaises(fleet.Pending):
                cli(0,'mining','tb1-direct','--action','status')

    def test_readback_rejects_one_changed_parent_or_capacity_policy(self):
        for key in ('committedParentStateRoot','capacityPolicy','configuration','sourceCommit'):
            with self.subTest(key=key):
                old = self.rows[2][key]
                self.rows[2][key] = h(999)
                with self.assertRaises(ValueError):
                    self.snapshot()
                self.rows[2][key] = old

    def test_w13_stable_registrations_cannot_skip_selected_operator_cut(self):
        from testnet12_tb1_edge_worker import direct_operators
        obj = fleet.Fleet.__new__(fleet.Fleet)
        obj.guard = lambda:None
        obj.last = None
        self.native['tb1CarriageVersion']=6
        obj.nodes,obj.native,obj.rpc = self.nodes,self.native,self.rpc
        obj.fixed = dict(openDaa=3,startUntilDaa=10)
        obj.network,obj.index,obj.plan,obj.seats = Path('.'),0,{},self.seats
        obj.auth = dict(residentSha256='3'*64,serviceSha256='4'*64)
        resident=dict(servicePlanSha256='4'*64,candidateIndex=0,publication={})
        for row in self.rows:
            row['registrations']=[dict(seat=i,id=h(800+i),stable=True) for i in range(4)]
        self.enterContext(patch.object(fleet,'pinned_document',return_value=resident))
        self.enterContext(patch.object(obj,'grants'))
        advance=self.enterContext(patch.object(direct_operators,'advance',side_effect=[False,True]))
        quote=self.enterContext(patch.object(fleet,'initial_position',side_effect=fleet.Pending('quote')))
        cli=lambda i,*_: self.rows[i]
        self.assertFalse(obj.step(cli))
        self.assertTrue(advance.call_args.kwargs['before_start'])
        quote.assert_not_called()
        obj.last=None
        with self.assertRaisesRegex(fleet.Pending,'quote'):
            obj.step(cli)
        self.assertEqual(quote.call_args.args[-1],'start')

    def test_no_step_on_repeated_tip_or_before_activation(self):
        obj = fleet.Fleet.__new__(fleet.Fleet)
        obj.guard = lambda:None
        obj.last = None
        obj.nodes,obj.native,obj.rpc = self.nodes,self.native,self.rpc
        obj.fixed = dict(openDaa=8,startUntilDaa=10)
        calls = []
        def read(i,*args):
            self.assertEqual(args[-1],'status')
            calls.append(i)
            return self.rows[i]
        self.assertFalse(obj.step(read))
        self.assertFalse(obj.step(read))
        self.assertEqual(sorted(calls),self.nodes)


def direct_tx(i):
    return dict(version=0,subnetworkId='4b'+'00'*19,lockTime=0,gas=0,mass=0,
                inputs=[dict(previousOutpoint=dict(transactionId=h(1101),index=i),sequence=0,
                             signatureScript='55',sigOpCount=1)],
                outputs=[dict(value=99,scriptPublicKey='000051')],
                payload=(b'TB1G1R01'+bytes([i])).hex())


class PerEdgeRelay(TestCase):
    def setUp(self):
        from testnet12_selected_carrier import transaction_hash
        self.nodes = list(range(8))
        self.tx = direct_tx(2)
        self.row = dict(input=self.tx['inputs'][0]['previousOutpoint'],
                        transactionId=transaction_hash(self.tx,identifier=True),
                        transactionHash=transaction_hash(self.tx))

    def test_any_pending_copy_prevents_duplicate_dispatch_or_changed_fee_witness(self):
        def rpc(node,method,args):
            self.assertEqual(method,'getMempoolEntries')
            self.assertEqual(args,dict(includeOrphanPool=True,filterTransactionPool=False))
            return dict(mempoolEntries=[dict(transaction=self.tx,is_orphan=True)] if node==7 else [])
        self.assertEqual(fleet.pending_direct(self.nodes,rpc,{2:self.row}),{2})
        self.tx['inputs'][0]['signatureScript']='56'
        with self.assertRaisesRegex(ValueError,'witness'):
            fleet.pending_direct(self.nodes,rpc,{2:self.row})

    def test_relay_requires_all_nodes_and_disjoint_inputs(self):
        for nodes,rows in [(self.nodes[:-1],{2:self.row}),(self.nodes,{2:self.row,3:self.row})]:
            with self.assertRaisesRegex(ValueError,'relay inventory'):
                fleet.pending_direct(nodes,None,rows)

    def test_selected_carrier_checks_full_signature_even_when_id_is_the_same(self):
        ref = dict(block=h(700),acceptedChild=h(701),transactionId=self.row['transactionId'])
        self.tx['verboseData']=dict(transactionId=self.row['transactionId'],hash=self.row['transactionHash'],
                                    blockHash=ref['block'])
        def rpc(node,method,args):
            self.assertEqual((method,args),('getBlock',dict(hash=ref['block'],includeTransactions=True)))
            return dict(block=dict(header=dict(hash=ref['block'],hashMerkleRoot=self.row['transactionHash']),
                                   verboseData=dict(isChainBlock=True),transactions=[self.tx]))
        fleet.selected_direct(self.nodes,rpc,ref,self.row)
        with self.assertRaisesRegex(ValueError,'different signed carrier'):
            fleet.selected_direct(self.nodes,rpc,ref,dict(self.row,transactionHash=h(702)))
        with self.assertRaisesRegex(ValueError,'selected origin'):
            fleet.selected_direct(self.nodes,rpc,dict(ref,acceptedChild=ref['block']),self.row)

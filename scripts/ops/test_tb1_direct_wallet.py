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

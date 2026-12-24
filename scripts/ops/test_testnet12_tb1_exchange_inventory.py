"""No native keys, signatures, network or running node."""
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from testnet12_tb1_exchange_inventory import ExchangeObservation, inventory, name


class ExchangeTests(TestCase):
    def setUp(self):
        self.root=Path(self.enterContext(TemporaryDirectory())).resolve()
        self.round='01'*64
        self.clock=10
        self.records=[]
        self.obs=ExchangeObservation(self.root,lambda path,row:self.records.append(row))
        self.point=dict(sink='tip',blue=9,daa=4)
        self.lane=dict(round=self.round,phases=[None]*5)

    def test_rows_and_crosses_distinct_per_holder(self):
        for h in range(4):
            d=self.root/f'holder-{h}'/f'edge-vss-{self.round}'
            d.mkdir(parents=True)
            (d/name(self.round,b'coeff',h,h,h)).write_bytes(b'x')
            for dealer in range(4):
                if dealer!=h:
                    (d/name(self.round,b'row',dealer,h,dealer)).write_bytes(b'x')
                for peer in range(4):
                    if peer!=h and not (dealer==2 and h<2 and peer==3):
                        (d/name(self.round,b'cross',dealer,h,peer)).write_bytes(b'x')
        r=inventory(self.root,self.round)
        self.assertEqual((r['rows'],r['crosses'],r['completeByDealer']),(12,46,[4,4,2,4]))
        self.assertFalse(r['qualification'] or r['signingAuthorized'])
        (self.root/'holder-4').symlink_to(self.root/'holder-0')
        with self.assertRaisesRegex(ValueError,'redirected'):
            inventory(self.root,self.round)

    def run_observer(self,until=12,ready=False,guard=lambda:None):
        def pause(t):
            self.clock+=t
        self.obs.observe(('tip','assignment',self.lane),self.point,until,clock=lambda:self.clock,
                         sleep=pause,guard=guard,pending=lambda:ready)

    def test_partial_budget_once_only(self):
        self.run_observer()
        self.run_observer(until=99)
        self.lane['phases'][0]=dict(block='end')
        self.run_observer(until=99)
        self.assertEqual(self.clock,12)
        self.assertEqual([r['elapsedMs'] for r in self.records],[2000,0])

    def test_arrival_preempts_wait(self):
        self.run_observer(ready=True)
        self.assertEqual(self.clock,10)

    def test_guard_stops_observation(self):
        with self.assertRaisesRegex(ValueError,'changed'):
            self.run_observer(guard=lambda: (_ for _ in ()).throw(ValueError('changed')))
        self.assertFalse(self.records)

"""Exercise the paired resource handoff using the 09 manifest fixture only."""
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace as NS
import unittest
from unittest.mock import Mock

from test_testnet12_tb1_edge_worker import fixture
import testnet12_tb1_paired_resources as res


class Connection(unittest.TestCase):
    def setUp(self):
        root=Path(self.enterContext(TemporaryDirectory())).resolve()
        a=fixture(root,b'MSKPDV09')
        static=a['static']
        plan=static['plan']
        plan['maximumRequestsTotal']=3
        plan['money']['fundingSplitFeeUpperBound']=49*res.wc.funding.treasury.SPLIT_CAP
        raw=res.rt.w.encode(plan)
        static['candidate']['approvedPlanSha256']=res.rt.digest(raw)
        logs=root/'runtime'
        logs.mkdir(mode=0o700)
        res.save(logs/'approved-paid-plan.json',raw)
        self.queue=root/'claim-worker-launch/producer-requests'
        self.queue.mkdir(mode=0o700,parents=True)
        launch=dict(a['launch_base'],sourceDirectory=str(self.queue))
        directory=self.model=logs/'setup-model'
        directory.mkdir(mode=0o700)
        for stage in res.model_review.g.GROUPS:
            (directory/(stage+'.cli')).mkdir(mode=0o700)
            for path in (directory/(stage+'.cli/dispatch-consumed.json'),directory/(stage+'.dispatch.json')):
                res.save(path,stage.encode())
        auth=NS(started=a['started'],check_setup=lambda:True,approve_pair=Mock(side_effect=self.approval))
        self.approve=auth.approve_pair
        self.grant=root/'mock-grant'
        self.grant.mkdir(mode=0o700)
        self.point=a['point']
        self.report_pin=a['report_pin']
        d=NS(root=root,session=NS(manifest=a['manifest']))
        capture=NS(expected=a['report']['planSha256'],native=static['native'],plan=a['funding_plan'],
                   fleet=NS(peers=[object() for _ in range(8)]))
        prep=NS(bound=True,check=lambda:True,report_pin=self.report_pin,report=a['report'],drive=d,
                capture=capture,rounds=NS(point=self.point),hook=NS(gate=NS(next_stage=None)),model_dir=directory)
        r=self.item=res.Resources.__new__(res.Resources)
        r.started,r.connected=True,False
        r.static,r.raw,r.launch=static,raw,launch
        r.selected_inputs=NS(prep=prep)
        r.watch=NS(root=root,authority=auth,guard=lambda:True)
        r.model_rows=a['model_rows']
        r.plan_pin=capture.expected
        r.inv=NS(plan=plan,public=a['verified_public'])

    def approval(self,*,bridge,owner):
        raw=res.rt.independent_scope(bridge,owner)
        res.save(self.grant/'approval.json',raw)
        return self.grant,res.rt.digest(raw)

    def connect(self):
        return self.item.connection(self.point,self.report_pin)

    def test_40_plus_2(self):
        bridge,owner,folder,pin=self.connect()
        self.assertEqual((len(owner['bindings']),len(owner['panel']),owner['requests']()),(40,2,0))
        self.assertEqual(pin,res.rt.digest(res.rt.independent_scope(bridge,owner)))
        self.assertEqual(folder,self.grant)
        with self.assertRaises(ValueError):
            self.connect()
        self.approve.assert_called_once()

    def test_changed_model_intent(self):
        (self.model/'capital.dispatch.json').write_bytes(b'changed')
        with self.assertRaises(ValueError):
            self.connect()
        self.approve.assert_not_called()

    def test_scope_changes_during_approval(self):
        def changed(**kw):
            token=self.approval(**kw)
            kw['owner']['started']+=1
            return token
        self.approve.side_effect=changed
        with self.assertRaisesRegex(ValueError,'revoked'):
            self.connect()
        with self.assertRaises(ValueError):
            self.connect()
        self.approve.assert_called_once()

    def test_wrong_grant(self):
        self.approve.side_effect=None
        self.approve.return_value=(self.grant,'a'*64)
        res.save(self.grant/'approval.json',b'other')
        with self.assertRaisesRegex(ValueError,'revoked'):
            self.connect()

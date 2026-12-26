"""Private resident admission wiring. Mocked signer, observer and CLI."""
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import Mock, patch
from hashlib import sha256

import testnet12_tb1_edge_opening as opening
from testnet12_tb1_edge_opening import setup, canonical, retained, document


class Opening(TestCase):
    def setUp(self):
        root = self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.row = dict(sink='aa'*64,virtual=155)
        self.ctrl = SimpleNamespace(root=root,check=Mock())
        rules = dict(version=1)
        installed = self.ctrl.after = dict(genesis='ab'*64,tb1Generation=dict(rules=rules))
        cfg = self.ctrl.cfg = dict(profile=['devnet-1','manifest','pin','economics'],
                                   build=dict(directory=str(root),commit='e'*40))
        rows = [dict(bond=i,root=str(root/f'holder-{i}')) for i in range(8)]
        plan = dict(installed=installed,candidates=rows,payer={},successors=6,virtualDaa=155,
                    limits=dict(pending_actions=16,pending_input=10**10,protected_input=1249875000,
                                fleet_actions=128,fleet_input=8*10**10),manifest='manifest',economics='economics')
        retained(root/'funded-plan.json',canonical(plan))
        self.pin = sha256(canonical(plan)).hexdigest()
        (root/'standby').mkdir(mode=0o700)
        retained(root/'standby/accepted-7.json',canonical(dict(child=self.row)))
        retained(root/'generation.json',canonical(rules))
        wire = b'x'*(opening.standby.holders.BOND_START+16*2592)
        retained(root/'paid-genesis-v2.borsh',wire)
        for i in range(8):
            path = root/f'holder-{i}'
            path.mkdir(mode=0o700)
            retained(path/setup.FILES[setup.DUTY],b'duty')
            retained(root/f'duty-proof-{i}.json',canonical(dict(signed=sha256(b'duty').hexdigest())))

        def mock(obj,attr,**kwargs):
            return self.enterContext(patch.object(obj,attr,**kwargs))
        mock(opening.local,'load_session',return_value=(cfg,wire,installed))
        mock(opening.local,'binaries',return_value=cfg['build'])
        mock(opening,'paid_root',return_value=({},set(),None))
        mock(opening.funding,'sponsor_public',return_value=b'x'*2592)
        mock(opening.standby,'final_inventory')
        self.check = mock(opening,'review_change')
        def authority(cli,plan,directory):
            retained(directory/'rules.json',canonical(rules))
            return Mock()
        mock(setup,'Authority',side_effect=authority)
        def review(name,*args):
            entries = {i:{k:str(i)+k for k in (setup.POLICY,setup.CONTINUE)} for i in range(8)}
            docs = {i:{k+'.prepared.json':str(i).encode() for k in (setup.POLICY,setup.CONTINUE)} for i in range(8)}
            for d in docs.values():
                d[setup.FILES['common-fees']] = b'fees'
            return docs,dict(phase=name,authorities=entries,network='devnet-1',genesis=installed['genesis'],
                             successors=6,allSignaturesVerified=name=='verify')
        mock(setup,'review',side_effect=review)
        def approve(stage,authority,seed,request,desc,review,*,kind):
            self.assertTrue(review())
            self.assertEqual(kind,desc['kind'])
            return request+kind.encode()
        self.approve = mock(opening,'approve_once',side_effect=approve)

    def run_opening(self):
        return opening.approve_residents(self.ctrl,self.row,funded_sha256=self.pin,guard=Mock())

    def test_two_stages(self):
        result = self.run_opening()
        self.assertTrue(result['allSignaturesVerified'])
        self.assertEqual(self.approve.call_count,16)
        for kind in (setup.POLICY,setup.CONTINUE):
            for i in range(8):
                receipt = document(self.root/f'{kind}-receipt-{i}.json')
                self.assertEqual(receipt['plan'],self.pin)
                self.assertEqual(receipt['authority'],result['authorities'][i][kind])

    def test_changed_change(self):
        self.check.side_effect = ValueError('spent')
        with self.assertRaisesRegex(ValueError,'spent'):
            self.run_opening()
        self.approve.assert_not_called()

    def test_stop(self):
        retained(self.root/'holder-7'/setup.STOPS[0],b'stop')
        with self.assertRaisesRegex(ValueError,'changed opening'):
            self.run_opening()
        self.approve.assert_not_called()

    def test_wrong_pin(self):
        self.pin = '0'*64
        with self.assertRaisesRegex(ValueError,'different funded'):
            self.run_opening()
        self.approve.assert_not_called()

from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

from test_testnet12_tb1_edge_standby import Standby, fixture
from testnet12_mad2_payments import canonical, retained
from testnet12_tb1_edge_restart import inventory,verify_coins
from testnet12_tb1_edge_source import settings


class Restart(TestCase):
    def test_full_inventory(self):
        fx = Standby()
        fx.setUp()
        self.addCleanup(fx.doCleanups)
        fx.rows[4] = fixture(4,bytes([71])*2592)
        coins = fx.rows[4]['split']['reads'][0]['outpoints'][1:]
        fx.coins.update({c['outpoint']:c for c in coins})
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        raw = canonical(dict(candidates=[dict(v,bond=k) for k,v in fx.rows.items()]))
        retained(root/'funded-plan.json',raw)
        expected = inventory(root,sha256(raw).hexdigest())
        self.assertEqual(len(expected),175)
        peer = fx.ctrl.peers[0]
        self.assertEqual(len(verify_coins(peer,fx.row,expected)),175)
        self.assertEqual(peer.call.call_count,3)
        coins[-1]['amount'] += 1
        with self.assertRaisesRegex(ValueError,'wrong selected split'):
            verify_coins(peer,fx.row,expected)
        with self.assertRaisesRegex(ValueError,'different signed split'):
            inventory(root,'0'*64)

    def test_one_reader(self):
        launch = dict(argv=['--palw-produce'],sourceDirectory='/private/requests')
        with patch('testnet12_tb1_trial_local.launch_settings',side_effect=lambda *_:(['node'],{})):
            for i in range(8):
                args,env = settings(Path('/private'),{},i,1,launch)
                self.assertEqual('--palw-produce' in args,i==0)
                self.assertEqual('MISAKA_MOE3_SOURCE_REQUEST' in env,i==0)
                self.assertIn('--palw-tb1-custody-dir=/private/holder-'+str(i),args)

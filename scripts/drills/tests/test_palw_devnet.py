import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from palw_devnet import peers, PROFILE, read
from palw_devnet_live import funding_candidates
from protected_private_registration_run import apply_fee_outpoints
from rfc12_acceptance_observe import sha256_file


class DevnetTests(unittest.TestCase):
    def test_first_assignment_uses_the_native_pending_and_effective_rows(self):
        from palw_devnet_assignment import assignment_phase
        view = dict(fence=dict(status='active'), assigned=False, sequence=None)
        self.assertEqual(assignment_phase(view, 'model'), 'unassigned')
        allocation = [dict(model='model', amountSompi=1)]
        pending = dict(view, assigned=True, sequence=1, pending=allocation)
        self.assertEqual(assignment_phase(pending, 'model'), 'pending')
        self.assertEqual(assignment_phase(dict(pending, pending=None, effective=allocation), 'model'), 'effective')
        with self.assertRaisesRegex(ValueError, 'existing allocation preserved'):
            assignment_phase(pending, 'other')
        with self.assertRaisesRegex(ValueError, 'fence is inactive'):
            assignment_phase(dict(view, fence=dict(status='dormant')), 'model')


    def test_profile_material_and_seat_ownership(self):
        for name, digest in read(PROFILE / 'model-sha256.json').items():
            if name not in ('model.palwtir', 'tokenizer.json'):
                self.assertEqual(sha256_file(PROFILE / name), digest)
        layout = peers(54000)
        seats = [seat for p in layout for seat in [p['seat'], *p['extraSeats']]]
        self.assertEqual(sorted(seats), list(range(8)))
        self.assertEqual(layout[1]['seat'], 0)
        self.assertEqual(len({p[k] for p in layout for k in ('p2p','grpc','borsh','json')}), 12)
        with self.assertRaises(ValueError):
            peers(65500)

    def test_fee_override_and_persisted_change_belong_to_the_right_seat(self):
        initial = '1' * 128
        change = '2' * 128 + ':0'
        boot = {'seats':[{'bond':{'feeFloatOutpoint':f'{initial}:{i}'}} for i in range(8)]}
        cfg = dict(peers=peers(54000), gateCFeeOutpoints={'3':change})
        apply_fee_outpoints(boot,cfg['gateCFeeOutpoints'])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            state = root / 'peer-0/misaka-testnet-12/palw-panel/drill-extra-seat-0'
            state.mkdir(parents=True)
            successor = '3' * 128 + ':1'
            (state / 'palw-fee-outpoint').write_text(successor+'\n')
            rows = funding_candidates(cfg,boot,root)
            self.assertEqual(rows[3][1],{change,successor})
            self.assertEqual(rows[2][1],{initial+':2'})
        with self.assertRaisesRegex(ValueError,'duplicate'):
            apply_fee_outpoints(boot,{'4':change})

    def test_snapshot_rejects_external_link_and_inventories_internal_target(self):
        from palw_devnet_snapshot import inventory
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / 'home'
            root.mkdir()
            (root / 'store').mkdir()
            (root / 'evidence').symlink_to(root / 'store')
            self.assertEqual(inventory(root, root)['evidence'], dict(link=str(root / 'store')))
            (root / 'outside').symlink_to('../other')
            with self.assertRaisesRegex(ValueError, 'external snapshot symlink'):
                inventory(root, root)

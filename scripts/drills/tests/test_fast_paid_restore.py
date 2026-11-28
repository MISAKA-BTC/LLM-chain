"""Fast launch inventory and measured multi-cycle gates."""
from pathlib import Path
from tempfile import TemporaryDirectory
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from check_pruned_retention_cycles import paid_material_cycles
from collect_paid_launch_evidence import check_fast_collections, check_fast_retirement
from measure_pruned_market_fixture import required_assets
from paid_profiles import PAID_FAST, PAID_V9


class FastPaidRestore(unittest.TestCase):
    def test_current_profile_keeps_funded_collection_and_purpose_lots(self):
        old = required_assets(PAID_V9)
        self.assertEqual(old - required_assets(PAID_FAST), {'legacyMarket', 'gateCLot'})
        self.assertTrue({'modelRetirement', 'courtCollection', 'miningLot', 'registrantLot', 'panelLot',
                         'outstandingReceipt', 'moe3Market', 'positionBalance', 'permanentLp'} == required_assets(PAID_FAST))

    def test_native_collection_must_be_positive_and_restored_with_original_distribution(self):
        row = dict(judgement='a'*128, collectedSompi=101, finderAllocationSompi=49, initialBurnSompi=52)
        cuts = [dict(inventory=dict(courtCollection=1), courtCollections=[row.copy()]) for _ in range(5)]
        self.assertEqual(check_fast_collections(cuts), [row])
        cuts[-1]['courtCollections'][0]['finderAllocationSompi'] = 50
        with self.assertRaisesRegex(ValueError, 'differ'):
            check_fast_collections(cuts)
        for cut in cuts:
            cut['courtCollections'][0]['finderAllocationSompi'] = 50
        with self.assertRaisesRegex(ValueError, '49/51'):
            check_fast_collections(cuts)

    def test_retirement_matches_original_ballot_and_burn(self):
        model, case, opening, close, quorum = [f'{i:0128x}' for i in range(1, 6)]
        native = dict(model=model, caseId=case, terminal=close, quorum=quorum, burnedSompi='100', poolLive=False)
        receipt = dict(model=model, caseId=case, stages=[dict(block=opening, state=dict(opening=opening, terminal=None)),
                                                         dict(block=close, state=native.copy())])
        cuts = [dict(retirements=[native.copy()]) for _ in range(5)]
        self.assertEqual(check_fast_retirement(receipt, cuts), native)
        cuts[1]['retirements'][0]['burnedSompi'] = '99'
        with self.assertRaisesRegex(ValueError, 'restored'):
            check_fast_retirement(receipt, cuts)

    def test_two_windows_require_physical_release_but_no_synthetic_prefix_rows(self):
        genesis, params = 'a'*128, 'b'*64
        ids = [f'{i:036x}' for i in (1, 2)]
        with TemporaryDirectory() as root:
            paths = [Path(root)/name for name in ids]
            for p, name in zip(paths, ids):
                p.write_text(f'PALW storage runtime: peer={name} genesis={genesis} params={params} archival=false storage_cap_bytes=Some(8192)\n')
                with p.open('a') as stream:
                    for daa in (100, 110, 120):
                        stream.write(f'PALW prefix GC: point={daa:0128x} checkpoint={daa:0128x} checkpoint_daa={daa} rows=0 drained=true next_expiry=None\n')
            def event(daa, after):
                with paths[0].open('a') as stream:
                    stream.write(f'GC removed_groups=1 unlinked_allocated_bytes=4096 volume_free_before=60000 volume_free_after={after} virtual_daa={daa}\n')
            def report():
                return paid_material_cycles(paths, genesis, params, ids, 100, 10)
            event(105, 64096)
            event(116, 59999)
            self.assertFalse(report()['passed'])
            event(117, 64096)
            self.assertTrue(report()['passed'])
            self.assertEqual([row['maximumObservedFreeGainBytes'] for row in report()['windows']], [4096, 4096])
            with self.assertRaisesRegex(ValueError, 'outside'):
                paid_material_cycles(paths, 'c'*128, params, ids, 100, 10)

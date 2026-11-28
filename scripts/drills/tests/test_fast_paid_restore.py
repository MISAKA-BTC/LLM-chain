"""Fast launch inventory and measured multi-cycle gates."""
from pathlib import Path
from tempfile import TemporaryDirectory
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from check_pruned_retention_cycles import paid_material_cycles
from collect_paid_launch_evidence import COURT_ACCOUNTING_TEST, check_accounting_fixture, check_fast_collections, check_fast_retirement
from measure_pruned_market_fixture import required_assets
from paid_profiles import PAID_FAST, PAID_V9


class FastPaidRestore(unittest.TestCase):
    def test_ordinary_profile_keeps_native_retirement_and_purpose_lots(self):
        old = required_assets(PAID_V9)
        self.assertEqual(old - required_assets(PAID_FAST), {'legacyMarket', 'gateCLot', 'courtCollection'})
        self.assertTrue({'modelRetirement', 'miningLot', 'registrantLot', 'panelLot',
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

    def test_independent_accounting_requires_actual_debit_and_no_double_collection(self):
        row = dict(judgement='1'*128, claim='2'*128, model='3'*128, fundingBond='bond:0', collectedSompi=101,
                   collateralBefore=200, collateralAfter=99, finderAllocationSompi=49, initialBurnSompi=52, repeatCollectedSompi=0)
        record = dict(test=COURT_ACCOUNTING_TEST, exitCode=0, binarySha256='ab'*32, receipt=row)
        self.assertEqual(check_accounting_fixture(record), record)
        row['repeatCollectedSompi'] = 1
        with self.assertRaisesRegex(ValueError, 'repeat'):
            check_accounting_fixture(record)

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
                    for daa in (100, 110, 120, 121, 131):
                        stream.write(f'PALW prefix GC: point={daa:0128x} checkpoint={daa:0128x} checkpoint_daa={daa} rows=0 drained=true next_expiry=None\n')
            def event(daa, after, peer=0, removed=1):
                with paths[peer].open('a') as stream:
                    stream.write(f'GC removed_groups=1 unlinked_allocated_bytes=4096 volume_free_before=60000 volume_free_after={after} virtual_daa={daa} free_prompt_removed={removed}\n')
            def inventory(daa, peer, pending=0):
                with paths[peer].open('a') as stream:
                    stream.write(f'GC inventory virtual_daa={daa} pending_groups={pending} pending_bytes={pending*4096} free_prompt_removed=0\n')
            def report():
                return paid_material_cycles(paths, genesis, params, ids, 100, 10)
            for peer in range(2):
                event(105, 64096, peer)
                event(110, 64096, peer)
                event(115, 64096, peer)
                inventory(116, peer)
            self.assertFalse(report()['passed'])
            event(125, 64096)
            inventory(125, 0)
            event(126, 59999, 1)
            event(126, 64096, 1, removed=0)
            inventory(126, 1)
            self.assertFalse(report()['passed'])
            event(127, 64096, 1)
            inventory(127, 1, pending=1)
            self.assertFalse(report()['passed'])
            inventory(128, 1)
            self.assertFalse(report()['passed'])
            for peer in range(2):
                inventory(131, peer)
            self.assertTrue(report()['passed'])
            self.assertEqual([row['fromDaa'] for row in report()['windows']], [111, 121])
            self.assertEqual([row['maximumObservedFreeGainBytes'] for row in report()['windows']], [4096, 4096])
            with self.assertRaisesRegex(ValueError, 'outside'):
                paid_material_cycles(paths, 'c'*128, params, ids, 100, 10)

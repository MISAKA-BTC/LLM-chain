"""Synthetic metadata only, no worker, session, credentials or network."""
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch
import os

import testnet12_tb1_trial_inventory as vss

ASSIGNMENT = 'ab' * 64


class InventoryTest(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.dirs = [self.root / f'node-{n}' / f'common-tb1-{ASSIGNMENT}' for n in range(4)]
        self.ref = vss._round(ASSIGNMENT, 'PANEL')
        for seat, directory in enumerate(self.dirs):
            directory.mkdir(mode=0o700, parents=True)
            self.record(b'coeff', seat, seat, seat)

    def record(self, kind, dealer, holder, peer):
        path = self.dirs[holder] / vss._name(self.ref, kind, dealer, holder, peer)
        path.write_bytes(bytes(180 if kind == b'cross' else 312))
        path.chmod(0o600)
        return path

    def report(self):
        return vss.inventory(reversed(self.dirs), ASSIGNMENT, 'PANEL')

    def unconfirmed(self, reason):
        result = self.report()
        self.assertEqual((result['state'], result['reason']), ('Unconfirmed', reason))
        self.assertIsNone(result['rows'])
        self.assertIsNone(result['crossChecks'])
        self.assertIsNone(result['dealers'])

    def test_common_round_and_entry_vectors(self):
        self.assertEqual(self.ref.hex(),
                         '1b4b77ed1fff03955e93cde329e342b49093eb8036482317ba6520db889020dd'
                         '11de7ae689127fe0839187b3942ba27232a05b9ce6baeb05788207d11b3636dc')
        self.assertEqual(vss._name(self.ref, b'coeff', 2, 2, 2),
                         '175c0bb767f1b60f6f776185c7fb2d38e1fdae3ea4e922632868f917acaa0abb'
                         '93dbefb72e3e8cceea991c72c6bd2355d9627fc886530d548a505e0239fb44e7')
        self.assertEqual(vss._name(self.ref, b'cross', 0, 3, 2),
                         '76ccffe0fbf8b2b87d243a25c844013633ca460addd5e6799fb794f5f6581333'
                         '9b84c0b18617c97dd25071b2681990e507bcdb3a1bdefd5caf4c9e0d904b6cb5')

    def test_eleven_rows_twenty_one_cross_checks_and_two_seats_with_dealer_zero_inputs(self):
        for dealer in range(4):
            for holder in range(4):
                if dealer != holder and (dealer, holder) != (0, 2):
                    self.record(b'row', dealer, holder, dealer)
            routes = [(h, s) for h in range(4) for s in range(4) if s != h]
            selected = routes[:5] if dealer else [(h, s) for h, s in routes if h in (1, 3)]
            for holder, peer in selected:
                self.record(b'cross', dealer, holder, peer)
        for call in ('builtins.open', 'io.open', 'os.open', 'os.scandir', 'os.listdir', 'os.stat', 'os.readlink'):
            self.enterContext(patch(call, side_effect=AssertionError(call)))
        result = self.report()
        self.assertEqual(result['state'], 'Observed')
        self.assertEqual((result['rows'], result['expectedRows']), (11, 12))
        self.assertEqual((result['crossChecks'], result['expectedCrossChecks']), (21, 48))
        self.assertEqual(result['dealers'][0]['seatsWithAllInputs'], [1, 3])
        self.assertFalse(any(result[k] for k in result if k.endswith('Confirmed')))
        self.assertNotIn(str(self.root), str(result))

    def test_received_only_and_hard_links_count_once_but_never_replace_a_needed_row(self):
        for holder in (0, 1):
            for peer in range(4):
                if peer == holder:
                    continue
                path = self.record(b'cross', 0, holder, peer)
                path.with_suffix('.received').hardlink_to(path)
        self.assertEqual(self.report()['dealers'][0]['seatsWithAllInputs'], [0])
        row = self.record(b'row', 0, 1, 0)
        row.rename(row.with_suffix('.received'))
        result = self.report()
        self.assertEqual((result['rows'], result['crossChecks']), (1, 6))
        self.assertEqual(result['inboundNames'], dict(receivedOnly=1, linkedPair=6))
        self.assertEqual(result['dealers'][0]['seatsWithAllInputs'], [0, 1])
        self.record(b'row', 0, 1, 0)
        self.unconfirmed('SeparateReceiptContentsUnconfirmed')

    def test_unsafe_or_wrong_width_records_and_different_inodes_are_never_counted(self):
        row = self.record(b'row', 0, 2, 0)
        row.chmod(0o644)
        self.unconfirmed('UnsafeRecord')
        row.chmod(0o600)
        row.write_bytes(bytes(180))
        self.unconfirmed('WrongRecordSize')
        row.write_bytes(bytes(312))
        pin = row.with_suffix('.received')
        pin.symlink_to(row)
        self.unconfirmed('UnsafeRecord')
        pin.unlink()
        pin.mkdir(mode=0o700)
        self.unconfirmed('UnsafeRecord')
        pin.rmdir()
        (self.root / 'alias').hardlink_to(row)
        self.unconfirmed('UnexpectedRecordLinks')

    def test_coefficient_is_local_unambiguous_and_has_no_receipt_fallback(self):
        coeff = self.dirs[0] / vss._name(self.ref, b'coeff', 0, 0, 0)
        coeff.rename(coeff.with_suffix('.received'))
        self.unconfirmed('MissingOrAmbiguousCoefficient')
        other = self.dirs[0] / vss._name(self.ref, b'coeff', 1, 1, 1)
        other.write_bytes(bytes(312))
        other.chmod(0o600)
        self.unconfirmed('MissingOrAmbiguousCoefficient')
        self.record(b'coeff', 0, 0, 0)
        self.unconfirmed('MissingOrAmbiguousCoefficient')

    def test_scope_and_directory_metadata(self):
        for assignment, purpose in [(ASSIGNMENT.upper(), 'PANEL'), ('00'*64, 'PANEL'), ('cd'*64, 'PANEL'),
                                    (ASSIGNMENT, 'ROLE'), (ASSIGNMENT, 'EXEC'), (ASSIGNMENT, 'other')]:
            self.assertEqual(vss.inventory(self.dirs, assignment, purpose)['state'], 'Unconfirmed')
        self.assertEqual(vss.inventory(self.dirs[:3], ASSIGNMENT, 'PANEL')['state'], 'Unconfirmed')
        self.dirs[0].chmod(0o750)
        self.unconfirmed('UnsafeDirectory')
        self.dirs[0].chmod(0o700)
        alias = self.root / 'alias'
        alias.symlink_to(self.dirs[0].parent, target_is_directory=True)
        self.dirs[0] = alias / self.dirs[0].name
        self.unconfirmed('UnsafeAncestor')

    def test_appearance_between_observations_is_unconfirmed(self):
        expected = self.dirs[2] / vss._name(self.ref, b'row', 1, 2, 1)
        lstat = os.lstat
        def observe(path):
            if path == expected:
                self.record(b'row', 1, 2, 1)
                raise FileNotFoundError()
            return lstat(path)
        with patch('os.lstat', side_effect=observe):
            self.unconfirmed('InventoryChanged')

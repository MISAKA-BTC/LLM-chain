from copy import deepcopy
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"drills"))
import testnet12_tb1_claim_fleet as fleet


class ClaimFleet(unittest.TestCase):
    peers = list(range(8))
    genesis, claim, original = (k * 128 for k in '123')

    def inputs(self, final=False):
        parent, child, blue, daa = ('5'*128, '6'*128, 18, 10) if final else (self.original, '4'*128, 14, 8)
        point = dict(sink=child, parent=parent, parents=[parent], blue=blue, daa=daa, virtual=daa)
        step = dict(stage='Final' if final else 'Original', included=parent, child=child, blue=blue-1, daa=daa)
        tx = [dict(fee=3)]
        body = dict(selected=dict(sink=parent), block=dict(header=dict(hash=parent), transactions=tx))
        clocks = dict(acceptedDaa=8, hardDeadlineDaa=15, reserveHardDeadlineDaa=20, traceRetentionDaa=12)
        common = dict(nowDaa=daa+1, courtClocks=clocks, dispute=dict(record=False, holds=False),
                      courtSessions=[], daSessions=[], accusationPending=False)
        phase = 'final' if final else 'provisional'
        claim = dict(claimId=self.claim, phase=phase, phaseDaa=daa, acceptedDaa=8, openCourts=0,
                     acceptedBlock=self.original, classId='model', executorBond='producer')
        court = dict(deepcopy(common), kind='palwCourtState', phase=phase, claimId=self.claim,
                     claimHeld=True, openCourts=0)
        detail = dict(common, kind='palwClaimDetail', tipBlock=child, tipDaa=daa, claim=claim)
        row = dict(point=point, epoch=0, genesis=self.genesis, detail=detail, court=court, transactions=tx)
        return [[dict(deepcopy(row), peer=i) for i in self.peers], self.peers, self.genesis, self.claim, step, body]

    def test_same_contract_separate_selected_points(self):
        checked = fleet.compare(*(fleet.check(*self.inputs(final)) for final in (False, True)))
        self.assertEqual(checked['matchingPeers'], 8)
        self.assertFalse(checked['settlementVerified'] or checked['publicReproduction'])

    def test_missing_or_repeated_observer(self):
        for index in (6, 7):
            args = self.inputs()
            args[0].pop()
            if index == 6:
                args[0].append(args[0][0])
            with self.assertRaises(ValueError):
                fleet.check(*args)

    def test_one_moved_or_wrong_epoch(self):
        for field, value in [('epoch', 1), ('epoch', False), ('genesis', '9'*128)]:
            args = self.inputs()
            args[0][7][field] = value
            with self.assertRaises(ValueError):
                fleet.check(*args)

    def test_consistent_wrong_edge_or_other_session(self):
        for index, key in [(4, 'child'), (4, 'included'), (5, 'selected')]:
            args = self.inputs()
            args[index][key] = dict(sink='a'*128) if index == 5 else 'a'*128
            with self.assertRaises(ValueError):
                fleet.check(*args)

    def test_changed_payment_in_carrier(self):
        args = self.inputs(True)
        args[5]['block']['transactions'][0]['fee'] += 1
        with self.assertRaises(ValueError):
            fleet.check(*args)

    def test_same_stale_or_open_dispute_at_all_peers(self):
        for field, val in [('nowDaa', 10), ('dispute', None), ('accusationPending', 0),
                           ('courtSessions', [1]), ('daSessions', [1])]:
            args = self.inputs(True)
            for obs in args[0]:
                for view in ('detail', 'court'):
                    obs[view][field] = val
            with self.assertRaises(ValueError):
                fleet.check(*args)

    def test_claim_disagrees_with_court(self):
        args = self.inputs(True)
        for obs in args[0]:
            obs['court']['courtClocks']['hardDeadlineDaa'] += 1
        with self.assertRaises(ValueError):
            fleet.check(*args)

    def test_changed_deadline_between_stages(self):
        args = self.inputs(True)
        for obs in args[0]:
            for view in ('detail', 'court'):
                obs[view]['courtClocks']['hardDeadlineDaa'] += 1
        with self.assertRaises(ValueError):
            fleet.compare(fleet.check(*self.inputs()), fleet.check(*args))

    def test_moved_between_reads(self):
        peer = Mock()
        point = self.inputs()[0][0]['point']
        a = (0, True, point, True)
        b = (0, True, dict(point, virtual=point['virtual']+1), True)
        peer.call.return_value = dict(block={})
        with patch.object(fleet, 'sample', side_effect=[a, b]), self.assertRaisesRegex(ValueError, 'moved'):
            fleet.observe(peer, dict(genesis=self.genesis), self.peers, 0, self.claim)


class WinnerCourt(unittest.TestCase):
    def setUp(self):
        import json
        self.peers = list(range(8))
        claim, genesis, tip, parent, close = [k*128 for k in '12345']
        self.proof = dict(claim=claim, genesis=genesis,
                          accepted=dict(Original=dict(parent=parent, acceptingDaa=10), EXEC=dict(parent=close)))
        self.point = dict(daa=15, virtual=15, sink=tip)
        signed, applied = {}, dict(acceptedDaa=9)
        for i, name in enumerate(('notice', 'hard', 'liability', 'material')):
            signed[name+'Daa'] = 100+i
            applied[name+'UntilInclusive'] = 109+i
        self.contract = dict(version=1, serviceReadError=None, appliedClock=applied, signedClock=signed,
                             originalDeadlineExclusive=90, originalBlock=parent, closeBlock=close)
        self.court = dict(kind='palwCourtState', nowDaa=16, claimId=claim, selectedBlock=tip, claimHeld=False,
                          courtClocks=None, openCourts=0, accusationPending=False, phase=None,
                          dispute=dict(record=False, holds=False), courtSessions=[], daSessions=[],
                          winnerCourtContract=self.contract)
        self.award = dict(kind='palwMoe3Award', claim=claim, selectedBlock=tip, receipt=None)
        self.reply = lambda row: dict(available=True, found=True, nowDaa=16, viewJson=json.dumps(row))

    def check(self, mixed=False, post=None):
        row = [[0, True, self.point, True], self.reply(self.court), self.reply(self.award)]
        rows = [deepcopy(row) for _ in self.peers]
        if mixed:
            rows[-1][1]['nowDaa'] -= 1
        data = dict(claim=self.proof['claim'], genesis=self.proof['genesis'], peers=self.peers, rows=rows)
        return fleet.check_winner(data, self.peers, self.proof, self.point, post=post)

    def test_no_legacy_claim_but_retained_winner_contract(self):
        self.assertFalse(self.check()['receiptPresent'])
        self.award['receipt'] = {'provisional': True}
        self.assertFalse(self.check()['settlementVerified'])

    def test_contract_deadline_is_not_accepting_child_plus_duration(self):
        self.contract['appliedClock']['noticeUntilInclusive'] += 1
        with self.assertRaises(ValueError):
            self.check()

    def test_different_close_and_unchanged_claim(self):
        self.contract['closeBlock'] = 'f' * 128
        with self.assertRaises(ValueError):
            self.check()

    def test_wrong_award_tip_and_one_stale_peer(self):
        with self.assertRaises(ValueError):
            self.check(mixed=True)
        self.award['selectedBlock'] = '9'*128
        with self.assertRaises(ValueError):
            self.check()

    def test_unresolved_dispute(self):
        self.court['dispute']['holds'] = True
        with self.assertRaises(ValueError):
            self.check()


    def test_post_final_notice_uses_inclusion_not_accepting_child(self):
        post = dict(finalDaa=14, acceptingDaa=15, reservedDaa=100, noticeWidthDaa=90)
        with self.assertRaises(ValueError):
            self.check(post=post)
        self.point['parent'] = '7'*128
        self.proof['accepted']['Final'] = dict(parent=self.point['parent'], acceptingBlock=self.point['sink'], acceptingDaa=15)
        with self.assertRaises(ValueError):
            self.check()
        applied = self.contract['appliedClock']
        applied['noticeUntilInclusive'] = 104
        self.assertEqual(self.check(post=post)['reservedClock']['noticeUntilInclusive'], 109)
        for key, value in [('noticeWidthDaa', True), ('noticeWidthDaa', 96), ('finalDaa', 15),
                           ('reservedDaa', 101), ('acceptingDaa', 16)]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.check(post={**post, key: value})
        for bad in [103, 105, 109]:
            applied['noticeUntilInclusive'] = bad
            with self.assertRaises(ValueError):
                self.check(post=post)
        applied['noticeUntilInclusive'] = 104
        applied['hardUntilInclusive'] -= 1
        with self.assertRaises(ValueError):
            self.check(post=post)

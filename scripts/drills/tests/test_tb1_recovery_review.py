"""Selected-tip review failures must stop before exporting a holder signing packet."""
import hashlib
import json
from pathlib import Path
import struct
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from tb1_recovery_request import GENESIS, PREDECESSOR, lease_digest, public_plan, review_registered_leases, statement


class Review:
    tip, anchor = (v.to_bytes(64, 'big').hex() for v in (1, 2))
    def __init__(self, fault):
        self.fault = fault
        self.calls = 0
        self.keys = [bytes([i+1])*1952 for i in range(4)]
        self.terms = []
        for i, key in enumerate(self.keys):
            lot = i if fault != 'duplicate-lot' or i != 1 else 0
            channel = [bytes([j+1])*64 for j in range(3)]
            if fault == 'repeat-channel' and i == 2:
                channel[2] = channel[0]
            reservation = [bytes([i*3+j+1])*64 for j in range(3)]
            self.terms.append(bytes([lot+1])*76 + bytes([9])*64 + key + b''.join(channel+reservation) + struct.pack('<3Q', 7, 5, 90))
        self.leases = [lease_digest(t) for t in self.terms]

    def call(self, method, args=None):
        if method == 'getBlockDagInfo':
            self.calls += 1
            return {'network': 'testnet-12', 'sink': self.anchor if self.calls == 2 and self.fault == 'reorg' else self.tip}
        if method == 'getBlock':
            return {'block': {'header': {'hash': self.tip, 'blueScore': 12, 'daaScore': 10}, 'verboseData': {'isChainBlock': True}}}
        view = args['view']
        if view == 'tb1-committee':
            row = {'network': 'testnet-12', 'selectedTip': self.tip, 'selectedTipBlueScore': 12, 'nowDaa': 10,
                   'commonRolesActivationDaa': {'cut-before': 10, 'cut-equal': 11, 'cut-after': 12}.get(self.fault),
                   'tb1BootstrapPlanId': PREDECESSOR, 'initialRecovery': {'state': 'absent'}, 'bootstrapPreparation': {'state': 'absent'}}
        elif view == 'tb1-recovery-anchor':
            row = {'point': self.tip, 'anchor': self.anchor, 'parentFinalityPoint': self.tip, 'stable': self.fault != 'unstable'}
        elif view == 'tb1-holder-lease':
            i = self.leases.index(bytes.fromhex(args['key'].split('/')[1]))
            t = self.terms[i]
            row = {'point': self.tip, 'lease': {'id': self.leases[i].hex(), 'collateralBacked': self.fault != 'spent',
                   'amountSompi': 7, 'fromDaa': 5, 'untilExclusiveDaa': 90, 'leaseTermsHex': t.hex(),
                   'controlReservationIds': [t[k:k+64].hex() for k in range(2284, 2476, 64)]}}
        else:
            raise AssertionError(view)
        return {'available': True, 'found': True, 'nowDaa': 10, 'viewJson': json.dumps(row)}


class RecoveryReviewTest(unittest.TestCase):
    def review(self, fault):
        rpc = Review(fault)
        sched = {p: dict(vssAndFreezeBlue=[20], releaseFromDaa=40, deadlineExclusiveDaa=70) for p in ('EXEC', 'PANEL', 'ROLE')}
        return review_registered_leases(rpc, rpc.leases, rpc.keys, sched, 11, 39, {}, rpc.anchor)

    def test_archived_public_plan_opens_without_live_generation(self):
        review = Review(None)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            names = []
            for i, terms in enumerate(review.terms):
                names.append(f'lease-{i}')
                (root / names[-1]).write_bytes(terms)
            path = root / 'plan.json'
            rounds = {purpose: dict(vssAndFreezeBlue=list(range(10, 16)), releaseFromDaa=40,
                                    deadlineExclusiveDaa=70, freezePolicy=Review.anchor)
                      for purpose in ('EXEC', 'PANEL', 'ROLE')}
            path.write_text(json.dumps(dict(suite=Review.tip, leaseTerms=names, rounds=rounds)))
            plan, opening, terms_by_id = public_plan(path, 11, 39)
            self.assertEqual(len(plan), 512)
            self.assertEqual(opening, b''.join(k + v for k, v in zip(review.leases, review.keys)))
            self.assertEqual(terms_by_id, dict(zip(review.leases, review.terms)))

    def test_native_statement_vector(self):
        body = statement(GENESIS, '11'*32, '22'*64, '33'*64, '44'*64, 10, 20)
        self.assertEqual(len(body), 376)
        # The native test review_tool_and_native_sign_the_same_bytes fixes this independently.
        self.assertEqual(hashlib.sha3_512(body).hexdigest(),
                         '9a1e7b6b6ada76710ef031cfd909c34ba3622a58aec1b38cda06170170fb14f9'
                         '423986aabd2fdccd590f74cda3b47b67a663cc29442733623e80e7b45e069f2d')

    def test_current_selection_and_funding(self):
        self.assertEqual(self.review(None)['point'], Review.tip)
        self.assertEqual(self.review('cut-after')['untilExclusiveDaa'], 12)
        for fault in ('cut-before', 'cut-equal', 'unstable', 'spent', 'reorg', 'duplicate-lot', 'repeat-channel'):
            with self.subTest(fault=fault), self.assertRaises(ValueError):
                self.review(fault)

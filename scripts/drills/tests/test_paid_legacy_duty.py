from contextlib import ExitStack
from io import StringIO
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_legacy_duty as duty


class LegacyAttestorDraw(unittest.TestCase):
    def drive(self, allowed, max_blocks=4):
        claim, txid = 'e' * 128, 'f' * 128
        height = 1
        selected = []

        def advance(transaction):
            nonlocal height
            height += 1

        def call(method, params=None):
            if method == 'getBlockDagInfo':
                return {'sink': f'{height:0128x}'}
            self.assertEqual(method, 'submitTransaction')
            return {'transactionId': txid}

        def read_state(args, peers, tip, command, fields):
            if command == '--build-legacy-duty':
                selected.append(json.loads(Path(fields[0]).read_text())['card'])
                return None, dict(claim=claim, transactions=[{}])
            if height >= 3:
                self.assertEqual(fields, [claim, '2'])
                return None, dict(present=True, unspent=1, attested=True, gateCLotSompi=31, reserved=False, collectedSompi=0)
            return None, dict(present=True, voided=False, certificationClosed=False, drawResolved=height == 2,
                              final=height == 2, availableAttestorCards=[2] if height == 2 else [])

        with TemporaryDirectory() as tmp, ExitStack() as stack:
            base = Path(tmp)
            request = base / 'duty.json'
            request.write_text(json.dumps(dict(card=allowed, stage=dict(type='attest', claim=claim))))
            args = SimpleNamespace(request=request, output=base / 'result', reader=base, config=base, timeout=10,
                                   max_blocks=max_blocks, profile='test', min_free_bytes=1, max_growth_bytes=1 << 50)
            for name, mock in [
                    ('read_state', Mock(side_effect=read_state)),
                    ('block_read', Mock(side_effect=lambda *args: {'header': {'blueScore': height}})),
                    ('chain_read', Mock(return_value={'acceptedTransactionIds': [
                        {'acceptingBlockHash': 'a' * 128, 'acceptedTransactionIds': [txid]}]}))]:
                stack.enter_context(patch.object(duty, name, mock))
            stack.enter_context(patch.object(duty.subprocess, 'check_output', return_value=b'{"genesis":"test"}'))
            result = duty.run(args, StringIO(), peers=[Mock(call=call) for _ in range(3)], advance=advance)
            self.assertEqual(selected, [result['card']])
            return result

    def test_waits_and_signs_with_selected_authorized_card(self):
        self.assertEqual(self.drive([1, 2])['card'], 2)

    def test_rejects_draw_outside_authorized_cards(self):
        with self.assertRaisesRegex(ValueError, 'no authorized card'):
            self.drive([1])

    def test_draw_wait_consumes_submission_budget(self):
        with self.assertRaisesRegex(ValueError, 'no remaining block budget'):
            self.drive([1, 2], max_blocks=1)

class PaidCourtTarget(unittest.TestCase):
    def test_award_claim_rejected_before_reservation_or_prosecution(self):
        award = 'e' * 128
        with TemporaryDirectory() as tmp:
            directory = Path(tmp)
            for stage in ('reserve', 'prosecute'):
                item = dict(name='court', phase='before_service', request=dict(stage=dict(type=stage, claim=award)))
                paid = SimpleNamespace(job={'legacy_duties': [item]}, check=lambda: None)
                with self.subTest(stage=stage), self.assertRaisesRegex(ValueError, 'paid award claim'):
                    duty.run_configured(paid, [], None, None, directory, None, 'before_service', award)
            self.assertEqual(list(directory.iterdir()), [])

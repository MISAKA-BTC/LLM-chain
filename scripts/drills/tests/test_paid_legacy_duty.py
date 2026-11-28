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
    def drive(self, allowed, max_blocks=4, observed_owner=None, observed_parent=None):
        claim, txid = 'e' * 128, 'f' * 128
        signer = dict(verifier='b' * 128, model='c' * 128, owner='d' * 128, fundingBond=f"({'a' * 128}, 7)")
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
                return None, dict(claim=claim, transactions=[{}], **signer)
            if height >= 3:
                self.assertEqual(fields, [claim, '2'])
                lot = dict(signer, owner=observed_owner or signer['owner'], held=True, claim=claim, remainingSompi=31,
                           index=1, sequence=1, liabilityUntilDaa=None)
                self.assertEqual(tip, 'b' * 128)
                return dict(parent=observed_parent or 'a' * 128), dict(claim=claim, present=True, unspent=1, drawn=True, attested=True, positiveAttestation=True,
                                  gateCLot=lot, gateCLotSompi=31, attestorLockSompi=31, reserved=False, collectedSompi=0)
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
                    ('chain_read', Mock(side_effect=lambda *args, tip: {'addedChainBlockHashes': ['a' * 128, 'b' * 128, tip], 'acceptedTransactionIds': [
                        {'acceptingBlockHash': 'a' * 128, 'acceptedTransactionIds': [txid]}]}))]:
                stack.enter_context(patch.object(duty, name, mock))
            stack.enter_context(patch.object(duty.subprocess, 'check_output', return_value=b'{"genesis":"test"}'))
            result = duty.run(args, StringIO(), peers=[Mock(call=call) for _ in range(3)], advance=advance)
            self.assertEqual(selected, [result['card']])
            return result

    def test_waits_and_signs_with_selected_authorized_card(self):
        self.assertEqual(self.drive([1, 2])['card'], 2)

    def test_opens_acceptance_at_its_immediate_selected_child_after_tip_advances(self):
        self.assertEqual(self.drive([2])['selectedChild'], 'b' * 128)
        with self.assertRaisesRegex(ValueError, 'accepting parent'):
            self.drive([2], observed_parent='c' * 128)

    def test_rejects_collateral_from_another_owner(self):
        with self.assertRaisesRegex(ValueError, 'Gate C collateral differs'):
            self.drive([2], observed_owner='4' * 128)

    def test_rejects_draw_outside_authorized_cards(self):
        with self.assertRaisesRegex(ValueError, 'no authorized card'):
            self.drive([1])

    def test_draw_wait_consumes_submission_budget(self):
        with self.assertRaisesRegex(ValueError, 'no remaining block budget'):
            self.drive([1, 2], max_blocks=1)

class PaidCourtTarget(unittest.TestCase):
    def test_post_award_attestation_uses_the_producers_accepted_original(self):
        from paid_live_launch import settlement_duties
        held_id, award_id = 'd'*128, 'e'*128
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            slots = root / 'paid-freeprompt'
            slots.mkdir()
            trial = root / 'trial'
            trial.mkdir()
            phase = 'before_settlement_observation'
            item = dict(name='selected', phase=phase, request=dict(stage=dict(type='attest')), attest_held_original=True)
            paid = SimpleNamespace(job=dict(legacy_duties=[item], max_blocks=3), data_root=root, check=Mock(),
                                   floor=1, growth=1000, deadline=1e12)
            final = dict(claim=award_id, attempt='attempt', work='work')
            peer = Mock()
            peer.call.return_value = dict(sink='a'*128)
            held = dict(claim=held_id, path=str(slots / 'held' / (held_id + '.material')))
            def accept(args, *unused, **kwargs):
                self.assertEqual(json.loads(args.request.read_bytes())['stage'],
                                 dict(type='attest', claim=held_id, material=held['path']))
                return dict(claim=held_id, stage='attest')
            advance = Mock()
            with patch('paid_live_launch.paid_capture_cut', side_effect=[None, dict(materials=[held, {}])]), \
                 patch.object(duty, 'run', side_effect=accept) as run:
                settlement_duties(paid, [peer]*3, root, root, trial, [], advance, final, False)
            advance.assert_called_once_with(None)
            run.assert_called_once()
            self.assertTrue((slots / 'held-requested').is_file())
            self.assertTrue((trial / 'settlement-duties-complete.json').is_file())

    def test_dependencies_follow_execution_phase_before_any_duty_starts(self):
        late = dict(name='open', phase='before_settlement_observation')
        early = dict(name='reserve', phase='before_service', claim_from='open')
        paid = SimpleNamespace(job={'legacy_duties': [dict(name='first', phase='before_service'), late, early]},
                               check=Mock())
        with self.assertRaisesRegex(ValueError, 'precede execution'):
            duty.run_configured(paid, [], None, None, None, None, 'before_service', '')
        paid.check.assert_not_called()
        duty.validate_duty_order([dict(late, phase='before_service'), dict(early, phase='before_settlement_observation')])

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

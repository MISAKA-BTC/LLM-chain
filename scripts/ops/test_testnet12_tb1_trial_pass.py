"""Exercise the private permit files against eight in-memory observers."""
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_tb1_trial_fleet as fixtures
import testnet12_tb1_trial_pass as passes

prog = passes.prog


class PassTest(TestCase):
    def setUp(self):
        self.fx = fixtures.TrialFleet()
        self.addCleanup(self.fx.doCleanups)
        self.fx.setUp()
        self.directory, self.path, self.row = self.fx.empty_session()
        self.fx.recorded(self.row)
        self.fleet = self.fx.fleet
        self.gate = passes.EmptyPass(self.path, self.row)
        self.checked = 0
        self.fleet.check = self.guard
        self.calls = []
        self.enterContext(patch.object(passes, 'SETTLE_SECONDS', 0))

    def guard(self):
        self.checked += 1
        if self.checked > 3000:
            raise TimeoutError('mock session deadline')

    def advance(self, tick, proposal=None):
        def checked(point):
            if self.path.exists():
                self.assertIn('transactionId', prog.document(self.path))
            self.calls.append(point['sink'])
            return (proposal or self.fleet.pending)(point)
        return passes.advance_pass(self.fleet, self.directory, self.path, self.row,
                                   proposal=checked, tick=tick, guard=self.guard)

    def submit(self, txs):
        child = self.fx.child(txs)
        if not txs:
            self.gate.record.write_bytes(bytes.fromhex(child['sink']))
            self.gate.record.chmod(0o600)
        self.fx.recorded(child)

    def late(self, stop):
        self.assertEqual(prog.document(self.path), dict(revocableCoinbaseOnlySink=self.row['sink'], daa=self.row['virtual']))
        self.fx.nodes[-1].pool = [fixtures.entry(3)]
        self.assertTrue(stop())

    def test_cancel_recheck_leaf_and_hub_then_carry_once(self):
        ticks = []
        def proposal(point):
            if len(self.calls) == 1:
                return None
            self.gate_check()
            self.fx.nodes[0].pool = [fixtures.entry(3), fixtures.entry(4)]
            return self.fleet.pending(point, anchor=fixtures.transaction(4)['verboseData']['transactionId'])

        def tick(stop):
            ticks.append(prog.document(self.path))
            if len(ticks) == 1:
                return self.late(stop)
            self.assertFalse(stop())
            self.submit([fixtures.transaction(4), fixtures.transaction(3)])

        child, request = self.advance(tick, proposal)
        self.assertEqual(self.calls, [self.row['sink']]*2)
        self.assertEqual(ticks[1]['transactionId'], request['transactionId'])
        self.assertEqual(len(self.fleet.inclusion(self.row, child, request)['included']), 2)
        self.assertFalse(self.path.exists())
        for prefix, expected in [('request', None), ('replacement', request)]:
            path = self.directory / f"{prefix}-{self.row['sink']}.json"
            self.assertEqual(prog.document(path), dict(before=self.row, request=expected))
        with self.assertRaisesRegex(ValueError, 'prior permit'):
            self.advance(tick)
        self.assertEqual(len(ticks), 2)

    def gate_check(self):
        self.assertEqual(prog.document(self.gate.record), dict(cancelEmpty=self.row['sink'], daa=self.row['virtual']))

    def test_native_wins_and_late_transaction_is_rechecked_on_new_parent(self):
        original = passes.EmptyPass.cancel
        def win(gate):
            self.submit([])
            self.fx.nodes[0].pool = [fixtures.entry(3)]
            return original(gate)
        with patch.object(passes.EmptyPass, 'cancel', win):
            child, req = self.advance(self.late)
        self.assertIsNone(req)
        self.assertEqual(self.calls, [self.row['sink'], child['sink']])
        self.gate.check_submitted(child['sink'])
        self.assertFalse((self.directory / f"replacement-{self.row['sink']}.json").exists())

    def test_normal_empty_and_paid_passes_keep_the_same_clock_contract(self):
        def empty(stop):
            self.assertFalse(stop())
            self.submit([])
        child, req = self.advance(empty)
        self.assertIsNone(req)
        self.row = child
        self.fx.nodes[0].pool = [fixtures.entry(3)]
        def paid(stop):
            self.assertFalse(stop())
            self.submit([fixtures.transaction(3)])
        selected, batch = self.advance(paid)
        self.assertEqual(selected['parent'], child['sink'])
        self.assertEqual(batch['parent'], child['sink'])
        self.assertEqual(self.calls, [child['parent'], child['sink']])

    def test_changed_original_with_same_id_is_not_reauthorized(self):
        def proposal(point):
            if len(self.calls) == 1:
                return None
            for i in (0, -1):
                self.fx.nodes[i].pool = [fixtures.entry(3, witness='abcd')]
            return self.fleet.pending(point)
        with self.assertRaisesRegex(ValueError, 'changed late transaction'):
            self.advance(self.late, proposal)
        self.gate_check()
        self.assertFalse(self.path.exists())

    def test_changed_pool_or_parent_blocks_replacement(self):
        def proposal(point):
            if len(self.calls) == 1:
                return None
            self.fx.nodes[0].pool = [fixtures.entry(3)]
            req = self.fleet.pending(point)
            self.fx.nodes[0].pool.append(fixtures.entry(4))
            return req
        with self.assertRaisesRegex(ValueError, 'different proposed batch'):
            self.advance(self.late, proposal)
        self.gate_check()
        self.assertFalse(self.path.exists())

    def test_partial_native_claim_or_journal_cannot_trigger_an_upgrade(self):
        def partial(stop):
            self.late(stop)
            self.gate.record.write_bytes(b'partial')
            self.gate.record.chmod(0o600)
        with patch.object(passes, 'WRITE_WAIT_SECONDS', 0), self.assertRaisesRegex(ValueError, 'incomplete native empty decision'):
            self.advance(partial)
        self.assertEqual(self.calls, [self.row['sink']])
        self.assertFalse(self.path.exists())
        self.assertEqual(self.gate.record.read_bytes(), b'partial')

    def test_old_request_and_partial_native_submission_stop_before_proposal(self):
        old = self.directory / f"request-{self.row['blue']}.json"
        old.touch(mode=0o600)
        with self.assertRaisesRegex(ValueError, 'prior permit'):
            self.advance(self.late)
        old.unlink()
        self.gate.temp.touch(mode=0o600)
        with self.assertRaisesRegex(ValueError, 'partial native'):
            self.advance(self.late)
        self.assertEqual(self.calls, [])
        self.assertTrue(self.gate.temp.exists())

    def test_paid_timeout_never_reopens_even_if_journal_was_unchanged(self):
        self.fx.nodes[0].pool = [fixtures.entry(3)]
        def tick(stop):
            self.assertFalse(stop())
            raise TimeoutError('session stopped')
        with self.assertRaisesRegex(TimeoutError, 'session stopped'):
            self.advance(tick)
        self.assertFalse(self.path.exists())
        with self.assertRaisesRegex(ValueError, 'prior permit'):
            self.advance(tick)
        self.assertEqual(len(self.calls), 1)

    def test_selected_child_requires_matching_native_submission(self):
        def mismatch(stop):
            self.submit([])
            self.fx.recorded(dict(parent=self.row['sink'], sink='99'*64))
        with self.assertRaisesRegex(ValueError, 'different submitted child'):
            self.advance(mismatch)
        self.assertFalse(self.path.exists())

    def test_parent_advance_after_cancellation_is_not_a_new_permission(self):
        def proposal(point):
            if len(self.calls) == 1:
                return None
            self.fx.nodes[0].pool = [fixtures.entry(3)]
            batch = self.fleet.pending(point)
            self.fx.child([])
            return batch
        with self.assertRaisesRegex(ValueError, 'changed pass parent'):
            self.advance(self.late, proposal)
        self.gate_check()
        self.assertFalse(self.path.exists())

    def test_unconfirmed_replacement_does_not_reuse_either_attempt(self):
        def proposal(point):
            if len(self.calls) > 1:
                self.fx.nodes[0].pool = [fixtures.entry(3)]
            return self.fleet.pending(point)
        def tick(stop):
            if len(self.calls) == 1:
                return self.late(stop)
            self.assertFalse(stop())
            raise TimeoutError('unresolved transaction')
        with self.assertRaisesRegex(TimeoutError, 'unresolved transaction'):
            self.advance(tick, proposal)
        with self.assertRaisesRegex(ValueError, 'prior permit'):
            self.advance(tick, proposal)
        self.gate_check()
        self.assertFalse(self.path.exists())
        self.assertEqual(len(self.calls), 2)

    def test_empty_claim_then_temporary_write_and_rename_wait_on_one_live_permit(self):
        phases = []
        def tick(stop):
            self.assertEqual(phases, [])
            self.gate.record.touch(mode=0o600)
            identity = self.path.lstat()
            previous = self.checked
            def finish(_):
                nonlocal previous
                self.assertGreater(self.checked, previous)
                previous = self.checked
                self.assertEqual(self.path.lstat().st_ino, identity.st_ino)
                self.assertEqual(self.path.read_bytes(), self.gate.wire)
                if not phases:
                    child = self.fx.child([])
                    self.gate.record.write_bytes(bytes.fromhex(child['sink']))
                    phases.append('claim')
                elif len(phases) == 1:
                    self.gate.temp.touch(mode=0o600)
                    self.gate.temp.write_bytes(bytes.fromhex(self.row['sink'] + self.fx.sink))
                    phases.append('write')
                else:
                    self.gate.temp.replace(self.gate.journal)
                    phases.append('rename')
            with patch.object(passes.time, 'sleep', finish):
                self.assertTrue(stop())
        child, req = self.advance(tick)
        self.assertIsNone(req)
        self.assertEqual(phases, ['claim', 'write', 'rename'])
        self.gate.check_submitted(child['sink'])

    def test_paid_pointer_rename_after_observation_does_not_advance_clock(self):
        self.fx.nodes[0].pool = [fixtures.entry(3)]
        def tick(stop):
            prior = self.fleet.fleet
            moved = False
            def observed(**kwargs):
                nonlocal moved
                if not moved:
                    moved = True
                    self.fx.child([fixtures.transaction(3)])
                    self.gate.temp.touch(mode=0o600)
                    self.gate.temp.write_bytes(bytes.fromhex(self.row['sink'] + self.fx.sink))
                return prior(**kwargs)
            def rename(_):
                self.assertIn('transactionId', prog.document(self.path))
                self.gate.temp.replace(self.gate.journal)
            with patch.object(self.fleet, 'fleet', observed), patch.object(passes.time, 'sleep', rename):
                self.assertTrue(stop())
        child, batch = self.advance(tick)
        self.assertEqual(child['transactions'], 2)
        self.assertEqual(self.fleet.inclusion(self.row, child, batch)['included'], [batch['transactionId']])

    def test_cancel_loses_to_in_progress_claim_and_keeps_the_permit_until_rename(self):
        def tick(stop):
            self.late(stop)
            self.gate.record.touch(mode=0o600)
        def finish(_):
            self.assertEqual(self.path.read_bytes(), self.gate.wire)
            self.submit([])
            self.fx.nodes[0].pool = [fixtures.entry(3)]
        with patch.object(passes.time, 'sleep', finish):
            child, batch = self.advance(tick)
        self.assertIsNone(batch)
        self.gate.check_submitted(child['sink'])
        self.assertEqual(self.calls, [self.row['sink'], child['sink']])

    def test_abandoned_temp_never_resumes_clock_from_old_pointer(self):
        self.fx.nodes[0].pool = [fixtures.entry(3)]
        ticks = []
        def tick(stop):
            ticks.append(1)
            self.gate.temp.touch(mode=0o600)
        def abandon(_):
            self.gate.temp.unlink()
        with patch.object(passes.time, 'sleep', abandon), patch.object(passes.time, 'monotonic', side_effect=range(100)):
            with self.assertRaisesRegex(ValueError, 'partial native submission'):
                self.advance(tick)
        self.assertEqual(ticks, [1])
        self.assertFalse(self.path.exists())

    def test_replaced_same_wire_during_wait_is_not_authorized_or_removed(self):
        def tick(stop):
            self.gate.temp.touch(mode=0o600)
        def replace(_):
            other = self.path.with_suffix('.different')
            other.write_bytes(self.gate.wire)
            other.chmod(0o600)
            other.replace(self.path)
        with patch.object(passes.time, 'sleep', replace), self.assertRaisesRegex(ValueError, 'permit replaced'):
            self.advance(tick)
        self.assertEqual(self.path.read_bytes(), self.gate.wire)
        self.assertTrue(self.gate.temp.exists())

    def test_changed_empty_decision_before_rename_is_not_reinterpreted(self):
        def tick(stop):
            self.gate.record.write_bytes(bytes.fromhex('aa'*64))
            self.gate.record.chmod(0o600)
        def change(_):
            self.submit([])
        with patch.object(passes.time, 'sleep', change), self.assertRaisesRegex(ValueError, 'invalid native empty child'):
            self.advance(tick)
        self.assertFalse(self.path.exists())

    def test_unfinished_paid_temp_keeps_clock_stopped_and_remains_for_review(self):
        self.fx.nodes[0].pool = [fixtures.entry(3)]
        def tick(stop):
            self.gate.temp.touch(mode=0o600)
        with patch.object(passes, 'WRITE_WAIT_SECONDS', 0), self.assertRaisesRegex(ValueError, 'partial native submission'):
            self.advance(tick)
        self.assertTrue(self.gate.temp.exists())
        self.assertFalse(self.path.exists())

    def test_settle_rechecks_all_originals_before_granting_larger_batch(self):
        hub = self.fx.nodes[0]
        hub.pool = [fixtures.entry(i) for i in range(8)]
        anchor = fixtures.transaction(8)['verboseData']['transactionId']
        def settle(seconds):
            self.assertEqual(seconds, .25)
            self.assertFalse(self.path.exists())
            hub.pool = [fixtures.entry(i) for i in range(16)]
        def proposal(point):
            return self.fleet.pending(point, anchor=anchor if len(hub.pool) == 16 else None)
        def tick(stop):
            self.assertEqual(prog.document(self.path)['transactionId'], anchor)
            self.submit([fixtures.transaction(8)])
        with patch.object(passes, 'SETTLE_SECONDS', .25), patch.object(passes.time, 'sleep', settle):
            _, req = self.advance(tick, proposal)
        self.assertEqual(len(self.calls), 2)
        self.assertEqual(len(req['transactions']), 16)
        self.assertEqual(req['transactionId'], anchor)

    def test_leaf_growth_after_cancel_keeps_same_paid_permit_despite_new_template_first(self):
        hub = self.fx.nodes[0]
        original = fixtures.transaction(3)['verboseData']['transactionId']
        def proposal(point):
            if len(self.calls) == 1:
                return None
            if len(self.calls) == 2:
                hub.pool = [fixtures.entry(3)]
            return self.fleet.pending(point, anchor=fixtures.transaction(len(self.calls)+1)['verboseData']['transactionId'])
        def tick(stop):
            if len(self.calls) == 1:
                return self.late(stop)
            identity = self.path.lstat()
            self.fx.nodes[-1].pool.append(fixtures.entry(4))
            def propagate(_):
                self.assertEqual(self.path.lstat().st_ino, identity.st_ino)
                hub.pool.append(fixtures.entry(4))
            with patch.object(passes.time, 'sleep', propagate):
                self.assertFalse(stop())
            self.assertEqual(self.path.lstat().st_ino, identity.st_ino)
            self.assertEqual(prog.document(self.path)['transactionId'], original)
            self.submit([fixtures.transaction(4), fixtures.transaction(3)])
        child, req = self.advance(tick, proposal)
        self.assertEqual(len(self.calls), 3)
        self.assertEqual(req['transactionId'], original)
        self.assertEqual(len(self.fleet.inclusion(self.row, child, req)['included']), 2)
        prior = prog.document(self.directory / f"replacement-{self.row['sink']}.json")
        self.assertEqual(len(prior['request']['transactions']), 1)
        self.assertEqual(prog.document(self.directory / f"expanded-{self.row['sink']}-2.json")['request'], req)
        self.gate_check()

    def test_child_during_hub_propagation_requires_actual_permitted_original(self):
        self.fx.nodes[0].pool = [fixtures.entry(3)]
        def tick(stop):
            self.fx.nodes[-1].pool = [fixtures.entry(4)]
            def accept(_):
                self.submit([fixtures.transaction(3)])
                self.fx.nodes[0].pool.clear()
            with patch.object(passes.time, 'sleep', accept):
                self.assertTrue(stop())
        child, req = self.advance(tick)
        self.assertEqual(self.fleet.inclusion(self.row, child, req)['included'], [req['transactionId']])
        self.assertEqual(len(self.calls), 1)

    def test_child_draining_hub_in_pending_must_contain_original_anchor(self):
        self.fx.nodes[0].pool = [fixtures.entry(3), fixtures.entry(4)]
        def tick(stop):
            pending = self.fleet.pending
            def drain(point, *, anchor):
                self.fx.nodes[0].pool.clear()
                self.submit([fixtures.transaction(4)])
                return pending(point, anchor=anchor)
            with patch.object(self.fleet, 'pending', drain):
                self.assertTrue(stop())
        def proposal(point):
            return self.fleet.pending(point, anchor=fixtures.transaction(3)['verboseData']['transactionId'])
        with self.assertRaisesRegex(ValueError, 'permit transaction absent'):
            self.advance(tick, proposal)
        self.assertFalse(self.path.exists())

    def test_leaf_witness_cannot_change_while_waiting_for_hub(self):
        self.fx.nodes[0].pool = [fixtures.entry(3)]
        def tick(stop):
            self.fx.nodes[-1].pool = [fixtures.entry(4)]
            def change(_):
                self.fx.nodes[-1].pool.clear()
                self.fx.nodes[0].pool.append(fixtures.entry(4, witness='abcd'))
            with patch.object(passes.time, 'sleep', change):
                stop()
        with self.assertRaisesRegex(ValueError, 'changed permitted batch'):
            self.advance(tick)
        self.assertFalse(self.path.exists())

    def test_unpropagated_leaf_has_bounded_wait_and_never_reissues(self):
        self.fx.nodes[0].pool = [fixtures.entry(3)]
        def tick(stop):
            self.fx.nodes[-1].pool = [fixtures.entry(4)]
            with patch.object(passes.time, 'monotonic', side_effect=range(100)), patch.object(passes.time, 'sleep'):
                stop()
        with self.assertRaisesRegex(ValueError, 'did not stabilize'):
            self.advance(tick)
        self.assertFalse(self.path.exists())
        with self.assertRaisesRegex(ValueError, 'prior permit'):
            self.advance(tick)

    def test_recheck_scope_change_during_live_growth_is_fatal(self):
        self.fx.nodes[0].pool = [fixtures.entry(3)]
        def proposal(point):
            req = self.fleet.pending(point)
            if self.path.exists():
                req['virtualDaa'] += 1
            return req
        def tick(stop):
            self.fx.nodes[0].pool.append(fixtures.entry(4))
            stop()
        with self.assertRaisesRegex(ValueError, 'changed permitted batch'):
            self.advance(tick, proposal)
        self.assertFalse(self.path.exists())

    def test_missing_live_anchor_cannot_switch_to_new_template(self):
        self.fx.nodes[0].pool = [fixtures.entry(3)]
        def tick(stop):
            self.fx.nodes[0].pool = [fixtures.entry(4)]
            stop()
        with self.assertRaisesRegex(ValueError, 'missing requested heartbeat'):
            self.advance(tick)
        self.assertEqual(len(self.calls), 1)
        self.assertFalse(self.path.exists())

    def test_selected_during_reproposal_waits_for_matching_journal(self):
        self.fx.nodes[0].pool = [fixtures.entry(3)]
        def proposal(point):
            if self.path.exists():
                self.fx.child([fixtures.transaction(3)])
            return self.fleet.pending(point)
        def tick(stop):
            self.fx.nodes[0].pool.append(fixtures.entry(4))
            def finish(_):
                self.assertIn('transactionId', prog.document(self.path))
                self.fx.recorded(dict(parent=self.row['sink'], sink=self.fx.sink))
            with patch.object(passes.time, 'sleep', finish):
                self.assertTrue(stop())
        child, req = self.advance(tick, proposal)
        self.assertEqual(len(req['transactions']), 1)
        self.assertEqual(child['sink'], self.fx.sink)

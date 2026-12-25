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

    def test_no_empty_permit_while_sponsor_signs(self):
        self.fleet.edge_expected = dict(parent=self.row['sink'])
        with patch.object(passes,'PROPAGATION_SECONDS',0), self.assertRaisesRegex(TimeoutError,'booking'):
            self.advance(lambda stop:self.fail('unexpected clock movement'))
        self.assertFalse(self.path.exists())

    def test_sponsored_wait_never_ticks_or_grants_and_keeps_same_parent(self):
        from types import SimpleNamespace
        from unittest.mock import Mock
        self.fleet.edge_expected = dict(parent=self.row['sink'],assignment='f'*128)
        phase = Mock(return_value=0)
        self.fleet.sponsor_audit = SimpleNamespace(booking_phase=phase)
        clock = [0]
        def proposal(point):
            self.assertEqual(point,self.row)
            self.assertFalse(self.path.exists())
            clock[0] += 15
        with patch.object(passes.time,'monotonic',lambda:clock[0]), patch.object(passes.time,'sleep'):
            with self.assertRaisesRegex(TimeoutError,'awaitConsentIntent'):
                self.advance(lambda _:self.fail('unauthorized clock advance'),proposal)
        self.assertGreater(len(self.calls),1)
        self.assertEqual(len(set(self.calls)),1)
        self.assertFalse(self.path.exists())
        records=list(self.directory.glob('booking-*.json'))
        self.assertEqual(len(records),1)
        self.assertEqual(prog.document(records[0])['parent'], self.row['sink'])
        self.assertFalse(list(self.directory.glob('request-*.json')))

    def test_same_parent_waits_for_original_role_freeze(self):
        self.fleet.role_freeze_cut = (self.row["blue"] + 1, self.row["virtual"] + 1)
        def proposal(point):
            if len(self.calls) == 1:
                return None
            self.fx.nodes[0].pool = [fixtures.entry(3, tag="TB1CRF01")]
            return self.fleet.pending(point)
        def tick(stop):
            self.assertFalse(stop())
            self.submit([fixtures.transaction(3, tag="TB1CRF01")])
        selected, batch = self.advance(tick, proposal)
        self.assertEqual(self.calls, [self.row["sink"]] * 2)
        self.assertEqual(selected["parent"], self.row["sink"])
        self.assertEqual(batch["transactions"][0]["tag"], "TB1CRF01")

    def test_role_freeze_never_issues_empty_or_slides_its_cut(self):
        self.fleet.role_freeze_cut = (self.row["blue"] + 1, self.row["virtual"] + 1)
        with patch.object(passes, "PROPAGATION_SECONDS", 0), self.assertRaisesRegex(TimeoutError, "only eligible"):
            self.advance(lambda _: self.fail("empty tick at ROLE"))
        self.assertFalse(self.path.exists())
        self.assertFalse((self.directory / f"request-{self.row['sink']}.json").exists())
        self.fleet.role_freeze_cut = (self.row["blue"] + 1, self.row["virtual"])
        with self.assertRaisesRegex(ValueError, "release boundary"):
            self.advance(lambda _: self.fail("expired ROLE"))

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

    def keys(self, *indices):
        self.fx.nodes[0].pool = [fixtures.entry(i, tag='TB1KEY02') for i in indices]
        return [entry['transaction'] for entry in self.fx.nodes[0].pool]

    def ready(self, *indices):
        self.fx.nodes[0].pool = [fixtures.entry(i, tag='TB1RDY03') for i in indices]
        return [entry['transaction'] for entry in self.fx.nodes[0].pool]

    def test_ready_anchor_subset_and_late_arrivals_are_reviewed_again_next_pass(self):
        first, second = self.ready(4, 3)
        anchor = first['verboseData']['transactionId']
        def tick(stop):
            wire = prog.document(self.path)
            rows = sorted([dict(transactionId=tx['verboseData']['transactionId'], signedHash=tx['verboseData']['hash'])
                           for tx in (first, second)], key=lambda r: r['transactionId'])
            self.assertEqual(wire, dict(readyBatchSink=self.row['sink'], daa=self.row['virtual'],
                                        transactionId=anchor, readyBatch=rows))
            self.assertEqual(prog.document(self.directory / f"request-{self.row['sink']}.json")['request']['readyBatchPermit'], wire)
            self.fx.nodes[-1].pool = [fixtures.entry(5, tag='TB1RDY03')]
            with patch.object(passes.time, 'sleep', side_effect=AssertionError('waited for late arrival')):
                self.assertFalse(stop())
                self.ready(4, 3, 5)
                self.assertFalse(stop())
            self.assertEqual(prog.document(self.path), wire)
            self.assertEqual(len(self.calls), 1)
            self.submit([first])
        before = self.row
        self.row, req = self.advance(tick, lambda point: self.fleet.pending(point, anchor=anchor))
        deferred = self.ready(3, 5)
        self.assertFalse(list(self.directory.glob('expanded-*')))
        child, next_req = self.advance(lambda stop: self.submit(deferred))
        self.assertEqual(self.calls, [before['sink'], self.row['sink']])
        self.assertEqual(set(self.fleet.inclusion(self.row, child, next_req)['included']),
                         {tx['verboseData']['transactionId'] for tx in deferred})
        report = self.fleet.receipts(before, self.row, req, child)
        self.assertEqual(report['included'], [anchor])
        self.assertEqual(report['notIncluded'], [second['verboseData']['transactionId']])
        self.assertEqual({item['state'] for item in report['transactions']}, {'Accepted', 'NotIncluded'})
        self.assertEqual(len(report['transactions']), 2)
        self.assertFalse(report['resendAuthorized'])

    def test_ready_native_wins_before_poll_cannot_carry_unlisted_original(self):
        first, = self.ready(3)
        def tick(stop):
            late = self.ready(3, 4)[1]
            self.submit([first, late])
        with self.assertRaisesRegex(ValueError, 'unexpected or changed'):
            self.advance(tick)
        self.assertFalse(self.path.exists())
        self.assertFalse(list(self.directory.glob('expanded-*')))
        with self.assertRaisesRegex(ValueError, 'prior permit'):
            self.advance(tick)

    def test_ready_replacement_keeps_wire_live_through_native_recheck(self):
        expected = f'{self.fx.blue + 1:0128x}'
        issued = []
        def tick(stop):
            if len(self.calls) == 1:
                self.ready(3)
                self.assertTrue(stop())
                return
            self.gate_check()
            req = prog.document(self.directory / f"replacement-{self.row['sink']}.json")['request']
            self.assertEqual(len(req['readyBatchPermit']['readyBatch']), 1)
            issued.append((self.path.stat().st_ino, req['readyBatchPermit']))
            self.fx.recorded(dict(parent=self.row['sink'], sink=expected))
        def finish(_):
            self.assertEqual([(self.path.stat().st_ino, prog.document(self.path))], issued)
            self.fx.child(self.ready(3))
        with patch.object(passes.time, 'sleep', finish):
            child, req = self.advance(tick)
        self.assertEqual(child['sink'], expected)
        self.assertEqual(req['readyBatchPermit'], issued[0][1])
        self.assertFalse(self.path.exists())

    def test_oversize_ready_batch_never_falls_back_to_anchor(self):
        self.ready(*range(17))
        with self.assertRaisesRegex(ValueError, 'invalid Ready batch'):
            self.advance(lambda stop: self.fail('unexpected grant'))
        self.assertFalse(self.path.exists())
        self.assertFalse(list(self.directory.glob('request-*')))

    def test_ready_witness_change_before_native_submission_is_fatal(self):
        self.ready(3, 4)
        def tick(stop):
            self.fx.nodes[0].pool[0] = fixtures.entry(3, tag='TB1RDY03', witness='abcd')
            stop()
        with self.assertRaisesRegex(ValueError, 'changed permitted Ready batch'):
            self.advance(tick)

    def test_ready_partial_selection_keeps_original_witness_across_restart(self):
        first, _ = self.ready(3, 4)
        anchor = first['verboseData']['transactionId']
        self.row, _ = self.advance(lambda stop: self.submit([first]),
                                   lambda point: self.fleet.pending(point, anchor=anchor))
        self.fx.nodes[0].pool = [fixtures.entry(4, tag='TB1RDY03', witness='abcd')]
        with self.assertRaisesRegex(ValueError, 'changed deferred Ready original'):
            self.advance(lambda stop: self.fail('replaced a deferred Ready original'))
        self.assertFalse(self.path.exists())
        self.assertFalse((self.directory / f"request-{self.row['sink']}.json").exists())

    def test_ready_child_must_contain_anchor_even_if_other_original_is_authorized(self):
        first, other = self.ready(3, 4)
        anchor = first['verboseData']['transactionId']
        with self.assertRaisesRegex(ValueError, 'permit transaction absent'):
            self.advance(lambda stop: self.submit([other]), lambda point: self.fleet.pending(point, anchor=anchor))

    def test_role_key_choice_follows_one_signed_original_and_rechecks_each_remainder(self):
        keys = self.keys(4, 3, 5, 6)
        history = []
        def tick(stop):
            expected = sorted([dict(transactionId=tx['verboseData']['transactionId'], signedHash=tx['verboseData']['hash'])
                               for tx in keys], key=lambda row: row['transactionId'])
            wire = prog.document(self.path)
            stored = prog.document(self.directory / f"request-{self.row['sink']}.json")['request']
            self.assertEqual(wire, dict(roleKeyChoiceSink=self.row['sink'], daa=self.row['virtual'], roleKeys=expected))
            self.assertEqual(wire, stored['roleKeyChoice'])
            if len(keys) > 1:
                self.assertNotEqual(stored['transactionId'], expected[-1]['transactionId'])
            self.assertFalse(stop())
            chosen = next(t for t in keys if t['verboseData']['transactionId'] == expected[-1]['transactionId'])
            self.submit([chosen])
            keys.remove(chosen)
            self.fx.nodes[0].pool = [item for item in self.fx.nodes[0].pool if item['transaction'] in keys]

        while keys:
            child, req = self.advance(tick)
            self.assertEqual(prog.document(self.directory / f"request-{self.row['sink']}.json")['request'], req)
            self.assertEqual(prog.read(self.gate.journal, private=True).hex(), self.row['sink'] + child['sink'])
            history.append((self.row, child, req))
            self.row = child
        self.assertEqual(len(history), 4)
        self.assertEqual(self.calls, [r[0]['sink'] for r in history])
        accepted = self.fx.child([])
        for i, (before, child, req) in enumerate(history):
            report = self.fleet.receipts(before, child, req, accepted)
            self.assertEqual(report['matchingSyncedPeers'], 8)
            self.assertEqual([r['state'] for r in report['transactions']], ['NotIncluded']*(3-i) + ['Accepted'])
            self.assertEqual(report['included'], [req['transactions'][-1]['transactionId']])
            self.assertFalse(report['resendAuthorized'])

    def test_frozen_two_role_keys_survive_late_third_and_fourth_then_recheck_all_remainders(self):
        anchor, chosen = self.keys(3, 4)
        start = self.row
        selected = chosen['verboseData']['transactionId']
        def tick(stop):
            wire = self.path.read_bytes()
            self.assertEqual(len(prog.document(self.path)['roleKeys']), 2)
            with patch.object(passes.time, 'sleep', side_effect=AssertionError('waited for a late key')):
                self.fx.nodes[-1].pool = [fixtures.entry(5, tag='TB1KEY02')]
                self.assertFalse(stop())
                self.keys(5, 4, 3)
                self.fx.nodes[-2].pool = [fixtures.entry(6, tag='TB1KEY02')]
                self.assertFalse(stop())
                self.keys(6, 3, 5, 4)
                self.assertFalse(stop())
            self.assertEqual(self.path.read_bytes(), wire)
            self.assertEqual(self.calls, [start['sink']])
            # Model the native rebuild choosing the permitted non-anchor.
            self.submit([chosen])

        self.row, req = self.advance(tick, lambda point: self.fleet.pending(point, anchor=anchor['verboseData']['transactionId']))
        self.assertEqual(req['transactionId'], anchor['verboseData']['transactionId'])
        self.assertEqual(len(req['transactions']), 2)
        self.assertFalse(list(self.directory.glob('expanded-*')))
        self.assertEqual(len(list(self.directory.glob('role-arrival-*'))), 2)
        self.assertEqual(self.fleet.inclusion(start, self.row, req)['included'], [selected])
        self.fx.nodes[-1].pool = self.fx.nodes[-2].pool = []
        history = [(start, self.row, req)]
        for indices in ((6, 3, 5), (3, 5), (5,)):
            pool = self.keys(*indices)
            before = self.row
            self.row, req = self.advance(lambda stop: self.submit(pool[:1]))
            self.assertEqual(req['roleKeyChoice']['roleKeyChoiceSink'], before['sink'])
            self.assertEqual(req['roleKeyChoice']['daa'], before['virtual'])
            self.assertEqual(req['roleKeyChoice']['roleKeys'],
                             sorted([dict(transactionId=tx['verboseData']['transactionId'], signedHash=tx['verboseData']['hash'])
                                     for tx in pool], key=lambda row: row['transactionId']))
            history.append((before, self.row, req))
        self.assertEqual(self.calls, [point['sink'] for point, _, _ in history])
        accepted = self.fx.child([])
        for before, child, req in history:
            report = self.fleet.receipts(before, child, req, accepted)
            self.assertEqual(report['matchingSyncedPeers'], 8)
            self.assertEqual([item['state'] for item in report['transactions']].count('Accepted'), 1)
            self.assertFalse(report['resendAuthorized'])

    def test_single_role_key_keeps_signed_permit_when_second_arrives(self):
        first, = self.keys(3)
        def tick(stop):
            wire = prog.document(self.path)
            self.assertEqual(wire, dict(roleKeyChoiceSink=self.row['sink'], daa=self.row['virtual'],
                                        roleKeys=[dict(transactionId=first['verboseData']['transactionId'],
                                                       signedHash=first['verboseData']['hash'])]))
            self.keys(4, 3)
            self.assertFalse(stop())
            self.assertEqual(prog.document(self.path), wire)
            self.submit([first])
        self.row, _ = self.advance(tick)
        second, = self.keys(4)
        child, req = self.advance(lambda stop: self.submit([second]))
        self.assertEqual(req['roleKeyChoice']['roleKeys'][0]['transactionId'], second['verboseData']['transactionId'])
        self.assertEqual(child['parent'], self.row['sink'])

    def test_late_role_key_witness_is_pinned_across_passes(self):
        first, = self.keys(3)
        def tick(stop):
            self.keys(3, 4)
            self.assertFalse(stop())
            self.submit([first])
        self.row, _ = self.advance(tick)
        self.fx.nodes[0].pool = [fixtures.entry(4, tag='TB1KEY02', witness='abcd')]
        with self.assertRaisesRegex(ValueError, 'missing or changed deferred ROLE key'):
            self.advance(lambda stop: self.fail('replaced late original'))
        self.assertFalse((self.directory / f"request-{self.row['sink']}.json").exists())
        self.assertFalse(self.path.exists())

    def test_late_role_key_cannot_change_when_leaving_leaf(self):
        self.keys(3, 4)
        def tick(stop):
            self.fx.nodes[-1].pool = [fixtures.entry(5, tag='TB1KEY02')]
            self.assertFalse(stop())
            self.fx.nodes[-1].pool.clear()
            self.fx.nodes[0].pool.append(fixtures.entry(5, tag='TB1KEY02', witness='abcd'))
            stop()
        with self.assertRaisesRegex(ValueError, 'changed late ROLE key'):
            self.advance(tick)
        self.assertFalse(self.path.exists())

    def test_frozen_role_poll_still_requires_every_signed_hub_original(self):
        self.keys(3, 4)
        def tick(stop):
            self.fx.nodes[-1].pool = [fixtures.entry(4, tag='TB1KEY02')]
            self.keys(3, 5)
            stop()
        with self.assertRaisesRegex(ValueError, 'missing requested heartbeat'):
            self.advance(tick)
        self.assertFalse(self.path.exists())

    def test_oversize_role_never_falls_back_to_txid(self):
        self.keys(3, 4, 5, 6, 7)
        with self.assertRaisesRegex(ValueError, 'invalid ROLE key count'):
            self.advance(lambda stop: self.fail('issued a txid permit'))
        self.assertFalse(self.path.exists())
        self.assertFalse(list(self.directory.glob('request-*')))

    def test_live_arrival_does_not_expand_the_choice_or_reissue_it(self):
        self.keys(3, 4)
        def tick(stop):
            wire = self.path.read_bytes()
            late = self.keys(3, 4, 5)[-1]
            self.assertFalse(stop())
            self.assertEqual(wire, self.path.read_bytes())
            self.submit([late])
        with self.assertRaisesRegex(ValueError, 'one permitted ROLE key'):
            self.advance(tick)
        self.assertFalse(self.path.exists())
        self.assertFalse(list(self.directory.glob('expanded-*')))
        with self.assertRaisesRegex(ValueError, 'prior permit'):
            self.advance(tick)
        self.assertEqual(len(self.calls), 1)

    def test_role_key_choice_rejects_multiple_keys(self):
        keys = self.keys(3, 4)
        with self.assertRaisesRegex(ValueError, 'one permitted ROLE key'):
            self.advance(lambda stop: self.submit(keys))

    def test_role_key_choice_can_replace_only_a_cancelled_empty_pass(self):
        def tick(stop):
            if len(self.calls) == 1:
                self.keys(3, 4)
                self.assertTrue(stop())
                return
            self.gate_check()
            saved = prog.document(self.directory / f"replacement-{self.row['sink']}.json")
            self.assertEqual(saved['request']['roleKeyChoice'], prog.document(self.path))
            self.submit([fixtures.transaction(4, tag='TB1KEY02')])
        child, req = self.advance(tick)
        self.assertEqual(len(req['roleKeyChoice']['roleKeys']), 2)
        self.assertEqual(child['transactions'], 2)
        self.gate_check()

    def test_changed_role_key_witness_in_selected_body_is_refused(self):
        self.keys(3, 4)
        with self.assertRaisesRegex(ValueError, 'unexpected or changed'):
            self.advance(lambda stop: self.submit([fixtures.transaction(4, tag='TB1KEY02', witness='abcd')]))

    def test_missing_deferred_key_stops_before_the_next_permit(self):
        keys = self.keys(3, 4)
        self.row, _ = self.advance(lambda stop: self.submit(keys[:1]))
        self.keys()
        with self.assertRaisesRegex(ValueError, 'deferred ROLE key'):
            self.advance(lambda stop: self.fail('unexpected empty permit'))
        self.assertFalse(self.path.exists())

    def test_next_pass_requires_selected_key_acceptance_on_all_peers(self):
        keys = self.keys(3, 4)
        self.row, _ = self.advance(lambda stop: self.submit(keys[:1]))
        self.keys(4)
        receipt = prog.carrier.receipt
        def missing(reads, *args):
            if reads.peer is self.fx.nodes[-1]:
                return None
            return receipt(reads, *args)
        with patch.object(prog.carrier, 'receipt', missing), self.assertRaisesRegex(ValueError, 'ROLE key acceptance'):
            self.advance(lambda stop: self.submit(keys[1:]))

    def test_last_single_key_needs_acceptance_at_the_certificate(self):
        keys = self.keys(3, 4)
        self.row, _ = self.advance(lambda stop: self.submit(keys[:1]))
        self.keys(4)
        self.row, single = self.advance(lambda stop: self.submit(keys[1:]))
        self.assertEqual(len(single['roleKeyChoice']['roleKeys']), 1)
        self.fx.nodes[0].pool = [fixtures.entry(5, tag='TB1HCR01')]
        receipt = prog.carrier.receipt
        def missing(reads, start, sink, txid, signed):
            if txid == single['transactionId']:
                return None
            return receipt(reads, start, sink, txid, signed)
        with patch.object(prog.carrier, 'receipt', missing):
            with self.assertRaisesRegex(ValueError, 'missing selected ROLE key acceptance'):
                self.advance(lambda stop: self.submit([fixtures.transaction(5, tag='TB1HCR01')]))

    def test_single_role_receipts_checked_before_progress_after_interruption(self):
        checked = []
        for i, tag in enumerate(('TB1KEY02', 'TB1HCR01', 'TB1CHO01'), 3):
            self.fx.nodes[0].pool = [fixtures.entry(i, tag=tag)]
            self.row, req = self.advance(lambda stop: self.submit([fixtures.transaction(i, tag=tag)]))
            checked.append(req['transactionId'])
        self.keys()
        self.gate = passes.EmptyPass(self.path, self.row)
        receipt = prog.carrier.receipt
        def missing(reads, start, sink, txid, signed):
            if txid == checked[-1]:
                return None
            return receipt(reads, start, sink, txid, signed)
        with patch.object(prog.carrier, 'receipt', missing):
            with self.assertRaisesRegex(ValueError, 'direct ROLE handover acceptance'):
                self.advance(lambda stop: self.submit([]))
            self.row = self.fleet.fleet(synced=True)
            self.gate = passes.EmptyPass(self.path, self.row)
            with self.assertRaisesRegex(ValueError, 'direct ROLE handover acceptance'):
                self.advance(lambda stop: self.fail('must reconcile before ticking'))
            self.assertFalse((self.directory / f"request-{self.row['sink']}.json").exists())
        child, req = self.advance(lambda stop: self.submit([]))
        self.assertIsNone(req)
        self.assertEqual(child['parent'], self.row['sink'])

    def test_journal_movement_during_recovered_receipt_stops_before_proposal(self):
        key, = self.keys(3)
        self.row, _ = self.advance(lambda stop: self.submit([key]))
        self.keys()
        self.gate = passes.EmptyPass(self.path, self.row)
        self.row, _ = self.advance(lambda stop: self.submit([]))
        original = self.fleet.receipts
        def change(*args):
            report = original(*args)
            self.fx.recorded(dict(parent=self.row['sink'], sink='99'*64))
            return report
        with patch.object(self.fleet, 'receipts', change), self.assertRaisesRegex(ValueError, 'changed pass parent'):
            self.advance(lambda stop: self.fail('unexpected tick'))
        self.assertEqual(len(self.calls), 2)
        self.assertFalse(self.path.exists())

    def test_mixed_batch_still_requires_its_single_original_anchor(self):
        tx = self.keys(3)[0]
        self.fx.nodes[0].pool.append(fixtures.entry(4))
        def tick(stop):
            self.assertEqual(prog.document(self.path)['transactionId'], tx['verboseData']['transactionId'])
            self.submit([fixtures.transaction(4)])
        with self.assertRaisesRegex(ValueError, 'permit transaction absent'):
            self.advance(tick, lambda point: self.fleet.pending(point, anchor=tx['verboseData']['transactionId']))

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

    def test_role_late_submit_rechecks_original_permit_after_journal(self):
        keys = self.keys(3, 4)
        expected = f'{self.fx.blue + 1:0128x}'
        started = []
        def tick(stop):
            self.assertFalse(started, 'second clock advancement')
            self.assertFalse(stop())
            started.append((self.path.stat().st_ino, prog.document(self.path)))
            self.fx.recorded(dict(parent=self.row['sink'], sink=expected))

        def native_recheck(_):
            if not started or self.fx.sink == expected:
                return
            self.assertTrue(self.path.exists(), 'ROLE permit withdrawn before native final check')
            self.assertEqual((self.path.stat().st_ino, prog.document(self.path)), started[0])
            self.assertEqual(prog.read(self.gate.journal, private=True).hex(), self.row['sink'] + expected)
            self.fx.child([keys[0]])

        with patch.object(passes.time, 'sleep', native_recheck):
            child, req = self.advance(tick)
        self.assertEqual(child['sink'], expected)
        self.assertEqual(req['roleKeyChoice'], started[0][1])
        self.assertFalse(self.path.exists())

    def test_role_unconfirmed_timeout_withdraws_and_never_reopens(self):
        self.keys(3, 4)
        now = [0]
        def tick(stop):
            self.assertFalse(stop())
            self.fx.recorded(dict(parent=self.row['sink'], sink=f'{self.fx.blue + 1:0128x}'))
        def elapse(seconds):
            now[0] += seconds
        with patch.object(passes, 'time') as clock:
            clock.monotonic.side_effect = lambda: now[0]
            clock.sleep.side_effect = elapse
            with self.assertRaisesRegex(TimeoutError, 'unconfirmed submission on the original parent'):
                self.advance(tick)
        self.assertFalse(self.path.exists())
        self.assertGreaterEqual(now[0], 30)
        self.assertLess(now[0], 30.2)
        with self.assertRaisesRegex(ValueError, 'prior permit'):
            self.advance(lambda _: self.fail('reopened ROLE permit'))

    def test_role_child_pointer_change_during_wait_stops_without_retry(self):
        self.keys(3, 4)
        expected = f'{self.fx.blue + 1:0128x}'
        other = f'{self.fx.blue + 2:0128x}'
        ticks = []
        def tick(stop):
            self.assertFalse(stop())
            ticks.append(True)
            self.fx.recorded(dict(parent=self.row['sink'], sink=expected))

        def change_pointer(_):
            if ticks:
                self.fx.recorded(dict(parent=self.row['sink'], sink=other))

        with patch.object(passes.time, 'sleep', change_pointer):
            with self.assertRaisesRegex(ValueError, 'changed ROLE permit or submitted child'):
                self.advance(tick)
        self.assertEqual(len(ticks), 1)
        self.assertFalse(self.path.exists())
        self.assertEqual(prog.read(self.gate.journal, private=True).hex(), self.row['sink'] + other)


class BookingPhases(TestCase):
    def wait(self, phases, out):
        from unittest.mock import Mock
        audit = Mock()
        audit.booking_phase.side_effect = phases
        return passes.BookingWait(audit, dict(assignment='a'), dict(sink='s'), 10, out.append)

    def test_propagation_starts_at_the_first_original_only(self):
        out = []
        watch = self.wait([0,0,3,5,5,5],out)
        for t in (10, 22, 26, 41, 50):
            watch.observe(t)
        with self.assertRaisesRegex(TimeoutError, 'awaitRelay'):
            watch.observe(51)
        self.assertEqual([r['elapsedMs'] for r in out], [0,16000,31000])
        self.assertFalse(any(r['signingAuthorized'] or r['qualification'] for r in out))

    def test_no_lease_reset_or_phase_regression(self):
        watch = self.wait([0,1,3], [])
        watch.observe(10)
        watch.observe(88)
        with self.assertRaisesRegex(TimeoutError,'awaitConsentSignature'):
            watch.observe(90)
        watch = self.wait([4,2], [])
        watch.observe(11)
        with self.assertRaisesRegex(ValueError,'regressed'):
            watch.observe(12)

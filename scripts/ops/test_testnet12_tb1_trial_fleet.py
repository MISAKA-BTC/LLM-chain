"""Eight in-memory observers. No daemon, clock mutation, credentials or network."""
from contextlib import ExitStack
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_tb1_trial_progress as fixtures
import testnet12_tb1_trial_fleet as batch
import testnet12_tb1_ready_ledger as ledger

trial = batch.progress


def transaction(index, witness='1234', tag='TB1VSP03'):
    tx = fixtures.transaction(sequence=index, witness=witness)
    payload = {'TB1RDY03': fixtures.READY_PAYLOAD, 'TB1KEY02': fixtures.ROLE_PAYLOAD}.get(tag, tag.encode().hex()+'01')
    tx.update(subnetworkId=batch.LIFECYCLE, payload=payload, mass=25)
    tx['inputs'][0]['previousOutpoint']['index'] = index
    tx['verboseData'] = dict(transactionId=batch.carrier.transaction_hash(tx, identifier=True),
                             hash=batch.carrier.transaction_hash(tx))
    return tx


def entry(index, **kwargs):
    return dict(is_orphan=False, fee=1, transaction=transaction(index, **kwargs))


class TrialFleet(TestCase):
    def setUp(self):
        self.ids = ['hub', *(f'leaf{i}' for i in range(1, 8))]
        self.enterContext(patch.object(fixtures, 'IDS', self.ids))
        self.after = dict(network='devnet-1', genesis=fixtures.GENESIS, shortCourtProfile=False,
                          consensusParamsId='params', consensusScheduleId='schedule',
                          build=dict(privateIntegrationClock=True, privateIntegrationConfig=True))
        self.synced, self.blue, self.virtual, self.daa = True, 0, 1, 0
        self.parent, self.sink, self.blocks, self.groups = None, fixtures.GENESIS, {}, {}
        self.nodes = [fixtures.Observer(self, i) for i in range(8)]
        directory = Path(self.enterContext(TemporaryDirectory()))
        self.files = [directory/f'node-{i+1}.log' for i in range(8)]
        stack = self.enterContext(ExitStack())
        for path in self.files:
            path.write_text(f'[test-clock] isolated simulated wall clock starts at {fixtures.ORIGIN}; monotonic timers remain real\n')
        self.logs = [trial.ClockLog(stack, path) for path in self.files]
        self.checks = 0
        def check():
            self.checks += 1
            if self.checks > 100:
                raise TimeoutError('fixture limit')
        self.fleet = batch.Fleet(self.nodes, self.after, self.ids, self.logs, fixtures.ORIGIN, check)
        self.store([])
        self.before = self.child([])
        for i, peer in enumerate(self.nodes):
            peer.pool = [entry(3), entry(4)][::1 if i % 2 else -1]

    def store(self, pending):
        txs = [fixtures.transaction(coinbase=True, sequence=self.blue), *deepcopy(pending)]
        for tx in txs:
            tx['verboseData']['blockHash'] = self.sink
        accepted = 'a'*128
        if self.parent:
            parent = self.blocks[self.parent]
            self.groups[self.sink] = parent['verboseData']['transactionIds'][:]
            accepted = batch.carrier.chained(parent['header']['acceptedIdMerkleRoot'], self.groups[self.sink])
        self.blocks[self.sink] = dict(
            header=dict(hash=self.sink, blueScore=self.blue, daaScore=self.daa, timestamp=fixtures.ORIGIN+self.blue,
                        powAlgoId=8, parentsByLevel=[[self.parent]], acceptedIdMerkleRoot=accepted,
                        hashMerkleRoot=batch.carrier.root(
                            [bytes.fromhex(t['verboseData']['hash']) for t in txs], batch.carrier.BODY).hex()),
            verboseData=dict(hash=self.sink, selectedParentHash=self.parent, isChainBlock=True,
                             mergeSetBluesHashes=[], mergeSetRedsHashes=[],
                             transactionIds=[tx['verboseData']['transactionId'] for tx in txs]), transactions=txs)

    def child(self, txs):
        self.blue += 1
        self.parent, self.sink = self.sink, f'{self.blue:0128x}'
        self.daa, self.virtual = self.virtual, self.virtual+1
        self.store(txs)
        return self.fleet.fleet(synced=True)

    def test_private_pool_fresh_reads_and_lifetime(self):
        with self.fleet.observers():
            self.assertEqual(self.fleet.fleet(synced=True), self.before)
            with self.assertRaisesRegex(ValueError, 'already observing'), self.fleet.observers():
                self.fail()
            self.nodes[-1].epoch += 1
            with self.assertRaisesRegex(ValueError, 'import epoch'):
                self.fleet.fleet()
        self.assertIsNone(self.fleet._pool)

    def test_private_pool_drains_failed_batch(self):
        from threading import Barrier, Event
        barrier, done = Barrier(8, timeout=5), Event()
        def read(node):
            barrier.wait()
            if node is self.nodes[0]:
                raise ValueError('failed first reader')
            if node is self.nodes[-1]:
                done.set()
        with self.fleet.observers():
            with self.assertRaisesRegex(ValueError, 'failed first reader'):
                self.fleet._all(read)
            self.assertTrue(done.is_set())
            self.assertEqual(self.fleet._all(self.nodes.index), list(range(8)))
            with self.assertRaisesRegex(ValueError, 'overlapping'):
                self.fleet._read_all(lambda i: self.fleet._read_all(str, [i]), [0])

    def test_clock_needs_all_eight_and_import_epochs_remain_pinned(self):
        self.fleet.barrier(fixtures.ORIGIN)
        for path in self.files[:-1]:
            with path.open('a') as stream:
                stream.write('[private-historical-clock] requested_ms=1000010 observed_ms=1000010\n')
        with patch.object(batch.time, 'monotonic', side_effect=[0, 11]), self.assertRaisesRegex(TimeoutError, 'partial clock'):
            self.fleet.barrier(1000010)
        self.nodes[-1].epoch += 1
        with self.assertRaisesRegex(ValueError, 'import epoch'):
            self.fleet.fleet()

    def test_paid_pool_cannot_consume_sponsor_origins_or_change(self):
        from testnet12_tb1_edge_audit import SponsorAudit
        packets = [entry(3, tag='TB1RPL01')]
        tx = packets[0]['transaction']
        source = tx['inputs'][0]['previousOutpoint']
        inventory = {2: dict(authorized_sources=[dict(source, index=i) for i in range(46)])}
        sponsor = self.fleet.sponsor_audit = SponsorAudit(inventory, None)
        for node in self.nodes:
            node.pool = deepcopy(packets)
        archive = {}
        def refresh():
            row = batch._transaction(tx, tags=batch.PAID_TAGS)
            archive[row['transactionId']] = row
        self.fleet.refresh_paid = refresh
        self.fleet.pool_transaction = lambda t: archive[t['verboseData']['transactionId']]
        with self.assertRaisesRegex(ValueError, 'unapproved sponsor'):
            self.fleet.pending(self.before)
        self.assertEqual(len(archive), 1)
        self.assertFalse(sponsor.accepted)
        other = entry(47, tag='TB1RPL01')
        tx = other['transaction']
        for node in self.nodes:
            node.pool = [deepcopy(other)]
        self.assertEqual(len(self.fleet.pending(self.before)['transactions']), 1)
        sponsor.protected.update(trial.inputs(tx))
        with self.assertRaisesRegex(ValueError, 'unapproved sponsor'):
            self.fleet.pending(self.before)

    def test_missing_hub_arrival_and_partial_leaf_propagation(self):
        self.nodes[0].pool.pop()
        with self.assertRaises(batch.PendingPropagation):
            self.fleet.pending(self.before)
        self.nodes[0].pool.append(entry(3))
        self.nodes[-1].pool = []
        request = self.fleet.pending(self.before)
        self.assertEqual(len(request['transactions']), 2)
        for node in self.nodes:
            node.pool = []
        self.assertIsNone(self.fleet.pending(self.before))

    def test_different_witness_has_same_id_but_is_refused(self):
        self.nodes[3].pool[0] = entry(3, witness='abcd')
        self.assertEqual(self.nodes[3].pool[0]['transaction']['verboseData']['transactionId'],
                         transaction(3)['verboseData']['transactionId'])
        with self.assertRaisesRegex(ValueError, 'different signed'):
            self.fleet.pending(self.before)

    def test_orphan_conflicts_unknown_packets_and_unexpected_peer(self):
        leaf = self.nodes[5]
        for bad in (dict(entry(3), is_orphan=True), entry(3, tag='TB1KEY02'), entry(5, tag='OTHER000')):
            with self.subTest(tag=bad['transaction']['payload']), patch.object(leaf, 'pool', [bad]), self.assertRaises(ValueError):
                self.fleet.pending(self.before)
        leaf.links.append(self.ids[4])
        with self.assertRaisesRegex(ValueError, 'unexpected network peer'):
            self.fleet.pending(self.before)

    def test_whole_batch_is_rechecked_before_and_after_acceptance(self):
        expected = {t['verboseData']['transactionId']: t['verboseData']['hash'] for t in (transaction(3), transaction(4))}
        with self.assertRaisesRegex(ValueError, 'unexpected TB1'):
            self.fleet.pending(self.before, {})
        request = self.fleet.pending(self.before, expected)
        child = self.child([transaction(4), transaction(3)])
        included = self.fleet.inclusion(self.before, child, request)
        self.assertEqual(set(included['included']), set(expected))
        first = self.fleet.receipts(self.before, child, request, child)
        self.assertEqual([r['state'] for r in first['transactions']], ['IncludedAcceptanceUnconfirmed']*2)
        accepted = self.child([])
        second = self.fleet.receipts(self.before, child, request, accepted)
        self.assertEqual([r['state'] for r in second['transactions']], ['Accepted']*2)
        for row in second['transactions']:
            self.assertEqual(row['receipt']['acceptingBlock'], accepted['sink'])
            self.assertEqual(row['receipt']['sources'], [child['sink']])
        self.groups[accepted['sink']].pop()
        with self.assertRaisesRegex(ValueError, 'commitment'):
            self.fleet.receipts(self.before, child, request, accepted)

    def test_batch_shares_one_body_per_peer_but_rereads_live_tip_and_next_round(self):
        request = self.fleet.pending(self.before)
        child = self.child([transaction(3), transaction(4)])
        accepted = self.child([])
        calls = [self.enterContext(patch.object(p, 'call', wraps=p.call)) for p in self.nodes]
        for n in (1, 2):
            result = self.fleet.receipts(self.before, child, request, accepted)
            self.assertEqual([r['state'] for r in result['transactions']], ['Accepted']*2)
            for call in calls:
                rows = [c.args for c in call.call_args_list]
                self.assertEqual(rows.count(('getBlock', dict(hash=child['sink'], includeTransactions=True))), n)
                # Each of two sample() brackets pins the DAG twice. Two
                # further fresh sink checks come from the distinct receipts.
                self.assertEqual(sum(r[0]=='getBlockDagInfo' for r in rows), 6*n)

    def test_corrupt_last_peer_body_cannot_use_another_peers_index(self):
        request = self.fleet.pending(self.before)
        child = self.child([transaction(3), transaction(4)])
        accepted = self.child([])
        peer = self.nodes[-1]
        call = peer.call
        def changed(method, params=None):
            result = call(method, params)
            if method == 'getBlock' and params == dict(hash=child['sink'], includeTransactions=True):
                result = deepcopy(result)
                result['block']['transactions'][-1]['mass'] += 1
            return result
        with patch.object(peer, 'call', changed), self.assertRaisesRegex(ValueError,'signature hash'):
            self.fleet.receipts(self.before, child, request, accepted)

    def test_lane_cannot_change_the_cached_wire(self):
        request = self.fleet.pending(self.before)
        child = self.child([transaction(3), transaction(4)])
        accepted = self.child([])
        original = deepcopy(self.blocks)
        def mutate(tx):
            row = batch._transaction(tx)
            tx['verboseData']['blockHash'] = 'd'*128
            return row
        with patch.object(self.fleet, 'transaction', mutate), self.assertRaisesRegex(ValueError, 'lane modified'):
            self.fleet.receipts(self.before, child, request, accepted)
        self.assertEqual(original,self.blocks)

    def test_partial_batch_does_not_authorize_resend(self):
        tx = transaction(4)
        request = self.fleet.pending(self.before, anchor=tx['verboseData']['transactionId'])
        child = self.child([tx])
        later = self.child([])
        result = self.fleet.receipts(self.before, child, request, later)
        self.assertEqual(result['notIncluded'], [transaction(3)['verboseData']['transactionId']])
        self.assertEqual({r['state'] for r in result['transactions']}, {'NotIncluded', 'Accepted'})
        self.assertFalse(result['resendAuthorized'])

    def test_role_key_choice_requires_ordered_distinct_signed_originals_and_explicit_intent(self):
        for node in self.nodes:
            node.pool = [entry(i, tag='TB1KEY02') for i in (3, 4)]
        req = self.fleet.pending(self.before)
        rows = req['transactions']
        first, second = rows
        wire = batch.role_key_choice(self.before, rows)
        for invalid in (rows[::-1], [first, first], [first, dict(second, signedHash=first['signedHash'])],
                        [first, dict(second, signedHash='00'*64)]):
            with self.assertRaisesRegex(ValueError, 'ambiguous ROLE key'):
                batch.role_key_choice(self.before, invalid)
        self.assertEqual(batch.role_key_choice(self.before, rows[:1]), dict(wire, roleKeys=wire['roleKeys'][:1]))
        for other in ([], rows * 3, [first, dict(second, tag='TB1RDY03')]):
            self.assertIsNone(batch.role_key_choice(self.before, other))
        chosen = next(e['transaction'] for e in self.nodes[0].pool
                      if e['transaction']['verboseData']['transactionId'] == second['transactionId'])
        child = self.child([chosen])
        # A retained legacy batch with identical members still requires its anchor.
        with self.assertRaisesRegex(ValueError, 'permit transaction absent'):
            self.fleet.inclusion(self.before, child, req)
        for changed in (None, dict(wire, daa=True), dict(wire, roleKeyChoiceSink=child['sink']),
                        dict(wire, roleKeys=wire['roleKeys'][::-1]), dict(wire, transactionId=second['transactionId'])):
            with self.assertRaisesRegex(ValueError, 'different ROLE key'):
                self.fleet.inclusion(self.before, child, dict(req, roleKeyChoice=changed))

    def test_frozen_role_poll_checks_all_inputs_and_witnesses_before_defer(self):
        self.empty_session()
        self.nodes[0].pool = [entry(3, tag='TB1KEY02')]
        req = self.fleet.pending(self.before)
        anchor = req['transactionId']
        approved = {anchor: req['transactions'][0]}
        def poll():
            return self.fleet.pending(self.before, anchor=anchor, frozen_role=approved)
        self.nodes[-1].pool = [entry(3, tag='TB1KEY02', witness='abcd')]
        with self.assertRaisesRegex(ValueError, 'different signed'):
            poll()
        self.nodes[-1].pool = [entry(3)]
        with self.assertRaisesRegex(ValueError, 'conflicting batch inputs'):
            poll()
        self.nodes[-1].pool = [entry(4)]
        with self.assertRaises(batch.PendingPropagation):
            poll()
        self.nodes[-1].pool = [entry(4, tag='TB1KEY02')]
        self.assertEqual(len(poll()['transactions']), 2)
        with self.assertRaises(batch.PendingPropagation):
            self.fleet.pending(self.before)

    def test_single_role_key_checks_signed_hash_payload_and_legacy_anchor(self):
        self.empty_session()
        self.nodes[0].pool = [entry(3, tag='TB1KEY02')]
        req = self.fleet.pending(self.before)
        tx = self.nodes[0].pool[0]['transaction']
        with self.assertRaisesRegex(ValueError, 'ROLE key packet'):
            trial.is_role_key(dict(tx, payload=tx['payload'][:-2]))
        wire = batch.role_key_choice(self.before, req['transactions'])
        child = self.child([tx])
        for journal in (req, dict(req, roleKeyChoice=wire)):
            self.assertEqual(self.fleet.inclusion(self.before, child, journal)['included'], [req['transactionId']])
            changed = dict(journal, transactions=[dict(req['transactions'][0], signedHash='a'*128)])
            with self.assertRaises(ValueError):
                self.fleet.inclusion(self.before, child, changed)

    def test_ready_wire_requires_ordered_unique_originals_and_anchor(self):
        malformed_tx = transaction(3, tag='TB1RDY03')
        malformed_tx['payload'] = malformed_tx['payload'][:-2]
        malformed_tx['verboseData'] = dict(transactionId=batch.carrier.transaction_hash(malformed_tx, identifier=True),
                                           hash=batch.carrier.transaction_hash(malformed_tx))
        with self.assertRaisesRegex(ValueError, 'invalid common Ready packet'):
            batch._transaction(malformed_tx)
        rows = sorted([batch._transaction(transaction(i, tag='TB1RDY03')) for i in range(16)],
                      key=lambda row: row['transactionId'])
        anchor = rows[-1]['transactionId']
        wire = trial.ready_batch_permit(self.before, rows, anchor)
        self.assertEqual(len(wire['readyBatch']), 16)
        self.assertLessEqual(len(trial.canonical(wire)), 6144)
        for malformed in ([], rows[::-1], rows[:-1], [rows[-1]]*2,
                          [dict(rows[0], signedHash=rows[-1]['signedHash']), *rows[1:]],
                          [dict(rows[0], signedHash='0'*128), *rows[1:]]):
            with self.assertRaisesRegex(ValueError, 'Ready batch'):
                trial.ready_batch_permit(self.before, malformed, anchor)
        self.assertIsNone(trial.ready_batch_permit(self.before, [dict(rows[0], tag='TB1KEY02'), *rows[1:]], anchor))

    def test_ready_receipts_recheck_frozen_permit_and_anchor(self):
        for node in self.nodes:
            node.pool = [entry(i, tag='TB1RDY03') for i in (3, 4)]
        req = self.fleet.pending(self.before)
        rows = req['transactions']
        wire = trial.ready_batch_permit(self.before, rows, req['transactionId'])
        req['readyBatchPermit'] = wire
        child = self.child([e['transaction'] for e in self.nodes[0].pool])
        with self.assertRaisesRegex(ValueError, 'different Ready batch permit'):
            self.fleet.inclusion(self.before, child, {k: v for k, v in req.items() if k != 'readyBatchPermit'})
        other = rows[-1]['transactionId']
        for invalid in (None, dict(wire, daa=True), dict(wire, readyBatchSink=child['sink']),
                        dict(wire, transactionId=other), dict(wire, extra=1),
                        dict(wire, readyBatch=wire['readyBatch'][::-1]),
                        dict(wire, readyBatch=wire['readyBatch'][:1])):
            with self.assertRaisesRegex(ValueError, 'different Ready batch permit'):
                self.fleet.inclusion(self.before, child, dict(req, readyBatchPermit=invalid))
        accepted = self.child([])
        with self.assertRaisesRegex(ValueError, 'different Ready batch permit'):
            self.fleet.receipts(self.before, child, dict(req, transactionId=other), accepted)
        with self.assertRaisesRegex(ValueError, 'different Ready batch permit'):
            self.fleet.receipts(self.before, child, dict(req, transactions=[rows[0], dict(rows[1], tag='TB1KEY02')]), accepted)
        changed = [dict(rows[0], signedHash='a'*128), rows[1]]
        with self.assertRaisesRegex(ValueError, 'different Ready batch permit'):
            self.fleet.receipts(self.before, child, dict(req, transactions=changed), accepted)

    def retained_payments(self):
        points = {self.before['blue']: self.before}
        packets = {}
        for i in (4, 3):
            tx = transaction(i)
            parent = points[self.blue]
            request = self.fleet.pending(parent, anchor=tx['verboseData']['transactionId'])
            child = self.child([tx])
            points[self.blue] = child
            inclusion = self.fleet.inclusion(parent, child, request)
            packet = dict(selected=child, block=self.blocks[child['sink']], inclusion=inclusion,
                          details=[batch._transaction(tx)])
            packets[self.blue] = (packet, request)
            for peer in self.nodes:
                peer.pool = [entry(3)] if i == 4 else []
        last = self.child([])
        points[self.blue] = last
        return points, {n: (packet, self.fleet.receipts(points[n-1], points[n], request, last))
                        for n, (packet, request) in packets.items()}

    def test_selected_blue_gaps_preserve_direct_child(self):
        points,packets = self.retained_payments()
        for n,point in points.items():
            point['blue'] = n*7
            if n in packets:
                packets[n][0]['block']['header']['blueScore'] = n*7
        points = {n*7:p for n,p in points.items()}
        packets = {n*7:p for n,p in packets.items()}
        self.assertEqual([r[-1] for r in ledger._accepted(points,packets)],[False,True])
        with patch.dict(points[21],parent=points[7]['sink']),self.assertRaises(ValueError):
            list(ledger._accepted(points,packets))

    def test_retained_payments_reconcile_deferred_original(self):
        points, packets = self.retained_payments()
        self.assertEqual([row[-1] for row in ledger._accepted(points, packets)], [False, True])
        with self.assertRaisesRegex(ValueError, 'unresolved deferred'):
            list(ledger._accepted(points, {2: packets[2]}))
        missing, = [r for r in packets[2][1]['transactions'] if r['state'] == 'NotIncluded']
        missing['signedHash'] = 'a'*128
        with self.assertRaisesRegex(ValueError, 'changed signed original'):
            list(ledger._accepted(points, packets))

    def test_retained_payments_bind_accepting_child_and_commitment(self):
        points, packets = self.retained_payments()
        original = packets[3][1]['transactions'][0]['receipt']
        for key, value in [('acceptingBlock', points[2]['sink']), ('acceptedRoot', 'a'*128),
                           ('acceptingDaa', 99), ('acceptedCount', 1), ('sources', [])]:
            with self.subTest(key=key), patch.dict(original, {key: value}), self.assertRaisesRegex(ValueError, 'acceptance'):
                list(ledger._accepted(points, packets))
        with patch.dict(packets[2][1], matchingSyncedPeers=7), self.assertRaisesRegex(ValueError, 'eight-peer'):
            list(ledger._accepted(points, packets))
        with patch.dict(packets[3][0]['details'][0], inputs=['other:0']), self.assertRaisesRegex(ValueError, 'changed payment'):
            list(ledger._accepted(points, packets))

    def test_unplanned_body_and_replaced_request_are_refused(self):
        request = self.fleet.pending(self.before)
        child = self.child([transaction(3), transaction(4), transaction(5)])
        with self.assertRaisesRegex(ValueError, 'unexpected or changed'):
            self.fleet.inclusion(self.before, child, request)
        with self.assertRaisesRegex(ValueError, 'different batch parent'):
            self.fleet.receipts(self.before, child, dict(request, peers=list(reversed(self.ids))), child)

    def empty_session(self):
        for peer in self.nodes:
            peer.pool = []
        directory = self.files[0].parent.resolve()
        self.path = directory / 'heartbeat-permit.json'
        self.journal = self.path.with_suffix('.submitted-child')
        self.requests = directory / 'requests'
        self.requests.mkdir(mode=0o700)
        self.request = self.requests / f"request-{self.before['sink']}.json"
        return self.requests, self.path, self.before

    def recorded(self, child):
        self.journal.write_bytes(bytes.fromhex(child['parent'] + child['sink']))
        self.journal.chmod(0o600)

    def test_late_leaf_arrival_keeps_one_permit_then_rechecks_on_new_parent(self):
        args = self.empty_session()
        self.recorded(self.before)
        with self.fleet.empty_permit(*args) as watch:
            permit = self.path.stat()
            self.nodes[-1].pool = [entry(3)]
            self.assertIsNone(watch.poll())
            self.assertEqual(self.path.stat().st_ino, permit.st_ino)
            self.assertEqual(trial.document(self.path), dict(coinbaseOnlySink=self.sink, daa=self.virtual))
            child = self.child([])
            self.recorded(child)
            self.assertEqual(watch.poll(), child)
        self.assertFalse(self.path.exists())
        with self.assertRaises(batch.PendingPropagation):
            self.fleet.reconcile_empty(*args)
        self.nodes[0].pool = [entry(3), entry(4)]
        result = self.fleet.reconcile_empty(*args)
        self.assertEqual(result['state'], 'EmptyChildConfirmed')
        self.assertEqual(result['selected'], child)
        self.assertFalse(result['signingAuthorized'] or result['resendAuthorized'])
        self.assertEqual(result['pending'], self.fleet.pending(child))
        self.assertEqual(result['pending']['parent'], child['sink'])
        self.assertTrue(self.request.exists())
        self.assertFalse((self.requests / f"request-{child['sink']}.json").exists())

    def test_unchanged_parent_never_reopens_even_without_native_record(self):
        args = self.empty_session()
        with self.fleet.empty_permit(*args) as watch:
            self.nodes[0].pool = [entry(3)]
            self.assertIsNone(watch.poll())
            with self.assertRaisesRegex(ValueError, 'still active'):
                self.fleet.reconcile_empty(*args)
        result = self.fleet.reconcile_empty(*args)
        self.assertEqual(result['state'], 'Unresolved')
        self.assertIsNone(result['pending'])
        self.assertFalse(result['resendAuthorized'] or result['signingAuthorized'])
        self.nodes[0].pool = []
        with self.assertRaisesRegex(ValueError, 'prior request'), self.fleet.empty_permit(*args):
            self.fail('must not reissue a permit')
        self.assertFalse(self.path.exists())
        self.nodes[0].pool = [entry(3)]
        child = self.child([])
        with self.assertRaisesRegex(ValueError, 'native child record'):
            self.fleet.reconcile_empty(*args)
        self.recorded(child)
        self.assertEqual(self.fleet.reconcile_empty(*args)['selected'], child)

    def test_same_id_with_changed_signature_or_disappearing_original_stops(self):
        args = self.empty_session()
        with self.fleet.empty_permit(*args) as watch:
            self.nodes[-1].pool = [entry(3)]
            self.assertIsNone(watch.poll())
        self.nodes[-1].pool = []
        self.recorded(self.child([]))
        with self.assertRaisesRegex(ValueError, 'missing or changed'):
            self.fleet.reconcile_empty(*args)
        self.nodes[0].pool = [entry(3, witness='abcd')]
        with self.assertRaisesRegex(ValueError, 'changed late'):
            self.fleet.reconcile_empty(*args)
        self.assertFalse(self.path.exists())

    def test_transaction_attempt_is_never_an_empty_attempt(self):
        pending = self.fleet.pending(self.before)
        args = self.empty_session()
        trial.issue_once(self.request, pending)
        with self.assertRaisesRegex(ValueError, 'prior request'), self.fleet.empty_permit(*args):
            self.fail('must not replace transaction request')
        with self.assertRaisesRegex(ValueError, 'different empty permit request'):
            self.fleet.reconcile_empty(*args)
        self.assertEqual(trial.document(self.request), pending)
        self.assertFalse(self.path.exists())

    def test_incomplete_or_existing_native_record_blocks_empty_attempt(self):
        args = self.empty_session()
        tmp = self.path.with_suffix('.submitted-child.tmp')
        tmp.write_bytes(b'interrupted')
        with self.assertRaisesRegex(ValueError, 'incomplete native'), self.fleet.empty_permit(*args):
            self.fail('must preserve interrupted write')
        self.assertEqual(tmp.read_bytes(), b'interrupted')
        tmp.unlink()
        self.recorded(dict(parent=self.before['sink'], sink='f'*128))
        with self.assertRaisesRegex(ValueError, 'prior native'), self.fleet.empty_permit(*args):
            self.fail('must not replace prior submission')
        self.assertFalse(self.path.exists() or self.request.exists())

    def test_child_needs_exact_native_record_and_no_new_attempt(self):
        args = self.empty_session()
        with self.fleet.empty_permit(*args):
            child = self.child([])
            self.recorded(dict(child, sink='f'*128))
        with self.assertRaisesRegex(ValueError, 'native child record'):
            self.fleet.reconcile_empty(*args)
        self.recorded(child)
        self.synced = False
        self.assertIsNone(self.fleet.reconcile_empty(*args)['pending'])
        trial.issue_once(self.requests / f"request-{child['sink']}.json", dict(transactionId='f'*128))
        with self.assertRaisesRegex(ValueError, 'prior request'):
            self.fleet.reconcile_empty(*args)

    def test_nonempty_child_and_grandchild_are_not_empty_permit_receipts(self):
        args = self.empty_session()
        with self.fleet.empty_permit(*args):
            self.recorded(self.child([transaction(3)]))
        with self.assertRaisesRegex(ValueError, 'unexpected selected heartbeat child'):
            self.fleet.reconcile_empty(*args)
        self.recorded(self.child([]))
        with self.assertRaisesRegex(ValueError, 'unexpected selected heartbeat child'):
            self.fleet.reconcile_empty(*args)

    def test_arrival_before_grant_never_consumes_empty_attempt(self):
        args = self.empty_session()
        self.nodes[-1].pool = [entry(4)]
        with self.assertRaisesRegex(ValueError, 'pending transaction'), self.fleet.empty_permit(*args):
            self.fail('must wait for normal batch processing')
        self.assertFalse(self.path.exists() or self.request.exists())


class GenerationClock(TestCase):
    def setUp(self):
        self.next = dict(assignment='ab'*64, authority='ac'*64, certificateBlock='ad'*64, resultBlock='ae'*64,
                         keysRegistered=4, serviceFromDaa=457, serviceUntilExclusive=773)
        self.current = dict(roleDeadlineExclusiveDaa=457, assignment='13'*64, signingAuthorized=False,
                            stage='WaitingForService', successor=self.next)

    def check(self, selected, candidate):
        point = dict(daa=selected, virtual=candidate, sink='ad'*64, blue=915)
        view = dict(selectedTip=point['sink'], selectedTipBlueScore=point['blue'], nowDaa=selected,
                    currentGeneration=self.current)
        batch.check_generation_clock(point, view)

    def test_certificate_remains_valid_at_transition_to_start_review(self):
        self.check(456, 457)
        self.current['stage'] = 'RecheckSuccessorStart'
        self.check(457, 457)
        self.check(457, 458)
        with self.assertRaisesRegex(ValueError, 'premature'):
            self.check(456, 457)
        with self.assertRaisesRegex(ValueError, 'expired'):
            self.check(772, 773)

    def test_missed_deadline_cannot_be_extended_by_changing_the_candidate(self):
        self.current.update(stage='AwaitingCertificate', successor=None)
        self.check(455, 456)
        with self.assertRaisesRegex(ValueError, 'uncertified'):
            self.check(456, 457)
        with self.assertRaisesRegex(ValueError, 'changed selected'):
            self.check(457, 456)

    def test_recheck_requires_certification_and_distinct_successor(self):
        self.current['stage'] = 'RecheckSuccessorStart'
        for bad in (dict(authority=None), dict(keysRegistered=3), dict(refusal='blocked'),
                    dict(assignment=self.current['assignment']), dict(certificateBlock='00'*64)):
            with patch.dict(self.next, bad), self.assertRaisesRegex(ValueError, 'incomplete'):
                self.check(457, 458)
        for phase in ('CertificateExpired', 'RoleExpired', 'ScheduleRefused', 'SuccessorExpired', 'Unknown'):
            with patch.dict(self.current, stage=phase), self.assertRaisesRegex(ValueError, 'unavailable'):
                self.check(457, 457)


class JointObservation(TestCase):
    def test_never_reinterpret_a_mixed_joint_record(self):
        pair = dict(reports=[dict(blue=10), dict(blue=10)])
        self.assertEqual(ledger._joint_point(pair), pair['reports'][0])
        for name in ('joint', 'selected', 'jointTxid'):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, 'ambiguous joint'):
                ledger._joint_point({**pair, name: None})

    def test_common_joint_binds_all_peers_and_the_accepting_child(self):
        peers = list(range(8))
        selected = dict(sink='aa'*64, parent='bb'*64, blue=20, daa=10)
        joint = dict(genesis='cc'*64, peers=peers, importEpochs=[0]*8, selected=selected,
                     jointTxid='dd'*64, joint=dict(block=selected['parent'], exec={}, panel={}))
        snapshots = {p: dict(views={i: {} for i in peers}) for p in ('EXEC', 'PANEL')}
        def inspect(row):
            return ledger._joint_observation(row, dict(genesis=joint['genesis']), {}, {}, peers,
                {19: dict(sink=selected['parent']), 20: selected}, {19: (dict(block={}), {})}, snapshots, {}, {})
        with patch.object(ledger.publication, 'check_joint_body') as body, \
             patch.object(ledger.publication, 'check_retained_round') as check:
            self.assertEqual(inspect(joint)['transactionId'], joint['jointTxid'])
            body.assert_called_once()
            self.assertEqual(check.call_count, 16)
            for mismatch in (dict(peers=peers[::-1]), dict(genesis='ee'*64), dict(importEpochs=[1]*8),
                             dict(selected=dict(selected, parent='ff'*64)), dict(joint=dict(block='ee'*64))):
                with self.subTest(change=list(mismatch)), self.assertRaises(ValueError):
                    inspect(dict(joint, **mismatch))

from pathlib import Path
import json
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_tx_observations as tx


def h(i):
    return f'{i:0128x}'


class Peer:
    def __init__(self):
        self.tip = 6
        self.moved = False
        self.budget = dict(budget='a'*124+'ffff', finalId=h(90), issuedDaa=102, expiryDaa=200,
                           provisional=True, issued=100, consumed=5, reserved=17, invalidated=1, expired=0, unreserved=77)
        self.node = dict(importSessionAvailable=True, importSessionEpoch=9, importSessionPoint=h(1),
                         importSessionPhase='idle', pruningImportStable=True, genesisHash=h(1), consensusParamsId='b'*64)
        self.settlement = dict(profile=h(500), status='provisional', settled=dict(block=h(3), root=h(30)))
        self.metrics = dict(processMetrics=dict(residentSetSize=1000, diskIoReadPerSec=20.0, diskIoWritePerSec=5.5),
                            storageMetrics=dict(storageSizeBytes=3000))

    def call(self, method, args=None):
        if method == 'getBlockDagInfo':
            return dict(network='testnet-12', sink=h(self.tip), virtualDaaScore=100+self.tip, pruningPointHash=h(1))
        if method == 'getInfo':
            return dict(p2pId='node')
        if method == 'getPalwNodeStatus':
            return self.node
        if method == 'getBlock':
            block = args['hash']
            n = int(block, 16)
            header = dict(hash=block, daaScore=100+n, timestamp=1000*n, powAlgoId=[1, 6, 8, 8, 3, 9, 6][n],
                          version=3, gc2Extension=dict(securityParent=h(n-1)))
            kind = ['', 'REAL', 'LEGACY_HEARTBEAT', 'LEGACY_HEARTBEAT', '', 'FALLBACK', 'REAL'][n]
            return dict(block=dict(header=header, verboseData=dict(hash=block, isHeaderOnly=False, blockKind=kind, selectedParentHash=h(500))))
        if method == 'getPalwFenceSchedule':
            if args['view'] == 'exec-tx-live-claims':
                return dict(available=True, found=True, nowDaa=100+self.tip, viewJson=json.dumps(dict(
                    point=h(self.tip), profile=h(500), claims=[h(41)] if self.budget else [])))
            assert args['view'] == 'exec-tx-budget'
            tip, claim = args['key'].split('/')
            return dict(available=True, found=self.budget is not None, nowDaa=100+self.tip,
                        viewJson=json.dumps(dict(point=tip, claim=claim, budget=self.budget)))
        if method == 'getMoe3Position':
            return dict(model=args['model'], parent=args['parent'], settlement=self.settlement)
        if method == 'getMetrics':
            if self.moved:
                self.tip += 1
            return self.metrics
        raise AssertionError(method)


class ObservationTests(unittest.TestCase):
    def setUp(self):
        self.peer = Peer()
        self.rows = tx.history(self.peer, h(6), h(1), 5)
        self.series = dict(genesis=h(1), sink=h(5), profileChecked=True,
                           claims=[dict(claim=h(42), gc2Execution=dict(finalMarker=h(79), g14Block=h(2), finalDaa='104'))])

    def snapshot(self):
        return tx.sample(self.peer, [h(41)], (h(7), h(8)))

    def test_gc2_branch_budget_final_intervals_and_recovery(self):
        sample = self.snapshot()
        report = tx.summarize([sample], self.rows, self.series)
        self.assertEqual(report['finalIntervals'], [dict(daa=2, headerMs=2000)])
        self.assertEqual(report['terminalClaimBudgetTotals']['consumed'], 5)
        self.assertEqual(report['suffixBlocks'], 3)
        self.assertEqual(report['sampledPeaks']['residentSetSize'], 1000)
        stats = report['headerStats']
        self.assertEqual(stats['roleShares']['heartbeat'], .4)
        self.assertEqual(stats['maximumHeartbeatHeaderGapMs'], 1000)
        self.assertEqual(stats['recoverySequences'], [dict(firstRecoveryBlock=h(2), nextPalwOrExec=h(6), headerGapMs=4000)])
        self.assertEqual(stats['roleCounts'], dict(heartbeat=2, legacyPow=1, base=1, palw=1))
        self.assertEqual(stats['unknownRoleBlocks'], [])
        self.assertEqual(stats['recoveryScope'], 'HEADER_KINDS_ONLY')
        self.assertIsNone(report['observedTipBps'])
        self.assertEqual(report['qualifyingRuns'], 0)

    def test_base_attempts_require_a_real_header_to_close_the_gap(self):
        for algo in (6, 9):
            for kind in ('LEGACY_FLOOR', 'FALLBACK'):
                with self.subTest(algo=algo, kind=kind):
                    base = dict(self.rows[4], algo=algo, blockKind=kind, role=tx.ROLES[algo])
                    prefix = [self.rows[0], self.rows[3], base]
                    stats = tx.block_stats(prefix)
                    self.assertEqual(stats['openRecoveryStart'], h(5))
                    self.assertEqual(stats['recoverySequences'], [])
                    stats = tx.block_stats(prefix + [dict(self.rows[5], algo=9)])
                    self.assertEqual(stats['roleCounts'], dict(legacyPow=1, base=1, exec=1))
                    self.assertEqual(stats['recoverySequences'], [dict(firstRecoveryBlock=h(5), nextPalwOrExec=h(6), headerGapMs=1000)])
                    self.assertIsNone(stats['openRecoveryStart'])

    def test_incomplete_or_contradictory_roles_cannot_establish_recovery(self):
        for kind in (None, '', 'EXEC', 'LEGACY_HEARTBEAT', 'unknown'):
            rows = [dict(row) for row in self.rows]
            rows[4].update(role='exec', blockKind=kind)
            if kind is None:
                del rows[4]['blockKind']
            report = tx.summarize([self.snapshot()], rows)
            self.assertIn('continuousRecoveryRoles', report['unavailable'])
            self.assertEqual(report['headerStats']['unknownRoleBlocks'], [h(5)])
            self.assertEqual(report['headerStats']['recoverySequences'], [])
            self.assertEqual(report['qualifyingRuns'], 0)
        self.assertEqual(tx.observed_role(dict(algo=8, blockKind='REAL')), 'unknown')
        self.assertEqual(tx.observed_role(dict(algo=10, blockKind='EXEC')), 'round')
        self.assertEqual(tx.observed_role(dict(algo=8)), 'heartbeat')

    def test_default_history_records_kind_and_handles_old_peer_without_kind(self):
        self.assertEqual((self.rows[4]['blockKind'], self.rows[4]['role']), ('FALLBACK', 'base'))
        original = self.peer.call

        def old_peer(method, args):
            reply = original(method, args)
            del reply['block']['verboseData']['blockKind']
            return reply

        self.peer.call = old_peer
        rows = tx.history(self.peer, h(6), h(5), 1)
        self.assertEqual([r['role'] for r in rows], ['unknown', 'unknown'])
        with self.assertRaisesRegex(ValueError, 'missing RPC block kind'):
            tx.history(self.peer, h(6), h(5), 1, capture=True)

    def test_tx09_read_only_position_and_payment_snapshot(self):
        original = self.peer.call

        def read(method, args=None):
            if method == 'getUtxosByAddresses':
                self.assertEqual(args, dict(addresses=['dedicated']))
                return dict(entries=[dict(address='dedicated', outpoint=dict(transactionId=h(11), index=0),
                                          utxoEntry=dict(amount=4, blockDaaScore=99, isCoinbase=False))])
            if method == 'getPalwFenceSchedule' and args['view'] == 'moe3-market':
                return dict(available=True, found=True, viewJson=json.dumps(dict(
                    selectedBlock=h(self.peer.tip), model=h(7), kind='palwMoe3Market', creator='registered',
                    tradingAuthorized=True, tradeFeePayeesAdmitted=True, tradeBurnPermille=50, tradeCreatorPermille=0)))
            answer = original(method, args)
            if method == 'getMoe3Position':
                answer.update(quantityProfile='MOE3', decimals=8, root=h(22), balanceAtoms='4',
                              realSompi='12', virtualSompi='100', inventoryAtoms='5', holderAtoms='4', retiredAtoms='0',
                              issuedAtoms='9', seedFloorSompi='10', nextNonce='1')
            return answer

        self.peer.call = read
        row = tx.sample(self.peer, [], (h(7), h(8)), capture=True, destinations=['dedicated'])
        self.assertEqual(row['inventory']['claims'], [h(41)])
        self.assertEqual(row['budgets'][h(41)], self.peer.budget)
        self.assertLessEqual(row['readStartedNs'], row['observedMonotonicNs'])
        self.assertEqual(row['position']['balanceAtoms'], 4)
        self.assertEqual((row['position']['creator'], row['position']['virtualSompi']), ('registered', 100))
        self.assertEqual((row['position']['tradeBurnPermille'], row['position']['tradeCreatorPermille']), (50, 0))
        self.assertEqual(row['destinations']['dedicated'][0]['outpoint']['transactionId'], h(11))

    def test_capture_keeps_fallback_and_distinguishes_confirmed_absence(self):
        rows = tx.history(self.peer, h(6), h(5), 1, capture=True)
        self.assertEqual([r['blockKind'] for r in rows], ['FALLBACK', 'REAL'])
        self.peer.budget = None
        self.assertIn(h(41), self.snapshot()['missing'])
        before = tx.sample(self.peer, [h(41)], None, capture=True)
        self.assertEqual((before['budgets'], before['missing']), ({}, {}))
        original = self.peer.call

        def busy(method, args=None):
            if method == 'getPalwFenceSchedule':
                raise RuntimeError('budget reader busy')
            return original(method, args)

        self.peer.call = busy
        self.assertIn(h(41), tx.sample(self.peer, [h(41)], None, capture=True)['missing'])

    def test_removed_path_must_connect_observed_tip_to_canonical_suffix(self):
        rows = [dict(block=h(i)) for i in (1, 2, 3)]
        samples = [dict(tip=h(i)) for i in (1, 9, 3)]
        page = dict(removedChainBlockHashes=[h(9)], addedChainBlockHashes=[h(2), h(3), h(4)])
        self.peer.call = lambda method, args: page
        self.assertEqual(tx.removed_paths(self.peer, samples, rows)[h(9)]['added'], [h(2), h(3)])
        page['removedChainBlockHashes'].clear()
        with self.assertRaises(ValueError):
            tx.removed_paths(self.peer, samples, rows)

    def test_acceptance_requires_every_selected_block_and_unique_ids(self):
        pages = {}

        def page(blocks, ids):
            return dict(removedChainBlockHashes=[], addedChainBlockHashes=list(map(h, blocks)),
                        acceptedTransactionIds=[dict(acceptingBlockHash=h(b), acceptedTransactionIds=list(map(h, values)))
                                                for b, values in zip(blocks, ids)])

        def read(method, args):
            self.assertEqual(method, 'getVirtualChainFromBlock')
            return pages[args['startHash']]

        self.peer.call = read
        path = [h(1), h(2), h(3)]
        pages[h(1)] = page([2], [[7]])
        pages[h(2)] = page([3, 4], [[], [8]])
        self.assertEqual(tx.selected_acceptance(self.peer, path), page([2, 3], [[7], []])['acceptedTransactionIds'])
        pages[h(1)] = page([2], [[7, 6]])
        self.assertEqual(tx.selected_acceptance(self.peer, path, preserve_order=True)[0]['acceptedTransactionIds'], [h(7), h(6)])
        self.assertEqual(tx.selected_acceptance(self.peer, path)[0]['acceptedTransactionIds'], [h(6), h(7)])
        for bad in (page([], []), page([3], []), page([4], [[]]), page([3], [[7]]), page([3], [[8, 8]]),
                    dict(page([3], [[]]), removedChainBlockHashes=[h(2)])):
            pages[h(2)] = bad
            with self.assertRaises(ValueError):
                tx.selected_acceptance(self.peer, path)

    def test_missing_observations_cannot_appear_as_zero_or_qualification(self):
        self.peer.budget = None
        self.peer.settlement['status'] = 'safetyStop'
        self.peer.metrics['storageMetrics']['storageSizeBytes'] = 0
        self.series.update(clockMode='accelerated', dummyBlocks=True, forcedTicket=True)
        report = tx.summarize([self.snapshot()], self.rows, self.series)
        self.assertIsNone(report['terminalClaimBudgetTotals'])
        self.assertIsNone(report['suffixBlocks'])
        self.assertIsNone(report['sampledPeaks']['storageSizeBytes'])
        self.assertIn('execTxBudget', report['unavailable'])
        self.assertEqual(report['qualifyingRuns'], 0)
        self.assertEqual(report['status'], 'OBSERVATION_ONLY')

    def test_mature_issuance_is_not_a_final_timestamp(self):
        self.peer.budget['provisional'] = False
        self.assertEqual(tx.summarize([self.snapshot()], self.rows)['observedFinals'], [])
        self.peer.budget['provisional'] = True
        self.rows[2]['daa'] = 102
        report = tx.summarize([self.snapshot()], self.rows, self.series)
        self.assertIsNone(report['finalIntervals'][0]['headerMs'])

    def test_reject_mixed_snapshots_duplicate_budget_and_counter_errors(self):
        self.peer.moved = True
        with self.assertRaisesRegex(ValueError, 'generation moved'):
            self.snapshot()
        self.peer.moved = False
        self.peer.tip = 6
        with self.assertRaisesRegex(ValueError, 'duplicate permit source'):
            tx.sample(self.peer, [h(41), h(42)], None)
        self.peer.budget['consumed'] = 6
        with self.assertRaisesRegex(ValueError, 'nonconserving'):
            self.snapshot()

    def test_unchanged_tip_is_only_a_sampled_gap(self):
        last = self.snapshot()
        before = dict(last, observedMonotonicNs=last['observedMonotonicNs']-3_000_000_000)
        report = tx.summarize([before, last], self.rows)
        self.assertEqual(report['longestObservedUnchangedTipNs'], 3_000_000_000)
        self.assertEqual(report['observedTipBps'], 0)
        self.assertIn('networkRecoveryCause', report['unavailable'])
        self.rows[3]['timestampMs'] = 100
        self.assertIsNone(tx.block_stats(self.rows)['maximumHeaderGapMs'])

    def test_bounds_and_monotonic_samples(self):
        with self.assertRaisesRegex(ValueError, 'bounded history'):
            tx.history(self.peer, h(6), h(1), 4)
        last = self.snapshot()
        first = dict(last, tip=h(2), daa=102, observedMonotonicNs=last['observedMonotonicNs']-2_000_000_000)
        self.assertEqual(tx.summarize([first, last], self.rows)['observedTipBps'], 2)
        first['tip'] = h(99)
        self.assertIsNone(tx.summarize([first, last], self.rows)['observedTipBps'])
        self.series['sink'] = h(99)
        with self.assertRaisesRegex(ValueError, 'another branch'):
            tx.summarize([last], self.rows, self.series)


if __name__ == '__main__':
    unittest.main()

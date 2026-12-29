from copy import deepcopy
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from collect_paid_launch_evidence import check_restored_utxos, check_paid_award_link, check_paid_consumer_cuts, check_paid_court_collections
from collect_paid_launch_evidence import storage_growth, check_restored_market_fill, check_restored_seed
from check_moe3_award import check_trade


class PaidAwardEvidenceTests(unittest.TestCase):
    def test_legacy_market_binds_accepted_seed_to_stopped_and_restored_rows(self):
        expected = dict(model='1'*128, seedSompi=1000, pledgedSompi=1000, openedDaa=20, seededBy='a'*128)
        receipt = dict(model=expected['model'], amount=1000, state=dict(expected, present=True))
        cuts = [dict(seededMarket=expected.copy(), inventory=dict(legacyMarket=1)) for _ in range(5)]
        self.assertEqual(check_restored_seed(receipt, cuts), expected)
        for cut in cuts:
            for field, value in [('model', '2'*128), ('seedSompi', 999), ('pledgedSompi', 998),
                                 ('seededBy', 'b'*128), ('openedDaa', 19)]:
                with self.subTest(field=field), patch.dict(cut['seededMarket'], {field:value}), self.assertRaises(ValueError):
                    check_restored_seed(receipt, cuts)

    def test_each_restored_fill_matches_original_lp_and_miner_purchase(self):
        model, terminal = 'a'*128, 'b'*128
        award = dict(model=model, marketTerminal=terminal, coinbaseSompi=100, panelSompi=5, bftSompi=5,
                     lpCashSompi=20, purchaseSompi=70, grossAtoms='700', lpAtoms='200', minerAtoms='500')
        before = dict(inventory=1000, holders=0, retired=0, issued=1000, realCash=25, virtualCash=5,
                      seedFloor=0, minerPosition=0)
        after = dict(before, realCash=115, inventory=500, holders=500, minerPosition=500)
        observation = dict(award=award, marketTransition=dict(block=terminal, afterCarriage=dict(parent=terminal),
                           before=before, after=after), allocation=check_trade(before, after, award))
        rows = [dict(economic={key:award[key] for key in ('model', 'marketTerminal', 'lpAtoms', 'minerAtoms')})
                for _ in range(4)]
        check_restored_market_fill(observation, rows)
        for row in rows:
            for key, value in [('model', terminal), ('marketTerminal', model), ('lpAtoms', '201'), ('minerAtoms', '499')]:
                with self.subTest(key=key), patch.dict(row['economic'], {key:value}), self.assertRaises(ValueError):
                    check_restored_market_fill(observation, rows)

    def test_direct_wallet_fill_and_reopen_preserve_nonce_bond_and_original_owner(self):
        owner, terminal = 'a'*128, 'b'*128
        award = dict(model='c'*128, marketTerminal=terminal, coinbaseSompi=103, panelSompi=5, bftSompi=5,
                     lpCashSompi=20, purchaseSompi=73, grossAtoms='4', lpAtoms='1', minerAtoms='3',
                     positionDestination='wallet', positionRecipient=owner)
        before = dict(realCash=10, virtualCash=9990, inventory=600, retired=3, holders=17, issued=620,
                      seedFloor=3, minerPosition='7', positionRecipient=owner, walletNonce='8', walletAtoms='10')
        after = dict(before, realCash=103, inventory=597, holders=20, walletAtoms='13')
        allocation = check_trade(before, after, award)
        self.assertEqual(allocation['minerAtoms'], '3')
        for bad in [dict(walletAtoms='16'), dict(minerPosition='10'), dict(walletNonce='9'),
                    dict(positionRecipient='d'*128), dict(walletAtoms=None)]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                check_trade(before, dict(after, **bad), award)
        observation = dict(award=award, marketTransition=dict(block=terminal, afterCarriage=dict(parent=terminal),
                           before=before, after=after), allocation=allocation)
        rows = [dict(economic=award.copy()) for _ in range(4)]
        check_restored_market_fill(observation, rows)
        for row in rows:
            with patch.dict(row['economic'], positionRecipient='e'*128), self.assertRaises(ValueError):
                check_restored_market_fill(observation, rows)

    def test_odd_coinbase_rounding_and_seed_floor(self):
        award = dict(coinbaseSompi=101, panelSompi=5, bftSompi=5, lpCashSompi=20,
                     purchaseSompi=71, grossAtoms='702', lpAtoms='197', minerAtoms='505')
        before = dict(realCash=25, virtualCash=5, inventory=1000, retired=0, holders=0,
                      issued=1000, seedFloor=25, minerPosition=0)
        after = dict(before, realCash=116, inventory=495, holders=505, minerPosition=505)
        result = check_trade(before, after, award)
        self.assertEqual(result['minerPurchaseSompi'], 51)
        with self.assertRaisesRegex(ValueError, 'parent quote'):
            check_trade(before, after, dict(award, lpAtoms='200', minerAtoms='502'))
        with self.assertRaisesRegex(ValueError, 'seed floor'):
            check_trade(dict(before, seedFloor=26), dict(after, seedFloor=26), award)
        with self.assertRaisesRegex(ValueError, 'POSITION balance'):
            check_trade(dict(before, minerPosition=1), dict(after, minerPosition=506), award)

    def test_restart_preserves_allocation_interval_and_resets_counter_interval(self):
        def cut(tip, boot, count, allocation):
            return dict(tip=tip, nodes=[dict(peer=boot + str(i), dataDirectory=dict(device=7, inode=i+300),
                         managedAllocatedBytes=allocation+i, processedBlocks=count, processedTransactions=count*2)
                         for i in range(3)])
        first = cut('final', 'old', 200, 1000)
        reopen = cut('reopen', 'new', 1, 1300)
        end = cut('settled', 'new', 4, 1100)
        rows = storage_growth(first, end, reopen)
        self.assertEqual([r['managedAllocationDeltaBytes'] for r in rows], [100]*3)
        self.assertEqual([(r['processedBlocks'], r['processedTransactions'], r['counterStartTip']) for r in rows],
                         [(3, 6, 'reopen')]*3)
        with self.assertRaisesRegex(ValueError, 'peer set changed'):
            storage_growth(first, end)
        reopen['nodes'].reverse()
        with self.assertRaisesRegex(ValueError, 'directories differ'):
            storage_growth(first, end, reopen)

    def setUp(self):
        self.final = dict(claim='claim', work='work', attempt='attempt', genesis='genesis',
                          close='close', slot=4, state=dict(workOwner='claim', attemptOwner='claim'))
        self.packet = dict(result=dict(claim='claim', work='work'), close='close', attempt='attempt',
                           reservation='reservation')
        self.observation = dict(
            award=dict(claim='claim', work='work', attempt='attempt', genesisHash='genesis',
                       reservation='reservation', source='source', awardBlock='award', coinbaseSompi=20),
            funding=dict(close='close', slot=4, sourceBlock='source', awardBlock='award', allocatedSompi=20),
        )

    def test_restored_utxos_match_the_stopped_commitment(self):
        ledger = dict(utxoRows=17, multiset='ab' * 64)
        cut = dict(ledger, tip='tip', stateRoot='root', allUtxoRowsSha3_512='ce' * 64)
        check_restored_utxos(ledger, cut, cut, 'tip', 'root')
        different = dict(cut, multiset='dc' * 64)
        for fresh, reopened in ((different, cut), (cut, different), (different, different)):
            with self.assertRaisesRegex(ValueError, 'settled cut'):
                check_restored_utxos(ledger, fresh, reopened, 'tip', 'root')

    def test_matching_funding_reference(self):
        check_paid_award_link(self.final, self.packet, self.observation)

    def test_other_final_work(self):
        self.packet['result']['work'] = 'other-work'
        with self.assertRaisesRegex(ValueError, 'Final rights'):
            check_paid_award_link(self.final, self.packet, self.observation)

    def test_spliced_funding_evidence(self):
        for field, wrong in [('close', 'other-close'), ('slot', 5), ('sourceBlock', 'other-source'),
                             ('awardBlock', 'other-award'), ('allocatedSompi', 19)]:
            with self.subTest(field=field):
                observation = deepcopy(self.observation)
                observation['funding'][field] = wrong
                with self.assertRaisesRegex(ValueError, 'funded award reference'):
                    check_paid_award_link(self.final, self.packet, observation)


class PaidConsumerCutTests(unittest.TestCase):
    def setUp(self):
        self.final = dict(claim='claim', work='work', close='close', selectedChild='final-child',
                          state=dict(point='final-parent', daa=130, stateRoot='final-root', carriageSha256='final-sha'))
        self.replay = dict(point='pending-parent', daa=120, stateRoot='pending-root', carriageSha256='pending-sha')

        def cut(stage):
            point, child, root = stage + '-parent', stage + '-child', stage + '-root'
            opening = dict(point=point, sink=child, committedRoot=stage + '-commitment', carriage=dict(parent=point, root=root, sha256=stage + '-sha'), execClose='close')
            row = dict(point=point, claim='claim', work='work', replayVerified=False, workOwner=None, attemptOwner=None)
            return dict(selectedChild=child, opening=opening, consumers=row)

        self.before, self.after = cut('pending'), cut('final')
        self.before['consumers'].update(dict.fromkeys(('gateCertified', 'certifiedPayment', 'roundFinal', 'execCredited',
                                                       'workPaid', 'execSettled', 'fundingTemplate', 'marketAward'), False))
        self.after['consumers'].update(replayVerified=True, workOwner='claim', attemptOwner='claim')
        self.certificates = deepcopy(self.after['opening'])

    def check(self):
        check_paid_consumer_cuts(self.final, self.replay, self.certificates, self.before, self.after)

    def test_same_work_was_unused_then_owned(self):
        self.check()

    def test_rejects_early_payment_and_rights(self):
        for key, value in [('workPaid', True), ('marketAward', True), ('attemptOwner', 'claim')]:
            with self.subTest(key=key):
                with patch.dict(self.before['consumers'], {key: value}), self.assertRaisesRegex(ValueError, 'before Replay'):
                    self.check()

    def test_rejects_unrelated_work_parent_and_owner(self):
        for target, key in [(self.before['consumers'], 'work'), (self.before['opening']['carriage'], 'parent'),
                            (self.before['opening']['carriage'], 'sha256'), (self.after['consumers'], 'attemptOwner'), (self.certificates, 'committedRoot')]:
            with self.subTest(key=key):
                with patch.dict(target, {key: 'other'}), self.assertRaises(ValueError):
                    self.check()


class LateOpeningTests(unittest.TestCase):
    def test_bind_the_signed_opening_to_the_held_claim_at_the_paid_cut(self):
        from pruned_launch_handoff import check_late_opening
        held = dict(claim='a'*128, jobPin='b'*128, traceRoot='c'*128, producerBond='producer', retentionOwed=True, bytes=(16 << 20) + 1)
        tip = 'd'*128
        opening = dict(claim=held['claim'], traceRoot=held['traceRoot'], jobPin=held['jobPin'], tip=tip,
                       requestedDaa=250, producerBond='producer', requesterBond='reader', readerDistinctFromProducer=True,
                       interval=0, answerBytes=100, openingBytes=200, evidenceKind='signed-fpa1-interval-v1', negotiatedProtocol=108,
                       answerSha3_512='f'*128)
        check_late_opening(opening, held, tip)
        for field, wrong in [('tip', 'e'*128), ('claim', 'e'*128), ('traceRoot', 'e'*128), ('jobPin', 'e'*128),
                             ('producerBond', 'other'), ('requesterBond', 'producer'), ('readerDistinctFromProducer', False),
                             ('evidenceKind', 'local'), ('answerBytes', 0), ('openingBytes', 0), ('requestedDaa', False), ('negotiatedProtocol', 104)]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                check_late_opening(dict(opening, **{field: wrong}), held, tip)
        small = dict(held, bytes=16 << 20, sha3_512='f'*128)
        capture = dict(opening, evidenceKind='signed-fpc1-interval-v1', answerBytes=small['bytes'])
        check_late_opening(capture, small, tip)
        for field, wrong in [('evidenceKind', opening['evidenceKind']), ('answerBytes', small['bytes'] - 1),
                             ('answerSha3_512', 'e'*128)]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                check_late_opening(dict(capture, **{field: wrong}), small, tip)


class StoppedPaidHandoffTests(unittest.TestCase):
    def test_publish_only_clean_matching_parent_cut(self):
        import json
        from tempfile import TemporaryDirectory
        from types import SimpleNamespace
        from unittest.mock import Mock, patch
        from paid_live_launch import stopped_handoff

        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            trial = root / 'paid-final'
            trial.mkdir()
            (root / 'clock').mkdir()
            for i in range(3):
                path = root / f'db-{i}/net/datadir/meta'
                path.mkdir(parents=True)
                (path / 'CURRENT').touch()
            exits_path = root / 'clock/peer-exits.json'
            exits = {f'peer-{i}': dict(exitCode=0, forced=False) for i in range(3)}
            exits_path.write_text(json.dumps(exits))
            paid = SimpleNamespace(job={}, work=root, data_root=root, deadline=100, check=Mock())
            final = dict(result=dict(claim='claim', genesis='genesis'), launch=dict(awardBlock='award', selectedTip='tip'))
            observed = dict(selectedTip='tip', carriage=dict(parent='parent', root='parent-root', bytes=123),
                            award=dict(claim='claim', awardBlock='award', genesisHash='genesis', consensusParamsId='rules'))
            (trial / 'settlement.json').write_text(json.dumps(observed))
            report = dict(selectedTip='tip', matchingPeers=3, utxoRows=4,
                          settlementParent=dict(parent='parent', root='changed'),
                          handoff=dict(profile='fow1-paid-qf1-v1', tip='tip', claim='claim', awardBlock='award', genesis='genesis', consensusParamsId='rules',
                                       stateRoot='applied-tip-root'))
            with patch('paid_live_launch.subprocess.check_output', return_value=json.dumps(report)):
                with self.assertRaisesRegex(ValueError, 'differs from settlement'):
                    stopped_handoff(paid, final, 'reader')
            self.assertFalse((trial / 'stopped.json').exists())
            report['settlementParent']['root'] = 'parent-root'
            with patch('paid_live_launch.subprocess.check_output', return_value=json.dumps(report)) as reader:
                exits['peer-1']['forced'] = True
                exits_path.write_text(json.dumps(exits))
                with self.assertRaisesRegex(ValueError, 'three clean node exits'):
                    stopped_handoff(paid, final, 'reader')
                reader.assert_not_called()
                exits['peer-1']['forced'] = False
                exits_path.write_text(json.dumps(exits))
                stopped_handoff(paid, final, 'reader')
            self.assertEqual(json.loads((trial / 'stopped.json').read_text()), report)

class PaidCourtEvidenceTests(unittest.TestCase):
    def setUp(self):
        self.receipt = dict(judgement='a'*128, claim='b'*128, model='c'*128, plan='d'*128, fundingBond='lot-owner',
                            acceptedDaa=912, firstLotIndex=1, firstLotSequence=2, collectedSompi=100,
                            finderAllocationSompi=49, initialBurnSompi=51)
        self.duty = dict(stage='prosecute', claim=self.receipt['claim'], genesis='g', accepted='3'*128,
                         submitted='4'*128, selectedChild='5'*128, state=dict(courtCollection=self.receipt, collectedSompi=100, committedRoot='6'*128))
        self.cuts = [dict(courtCollections=[dict(self.receipt)], inventory={'courtCollection':1}) for _ in range(5)]

    def check(self):
        return check_paid_court_collections([self.duty], 'g', '1'*128, self.cuts)

    def test_same_judgement_in_all_five_cuts(self):
        self.assertEqual(self.check()[0]['receipt'], self.receipt)

    def test_rejects_same_count_with_another_judgement_or_split(self):
        for cut in self.cuts:
            for changed in (dict(judgement='f'*128), dict(finderAllocationSompi=50, initialBurnSompi=50),
                            dict(fundingBond='another-owner'), dict(firstLotSequence=3), dict(firstLotIndex=True)):
                cut['courtCollections'] = [dict(self.receipt, **changed)]
                with self.assertRaisesRegex(ValueError, 'differs from accepted prosecution'):
                    self.check()
            cut['courtCollections'] = [dict(self.receipt)]

    def test_rejects_missing_origin_or_another_network(self):
        with self.assertRaisesRegex(ValueError, 'missing accepted'):
            check_paid_court_collections([], 'g', '1'*128, self.cuts)
        self.duty['genesis'] = 'other'
        with self.assertRaisesRegex(ValueError, 'another trial'):
            self.check()


class PaidGateCLotTests(unittest.TestCase):
    def setUp(self):
        self.lot = dict(claim='a'*128, model='b'*128, verifier='c'*128, owner='d'*128,
                        fundingBond='(' + 'e'*128 + ', 0)', index=0, sequence=4, held=True,
                        remainingSompi=31, liabilityUntilDaa=None)
        state = dict(gateCLot=self.lot, gateCLotSompi=31, attestorLockSompi=31, positiveAttestation=True, drawn=True, attested=True,
                     claim=self.lot['claim'], committedRoot='f'*128)
        self.duty = dict(stage='attest', genesis='1'*128, submitted='2'*128, accepted='3'*128,
                         selectedChild='4'*128, claim=self.lot['claim'], card=2, state=state)
        self.cuts = [dict(inventory=dict(gateCLot=1), gateCLots=[deepcopy(self.lot)]) for _ in range(5)]

    def check(self, duties=None):
        from collect_paid_launch_evidence import check_paid_gate_c_lots
        return check_paid_gate_c_lots([self.duty] if duties is None else duties, self.duty['genesis'], self.cuts)

    def test_original_lot_at_source_and_four_restoration_cuts(self):
        self.assertEqual(self.check()[0]['lot'], self.lot)
        for cut in self.cuts:
            for field, changed in [('claim', '5'*128), ('model', '6'*128), ('verifier', '7'*128), ('owner', '8'*128),
                                   ('fundingBond', '(other, 0)'), ('index', 1), ('sequence', 3), ('held', False),
                                   ('remainingSompi', 32), ('liabilityUntilDaa', 100)]:
                with self.subTest(field=field), patch.dict(cut['gateCLots'][0], {field: changed}), self.assertRaises(ValueError):
                    self.check()

    def test_duplicate_funding_or_actor_reference_rejected(self):
        cut = self.cuts[-1]
        cut['inventory']['gateCLot'] = 2
        for extra in [dict(self.lot, claim='9'*128, verifier='8'*128), dict(self.lot, index=1)]:
            cut['gateCLots'] = [deepcopy(self.lot), extra]
            with self.assertRaisesRegex(ValueError, 'duplicate Gate C'):
                self.check()
        with self.assertRaisesRegex(ValueError, 'duplicate Gate C'):
            self.check([self.duty, dict(self.duty, submitted='5'*128)])

    def test_count_or_acceptance_mismatch_rejected(self):
        with patch.dict(self.cuts[0]['inventory'], gateCLot=2), self.assertRaises(ValueError):
            self.check()
        for field, changed in [('claim', '5'*128), ('gateCLotSompi', 7), ('drawn', False), ('attested', False),
                               ('attestorLockSompi', 32), ('positiveAttestation', False)]:
            with patch.dict(self.duty['state'], {field: changed}), self.assertRaises(ValueError):
                self.check()

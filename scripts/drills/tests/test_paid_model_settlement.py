"""Only verifies the diagnostic reader. Synthetic rows never qualify a run."""
from copy import deepcopy
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_model_settlement as reader
from paid_model_settlement import observe_series, reconcile


def h(i):
    return f'{i:0128x}'


class Settlement(unittest.TestCase):
    def setUp(self):
        nodes = [dict(peer=str(i)) for i in range(4)]
        cp = dict(genesis=h(1), block=h(2), daa=211, parentDaa=210, parent=h(3), palwCommitment=h(4), parentStateRoot=h(5))
        self.view = dict(checkpoint=cp, nodes=nodes)
        self.model = h(8)
        self.q = dict(genesis=h(1), sink=h(2), stateParent=h(3), stateRoot=h(4), innerStateRoot=h(5),
                      stateParentDaa='210', profileChecked=True, seriesAuthorityPresent=True,
                      seriesManifest=h(6), claims=[], seriesJobs=[])
        proof = dict(genesis=h(1))
        self.reviews = {self.model: dict(peers=[dict(node=n['peer']) for n in nodes],
                                        outcome='four_node_award_overlap', evidence=proof)}
        for i, name in enumerate(('first', 'second')):
            a = dict(claim=h(10+i), model=h(8), execClose=h(20+i), reservation=h(30+i), slot=i,
                     execCertificate=h(40+i), registrationTx=h(210+i), canonicalAttempt=h(50+i), approval=h(60+i), finalMarker=h(70+i),
                     inventory=h(80), descriptor=h(81), finalDaa=60+i, award=h(90+i), awardDaa=78+i,
                     original=h(100+i), source=h(110+i), work=h(150+i), outpoint=dict(transactionId=h(200+i), index=0),
                     awardBlue=160+i, sourceValue=99,
                     economics=dict(coinbase=99, purchase=72, lpCash=19, panelSompi=4, bftSompi=4,
                                    custody=dict(fundedRewardSompi=99, outputRemainderSompi=0)))
            proof[name] = a
            self.q['seriesJobs'].append(dict(index=i, claim=a['claim'], slot=i, reservation=a['reservation'],
                close=a['execClose'], registrationTxHash=a['registrationTx'], certificate=a['execCertificate'], status='awarded'))
            position = dict(issuedAtoms='60', inventoryAtoms='30', holderAtoms='28', retiredAtoms='2', ownerAtoms='22')
            settlement = dict(ticketConsumed=True, sourceBlock=a['source'], marketTerminalBlock=h(120+i),
                              maturityDaa='200', maturityBlock=h(130+i), minerAtoms='11', lpAtoms='3', grossAtoms='14',
                              position=position, serviceDebitSompi='8', marketReserveDebitSompi='91')
            execution = dict(modelClass=h(8), modelRoot=h(80), decoder=h(81), g14Block=a['approval'],
                             finalMarker=a['finalMarker'], finalDaa=str(a['finalDaa']), canonicalAttempt=a['canonicalAttempt'],
                             executionContext=h(140+i), workKey=a['work'])
            self.q['claims'].append(dict(claim=a['claim'], gc2Execution=execution, gc2Settlement=settlement,
                gc2Reward=dict(status='marketFilled', certificateId=h(160+i)), awardSompi='99', positionAtoms='11',
                marketTerminal=h(120+i), awardBlock=a['award'], originalBlock=a['original'], status='awarded', payout=h(180)))

    def check(self, other=None):
        run = (h(6), [self.model]*2, [self.q]*3+[self.q if other is None else other])
        return reconcile(self.view, [run], self.reviews)

    def test_one_miss_never_substitutes_for_a_verified_award(self):
        self.q['claims'].pop()
        self.q['seriesJobs'][1] = dict(index=1, status='missRecorded')
        run = (h(6), [self.model]*2, [self.q]*4)
        result = observe_series(self.view, [run])
        self.assertEqual(result['observedClaims'], [h(10)])
        self.assertEqual(result['settlement'], 'NOT_CHECKED')
        self.assertFalse(result['qualification'])
        self.assertNotIn('settledClaims', result)
        with self.assertRaises(ValueError):
            self.check()

    def test_unsubmitted_and_local_markers_never_prove_a_loss_or_settlement(self):
        run = (h(6), [self.model]*2, [self.q]*4)
        self.q['claims'].pop()
        for status in ('missingOriginal', 'expiryRecorded', 'missRecorded'):
            self.q['seriesJobs'][1] = dict(index=1, status=status)
            result = observe_series(self.view, [run])
            self.assertEqual(result['jobOutcomes'][1], dict(series=h(6), index=1, status=status))
            self.assertEqual({k: v for k, v in result['jobStatusCounts'].items() if v}, {'awarded': 1, status: 1})
            self.assertEqual(result['settlement'], 'NOT_CHECKED')
            self.assertNotIn('settledClaims', result)
        for status in ('awaitingOriginal', 'awaitingAward'):
            self.q['seriesJobs'][1] = dict(index=1, slot=1, claim=h(11), reservation=h(31), status=status)
            claim = dict(claim=h(11), status=status)
            if status == 'awaitingAward':
                claim.update(originalBlock=h(101))
            self.q['claims'] = [self.q['claims'][0], claim]
            result = observe_series(self.view, [run])
            self.assertEqual(result['jobStatusCounts'][status], 1)
            self.assertEqual(result['jobStatusCounts']['unawardedReservationReleased'], 0)
            self.assertEqual(result['jobStatusCounts']['missRecorded'], 0)
            self.assertFalse(result['qualification'])

    def test_release_is_bound_to_selected_parent_and_cannot_also_be_an_award(self):
        run = (h(6), [self.model]*2, [self.q]*4)
        status = 'unawardedReservationReleased'
        self.q['seriesJobs'][1]['status'] = status
        release = dict(claim=h(11), originalBlock=h(101), reservation=h(31), status=status,
                       expiresAt='210', releasedSompi='0')
        self.q['claims'][1] = release
        self.assertEqual(self.check()['settledClaims'], 1)
        for changes in (dict(reservation=h(30)), dict(expiresAt='211'), dict(releasedSompi='-1'),
                        dict(expiresAt='0210'), dict(releasedSompi=0), dict(gc2Settlement={}),
                        dict(awardBlock=h(91)), dict(awardSompi='99')):
            self.q['claims'][1] = dict(release, **changes)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                observe_series(self.view, [run])
            with self.assertRaises(ValueError):
                self.check()
        self.q['claims'][1] = dict(release, reservation=h(30))
        self.q['seriesJobs'][1]['reservation'] = h(30)
        with self.assertRaisesRegex(ValueError, 'repeated reservation'):
            observe_series(self.view, [run])

    def test_single_record_rejects_cross_model_or_inconsistent_claims(self):
        run = (h(6), [self.model]*2, [self.q]*4)
        with self.assertRaisesRegex(ValueError, 'one paid model'):
            observe_series(self.view, [(h(6), [self.model, h(9)], [dict(self.q, claims=[], seriesJobs=[
                dict(index=0, status='missRecorded'), dict(index=1, status='expiryRecorded')])]*4)])
        self.q['claims'][0]['gc2Execution']['modelClass'] = h(9)
        with self.assertRaisesRegex(ValueError, 'another model'):
            observe_series(self.view, [run])
        self.q['claims'][0]['gc2Execution']['modelClass'] = self.model
        self.q['claims'][1]['status'] = 'awaitingOriginal'
        with self.assertRaisesRegex(ValueError, 'status differs'):
            observe_series(self.view, [run])

    def test_stopped_replay_rejects_release_in_awarded_receipt(self):
        award = self.reviews[self.model]['evidence']['first']
        claim = dict(self.q['claims'][0], releasedSompi='0', expiresAt='210')
        with self.assertRaisesRegex(ValueError, 'unexpected release'):
            reader.compare_award(self.q['seriesJobs'][0], claim, award, 210, seen={})

    def test_two_accounted_claims_do_not_qualify_the_run(self):
        result = self.check()
        self.assertEqual(result['settledClaims'], 2)
        self.assertFalse(result['qualification'])
        self.assertEqual(result['utxoSpendability'], 'NOT_CHECKED')

    def test_consumption_and_funding_cannot_be_reused_even_in_matching_readings(self):
        first, second = (self.reviews[self.model]['evidence'][k] for k in ('first', 'second'))
        c = self.q['claims'][1]
        for key, other, field in (
                ('canonicalAttempt', c['gc2Execution'], 'canonicalAttempt'),
                ('reservation', self.q['seriesJobs'][1], 'reservation'),
                ('work', c['gc2Execution'], 'workKey'),
                ('award', c, 'awardBlock'),
                ('source', c['gc2Settlement'], 'sourceBlock')):
            saved = second[key]
            second[key] = other[field] = first[key]
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, 'duplicate award ' + key):
                self.check()
            second[key] = other[field] = saved
        second['outpoint'] = dict(first['outpoint'])
        with self.assertRaisesRegex(ValueError, 'duplicate award outpoint'):
            self.check()
        second['outpoint'] = dict(first['outpoint'], index=1)
        self.assertEqual(self.check()['settledClaims'], 2)
        c['gc2Execution']['workKey'] = h(500)
        with self.assertRaisesRegex(ValueError, 'award differs'):
            self.check()

    def test_matching_observers_cannot_reuse_a_gc2_certificate(self):
        self.q['claims'][1]['gc2Reward']['certificateId'] = self.q['claims'][0]['gc2Reward']['certificateId']
        with self.assertRaisesRegex(ValueError, 'duplicate.*certificate'):
            self.check()

    def test_filled_source_and_position_legs_are_checked_even_when_totals_match(self):
        award = self.reviews[self.model]['evidence']['second']
        claim = self.q['claims'][1]
        settlement = claim['gc2Settlement']
        cash = award['economics']
        for row, changes in ((cash, dict(purchase=71, lpCash=20)),
                             (cash, dict(bftSompi=3, panelSompi=5)),
                             (cash, dict(panelSompi=True)),
                             (award, dict(sourceValue=98)),
                             (settlement, dict(serviceDebitSompi='9')),
                             (claim['gc2Reward'], dict(workerBurnedSompi='1'))):
            before = row.copy()
            row.update(changes)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.check()
            row.clear()
            row.update(before)
        settlement.update(minerAtoms='10', lpAtoms='4')
        claim['positionAtoms'] = '10'
        with self.assertRaisesRegex(ValueError, 'POSITION'):
            self.check()

    def test_service_cannot_spend_the_source_remainder_or_change_the_panel_amount(self):
        award = self.reviews[self.model]['evidence']['second']
        custody = award['economics']['custody']
        debit = self.q['claims'][1]['gc2Settlement']
        award['sourceValue'] = 110
        custody['outputRemainderSompi'] = 11
        for service in ('4', '8'):
            debit['serviceDebitSompi'] = service
            self.assertEqual(self.check()['settledClaims'], 2)
        for service in (None, '1', '5', '9'):
            debit['serviceDebitSompi'] = service
            with self.subTest(service=service), self.assertRaises(ValueError):
                self.check()
        debit['serviceDebitSompi'] = '4'
        for field, wrong in (('outputRemainderSompi', 10), ('fundedRewardSompi', 100)):
            old, custody[field] = custody[field], wrong
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.check()
            custody[field] = old
        award['sourceValue'] = 95
        with self.assertRaises(ValueError):
            self.check()

    def test_service_rounds_to_zero_without_a_debit(self):
        award = self.reviews[self.model]['evidence']['second']
        claim = self.q['claims'][1]
        award['sourceValue'] = 19
        award['economics'].update(coinbase=19, purchase=16, lpCash=3, panelSompi=0, bftSompi=0)
        award['economics']['custody']['fundedRewardSompi'] = 19
        claim.update(awardSompi='19', positionAtoms='12')
        debit = claim['gc2Settlement']
        debit.update(serviceDebitSompi=None, marketReserveDebitSompi='19', lpAtoms='2', minerAtoms='12')
        self.assertEqual(self.check()['settledClaims'], 2)
        debit['serviceDebitSompi'] = '0'
        with self.assertRaises(ValueError):
            self.check()

    def test_prepared_session_reuses_launch_and_requires_the_same_observers(self):
        profile = dict(observationNodes=list(range(4)), modelDecisions={self.model: h(201)},
                       modelJobCounts={self.model: 2})
        nodes = [dict(ports=dict(json=9000+i, borsh=9100+i)) for i in range(4)]
        worker = dict(command='mine-paid-series', modelIds=[self.model]*2, manifest={})
        manifest = dict(workers=[worker])
        commands = [['cli', '--rpc', '127.0.0.1:9100', 'mining', 'mine-paid-series']]
        original = deepcopy(commands)
        self.view['checkpoint']['daa'] = 211
        review = self.reviews[self.model]
        e = review['evidence']
        e.update(tip=h(220), tipRoot=h(221))
        headers = {a['award']: dict(blue=a['awardBlue'], daa=a['awardDaa'], parent=a['source']) for a in (e['first'], e['second'])}
        headers[e['tip']] = dict(palwCommitment=e['tipRoot'])
        source = Mock()
        source.read_bytes.return_value = b'{"assignments":[{},{"shared_exec":false}]}'
        with (patch.object(reader, 'prepare', return_value=(profile, nodes, [], commands, set(), [])) as prepare,
              patch.object(reader, 'PaidPeerRpc'), patch.object(reader, 'pin', return_value=self.view),
              patch.object(reader, 'selected', side_effect=lambda peer, block: headers[block]),
              patch.object(reader, 'checked_file', return_value=source),
              patch.object(reader, 'journal_digest', return_value=h(6)),
              patch.object(reader, 'inspect_bytes', return_value=json.dumps(self.q)) as run):
            review['peers'].reverse()
            args = (manifest, review, h(2), profile, nodes, commands)
            self.assertEqual(reader.inspect_prepared(*args)['settledClaims'], 2)
            self.assertEqual(run.call_count, 4)
            for i, call in enumerate(run.call_args_list):
                argv = call.args[0]
                self.assertEqual(argv[2], f'127.0.0.1:{9100+i}')
                self.assertEqual(argv[-5:], ['--inspect-rewards', '--expected-reward-peer', str(i),
                                             '--checkpoint', '211:' + h(2)])
            self.assertEqual(commands, original)
            first = e['first']
            first['registrationTx'] = e['second']['registrationTx']
            with self.assertRaisesRegex(ValueError, 'registration transaction'):
                reader.inspect_prepared(*args)
            source.read_bytes.return_value = b'{"assignments":[{"shared_exec":true},{}]}'
            self.assertEqual(reader.inspect_prepared(*args)['settledClaims'], 2)
            e['second']['registrationTx'] = h(210)
            with self.assertRaisesRegex(ValueError, 'registration transaction'):
                reader.inspect_prepared(*args)
            e['second']['registrationTx'] = h(211)
            headers[first['award']]['parent'] = h(250)
            with self.assertRaisesRegex(ValueError, 'award source'):
                reader.inspect_prepared(*args)
            headers[first['award']]['parent'] = first['source']
            with patch.object(reader, 'inspect_bytes', return_value=json.dumps(dict(self.q, sink=h(22)))) as changed:
                with self.assertRaisesRegex(ValueError, 'pinned state'):
                    reader.inspect_prepared(manifest, None, h(2), profile, nodes, commands)
                changed.assert_called_once()
                with patch.object(reader, 'pin', side_effect=[self.view, reader.TipMoved()]):
                    with self.assertRaises(reader.TipMoved):
                        reader.inspect_prepared(manifest, None, h(2), profile, nodes, commands)
            diagnostic = reader.inspect_prepared(manifest, None, h(2), profile, nodes, commands)
            self.assertEqual(diagnostic['settlement'], 'NOT_CHECKED')
            review['peers'][0]['node'] = 'old-session'
            with self.assertRaisesRegex(ValueError, 'observers differ'):
                reader.inspect_prepared(*args)
            prepare.assert_not_called()
            historical = reader.inspect(manifest, review, h(2))
            prepare.assert_called_once_with(manifest)
            self.assertFalse(historical['awardObservers'][self.model]['samePeerSet'])

    def test_live_pair_cannot_reverse_the_two_authorized_jobs(self):
        self.q["seriesJobs"].reverse()
        for index, job in enumerate(self.q["seriesJobs"]):
            job["index"] = index
        with self.assertRaisesRegex(ValueError, "award order"):
            reconcile(self.view, [(h(6), [self.model]*2, [self.q]*4)], self.reviews, same_session=True)

    def test_stopped_pair_rechecks_receipts_and_rejects_changed_or_missing_artifact(self):
        import hashlib
        import tempfile
        from types import SimpleNamespace
        from testnet12_session_verdict import stopped_settlements

        review = self.reviews[self.model]
        result = self.check()
        result['checkpoint']['daa'] = 2034
        result.update(readCompletedNs=50, deadlineNs=51, workerStartBlock=h(900), awardReview=review, nativeReadings=[dict(series=h(6), quote=self.q)])
        report = dict(review, workerStartBlock=h(900), timingProfile=dict(settlementPolicy='two-job-v1'))
        control = SimpleNamespace(read=lambda p: json.loads(p.read_bytes()),
                                  digest=lambda p: hashlib.sha256(p.read_bytes()).hexdigest())
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            directory = root / "reward-observations"
            directory.mkdir()
            marker = root / "settlement-observation.json"
            path = directory / "001.json"
            manifest = dict(sourceCommit='c'*40, genesis=h(1), workerBinary=dict(sha256='d'*64),
                            workers=[dict(command='mine-paid-series', modelIds=[self.model]*2,
                                          manifest=dict(sha256='e'*64))])
            launch = json.dumps(manifest, sort_keys=True)
            (root/'manifest.json').write_text(launch)
            start = directory/'start.json'
            start.write_text(json.dumps(dict(genesis=h(1), model=self.model, sourceCommit='c'*40,
                            workerSha256='d'*64, seriesSha256='e'*64, seriesJournalDigest=h(6), workerStartBlock=h(900),
                            launchManifestCanonicalSha256=hashlib.sha256(launch.encode()).hexdigest(),
                            observers=[[str(i), 1] for i in range(4)])))
            result.update(observers=[[str(i), 1] for i in range(4)], startSha256=control.digest(start))
            def seal():
                path.write_text(json.dumps(result))
                digest = control.digest(path)
                marker.write_text(json.dumps(dict(bothSettled=True, workerStartBlock=h(900),
                                                 record=dict(file=path.name, sha256=digest))))
                return dict(settlementReport=dict(path=str(path), sha256=digest), genesis=h(1),
                            sourceCommit='c'*40, settlementPolicy='two-job-v1')
            completed = seal()
            self.assertEqual(stopped_settlements(control, root, completed, report)[0], 'PAIR_RECEIPTS_MATCHED')
            # Re-sealing a summary and its native quote must not hide a repeated certificate.
            reward = self.q['claims'][1]['gc2Reward']
            pair = result['models'][self.model]
            reward['certificateId'] = pair[1]['certificate'] = pair[0]['certificate']
            with self.assertRaisesRegex(ValueError, 'duplicate.*certificate'):
                stopped_settlements(control, root, seal(), report)
            reward['certificateId'] = pair[1]['certificate'] = h(161)
            settlement = self.q['claims'][1]['gc2Settlement']
            settlement['serviceDebitSompi'] = pair[1]['settlement']['serviceDebitSompi'] = '9'
            with self.assertRaisesRegex(ValueError, 'source'):
                stopped_settlements(control, root, seal(), report)
            settlement['serviceDebitSompi'] = pair[1]['settlement']['serviceDebitSompi'] = '8'
            # Python monotonic_ns and native CLOCK_MONOTONIC need not share
            # an origin. The controller deadline belongs to the former.
            original_start = start.read_bytes()
            report['timingProfile']['workerWindow'] = 'paired-clocks-v1'
            report['paidInferenceTiming'] = dict(bootId='macos:test', clock='CLOCK_MONOTONIC',
                                                jobs=[dict(firstInferenceStartNs=n, qualifiedAttempts=[str(i)],
                                                           claim=h(10+i), job=h(30+i)) for i, n in enumerate((1001, 1100))])
            attempts = [dict(attemptId=str(i), claim=h(10+i), reservation=h(30+i), stage='qualified',
                             startNs=n, ticketNs=n+20, bootId='macos:test') for i, n in enumerate((1001, 1100))]
            for i, name in enumerate(('first', 'second')):
                report['evidence'][name]['registrationBlue'] = 42+i
            window = dict(bootId='macos:test', blue=41, controllerStartNs=20, nativeStartNs=1000, deadlineNs=51)
            start.write_text(json.dumps(dict(json.loads(original_start), workerWindow=window)))
            result.update(startSha256=control.digest(start), nativeReadCompletedNs=1200)
            self.assertEqual(stopped_settlements(control, root, seal(), report, attempts=attempts)[0], 'PAIR_RECEIPTS_MATCHED')
            for obj, key, bad in ((result, 'nativeReadCompletedNs', 1099),
                                  (result, 'nativeReadCompletedNs', 1120), (attempts[1], 'ticketNs', 1210), (result, 'deadlineNs', 52),
                                  (result, 'readCompletedNs', 19), (report['paidInferenceTiming'], 'bootId', 'other'),
                                  (report['evidence']['first'], 'registrationBlue', 41),
                                  (report['paidInferenceTiming']['jobs'][0], 'firstInferenceStartNs', 999)):
                saved, obj[key] = obj[key], bad
                with self.subTest(key=key), self.assertRaises(ValueError):
                    stopped_settlements(control, root, seal(), report, attempts=attempts)
                obj[key] = saved
            start.write_bytes(original_start)
            result['startSha256'] = control.digest(start)
            with self.assertRaises(ValueError):
                stopped_settlements(control, root, seal(), report, attempts=attempts)
            del report['timingProfile']['workerWindow'], report['paidInferenceTiming'], result['nativeReadCompletedNs']
            from paid_autonomous_four import journal_digest
            # A shared slot can be wrapped in a different selected carrier.
            # Only the actual pinned assignment can establish that exception.
            control.SESSION = root.resolve()
            control.REQUIRED_SETTLEMENT_POLICY = 'two-job-v1'
            series = control.SESSION / 'miner-worker-preparation/paid-series.json'
            series.parent.mkdir()
            series.write_text(json.dumps(dict(genesis=h(1), assignments=[dict(shared_exec=True), {}])))
            saved_start = start.read_bytes()
            manifest['workers'][0]['manifest'] = dict(path=str(series), sha256=control.digest(series))
            shared_launch = json.dumps(manifest, sort_keys=True)
            (root/'manifest.json').write_text(shared_launch)
            self.q['seriesManifest'] = result['nativeReadings'][0]['series'] = journal_digest(series.read_bytes())
            start.write_text(json.dumps(dict(json.loads(saved_start), seriesSha256=control.digest(series),
                seriesJournalDigest=self.q['seriesManifest'],
                launchManifestCanonicalSha256=hashlib.sha256(shared_launch.encode()).hexdigest())))
            result['startSha256'] = control.digest(start)
            self.q['seriesJobs'][0]['registrationTxHash'] = h(310)
            self.assertEqual(stopped_settlements(control, root, seal(), report)[0], 'PAIR_RECEIPTS_MATCHED')
            self.q['seriesJobs'][1]['registrationTxHash'] = h(311)
            with self.assertRaisesRegex(ValueError, 'registration transaction'):
                stopped_settlements(control, root, seal(), report)
            series.write_text(json.dumps(dict(assignments=[dict(shared_exec=True)]*2)))
            with self.assertRaisesRegex(ValueError, 'changed launch series'):
                stopped_settlements(control, root, seal(), report)
            del control.REQUIRED_SETTLEMENT_POLICY
            (root/'manifest.json').write_text(launch)
            start.write_bytes(saved_start)
            result['startSha256'] = control.digest(start)
            self.q['seriesManifest'] = result['nativeReadings'][0]['series'] = h(6)
            self.q['seriesJobs'][0]['registrationTxHash'] = h(210)
            self.q['seriesJobs'][1]['registrationTxHash'] = h(211)

            job = self.q['seriesJobs'][1]
            for bad in (None, h(210), h(0), 'a'*64, 'A'*128):
                if bad is None:
                    del job['registrationTxHash']
                else:
                    job['registrationTxHash'] = bad
                with self.subTest(registration=bad), self.assertRaises(ValueError):
                    stopped_settlements(control, root, seal(), report)
            job['registrationTxHash'] = h(211)
            selected = review['evidence']['second'].pop('registrationTx')
            with self.assertRaises(ValueError):
                stopped_settlements(control, root, seal(), report)
            review['evidence']['second']['registrationTx'] = selected
            completed = seal()
            with self.assertRaisesRegex(ValueError, 'missing or truncated'):
                stopped_settlements(control, root, {}, report)
            result['checkpoint']['daa'] = 2035
            with self.assertRaisesRegex(ValueError, 'outside original window'):
                stopped_settlements(control, root, seal(), report)
            result['checkpoint']['daa'] = 2034
            result['readCompletedNs'] = 51
            with self.assertRaisesRegex(ValueError, 'outside original window'):
                stopped_settlements(control, root, seal(), report)
            result['readCompletedNs'] = 50
            path.write_text('{}')
            with self.assertRaisesRegex(ValueError, 'changed settlement'):
                stopped_settlements(control, root, completed, report)
            result['nativeReadings'][0]['series'] = self.q['seriesManifest'] = h(7)
            with self.assertRaisesRegex(ValueError, 'changed reward checkpoint'):
                stopped_settlements(control, root, seal(), report)
            result['nativeReadings'][0]['series'] = self.q['seriesManifest'] = h(6)
            result['checkpoint']['parentDaa'] = 199
            with self.assertRaisesRegex(ValueError, 'parent DAA'):
                stopped_settlements(control, root, seal(), report)
            result['checkpoint']['parentDaa'] = 210
            result['observers'][0][1] = 2
            with self.assertRaisesRegex(ValueError, 'changed launch'):
                stopped_settlements(control, root, seal(), report)
            result['observers'][0][1] = 1
            self.q['claims'][1]['gc2Reward']['status'] = 'certifiedImmature'
            with self.assertRaisesRegex(ValueError, 'no longer settled'):
                stopped_settlements(control, root, seal(), report)

    def test_stopped_recheck_preserves_miner_inputs_and_rejects_changes(self):
        from testnet12_stopped_rewards import recheck_miner_inputs
        workers = Path('/session/run/ordinary-workers')
        replay = dict(replayedPair={}, attempts=[dict(attemptId='first')], inputs={'miner.stdout': 'a'*64})
        pins = {str(workers / 'miner.stdout'): 'a'*64}
        with patch('testnet12_dag_miner.stopped_miners', return_value=replay):
            self.assertEqual(recheck_miner_inputs(workers, pins), (replay['attempts'], pins))
            replay['inputs']['miner.stdout'] = 'b'*64
            with self.assertRaisesRegex(ValueError, 'changed miner inputs'):
                recheck_miner_inputs(workers, pins)

    def test_recheck_pinned_controller_output_without_replacing_it(self):
        import hashlib
        import tempfile
        from paid_autonomous_four import journal_digest
        from testnet12_stopped_rewards import recheck

        def put(path, value):
            path.write_text(json.dumps(value, sort_keys=True))
            return hashlib.sha256(path.read_bytes()).hexdigest()

        with tempfile.TemporaryDirectory() as tmp:
            session = Path(tmp).resolve() / 'isolated'
            runtime = session / 'run'
            workers = runtime / 'ordinary-workers'
            directory = workers / 'reward-observations'
            directory.mkdir(parents=True)
            series = session / 'miner-worker-preparation/paid-series.json'
            series.parent.mkdir()
            sha = put(series, dict(genesis=h(1), assignments=[{}, {}]))
            series_id = journal_digest(series.read_bytes())
            self.q['seriesManifest'] = series_id
            run = (series_id, [self.model] * 2, [self.q] * 4)
            result = reconcile(self.view, [run], self.reviews)
            verdict = Path(tmp).resolve() / 'isolated-verdict.json'
            pins = {}

            def pin(path, value):
                pins[str(path)] = put(path, value)
                return pins[str(path)]

            manifest = dict(sourceCommit='c'*40, genesis=h(1), workerBinary=dict(sha256='d'*64),
                            workers=[dict(command='mine-paid-series', modelIds=[self.model]*2,
                                          manifest=dict(sha256=sha, path=str(series)))])
            manifest_sha = pin(workers / 'manifest.json', manifest)
            observers = [[str(i), 1] for i in range(4)]
            start_sha = pin(directory / 'start.json', dict(
                genesis=h(1), model=self.model, sourceCommit='c'*40, workerSha256='d'*64, seriesSha256=sha,
                seriesJournalDigest=series_id, workerStartBlock=h(900), observers=observers,
                launchManifestCanonicalSha256=manifest_sha))
            result.update(readCompletedNs=50, deadlineNs=51, workerStartBlock=h(900), awardReview=self.reviews[self.model],
                          nativeReadings=[dict(series=series_id, quote=self.q)], observers=observers, startSha256=start_sha)
            row = directory / '001.json'
            row_sha = pin(row, result)
            pin(workers / 'settlement-observation.json', dict(bothSettled=True, workerStartBlock=h(900),
                record=dict(file=row.name, sha256=row_sha)))
            award = workers / 'award-report.json'
            award_sha = pin(award, dict(self.reviews[self.model], workerStartBlock=h(900),
                                        timingProfile=dict(settlementPolicy='two-job-v1')))
            pin(runtime / 'completed.json', dict(settlementReport=dict(path=str(row), sha256=row_sha), genesis=h(1),
                sourceCommit='c'*40, settlementPolicy='two-job-v1', awardReport=dict(path=str(award), sha256=award_sha)))
            original = dict(inputs=pins, genesis=h(1), sourceCommit='c'*40, verified=True, processCode=0,
                publicQualification=False, settlement='PAIR_RECEIPTS_MATCHED', scope='ISOLATED_PAIR_AND_LIVE_ROLE_ONLY',
                pair=dict(claims=[h(10), h(11)]))
            expected = put(verdict, original)
            report = recheck(session, verdict, expected)
            self.assertFalse(report['publicQualification'])
            self.assertEqual(report['inputs'][str(series)], sha)
            self.assertEqual(report['settlement'], 'PAIR_RECEIPTS_MATCHED')
            with self.assertRaisesRegex(ValueError, 'digest'):
                recheck(session, verdict, '0'*64)
            for change in (dict(verified=False), dict(processCode=False), dict(pair=dict(claims=[h(11), h(10)])),
                           dict(inputs={k: v for k, v in pins.items() if k != str(row)})):
                with self.subTest(change=list(change)), self.assertRaises(ValueError):
                    recheck(session, verdict, put(verdict, dict(original, **change)))
            self.assertEqual(put(verdict, original), expected)
            with self.assertRaisesRegex(ValueError, 'digest'):
                put(row, dict(result, settledClaims=0))
                recheck(session, verdict, expected)
            self.assertEqual(put(row, result), row_sha)
            (session / 'STOP').touch()
            with self.assertRaisesRegex(ValueError, 'STOP'):
                recheck(session, verdict, expected)

    def test_pending_or_failed_claims_remain_visible(self):
        for state in ('certifiedImmature', 'courtRefuted', 'workerForfeited', 'marketExpired', 'matured'):
            self.q['claims'][0]['gc2Reward']['status'] = state
            result = self.check()
            self.assertEqual(result['settledClaims'], 1)
            self.assertEqual(result['models'][self.model][0]['status'], state)

    def test_parent_daa_comes_from_selected_carriage_not_quote(self):
        cp = self.view['checkpoint']
        for parent, reported in [(199,'210'), (212,'212'), (True,'1'), (210,'0210')]:
            cp['parentDaa'] = parent
            self.q['stateParentDaa'] = reported
            with self.subTest(parent=parent,reported=reported), self.assertRaises(ValueError):
                self.check()
        cp['parentDaa'] = cp['daa']
        self.q['stateParentDaa'] = str(cp['daa'])
        self.assertEqual(self.check()['settledClaims'], 2)

    def test_every_observer_and_both_state_roots_must_agree(self):
        changed = deepcopy(self.q)
        changed['claims'][0]['gc2Settlement']['position']['ownerAtoms'] = '21'
        with self.assertRaises(ValueError):
            self.check(changed)
        for field in ('sink', 'stateParent', 'stateRoot', 'innerStateRoot', 'seriesManifest'):
            saved, self.q[field] = self.q[field], h(1000)
            with self.assertRaises(ValueError):
                self.check()
            self.q[field] = saved

    def test_cross_claim_borrowing_and_bad_position_are_rejected(self):
        c = self.q['claims'][1]
        e, s = c['gc2Execution'], c['gc2Settlement']
        for row, key, wrong in ((e, 'g14Block', h(60)), (e, 'canonicalAttempt', h(50)), (e, 'modelClass', h(88)),
                                (c, 'awardBlock', h(90)), (c, 'claim', h(10)), (s, 'grossAtoms', '15'),
                                (s, 'serviceDebitSompi', '0'), (s, 'marketReserveDebitSompi', '9'), (s, 'ticketConsumed', 1), (s, 'maturityDaa', '211'),
                                (s['position'], 'issuedAtoms', '61'), (s['position'], 'ownerAtoms', '29')):
            old, row[key] = row[key], wrong
            with self.subTest(field=key), self.assertRaises(ValueError):
                self.check()
            row[key] = old

    def test_current_holdings_and_observers_can_change_after_settlement(self):
        self.reviews[self.model]['peers'][2]['node'] = 'retired-id'
        self.q['claims'][0]['gc2Settlement']['position']['ownerAtoms'] = '0'
        self.q['claims'][1]['gc2Settlement']['position'] = None
        result = self.check()
        self.assertFalse(result['awardObservers'][self.model]['samePeerSet'])
        self.assertEqual(result['settledClaims'], 2)
        self.assertEqual(result['models'][self.model][1]['currentHoldings'], 'UNOBSERVED')
        self.reviews[self.model]['peers'][1]['node'] = 'retired-id'
        with self.assertRaises(ValueError):
            self.check()


class NativeOutput(unittest.TestCase):
    def child(self, code):
        import subprocess
        proc = subprocess.Popen([sys.executable, '-B', '-c', code], stdout=subprocess.PIPE,
                                stdin=subprocess.DEVNULL, stderr=subprocess.PIPE)
        def closed():
            self.assertIsNotNone(proc.poll())
            self.assertTrue(proc.stdout.closed)
            self.assertTrue(proc.stderr.closed)
        self.addCleanup(closed)
        return proc

    def test_only_exact_tip_failure_with_empty_stdout_is_retryable(self):
        message = 'selected tip changed during paid reward confirmation'
        text = 'error: ' + message + '\n'
        doc = json.dumps(dict(ok=False, error=message, exitCode=1), sort_keys=True, separators=(',', ':')) + '\n'
        for err, status, partial, expected in (
                (text, 1, '', reader.RewardTipMoved), (doc, 1, '', reader.RewardTipMoved),
                ('error: paid reward endpoint differs from the reviewed observer\n', 1, '', reader.RewardPeerMismatch),
                ('error: reward inspection differs from the retained miner series authority\n', 1, '',
                 reader.RewardAuthorityMismatch),
                ('error: paid reward view differs from the authorized genesis\n', 1, '', reader.RewardProfileMismatch),
                (text, 2, '', reader.NativeReadFailed), (text, 1, '{}', reader.NativeReadFailed),
                (text + 'private-input', 1, '', reader.NativeReadFailed)):
            with self.subTest(expected=expected, status=status):
                proc = self.child(f'import sys; sys.stderr.write({err!r}); sys.stdout.write({partial!r}); sys.exit({status})')
                with self.assertRaises((reader.NativeReadFailed, reader.TipMoved)) as caught:
                    reader.receipt_bytes(proc)
                self.assertIs(type(caught.exception), expected)
                self.assertNotIn('private-input', str(caught.exception))

    def test_noisy_child_does_not_block_or_forge_retry(self):
        noisy = 'import sys;sys.stderr.buffer.write(b"x" * (1<<20));'
        proc = self.child(noisy + 'print("{}")')
        self.assertEqual(reader.receipt_bytes(proc, timeout=5), b'{}\n')
        proc = self.child(noisy + 'print("error: selected tip changed during paid reward confirmation",file=sys.stderr);sys.exit(1)')
        with self.assertRaises(reader.NativeReadFailed):
            reader.receipt_bytes(proc, timeout=5)

    def test_exact_budget_and_excess(self):
        proc = self.child("import sys;sys.stdout.buffer.write(b'x'*65536)")
        self.assertEqual(reader.receipt_bytes(proc, limit=65536), b'x'*65536)
        proc = self.child("import sys;sys.stdout.buffer.write(b'x'*65537)")
        with self.assertRaises(reader.ReceiptTooLarge):
            reader.receipt_bytes(proc, limit=65536)

    def test_partial_failure_and_stalled_child(self):
        proc = self.child("print('{}');raise SystemExit(1)")
        with self.assertRaises(reader.NativeReadFailed):
            reader.receipt_bytes(proc)
        for prefix in ('', 'import os;os.close(1);'):
            proc = self.child(prefix + 'import time;time.sleep(15)')
            with self.assertRaises(TimeoutError):
                reader.receipt_bytes(proc, timeout=.2)

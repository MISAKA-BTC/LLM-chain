"""Synthetic grant and clock regression. No live wallets, workers or RPC."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_model_admission_fleet import BASE
from t12_paid_replay import CANDIDATE
import tb1_paid_limits as bounds


class Limits(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.first = json.loads(CANDIDATE.read_bytes())['classId']
        self.models = [self.first] + [str(i)*128 for i in range(1, 6)]
        counts = dict.fromkeys(self.models, 2)
        self.limit = dict(modelJobCounts=counts, sessionMaxRequests=16,
                          fundingLimitSompi=1200, budgetSompi=bounds.CEILINGS.copy(),
                          followerFeesSompi=dict(replay=120, final=120, award=120), authoritySha256='8'*64)
        self.plan = dict(firstPaidFinal=dict(preparationSeconds=3000, sessionSeconds=bounds.RUN_SECONDS, slot=0),
                         genesis='a'*128, session='test', longRunLimits=self.limit, clock=dict(mode='wall'))
        self.pin = dict(genesis=self.plan['genesis'], network='devnet-1', chainClockMode='wall',
                        modelJobCounts=counts.copy(), modelDecisions={k:k for k in counts},
                        fleetRoots={BASE:BASE, **{k:k for k in counts}},
                        awardSource=dict(peer='source', sessionMaxRequests=16, maxRequests=[2]*12))

    def test_w15_requires_five_exact_genesis_references_and_roots(self):
        from w15_fixture import catalog
        rows = catalog()
        self.limit['modelJobCounts'] = {r['model']:2 for r in rows}
        self.plan['genesisModels'] = rows
        self.pin.update(genesisModels=rows, modelJobCounts=self.limit['modelJobCounts'],
                        modelDecisions={r['model']:r['acceptedModel'] for r in rows},
                        fleetRoots={BASE:BASE, **{r['model']:r['artifact'] for r in rows}})
        bounds.scope(self.plan, self.pin, 8, self.first)
        for key in ('fleetRoots', 'modelDecisions'):
            other = deepcopy(self.pin)
            other[key][self.first] = 'a'*128
            with self.assertRaises(ValueError):
                bounds.scope(self.plan, other, 8, self.first)
        del self.plan['genesisModels']
        with self.assertRaises(ValueError):
            bounds.scope(self.plan, self.pin, 8, self.first)

    def test_bounds_are_absolute(self):
        bounds.scope(self.plan, self.pin, 8, self.first)
        for key in bounds.CEILINGS:
            altered = deepcopy(self.plan)
            altered['longRunLimits']['budgetSompi'][key] += 1
            with self.subTest(key=key), self.assertRaises(ValueError):
                bounds.scope(altered, self.pin, 8, self.first)
        for key, value in [('sessionMaxRequests', 17), ('fundingLimitSompi', 41_222_000_000),
                           ('fundingLimitSompi', True), ('sessionMaxRequests', 65536),
                           ('modelJobCounts', {BASE:2, **self.pin['modelJobCounts']})]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                bounds.scope(dict(self.plan, longRunLimits=dict(self.limit, **{key:value})), self.pin, 8, self.first)
        for field, value in [('chainClockMode', 'accelerated'), ('network', 'testnet-12'),
                             ('modelDecisions', dict.fromkeys(self.models, 'c'*128)),
                             ('modelJobCounts', dict.fromkeys(self.models, 1))]:
            with self.assertRaises(ValueError):
                bounds.scope(self.plan, dict(self.pin, **{field:value}), 8, self.first)
        with self.assertRaises(ValueError):
            bounds.scope(self.plan, self.pin, 4, self.first)

    def test_durations_and_short_estimate(self):
        for key, n in [('preparationSeconds', 3001), ('sessionSeconds', bounds.RUN_SECONDS + 1),
                       ('preparationSeconds', 0), ('sessionSeconds', True)]:
            with self.assertRaises(ValueError):
                bounds.durations(dict(self.plan, firstPaidFinal=dict(self.plan['firstPaidFinal'], **{key:n})))
        del self.plan['longRunLimits']
        with self.assertRaises(ValueError):
            bounds.durations(self.plan)
        self.plan['firstPaidFinal'].update(sessionSeconds=7200, dedicatedEstimateSompi=5_554_026)
        with self.assertRaises(ValueError):
            bounds.durations(self.plan)

    def clock(self, now, digest='d'*64):
        clock = bounds.SessionClock(self.root/'ledger', self.plan, digest, now)
        self.addCleanup(clock.lock.close)
        return clock

    def prepare_direct(self, time, *, short=False):
        self.plan.update(network='devnet-1', sourceCommit='b'*40, nodeBinary={'sha256':'a'*64},
                         workerBinary={'sha256':'e'*64}, manifestSha256='9'*64, verification=dict(nodes=8))
        self.plan['firstPaidFinal'].update(selectedSeries=True)
        if short:
            del self.plan['longRunLimits']
            self.plan['firstPaidFinal']['sessionSeconds']=7200
        self.at(time, 200)
        (self.root/'ledger').write_bytes(b'bound')
        self.suite = sha256(b'bound').hexdigest()
        clock = bounds.SessionClock(self.root/'ledger',self.plan,'a'*64,100,allocation_sha256='b'*64)
        self.addCleanup(clock.lock.close)
        self.plan['directService']=dict(candidateIndex=0)
        return clock

    def at(self, time, now):
        time.monotonic.return_value = now
        time.time_ns.return_value = (80000 + now)*bounds.NS

    @patch('tb1_paid_limits.time')
    def test_owner_cannot_run_or_renew_short_pair(self,time):
        owner = self.prepare_direct(time, short=True)
        with self.assertRaises(ValueError):
            owner.begin()
        self.at(time, 2900)
        digest = owner.seal_direct(self.plan,'a'*64,'b'*64,self.suite)
        with self.assertRaises(ValueError):
            owner.check_allocation('a'*64,'b'*64)
        owner.lock.close()
        with self.assertRaises(ValueError):
            self.clock(2900, 'e'*64)
        (self.root/'ledger').write_bytes(b'other')
        with self.assertRaisesRegex(ValueError,'different sealed'):
            self.clock(2900,digest)
        (self.root/'ledger').write_bytes(b'bound')
        paid = self.clock(2900, digest)
        self.assertTrue(paid.sealed)
        self.assertEqual(paid.until,3100)
        self.assertEqual(paid.begin(),7300)
        paid.lock.close()
        with self.assertRaises(ValueError):
            self.clock(2900, digest)

    @patch('tb1_paid_limits.time')
    def test_long_owner_scope_and_restart(self,time):
        owner = self.prepare_direct(time)
        for key in ('session','sourceCommit','genesis','manifestSha256'):
            with self.subTest(key=key), self.assertRaises(ValueError):
                owner.seal_direct(dict(self.plan,**{key:'other'}),'a'*64,'b'*64,self.suite)
        for a,b in [('a','c'),('c','b')]:
            with self.assertRaises(ValueError):
                owner.seal_direct(self.plan,a*64,b*64,self.suite)
        altered = deepcopy(self.plan)
        altered['longRunLimits']['budgetSompi']['external'] = 1
        with self.assertRaises(ValueError):
            owner.seal_direct(altered,'a'*64,'b'*64,self.suite)
        digest = owner.seal_direct(self.plan,'a'*64,'b'*64,self.suite)
        owner.lock.close()
        self.at(time,3000)
        paid = self.clock(3000,digest)
        self.assertEqual(paid.until,3100)
        self.assertEqual(paid.begin(),46200)
        paid.lock.close()
        self.at(time,5000)
        resumed = self.clock(5000,digest)
        self.assertEqual(resumed.begin(),46200)
        resumed.lock.close()
        (owner.root/'paid-launch.json').unlink()
        with self.assertRaises(ValueError):
            self.clock(5000,digest)

    @patch('tb1_paid_limits.time')
    def test_market_anchor_counts_registration_and_ready_across_restart(self,time):
        owner = self.prepare_direct(time)
        digest = owner.seal_direct(self.plan,'a'*64,'b'*64,self.suite)
        owner.lock.close()
        self.at(time,2500)
        paid = self.clock(2500,digest)
        opening = dict(block='1'*128,daa=20)
        self.assertEqual(paid.begin(market=opening),45700)
        self.at(time,4500)
        self.assertEqual(paid.begin(),45700)
        paid.lock.close()
        resumed = self.clock(4500,digest)
        with self.assertRaises(ValueError):
            resumed.begin(market=dict(opening,daa=21))
        self.assertEqual(resumed.begin(market=opening),45700)
        resumed.lock.close()

    @patch('tb1_paid_limits.time')
    def test_expired_allocation_never_seals(self,time):
        owner = self.prepare_direct(time)
        self.at(time,3100)
        with self.assertRaisesRegex(ValueError,'expired'):
            owner.seal_direct(self.plan,'a'*64,'b'*64,self.suite)
        self.assertFalse((owner.root/'paid-launch.json').exists())
        owner.lock.close()
        with self.assertRaises(ValueError):
            self.clock(3100)

    @patch('tb1_paid_limits.time')
    def test_resume_preserves_both_windows_and_samples(self, time):
        def advance(t):
            time.monotonic.return_value = t
            time.time_ns.return_value = (80000 + t) * bounds.NS
        advance(200)
        first = self.clock(100)
        self.assertEqual(first.until, 3100)
        with self.assertRaises(BlockingIOError):
            self.clock(200)
        first.lock.close()
        advance(3000)
        second = self.clock(3000)
        self.assertEqual(second.until, 3100)
        stop = 3000 + bounds.RUN_SECONDS
        self.assertEqual(second.begin(), stop)
        second.lock.close()
        advance(4000)
        with self.assertRaises(ValueError):
            self.clock(4000, 'a'*64)
        resumed = self.clock(4000)
        self.assertTrue(resumed.resumed)
        self.assertEqual(resumed.begin(), stop)
        child = Mock()
        child.poll.return_value = None
        advance(stop)
        resumed.sample([child]*8, [child], True)
        row = bounds._load(resumed.root/'elapsed-43200.json')
        self.assertFalse(row['qualification'])
        self.assertTrue(row['resumed'])
        self.assertEqual(row['nodes'], [None]*8)
        with self.assertRaisesRegex(ValueError, 'session expired'):
            resumed.check()
        resumed.lock.close()
        with self.assertRaisesRegex(ValueError, 'expired'):
            self.clock(stop)

    @patch('tb1_paid_limits.time')
    def test_half_day_sample_at_operation_deadline(self, time):
        time.monotonic.return_value = 100
        time.time_ns.return_value = 100 * bounds.NS
        clock = self.clock(100)
        stop = clock.begin()
        live = Mock()
        live.poll.return_value = None
        path = clock.root/'elapsed-43200.json'
        for wall, monotonic in [(43199,43199), (43200,43199), (43199,43200)]:
            time.monotonic.return_value = 100 + monotonic
            time.time_ns.return_value = (100 + wall) * bounds.NS
            expired = clock.sample([live]*8, [live], False)
            self.assertEqual(expired, max(wall, monotonic) >= 43200)
            self.assertFalse(path.exists())
        time.monotonic.return_value = 43300
        time.time_ns.return_value = 43300 * bounds.NS
        self.assertTrue(clock.sample([live]*8, [live], True))
        first = bounds._load(path)
        self.assertFalse(first['qualification'])
        self.assertFalse(first['resumed'])
        self.assertTrue(first['firstFinalObserved'])
        self.assertEqual(first['monotonicElapsedNs'], 43200 * bounds.NS)
        clock.sample([], [], False)
        self.assertEqual(first, bounds._load(path))
        self.assertEqual(clock.until, stop)
        self.assertEqual(stop, 43300)
        self.assertTrue(clock.expired())
        self.assertFalse((clock.root/'elapsed-86400.json').exists())

    @patch('tb1_paid_limits.time')
    def test_short_preparation_counts_against_total(self, time):
        del self.plan['longRunLimits']
        self.plan['firstPaidFinal']['sessionSeconds'] = 7200
        time.monotonic.return_value = 500
        time.time_ns.return_value = 1000 * bounds.NS
        clock = self.clock(100)
        self.assertEqual(clock.begin(), 7300)
        clock.lock.close()
        with self.assertRaisesRegex(ValueError, 'already entered'):
            self.clock(500)

    @patch('tb1_paid_limits.time')
    def test_corrupt_or_missing_operation_fails_closed(self, time):
        time.monotonic.return_value = 200
        time.time_ns.return_value = 200 * bounds.NS
        clock = self.clock(100)
        clock.begin()
        clock.lock.close()
        operation = clock.root/'operation.json'
        operation.write_text('{}')
        with self.assertRaises(ValueError):
            self.clock(200)
        operation.unlink()
        with self.assertRaises(ValueError):
            self.clock(200)

    def file(self, name, data):
        path = self.root / name
        raw = json.dumps(data).encode()
        path.write_bytes(raw)
        return dict(path=str(path), sha256=sha256(raw).hexdigest())

    def fixture(self):
        def point(i):
            return dict(transactionId='a'*128, index=i)
        workers, reports, jobs, quotes = [], [], [], []
        self.file('original', {})
        self.file('public', {})
        for i in range(12):
            def fee(name, j):
                return self.file(f'{name}-{i}', dict(point=point(100+4*i+j)))['path']
            role = dict(plan_funding=fee('plan', 0), deal_funding=fee('deal', 1), ordinary_c1_funding=fee('c1', 2),
                        service_funding=[fee('service', 3)], dealer_bonds=[point(900+i)],
                        policy='public', owner_grant='public', panel_specs=['public'], plan_draft='public')
            mine = self.file(f'mine-{i}', dict(operation=dict(producer_bond=point(700+i))))
            selector = {'successor_of_job':0} if i%2 else f'{i+1:0128x}'
            jobs.append(dict(request='public', mine_request=mine['path'], role_inputs=role, assignment=selector))
            quotes.append(dict(job=i%2, assignment=selector, registrationQuote=dict(status='awaiting-selected-allocation'),
                               prerequisites=dict(fundingEnvelope=dict(limitSompi=100, shortageSompi='0',
                                                                       hasCourtReservation=False, knownMaximumSompi='70'))))
        for i, model in enumerate(self.models):
            series = self.file(f'series-{i}', dict(assignments=jobs[2*i:2*i+2],
                               follow_on=dict(original='original', pipeline_version=1, funding_limits_sompi=[100,100])))
            workers.append(dict(command='mine-paid-series', modelIds=[model, model], manifest=series))
            reports.append(dict(jobs=[dict(slot=j, fundingInputs=[point(j)]) for j in (2*i, 2*i+1)]))
        for i, stage in enumerate(('final','replay','award')):
            fee = dict(point=point(500+i), fee_cap=120, output=dict(value=121))
            request = self.file(stage, dict(operation=dict(stage=stage, fees=[fee])))
            workers.append(dict(command='follow-paid-claim', request=request))
            reports.append(dict(stage=stage, fundingInputs=[fee['point']]))
        self.plan['workers'] = workers
        self.limit['authoritySha256'] = bounds.authority_digest(self.plan)
        return reports, [dict(outcome='finite_series_unsigned_preflight', submitted=False, signatures=0,
                              genesis=self.plan['genesis'], capacity=dict(status='future-demands-pending'),
                              jobs=quotes[i:i+2], fundingLimitSompi=200) for i in range(0, 12, 2)]

    def test_resident_and_five_independent_miners_share_one_limit(self):
        reports, _ = self.fixture()
        models = {model:dict(inputs=[j['fundingInputs'][0] for j in r['jobs']], limitSompi=200)
                  for model,r in zip(self.models,reports)}
        self.pin['modelJobCounts'][self.first] = self.limit['modelJobCounts'][self.first] = 3
        self.pin['awardSource']['maxRequests'].append(2)
        self.plan['workers'].pop(0)
        reports.pop(0)
        self.limit['authoritySha256'] = bounds.authority_digest(self.plan)
        own = set(map(bounds._point,models[self.first]['inputs']))
        def inspect():
            bounds.inventory(self.plan,self.pin,8,reports,own,direct_models=models)
        inspect()
        models[self.models[2]]['limitSompi'] -= 1
        with self.assertRaisesRegex(ValueError,'model limit'):
            inspect()
        models[self.models[2]]['limitSompi'] += 1
        self.plan['workers'][0]['modelIds'] = [self.first]*2
        with self.assertRaisesRegex(ValueError,'duplicates resident'):
            inspect()
        self.plan['workers'][0]['modelIds'] = [self.models[1]]*2
        own.clear()
        with self.assertRaisesRegex(ValueError,'resident input'):
            inspect()

    def test_independent_reservations_and_indirect_grants(self):
        reports, _ = self.fixture()
        def inspect():
            bounds.inventory(self.plan, self.pin, 8, reports, set())
        inspect()
        miner = self.plan['workers'][1]
        miner['modelIds'] = [self.first]*2
        with self.assertRaisesRegex(ValueError, 'parallel'):
            inspect()
        miner['modelIds'] = [self.models[1]]*2
        self.limit['followerFeesSompi']['award'] = 119
        with self.assertRaisesRegex(ValueError, 'follower fees'):
            inspect()
        self.limit['followerFeesSompi']['award'] = 120
        self.limit['fundingLimitSompi'] -= 1
        with self.assertRaisesRegex(ValueError, 'miner limits'):
            inspect()
        self.limit['fundingLimitSompi'] += 1
        self.file('deal-1', dict(point=dict(transactionId='a'*128, index=1)))
        with self.assertRaisesRegex(ValueError, 'changed worker'):
            inspect()
        self.limit['authoritySha256'] = bounds.authority_digest(self.plan)
        with self.assertRaisesRegex(ValueError, 'overlapping'):
            inspect()

    @patch('paid_autonomous_four._preflight_output')
    def test_native_quote_is_required_before_launch(self, output):
        _, quotes = self.fixture()
        quote = quotes[-1]
        def verify():
            output.side_effect = list(map(json.dumps, quotes))
            bounds.verify_quotes(self.plan, [['mine-paid-series']]*6, 123, False, dict(block='b'*128, daa=10))
        verify()
        self.assertEqual(output.call_count, 6)
        output.assert_called_with(['mine-paid-series', '--quote', '--checkpoint', '10:'+'b'*128], 180, 123)
        quote['capacity']['status'] = 'prospective-set-refused'
        with self.assertRaises(ValueError):
            verify()
        quote['capacity']['status'] = 'future-demands-pending'
        registration = quote['jobs'][-1]['registrationQuote']
        registration['status'] = 'registration-window-closed'
        with self.assertRaises(ValueError):
            verify()
        registration['status'] = 'awaiting-selected-assignment'
        envelope = quote['jobs'][-1]['prerequisites']['fundingEnvelope']
        envelope['hasCourtReservation'] = True
        with self.assertRaises(ValueError):
            verify()
        envelope.update(hasCourtReservation=False, shortageSompi='1')
        with self.assertRaises(ValueError):
            verify()


if __name__ == '__main__':
    unittest.main()

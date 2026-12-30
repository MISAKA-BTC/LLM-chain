"""Projected opportunities only. No changing clocks, native state, keys or permissions."""
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from paid_model_admission_fleet import BASE
from tb1_paid_limits import CEILINGS
from testnet12_tb1_edge_worker import direct_preflight as direct, ordered_preflight as ordered
from testnet12_tb1_edge_worker.job_plan import SMOL


def h(n):
    return f'{n:0128x}'


def point(i):
    # Deliberately unequal clocks: DAA stalls, Blue skips, Work grows independently.
    return dict(edge=i,daa=i//24,blue=i*3,work=i*11,clockMs=5000*i+123,realMs=5000*i+10)


def scenario(minutes):
    terms = []
    for i in range(7):
        start = 6+i*minutes*12
        stop = start+minutes*12
        term = dict(type='direct' if not i else 'normal',startEdge=start,
                    seats=[h(i*4+j+1) for j in range(4)],faults=1,leaseVersion=3,
                    firstSequence=0,endSequenceExclusive=stop//120,coverageUntilMs=90_000_000,
                    serviceUntilDaa=stop//24+1,evidenceUntilDaa=5000)
        if i:
            term['incoming'] = dict(normalRole=start-80,recoveryRole=start-79,substitution=start-20,
                                    handover=start-15,reserves=[h(70+i)],signers=terms[-1]['seats'][:3])
        terms.append(term)
    seats = [dict(operator=h(i+1),owner=h(900+i),payer=h(950+i),feeCapSompi=120,
                  keys=[h(1000+i*4+j) for j in range(4)],bondActivationDaa=0,bondAvailableSompi=500,
                  bond=dict(transactionId=h(1100),index=i),
                  join=dict(transactionId=h(1101),index=i,matureDaa=0,capSompi=50,availableSompi=100),
                  registration=dict(transactionId=h(1102),index=i,matureDaa=0,capSompi=50,availableSompi=100))
             for i in range(4)]
    return dict(seatRegistrationEdges=[1,2,3,4],registrationFloor=point(1),startUntilDaa=10,openDaa=0,
                stableRegistration=dict(edge=1,daa=0,blue=1,work=1,clockMs=0,realMs=0),
                registrations=seats,cumulativeCapSompi=480,exposureSompi=500,
                capacity=[100]*5+[10_000],costs={name:[5]*6 for name in direct.STAGES},
                holds=[dict(fromEdge=0,untilEdge=10_000,resources=[4]*6)],terms=terms)


def fixture():
    service = dict(configuration=h(401),rulesId=h(402))
    native = dict(network='devnet-1',genesis=h(400),build=dict(sourceCommit='7'*40),tb1DirectService=service)
    ids = [SMOL]+[h(i) for i in range(81,86)]
    decisions = {k:h(500+i) for i,k in enumerate(ids)}
    counts = dict.fromkeys(ids,2)
    limits = dict(modelJobCounts=counts, sessionMaxRequests=16,authoritySha256='a'*64,
                  fundingLimitSompi=12_000, budgetSompi=CEILINGS.copy(),
                  followerFeesSompi=dict(replay=120,final=120,award=120))
    launch = dict(genesis=h(400), sourceCommit='7'*40, clock=dict(mode='wall'),longRunLimits=limits,
                  firstPaidFinal=dict(preparationSeconds=3000,sessionSeconds=43200))
    pin = dict(genesis=h(400),network='devnet-1',chainClockMode='wall',fleetRoots=[BASE]+ids,
               modelDecisions=decisions,modelJobCounts=counts.copy(),
               awardSource=dict(peer='producer',sessionMaxRequests=16,maxRequests=[1]*12))
    models = {key:dict(decision=decisions[key],authority=h(600+i),matureEdge=5,effectiveEdge=8,
                       concurrentResources=[1]*6,
                       inputs=[dict(transactionId=h(700+i),index=j) for j in (0,1)],
                       reservations=[h(800+2*i),h(801+2*i)],limitSompi=2000,availableSompi=2000)
              for i,key in enumerate(ids)}
    delta = dict(edge=2,daa=0,blue=4,work=18,clockMs=0,realMs=0)
    contract = dict(readyFromDaa=0,readyThroughDaa=1000,deadlineDaa=1000,deadlineMs=8_000_000,
                    stable=delta,inference=dict(delta,realMs=120_000),replay=dict(delta,realMs=120_000),
                    finality=dict(delta,clockMs=60_000))
    return native, dict(kind='tb1-direct-preflight-v1',genesis=h(400),sourceCommit='7'*40,
                        **service,originMs=123,activationDaa=0,firstModel=SMOL,
                        launch=launch,pin=pin,peers=[f'node{i}' for i in range(8)],models=models,
                        operationEdge=422,marketReadyEdge=420,candidates=[scenario(m) for m in (60,75,90)],
                        opportunities=[point(i) for i in range(422+8640+1)],
                        pairContracts=[contract,deepcopy(contract)])


class DirectPreflight(TestCase):
    def setUp(self):
        self.native,self.plan = fixture()
        self.c = self.plan['candidates'][0]

    def review(self):
        return ordered.estimate(self.native,direct=self.plan)

    def test_independent_pair_and_six_handovers(self):
        result = self.review()
        self.assertTrue(result['longScenarioFits'])
        self.assertEqual(result['coverage']['observedPeriods'],360)
        self.assertEqual(result['fleet']['jobs'],12)
        for report,m in zip(result['candidates'],(60,75,90),strict=True):
            self.assertTrue(report['projected'],report.get('blocked'))
            self.assertEqual(report['sixHandoversMs'],m*60_000*6)
            self.assertEqual(len(report['generations']),7)
            self.assertEqual(report['genesisToReadyMs'],2_105_000)
            self.assertEqual([j['sequence'] for j in report['pair']],[4,5])
            first,second = [j['positions'] for j in report['pair']]
            self.assertGreater(second['job']['edge'], first['final']['edge'])
            self.assertLess(second['final']['edge'],report['generations'][1]['start']['edge'])
            self.assertEqual(first['execShares']['clockMs'],2_400_123)
            self.assertEqual(first['panelShares']['clockMs'],2_640_123)
            self.assertLess(first['execShares']['daa'],136)
        for key in ('qualification','launchAuthorized','signingAuthorized'):
            self.assertIs(result[key],False)

    def test_diagnostic_reader_needs_no_recovery_plan(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            (root/'after.json').write_text(json.dumps(self.native))
            raw = json.dumps(self.plan).encode()
            (root/'direct-service-plan.json').write_bytes(raw)
            self.assertEqual(ordered.inspect(root)['directPlanSha256'],sha256(raw).hexdigest())
            self.assertEqual(len(list(root.iterdir())),2)
        for change in (dict(rulesId=h(91)),dict(configuration=h(92)),dict(genesis=h(1)),dict(sourceCommit='2'*40)):
            with self.assertRaises(ValueError):
                ordered.estimate(self.native,direct=dict(self.plan,**change))
        with self.assertRaises(ValueError):
            ordered.estimate(self.native,direct=self.plan,proposal={})
        with self.assertRaises(ValueError):
            ordered.estimate(self.native)

    def test_cut_equality_and_overflow(self):
        self.assertEqual(direct.intake_sequence(2_370_122,123),4)
        self.assertEqual(direct.intake_sequence(2_370_123,123),5)
        self.assertEqual(direct.intake_sequence(2_370_124,123),5)
        with self.assertRaises(ValueError):
            direct.intake_sequence(2**64-1,0)

    def test_missed_job_never_retargets(self):
        self.plan['pairContracts'][0]['stable']['work'] = 1_000
        for report in self.review()['candidates']:
            self.assertIn('execStable',report['blocked'])
            self.assertEqual(report['pair'],[])

    def test_registration_stability_keys_and_maturity(self):
        first,second,third = self.plan['candidates']
        first['stableRegistration']['work'] = 12
        second['registrations'][3]['keys'][2] = second['registrations'][1]['owner']
        third['registrations'][0]['registration']['matureDaa'] = 1
        r = self.review()
        self.assertFalse(r['longScenarioFits'])
        self.assertIn('stable',r['candidates'][0]['blocked'])
        self.assertIn('overlapping',r['candidates'][1]['blocked'])
        self.assertIn('fees',r['candidates'][2]['blocked'])

    def test_approval_ineligible_and_reservations(self):
        first,second,third = self.plan['candidates']
        first['terms'][1]['incoming']['signers'] = [h(1),h(1),h(2)]
        second['holds'].append(dict(fromEdge=480,untilEdge=481,resources=[92,0,0,0,0,0]))
        third['terms'][0]['firstSequence'] = 9
        r = self.review()
        self.assertFalse(r['longScenarioFits'])
        self.assertIn('quorum',r['candidates'][0]['blocked'])
        self.assertIn('edge 480 computeMass',r['candidates'][1]['blocked'])
        self.assertIn('lease',r['candidates'][2]['blocked'])

    def test_no_clock_repair_or_shortened_session(self):
        self.plan['opportunities'].pop()
        coverage = self.review()['coverage']
        self.assertFalse(coverage['wallCoverage'])
        self.assertEqual(coverage['observedPeriods'],359)
        self.plan['opportunities'][8]['edge'] = 9
        with self.assertRaises(ValueError):
            self.review()

    def test_market_can_fall_behind_wall(self):
        rows = self.plan['opportunities']
        rows[-1]['clockMs'] = rows[-2]['clockMs']
        report = self.review()
        self.assertTrue(report['coverage']['wallCoverage'])
        self.assertFalse(report['coverage']['marketCoverage'])
        self.assertFalse(report['longScenarioFits'])

    def test_setup_deadline_and_aggregate_ceiling(self):
        self.plan['operationEdge'] = 600
        with self.assertRaisesRegex(ValueError,'preparation'):
            self.review()
        self.plan['operationEdge'] = 422
        self.plan['launch']['longRunLimits']['budgetSompi']['capital'] += 1
        with self.assertRaises(ValueError):
            self.review()

    def test_six_models_cannot_reuse_simultaneous_capacity(self):
        for model in self.plan['models'].values():
            model['concurrentResources'][4] = 16
        reports = self.review()['candidates']
        self.assertTrue(all('transport' in r['blocked'] for r in reports))

    def test_model_inputs_are_independent(self):
        self.plan['models'][h(81)]['inputs'][0] = self.plan['models'][SMOL]['inputs'][1]
        with self.assertRaisesRegex(ValueError,'reused'):
            self.review()

    def test_short_run_never_counts_as_long(self):
        plan = self.plan
        del plan['launch']['longRunLimits']
        plan['launch']['firstPaidFinal']['sessionSeconds'] = 7200
        plan['models'] = {SMOL:plan['models'][SMOL]}
        plan['budgetSompi'] = CEILINGS.copy()
        plan['pin'].update(modelJobCounts={SMOL:2},modelDecisions={SMOL:h(500)},
                           awardSource=dict(sessionMaxRequests=3))
        self.c['terms'] = self.c['terms'][:1]
        plan['candidates'] = [self.c]
        result = self.review()
        self.assertTrue(result['candidates'][0]['projected'])
        self.assertFalse(result['longScenarioFits'])
        self.assertFalse(result['coverage']['wallCoverage'])
        plan['pin']['awardSource']['sessionMaxRequests'] = 4
        with self.assertRaises(ValueError):
            self.review()

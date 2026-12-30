"""Projected opportunities only. No changing clocks, native state, keys or permissions."""
from copy import deepcopy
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
                       inputs=[dict(transactionId=h(700+i),index=j) for j in range(4)],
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

    def test_native_market_cannot_fund_first_selected_edges_with_its_own_final(self):
        supply = dict(activationDaa=self.plan['activationDaa'],originMs=self.plan['originMs'],
                      market1=True,roundCarriesPosition=False,closeLeadMs=30000,execEndMs=30000,
                      panelStartMs=240000,panelEndMs=270000,
                      recovery=dict(idle_ms=120000,interval_ms=120000,burst_limit=4,
                                    cooldown_ms=180000,max_inactivity_ms=240000))
        self.native.update(directSupply=supply,directRegistration=dict(version=2))
        for candidate in self.plan['candidates']:
            candidate['costs']['operator'] = [5]*6
        self.assertIn('skipped sequences', self.review()['candidates'][0]['blocked'])
        self.plan['models'][SMOL]['inputs'].extend(dict(transactionId=h(700),index=i) for i in range(4,8))
        result = self.review()
        report = result['candidates'][0]
        self.assertEqual(report['firstModelInputsRequired'],8)
        edges = [v['edge'] for v in report['operatorRegistrations']]
        self.assertEqual(edges, list(range(edges[0],edges[0]+3)))
        self.assertEqual(report['operatorsConfirmed']['edge'],edges[-1]+1)
        self.assertFalse(result['longScenarioFits'])
        self.assertEqual(set(result['initialSupply']['windows']), {'freeze','exec','panel'})
        for window in result['initialSupply']['windows'].values():
            self.assertEqual((window['recoveryUpperBound'],window['additionalPositions']), (1,1))
        for candidate in result['candidates']:
            self.assertTrue(candidate['timelineFits'])
            self.assertFalse(candidate['projected'])
            self.assertIn('uncovered pre-Final',candidate['blocked'])
        for bad in (None,dict(supply,roundCarriesPosition=True),dict(supply,originMs=supply['originMs']+1),
                    dict(supply,recovery=dict(supply['recovery'],interval_ms=5000)),
                    dict(supply,execEndMs=120000)):
            with self.assertRaises(ValueError):
                direct.initial_supply(dict(self.native,directSupply=bad),self.plan)
        with self.assertRaisesRegex(ValueError,'freeze=1, exec=1, panel=1'):
            direct.require_supply(self.native)

    def test_carriage_interval_estimates_are_separate_for_both_initial_jobs(self):
        from test_tb1_direct_carriage import provision
        rule = provision(self.native)
        for candidate in self.plan['candidates']:
            candidate['costs']['operator'] = [5]*6
        self.plan['models'][SMOL]['inputs'].extend(dict(transactionId=h(700),index=i) for i in range(4,8))
        result = self.review()
        self.assertFalse(result['longScenarioFits'] or result['initialSupply']['sufficient'])
        for candidate in result['candidates']:
            self.assertFalse(candidate['projected'])
            self.assertTrue(candidate['timelineFits'])
            report = candidate['carriage']
            self.assertEqual(report['rulesId'],rule['rulesId'])
            self.assertEqual(report['firstShortage']['stage'],'registration')
            self.assertEqual([item['sequence'] for item in report['jobs']],[4,5])
            for item in report['jobs']:
                self.assertEqual([r['intervalMs'] for r in item['comparison']],[1000,2000])
                self.assertEqual(item['startMs'],self.plan['originMs']+item['sequence']*600000)
        with self.assertRaisesRegex(ValueError,'no authenticated prospective'):
            direct.require_supply(self.native,self.plan)

    def test_cross_review_interval_sensitivity_does_not_establish_supply(self):
        from types import SimpleNamespace
        contract = dict(self.plan['pairContracts'][0],readyFromDaa=0,readyThroughDaa=99999,
                        deadlineDaa=99999,deadlineMs=9999999)
        for seconds, failure in [(5,None),(10,'execCertificate'),(15,'execStable'),(20,'execFreeze'),
                                 (30,'execFreeze'),(60,'queueFreeze'),(120,'queueFreeze')]:
            with self.subTest(interval=seconds):
                rows = [dict(edge=i,clockMs=seconds*i*1000,realMs=seconds*i*1000,work=11*i,daa=i,blue=i)
                        for i in range(3600//seconds+80)]
                t = SimpleNamespace(rows=rows,clocks=[x['clockMs'] for x in rows],origin=0,end=len(rows))
                t.find = lambda *a,**kw: direct.Timeline.find(t,*a,**kw)
                ready = 2100//seconds
                cycle = dict(startMs=2400000,intakeCut=2370000,sequence=4,stages={'jointReady':ready})
                args = (t,cycle,ready,contract,dict(serviceUntilDaa=99999,evidenceUntilDaa=99999),len(rows))
                if failure:
                    with self.assertRaisesRegex(ValueError,failure):
                        direct._job(*args)
                else:
                    self.assertIn('final',direct._job(*args)['positions'])

    def test_work_is_independent_and_full_width(self):
        row = point(1)
        self.assertEqual(direct._values(dict(row,work=2**512-1))[4],2**512-1)
        with self.assertRaises(ValueError):
            direct._values(dict(row,work=2**512))

    def test_selected_registration_edges_cannot_be_shared(self):
        self.c['seatRegistrationEdges'] = [1,2,3,3]
        self.assertFalse(self.review()['candidates'][0]['projected'])

    def check_direct_depth(self, fixed, policy, rules):
        from testnet12_tb1_edge_worker.direct_readback import match
        native = dict(self.native, directRegistration=policy, finalityDepth=600,
                      tb1DirectService=dict(self.native['tb1DirectService'],rulesId=rules))
        candidate = deepcopy(self.c)
        candidate['terms'][0]['startEdge'] = 8
        plan = deepcopy(self.plan)
        rows = plan['opportunities']
        rows[7].update(daa=1, blue=rows[4]['blue']+3)
        current = dict(fixed, registrationVersion=2)
        match(native,current,plan,candidate)
        for key in ('blue','daa'):
            rows[7][key] -= 1
            with self.assertRaisesRegex(ValueError,'missing selected'):
                match(native,current,plan,candidate)
            rows[7][key] += 1
        with self.assertRaisesRegex(ValueError,'legacy registration'):
            match(native,fixed,plan,candidate)
        with self.assertRaisesRegex(ValueError,'different registration'):
            match(self.native,current,plan,candidate)
        rows[6].update(daa=1,blue=rows[4]['blue']+9)
        candidate['terms'][0]['startEdge'] = 7
        with self.assertRaisesRegex(ValueError,'missing selected'):
            match(native,current,plan,candidate)

    def test_observed_configuration_cannot_lend_a_candidate_different_seats_or_limits(self):
        from testnet12_tb1_edge_worker.direct_readback import match
        first, second = self.c['terms'][:2]
        self.c['commonManagement'] = True
        fixed = {key:self.c[key] for key in ('openDaa','startUntilDaa','cumulativeCapSompi','exposureSompi')}
        fixed.update(faults=1, commonManagement=True, generationDescriptor=h(500), registrations=[
            {k:s[k] for k in ('owner','operator','keys','payer','bond','feeCapSompi')} for s in self.c['registrations']],
            serviceUntilDaa=first['serviceUntilDaa'],evidenceUntilDaa=first['evidenceUntilDaa'],
            successorUntilDaa=second['serviceUntilDaa'],successorEvidenceUntilDaa=second['evidenceUntilDaa'])
        for i,term in enumerate(self.c['terms'][2:],1):
            term['evidenceUntilDaa'] += i*(second['serviceUntilDaa']-first['serviceUntilDaa'])
        with self.assertRaises(ValueError):
            match(self.native,fixed,self.plan,self.c)
        self.native['tb1DirectService'].update(assignment=h(520),rolePolicy=h(530),generationDescriptor=h(500))
        self.native.update(finalityDepth=2, minimalGc2Activation=dict(genesis=self.native['genesis'],activationDaa=0,publicDeployment=False),
                    tb1Generation=dict(rules=dict(genesis=self.native['genesis'],activation_daa=0,
                        receipt_calendar=True,candidate_intent=True,bounded_role_controls=True,
                        protected_key_intake=True,shared_job_capacity=True)))
        for term in self.c['terms'][1:]:
            term['startEdge'] += 18
        match(self.native,fixed,self.plan,self.c)
        from paid_direct_genesis import AUTH_DEPTH, AUTH_RULES
        self.check_direct_depth(fixed, AUTH_DEPTH, AUTH_RULES.hex())
        with self.assertRaisesRegex(ValueError,'parent finality'):
            match(dict(self.native,finalityDepth=3),fixed,self.plan,self.c)
        second['startEdge'] -= 1
        with self.assertRaisesRegex(ValueError,'before its committed term'):
            match(self.native,fixed,self.plan,self.c)
        second['startEdge'] += 1
        for change in (dict(faults=0),dict(serviceUntilDaa=40),dict(commonManagement=False),
                       dict(generationDescriptor=h(900)),dict(exposureSompi=300),dict(successorEvidenceUntilDaa=4)):
            with self.assertRaises(ValueError):
                match(self.native,dict(fixed,**change),self.plan,self.c)
        self.c['registrations'][1]['owner'] = h(9001)
        with self.assertRaises(ValueError):
            match(self.native,fixed,self.plan,self.c)

    def test_diagnostic_reader_requires_pinned_w10_manifest(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            (root/'after.json').write_text(json.dumps(self.native))
            raw = json.dumps(self.plan).encode()
            (root/'direct-service-plan.json').write_bytes(raw)
            with self.assertRaises(FileNotFoundError):
                ordered.inspect(root)
            self.assertEqual(len(list(root.iterdir())),2)
        for change in (dict(rulesId=h(91)),dict(configuration=h(92)),dict(genesis=h(1)),dict(sourceCommit='2'*40)):
            with self.assertRaises(ValueError):
                ordered.estimate(self.native,direct=dict(self.plan,**change))
        with self.assertRaises(ValueError):
            ordered.estimate(self.native,direct=self.plan,proposal={})
        with self.assertRaises(ValueError):
            ordered.estimate(self.native)

    def test_lease_preparation_is_charged_before_the_original_cut(self):
        duty = self.c['terms'][0]
        duty['leaseSetup'] = dict(edge=1,blue=0,daa=0,work=0,clockMs=0,realMs=1_170_000)
        result = self.review()['candidates'][0]
        self.assertTrue(result['projected'])
        self.assertEqual(result['generations'][0]['leaseSlackMs'],0)
        duty['leaseSetup']['realMs'] += 1
        result = self.review()['candidates'][0]
        self.assertFalse(result['projected'])
        self.assertIn('lease',result['blocked'])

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

    def test_heartbeat_only_schedule_does_not_cover_parent_finality(self):
        # A hypothetical ordinary single Blue per 120 s. This is neither a
        # measurement nor a conversion between DAA, Blue, and security Work.
        rows = [dict(point(i),blue=i,realMs=i*120_000) for i in range(26)]
        from types import SimpleNamespace
        t = SimpleNamespace(rows=rows,begin=24)
        w = direct.registration_window(dict(finalityDepth=600),self.c,t)
        self.assertEqual((w['earliestParentBlue'],w['missingBlue']),(605,600))
        self.assertFalse(w['meetsBlueFloorByOperation'])
        self.assertEqual(w['startParent']['work'],55)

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

    def test_each_job_has_both_original_and_review_funds(self):
        self.assertEqual(self.review()['candidates'][0]['firstModelInputsRequired'],4)
        for count in (2,3):
            self.plan['models'][SMOL]['inputs'] = [dict(transactionId=h(700),index=i) for i in range(count)]
            with self.assertRaisesRegex(ValueError,'Original and review'):
                self.review()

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


class DirectSetup(TestCase):
    def setUp(self):
        from testnet12_tb1_edge_worker.direct_setup import records
        self.records = records
        native,plan = fixture()
        native.update(consensusParamsId='b'*64,consensusScheduleId='c'*64,manifestSha256='d'*64)
        self.native, self.c = native,plan['candidates'][0]
        self.fixed = dict(openDaa=0,startUntilDaa=10,registrations=[{k:s[k] for k in
            ('bond','payer','feeCapSompi','keys','owner','operator')} for s in self.c['registrations']])
        self.selected = dict(native,sourceCommit='7'*40,block=h(111),stateRoot=h(113),daa=1,seats=[])
        for i,seat in enumerate(self.c['registrations']):
            row = dict(seat=i)
            for field in ('join','registration'):
                grant = seat[field]
                row[field] = dict(point=dict(transactionId=grant['transactionId'],index=grant['index']),
                    output=dict(value=100,scriptPublicKey='000076c440'+seat['payer']+'88a6'),
                    acceptingDaa=0,unspent=True,mature=True)
            self.selected['seats'].append(row)

    def review(self):
        return self.records(Path('/isolated'),self.native,self.fixed,self.c,self.selected)

    def test_distinct_seat_local_cli_inputs_without_secret_material(self):
        files = dict(self.review())
        self.assertEqual(len(files),12)
        for i in range(4):
            home = Path(f'/isolated/node-{i+1}/keys')
            setup = files[home/'direct-setup.json']
            self.assertEqual(setup['seat'],i)
            self.assertEqual(setup['ownerSeed'],str(home/f'bond-{i}-owner.seed'))
            self.assertEqual(files[Path(setup['joinFunding'])]['payer_seed'],str(home/'direct-payer.seed'))
            self.assertNotEqual(setup['joinFunding'],setup['startFunding'])

    def test_one_wrong_fee_output_blocks_all_seats(self):
        last = self.selected['seats'][-1]
        for change in (dict(unspent=False),dict(mature=False),dict(acceptingDaa=5),dict(output={}),dict(point={})):
            original = last['registration']
            last['registration'] = dict(original,**change)
            with self.assertRaises(ValueError):
                self.review()
            last['registration'] = original
        self.selected['daa'] = 10
        with self.assertRaises(ValueError):
            self.review()

    def test_a_send_result_never_completes_a_selected_start(self):
        from testnet12_tb1_edge_worker.direct_setup import action
        n, v = self.native, self.selected
        n['tb1DirectService']['assignment'] = h(810)
        n['tb1Generation'] = dict(rules=dict(activation_daa=2))
        v.update(assignment=h(810),legacyRecoveryUsed=False,parent=h(803),start=None,registrations=[None]*4)
        self.assertEqual(action(n,v),dict(kind='wait',reason='generation'))
        v['daa'] = 2
        for i in range(4):
            self.assertEqual(action(n,v),dict(kind='register',seat=i))
            v['registrations'][i] = dict(id=h(900+i),seat=i,stable=False)
        self.assertEqual(action(n,v),dict(kind='wait',reason='stable-registrations'))
        for r in v['registrations']:
            r['stable'] = True
        self.assertEqual(action(n,v),dict(kind='start',seat=0))
        v['start'] = dict(block=h(910),transactionId=h(911),acceptedChild=h(910),
                          authority=h(912),assignment=h(810),registrations=[h(900+i) for i in range(4)])
        with self.assertRaises(ValueError):
            action(n,v)
        v['start']['acceptedChild'] = h(913)
        self.assertEqual(action(n,v),dict(kind='resident',assignment=h(810),initialAuthority=h(912),
                                            initialSourceAnchor=h(910),acceptedChild=h(913)))
        for change in (dict(network='testnet-12'),dict(legacyRecoveryUsed=True),dict(assignment=h(811))):
            with self.assertRaises(ValueError):
                action(n,dict(v,**change))

    def test_guarded_stage_never_resubmits_on_an_unchanged_selected_view(self):
        from testnet12_tb1_edge_worker.direct_setup import drive
        from testnet12_selected_carrier import transaction_hash
        n, v = self.native,self.selected
        n['tb1DirectService']['assignment'] = h(810)
        n['tb1Generation'] = dict(rules=dict(activation_daa=1))
        v.update(assignment=h(810),legacyRecoveryUsed=False,parent=h(803),start=None,registrations=[None]*4)
        self.fixed.update(serviceUntilDaa=80,evidenceUntilDaa=160,exposureSompi=55)
        calls = []
        grants = [h(940+i) for i in range(4)]
        coin = v['seats'][0]['join']
        tx = dict(version=0,subnetworkId='4b'+'00'*19,lockTime=0,gas=0,mass=0,
                  inputs=[dict(previousOutpoint=coin['point'],sequence=0)],
                  outputs=[dict(coin['output'],value=99)],payload=b'TB1G1R01'.hex())
        txid = transaction_hash(tx,identifier=True)
        def fake(i,*argv):
            self.assertEqual(i,0)
            if argv[1] == 'submit-paid-hex64':
                calls.append('send')
                return dict(transactionIds=[txid])
            result = dict(signed=False,submitted=False,approval=grants[i],action='register',seat=i,
                          genesis=n['genesis'],configuration=n['tb1DirectService']['configuration'],
                          assignment=h(810),registrations=[h(0)]*4,pinnedBlock=v['block'],committedParent=v['parent'],
                          candidateDaa=2,startUntilExclusive=10,serviceUntilExclusive=80,
                          evidenceUntilExclusive=160,exposureSompi=55,joinInput=coin['point'])
            if '--approved' in argv:
                calls.append('sign')
                result.update(signed=True,packet=argv[-1],transactionId=txid)
                Path(argv[-1]).write_text(json.dumps(dict(genesis=n['genesis'],pinned_block=v['block'],
                                               source_parent=v['parent'],transactions=[tx])))
            return result
        with TemporaryDirectory() as parent:
            base = Path(parent).resolve()
            (base/'node-1/keys').mkdir(mode=0o700,parents=True)
            for _ in range(2):
                result = drive(base,n,self.fixed,v,grants,fake,lambda:None)
                self.assertEqual(result['kind'],'await-selection')
            with self.assertRaises(ValueError):
                drive(base,n,self.fixed,v,list(reversed(grants)),fake,lambda:None)
            self.assertEqual(calls,['sign','send'])

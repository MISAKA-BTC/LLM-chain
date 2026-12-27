"""Offline checks of the unsigned two-job allocation and native quote."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(1, str(Path(__file__).resolve().parents[2] / 'ops'))
import testnet12_lifecycle_preflight as checks


class FeePlan(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.plan = dict(genesis='g', manifestSha256='m', consensusParams='p', consensusSchedule='s',
                         jobs=[dict(slot=i, producer=i+6, supplier=i+4, selectedPanelSeats=1, supplierMaxUntilExclusive=101+i)
                                            for i in range(2)],
                         liability=dict(minerPerJob=10, selectedPanelPerJob=10, supplierPerJob=5,
                                        combinedTwoJobMaximum=50, supplierResponseFeesMaxEach=40),
                         money=dict(job40=400, genesisModelFundingAndClose8=80, initial65=650, candidateFeeRoots208=2080,
                                    feeOutputs=321, maximumTotalReallocationSompi=3210, splitFeesSompiEach=1,
                                    allSplitFeesMaximum=321, contingentTwoClaimLiability=50, committeeBond4=12,
                                    modelCapital=5, roleExposureSompiPerSeat=2, externalDepositSompi=0, sourceSpendSompi=0,
                                    additionalTwoDedicatedGenesisInputFees=dict(modelBinding=7, initialCertificate=3),
                                    candidateRoleFeeMaximumWithinNominal=208, selectedFourRoleFeeMaximumWithinNominal=104,
                                    initial65ServiceFeeCapWithinNominal=65),
                         feeLimits=dict(job36NonResponseCarrierFeePerInput=2, jobOrdinaryFeeMaximumFor36=72,
                                        serviceResponseFeePerTurn=3, serviceReferenceFeePerTurn=1, supplierTwoFeeUpperBound=80,
                                        initialRolePerFeeRoot=1, dutyFeeUpperBoundFor65=65, successorPerFeeRoot=1,
                                        successorTotalAllEightFunded=208, successorTotalOnlyFourEligible=104,
                                        maxBootstrapCarrierFees={str(i): 1 for i in range(6)}, maxProviderCloseFeeEach=1,
                                        maximumBootstrapAndTwoCloseFeesTotal=8, sourceProducerSpends=0))
        self.candidate = dict(genesis='g', profile=['devnet','file','m'], params='p', schedule='s',
                              approvedPlanSha256=self.save('unsigned-next-stage-authorization-plan.json', self.plan))
        self.terms = dict(genesis='g', roles=[], requirements=[])
        self.table = dict(genesis='g', totalOutputCount=321, approvedPlanSha256=self.candidate['approvedPlanSha256'], requirements=[])
        self.coins = {}
        self.quote = []
        self.follow = []
        def add(label, group, **kw):
            grant = dict(label=label, group=group, address='alice', allocationTargetSompi=10, feeCapSompi=1, **kw)
            self.table['requirements'].append(grant)
            if group != 'model8':
                actual = f"holder2.node{kw['bondIndex']+1}.{kw['packet']}" if group == 'successor208' else label
                self.coins[('a'*128, len(self.coins))] = dict(sourceLabel=label, label=actual, address='alice',
                                                            amountSompi=10, purpose=kw.get('stage'))
            return grant
        for i in range(65):
            add(f'initial{i}', 'initial65')
        for i in range(208):
            add(f'candidate{i}', 'successor208', bondIndex=i//26, packet=f'task{i}')
        for stage in [*map(str, range(6)), 'providerCloseBlue', 'providerCloseGreen']:
            add(stage, 'model8', stage=stage)
        for slot in range(2):
            owner=6+slot
            self.terms['roles'].append(dict(owner=owner, slot=slot, supplierBond=slot+4))
            job = dict(slot=slot, funding=[])
            self.quote.append(job)
            counts = dict(registrationAndProgram=2, original=3, supplierPublication=1, panelPayeeDirections=3,
                          selectedReplayAndResponsibility=3, final=3, award=3, supplierResponse=2)
            for stage, count in counts.items():
                for i in range(count):
                    label = f'owner{owner}.{stage}.{i}'
                    pt = dict(transactionId='a'*128,index=len(self.coins))
                    cap = (3,1)[i] if stage == 'supplierResponse' else 2
                    grant = add(label, 'job40', owner=owner, slot=slot, stage=stage, payerKeyFile='payer')
                    grant['feeCapSompi'] = cap
                    self.terms['requirements'].append({k:v for k,v in grant.items() if k not in ('group','slot')})
                    if stage in checks.QUOTE_FEES:
                        job['funding'].append(dict(outpoint=pt, maximumFeeSompi=cap, inputSompi=10,
                                                   purpose=checks.QUOTE_FEES[stage][i]))
                    elif stage=='selectedReplayAndResponsibility' and slot==0:
                        self.follow.append(dict(point=pt, output=dict(value=10), payer_seed='payer', fee_cap=cap))

    def save(self, name, value):
        path = self.root/name
        path.parent.mkdir(exist_ok=True)
        path.write_text(json.dumps(value))
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def bind(self):
        self.save('miner-worker-preparation/requirements-v2.json', self.terms)
        self.save('initial-setup/complete-321-funding-plan.json', self.table)
        return checks.bind_two_job_fees(self.root,self.candidate,self.coins)

    def test_aggregate_and_two_owners(self):
        bindings, totals = self.bind()
        self.assertEqual(totals, dict(allocationsIncludingSplit=3531, committee=12, capital=5,
                                     roles=16, twoClaims=50, external=0, dedicatedGenesisFees=10))
        checks.check_quote_fees(self.quote, bindings)
        for field, value in [('purpose','miner-2'),('maximumFeeSompi',3),('maximumFeeSompi',True),('inputSompi',11)]:
            jobs = deepcopy(self.quote)
            jobs[0]['funding'][0][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                checks.check_quote_fees(jobs, bindings)
        first, second = [j['funding'] for j in self.quote]
        first[0],second[0] = second[0], first[0]
        with self.assertRaises(ValueError):
            checks.check_quote_fees(self.quote,bindings)
        first[0],second[0] = second[0], first[0]
        first.pop()
        with self.assertRaises(ValueError):
            checks.check_quote_fees(self.quote,bindings)

    def test_plan_and_aggregate_must_match(self):
        for group, key in [('money','allSplitFeesMaximum'), ('liability','supplierPerJob'),
                           ('feeLimits','jobOrdinaryFeeMaximumFor36'), ('money','externalDepositSompi')]:
            changed=deepcopy(self.plan)
            changed[group][key]+=1
            with self.subTest(key=key), self.assertRaises(ValueError):
                checks.two_job_budget(changed)
        self.table['approvedPlanSha256']='0'*64
        with self.assertRaises(ValueError):
            self.bind()

    def test_follower_checks_responsibility_fee_and_key_without_opening_key(self):
        bindings,_=self.bind()
        native=dict(slot=0,stage='replay',fundingInputs=[f['point'] for f in reversed(self.follow)])
        def inspect(fees):
            req=dict(slot=0,operation=dict(stage='replay',fees=fees[:2],responsibility=dict(fee=fees[2])))
            worker=dict(request=dict(path=str(self.root/'request'),sha256=self.save('request',req)))
            checks.check_follower_fees(worker,native,bindings)
        inspect(self.follow)
        for field,value in [('payer_seed','other'),('fee_cap',3),('fee_cap',True)]:
            fees=deepcopy(self.follow)
            fees[-1][field]=value
            with self.subTest(field=field),self.assertRaises(ValueError):
                inspect(fees)
        with self.assertRaises(ValueError):
            inspect(self.follow[::-1])

    def test_duplicate_or_substituted_purpose(self):
        self.terms['requirements'][-1]=self.terms['requirements'][0]
        with self.assertRaises((ValueError,KeyError)):
            self.bind()

    def test_split_schedule_and_bootstrap_repetition(self):
        self.candidate['schedule']='other'
        with self.assertRaises(ValueError):
            self.bind()
        self.candidate['schedule']='s'
        self.table['requirements'][273]['stage']='1'
        with self.assertRaises(ValueError):
            self.bind()

    def test_authorized_payer_limits(self):
        original={(i,10) for i in range(26)}
        payer=dict(maximum_actions=26, maximum_fee_per_action_sompi=1, maximum_total_fees_sompi=26,
                   maximum_reserved_input_sompi=260)
        checks.check_successor_caps(payer,original,1)
        for name in payer:
            for value in (True, payer[name]+1):
                with self.subTest(name=name,value=value),self.assertRaises(ValueError):
                    checks.check_successor_caps(dict(payer,**{name:value}),original,1)
        with self.assertRaises(ValueError):
            checks.check_successor_caps(payer,original-{(0,10)},1)

    def test_single_supplier_uses_the_approved_job_layout(self):
        bindings, _ = self.bind()
        points = [dict(transactionId=k[0], index=k[1]) for k, v in bindings.items()
                  if v[:2] == (0, 'supplierResponse')]
        supplier = dict(response_inputs=points, response_fees=[3, 1], maximum_total_fee=40, principal=5,
                        signer_seed='payer', reuse_response_change=True, max_until_exclusive=101)
        self.save('mine', dict(slot=0, operation=dict(stage='mine', supplier=supplier)))

        def worker(count):
            series = dict(genesis='g', assignments=[dict(mine_request='mine')] * count)
            return dict(manifest=dict(path=str(self.root / 'series'), sha256=self.save('series', series)))

        for mode in ('isolated-first-final-v1', 'isolated-first-award-v1'):
            plan = dict(self.plan, observation=mode, jobs=self.plan['jobs'][:1],
                        roles=dict(originalWindowBounds=dict(generation0={})))
            with self.subTest(mode=mode):
                self.assertEqual(checks.check_supplier_fees(worker(1), plan, bindings),
                                 {k for k, v in bindings.items() if v[:2] == (0, 'supplierResponse')})
                for count in (0, 2):
                    with self.assertRaisesRegex(ValueError, 'wrong supplier series'):
                        checks.check_supplier_fees(worker(count), plan, bindings)
                with self.assertRaises(ValueError):
                    checks.check_supplier_fees(worker(1), dict(plan, jobs=self.plan['jobs']), bindings)
                with self.assertRaises(ValueError):
                    checks.check_supplier_fees(worker(1), plan, {})
        with self.assertRaisesRegex(ValueError, 'wrong supplier series'):
            checks.check_supplier_fees(worker(1), self.plan, bindings)

    def test_supplier_response_outside_normal_quote(self):
        bindings,_=self.bind()
        series=dict(genesis='g',assignments=[dict(mine_request=str(i)) for i in range(2)])
        worker=dict(manifest=dict(path=str(self.root/'series'),sha256=self.save('series',series)))
        requests=[]
        for slot in range(2):
            points=[dict(transactionId=k[0],index=k[1]) for k,v in bindings.items()
                    if v[:2]==(slot,'supplierResponse')]
            supplier=dict(response_inputs=points,response_fees=[3,1],maximum_total_fee=40,principal=5,
                          signer_seed='payer',reuse_response_change=True,max_until_exclusive=101+slot)
            req=dict(slot=slot,operation=dict(stage='mine',supplier=supplier))
            self.save(str(slot),req)
            requests.append(req)
        self.assertEqual(len(checks.check_supplier_fees(worker,self.plan,bindings)),4)
        for field,value in [('response_inputs',requests[1]['operation']['supplier']['response_inputs']),
                            ('response_fees',[3,2]),('maximum_total_fee',41),('signer_seed','other'),
                            ('reuse_response_change',False),('principal',6),('max_until_exclusive',100),
                            ('max_until_exclusive',102),('max_until_exclusive',True)]:
            changed=deepcopy(requests[0])
            changed['operation']['supplier'][field]=value
            self.save('0',changed)
            with self.subTest(field=field),self.assertRaises(ValueError):
                checks.check_supplier_fees(worker,self.plan,bindings)

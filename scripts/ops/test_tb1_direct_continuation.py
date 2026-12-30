"""Synthetic only. No native transactions, private keys or chain observations."""
from hashlib import sha256
import json
from pathlib import Path
from struct import pack_into
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, patch

from test_tb1_direct_preflight import fixture, h
from testnet12_tb1_edge_worker import direct_continuation as c, direct_resident as resident


def grant(index=2, count=3, successors=0):
    native,service = fixture()
    launch = service['launch']
    launch['session'] = 'synthetic'
    model = service['firstModel']
    service['pin']['fleetRoots'] = {key:h(300+i) for i,key in enumerate(service['pin']['fleetRoots'])}
    service['pin']['modelJobCounts'][model] = count
    service['pin']['awardSource']['maxRequests'] = [1]*(10+count)
    launch['longRunLimits']['modelJobCounts'][model] = count
    funding = service['models'][model]
    points = [dict(transactionId=h(700),index=j) for j in range(4*count)]
    funding.update(reservations=[h(1500+j) for j in range(count)],inputs=points)
    candidate = service['candidates'][index]
    candidate['costs']['operator'] = [5]*6
    for entry in candidate['registrations']:
        entry['bondAvailableSompi'] = 10_000
    initial, last = candidate['terms'][0],candidate['terms'][successors]
    fixed = dict(registrationVersion=2,serviceUntilDaa=initial['serviceUntilDaa'],
                 evidenceUntilDaa=initial['evidenceUntilDaa'],exposureSompi=500)
    base = dict(first_sequence=0,end_sequence_exclusive=last['endSequenceExclusive'],
                maximum_leases=successors+1,not_before_daa=0,expires_daa=last['serviceUntilDaa'])
    jobs = [dict(ordinal=i,prompt=[1,2],supplier=dict(bond=dict(transactionId=h(1100),index=3),
                    lot=i+1,principal=5,maximumTotalFee=3,maxUntilExclusive=500,
                    responseFees=[1,1],reuseResponseChange=False,
                    responseInputs=points[2*count+2*i:2*count+2*i+2])) for i in range(count)]
    production = dict(maximumSignedBytes=1024,maximumRetainedBytes=4096,jobs=jobs,
                      **dict(zip(c.direct_original.CAPS,[5*count,3*count,2*count])))
    operators = [dict(seat=i,fee=dict(transactionId=h(2000),index=i,availableSompi=50,
                                     capSompi=10,matureDaa=0)) for i in (5,6,7)]
    plan = dict(kind='tb1-direct-resident-v1',profile=h(77),model=model,decision=funding['decision'],
                operators=operators,originalProduction=production,
                fundingAuthority=funding['authority'],candidateIndex=index,reviewPurposes=[0,1],
                worker=dict(base,maximum_actions=500),
                lease=dict(base,maximum_successor_generations=successors,cycles_per_lease=initial['endSequenceExclusive']-4,
                           coverage_until_ms=initial['coverageUntilMs'],maximum_total_exposure_sompi=500*(successors+1),
                           per_seat_exposure_sompi=500,maximum_service_until_daa=last['serviceUntilDaa'],
                           maximum_evidence_until_daa=last['evidenceUntilDaa']),
                job=dict(maximum_successor_generations=successors,jobs_per_cycle=1,
                         original_fee_inputs=points[:count],review_fee_inputs=points[count:2*count],
                         not_before_daa=0,expires_daa=last['serviceUntilDaa'],w_job_max=1<<68,
                         maximum_total_reward_sompi=200,maximum_total_original_fees_sompi=100,
                         maximum_total_review_fees_sompi=100))
    return native,service,candidate,plan,fixed


def materials(plan, amounts=(1,1,1)):
    job,fee,review = bytearray(4680),bytearray(2716),bytearray(482)
    job[320:384] = job[3477:3541] = bytes.fromhex(plan['model'])
    job[:64] = bytes.fromhex(plan['decision'])
    job[256:320] = job[3541:3605] = bytes.fromhex(h(301))
    job[448:512] = c.direct_job._prompt([1,2])
    review[2:66] = bytes.fromhex(h(450))
    review[194:262] = resident._point(dict(transactionId=h(1100),index=4))
    pack_into('<QQQ',job,3385,0,35,150)
    pack_into('<QQ',review,262,20_000_000,40)
    job[3749],fee[2660],review[378] = amounts
    fee[2592:2660] = resident._point(plan['job']['original_fee_inputs'][0])
    review[310:378] = resident._point(plan['job']['review_fee_inputs'][0])
    return b'\0'+job+fee+review


def projection(service):
    timeline = c.preflight.Timeline(service)
    target = {}
    c.preflight._candidate(timeline,service,next(s for s in service['candidates'] if 'operator' in s['costs']),
                           c.preflight._fleet(service,timeline),target,commissioned=True)
    return target


class Continuation(TestCase):
    def setUp(self):
        home = TemporaryDirectory()
        self.addCleanup(home.cleanup)
        self.root = Path(home.name).resolve()
        self.keys = self.root/'node-1'/'keys'
        self.keys.mkdir(mode=0o700,parents=True)
        self.native,self.service,self.candidate,self.plan,self.fixed = grant()
        (self.root/'after.json').write_text(json.dumps(dict(premineTxid=h(1100))))
        self.policy = dict(randomness=dict(certificate_end_ms=1000),response_timeout_ms=2000,
                           max_replacements=2,supply=dict(startup_timeout_ms=3000))
        for p in (patch.object(c.direct_job,'active_profile',return_value=dict(review=self.policy)),
                  patch.object(c.direct_job,'_review_policy',return_value=bytes.fromhex(h(450)))):
            p.start()
            self.addCleanup(p.stop)

    def pin(self):
        self.plan['continuationSha256'] = c.prepare(self.root,self.plan,self.service)

    def verify(self, values):
        raw = materials(self.plan,values)
        (self.root/'direct-job-materials.borsh').write_bytes(raw)
        self.plan['materialsSha256'] = sha256(raw).hexdigest()
        c.verify_inputs(self.root,self.plan,self.service,self.candidate,self.fixed)

    def test_explicit_grant_keeps_other_five_independent(self):
        self.pin()
        self.pin()
        self.assertEqual(list(self.keys.iterdir()),[])
        doc = json.loads((self.root/c.FILE).read_bytes())
        self.assertIs(doc['stopAfterPair'],False)
        self.assertEqual([m for m,v in doc['models'].items() if v['mode'] != 'independent'],[self.plan['model']])
        resident._limits(self.plan,self.service,self.candidate,self.fixed)
        self.verify((2,2,2))
        self.assertEqual(doc['projectedModel'],self.plan['model'])
        self.assertFalse(doc['qualification'] or doc['otherWorkerGrantsVerified'] or doc['successorIntakeProven'])
        result = projection(self.service)
        self.assertEqual(c.projected(self.plan,self.service,result),6)
        result['pair'][1]['positions']['final'] = dict(edge=719)
        with self.assertRaisesRegex(ValueError,'third intake'):
            c.projected(self.plan,self.service,result)

    def test_no_implicit_pair_upgrade_or_existing_journal(self):
        self.plan['job']['original_fee_inputs'].pop()
        self.plan['job']['review_fee_inputs'].pop()
        with self.assertRaises(ValueError):
            self.pin()
        (self.keys/resident.ORDER).write_text('{"stopAfterPair":true}')
        with self.assertRaisesRegex(ValueError,'cannot convert'):
            c.prepare(self.root,grant()[3],self.service)
        self.assertFalse((self.root/c.FILE).exists())

    def test_reject_short_or_different_session(self):
        self.pin()
        self.service['launch']['session'] = 'next'
        with self.assertRaises(ValueError):
            self.verify((1,1,1))
        del self.service['launch']['longRunLimits']
        with self.assertRaises(ValueError):
            self.pin()

    def test_all_six_fee_inventories_must_be_separate(self):
        one,two,*_ = self.service['models'].values()
        two['inputs'][0] = one['inputs'][0]
        with self.assertRaises(ValueError):
            self.pin()

    def test_operator_carriage_stock_disjoint_before_first_signature(self):
        ops = self.plan['operators']
        fee = ops[-1]['fee']
        for delta in (ops[0]['fee'], self.plan['originalProduction']['jobs'][1]['supplier']['responseInputs'][0],
                      next(iter(list(self.service['models'].values())[1]['inputs'])),
                      self.candidate['registrations'][1]['join'],dict(matureDaa=1),dict(capSompi=50)):
            with self.subTest(delta=delta),patch.dict(fee,delta),self.assertRaises(ValueError):
                self.pin()
        with patch.dict(self.candidate['costs'],operator=[0]*6),self.assertRaisesRegex(ValueError,'unpriced'):
            self.pin()
        budget = self.service['launch']['longRunLimits']['budgetSompi']
        with patch.dict(budget,roles=509),self.assertRaisesRegex(ValueError,'ROLE budget'):
            self.pin()
        with patch.dict(budget,roles=510):
            self.pin()

    def test_supplier_independent_inputs_and_total_caps(self):
        production = self.plan['originalProduction']
        first,second,last = [entry['supplier'] for entry in production['jobs']]
        for delta in (dict(responseInputs=first['responseInputs']),
                      dict(responseInputs=self.plan['job']['review_fee_inputs'][:2]),
                      dict(responseInputs=second['responseInputs'][:1]),
                      dict(responseFees=[1,2]),dict(principal=6),dict(maximumTotalFee=4)):
            with self.subTest(delta=delta),patch.dict(last,delta),self.assertRaises(ValueError):
                self.pin()
        # The original payer needs 400, the supplier needs 30 more.
        funding = self.service['models'][self.plan['model']]
        with patch.dict(funding,limitSompi=429),self.assertRaises(ValueError):
            self.pin()
        with patch.dict(funding,limitSompi=430):
            self.pin()

    def test_omitted_operator_or_supplier_inputs_never_sealed(self):
        for k in ('operators','originalProduction'):
            with patch.dict(self.plan,{k:None}),self.assertRaises(ValueError):
                self.pin()
        self.assertFalse((self.root/c.FILE).exists())

    def test_complete_registered_roots_and_actual_material_required(self):
        roots = self.service['pin']['fleetRoots']
        with patch.dict(self.service['pin'],fleetRoots=list(roots)),self.assertRaises(ValueError):
            self.pin()
        self.pin()
        with patch.dict(roots,{list(roots)[-1]:h(2200)}),self.assertRaises(ValueError):
            self.verify((1,1,1))
        raw = bytearray(materials(self.plan))
        raw[257:321] = bytes.fromhex(h(401))
        with self.assertRaisesRegex(ValueError,'TIR root'):
            self.check_raw(raw)

    def check_raw(self,raw):
        (self.root/'direct-job-materials.borsh').write_bytes(raw)
        self.plan['materialsSha256'] = sha256(raw).hexdigest()
        c.verify_inputs(self.root,self.plan,self.service,self.candidate,self.fixed)

    def test_initial_service_deadline_and_full_response_window(self):
        self.pin()
        raw = bytearray(materials(self.plan))
        until = self.fixed['serviceUntilDaa']
        pack_into('<Q',raw,-482+270,until+1)
        with self.assertRaisesRegex(ValueError,'initial service'):
            self.check_raw(raw)
        pack_into('<Q',raw,-482+270,until)
        cutoff = self.service['originMs']+6*600_000+240_000+1000+2*3*2000+3000
        pack_into('<Q',raw,-482+262,cutoff)
        with self.assertRaisesRegex(ValueError,'third intake'):
            self.check_raw(raw)
        pack_into('<Q',raw,-482+262,cutoff+1)
        self.check_raw(raw)

    def test_third_intake_before_cut_but_first_possible_claim_at_cut(self):
        self.pin()
        raw = bytearray(materials(self.plan))
        # First possible third Claim at edge 762, DAA 31. Intake was
        # possible earlier, but no Original could reach this deadline.
        pack_into('<Q',raw,-482+270,31)
        with self.assertRaisesRegex(ValueError,'third intake'):
            self.check_raw(raw)
        pack_into('<Q',raw,-482+270,32)
        self.check_raw(raw)

    def test_changed_terms_or_authority_rejected_even_under_caps(self):
        self.pin()
        self.plan['job']['maximum_total_reward_sompi'] -= 1
        with self.assertRaises(ValueError):
            self.verify((1,1,1))
        self.plan['job']['maximum_total_reward_sompi'] += 1
        self.service['launch']['longRunLimits']['authoritySha256'] = 'b'*64
        with self.assertRaises(ValueError):
            self.verify((1,1,1))

    def test_third_fee_reward_and_review_costs_are_reserved(self):
        self.pin()
        for prices in [(67,1,1),(1,34,1),(1,1,34)]:
            with self.assertRaisesRegex(ValueError,'caps'):
                self.verify(prices)
        self.verify((66,33,33))
        (self.root/c.FILE).write_text('{}')
        with self.assertRaises(ValueError):
            self.verify((66,33,33))

    def test_third_slot_outside_initial_lease_needs_successor_authority(self):
        _,service,candidate,plan,_ = grant(0)
        with self.assertRaises(ValueError):
            c.window(plan,candidate,4,6)
        plan['job']['maximum_successor_generations'] = 1
        with self.assertRaises(ValueError):
            c.prepare(self.root,plan,service)

    def test_third_cut_and_signed_opening_are_independent(self):
        self.pin()
        for offset,limit in [(1+3393,23),(-482+262,self.service['originMs']+6*600_000+240_000)]:
            raw = bytearray(materials(self.plan))
            pack_into('<Q',raw,offset,limit)
            with self.assertRaisesRegex(ValueError,'third intake'):
                self.check_raw(raw)

    def test_successor_authority_cannot_extend_initial_review_deadline(self):
        native,service,candidate,plan,fixed = grant(1,8,1)
        plan['continuationSha256'] = c.prepare(self.root,plan,service)
        c.validate(plan,service,candidate,fixed)
        result = projection(service)
        self.assertEqual(c.projected(plan,service,result),6)
        result['generations'][0]['intakeSequences'] = [4,5]
        self.assertIn(11,result['generations'][1]['intakeSequences'])
        with self.assertRaisesRegex(ValueError,'third intake'):
            c.projected(plan,service,result)
        with self.assertRaises(ValueError):
            c.window(plan,candidate,5,8)

    def test_install_new_long_scope_keeps_pair_lease_separate(self):
        native,service,_,plan,fixed = grant(1,8,1)
        plan['continuationSha256'] = c.prepare(self.root,plan,service)
        plan['servicePlanSha256'] = c._digest(service)
        resident.retained(self.root/'direct-service-plan.json',resident.canonical(service))
        resident.retained(self.root/'direct-resident-plan.json',resident.canonical(plan))
        resident.retained(self.root/resident.MANIFEST,b'fixture')
        report = c.preflight.compare(native,service)
        report['candidates'][1] = projection(service)
        native['capacityPolicy'] = h(1)
        decision = dict(kind='resident',initialAuthority=h(30),assignment=h(31),initialSourceAnchor=h(32))
        view = dict(block=h(10),stateRoot=h(11),committedParentStateRoot=h(11),capacityPolicy=h(1),
                    registrations=[dict(block=h(i)) for i in range(70,74)])
        role = dict(assignment=h(31),authority=h(30),capacityPolicy=h(1),
                    operationalKeyIds=[h(i) for i in range(40,44)],keyAcceptanceBlocks=[r['block'] for r in view['registrations']])
        source = dict(original_service_until_exclusive_daa=fixed['serviceUntilDaa'],
                      original_evidence_until_exclusive_daa=fixed['evidenceUntilDaa'],source_cycle_sequence=0)
        selected = dict(nativePostStateRoot=h(12),acceptedTimestampMs='1199999',rateClockAbsoluteMs='1199999',
                        genesis=native['genesis'],consensusParamsId='1'*64,consensusScheduleId='2'*64,
                        state=dict(currentRole=role,profileId=plan['profile'],profile=dict(origin_ms=service['originMs']),
                                   source=source,ownerKeyIds=[h(i) for i in range(80,84)]))
        receipt = dict(roleAssignment=h(31),acceptedClockMs='1200000')
        live = dict(nativePostStateRoot=h(12),found=True,state=dict(currentRole=role,
                    activeLeasesComplete=True,currentHandover=None,activeLeases=[receipt]))
        cycle = dict(nativePostStateRoot=h(12),found=True,state=dict(lease=receipt,directStartBlock=h(32),
                     sequence='4',ready=dict(id=h(53)),offersComplete=True,offers=[],queue=None,exec=None))
        lease = dict(network=h(1),end_sequence_exclusive=7)
        offer = self.root/'offer'
        resident.retained(offer,b'fixture')
        with patch.object(resident.direct_setup,'action',return_value=decision), \
             patch.object(resident.direct_readback,'readback',return_value=fixed), \
             patch.object(resident.direct_readback,'match'),patch.object(resident.source,'preview'), \
             patch.object(c.preflight,'compare',return_value=report), \
             patch.object(resident,'observe',side_effect=[selected,live,cycle]), \
             patch.object(resident,'_approved',return_value=((),True)),patch.object(resident,'_selected'), \
             patch.object(resident,'_install',return_value=(h(22),lease,h(23))), \
             patch.object(resident,'job_draft',return_value=offer), \
             patch.object(resident,'_grant',return_value=(h(24),b'fixture')) as signed:
            result = resident.drive(self.root,native,view,c._digest(plan),Mock(),Mock())
        self.assertEqual(result['leaseEndSequenceExclusive'],7)
        self.assertEqual(result['endSequenceExclusive'],12)
        self.assertFalse(result['order']['stopAfterPair'])
        self.assertEqual(signed.call_args.args[5]['maximum_successor_generations'],1)
        self.assertFalse(result['submitted'] or result['finalConfirmed'])

    def test_cap_generation_and_input_overrun(self):
        for key,value in [('maximum_total_reward_sompi',1801),('maximum_successor_generations',1),
                          ('jobs_per_cycle',True),('expires_daa',2**64-1)]:
            _,service,_,plan,_ = grant()
            plan['job'][key] = value
            with self.assertRaises(ValueError):
                c.prepare(self.root,plan,service)
        self.plan['job']['original_fee_inputs'].append(dict(transactionId=h(701),index=10))
        self.plan['job']['review_fee_inputs'].append(dict(transactionId=h(702),index=10))
        with self.assertRaises(ValueError):
            self.pin()

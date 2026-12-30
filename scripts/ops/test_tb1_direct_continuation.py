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
    service['pin']['modelJobCounts'][model] = count
    service['pin']['awardSource']['maxRequests'] = [1]*(10+count)
    launch['longRunLimits']['modelJobCounts'][model] = count
    funding = service['models'][model]
    points = [dict(transactionId=h(700),index=j) for j in range(2*count)]
    funding.update(reservations=[h(1500+j) for j in range(count)],inputs=points)
    candidate = service['candidates'][index]
    for entry in candidate['registrations']:
        entry['bondAvailableSompi'] = 10_000
    initial, last = candidate['terms'][0],candidate['terms'][successors]
    fixed = dict(registrationVersion=2,serviceUntilDaa=initial['serviceUntilDaa'],
                 evidenceUntilDaa=initial['evidenceUntilDaa'],exposureSompi=500)
    base = dict(first_sequence=0,end_sequence_exclusive=last['endSequenceExclusive'],
                maximum_leases=successors+1,not_before_daa=0,expires_daa=last['serviceUntilDaa'])
    plan = dict(kind='tb1-direct-resident-v1',profile=h(77),model=model,decision=funding['decision'],
                fundingAuthority=funding['authority'],candidateIndex=index,reviewPurposes=[0,1],
                worker=dict(base,maximum_actions=500),
                lease=dict(base,maximum_successor_generations=successors,cycles_per_lease=initial['endSequenceExclusive']-4,
                           coverage_until_ms=initial['coverageUntilMs'],maximum_total_exposure_sompi=500*(successors+1),
                           per_seat_exposure_sompi=500,maximum_service_until_daa=last['serviceUntilDaa'],
                           maximum_evidence_until_daa=last['evidenceUntilDaa']),
                job=dict(maximum_successor_generations=successors,jobs_per_cycle=1,
                         original_fee_inputs=points[:count],review_fee_inputs=points[count:],
                         not_before_daa=0,expires_daa=last['serviceUntilDaa'],w_job_max=1<<68,
                         maximum_total_reward_sompi=200,maximum_total_original_fees_sompi=100,
                         maximum_total_review_fees_sompi=100))
    return native,service,candidate,plan,fixed


def materials(plan, amounts=(1,1,1)):
    job,fee,review = bytearray(4680),bytearray(2716),bytearray(482)
    job[320:384] = job[3477:3541] = bytes.fromhex(plan['model'])
    pack_into('<QQQ',job,3385,0,120,150)
    pack_into('<QQ',review,262,20_000_000,140)
    job[3749],fee[2660],review[378] = amounts
    fee[2592:2660] = resident._point(plan['job']['original_fee_inputs'][0])
    review[310:378] = resident._point(plan['job']['review_fee_inputs'][0])
    return b'\0'+job+fee+review


class Continuation(TestCase):
    def setUp(self):
        home = TemporaryDirectory()
        self.addCleanup(home.cleanup)
        self.root = Path(home.name).resolve()
        self.keys = self.root/'node-1'/'keys'
        self.keys.mkdir(mode=0o700,parents=True)
        self.native,self.service,self.candidate,self.plan,self.fixed = grant()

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
        result = c.preflight.compare(self.native,self.service)['candidates'][2]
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
            (self.root/'direct-job-materials.borsh').write_bytes(raw)
            self.plan['materialsSha256'] = sha256(raw).hexdigest()
            with self.assertRaisesRegex(ValueError,'third intake'):
                c.verify_inputs(self.root,self.plan,self.service,self.candidate,self.fixed)

    def test_successor_gaps_still_consume_unsigned_ordinals(self):
        native,service,candidate,plan,fixed = grant(1,8,1)
        plan['continuationSha256'] = c.prepare(self.root,plan,service)
        c.validate(plan,service,candidate,fixed)
        projection = c.preflight.compare(native,service)['candidates'][1]
        projection['generations'][0]['intakeSequences'] = [4,5]
        self.assertEqual(c.projected(plan,service,projection),11)
        projection['generations'][1]['intakeSequences'] = [12,13]
        with self.assertRaisesRegex(ValueError,'third intake'):
            c.projected(plan,service,projection)
        with self.assertRaises(ValueError):
            c.window(plan,candidate,5,8)

    def test_install_new_long_scope_keeps_pair_lease_separate(self):
        native,service,_,plan,fixed = grant(1,8,1)
        plan['continuationSha256'] = c.prepare(self.root,plan,service)
        plan['servicePlanSha256'] = c._digest(service)
        resident.retained(self.root/'direct-service-plan.json',resident.canonical(service))
        resident.retained(self.root/'direct-resident-plan.json',resident.canonical(plan))
        resident.retained(self.root/resident.MANIFEST,b'fixture')
        projection = c.preflight.compare(native,service)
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
             patch.object(c.preflight,'compare',return_value=projection), \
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

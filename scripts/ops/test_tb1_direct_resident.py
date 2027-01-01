"""Synthetic RPC and CLI records only. No subprocess, key derivation or signing."""
from hashlib import sha256, sha3_512
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, patch

from testnet12_tb1_edge_worker import direct_resident as r, direct_job as j


def h(n):
    return f'{n:0128x}'


def point(n):
    return dict(transactionId=h(90),index=n)


def fixture():
    terms = dict(original_fee_inputs=[point(1),point(2)],review_fee_inputs=[point(3),point(4)],
                 maximum_total_original_fees_sompi=100,maximum_total_review_fees_sompi=100,
                 maximum_total_reward_sompi=200,w_job_max=1<<68,not_before_daa=1,
                 expires_daa=10,jobs_per_cycle=1,maximum_successor_generations=0)
    plan = dict(model=h(3),kind='tb1-direct-resident-v1',profile=h(2),decision=h(4),
                fundingAuthority=h(5),job=terms,reviewPurposes=[0,1],candidateIndex=0,
                lease=dict(maximum_leases=1,maximum_successor_generations=0,expires_daa=10,
                           not_before_daa=1,first_sequence=0,end_sequence_exclusive=7,cycles_per_lease=3,
                           coverage_until_ms=99,per_seat_exposure_sompi=5,maximum_total_exposure_sompi=5))
    fixed = dict(serviceUntilDaa=10,evidenceUntilDaa=12,exposureSompi=5,registrations=[dict(bond=point(0))])
    duty = dict(serviceUntilDaa=10,evidenceUntilDaa=12,type='direct',firstSequence=0,
                endSequenceExclusive=7,coverageUntilMs=99)
    candidate = dict(terms=[duty],registrations=[dict(bondAvailableSompi=10)]*4)
    funding = dict(decision=h(4),authority=h(5),limitSompi=400,reservations=[h(6),h(7)],
                   inputs=[point(i) for i in range(1,5)])
    service = dict(launch={},activationDaa=1,candidates=[candidate],firstModel=h(3),models={h(3):funding},
                   pin=dict(modelJobCounts={h(3):2},modelDecisions={h(3):h(4)}))
    job,fee,review = bytearray(4680),bytearray(2716),bytearray(482)
    job[64:128] = bytes.fromhex(h(8))
    job[320:384] = job[3477:3541] = bytes.fromhex(h(3))
    job[3409:3477] = r._point(point(0))
    job[704:3296] = bytes([1])*2592
    job[3797],job[4020],job[-642] = 2,1,4
    job[-64:] = j.expiry(job,plan['profile'],True)
    fee[:2592] = bytes([3])*2592
    fee[2592:2660] = r._point(point(1))
    fee[2660] = 1
    review[310:378] = r._point(point(3))
    review[378] = 1
    return plan,service,fixed,b'\0'+job+fee+review


def projection():
    return dict(candidates=[dict(projected=True,generations=[dict(firstSequence=4,endSequenceExclusive=7)],
                                 pair=[dict(sequence=4),dict(sequence=5)])])


class InitialResident(TestCase):
    def setUp(self):
        self.tmp = TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name).resolve()
        self.plan,self.service,self.fixed,self.materials = fixture()

    def test_unanimous_native_preview_must_match_authorized_terms_before_signing(self):
        origin = dict(source_anchor=h(12),role_assignment=h(13),role_epoch=1,
                      operational_keys=[h(k) for k in range(14,18)],
                      original_service_until_exclusive_daa=10,original_evidence_until_exclusive_daa=12)
        policy = dict(profile=h(2),resources=[56019,181236,8,37818,37818,2000000],
                      phases=dict(lead_ms=1200000),per_seat_exposure_sompi=5,coverage_until_ms=99)
        previews = [dict(profile=dict(network=h(1)),source=origin,policy=dict(policy,owner=h(40+i)))
                    for i in range(4)]
        lease = dict(**origin,**policy,version=3,network=h(1),first_sequence=4,end_sequence_exclusive=7,
                     funding_intent=h(8),capacity_reservation=h(9))
        pair = (h(10),lease)
        self.assertEqual(r._agreed_lease(previews,[pair]*4,4,7),pair)
        for key, value in dict(resources=policy['resources'][:-1]+[1],phases={},role_epoch=True,
                original_service_until_exclusive_daa=11, original_evidence_until_exclusive_daa=13,
                per_seat_exposure_sompi=6,coverage_until_ms=100,operational_keys=origin['operational_keys'][::-1],
                network=h(7),profile=h(3),other=0).items():
            with self.subTest(key=key),self.assertRaises(ValueError):
                r._agreed_lease(previews,[(pair[0],dict(lease,**{key:value}))]*4,4,7)
        for bad in ([pair]*3,[pair]*3+[(h(11),lease)],[pair]*3+[(pair[0],dict(lease,funding_intent=h(99)))]):
            with self.assertRaises(ValueError):
                r._agreed_lease(previews,bad,4,7)
        previews[-1]['policy']['coverage_until_ms'] = 100
        with self.assertRaises(ValueError):
            r._agreed_lease(previews,[pair]*4,4,7)

    def test_tip_post_state_is_not_the_committed_parent(self):
        cli = Mock()
        view = dict(block=h(8),stateRoot=h(7),daa=5,genesis=h(1),consensusParamsId='1'*64,consensusScheduleId='2'*64)
        def rpc(i,kind,key):
            self.assertEqual(key,view['block'])
            return dict(kind=kind,version=1,readOnly=True,nativePostStateRoot=h(99),selectedBlock=key,
                        selectedDaa='5',importEpoch=str(i),configuredMinimalActivation=h(4),
                        nativeMinimalActivation=h(4),**{k:view[k] for k in r.PINS})
        cli.observe.side_effect = rpc
        self.assertEqual(r.observe(cli,Mock(),view,r.STATE)['nativePostStateRoot'],h(99))
        cli.observe.side_effect = lambda i,*a: dict(rpc(i,*a),nativePostStateRoot=h(97 if i == 1 else 99))
        with self.assertRaises(ValueError):
            r.observe(cli,Mock(),view,r.STATE)

    def test_limits_require_disjoint_stock_and_both_bond_reservations(self):
        def check():
            r._limits(self.plan,self.service,self.service['candidates'][0],self.fixed)
        check()
        for obj,key,value in [(self.plan,'decision',h(23)),(self.plan,'fundingAuthority',h(8)),
                (self.plan['job'],'maximum_total_reward_sompi',201),
                (self.plan['lease'],'maximum_total_exposure_sompi',6),
                (self.plan['job'],'review_fee_inputs',[point(1),point(3)]),
                (self.plan['job'],'expires_daa',11),(self.plan['job'],'maximum_successor_generations',1)]:
            with self.subTest(key=key),patch.dict(obj,{key:value}),self.assertRaises(ValueError):
                check()

    def test_fee_ordinals_cover_skipped_intake(self):
        report = projection()
        with patch.object(r.direct_preflight,'compare',return_value=report):
            r._projection(self.plan,self.service,{},self.fixed)
            report['candidates'][0]['pair'][1]['sequence'] = 6
            with self.assertRaises(ValueError):
                r._projection(self.plan,self.service,{},self.fixed)

    def setup_inputs(self):
        self.plan.update(materialsSha256=sha256(self.materials).hexdigest(),
                         servicePlanSha256=sha256(r.canonical(self.service)).hexdigest())
        raw = r.canonical(self.plan)
        for name,data in [('direct-resident-plan.json',raw),('direct-service-plan.json',r.canonical(self.service)),
                          ('direct-job-materials.borsh',self.materials),('after.json',r.canonical(dict(
                              minimalGc2Activation=dict(admittedResourcesPolicyId=h(67),jobClass=h(67))))),
                          (r.MANIFEST,bytes(10644+2592)+bytes([2])*2592)]:
            r.retained(self.root/name,data)
        for i in range(4):
            (self.root/f'node-{i+1}'/'keys').mkdir(mode=0o700,parents=True)
        return sha256(raw).hexdigest()

    def test_preflight_matches_job_and_genesis_owners_without_creation(self):
        pin = self.setup_inputs()
        keys = self.root/'node-1'/'keys'
        with patch.object(r.direct_readback,'readback',return_value=self.fixed),patch.object(r.direct_readback,'match'), \
             patch.object(r.direct_preflight,'compare',return_value=projection()), \
             patch.object(j,'active_profile',return_value=dict(job_class=h(67),origin_ms=0)), \
             patch.object(r.base,'check_genesis_openssl',return_value='mock'), \
             patch.object(r.base,'_derive_public_key',side_effect=lambda _,seed:seed[:1]*2592):
            with self.assertRaises(FileNotFoundError):
                r.verify_inputs(self.root,pin)
            self.assertFalse(list(keys.iterdir()))
            for i,name in enumerate(r.JOB_SIGNERS,1):
                r.retained(keys/name,bytes([i])*32)
            r.verify_inputs(self.root,pin)
            (keys/r.JOB_SIGNERS[1]).write_bytes(bytes([8])*32)
            with self.assertRaises(ValueError):
                r.verify_inputs(self.root,pin)

    def test_job_uses_native_economics_and_only_replaces_unset_snapshot(self):
        terms = dict(self.plan['job'],profile=h(2),lease=h(6),first_sequence=4)
        request = dict(materials=r._materials(self.materials,self.plan),network=h(1),model=h(3),
                       tip=h(7),stage=self.root,terms=terms)
        economics = bytearray(690)
        economics[0] = 1
        for offset,value in ((2,1),(66,2),(194,3),(322,8),(386,9)):
            economics[offset:offset+64] = bytes.fromhex(h(value))
        economics[546:562] = terms['w_job_max'].to_bytes(16,'little')
        economics[682] = 50
        def cli(i,group,action,*args):
            self.assertEqual((i,group,args[-1]),(0,'palw','--json'))
            if action == 'quote-job-economics':
                self.assertEqual(Path(args[args.index('--job')+1]).read_bytes()[3670:3734],bytes.fromhex(h(7)))
                return dict(canonicalEconomicsHex=economics.hex(),selectedBlock=h(7),targetSnapshot=h(9),
                            network=h(1),model=h(3),descriptor=h(8),profile=h(2),admissionProven=False,
                            fundsReserved=False,signed=False,
                            economicsId=sha3_512(b'MISAKA/MinimalGC2/frozen-job-economics/v1'+economics).hexdigest())
            self.assertEqual(action,'prepare-review-job')
            draft = bytearray(Path(args[args.index('--offer')+1]).read_bytes())
            self.assertEqual(draft[267:957],economics)
            self.assertEqual(draft[-352:-288],bytes.fromhex(h(7)))
            draft[-416:-352] = bytes.fromhex(h(33))
            Path(args[args.index('--out')+1]).write_bytes(draft)
            return dict(selectedBlock=h(7),profile=h(2),canonicalOfferHex=draft.hex(),candidateSnapshot=h(33))
        offer = r.job_draft(cli,0,request)
        self.assertEqual(offer.read_bytes()[-416:-352].hex(),h(33))
        offer.write_bytes(offer.read_bytes()[:-1]+b'\1')
        with self.assertRaises(ValueError):
            r.job_draft(cli,0,request)
        economics[682] = 201
        with self.assertRaises(ValueError):
            r.job_draft(cli,0,request)

    def test_W13_job_recheck_precedes_intent_and_retries_only_unsigned_new_parent(self):
        from testnet12_tb1_edge_worker.direct_fleet import Pending
        events = []
        def cli(i,group,sub,action,*args):
            events.append(action)
            self.assertEqual(action,'prepare')
            record = dict(version=1,kind='job-template',terms={},authority_id=h(10),source_offer_hex='ab')
            r.retained(Path(args[args.index('--out')+1]),r.canonical(record))
            return dict(kind='job-template',terms={},authorityId=h(10),signaturesVerified=False,
                        runtimeConfigurationInstalled=False,nativeAdmissionConfirmed=False)
        def changed():
            events.append('read')
            raise Pending('generation')
        for tip in (h(1),h(2)):
            offer = self.root/(tip+'.offer')
            r.retained(offer,bytes.fromhex('ab'))
            with self.assertRaises(Pending):
                r._grant(cli,Mock(),0,self.root,'job-template',{},['mock'],offer=offer,confirm=changed)
            self.assertFalse((self.root/'job-template.intent').exists())
        self.assertEqual(events,['prepare','read','prepare','read'])

    def test_verified_authority_is_never_resigned(self):
        terms,events = dict(version=1,not_before_daa=3),[]
        def cli(i,group,sub,action,*args):
            events.append(action)
            if action == 'prepare':
                record = dict(version=1,kind='cycle-worker',terms=terms,authority_id=h(10),source_offer_hex=None)
                r.retained(Path(args[args.index('--out')+1]),r.canonical(record))
            elif action == 'sign':
                r.retained(Path(args[args.index('--out')+1]),r.canonical(dict(terms=terms)))
            return dict(kind='cycle-worker',terms=terms,authorityId=h(10),signaturesVerified=action!='prepare',
                        runtimeConfigurationInstalled=False,nativeAdmissionConfirmed=False)
        def grant():
            return r._grant(cli,Mock(),0,self.root,'cycle-worker',terms,['mock'])
        self.assertEqual(grant(),grant())
        self.assertEqual(events,['prepare','sign','inspect','inspect'])
        (self.root/'cycle-worker.signed').unlink()
        with self.assertRaises(ValueError):
            grant()
        self.assertEqual(events.count('sign'),1)

    def test_selected_lease_and_joint_ready_precede_ordered_template(self):
        pin = self.setup_inputs()
        native = dict(genesis=h(20),capacityPolicy=h(21),minimalGc2Activation=dict(admittedResourcesPolicyId=h(67),jobClass=h(67)))
        view = dict(block=h(10),stateRoot=h(11),committedParentStateRoot=h(11),capacityPolicy=h(21))
        selected = dict(nativePostStateRoot=h(12),acceptedTimestampMs='1200000',rateClockAbsoluteMs='1199999',
                        state=dict(currentRole={'epoch':'1'},profile=dict(job_class=h(67),origin_ms=0)))
        live = dict(nativePostStateRoot=h(12),found=True,state=dict(currentRole={'epoch':'1'},
                    activeLeasesComplete=True,currentHandover=None,activeLeases=[]))
        decision = dict(kind='resident',initialAuthority=h(30),assignment=h(31),initialSourceAnchor=h(32))
        lease = dict(network=h(1),profile=h(2),source_anchor=h(32),role_assignment=h(31),first_sequence=4,
                     end_sequence_exclusive=7,coverage_until_ms=99,operational_keys=[h(i) for i in range(40,44)],
                     funding_intent=h(50),capacity_reservation=h(51))
        receipt = dict(id=h(22),profile=h(2),sourceAnchor=h(32),roleAssignment=h(31),leaseVersion=3,roleEpoch='1',
                       firstSequence='4',endSequenceExclusive='7',coverageUntilMs='99',releasedSeats=0,
                       operationalKeys=lease['operational_keys'],fundingIntent=h(50),capacityReservation=h(51),
                       acceptedBlock=h(52),acceptedClockMs='1200000',closed=False)
        cycle = dict(nativePostStateRoot=h(12),found=True,state=dict(lease=receipt,directStartBlock=h(32),
                     sequence='4',ready=None,offersComplete=True,offers=[],queue=None,exec=None))
        def drive():
            return r.drive(self.root,native,view,pin,Mock(),Mock())
        def observe(cli,guard,v,kind,suffix=''):
            return {r.source.KIND:selected,r.STATE:live,r.CYCLE:cycle}[kind]
        def draft(cli,i,req):
            path = req['stage']/(req['tip']+'.offer')
            r.retained(path,b'mock')
            return path
        with patch.object(r.direct_setup,'action',return_value=decision), \
             patch.object(r.direct_readback,'readback',return_value=self.fixed), \
             patch.object(r.direct_readback,'match'),patch.object(r,'observe',side_effect=observe), \
             patch.object(r.direct_preflight,'compare',return_value=projection()), \
             patch.object(r,'_terms',return_value=([],{},4,7)),patch.object(r,'job_draft',side_effect=draft), \
             patch.object(j,'active_profile',return_value=dict(job_class=h(67),origin_ms=0)), \
             patch.object(r,'_install',return_value=(h(22),lease,h(23))) as install, \
             patch.object(r,'_grant',return_value=(h(24),b'signed')) as grant:
            with patch.dict(selected['state']['profile'],job_class=h(66)),self.assertRaises(ValueError):
                drive()
            with patch.dict(selected,acceptedTimestampMs='1200001'),self.assertRaisesRegex(ValueError,'cutoff'):
                drive()
            install.assert_not_called()
            self.assertEqual(drive()['kind'],'await-lease')
            selected['acceptedTimestampMs'] = '1200001'
            live['state']['activeLeases'].append(receipt)
            for field,value in [('acceptedClockMs','1200001'),('roleEpoch','2'),('releasedSeats',1),('id',h(76)),('closed',True)]:
                with patch.dict(receipt,{field:value}),self.assertRaises(ValueError):
                    drive()
            self.assertEqual(drive()['kind'],'await-ready')
            cycle['state']['ready'] = dict(id=h(53))
            with patch.dict(cycle,{'nativePostStateRoot':h(54)}),self.assertRaises(ValueError):
                drive()
            grant.assert_not_called()
            result = drive()
            self.assertEqual(result['kind'],'resident-ready')
            self.assertFalse(result['submitted'] or result['finalConfirmed'])
            terms = grant.call_args.args[5]
            self.assertEqual((terms['first_sequence'],terms['end_sequence_exclusive'],terms['lease']),(4,6,h(22)))
            root = self.root/'node-1'/'keys'
            self.assertEqual((root/r.TEMPLATE).read_bytes(),b'signed')
            self.assertEqual(r._document((root/r.ORDER).read_bytes()),
                             dict(version=1,genesis=h(20),template=h(24),stopAfterPair=True))
            self.assertFalse((self.root/'node-2'/'keys'/r.ORDER).exists())

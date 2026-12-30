"""Unsigned native material, independent of network sessions and key files."""
from hashlib import blake2b, sha256, sha3_512
from pathlib import Path
from struct import pack
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

from testnet12_tb1_edge_worker import direct_job as j


def h(n):
    return f'{n:0128x}'


def point(index, tx=1):
    return dict(transactionId=h(tx),index=index)


def policy():
    phases = ('exchange','complaints','reveals','consistent','ready','freeze','release','certificate')
    rand = dict(version=2,**{name+'_end_ms':100*(i+1) for i,name in enumerate(phases)})
    supply = dict(version=2,probe_rule=h(12),probes_per_tree=1,startup_timeout_ms=120,
                  max_probe_bytes=4096,max_probe_fee_sompi=100,max_simultaneous_probes=1)
    return dict(version=2,clock_policy=h(2),operator_boundary_policy=h(3),candidate_rules=h(4),
                max_candidates=4,max_active_reviews=1,max_registered_operators=8,max_operator_registrations=12,
                randomness=rand,supply=supply,max_replacements=1,response_timeout_ms=100,
                role_liability_sompi=[17,19],role_fee_cap_sompi=[2,2],replacement_fee_cap_sompi=[2,2],
                max_retained_bytes=1<<24)


def envelope(outputs):
    return dict(max_payload_bytes=1024,max_inputs=1,max_outputs=outputs,max_signature_script_bytes=8000,
                max_output_script_bytes=120,max_sig_ops=1,max_storage_mass=111)


class DirectJob(TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name).resolve()
        post = dict(from_daa=31,notice_width_daa=64,miner_liability_sompi=1,panel_liability_sompi=2,
                    max_reward_sompi=1000,deferred_award=dict(from_daa=31,economic_depth=30,court_marker_period=2))
        clock = dict(from_daa=31,notice=80,hard=160,material=200,liability=240,data=10,reexecution=10,filing=10,
                     adjudication=10,inclusion=10,daa_per_service_unit=2,replay_units_per_daa=999,
                     network_stock_bytes=1<<21,evidence_bytes=1<<14,source_body_bytes=2222,max_position_tiles=900)
        local = dict(from_daa=31,concurrent_cases=2,openings_per_case=34,parameter_pieces_per_case=4,parallel_openings=2)
        split = dict(from_daa=31,cases_per_claim=2,witness_bytes=4096,chunk_bytes=1000,min_fee_per_part=1000)
        self.native = dict(bondCount=8,minimalGc2Activation=dict(admittedResourcesPolicyId=h(88),jobClass=h(87)),isolatedGc2=dict(profileId=h(44)),v5Registration=dict(
            postFinalPolicy=post,courtClock=clock,fromDaa=31,markerPeriod=2))
        self.economics = dict(palw_common_duty=dict(difficulty_snapshot=h(45),target_high=0,target_low=[8]*32,
                                                    local_evidence=dict(local,from_daa=800),split_filing=dict(split,from_daa=800)))
        self.profile = dict(job_class=h(87),capacity_commitment=h(46),review=policy(),max_payload_bytes=2048,
                            court=dict(clock,local=local,split=split))
        self.fixed = dict(registrations=[dict(bond=point(0))])
        self.public = [bytes([i])*2592 for i in (1,2,3)]
        self.plan = dict(decision=h(7),profile=h(8),job=dict(
            original_fee_inputs=[point(1,9),point(2,9)],review_fee_inputs=[point(3,9),point(4,9)],
            maximum_total_original_fees_sompi=30,maximum_total_review_fees_sompi=40,maximum_total_reward_sompi=100))
        original = dict(maximum_fee=15,envelope=envelope(1))
        review = dict(miner_bond=point(6),role_fee_sompi=[2,2],replacement_fee_sompi=[1,1],
                      fee_transaction_maximum_sompi=3,fee_maximum_sompi=18,fee_envelope=envelope(2),
                      original_deadline_daa=65,original_deadline_ms=9_999_111,fee_finalization_daa=66)
        quote = dict(valid_from=45,deadline=400,policy=h(20),
                     limits=dict(max_reward=50,max_purchase_sompi=2,min_out=3,max_purchase_units=4,
                                 max_lp_sompi=5,max_lp_units=6),
                     price_limits=dict(max_output_slippage_bps=0,max_purchase_impact_bps=0))
        self.config = dict(beneficiary=h(21),policy=h(22),nonce='a0'*32,vocab=1024,max_positions=200,
                           max_leaves=240,earliest_open_daa=50,latest_open_daa=55,deadline_exclusive_daa=320,
                           quote=quote,review=review,original=original)
        self.model()

    def model(self):
        src,tok = b'candidate job',b'tokenizer'
        inventory = bytes.fromhex(h(27))
        tokenizer = blake2b(pack('<Q',len(tok))+tok,key=b'MISAKA/PALW/BASE0/TOKENIZER/V1\0\0').digest()
        identity = pack('<H',1)+bytes.fromhex(h(25)+h(26))+inventory+tokenizer
        model = blake2b(identity,key=b'misaka-palw/tir/class-id/v1').hexdigest()
        self.plan['model'] = model
        spec = bytes.fromhex(h(24))+inventory+pack('<I',30)+tokenizer+pack('<IBBHHII',3,0,1,4,7,15,47)
        frame = blake2b(spec,key=b'MISAKA/PALW/TIR/local-decoder-final-carry/v1').digest()
        frame += pack('<II16III',0,16,*range(16),0,0)
        desc = blake2b(frame,key=b'MISAKA/PALW/TIR/hex64-decoder-frame/v1').hexdigest()
        for path,body in zip(('spec','frame','tok','src'),(spec,frame,tok,src),strict=True):
            (self.home/path).write_bytes(body)
        reg = dict(status='observed',classStatus='Active',isBaseClass=False,artifactRoot=h(27))
        row = dict(authorized=True,miningAuthorized=True,effectiveAdmissionYes=True,effectiveAdmissionBlock=h(7),
                   stopped=False,registeredTirInventoryRoot=h(27),containerBinding=dict(boundDaa=33,containerRoot=h(77)),
                   model=model,effectiveAdmissionOpening=dict(artifactRoot=h(27),descriptor=desc))
        prompt = list(range(70))
        self.config.update(prompt=prompt,classIdentity=dict(graph=h(25),layout=h(26),inventory=h(27),tokenizer=tokenizer.hex()),
            admission=dict(models={model:[reg,dict(status='observed',model=row)]},point=dict(block=h(99),daa=34)),
            request=dict(job=self.home/'src',accepted=h(7),tokenizer=self.home/'tok',decode_limit=3,
                         hex64=dict(base=self.home/'spec',frame=self.home/'frame')),
            opening=dict(tokenRoot=j._prompt(prompt).hex(),source=blake2b(src).hexdigest(),tokenizer=tokenizer.hex()))

    def encode(self):
        return j._encode(self.native,self.fixed,self.plan,self.config,self.public,self.economics,self.profile,
                         j._opening(self.plan,self.config))

    def test_only_the_pinned_market_release_supplies_the_profile(self):
        profile = dict(self.profile,network=h(1),origin_ms=123,activation_daa=31,economics=dict(version=1))
        minimal = dict(profile=profile,genesis=h(10),network=h(1),activation_daa=31,version=8,base_profile_id=h(44),
                       adoption_anchor=dict(block=h(5)),prior_params_id=h(2),prior_schedule_id=h(3),prior_identity_id=h(4))
        release = dict(minimal=minimal,tx=dict(version=1))
        trial = dict(release=release,market=dict(version=1))
        service = dict(launch={},originMs=123,genesis=h(10))
        self.native.update(genesis=h(10),consensusIdentityId=h(4))
        activation = self.native['minimalGc2Activation']
        activation.update(minimalProfileId=self.plan['profile'],genesis=h(10),network=h(1),activationDaa=31,
                          version=8,baseProfileId=h(44),adoptionAnchor=dict(block=h(5)),priorParamsId=h(2),
                          priorScheduleId=h(3),priorIdentityId=h(4),admittedClassesPolicyId=h(87),publicDeployment=False)
        def pin(name,obj):
            path = self.home/name
            raw = j.resident.canonical(obj)
            j.resident.retained(path,raw)
            activation.update(inputPath=str(path),inputSha256=sha256(raw).hexdigest())
            service['launch']['minimalGc2Activation'] = dict(path=str(path),sha256=activation['inputSha256'])
        def read():
            return j.active_profile(self.home,self.native,service,self.plan)
        pin('market.json',trial)
        self.assertEqual(read(),profile)
        for change in [dict(inputSha256='0'*64),dict(jobClass=h(88)),dict(priorParamsId=h(99)),
                       dict(publicDeployment=True),dict(adoptionAnchor=dict(block=h(99)))]:
            with patch.dict(activation,change),self.assertRaises(ValueError):
                read()
        (self.home/'market.json').write_bytes(b'{}')
        with self.assertRaises(ValueError):
            read()
        for i,bad in enumerate([minimal,dict(minimal=minimal,version=2),dict(trial,market={}),
                                dict(trial,release=dict(minimal=minimal)),dict(trial,minimal=minimal)]):
            pin(f'bad{i}.json',bad)
            with self.assertRaises(ValueError):
                read()

    def test_selected_material_positions_and_no_future_bindings(self):
        raw = self.encode()
        job,fee,review = j.resident._materials(raw,self.plan)
        self.assertEqual((len(job),len(fee),len(review)),(4680,2716,482))
        self.assertEqual(job[704:3296],self.public[0])
        self.assertEqual(job[3409:3477],j.resident._point(point(0)))
        self.assertEqual(job[3669:3733],bytes(64))
        self.assertEqual(job[3797],2)
        self.assertEqual(job[-642:-640],pack('<H',4))
        self.assertEqual(job[-576:-512],bytes(64))
        expiry = sha3_512(b'MISAKA/PALW/MinimalGC2/pre-EXEC-expiry/v4'
                          +bytes.fromhex(h(8))+pack('<QQQ',320,45,400)+job[3804:3980]).digest()
        self.assertEqual(job[-64:],expiry)
        self.assertEqual(fee[:2592],self.public[2])
        self.assertEqual(review[66:194],bytes(128))
        self.assertEqual(review[2:66],j._review_policy(self.profile['review']))

    def test_v2_binds_signed_quantities_and_option_tags_only_on_opt_in(self):
        legacy = self.encode()[1:-3198]
        self.profile['job_class'] = h(88)
        with self.assertRaises(ValueError):
            self.encode()
        self.native['minimalGc2Activation']['jobClass'] = h(88)
        fields = self.encode()[1:-3198]
        self.assertEqual(legacy[:-64],fields[:-64])
        self.assertEqual(fields[-128:-64].hex(),h(46))
        resource = sha3_512(b'MISAKA/PALW/GC2/resource-envelope/v1'+pack('<5IQ',64,70,1024,200,3,240)
                            +b'\1'+fields[3804:3928]+b'\1'+fields[3928:3952]+b'\1'+fields[3952:3980]
                            +pack('<6Q',50,2,3,4,5,6)).digest()
        self.assertEqual(fields[-64:],sha3_512(b'MISAKA/PALW/MinimalGC2/pre-EXEC-resources/v2'
                                               +legacy[-64:]+resource).digest())
        changed = bytearray(fields)
        changed[3749] = 49
        self.assertNotEqual(j.expiry(changed,h(8),True),fields[-64:])
        self.assertEqual(j.expiry(changed,h(8),False),legacy[-64:])

    def test_unsigned_draft_reprices_v2_but_preserves_legacy_contract(self):
        for version in (1,2):
            self.profile['job_class'] = self.native['minimalGc2Activation']['jobClass'] = h(86+version)
            materials = j.resident._materials(self.encode(),self.plan)
            stage = self.home/str(version)
            stage.mkdir(mode=0o700)
            terms = dict(self.plan['job'],profile=h(8),lease=h(4),first_sequence=9,w_job_max=1234)
            request = dict(tip=h(55),stage=stage,materials=materials,terms=terms,model=self.plan['model'],
                           resourcesV2=version==2,network=h(13))
            economics = bytearray(690)
            economics[:130] = pack('<H',1)+bytes.fromhex(h(13)+h(8))
            economics[194:258] = materials[0][320:384]
            economics[322:386] = materials[0][64:128]
            economics[386:450] = bytes.fromhex(h(12))
            economics[546:562] = (1234).to_bytes(16,'little')
            economics[682:690] = pack('<Q',47)
            def cli(i,group,action,*args):
                if action == 'quote-job-economics':
                    return dict(selectedBlock=h(55),network=h(13),profile=h(8),model=self.plan['model'],
                            descriptor=economics[322:386].hex(),targetSnapshot=h(12),canonicalEconomicsHex=economics.hex(),
                            admissionProven=False,fundsReserved=False,signed=False,
                            economicsId=sha3_512(b'MISAKA/MinimalGC2/frozen-job-economics/v1'+economics).hexdigest())
                self.assertEqual(action,'prepare-review-job')
                draft = bytearray(Path(args[args.index('--offer')+1]).read_bytes())
                fields = draft[267+690:-3198]
                self.assertEqual(fields[3749:3757],pack('<Q',47))
                self.assertEqual(fields[-64:],j.expiry(fields,h(8),version==2))
                self.assertEqual(fields[-64:] == materials[0][-64:],version==1)
                draft[-416:-352] = bytes.fromhex(h(54))
                Path(args[args.index('--out')+1]).write_bytes(draft)
                return dict(selectedBlock=h(55),profile=h(8),canonicalOfferHex=draft.hex(),candidateSnapshot=h(54))
            j.resident.job_draft(cli,0,request)

    def test_stale_opening_or_model_is_rejected(self):
        for field,value in [('max_positions',120),('vocab',129),('prompt',list(range(69)))]:
            with patch.dict(self.config,{field:value}),self.assertRaises(ValueError):
                self.encode()
        with patch.dict(self.plan,decision=h(5)),self.assertRaises(ValueError):
            self.encode()
        with patch.dict(self.config['classIdentity'],layout=h(69)),self.assertRaises(ValueError):
            self.encode()
        (self.home/'src').write_bytes(b'changed')
        with self.assertRaises(ValueError):
            self.encode()

    def test_finite_funds_and_original_clocks(self):
        for row,key,value in [(self.config['review'],'fee_maximum_sompi',17),
                              (self.config['review'],'original_deadline_daa',67),
                              (self.config['quote'],'deadline',290),
                              (self.config['original'],'maximum_fee',16),
                              (self.config['quote']['limits'],'max_reward',51),
                              (self.profile['court'],'source_body_bytes',1212),
                              (self.config,'deadline_exclusive_daa',215)]:
            with self.subTest(field=key),patch.dict(row,{key:value}),self.assertRaises(ValueError):
                self.encode()

    def test_existing_material_is_immutable(self):
        raw = self.encode()
        with patch.object(j,'_build',return_value=raw):
            pin = j.prepare(self.home,self.plan,self.config)
            self.assertEqual(pin,sha256(raw).hexdigest())
            self.plan['materialsSha256'] = pin
            self.assertEqual(j.verify(self.home,self.plan,self.config),pin)
            self.assertEqual(j.prepare(self.home,self.plan,self.config),pin)
            (self.home/j.MATERIALS).write_bytes(raw+b'0')
            with self.assertRaises(ValueError):
                j.verify(self.home,self.plan,self.config)
            with self.assertRaises(ValueError):
                j.prepare(self.home,self.plan,self.config)

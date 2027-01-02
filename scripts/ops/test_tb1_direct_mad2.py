"""W13 role assignment and payment provenance. No signatures, network or live grants."""
from copy import deepcopy
from hashlib import sha256, sha3_512
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

from test_tb1_direct_launch import base, direct, plan, public, h
from test_tb1_direct_pair import selected, purpose
from testnet12_tb1_edge_worker import direct_allocation as a
import testnet12_tb1_paired_model as model


class DirectAdmission(TestCase):
    def setUp(self):
        directory = Path(self.enterContext(TemporaryDirectory())).resolve()
        root = self.root = directory/'setup'
        root.mkdir(mode=0o700)
        self.enterContext(patch.object(base,'check_genesis_openssl',return_value='fixture'))
        self.enterContext(patch.object(base,'_derive_public_key',side_effect=public))
        rules = dict(version=6, originMs=10000, intervalMs=1000, slotLimit=48000,
                     order=[2,0,1,3], faults=1, quorum=3, skewMs=10,
                     signatureMs=35, propagationMs=50, verificationMs=20)
        path = directory/'terms.json'
        path.write_text(json.dumps(dict(plan(),carriage=rules)))
        digest = base.prepare_direct(root,path)
        direct.create(root/'node-1/model-payer.seed',bytes([71])*32)
        self.wire = (root/direct.MANIFEST).read_bytes()
        self.native = dict(genesis=h(3),network='devnet-1',manifestSha256=digest,premineTxid=h(4),
                           shortCourtProfile=False,deferredListing=dict(model=model.g.SMOL,artifact=model.g.INVENTORY),
                           tb1DirectService=dict(openDaa=16),fullDaa=15,tb1CarriageVersion=6)
        self.enterContext(patch.object(a.launch,'profile',return_value=(None,self.wire)))
        self.duty = json.loads(a.launch.local.ECONOMICS.read_bytes())['palw_common_duty']
        self.addresses = []
        for i in range(4):
            keys = root/f'node-{i+1}/keys'
            self.addresses.append(tuple(a.launch.local.dev_address(a.sponsor_public(keys/k))
                for k in (f'bond-{i}-owner.seed','direct-payer.seed','ready-fee.seed')))

    def book(self):
        pair = dict(supplier=4,producer=purpose(15),operatorCapsSompi=[10000]*3,
                    jobs=[{k:purpose(15) for k in a.PAIR_FEES} for _ in range(2)])
        routes = a._pair_routes(pair,self.addresses,self.wire)
        meta = a._admission_routes(self.root,self.native,self.wire,self.addresses,routes,self.duty,15)
        program = a.launch.local.first_candidate()
        registration = sha3_512(b'MISAKA/MAD2/registered-hex64/v1'+bytes.fromhex(''.join(
            program[k] for k in ('classId','inventoryRoot','container','programDisclosureHex')))).hexdigest()
        opening = dict(artifactRoot=program['inventoryRoot'],generation=1,kernelContract=h(7),
                       descriptor=program['descriptor'],registrationRef=registration)
        window = dict(bindingFromDaa=14,heartbeatIntervalMs=120000,allocationFromDaa=11,epochDaa=720,seasoningEpochs=1,fromDaa=16,untilExclusive=731,serviceUntilExclusive=4112,serviceBondSompi=20165333013,
                      planId=meta['planId'],policy=meta['authority']['policy'])
        a.retained(self.root/'direct-first-listing.json',a.canonical(dict(window=window,opening=opening)))
        meta.update(a._first_listing(self.root,self.native,meta))
        spec = dict(join=purpose(12),registration=purpose(14),ready=[purpose(15)])
        lanes = [a._lane(i,self.native,dict(feeCapSompi=4000000),spec,self.addresses[i],20,route)
                 for i,route in enumerate(routes)]
        return dict(identity=dict(genesis=self.native['genesis']),lanes=lanes,admission=meta,paidPair=pair)

    def read(self, book, data):
        return a.selected_admission(self.root,self.native,book,data,
            dict(confirmationSha256=a.f.pin(data),checkpoint=dict(genesis=self.native['genesis'])))

    def test_assignment_not_legacy_plan_or_foreign_custody(self):
        doc, _, _, _ = model.direct_committee(self.wire,self.native)
        raw = self.wire[model.PLAN_START:model.PLAN_START+model.PLAN_LEN]
        self.assertEqual(doc['planId'],raw[:64].hex())
        self.assertNotEqual(doc['planId'],sha3_512(b'MISAKA/private/TB1/isolated-bootstrap/v1'+raw).hexdigest())
        self.assertEqual(bytes.fromhex(doc['mad2EnrollmentPayloadHex']),b'MAD2AU01'+raw+bytes.fromhex(doc['mad2TermsHex']))
        with self.assertRaises(ValueError):
            model.committee(self.wire,self.native)
        for i in (model.PLAN_START,model.PLAN_START+64,model.PLAN_START+model.PLAN_LEN-1,
                  model.BOND_START+16*model.KEY_WIDTH):
            changed = bytearray(self.wire)
            changed[i] ^= 1
            with self.assertRaises(ValueError):
                model.direct_committee(bytes(changed),dict(self.native,manifestSha256=sha256(changed).hexdigest()))
        (self.root/'node-8/keys/bond-7-owner.seed').write_bytes(bytes([99])*32)
        with self.assertRaises(ValueError):
            self.book()

    def test_disjoint_funding_grants_and_clock(self):
        book = self.book()
        self.assertEqual(book['admission']['serviceUntilExclusive'],4112)
        self.assertEqual(book['admission']['voteSlots'],[0,1,2])
        self.assertEqual([len(lane['rows']) for lane in book['lanes']],[7]*4)
        paid = a._paired_rows(book)
        selected_book = self.read(book,selected(book))
        self.assertEqual(len(paid),9)
        self.assertEqual(len(selected_book['coins']),7)
        self.assertEqual(len(selected_book['grants']),6)
        self.assertEqual(len({r['transactionId'] for r in selected_book['coins'].values()} |
                             {r['transactionId'] for r in paid.values()}),16)
        for name,g in selected_book['grants'].items():
            self.assertEqual(g['fee_cap'],model.m.CAPS[name])
            self.assertEqual(Path(g['payer_seed']).name,'treasury.seed' if name=='committeeEnrollment' else 'model-payer.seed')

    def test_clock_floor_before_first_signature(self):
        from testnet12_tb1_edge_worker.direct_admission import preparation
        proposal = dict(activation_daa=16,exec_annex=dict(activation_daa=26),maturity=dict(from_daa=16))
        book = self.book()
        self.assertEqual(preparation(book,proposal,3000),dict(
            earliestFundingDaa=14,bindingParentDaa=14,enrollmentParentDaa=16,capitalChildDaa=24,
            heartbeatIntervalMs=120000,minimumElapsedMs=2880000))
        for changed,seconds in [(proposal,2880),(dict(proposal,activation_daa=17,exec_annex=dict(activation_daa=28)),3000),
                (dict(proposal,exec_annex=dict(activation_daa=18)),3000),(dict(proposal,maturity=dict(from_daa=14)),3000)]:
            with self.assertRaises(ValueError):
                preparation(book,changed,seconds)
        book['lanes'][0]['rows'][-1]['matureDaa']=13
        with self.assertRaisesRegex(ValueError,'owner funding'):
            preparation(book,proposal,3000)

    def test_five_genesis_models_need_only_the_first_worker_grant(self):
        import struct
        g = model.g
        rows = [dict(model=g.SMOL, artifact=g.INVENTORY, container=g.CONTAINER, acceptedModel=h(10))]
        rows += [dict(model=m) for m in sorted(h(n) for n in range(11,15))]
        native = dict(splitGenesis=True, genesisModels=rows)
        amount = 20_165_333_013
        self.assertEqual(g.initial_capital({}, amount), [[g.SMOL, amount]])
        vector = g.initial_capital(native, amount)
        self.assertEqual(sum(v for _,v in vector), amount)
        self.assertEqual(vector, [[g.SMOL,amount]])
        self.assertEqual(sum(t["splitSompi"] for t in g.continuity_targets(native, amount)), 0)
        def check(v):
            packet = (bytes([1,0,140])+bytes.fromhex(h(19))+struct.pack("<II",0,len(v))
                      + b"".join(bytes.fromhex(m)+struct.pack("<Q",a) for m,a in v)+struct.pack("<QI",1,4627)+bytes(4627))
            g.check_packet("capital",dict(capitalAssignmentCarrier=packet),h(19),amount,None,None,native=native)
        check(vector)
        for bad in (vector[:-1], [[g.SMOL, amount-1]], [[rows[1]["model"],amount]], vector[:1]*5):
            with self.assertRaises(ValueError):
                check(bad)
        self.assertEqual(g.initial_capital(native, 4), [[g.SMOL,4]])
        with self.assertRaises(ValueError):
            g.initial_capital(dict(native,genesisModels=rows[:4]+rows[1:2]),amount)

    def test_capital_child_is_not_an_active_market(self):
        from testnet12_tb1_edge_worker.direct_admission import preparation, market_opening
        proposal = dict(activation_daa=16,exec_annex=dict(activation_daa=26),maturity=dict(from_daa=16))
        calendar = preparation(self.book(),proposal,3000)
        for remaining in (3000,3120):
            with self.assertRaisesRegex(ValueError,'selected market DAA 26 requires at least 3120000 ms'):
                market_opening(calendar,26,remaining)
        for bad in (dict(calendar,heartbeatIntervalMs=119000),dict(calendar,minimumElapsedMs=0)):
            with self.assertRaisesRegex(ValueError,'different single-leader'):
                market_opening(bad,26,3000)
        with self.assertRaisesRegex(ValueError,'different single-leader'):
            market_opening(calendar,25,3000)

    def test_third_job_only_uses_spare_w14_turns(self):
        book = self.book()
        with self.assertRaisesRegex(ValueError,'round 4 storageMass'):
            self._third_job(deepcopy(book),100_000_000)
        self._third_job(book,300_000_000)

    def _third_job(self,book,amount):
        native = dict(self.native,splitGenesis=True)
        pair = book['paidPair']
        pair['continuation'] = {kind:dict(purpose(15),availableSompi=amount) for kind in a.PAIR_FEES}
        with self.assertRaises(ValueError):
            a._continuation_routes(self.native,pair,self.addresses,self.wire)
        follows = a._continuation_routes(native,pair,self.addresses,self.wire)
        spec = dict(join=purpose(6),registration=purpose(8),ready=[purpose(9)])
        for i,lane in enumerate(book['lanes']):
            extra = [(r['stage'],dict(availableSompi=r['allocationTargetSompi'],capSompi=r['capSompi'],matureDaa=9),
                      r['address']) for r in lane['rows'][3:]]
            lane = a._lane(i,native,dict(feeCapSompi=4000000),spec,self.addresses[i],36,extra,follow=follows[i])
            self.assertEqual(len(lane['ready']),1)
            self.assertEqual([len(b['rows']) for b in a.chains(lane)],[4,4])
            book['lanes'][i] = lane
        self.assertEqual([r['transactions'] for r in a.funding_rounds(book['lanes'])],[8]*4)
        rows = a._paired_rows(book)
        self.assertEqual(len({r['transactionId'] for r in rows.values()}),13)
        for k in a.PAIR_FEES:
            self.assertEqual(rows[k+'2']['address'],rows[k+'0']['address'])
        from testnet12_tb1_edge_worker.job_plan import SMOL
        counts = {SMOL:3,**{h(i):2 for i in range(81,86)}}
        limits = dict(modelJobCounts=counts,sessionMaxRequests=13,budgetSompi=a.CEILINGS,
                      fundingLimitSompi=25_000_000_000,followerFeesSompi=dict(final=4,replay=5,award=6))
        book.update(budgetSompi=a.CEILINGS,supplierPrincipalSompi=20_165_333_013,
                    protected=[a.f.out(h(600),i) for i in range(20)],
                    otherReservationsSompi=dict(allocationsIncludingSplit=23_000_000_000,splitFees=0))
        a.continuation_budget(book,limits)
        with self.assertRaises(ValueError):
            a.continuation_budget(book,None)
        with patch.dict(book['otherReservationsSompi'],allocationsIncludingSplit=20_165_333_013), \
                self.assertRaisesRegex(ValueError,'supplier principal'):
            a.continuation_budget(book,limits)
        book['protected'].pop()
        with self.assertRaisesRegex(ValueError,'separate fee inputs'):
            a.continuation_budget(book,limits)
        del pair['continuation']
        with self.assertRaises(ValueError):
            a._paired_rows(book)

    def test_prebound_catalog_has_no_registration_payment_or_signature_stage(self):
        from testnet12_tb1_edge_worker.direct_admission import _stages, preparation
        from w15_fixture import catalog
        book = self.book()
        rows = catalog()
        rows[0].update(boundAtGenesis=True, container=model.g.CONTAINER)
        native = dict(self.native, splitGenesis=True, genesisModels=rows)
        book.update(genesisModels=rows)
        meta = book["admission"]
        meta.update(boundAtGenesis=True, bindingFromDaa=0, genesisReference=rows[0]["acceptedModel"], bindingCapSompi=0)
        pair = book["paidPair"]
        lanes = a._pair_routes(pair,self.addresses,self.wire)
        with patch.object(model, "direct_committee", return_value=model.direct_committee(self.wire,self.native)):
            plan = a._admission_routes(self.root,native,self.wire,self.addresses,lanes,self.duty,15)
        self.assertEqual(plan["bindingCapSompi"],0)
        self.assertEqual(plan["voteSlots"],[])
        spec = dict(join=purpose(12),registration=purpose(14),ready=[purpose(15)])
        book["lanes"] = [a._lane(i,native,dict(feeCapSompi=4000000),spec,self.addresses[i],20,route)
                         for i,route in enumerate(lanes)]
        self.assertEqual(len(a._paired_rows(book)),9)
        self.assertEqual(_stages(meta),("enroll","capital"))
        flat = [r for lane in book["lanes"] for r in lane["rows"]]
        self.assertEqual([r["transactions"] for r in a.funding_rounds(book["lanes"])],[8,8,8])
        self.assertNotIn("modelBinding",[r["stage"] for r in flat])
        held = a._budget(a.CEILINGS,dict.fromkeys(a.CEILINGS,0),dict(cumulativeCapSompi=3600000,exposureSompi=100),
                         flat,admission=meta)["heldSompi"]
        self.assertEqual(held["dedicatedGenesisFees"],0)
        self.assertGreater(min(held["committee"],held["capital"],held["roles"]),0)
        prefix = preparation(book,dict(activation_daa=16,exec_annex=dict(activation_daa=24),maturity=dict(from_daa=16)),3000)
        self.assertIsNone(prefix["bindingParentDaa"])
        self.assertEqual((prefix["enrollmentParentDaa"],prefix["capitalChildDaa"]),(16,20))
        meta["bindingFromDaa"] = 14
        with self.assertRaisesRegex(ValueError, "prebound"):
            preparation(book,dict(activation_daa=16,exec_annex=dict(activation_daa=24)),3000)
        del rows[0]["boundAtGenesis"]
        with self.assertRaises(ValueError):
            a._paired_rows(book)

    def test_initial_genesis_drops_only_model_proposal_and_vote(self):
        from testnet12_tb1_edge_worker.direct_admission import initial_calendar
        book = self.book()
        book["admission"].update(bindingFromDaa=8,allocationFromDaa=5,serviceFromDaa=10,genesisReference=h(39))
        spec = dict(join=purpose(6),registration=purpose(8),ready=[purpose(9)])
        moved = next(r for r in book['lanes'][2]['rows'] if r['stage']=='capitalAssignmentCarrier')
        book['lanes'][2]['rows'].remove(moved)
        book['lanes'][1]['rows'].append(moved)
        for i,lane in enumerate(book['lanes']):
            extra = [(r['stage'],dict(availableSompi=r['allocationTargetSompi'],capSompi=r['capSompi'],matureDaa=9),
                      r['address']) for r in lane['rows'][3:] if r["stage"] not in ("proposalCarrier1","proposalCarrier2","quorumCarrier")]
            book['lanes'][i] = a._lane(i,dict(self.native,splitGenesis=True,genesisModels=[]),dict(feeCapSompi=4000000),
                                       spec,self.addresses[i],36,extra)
        proposal = dict(activation_daa=10,exec_annex=dict(activation_daa=20),maturity=dict(from_daa=10))
        fixed = dict(splitGenesis=True,registrationVersion=2,startUntilDaa=36)
        result = initial_calendar(book,proposal,dict(activation_daa=21),fixed,2401)
        self.assertEqual([r["transactions"] for r in result["fundingRounds"]],[8,8,8,1])
        self.assertEqual(result["prefix"]["capitalChildDaa"],14)
        self.assertEqual(result["minimumElapsedMs"],2400000)
        self.assertFalse(result["launchAuthorized"])

    def test_split_selected_owner_change_and_market_boundary(self):
        from testnet12_tb1_edge_worker.direct_admission import initial_calendar
        book = self.book()
        book['admission'].update(bindingFromDaa=8,allocationFromDaa=5,serviceFromDaa=10)
        spec = dict(join=purpose(6),registration=purpose(8),ready=[purpose(9)])
        for i,lane in enumerate(book['lanes']):
            extra = [(r['stage'],dict(availableSompi=r['allocationTargetSompi'],capSompi=r['capSompi'],matureDaa=9),
                      r['address']) for r in lane['rows'][3:]]
            book['lanes'][i] = a._lane(i,dict(self.native,splitGenesis=True),dict(feeCapSompi=4000000),
                                       spec,self.addresses[i],36,extra)
        proposal = dict(activation_daa=10,exec_annex=dict(activation_daa=20),maturity=dict(from_daa=10))
        fixed = dict(splitGenesis=True,registrationVersion=2,startUntilDaa=36)
        args = book, proposal, dict(activation_daa=21)
        result = initial_calendar(*args,fixed,2401)
        self.assertEqual([r['transactions'] for r in result['fundingRounds']],[8,8,8,4])
        self.assertEqual(result['prefix']['capitalChildDaa'],18)
        self.assertEqual(result['minimumElapsedMs'],2400000)
        self.assertEqual(result['earliestStartParentMs'],2640000)
        from types import SimpleNamespace
        from testnet12_tb1_edge_worker.direct_activation import check_opening
        timeline = SimpleNamespace(begin=20,end=30,rows=[dict(daa=i,realMs=120000*i) for i in range(30)])
        service = dict(marketReadyEdge=20,candidates=[dict(seatRegistrationEdges=[21,22,23,24],terms=[dict(startEdge=26)])])
        check_opening(timeline,service,result)
        for edge,change in [(20,dict(daa=19)),(20,dict(realMs=2399999)),(21,dict(daa=20)),(25,dict(daa=21))]:
            with patch.dict(timeline.rows[edge],change),self.assertRaises(ValueError):
                check_opening(timeline,service,result)
        self.assertFalse(result['launchAuthorized'])
        for change,seconds in [({},2400), (dict(startUntilDaa=22),3000), (dict(splitGenesis=False),3000)]:
            with self.assertRaises(ValueError):
                initial_calendar(*args,dict(fixed,**change),seconds)
        lane = book['lanes'][0]
        branches = a.chains(lane)
        account = dict(identity=book['identity'],payer=lane['payer'])
        ids = [a.f.terms(account,r,dict(outpoint=r['source']))['journalId'].split('/')[1] for r in lane['rows']]
        for indices in [(3,), (0,3), (0,3,4), range(7)]:
            a.check_journal_prefixes(branches,account,{ids[i] for i in indices})
        for indices in [(1,3),(0,4)]:
            with self.assertRaises(ValueError):
                a.check_journal_prefixes(branches,account,{ids[i] for i in indices})
        lane['secondRoot'] = lane['root']
        with self.assertRaises(ValueError):
            initial_calendar(*args,fixed,3000)

    def test_registration_stability_requires_another_daa_before_start(self):
        from testnet12_tb1_edge_worker.direct_admission import initial_calendar
        # Arithmetic only. Give the old calendar more time to isolate
        # the later Role and registration cuts. No session is created.
        proposal = dict(activation_daa=16,exec_annex=dict(activation_daa=26),maturity=dict(from_daa=16))
        fixed = dict(registrationVersion=2,startUntilDaa=29)
        args = self.book(), proposal, dict(activation_daa=27)
        for seconds,reason in [(3000,"selected market"), (3360,"initial Start parent")]:
            with self.assertRaisesRegex(ValueError, reason):
                initial_calendar(*args,fixed,seconds)
        with self.assertRaisesRegex(ValueError,"no stable registration"):
            initial_calendar(*args,dict(fixed,startUntilDaa=28),3361)
        result = initial_calendar(*args,fixed,3361)
        self.assertEqual(result['registrationDepth'],dict(selectedEdges=3,blue=3,daa=1))
        self.assertEqual(result['minimumElapsedMs'],3360000)
        self.assertFalse(result['launchAuthorized'] or result['jointReadyObserved'])

    def test_independent_owner_paths_and_ready_clock_are_not_activation(self):
        from t13_prefix_comparison import compare, ready_floor
        book = self.book()
        report = compare(book)
        self.assertEqual([r['transactions'] for r in report['splitRounds']],[8,8,8,4])
        self.assertEqual([r['marketDaa'] for r in report['scenarios']],[26,26,20])
        self.assertEqual([r['stableParentMinimumMs'] for r in report['scenarios']],[3360000,3360000,2640000])
        self.assertEqual(report['readyDelayConsensusMs'],[1500002,2100001])
        self.assertFalse(report['signingAuthorized'] or report['launchAuthorized'] or report['measured'])
        self.assertEqual(ready_floor(100,600100,8)['jointReadyFromMs'],4500101)
        for args in [(10,9,0),(0,0,2**64-1)]:
            with self.assertRaises(ValueError):
                ready_floor(*args)
        book['lanes'][0]['rows'][1]['source']['index'] = 0
        with self.assertRaises(ValueError):
            compare(book)

    def test_market_floor_uses_actual_cut_and_remaining_time(self):
        from testnet12_tb1_edge_worker.direct_admission import market_opening
        # Arithmetic fixture only. No shorter governance fence is installed.
        calendar = dict(heartbeatIntervalMs=120000,capitalChildDaa=22,minimumElapsedMs=2640000)
        self.assertEqual(market_opening(calendar,24,2880.001),2880000)
        with self.assertRaises(ValueError):
            market_opening(calendar,24,2880)
        with self.assertRaises(ValueError):
            market_opening(calendar,25,3000)

    def test_first_listing_is_bound_to_service_term_and_opening(self):
        book = self.book()
        self.assertEqual(book['admission']['deadlineExclusive'],731)
        path = self.root/'direct-first-listing.json'
        original = json.loads(path.read_bytes())
        for section, key, value in [('opening','registrationRef',h(23)),('opening','kernelContract',h(42)),
                                ('window','fromDaa',12),('window','bindingFromDaa',13),('window','heartbeatIntervalMs',1000),('window','untilExclusive',732),
                                ('window','planId',h(17)),('window','serviceUntilExclusive',4136)]:
            bad = deepcopy(original)
            bad[section][key] = value
            path.write_bytes(a.canonical(bad))
            with self.assertRaises(ValueError):
                self.read(book,selected(book))

    def test_missing_reordered_relabelled_or_unfunded_carriers(self):
        book = self.book()
        data = selected(book)
        for field in ('address','stage','capSompi','allocationTargetSompi'):
            bad = deepcopy(book)
            row = next(r for r in bad['lanes'][0]['rows'] if r['stage']=='committeeEnrollment')
            row[field] = dict(address=self.addresses[2][0],stage='quorumCarrier',capSompi=1,allocationTargetSompi=123)[field]
            with self.assertRaises(ValueError):
                self.read(bad,selected(bad))
        for mutate in ('missing','reordered','unconfirmed','change'):
            bad = deepcopy(data)
            if mutate=='missing':
                bad['outputs'].pop()
            if mutate=='reordered':
                bad['receipts'].reverse()
            if mutate=='unconfirmed':
                bad['kind']='await-selection'
            if mutate=='change':
                bad['outputs'][-1]['outpoint']['index']=1
            with self.assertRaises(ValueError):
                self.read(book,bad)
        (self.root/'node-1/model-payer.seed').write_bytes(bytes([101])*32)
        with self.assertRaises(ValueError):
            self.read(book,data)

    def test_existing_budget_caps_include_all_four_mad2_and_tb1_seats(self):
        book = self.book()
        rows = [r for lane in book['lanes'] for r in lane['rows']]
        fixed = dict(cumulativeCapSompi=3600000,exposureSompi=100)
        other = dict.fromkeys(a.CEILINGS,0)
        def budget(prior):
            return a._budget(a.CEILINGS,prior,fixed,rows,admission=book['admission'])
        held = budget(other)['heldSompi']
        self.assertEqual(held['roles'],3600000+4*(2000000+100))
        self.assertEqual(held['splitFees'],14000000)
        self.assertEqual(held['committee'],4*20165333013)
        self.assertEqual(held['dedicatedGenesisFees'],5000000)
        for key in ('capital','committee','roles','dedicatedGenesisFees'):
            with self.assertRaises(ValueError):
                budget(dict(other,**{key:a.CEILINGS[key]-held[key]+1}))


class DirectSelection(TestCase):
    def setUp(self):
        from testnet12_tb1_edge_worker import direct_admission as worker
        from unittest.mock import Mock
        self.w = worker
        self.peers = [Mock() for _ in range(8)]
        self.before = dict(sink=h(10),daa=16,virtual=17,blue=26)
        self.child = dict(sink=h(12),parent=h(11),daa=18,virtual=19,blue=28)
        self.market = Mock()
        self.market.originals.return_value = {
            'committeeBondConsent':dict(transactionId=h(2),signedHash=h(4)),
            'committeeEnrollment':dict(transactionId=h(1),signedHash=h(3))}
        self.market.check_body.return_value = h(11)
        self.receipts = {h(i):dict(parent=h(11),sources=[h(11)],transactionId=h(i),signedHash=h(i+2),
                                  acceptingBlock=h(12),acceptingDaa=18,acceptedRoot=h(21)) for i in (1,2)}
        for peer in self.peers:
            peer.call.return_value = dict(block=dict(verboseData=dict(selectedParentHash=h(10))))

    def accept(self, last=None):
        replies = [self.receipts]*7 + [self.receipts if last is None else last]
        with patch.object(self.w,'batch_receipts',side_effect=replies):
            return self.w._acceptance(self.peers,self.before,self.child,self.market,'enroll',lambda:None)

    def test_first_listing_requires_space_before_both_boundaries(self):
        meta = dict(bindingFromDaa=15,allocationFromDaa=11,serviceFromDaa=17,deadlineExclusive=731,serviceUntilExclusive=4112)
        self.assertEqual(self.w.window(meta,16,27),(15,25))
        self.assertEqual(self.w.window(meta,18,28),(16,26))
        for start,end in [(16,26),(722,732),(18,18)]:
            with self.assertRaises(ValueError):
                self.w.window(meta,start,end)

    def test_enrollment_precedes_consent_even_after_sorted_json(self):
        items = self.market.originals('enroll')
        self.assertEqual(list(self.w._ordered_ids('enroll',items)), [h(1),h(2)])
        for key in ('transactionId','signedHash'):
            bad = deepcopy(items)
            bad['committeeBondConsent'][key] = bad['committeeEnrollment'][key]
            with self.assertRaises(ValueError):
                self.w._ordered_ids('enroll',bad)

    def test_each_observer_must_confirm_the_same_source_and_signed_pair(self):
        self.assertEqual(self.accept(),self.receipts)
        self.assertEqual(self.market.check_body.call_count,8)
        for key,value in [('signedHash',h(77)),('parent',h(31)),('sources',[h(11),h(20)]),
                          ('acceptingBlock',h(31)),('acceptingDaa',19),('acceptedRoot',h(222))]:
            bad = deepcopy(self.receipts)
            bad[h(1)][key] = value
            with self.assertRaises(ValueError):
                self.accept(bad)
        self.peers.pop()
        with self.assertRaises(ValueError):
            self.accept()

    def test_lost_parent_or_late_child_blocks_handoff(self):
        self.peers[-1].call.return_value['block']['verboseData']['selectedParentHash']=h(28)
        with self.assertRaisesRegex(ValueError,'different MAD2 source'):
            self.accept()
        self.child['daa'] += 1
        with self.assertRaisesRegex(ValueError,'acceptance position'):
            self.accept()

    def test_selected_vote_must_be_ours_at_capital_handoff(self):
        from types import SimpleNamespace
        worker = self.w._Admission.__new__(self.w._Admission)
        worker.native = {}
        worker.session = SimpleNamespace(records=dict(proposal=dict(block=h(11)),vote=dict(block=h(13)),
            capital=dict(child=h(16))),marker=h(25),authority=dict(block=h(9)),opening=dict(descriptor=h(22)))
        row = dict(effectiveAdmissionBlock=h(13),effectiveAdmissionAnchor=h(11),effectiveAdmissionMarker=h(25),
                   effectiveAdmissionAuthority=dict(block=h(9)),effectiveAdmissionOpening=dict(descriptor=h(22)),
                   effectiveAdmissionYes=True)
        def check(value):
            worker.confirm(dict(point=dict(block=h(16)),models={self.w.g.SMOL:[None,dict(model=value)]}))
        check(row)
        for name in row:
            with self.assertRaises(ValueError):
                check(dict(row,**{name:None}))

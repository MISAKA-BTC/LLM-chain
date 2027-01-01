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

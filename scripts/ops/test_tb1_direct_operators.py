"""Synthetic public records and fake CLI only. No node, seed, signature or broadcast."""
from hashlib import sha256, sha3_512
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, patch
import json

from testnet12_tb1_edge_worker import direct_operators as o
from testnet12_tb1_edge_worker.direct_allocation import f


def h(n):
    return f'{n:0128x}'


def point(n,i=0):
    return dict(transactionId=h(n),index=i)


def store(path,data):
    raw = data if isinstance(data,bytes) else o.canonical(data)
    o.retained(path,raw)
    return dict(path=str(path),sha256=sha256(raw).hexdigest())


class Operators(TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = self.root = Path(temp.name).resolve()
        wire = bytearray(102246)
        wire[:8] = b'MSKPDW10'
        public = self.public = {}
        for i in o.SEATS:
            keys = root/f'node-{i+1}'/'keys'
            keys.parent.mkdir(mode=0o700)
            keys.mkdir(mode=0o700)
            for j,kind in enumerate(('owner','operator')):
                key = bytes([2*i+j])*2592
                offset = 13236+5184*i+2592*j
                wire[offset:offset+2592] = key
                public[keys/f'bond-{i}-{kind}.seed'] = key
        manifest = store(root/o.MANIFEST,bytes(wire))['sha256']
        self.native = dict(network='devnet-1',genesis=h(1),manifestSha256=manifest,premineTxid=h(2),
                           directRegistration=dict(version=2))
        self.network = o.network_domain('devnet-1',h(1))
        self.policy = dict(role_liability_sompi=[12,13],role_fee_cap_sompi=[33,15],
                           replacement_fee_cap_sompi=[11,28],max_registered_operators=3,max_operator_registrations=3)
        for mock in (patch.object(o.base,'check_genesis_openssl'),patch.object(o.direct_gateways,'_public',
                     side_effect=lambda path,executable:public[path]),patch.object(o.direct_job,'_review_policy',
                     return_value=bytes.fromhex(h(9))),patch.object(o.direct_job,'active_profile',
                     return_value=dict(network=self.network.hex(),review=self.policy))):
            mock.start()
            self.addCleanup(mock.stop)
        grant = store(root/'grant',dict(seats=[dict(limits=dict(maximum_total_fees_sompi=25),
                            inputs=[point(50+i)]) for i in range(4)]))
        topology = store(root/'topology',dict(producerFeeCandidates=[dict(outpoint=point(60))]))
        budget = dict(o.CEILINGS,roles=300)
        self.service = dict(firstModel=h(3),launch=dict(session='a',directHolder=grant,topology=topology),
            budgetSompi=budget,candidates=[dict(cumulativeCapSompi=100)],models={h(3):dict(inputs=[point(61),point(62)])})
        self.allocation = dict(version=1,session='a',identity=dict(genesis=h(1),manifestSha256=manifest),
                budgetSompi=budget,remainingSompi=dict(roles=90),heldSompi=dict(roles=200),otherReservationsSompi=dict(roles=10),
                protected=[point(2,41+i) for i in o.SEATS]+[point(60),point(61),point(50),point(63)],
                lanes=[dict(root=dict(outpoint=point(48)),rows=[dict(transactionId=h(63))])])
        store(root/'direct-allocation.json',self.allocation)
        store(root/'direct-allocation-confirmed.json',dict(kind='confirmed',planSha256=f.pin(self.allocation)))
        self.seats = [dict(seat=i,controlGroup=h(10+i),abilityCommitment=h(20+i),
                           fee=dict(point(2,41+i),availableSompi=1000,capSompi=30,matureDaa=4)) for i in o.SEATS]
        job = bytearray(4399)
        job[256:320] = bytes.fromhex(h(13))
        job[320:384] = job[3477:3541] = bytes.fromhex(h(3))
        job[-448:-384] = bytes.fromhex(h(7))
        fee,review = bytearray(2716),bytearray(482)
        fee[2592:2660] = o.r._point(point(61))
        review[2:66] = bytes.fromhex(h(9))
        review[194:262] = o.r._point(point(2,4))
        review[310:378] = o.r._point(point(62))
        fee[2660] = review[378] = 1
        materials = store(root/o.direct_job.MATERIALS,b'\x00'+job+fee+review)
        self.plan = dict(profile=h(4),model=h(3),candidateIndex=0,servicePlanSha256='2'*64,
                materialsSha256=materials['sha256'],operators=self.seats,job=dict(expires_daa=100,
                maximum_total_original_fees_sompi=2,maximum_total_review_fees_sompi=2,
                original_fee_inputs=[point(61)],review_fee_inputs=[point(62)]))
        self.rows = self.validate()
        self.sent = []
        self.view = dict(block=h(100),daa=5,genesis=h(1),virtualDaa=6,coinbaseSpendMaturity=3)
        self.cli = Mock(side_effect=self.issue)
        self.cli.nodes = list(range(8))
        self.cli.rpc.side_effect = self.read
        self.cli.observe.side_effect = self.observe
        self.guard = Mock()
        self.capability = True

    def validate(self):
        return o.validate(self.root,self.native,self.plan,self.service)

    def advance(self,edge,**kwargs):
        self.view.update(block=h(100+edge),daa=5+edge,virtualDaa=6+edge)
        return o.advance(self.root,self.native,self.plan,self.service,self.view,self.cli,self.guard,**kwargs)

    def read(self,i,method,args):
        if method=='getPalwBondDetail':
            bond = args['bond']
            row = self.rows[int(bond.split(':')[1])-5]
            detail = dict(kind='palwBondDetail',bond=bond,status='active',operatorId=row['operator'],
                          capableClasses=list(self.service['models']) if self.capability else [])
            return dict(available=True,found=True,viewJson=json.dumps(detail))
        self.assertEqual(method,'getPalwAcceptanceReads')
        coins = []
        for p in args['outpoints']:
            row = self.rows[int(p.split(':')[1])-46]
            coins.append(dict(outpoint=p,present=True,scriptVersion=0,scriptHex='76c440'+row['payout']+'88a6',
                              amount=1000,isCoinbase=True,blockDaaScore=1))
        return dict(sink=self.view['block'],virtualDaa=self.view['virtualDaa'],available=True,
                    reserveBalances=[],outpoints=coins)

    def observe(self,i,kind,key):
        self.assertEqual(kind,'minimal-operator-preflight-v2')
        tip,data = key.split('/')
        raw = bytes.fromhex(data)
        n = int.from_bytes(raw[3058:3062],'little')
        row = self.rows[n-5]
        return dict(version=2,selectedBlock=tip,candidateDaa=self.view['virtualDaa'],network=self.network.hex(),
            registration=sha3_512(o.DOMAIN+raw).hexdigest(),profile=h(4),reviewPolicy=h(9),operator=row['operator'],
            bond=f'{h(2)}:{n}',generation=1,previous='0'*128,effectiveFromDaa=self.view['daa'],controlGroup=h(10+n),
            workerKeyHex=row['worker'].hex(),bondKeyHex=row['signer'].hex(),payout=row['payout'],
            roleLiabilitySompi=['12','13'],roleFeeCapSompi=['33','28'],canonicalBodyHex=data,
            signed=False,admissionProven=False,fundsReserved=False)

    def issue(self,i,*args):
        self.assertEqual(args[0],'palw')
        if args[1]=='minimal-operator':
            opts = dict(zip(args[2:-2:2],args[3:-2:2],strict=True))
            self.assertEqual(args[-2:],('--submit','--json'))
            self.assertEqual(opts['--fee-input'],f'{h(2)}:{41+i}')
            self.assertEqual(opts['--payer-key-file'],opts['--bond-key-file'])
            self.assertEqual(opts['--pinned-block'],self.view['block'])
            self.assertEqual(opts['--max-fee'],'30')
            packet = Path(opts['--out'])
            self.assertFalse(packet.exists())
            store(packet,b'synthetic')
            self.sent.append(i)
            raw = Path(opts['--registration']).read_bytes()
            return dict(version=2,kind='minimal-operator-registration',transaction=h(200+i),
                registration=sha3_512(o.DOMAIN+raw).hexdigest(),operator=self.rows[i-5]['operator'],
                selectedBlock=self.view['block'],generation=1,feeSompi='28',savedTransaction=str(packet),
                submitted=True,acceptanceConfirmed=False)
        self.assertEqual(args[1:3],('service-receipt','--packet'))
        self.assertEqual(len(args),4)
        intent = json.loads((Path(args[-1]).parent/'intent.json').read_bytes())
        n = intent['seat']
        accepted = self.view['daa']>intent['effectiveFromDaa']
        committed = self.view['daa']>intent['effectiveFromDaa']+1
        block = h(101+n-5)
        item = dict(version=1,kind='service-packet-receipt',readOnly=True,comparisonMode='read-only',
            purpose='operator-enrollment-v2',subject=intent['registration'],originalParent=intent['source'],
            originalHeaderCommitment=h(20),originalEndpointMatches=i==n,resendAuthorized=False,
            network='devnet-1',genesis=h(1),submission='rpc-acknowledged',transaction=h(200+n),signedHash=h(400+n),
            observed=dict(tip=self.view['block'],originalParentRemoved=False),purposeAccepted=None,
            inputObservation=dict(virtualDaa=str(self.view['virtualDaa']),
                outpoints=[dict(point=o._text(intent['fee']),present=not accepted)]),selectedAcceptance=None)
        if accepted:
            item.update(selectedAcceptance=dict(accepting=block,source=h(90+n),sourceIndex=1),
                        purposeStatus='awaiting-committing-child')
        if committed:
            item.update(purposeStatus='selected-original',purposeAccepted=True,
                purposeObservation=dict(committingBlock=h(102+n-5),acceptedBlock=block,stateRoot=h(21),committedRoot=h(22)),
                purposeReceipt=dict(registration=intent['registration'],operator=intent['operator'],generation='1',
                                    active=True,effectiveFromDaa=str(intent['effectiveFromDaa'])))
        return item

    def long_session(self):
        # The input order is deliberately different from Rust's Hash64::cmp.
        models = [8,1,6,2,5,3]
        for n in models:
            self.service['models'].setdefault(h(n),dict(inputs=[point(800+n)]))
        roots = {h(n):h(n+10) for n in models}
        self.service['pin'] = dict(fleetRoots={o.BASE:h(20),**roots})
        self.service['launch']['longRunLimits'] = dict(budgetSompi=self.service['budgetSompi'])
        self.plan['gateways'] = dict(version=2)
        for seat in self.seats:
            del seat['abilityCommitment']
            seat['abilities'] = {h(n):dict(executionRule=h(n+4),abilityCommitment=h(100*seat['seat']+n))
                                 for n in reversed(models)}
        self.rows = self.validate()

    def test_six_model_wire_and_same_three_fee_grants(self):
        self.long_session()
        for row in self.rows:
            raw = o._body(row,h(100),5)
            self.assertEqual(raw[5718:5722],o.pack('<I',6))
            self.assertEqual(raw[5722:-34].hex(),''.join(h(n)+h(n+4)+h(row['seat']*100+n)
                                                        for n in (1,2,3,5,6,8)))
            self.assertEqual(raw[-34:],o.pack('<BQQQQ?',3,12,13,33,28,True))
        for edge in range(4):
            self.assertFalse(self.advance(edge))
            self.assertFalse(self.advance(edge))
        self.assertTrue(self.advance(4))
        self.assertEqual(self.sent,[5,6,7])
        with patch.dict(self.seats[2]['fee'],capSompi=31),self.assertRaises(ValueError):
            self.validate()

    def test_all_seats_must_agree_with_paid_models_and_opening(self):
        self.long_session()
        last = self.seats[2]
        rows = last['abilities']
        roots = self.service['pin']['fleetRoots']
        for where,change in ((self.plan['gateways'],dict(version=1)),
                             (roots,{h(3):h(44)}),(roots,{h(7):h(43)}),
                             (last,dict(abilityCommitment=h(9))),
                             (last,dict(abilities={k:v for k,v in rows.items() if k!=h(1)})),
                             (rows,{o.BASE:rows[h(1)]}),
                             (rows[h(1)],dict(executionRule=h(33))),
                             (rows[h(2)],dict(abilityCommitment=h(0))),
                             (rows,{h(2):dict(abilityCommitment=h(17))})):
            with self.subTest(change=change),patch.dict(where,change),self.assertRaises(ValueError):
                self.advance(0)
        for row in self.seats:
            row['abilities'][h(3)]['executionRule']=h(34)
        with self.assertRaises(ValueError):
            self.advance(0)
        self.assertFalse(self.sent)

    def test_sixth_model_capability_required_on_last_bond_before_first_signature(self):
        self.long_session()
        def missing(i,kind,params):
            doc = self.read(i,kind,params)
            if kind=='getPalwBondDetail' and params['bond'].endswith(':7'):
                detail = json.loads(doc['viewJson'])
                detail['capableClasses'].remove(h(8))
                detail['capableClasses'].append(o.BASE)
                doc['viewJson'] = json.dumps(detail)
            return doc
        self.cli.rpc.side_effect = missing
        with self.assertRaises(ValueError):
            self.advance(0)
        self.assertFalse(self.sent)

    def test_six_model_enrollment_cannot_change_after_submission(self):
        self.long_session()
        self.assertFalse(self.advance(0))
        self.seats[0]['abilities'][h(8)]['abilityCommitment'] = h(12)
        with self.assertRaises(ValueError):
            self.advance(1)
        self.assertEqual(self.sent,[5])

    def test_wire_matches_native_registration(self):
        row = self.rows[0]
        raw = o._body(row,h(100),5)
        self.assertEqual(raw[:2],b'\x02\x00')
        self.assertEqual(raw[2:66],self.network)
        self.assertEqual(raw[66:322].hex(),h(4)+h(9)+h(100)+h(0))
        self.assertEqual(raw[322:338],o.pack('<QQ',1,5))
        self.assertEqual(raw[338:2930],row['worker'])
        self.assertEqual(raw[2930:2994],o.operator_id(row['worker']))
        self.assertEqual(raw[2994:3062],o.r._point(point(2,5)))
        self.assertEqual(raw[3062:5654],row['worker'])
        self.assertEqual(raw[5654:5718].hex(),h(15))
        self.assertEqual(raw[5718:5722],o.pack('<I',1))
        self.assertEqual(raw[5722:5914].hex(),h(3)+h(7)+h(25))
        self.assertEqual(raw[5914:],o.pack('<BQQQQ?',3,12,13,33,28,True))

    def test_selection_needs_three_edges_and_child(self):
        for n in range(4):
            self.assertFalse(self.advance(n))
            self.assertFalse(self.advance(n))
        self.assertTrue(self.advance(4))
        self.assertTrue(self.advance(5))
        self.assertEqual(self.sent,[5,6,7])
        self.assertEqual(len(list(self.root.glob('node-*/direct-operator/selected-*.json'))),3)

    def test_w13_start_waits_for_selection_and_job_waits_for_committing_child(self):
        self.native['tb1CarriageVersion']=6
        for n in range(3):
            self.assertFalse(self.advance(n,before_start=True))
            self.assertFalse(self.advance(n,before_start=True))
        self.assertTrue(self.advance(3,before_start=True))
        self.assertFalse(self.advance(3))
        self.assertTrue(self.advance(4))
        self.assertEqual(self.sent,[5,6,7])
        self.view['start']={'acceptedChild':h(104)}
        with self.assertRaisesRegex(ValueError,'wrong initial'):
            self.advance(4,before_start=True)

    def test_lost_submit_reply_never_reissues(self):
        def lose(i,*args):
            self.issue(i,*args)
            raise RuntimeError('disconnected')
        self.cli.side_effect = lose
        with self.assertRaises(RuntimeError):
            self.advance(0)
        self.cli.side_effect = self.issue
        self.assertFalse(self.advance(0))
        self.assertFalse(self.advance(1))
        self.assertEqual(self.sent,[5,6])

    def test_original_rechecked_after_restart_or_reorg(self):
        self.advance(0)
        def moved(i,*args):
            result = self.issue(i,*args)
            if i==6:
                result['observed']['originalParentRemoved']=True
            return result
        self.cli.side_effect = moved
        with self.assertRaises(ValueError):
            self.advance(1)
        self.assertEqual(self.sent,[5])

    def test_changed_receipt_on_one_node(self):
        self.advance(0)
        def changed(i,*args):
            result = self.issue(i,*args)
            if i==3:
                result['purposeReceipt']['registration']=h(18)
            return result
        self.cli.side_effect = changed
        with self.assertRaises(ValueError):
            self.advance(2)
        self.assertEqual(self.sent,[5])

    def test_wrong_worker_owner_or_control(self):
        for path in self.public:
            with patch.dict(self.public,{path:b'X'*2592}),self.assertRaises(ValueError):
                self.validate()
        self.seats[1]['controlGroup']=self.seats[0]['controlGroup']
        with self.assertRaises(ValueError):
            self.validate()

    def test_overcommitted_reused_or_unprotected_points(self):
        for delta in (dict(capSompi=31),point(2,47),point(61),point(60),point(63),point(50),point(64),
                      dict(matureDaa=100),dict(capSompi=0)):
            with self.subTest(delta=delta),patch.dict(self.seats[0]['fee'],delta),self.assertRaises(ValueError):
                self.validate()

    def test_missing_bond_capability_blocks_first_signature(self):
        self.capability=False
        with self.assertRaises(ValueError):
            self.advance(0)
        self.assertFalse(self.sent)

    def test_last_seat_preflight_precedes_first_signature(self):
        def bad(i,kind,key):
            data = self.observe(i,kind,key)
            if i==7 and data['bond'].endswith(':7'):
                data['signed']=True
            return data
        self.cli.observe.side_effect=bad
        with self.assertRaises(ValueError):
            self.advance(0)
        self.assertFalse(self.sent)

    def test_wrong_payer_script(self):
        def bad(i,kind,params):
            data = self.read(i,kind,params)
            data['outpoints'][1]['scriptHex']='00'
            return data
        self.cli.rpc.side_effect=bad
        with self.assertRaises(ValueError):
            self.advance(0)
        self.assertFalse(self.sent)

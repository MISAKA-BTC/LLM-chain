"""Synthetic callbacks only. No CLI, live session, credentials or cryptographic signatures."""
from copy import deepcopy
from hashlib import sha3_512
from pathlib import Path
from types import SimpleNamespace
import struct
import tempfile
import unittest
from unittest.mock import patch

import test_testnet12_tb1_edge_model_packets as fixtures
import testnet12_tb1_paired_model as a

m, f, g, t, h = fixtures.m, fixtures.f, fixtures.g, fixtures.t, fixtures.h


def review_input(done=False):
    source = dict(source='MODEL_ADMISSION',reference=h(315),proposal=h('proposal')) if done else None
    paid = dict(status='matched' if done else 'unavailable',input=source,activeKernel=h('kernel'))
    return dict(model=g.SMOL,artifactRoot=g.INVENTORY,registeredTir=True,atDaa=220,
                containerBoundDaa=154,activeContainerRegistrant=False,miningAuthorized=done,marketExists=done,
                disclosureMatches=True if done else None,effectiveYesBlock=h(315) if done else None,
                currentConflict=False,temporarilyPaused=False,genesisWorkId=None,genesisWorkEligible=False,
                currentDecision=None,ruleSelection=dict(model=g.SMOL,evaluatedDaa='220',parent=h(441),paidModel=paid),
                blockers=[] if done else ['NO_CURRENT_PAID_MODEL_INPUT','NO_MINING_AUTHORIZATION',
                                           'NO_MOE3_MARKET','NO_EFFECTIVE_MODEL_YES'])


class InputChecks(unittest.TestCase):
    def test_only_before_yes(self):
        row = review_input()
        for stage in ('proposal','vote'):
            a.check_model_input(row,stage,h(441))
        with self.assertRaises(ValueError):
            a.check_model_input(row,'capital',h(441),vote=h(315),proposal=h('proposal'))

    def test_unobserved_or_changed_model_is_not_absence(self):
        row = review_input()
        rules = row['ruleSelection']
        for patch_row in [dict(currentDecision={}),dict(effectiveYesBlock=h(1)),dict(currentConflict=True),
                          dict(temporarilyPaused=True),dict(genesisWorkId=h(1)),dict(marketExists=True),
                          dict(miningAuthorized=True),dict(blockers=row['blockers']+['DISCLOSURE_REJECTED']),
                          dict(blockers=row['blockers'][1:]),dict(ruleSelection=dict(rules,parent=h(8))),
                          *[dict(ruleSelection=dict(rules,paidModel=dict(rules['paidModel'],**patch_paid)))
                            for patch_paid in [dict(status='unobserved'),dict(status='matched'),dict(input={}),
                                               dict(activeKernel=None)]]]:
            for stage in ('proposal','vote'):
                with self.assertRaises(ValueError):
                    a.check_model_input(dict(row,**patch_row),stage,h(441))

    def test_capital_requires_exact_paid_model(self):
        row = review_input(True)
        for vote,proposal in [(h(1),h('proposal')),(h(315),h(1))]:
            with self.assertRaises(ValueError):
                a.check_model_input(row,'capital',h(441),vote=vote,proposal=proposal)
        row['ruleSelection']['paidModel']['status']='unobserved'
        with self.assertRaises(ValueError):
            a.check_model_input(row,'capital',h(441),vote=h(315),proposal=h('proposal'))


class Commands(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.data = fixtures.Bundles()
        self.data.b,self.data.history = fixtures.setup(self.root)
        self.data.marker = None
        market = self.data.b
        plan = dict(version=1,genesis=t.GEN,manifestSha256=t.PROFILE['manifestSha256'],opening=fixtures.OPENING,
                    amountSompi=t.AMOUNT,proposalId=h('proposal'),deadlineExclusive=300,voteSlots=[0,1,2],
                    ballotDirectories=[str(self.root/f'node-{i+1}/ballots') for i in range(4)],
                    payerAddress=market.coins['proposalCarrier1']['address'],payerKeyFile=str(self.root/'unused-payer'))
        a.check_plan(plan,f.pin(plan),t.PROFILE,self.root)
        self.called,self.permissions,self.handles = [],[],[]
        self.handle = object()
        self.adapter = SimpleNamespace(plan=plan,plan_pin=f.pin(plan),root=self.root,market=market,
            session=market.session,terms=fixtures.AUTH,guard=lambda *args:None,prefix=['--network',a.NET],
            key_stdin=self.stdin,invoke=self.invoke,approve=self.approve,review=self.review,
            binding=g.GROUPS['binding']['modelBinding'][3:].ljust(14740,b'\x00'),
            candidate=dict(programDisclosureHex=fixtures.DUMMY.hex()),
            grants={r:a.grant(market.coins,r,plan,self.root) for r in m.CAPS if r!='modelBinding'},
            manifest=dict(planId=h('plan'),serviceSeats=[dict(bond=dict(transactionId=t.BOND,index=i+4)) for i in range(4)]))

    def stdin(self,role):
        self.handles.append(role)
        return self.handle

    def approve(self,scope):
        self.permissions.append(scope)
        self.assertEqual(scope['point'],self.bundle['point'])
        self.assertEqual(scope['reportPin'],self.adapter.market.report_pin)
        return True

    def review(self,scope,*,packet,receipt,terms):
        self.assertEqual(packet,self.bundle['packet'])
        self.assertEqual(terms,self.bundle['review']['terms'])
        item = deepcopy(self.bundle['review'])
        item['files']['receipt.json'] = m.hash_bytes(receipt)
        return item,f.pin(item)

    def invoke(self,argv,*,cwd,stage,signing,stdin=None):
        def arg(flag):
            return argv[argv.index(flag)+1]
        def file(flag):
            return m.decode(a.read(Path(arg(flag))))
        cli = argv[3]
        self.called.append(cli)
        self.assertEqual(stage,self.bundle['stage'])
        p = self.bundle['point']
        self.assertEqual(arg('--reviewed-tip' if cli=='submit-object' else '--pinned-block'),p['sink'])
        self.assertFalse({'--yes','--submit','--key-file','--allow-duplicate'}.intersection(argv))
        if signing:
            self.assertEqual(self.permissions[-1]['argv'],argv)
        self.assertIs(stdin,self.handle if cli in ('assign-capital','submit-object') else None)
        if cli=='prepare-devnet-genesis-binding':
            a.save(Path(arg('--out')),b'\xaf'+self.adapter.binding+bytes(4))
            return f.encoded({'class':g.SMOL,'container':g.CONTAINER,'inventory':g.INVENTORY,'registrantBond':None,
                              'pinnedBlock':p['sink'],'genesis':t.GEN,'object':arg('--out'),
                              'carrierSignatureRequired':True,'submitted':False})
        if cli=='submit-object':
            folder = Path(arg('--signing-journal'))
            a.reserve(folder)
            for name,data in self.bundle['packet'].items():
                a.save(folder/name,data)
            return f.encoded(dict(m.decode(self.bundle['receipt']),reused_signed_bytes=False,signing_journal=str(folder)))
        txs = m.decode(self.bundle['packet'])['transactions']
        if cli=='review-mad2-enrollment':
            companion = 'bondConsentTransaction' in file('--manifest')
            return f.encoded(dict(fixtures.AUTH,genesisHash=t.GEN,selectedParent=p['parent'],reviewDaa=p['daa'],
                plan=h('plan'),consensusParamsId=t.PROFILE['consensusParamsId'],consensusScheduleId=t.PROFILE['consensusScheduleId'],
                authorityEnrolled=False,fundedGovernanceActive=True,commonAdmissionActive=True,marketMigrationActive=True,
                enrollmentEligibilityError=None,committeeConsentTransactionPresent=companion,marketAndAuthorityPreflightPassed=companion,
                serviceUntilExclusive=4136,bindingReview={'class':g.SMOL,'inventory':g.INVENTORY,'container':g.CONTAINER,
                'activeRegistrant':None},genesisMarkets=[dict(enrollmentMarketError=None,model=g.SMOL,deferredUntilFirstYes=True)]))
        if cli=='review-mad2-service-bonds':
            seats = [dict(row,message=h(i),slot=i) for i,row in enumerate(self.adapter.manifest['serviceSeats'])]
            return f.encoded(dict(seats=seats,admissionPlan=h('plan'),serviceUntilExclusive=4136))
        if cli=='sign-mad2-service-bond':
            i = int(arg('--slot'))
            self.assertTrue(arg('--owner-seed').endswith(f'node-{i+1}/keys/bond-{i+4}-owner.seed'))
            self.assertEqual(arg('--approved-message'),h(i))
            return f.encoded(dict(slot=i,message=h(i),signatureHex='00'*4627))
        if cli=='fund-mad2-service-bonds':
            self.assertEqual(file('--funding'),self.adapter.grants['committeeBondConsent'])
            self.assertEqual(len(file('--signatures')),4)
            a.save(Path(arg('--output-transaction')),f.encoded(txs[1]))
            return f.encoded(dict(outputTransaction=arg('--output-transaction'),feeSompi=100,
                transactionId=self.bundle['review']['rows']['committeeBondConsent']['transactionId']))
        if cli=='fund-mad2-enrollment':
            self.assertEqual(file('--manifest')['bondConsentTransaction'],txs[1])
            self.assertTrue(file('--funding')['payer_seed'].endswith('node-1/keys/treasury.seed'))
        if cli=='review-paid-model':
            row = review_input(stage=='capital')
            row['atDaa'] = p['daa']
            row['ruleSelection'].update(parent=p['parent'],evaluatedDaa=str(p['daa']))
            return f.encoded(dict(pinnedBlock=p['sink'],selectedParent=p['parent'],inputs=row))
        if cli=='prepare-mad2-model-proposal':
            self.assertEqual(file('--request'),dict(proposalId=h('proposal'),deadlineExclusive=300,measurementRef=None,
                fees=[self.adapter.grants[k] for k in g.GROUPS['proposal']]))
        if cli=='sign-mad2-model-vote':
            self.assertEqual(arg('--anchor'),h(313))
            self.assertEqual(arg('--commitment'),self.data.commitment)
            self.assertEqual(arg('--decision'),'yes')
            return f.encoded(dict(slot=int(arg('--slot')),signatureHex='00'*4627))
        if cli=='prepare-mad2-model-quorum':
            op = file('--request')['operation']
            self.assertEqual(op['action'],'assemble')
            self.assertEqual([x['slot'] for x in op['votes']],[0,1,2])
            self.assertEqual(op['funding'],self.adapter.grants['quorumCarrier'])
        if cli=='assign-capital':
            self.assertEqual(file('--continuity'),[dict(model=g.SMOL,splitSompi=0,rewardSompi=0,blockUnits=1000000,userEscrow=False)])
            a.save(Path(arg('--out')),m.raw(txs[0]['payload'])[2:])
            return f.encoded({'bond':t.BOND+':0','assignments':[[g.SMOL,t.AMOUNT]],'amountSompi':t.AMOUNT,'sequence':1,
                              'reviewedTip':p['sink'],'submitted':False,'object':arg('--out')})
        if cli=='fund-capital-assignment':
            self.assertEqual(file('--terms')['maxFeeSompi'],m.CAPS['capitalAssignmentCarrier'])
            self.assertEqual(file('--funding'),self.adapter.grants['capitalAssignmentCarrier'])
        a.save(Path(arg('--output-packet')),self.bundle['packet'])
        return self.bundle['receipt']

    def stage(self,stage):
        self.bundle = data = self.data.prepare_inputs(stage)
        if stage=='enroll':
            self.adapter.manifest['mad2EnrollmentPayloadHex']=m.decode(data['packet'])['transactions'][0]['payload']
        folder = self.root/stage
        a.reserve(folder)
        prior = self.data.b._live(data['point'],stage,data['views'])
        return a.Stage(self.adapter,stage,data['point'],folder,prior)

    def test_five_stages_seven_transactions(self):
        b = self.data.b
        packets = 0
        for i,stage in enumerate(g.GROUPS):
            stage_cli = self.stage(stage)
            result = stage_cli.prepare()
            point = self.bundle['point']
            signed = b.prepare(point,stage=stage,views=self.bundle['views'],**result)
            packets += len(signed['packets'])
            b.session.pin(point,self.data.docs(point,i),stage=stage,originals=b.originals(stage),terms=result['review']['terms'])
            block = fixtures.append(self.data.history,point['blue']+1,signed['packets'])
            b.check_body(stage,block)
            child = dict(t.point(point['blue']+2),transactions=1)
            fixtures.append(self.data.history,point['blue']+2)
            b.session.accepted(child,self.data.history,self.data.docs(child,i+1))
        self.assertEqual(packets,7)
        self.assertEqual(self.handles,['owner0','owner0'])
        self.assertEqual(self.called.count('sign-mad2-service-bond'),4)
        self.assertEqual(self.called.count('sign-mad2-model-vote'),3)
        self.assertEqual(len(self.permissions),14)
        self.assertIsNone(b.session.next_stage)

    def test_no_approval_no_key_and_latched(self):
        run = self.stage('binding')
        self.adapter.approve = lambda request:False
        with self.assertRaises(ValueError):
            run.prepare()
        self.assertEqual(self.called,['prepare-devnet-genesis-binding'])
        self.assertEqual(self.handles,[])
        with self.assertRaises(FileExistsError):
            a.reserve(run.folder)

    def test_changed_review_or_changed_inputs(self):
        run = self.stage('binding')
        self.adapter.review = lambda *args,**kwargs:(self.bundle['review'],self.bundle['review_pin'])
        with self.assertRaises(ValueError):
            run.prepare()
        self.assertFalse(self.data.b.pins)
        self.assertTrue((run.folder/'journal'/m.JOURNAL[-1]).is_file())

    def test_changed_object_during_approval(self):
        run = self.stage('binding')
        def mutate(scope):
            (run.folder/'object.borsh').write_bytes(b'different')
            return True
        self.adapter.approve = mutate
        with self.assertRaises(ValueError):
            run.prepare()
        self.assertFalse(self.handles)

    def test_unknown_result_no_second_call(self):
        run = self.stage('binding')
        def invoke(*args,**kwargs):
            response = self.invoke(*args,**kwargs)
            if kwargs['signing']:
                raise TimeoutError('unknown')
            return response
        self.adapter.invoke = invoke
        with self.assertRaises(TimeoutError):
            run.prepare()
        with self.assertRaises(FileExistsError):
            run.prepare()
        self.assertEqual(self.called.count('submit-object'),1)

    def test_confirmation_required_before_cli(self):
        adapter = object.__new__(a.Originals)
        adapter.prep = object()
        adapter.session = self.data.b.session
        adapter.market = self.data.b
        for change,pin in [({},'unconfirmed'),({'virtual':732},adapter.market.report_pin),
                           ({'transactions':2},adapter.market.report_pin)]:
            p = dict(t.point(308),transactions=1)
            p.update(change)
            with self.assertRaises(ValueError):
                adapter.model_original('binding',p,pin)
        self.assertFalse(self.called)

    def test_wrong_scope_or_quorum(self):
        for update in [dict(voteSlots=[0,1]),dict(voteSlots=[0,1,1]),dict(voteSlots=[0,1,4]),
                       dict(deadlineExclusive=4137),dict(payerKeyFile='/outside'),
                       dict(genesis=h('other')),dict(voteSlots=[False,1,2])]:
            plan = dict(self.adapter.plan,**update)
            with self.assertRaises(ValueError):
                a.check_plan(plan,f.pin(plan),t.PROFILE,self.root)
        self.assertFalse(self.called)

    def test_committee_uses_current_genesis_order(self):
        wire = bytearray(a.BOND_START+28*a.KEY_WIDTH+14002)
        wire[:28] = b'MSKPDV09'+struct.pack('<IQQ',1,16,40)
        table = [bytes([i+1])*a.KEY_WIDTH for i in range(29)]
        wire[a.BOND_START-a.KEY_WIDTH:-14002] = b''.join(table)
        roster = struct.pack('>QI',1,1)
        policy = sha3_512(b'MISAKA/private/MODEL_SAFETY/assignment/v1'+roster+b''.join(table[21:25])).digest()
        terms = policy+struct.pack('>Q',1)+roster+b''.join(table[17:21])
        wire[a.PLAN_START:a.PLAN_START+64] = sha3_512(b'MISAKA/private/MAD2/assignment/v1'+terms).digest()
        native = dict(t.PROFILE,manifestSha256=m.hash_bytes(wire))
        committee,authority,owner,treasury = a.committee(bytes(wire),native)
        self.assertEqual(owner,m.dev_address(table[1]))
        self.assertEqual(treasury,m.dev_address(table[0]))
        self.assertEqual(committee['mad2TermsHex'],terms.hex())
        self.assertEqual([s['bond']['index'] for s in committee['serviceSeats']],[4,5,6,7])
        self.assertEqual(authority['policy'],policy.hex())
        wire[a.PLAN_START] ^= 1
        with self.assertRaises(ValueError):
            a.committee(bytes(wire),dict(native,manifestSha256=m.hash_bytes(wire)))


import testnet12_tb1_paired_review as mr
class Admission(unittest.TestCase):
    def test_scope_and_dispatch(self):
        case=Commands()
        case.setUp()
        self.addCleanup(case.doCleanups)
        b=case.data.b
        stage=case.stage
        check=mr.Review.__new__(mr.Review)
        check.original=case.adapter
        check.p=SimpleNamespace(market=b,capture=SimpleNamespace(native=b.session.native),watch=SimpleNamespace(root=case.root),report_pin=b.report_pin)
        check.guard=lambda:None
        check.last=None
        check.inv=SimpleNamespace(admission=case.adapter.plan,admission_pin=case.adapter.plan_pin)
        case.adapter.prefix+=['--rpc','127.0.0.1:9999']
        def signed(req):
            self.assertTrue(check.approve(req))
            with self.assertRaises(ValueError):check.approve(req)
            masked=dict(req,argv=req['argv'][:2]+req['argv'][4:])
            return case.approve(masked)
        def simulate(argv,**kw):
            self.assertEqual(kw['signing'],check.last is not None)
            check.last=None
            return case.invoke(argv[:2]+argv[4:],**kw)
        case.adapter.approve=signed
        case.adapter.invoke=simulate
        case.adapter.review=check.review
        def build(name):
            cli=stage(name)
            check.stage=name
            check.point=cli.point
            check.directory=cli.folder
            return cli
        case.stage=build
        case.test_five_stages_seven_transactions()
        review=b.retained('capital',b.pins['capital'])
        doc=dict(version=1,genesis=review['genesis'],stage='capital',block=review['point']['sink'],
            review=b.pins['capital'],funding=b.report_pin,ids={v['transactionId']:v['signedHash'] for v in review['rows'].values()})
        with self.assertRaises(ValueError):check.consume(dict(doc,ids={}))
        self.assertTrue(check.consume(doc))
        with self.assertRaises(FileExistsError):check.consume(doc)


    def test_no_endpoint_override(self):
        root=Path('/fixture')
        good=['palw','submit-object','--key-stdin','--object',str(root/'object.borsh')]
        self.assertTrue(mr.local_command(good,root))
        for extra in ['--submit','--yes=true','--rpc=elsewhere','--network','/other/input','--key-file=other']:
            with self.subTest(flag=extra):
                self.assertFalse(mr.local_command(good+[extra],root))

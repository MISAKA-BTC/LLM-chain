"""Paired private model setup. Prepare original bytes only, using the parent's guarded CLI."""
from copy import deepcopy
from testnet12_tb1_edge_worker.paired_parent import setup_parent, matches_turns
from hashlib import sha3_512
import os
from pathlib import Path
import struct

import testnet12_tb1_edge_model_packets as m
from testnet12_tb1_isolated_holders import BOND_START, KEY_WIDTH, PLAN_START, PLAN_LEN

g, f = m.gate, m.funding
check, same, number, digest = g.check, g.same, g.number, g.digest
BASE = Path(__file__).resolve().parents[2]
EVIDENCE = BASE / 'docs/evidence/palw'
BINDING_SHA256 = '7c340b64da102b5bf72c6068d093049b1aa519fe41bea83a0f8e086e3770961d'
NET = 'devnet-1'


def committee(wire, native):
    """MSKPDW09 (legacy MSKPDV09) offsets and assignment domains from mac_paid_devnet_genesis.prepare."""
    check(type(wire) is bytes and len(wire) == BOND_START + 28*KEY_WIDTH + 14002
          and wire.startswith((b'MSKPDV09', b'MSKPDW09')) and wire[8:28] == struct.pack('<IQQ',1,16,40)
          and m.hash_bytes(wire) == native['manifestSha256'] and native['network'] == NET,
          'wrong isolated genesis')
    return _committee(wire, native, direct=False)


def direct_committee(wire, native):
    """Open the MAD2 assignment of a W13 Genesis without any predecessor service."""
    from paid_direct_genesis import RESERVED_VERSION, WIRE_SIZE, direct_wire
    check(type(wire) is bytes and wire.startswith((b'MSKPDW13', b'MSKPDW14', b'MSKPDW15', b'MSKPDW16')) and direct_wire(wire)
          and native.get('nativeMarketOnly', False) is (wire[:8] == b'MSKPDW16')
          and native.get('splitGenesis', False) is (wire[:8] in (b'MSKPDW14', b'MSKPDW15', b'MSKPDW16'))
          and native['tb1CarriageVersion'] == RESERVED_VERSION == struct.unpack_from('<H', wire, WIRE_SIZE)[0]
          and m.hash_bytes(wire) == native['manifestSha256'] and native['network'] == NET
          and wire[8:28] == struct.pack('<IQQ', 1, native['fullDaa'], native['tb1DirectService']['openDaa'])
          and not any(wire[PLAN_START+64:PLAN_START+PLAN_LEN])
          and 'predecessorPlan' not in native and 'recoveryDaa' not in native,
          'wrong direct Genesis or nonzero predecessor rights')
    g.check_deferred_listing(native)
    return _committee(wire, native, direct=True)


def _committee(wire, native, *, direct):
    plan = wire[PLAN_START:PLAN_START+PLAN_LEN]
    table = [wire[i:i+KEY_WIDTH] for i in range(BOND_START-KEY_WIDTH, BOND_START+28*KEY_WIDTH, KEY_WIDTH)]
    check(len(set(table)) == 29 and all(any(k) for k in table), 'invalid genesis identities')
    ballot, stop, resume = table[17:21], table[21:25], table[25:29]
    header = struct.pack('>QI',1,1)
    policy = sha3_512(b'MISAKA/private/MODEL_SAFETY/assignment/v1'+header+b''.join(stop)).digest()
    roster = header+b''.join(ballot)
    terms = policy+struct.pack('>Q',1)+roster
    check(plan[:64] == sha3_512(b'MISAKA/private/MAD2/assignment/v1'+terms).digest(),
          'uncommitted assignment')
    seats = [dict(bond=dict(transactionId=digest(native['premineTxid']),index=i+4),
                  stopKeyHex=stop[i].hex(),resumeKeyHex=resume[i].hex()) for i in range(4)]
    document = dict(network=NET,planId=plan[:64].hex() if direct else sha3_512(b'MISAKA/private/TB1/isolated-bootstrap/v1'+plan).hexdigest(),
                    mad2TermsHex=terms.hex(),mad2EnrollmentPayloadHex=(b'MAD2AU01'+plan+terms).hex(),serviceSeats=seats)
    expected = dict(policy=policy.hex(),version=1,rosterMarker=m.marker(digest(native['genesis']),roster))
    return document, expected, m.dev_address(table[1]), m.dev_address(table[0])


def materials(opening):
    """Project only the public program, tokenizer and container. No public network terms."""
    binding = (EVIDENCE/'testnet12-smollm2-initial-binding.borsh').read_bytes()
    src = m.decode((EVIDENCE/'testnet12-smollm2-1.7b-hex64-candidate.json').read_bytes())
    program = m.raw(src['programDisclosureHex'])
    ref = sha3_512(b'MISAKA/MAD2/registered-hex64/v1'+m.raw(g.SMOL+g.INVENTORY+g.CONTAINER)+program).hexdigest()
    check(len(binding)==14740 and m.hash_bytes(binding)==BINDING_SHA256
          and binding.startswith(b'\x01\x00'+m.raw(g.SMOL+g.CONTAINER))
          and src['classId']==g.SMOL and src['inventoryRoot']==opening['artifactRoot']==g.INVENTORY
          and digest(src['descriptor'])==opening['descriptor'] and ref==opening['registrationRef']
          and number(opening['generation'],1)==1 and digest(opening['kernelContract']) and program,
          'different registered opening')
    return binding, dict(network=NET,classId=g.SMOL,inventoryRoot=g.INVENTORY,
                         descriptor=src['descriptor'],tokenizerId=digest(src['tokenizerId']),
                         programDisclosureHex=program.hex())


def confined(path, base):
    p = Path(path)
    check(type(path) is str and p.is_absolute() and p.is_relative_to(base) and p!=base
          and '..' not in p.parts and str(p)==path, 'outside current custody')
    return p


def check_plan(plan, pin, native, root):
    check(f.pin(plan)==pin and set(plan)=={'version','genesis','manifestSha256','opening','amountSompi',
          'proposalId','deadlineExclusive','voteSlots','ballotDirectories','payerAddress','payerKeyFile'}
          and number(plan['version'])==1 and digest(plan['genesis'])==native['genesis']
          and plan['manifestSha256']==native['manifestSha256'] and number(plan['amountSompi'],1)
          and digest(plan['proposalId']) and 154<number(plan['deadlineExclusive'])<=4136,
          'different admission plan')
    slots = plan['voteSlots']
    check(type(slots) is list and 3<=len(slots)<=4 and all(number(i)<4 for i in slots)
          and sorted(set(slots))==slots, 'need three or four distinct approved voters')
    dirs = plan['ballotDirectories']
    check(type(dirs) is list and len(dirs)==4 and len(set(dirs))==4, 'dedicated ballot journals required')
    for i,d in enumerate(dirs):
        confined(d,root/f'node-{i+1}')
    payer = confined(plan['payerKeyFile'],root)
    check(all(not payer.is_relative_to(root/f'node-{i+1}'/'keys') and not payer.is_relative_to(d)
              for i,d in enumerate(dirs)), 'dedicated model payer required')
    f.script(plan['payerAddress'])


def grant(coins, role, plan, root):
    check(role in m.CAPS and role!='modelBinding', 'not a Funding input')
    coin = coins[role]
    treasury = role=='committeeEnrollment'
    check(number(coin['index'])==0 and number(coin['amountSompi'])==416625000
          and (coin['address']==plan['payerAddress']) is (not treasury), 'changed funding identity')
    return dict(point=dict(transactionId=digest(coin['transactionId']),index=0),
                output=dict(value=coin['amountSompi'],scriptPublicKey=f.script(coin['address'])),
                accepting_daa=number(coin['accepted'],1),fee_cap=m.CAPS[role],
                payer_seed=str(root/'node-1/keys/treasury.seed') if treasury else plan['payerKeyFile'])


def read(path):
    fd = m._directory(path.parent)
    try:
        data = m._read(fd,path.name)
        check(len(data)<=m.LIMIT,'oversized original')
        return data
    finally:
        os.close(fd)


def save(path, data):
    check(type(data) is bytes and 0<len(data)<=m.LIMIT, 'missing or unbounded original')
    fd = m._directory(path.parent)
    try:
        with os.fdopen(os.open(path.name,os.O_CREAT|os.O_EXCL|os.O_WRONLY|os.O_NOFOLLOW,0o600,dir_fd=fd),'wb') as file:
            file.write(data)
            file.flush()
            os.fsync(file.fileno())
        os.fsync(fd)
        check(m._read(fd,path.name)==data,'changed local receipt')
    finally:
        os.close(fd)


def reserve(folder):
    fd = m._directory(folder.parent)
    try:
        os.mkdir(folder.name,0o700,dir_fd=fd)
        os.fsync(fd)
    finally:
        os.close(fd)


class Originals:
    """Construct lazily once Preparation.market exists. No fallback to a default signer."""
    def __init__(self, preparation, *, plan, plan_pin, invoke, key_stdin, approve, review):
        from testnet12_tb1_edge_payments import _profile
        p, market = preparation, preparation.market
        self.prep, self.market, self.session = p, market, market.session
        s = self.session
        self.plan, self.plan_pin = deepcopy(plan), plan_pin
        self.root = p.drive.root
        check(self.root==p.watch.root==setup_parent(p.drive).root and self.root.resolve(strict=True)==self.root
              and market.directory==p.model_dir==self.root/'runtime/setup-model'
              and s is p.hook.gate and s.native==p.drive.fleet.after==p.capture.native
              and s.native['build']['sourceCommit']==g.PIN and s.native['build']['privateIntegrationConfig'] is True
              and s.native['build']['privateIntegrationClock'] is True and p.report_pin==market.report_pin==f.pin(p.report)
              and all(callable(x) for x in (invoke,key_stdin,approve,review)), 'wrong isolated preparation')
        check_plan(plan,plan_pin,s.native,self.root)
        check(setup_parent(p.drive).watch is p.watch and p.cli.phase=='FINISHED'
              and p.cli.drive is p.drive and matches_turns(p.drive)
              and plan['deadlineExclusive']==g.CLOSE and plan['voteSlots']==m.private_vote_slots(),
              'wrong paid admission or unsealed source')
        self.manifest, self.terms, owner, treasury = committee(p.drive.session.manifest,s.native)
        self.binding, self.candidate = materials(s.opening)
        check(same(s.opening,plan['opening']) and s.amount==plan['amountSompi']
              and market.coins['modelBinding']['address']==owner
              and market.coins['committeeEnrollment']['address']==treasury
              and plan['payerAddress'] not in (treasury,owner), 'wrong fee route or capital')
        self.grants = {k:grant(market.coins,k,plan,self.root) for k in m.CAPS if k!='modelBinding'}
        self.sources_pin = self.sources()
        self.profile = _profile
        self.prefix = _profile(p.capture,p.drive.cfg)
        check(self.prefix[5]==str(self.root/'paid-genesis-v2.borsh'), 'different paid profile')
        self.invoke,self.key_stdin,self.approve,self.review = invoke,key_stdin,approve,review

    def sources(self):
        return f.pin(dict(grants=self.grants,coins=self.market.coins,committee=self.manifest,terms=self.terms,
                          binding=m.hash_bytes(self.binding),candidate=self.candidate,native=self.session.native,
                          opening=self.session.opening,bond=self.session.bond,amount=self.session.amount))

    def guard(self,stage,point):
        p, s = self.prep, self.session
        fleet = p.capture.fleet
        check(p.check() is True and p.market is self.market and p.hook.gate is s
              and s.next_stage==stage and s.active is None and not s.failed and stage not in self.market.pins
              and self.plan_pin==f.pin(self.plan) and self.market.report_pin==p.report_pin==f.pin(p.report)
              and self.sources_pin==self.sources() and p.capture.expected==f.pin(p.capture.plan)
              and self.root==p.drive.root==p.watch.root==setup_parent(p.drive).root and self.market.directory==p.model_dir==self.root/'runtime/setup-model'
              and self.prefix==self.profile(p.capture,p.drive.cfg)
              and same(p.rounds.point,point) and same(fleet.fleet(synced=True),point)
              and list(fleet.epochs)==[0]*8 and fleet.pending(point) is None, 'lost parent or authorization')

    def model_original(self,stage,point,report_pin):
        p,s = self.prep,self.session
        point = deepcopy(point)
        check(stage in g.GROUPS and report_pin==self.market.report_pin
              and number(point['blue'])>=self.session.funded_blue and g.FROM<=number(point['virtual'])<g.CLOSE
              and number(point['daa'])<=point['virtual'] and g.candidate(point)<732
              and digest(point['parent'])!=digest(point['sink']) and number(point['transactions'])==1,
              'wrong stage, clock or funding')
        self.guard(stage,point)
        commitment = self.market._live(point,stage,p.views(point))
        s._views(point,g.observe_views(p.capture.fleet,point,s.bond),len(s.records))
        if stage in ('proposal','vote'):
            check(g.candidate(point)<self.plan['deadlineExclusive'] and
                  same(s.authority,dict(self.terms,block=s.records['enroll']['block'])), 'changed authority or deadline')
        if stage=='vote':
            check(s.deadline==self.plan['deadlineExclusive'] and digest(commitment), 'changed accepted opening')
            _,expected = m.proposal_wire(s.opening,s.authority,
                dict(proposalId=self.plan['proposalId'],deadlineExclusive=s.deadline),
                b'MAD2HX01'+m.raw(self.candidate['programDisclosureHex']))
            check(expected==commitment, 'different selected proposal commitment')
        folder = p.model_dir/(stage+'.cli')
        reserve(folder)  # unconditionally permanent on partial success, uncertainty or failure
        run = Stage(self,stage,point,folder,commitment)
        return run.prepare()


def check_model_input(row, stage, parent, *, vote=None, proposal=None):
    """Only an observed absence before the first decision can enable a proposal."""
    rules = row.get('ruleSelection')
    check(isinstance(rules,dict) and rules.get('parent')==parent and rules.get('model')==row['model']
          and rules.get('evaluatedDaa')==str(row['atDaa']), 'wrong model rule selection')
    paid = rules.get('paidModel')
    check(isinstance(paid,dict) and digest(paid.get('activeKernel'))
          and row.get('currentConflict') is False and row.get('temporarilyPaused') is False
          and row.get('genesisWorkEligible') is False and 'genesisWorkId' in row and row['genesisWorkId'] is None,
          'unavailable kernel, conflict, pause or prior genesis work')
    if stage=='capital':
        source = paid.get('input')
        check(row['miningAuthorized'] is row['marketExists'] is row['disclosureMatches'] is True
              and row['effectiveYesBlock']==digest(vote) and row['blockers']==[]
              and paid.get('status')=='matched' and isinstance(source,dict)
              and source.get('source')=='MODEL_ADMISSION' and source.get('reference')==vote
              and source.get('proposal')==digest(proposal), 'model not effective for capital')
        return
    # paid_model_input_at returns Ok(None) before approval and market creation.
    # A failed read is "unobserved"; it never authorizes proposal or voting.
    expected = {'NO_CURRENT_PAID_MODEL_INPUT','NO_MINING_AUTHORIZATION','NO_MOE3_MARKET','NO_EFFECTIVE_MODEL_YES'}
    blockers = row.get('blockers')
    check(stage in ('proposal','vote') and row['currentDecision'] is row['effectiveYesBlock'] is None
          and row['miningAuthorized'] is row['marketExists'] is False and row['disclosureMatches'] is None
          and paid.get('status')=='unavailable' and 'input' in paid and paid['input'] is None
          and type(blockers) is list and len(blockers)==len(expected)
          and all(isinstance(b,str) for b in blockers) and set(blockers)==expected,
          'unexpected model blocker or existing decision')


def consent_owner(root, native, index):
    check(index in range(4,8), 'unknown committee bond')
    node = index+1 if native.get('tb1CarriageVersion') == 6 else index-3
    return root/f'node-{node}/keys/bond-{index}-owner.seed'


class Stage:
    def __init__(self, parent, stage, point, folder, commitment):
        self.parent,self.s,self.plan = parent,parent.session,parent.plan
        self.stage,self.point,self.folder,self.commitment = stage,point,folder,commitment
        self.output = folder/'signed-stage.json'
        self.files = {}
        self.base = dict(version=1,genesis=self.s.native['genesis'],sourceCommit=self.s.native['build']['sourceCommit'],stage=stage,point=point,
                         reportPin=parent.market.report_pin,planPin=parent.plan_pin,directory=str(folder),
                         coins={r:deepcopy(parent.market.coins[r]) for r in g.GROUPS[stage]})
        self.write('intent.json',self.base)

    def write(self,name,value):
        path = self.folder/name
        data = value if type(value) is bytes else f.encoded(value)
        save(path,data)
        self.files[name] = m.hash_bytes(data)
        return path

    def collect(self,name):
        data = read(self.folder/name)
        self.files[name] = m.hash_bytes(data)
        return data

    def guard(self):
        self.parent.guard(self.stage,self.point)
        check(all(m.hash_bytes(read(self.folder/name))==h for name,h in self.files.items()),'changed CLI input or output')

    def cli(self,label,command,*args,group='mining',roles=(),stdin=None,final=False):
        argv = self.parent.prefix+[group,command]
        if group!='palw':
            argv += ['--pinned-block',self.point['sink']]
        argv += list(map(str,args))
        check(set(argv).isdisjoint({'--yes','--submit','--allow-duplicate','--key-file'})
              and (stdin is not None)==('--key-stdin' in argv) and (stdin is None or bool(roles)),
              'forbidden CLI flags')
        self.guard()
        if roles:
            request = dict(self.base,step=label,argv=argv,roles=list(roles),stdinRole=stdin,files=dict(self.files))
            self.write(label+'.request.json',request)
            check(self.parent.approve(deepcopy(request)) is True, 'no independent signature approval')
            self.guard()
        kwargs = dict(cwd=self.folder,stage=self.stage,signing=bool(roles))
        if stdin is not None:
            # Opaque one-use token or deferred reader. The parent alone encodes/feeds the key.
            token = self.parent.key_stdin(stdin)
            check(token is not None and not isinstance(token,(str,bytes,bytearray,memoryview)), 'expected private stdin handle')
            kwargs['stdin'] = token
            self.guard()
        if final and self.stage!='binding':
            check(not os.path.lexists(self.output),'existing signed stage')
        if command=='submit-object':
            check(not os.path.lexists(self.folder/'journal'),'existing binding journal')
        raw = self.parent.invoke(argv,**kwargs)
        check(type(raw) is bytes, 'native stdout bytes required')
        self.write('receipt.json' if final else label+'.stdout.json',raw)
        self.guard()
        receipt = m.decode(raw)
        check(type(receipt) is dict and receipt.get('submitted',False) is False, 'unexpected CLI result')
        return receipt

    def prepare(self):
        terms = getattr(self,'make_'+self.stage)()
        packet = ({name:self.collect('journal/'+name) for name in m.JOURNAL}
                  if self.stage=='binding' else self.collect('signed-stage.json'))
        receipt = read(self.folder/'receipt.json')
        self.guard()
        scope = dict(self.base,files=dict(self.files),commitment=self.commitment)
        review,pin = self.parent.review(deepcopy(scope),packet=deepcopy(packet),receipt=receipt,terms=deepcopy(terms))
        self.guard()
        parts = dict(packet) if self.stage=='binding' else {'signed-stage.json':packet}
        parts['receipt.json'] = receipt
        expected = {k:self.base[k] for k in ('version','sourceCommit','genesis','stage','point','reportPin')}
        expected.update(terms=terms,files=m.scope_digest(parts),rows=review['rows'])
        check(f.pin(review)==pin and same(expected,review) and review['rows'].keys()==g.GROUPS[self.stage].keys(),
              'different independently reviewed evidence')
        self.write('review.json',dict(review=review,reviewPin=pin))
        # Batches.prepare must still authenticate every native packet, purpose, fee and selected source.
        return dict(packet=packet,receipt=receipt,review=deepcopy(review),review_pin=pin)

    def make_binding(self):
        src = self.parent.market.coins['modelBinding']
        wire = self.write('opening.borsh',self.parent.binding)
        obj = self.folder/'object.borsh'
        info = self.cli('genesis','prepare-devnet-genesis-binding','--class',g.SMOL,
                        '--expected-inventory-root',g.INVENTORY,'--expected-container-root',g.CONTAINER,
                        '--opening',wire,'--out',obj)
        check(info['class']==g.SMOL and info['container']==g.CONTAINER and info['inventory']==g.INVENTORY
              and info['registrantBond'] is None and info['pinnedBlock']==self.point['sink']
              and info['genesis']==self.base['genesis'] and info['object']==str(obj)
              and info['carrierSignatureRequired'] is True and info['submitted'] is False
              and self.collect(obj.name)==b'\xaf'+self.parent.binding+bytes(4), 'wrong genesis binding')
        journal = self.folder/'journal'
        check(not os.path.lexists(journal),'existing binding journal')
        receipt = self.cli('binding','submit-object','--key-stdin','--object',obj,
                           '--maximum-total-fee-sompi',m.CAPS['modelBinding'],
                           '--fee-outpoint',src['transactionId']+':0','--reviewed-tip',self.point['sink'],
                           '--signing-journal',journal,group='palw',roles=('modelBinding',),stdin='owner0',final=True)
        check(receipt['reused_signed_bytes'] is False and receipt['signing_journal']==str(journal)
              and receipt['dry_run'] is True and receipt['submitted'] is False, 'wrong binding preview')
        return {}

    def service_end(self):
        if self.s.native.get('tb1CarriageVersion') == 6:
            return number(self.plan['serviceUntilExclusive'],1)
        return 4136

    def enrollment(self,manifest,companion,label):
        r = self.cli(label,'review-mad2-enrollment','--class',g.SMOL,'--manifest',manifest)
        bind = r['bindingReview']
        check(r['genesisHash']==self.base['genesis'] and r['selectedParent']==self.point['parent']
              and r['reviewDaa']==self.point['daa'] and r['plan']==self.parent.manifest['planId']
              and all(r[k]==self.s.native[k] for k in ('consensusParamsId','consensusScheduleId'))
              and r['authorityEnrolled'] is False and r['fundedGovernanceActive'] is True
              and r['commonAdmissionActive'] is True and r['marketMigrationActive'] is True
              and r['enrollmentEligibilityError'] is None and r['committeeConsentTransactionPresent'] is companion
              and r['marketAndAuthorityPreflightPassed'] is companion and r['serviceUntilExclusive']==self.service_end()
              and same({k:r[k] for k in self.parent.terms},self.parent.terms)
              and bind['class']==g.SMOL and bind['inventory']==g.INVENTORY and bind['container']==g.CONTAINER
              and bind['activeRegistrant'] is None and r['genesisMarkets']
              and all(x['enrollmentMarketError'] is None for x in r['genesisMarkets'])
              and [x['model'] for x in r['genesisMarkets'] if x['deferredUntilFirstYes']]==([] if "genesisModels" in self.s.native else [g.SMOL]), 'ineligible enrollment')

    def make_enroll(self):
        base = self.parent.manifest
        manifest = self.write('committee.json',base)
        self.enrollment(manifest,False,'base')
        review = self.cli('seats','review-mad2-service-bonds','--manifest',manifest)
        seats = review['seats']
        check(review['admissionPlan']==base['planId'] and review['serviceUntilExclusive']==self.service_end()
              and len(seats)==4 and len({digest(x['message']) for x in seats})==4
              and all(number(row['slot'])==i and same(row['bond'],base['serviceSeats'][i]['bond'])
                      for i,row in enumerate(seats)), 'unreviewed service seats')
        signatures = []
        for i,row in enumerate(seats):
            owner = consent_owner(self.parent.root,self.s.native,i+4)
            item = self.cli('owner'+str(i+4),'sign-mad2-service-bond','--manifest',manifest,'--slot',i,
                            '--approved-message',row['message'],'--owner-seed',owner,roles=(f'owner{i+4}',))
            check(set(item)=={'slot','message','signatureHex'} and number(item['slot'])==i
                  and item['message']==row['message'] and len(m.raw(item['signatureHex']))==4627, 'changed consent')
            signatures.append(item)
        consent = self.folder/'consent.json'
        role = 'committeeBondConsent'
        cost = self.cli('consent','fund-mad2-service-bonds','--manifest',manifest,
                        '--signatures',self.write('owners.json',signatures),
                        '--funding',self.write('consent-funding.json',self.parent.grants[role]),
                        '--output-transaction',consent,roles=(role,))
        tx = m.decode(self.collect(consent.name))
        row = m.validate_tx(tx,self.parent.market.coins[role],role)
        check(cost['outputTransaction']==str(consent) and row['transactionId']==cost['transactionId']
              and row['feeSompi']==cost['feeSompi'] and m.raw(tx['payload']).startswith(b'MAD2BD01'),
              'changed service payment')
        both = self.write('funded-committee.json',dict(base,bondConsentTransaction=tx))
        self.enrollment(both,True,'ready')
        role = 'committeeEnrollment'
        result = self.cli('enroll','fund-mad2-enrollment','--class',g.SMOL,'--manifest',both,
                          '--expected-container-root',g.CONTAINER,
                          '--funding',self.write('enrollment-funding.json',self.parent.grants[role]),
                          '--output-packet',self.output,roles=(role,),final=True)
        txs = m.decode(self.collect(self.output.name))['transactions']
        check(result['committeeConsentTransactionId']==row['transactionId'] and len(txs)==2 and same(txs[1],tx)
              and txs[0]['payload']==base['mad2EnrollmentPayloadHex'], 'changed enrollment pair')
        return deepcopy(self.parent.terms)

    def inspect_model(self):
        path = self.write('program.bin',m.raw(self.parent.candidate['programDisclosureHex']))
        report = self.cli('model','review-paid-model','--class',g.SMOL,'--disclosure',path)
        row = report['inputs']
        check(report['pinnedBlock']==self.point['sink'] and report['selectedParent']==self.point['parent']
              and row['model']==g.SMOL and row['artifactRoot']==g.INVENTORY and row['registeredTir'] is True
              and row['atDaa']==self.point['daa'] and number(row['containerBoundDaa'])<=row['atDaa']
              and row['activeContainerRegistrant'] is False, 'wrong paid model or parent')
        if "genesisModels" in self.s.native:
            first = self.s.native["genesisModels"][0]
            rules = row["ruleSelection"]
            paid = rules["paidModel"]
            check(self.stage == "capital" and row["genesisWorkEligible"] is row["disclosureMatches"] is True
                  and row["miningAuthorized"] is row["marketExists"] is True and row["blockers"] == []
                  and row["effectiveYesBlock"] is row["currentDecision"] is None
                  and row["currentConflict"] is row["temporarilyPaused"] is False
                  and row["genesisWorkId"] == first["acceptedModel"] and row["genesisRegistrationRef"] == first["registrationRef"]
                  and rules["parent"] == self.point["parent"] and rules["model"] == first["model"] == g.SMOL
                  and rules["evaluatedDaa"] == str(row["atDaa"]) and paid["activeKernel"] == self.s.opening["kernelContract"]
                  and paid["status"] == "matched" and paid["input"] == dict(source="isolated-genesis-v1",proposal=None,
                      descriptor=first["descriptor"],reference=first["acceptedModel"]), "different W15 capital source")
            return
        check_model_input(row,self.stage,self.point['parent'],
                          vote=self.s.records['vote']['block'] if self.stage=='capital' else None,
                          proposal=self.plan['proposalId'])

    def make_proposal(self):
        self.inspect_model()
        roles = tuple(g.GROUPS['proposal'])
        terms = dict(proposalId=self.plan['proposalId'],deadlineExclusive=self.plan['deadlineExclusive'])
        request = dict(terms,measurementRef=None,fees=[self.parent.grants[x] for x in roles])
        result = self.cli('proposal','prepare-mad2-model-proposal',
                          '--candidate',self.write('candidate.json',self.parent.candidate),
                          '--request',self.write('request.json',request),'--output-packet',self.output,
                          roles=roles,final=True)
        check(result['proposalId']==terms['proposalId'] and result['deadlineExclusive']==terms['deadlineExclusive']
              and digest(result['commitment']) and len(result['transactions'])==2, 'different proposal')
        return terms

    def make_vote(self):
        self.inspect_model()
        manifest = self.write('committee.json',self.parent.manifest)
        candidate = self.write('candidate.json',self.parent.candidate)
        anchor = digest(self.s.records['proposal']['block'])
        terms = dict(anchor=anchor,yes=True,deadlineExclusive=self.s.deadline)
        votes = []
        check(m.quorum_fee(len(self.plan["voteSlots"])) <= self.parent.grants["quorumCarrier"]["fee_cap"], "quorum funding cap")
        for i in self.plan['voteSlots']:
            vote = self.cli('vote'+str(i),'sign-mad2-model-vote','--model',g.SMOL,'--anchor',anchor,
                            '--commitment',self.commitment,'--decision','yes','--manifest',manifest,
                            '--candidate',candidate,'--slot',i,'--directory',self.plan['ballotDirectories'][i],
                            roles=(f'ballot{i}',))
            check(set(vote)=={'slot','signatureHex'} and number(vote['slot'])==i
                  and len(m.raw(vote['signatureHex']))==4627, 'wrong signed ballot')
            votes.append(vote)
        role = 'quorumCarrier'
        request = dict(anchor=anchor,expectedCommitment=self.commitment,candidate=str(candidate),yes=True,
                       operation=dict(action='assemble',votes=votes,funding=self.parent.grants[role]))
        result = self.cli('quorum','prepare-mad2-model-quorum','--manifest',manifest,
                          '--request',self.write('request.json',request),'--output-packet',self.output,
                          roles=(role,),final=True)
        check(result['yes'] is True and result['anchor']==anchor and result['commitment']==self.commitment
              and result['deadlineExclusive']==self.s.deadline, 'different committee decision')
        return dict(terms,decisionMarker=digest(result['decisionMarker']))

    def make_capital(self):
        self.inspect_model()
        role = 'capitalAssignmentCarrier'
        fee = self.parent.grants[role]
        # Require one block unit per admitted model at promotion. EXEC is funded separately.
        continuity = g.continuity_targets(self.s.native, self.s.amount)
        limit=self.write('continuity.json',continuity)
        terms = dict(network=NET,continuity=continuity,registrantBond=self.s.bond,modelClass=g.SMOL,assignmentSompi=self.s.amount,
                     input=fee['point']['transactionId']+':0',inputSompi=fee['output']['value'],
                     confirmedDaa=fee['accepting_daa'],maxFeeSompi=fee['fee_cap'],changeAddress=self.plan['payerAddress'])
        proposal = self.write('terms.json',terms)
        obj = self.folder/'assignment.borsh'
        result = self.cli('assign','assign-capital','--key-stdin','--bond',self.s.bond,'--class-id',g.SMOL,
                          '--amount-sompi',self.s.amount,'--continuity',limit,'--out',obj,group='bond',roles=('owner0',),stdin='owner0')
        check(result['bond']==self.s.bond and same(result['assignments'],g.initial_capital(self.s.native, self.s.amount)) and result['amountSompi']==self.s.amount
              and result['sequence']==1 and result['reviewedTip']==self.point['sink'] and result['submitted'] is False
              and result['object']==str(obj), 'wrong assignment terms')
        g.check_packet('capital',{role:b'\x01\x00'+self.collect(obj.name)},self.s.premine,self.s.amount,None,None,native=self.s.native)
        self.cli('capital','fund-capital-assignment','--terms',proposal,'--descriptor',self.s.opening['descriptor'],
                 '--object',obj,'--funding',self.write('funding.json',fee),'--output-packet',self.output,
                 group='bond',roles=(role,),final=True)
        return {}

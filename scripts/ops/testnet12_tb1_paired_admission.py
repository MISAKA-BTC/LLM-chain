"""One fresh isolated G1 admission. Requires a live parent, pinned opening and four private peers."""
from contextlib import ExitStack, contextmanager
from hashlib import blake2b, sha256
from pathlib import Path
import os
import subprocess
import tempfile
import time

from smol_admission_carriers import point
from testnet12_public_fence_preflight import require
from testnet12_mad2_payments import retained, private_directory
from testnet12_registrant_observation import index
from testnet12_tb1_trial_progress import Progress, canonical, decode, document, issue_once, read
from testnet12_tb1_edge_float import sponsor_public
from testnet12_tb1_edge_standby import helper_path
from testnet12_tb1_paired_inventory import bond_path
import testnet12_tb1_trial_local as local
import testnet12_tb1_paired_opening as opening
import testnet12_tb1_paired_startup as startup
import testnet12_tb1_continuous_setup as setup
import testnet12_tb1_isolated_holders as holders
import testnet12_selected_carrier as carrier


def digest(path):
    return sha256(read(path,private=True)).hexdigest()


def signed_identity(wire, native, i, owner, worker, material, request, approved):
    offset = holders.BOND_START + 2*i*holders.KEY_WIDTH
    terms = request['terms']
    require(owner == wire[offset:offset+holders.KEY_WIDTH] and worker.hex() == material['signingKeyHex']
            and owner != worker and request['kind'] == setup.DUTY and request['source_offer_hex'] is None
            and request['authority_id'] == approved and terms['genesis'] == native['genesis']
            and terms['version'] == 4 and terms['owner'] == blake2b(owner).hexdigest()
            and terms['worker'] == blake2b(worker).hexdigest()
            and terms['consensus_params'] == native['consensusParamsId']
            and terms['consensus_schedule'] == native['consensusScheduleId']
            and terms['maximum_role_exposure_sompi'] == 10**8, 'wrong finite duty identity')
    holders.check_316_horizon(opening.ACTIVATION,6,terms)


def empty(peer):
    pool = peer.call('getMempoolEntries',dict(includeOrphanPool=True,filterTransactionPool=False))
    require(pool['mempoolEntries'] == [], 'pending private transaction')


def available(peer, row, source):
    key = point(source['outpoint'])
    entry = source['utxoEntry']
    facts = peer.call('getPalwProducerFacts',dict(classId='',bondTransactionId='',bondIndex=0,withBond=False))
    coins = peer.call('getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=[key]))
    require(facts['available'] is coins['available'] is True and facts['chainPoint'] == coins['sink'] == row['sink']
            and coins['virtualDaa'] == row['virtual'] and key not in facts['lockedBondOutpoints']
            and peer.call('getStakeBond',dict(bondOutpoint=key))['available'] is False, 'reserved or stale input')
    coin, = coins['outpoints']
    script = entry['scriptPublicKey']
    listed,spent = index(peer,source['address'],script)
    require(coin['present'] is True and coin['outpoint'] == key and coin['amount'] == entry['amount']
            and coin['isCoinbase'] is False and coin['blockDaaScore'] == 0
            and format(coin['scriptVersion'],'04x')+coin['scriptHex'] == script
            and key not in spent and listed[key] == entry, 'unavailable original fee input')


def split_packet(packet, source, reserved):
    tx = packet['transaction']
    src, = tx['inputs']
    require(packet['transactionId'] == carrier.transaction_hash(tx,identifier=True)
            and packet['mass'] == 102000 and packet['feeSompi'] == reserved['feeSompi'] == 10**6
            and src['previousOutpoint'] == reserved['source'] == source['outpoint'] and src['signatureScript']
            and tx['subnetworkId'] == '00'*20 and not tx['payload']
            and canonical([o['value'] for o in tx['outputs']]) == canonical(reserved['expectedOutputsSompi'])
            and len(tx['outputs']) == 16
            and all(o['scriptPublicKey'] == source['utxoEntry']['scriptPublicKey'] for o in tx['outputs'])
            and sum(o['value'] for o in tx['outputs'])+packet['feeSompi'] == source['utxoEntry']['amount'],
            'different private split')
    return carrier.transaction_hash(tx)


def selected(ctrl, row, tx, guard):
    guard()
    tid = carrier.transaction_hash(tx,identifier=True)
    signed = carrier.transaction_hash(tx)
    opts = dict(parent=row['sink'],virtual=row['virtual'],txid=tid,steps=60,signed_hash=signed)
    included = ctrl.transaction(**opts)
    require(included['state'] == 'IncludedAcceptanceUnconfirmed'
            and included['includedBlock'] == included['selected']['sink'], 'unconfirmed inclusion')
    guard()
    child = ctrl.beat(included['selected'],60)
    proof = ctrl.transaction(**opts,receipt=True)
    require(proof['state'] == 'Accepted' and proof['receipt']['acceptingBlock'] == child['sink']
            and child['parent'] == included['includedBlock'] and proof['selected'] == child,
            'unconfirmed selected acceptance')
    receipt = dict(transactionId=tid,transaction=tx,inclusionBlock=included['includedBlock'],
                   acceptingDaa=child['daa'],rewardAcceptingDaa=child['virtual'])
    block = ctrl.peers[0].call('getBlock',dict(hash=child['sink'],includeTransactions=True))['block']
    require(block['header']['hash'] == child['sink'], 'different accepting child')
    return child,receipt,block,proof


class Admission:
    """Predecessor, candidate and payer identities belong to this single opening."""
    def __init__(self,watch,cfg,wire,native,*,release,projected,reserved,heartbeat,guard):
        self.watch,self.root,self.guard,self.heartbeat = watch,watch.root,guard,heartbeat
        self.cfg,self.wire,self.native = cfg,wire,native
        self.build = Path(cfg['build']['directory'])
        self.release = release
        self.miner = None
        self.pins = {}
        self.check()
        root = self.root
        require(__debug__ and local.HOST == '127.0.0.1' and wire.startswith((b'MSKPDV09', b'MSKPDW09'))
                and native['network'] == 'devnet-1' and native['genesis'] != holders.tb.GENESIS
                and native['build']['privateIntegrationClock'] is native['build']['privateIntegrationConfig'] is True
                and native['shortCourtProfile'] is native['deferredAwardProfile'] is False
                and native['tb1Generation']['firstExecV4Daa'] == 142
                and not any(os.path.lexists(root/f) for f in ('initial','standby','runtime','funded-plan.json'))
                and not any(root.glob('tb1-split-*')) and not any(root.glob('split-intent-*')),
                'expected a fresh isolated G1')
        require(local.load_session(root,launch=True) == (cfg,wire,native), 'changed admission inputs')
        stage = document(root/'opening.json')
        self.row,self.observed = stage['point'],stage['observations']
        plan,cap = opening.reconcile(root,release,projected,self.row,self.observed,[0]*4)
        self.plan = plan
        self.reserved = startup.reservations(wire,native,plan,self.row,self.observed)
        require(stage['signatures'] == stage['sent'] == 0 and cap['fullLoadFeesAtCapSompi'] == 468000000
                and digest(root/'reserved-inputs.json') == reserved == sha256(canonical(self.reserved)).hexdigest()
                and digest(root/'plan.json') == self.reserved['planSha256']
                and plan['proposal']['deadlineExclusiveDaa'] == 157,'different funded opening')
        self.helper = decode(read(self.build/'output.json'))['tb1-isolated-split']['sha256']
        opening.bundle.verify_tools(self.build,cfg['build'],release)
        self.pins = {root/f:h for f,h in document(root/'projection.json')['files'].items()}
        for name in ('opening.json','plan.json','projection.json','reserved-inputs.json'):
            self.pins[root/name] = digest(root/name)
        self.original = self.observed['rows']
        self.seats = plan['proposal']['seats']
        self.held = [s['source'] for s in self.reserved['splits']]
        self.caps = dict(recovery_cap=10**6,binding_cap=10**6)
        self.receipts,self.children = {},{}
        self.history = [self.original,self.receipts,self.children,self.seats,self.caps]
        self.check()
        issue_once(root/'admission-start.json',dict(genesis=native['genesis'],release=release,
                                                   projected=projected,reserved=reserved))

    def check(self):
        self.guard()
        require(self.watch.guard() is True and self.watch.authority.check_setup()
                and time.monotonic() < self.watch.started+3000
                and not any(os.path.lexists(self.root/n) for n in ('STOP','stopped.json','run/diagnostic.json'))
                and (self.miner is None or self.miner.poll() is None), 'lost original setup authority')
        for path,pin in self.pins.items():
            require(digest(path) == pin,'changed admission record')
        require(not any(os.path.lexists(self.root/f'holder-{i}'/k) for i in range(8) for k in setup.STOPS),
                'stopped holder')

    @contextmanager
    def progress(self, seconds, *, mining):
        self.check()
        with ExitStack() as stack:
            if mining:
                self.miner = stack.enter_context(self.heartbeat(self.watch))
            remaining = int(self.watch.started+3000-time.monotonic())
            require(0 < remaining <= 3000,'outside preparation')
            ctrl = Progress(local,self.root,stack,min(seconds,remaining))
            require(ctrl.cfg == self.cfg and ctrl.after == self.native,'different admission session')
            ctrl.barrier()
            self.check()
            completed = False
            yield ctrl
            self.check()
            completed = True
        require(completed and (not mining or self.miner.poll() is not None),'incomplete helper shutdown')
        self.miner = None

    def prefix(self,i):
        return [*local.node_stack_prefix(),str(self.build/'bin/misaka'),'--network','devnet-1',
                '--rpc',f"127.0.0.1:{self.cfg['ports'][i][1]}",'--paid-devnet-profile',
                *self.cfg['profile'][1:],*self.cfg['extra']]

    def cli(self,i,*arguments):
        self.check()
        return decode(subprocess.check_output([*self.prefix(i),*arguments],env=local.environment(self.root),
                                              cwd=self.root,stdin=subprocess.DEVNULL,timeout=105))

    @contextmanager
    def authority(self):
        with tempfile.TemporaryDirectory(dir=self.root) as tmp:
            authority = setup.Authority(self.build/'bin/misaka',self.plan,Path(tmp))
            authority.prefix[:0] = local.node_stack_prefix()
            yield authority

    def original_state(self,ctrl):
        self.check()
        require(ctrl.fleet(synced=True) == self.row and ctrl.epochs == [0]*4
                and local.verify_funds(ctrl.peers,self.cfg,self.wire,self.native) == self.observed,
                'changed initial balances')
        for peer in ctrl.peers:
            empty(peer)

    def duties(self,ctrl):
        self.original_state(ctrl)
        root = self.root
        with self.authority() as authority:
            drafts,report = setup.review('prepare-duty',self.plan,self.wire,authority)
            approved = document(root/opening.REPORT)['authorities']
            require(canonical(report['authorities']) == canonical(approved),'changed prepared authorities')
            pairs = []
            keys = set()
            for i in range(8):
                home = root/f'holder-{i}'
                src = root/'unsigned-projection'/str(i)
                owner = bond_path(root,i,'owner')
                worker = home/'common-87-keys/common-signing-87.seed'
                a,b = sponsor_public(owner),sponsor_public(worker)
                keys.update([a,b])
                req = src/'duty-keys.prepared.json'
                request = document(req)
                signed_identity(self.wire,self.native,i,a,b,document(home/'public.json'),request,approved[str(i)][setup.DUTY])
                require(all(read(src/k,private=True)==v for k,v in drafts[i].items())
                        and not any(home.glob('autonomous-*')) and not any(os.path.lexists(home/k)
                        for k in ('archive','backup',setup.ROLE,setup.ROUTES,setup.FILES['managed-archives'],
                                  setup.FILES[setup.DUTY])), 'stale or changed holder setup')
                pairs.append((home,owner,worker,req,request,a,b))
            require(len(keys)==16,'shared owner or worker')
            for i,(home,owner,worker,req,request,a,b) in enumerate(pairs):
                self.original_state(ctrl)
                for name in ('archive','backup'):
                    (home/name).mkdir(mode=0o700)
                    private_directory(home/name)
                for name in (setup.ROLE,setup.ROUTES,setup.FILES['managed-archives']):
                    retained(home/name,drafts[i][name])
                    self.pins[home/name] = sha256(drafts[i][name]).hexdigest()
                target = home/setup.FILES[setup.DUTY]
                desc = dict(bond=i,genesis=self.native['genesis'],opening=self.row['sink'],
                            request=digest(req),authority=request['authority_id'])
                require(sponsor_public(owner)==a and sponsor_public(worker)==b and not os.path.lexists(target),
                        'changed signing pair')
                issue_once(root/f'duty-intent-{i}.json',desc)
                result = self.cli(i%4,'palw','resident-authority','sign','--prepared',req,'--key-file',owner,
                                  '--key-file',worker,'--out',target,'--json')
                require(result['authorityId']==desc['authority'] and result['signaturesVerified'] is True,
                        'unexpected signed duty')
                self.pins[target] = digest(target)
                issue_once(root/f'duty-proof-{i}.json',dict(desc,signed=self.pins[target]))
            self.original_state(ctrl)
            _,final = setup.review(setup.VERIFY_DUTY,self.plan,self.wire,authority)
            require(canonical(final['authorities'])==canonical(approved),'different duty verification')
            self.original_state(ctrl)
            issue_once(root/'duty-checked.json',final)
            self.pins[root/'duty-checked.json'] = digest(root/'duty-checked.json')

    def balances(self,ctrl,source=None):
        self.check()
        row = self.row
        require(ctrl.fleet(synced=True)==row and ctrl.epochs==[0]*4
                and 141 <= row['virtual'] < 157 and row['blue'] <= 300, 'outside admission window')
        views = []
        for peer in ctrl.peers:
            empty(peer)
            entries = peer.call('getUtxosByAddresses',dict(addresses=self.cfg['addresses']))['entries']
            entries.sort(key=lambda e:point(e['outpoint']))
            money = holders.reconcile_initial_rewards(self.wire,self.native,self.original,entries,
                        self.receipts,self.children,self.seats,self.held,split_mode=True,**self.caps)
            if source is not None:
                require(source in entries, 'original input changed')
                available(peer,row,source)
            views.append((entries,money))
        require(views.count(views[0])==4 and ctrl.fleet(synced=True)==row, 'moving or inconsistent balances')
        return views[0]

    def split(self,ctrl,i):
        root,row = self.root,self.row
        source = self.original[9+i]
        reserved = self.reserved['splits'][i]
        require(i == len(self.receipts) and row['blue'] == 282+2*i and row['virtual'] < 149
                and source['outpoint'] == reserved['source'] and reserved['owner']==i, 'wrong split sequence')
        _,before = self.balances(ctrl,source)
        require(before['indexedSompi']==10**18-i*100000,'unexpected pre-split money')
        seed = bond_path(root,i,'owner')
        offset = holders.BOND_START+2*i*holders.KEY_WIDTH
        require(sponsor_public(seed)==self.wire[offset:offset+holders.KEY_WIDTH], 'wrong split owner')
        output = root/f"tb1-split-{self.native['premineTxid']}-{41+i}.json"
        require(not os.path.lexists(output),'prior split packet')
        tool = helper_path(self.cfg,self.helper)
        issue_once(root/f'split-intent-{i}.json',dict(genesis=self.native['genesis'],row=row,split=reserved))
        self.check()
        with os.fdopen(os.open(seed,os.O_NOFOLLOW|os.O_RDONLY),'rb') as f:
            subprocess.run([*local.node_stack_prefix(),str(tool),self.cfg['profile'][1],
                            self.native['manifestSha256'],self.native['genesis'],str(i)],
                           cwd=root,env=local.environment(root),stdin=f,check=True,timeout=40)
        raw = read(output,private=True)
        packet = decode(raw)
        signed = split_packet(packet,source,reserved)
        txid,tx = packet['transactionId'],packet['transaction']
        self.balances(ctrl,source)
        self.pins[output] = sha256(raw).hexdigest()
        issue_once(root/f'split-send-{i}.json',dict(txid=txid,signed=signed,sha256=self.pins[output],parent=row))
        self.check()
        peer = ctrl.peers[0]
        require(peer.call('submitTransaction',dict(transaction=tx,allowOrphan=False))['transactionId']==txid,
                'different submitted split')
        until = time.monotonic()+15
        while True:
            self.check()
            template = peer.call('getBlockTemplate',dict(payAddress=self.cfg['heartbeatAddress'],extraData=[]))
            block = template['block']
            require(template['isSynced'] and block['header']['parentsByLevel'][0]==[row['sink']],
                    'changed split template')
            txs = block['transactions']
            if len(txs)>1:
                require(len(txs)==2 and carrier.transaction_hash(txs[1])==signed, 'different pending split')
                break
            require(time.monotonic()<until,'split not observed')
            time.sleep(.25)
        tag = f'split-{i}'
        self.row,self.receipts[tag],self.children[tag],proof = selected(ctrl,row,tx,self.check)
        issue_once(root/f'split-received-{i}.json',dict(receipts=self.receipts,children=self.children,proof=proof))

    def finish_splits(self,ctrl):
        entries,money = self.balances(ctrl)
        row = self.row
        cut = holders.observe_unspent(ctrl.peers,self.wire,self.native,self.cfg['addresses'],split_history=self.history)
        require(cut['selected']==row['sink'] and cut['recovery']==cut['preparation']=='absent'
                and len(entries)==81 and money['indexedSompi']==10**18-400000
                and all(holders.check_fee_sources(peer,cut,entries,split_history=self.history)==69
                        for peer in ctrl.peers),'wrong post-split allocation')
        splits = {}
        for i in range(4):
            rec = self.receipts[f'split-{i}']
            block = ctrl.peers[0].call('getBlock',dict(hash=rec['inclusionBlock'],includeTransactions=True))['block']
            points = [point(self.held[i])] + [rec['transactionId']+':'+str(j) for j in range(16)]
            reads = [p.call('getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=points)) for p in ctrl.peers]
            obs = dict(selected=row['sink'],virtualDaa=row['virtual'],transaction=block['transactions'][1],reads=reads)
            roots,minimum = holders.split_sources(self.original[9+i],obs,10**6)
            require(len(roots)==16 and minimum==624937500, 'wrong selected split roots')
            splits[str(i)] = obs
        require(ctrl.fleet(synced=True)==row and row['blue']==290 and row['virtual']==145, 'moving split checkpoint')
        path = self.root/'split-verified.json'
        issue_once(path,dict(history=self.history,cut=cut,splits=splits,entries=entries))
        self.pins[path] = digest(path)

    def preview(self,ctrl):
        self.balances(ctrl)
        with self.authority() as authority:
            preview = setup.review_initial(ctrl.peers,self.plan,self.wire,authority,
                        self.cfg['addresses'],self.cfg['heartbeatAddress'],split_history=self.history)
        require(preview['checkedFeeSources']==69 and preview['matchingPeers']==4
                and preview['selected']==self.row['sink'] and preview['native']['candidateClock'][0]==145
                and preview['signingAuthorized'] is preview['submitted'] is preview['nativeAdmissionConfirmed'] is False
                and preview['allocation']['indexedSompi']==10**18-400000
                and preview['recovery']==preview['preparation']=='absent', 'changed native preview')
        self.balances(ctrl)
        return preview


def fund_connected(watch,cfg,wire,native,*,release,projected,reserved,heartbeat,guard):
    from testnet12_tb1_paired_recovery import Recovery
    from testnet12_tb1_edge_opening import open_after_keys
    session = Admission(watch,cfg,wire,native,release=release,projected=projected,reserved=reserved,
                        heartbeat=heartbeat,guard=guard)
    with session.progress(750,mining=False) as ctrl:
        session.duties(ctrl)
    with session.progress(700,mining=True) as ctrl:
        session.original_state(ctrl)
        for i in range(4):
            session.split(ctrl,i)
        session.finish_splits(ctrl)
    with session.progress(300,mining=False) as ctrl:
        preview = session.preview(ctrl)
        recovery = Recovery(session,preview)
        recovery.check_splits(ctrl)
        issue_once(session.root/'native-preview.json',preview)
    with session.progress(1200,mining=True) as ctrl:
        recovery.execute(ctrl)
    with session.progress(1400,mining=True) as ctrl:
        _,funded,_,duties = open_after_keys(ctrl,helper_sha256=session.helper,
                           plan_sha256=session.reserved['planSha256'],guard=session.check)
    session.check()
    return funded,duties

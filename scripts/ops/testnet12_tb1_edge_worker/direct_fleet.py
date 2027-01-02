"""Selected W10 setup inside the bounded paid supervisor. No independent run clock."""
from concurrent.futures import ThreadPoolExecutor
from hashlib import blake2b, sha256, sha3_512
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

from devnet_verification import unique
from misaka_wrpc_json import WsRpcError
from protected_claim_observation import hash64, unsigned, require
from testnet12_mad2_payments import canonical, private_directory, retained
from . import direct_setup
from .direct_preflight import compare
from .direct_readback import readback
from paid_direct_genesis import MANIFEST, PAID_VERSIONS, RESERVED_VERSION


class Pending(Exception):
    """The branch moved or has not committed the carrier yet."""


def same(rows):
    require(len(rows) == 8 and all(canonical(r) == canonical(rows[0]) for r in rows[1:]),
            'eight independent selected observations required')
    return rows[0]


def common_tip(nodes, native, rpc):
    peers, tips = [], set()
    require(len(nodes) == 8, 'expected eight W10 nodes')
    for node in nodes:
        status = rpc(node, 'getPalwNodeStatus')
        require(status['genesisHash'] == native['genesis'] and all(
            status[k] == native[k] for k in ('consensusParamsId','consensusScheduleId')), 'foreign W10 peer')
        if rpc(node, 'getServerInfo')['isSynced'] is not True:
            raise Pending('sync')
        peer = rpc(node,'getInfo')['p2pId']
        require(isinstance(peer,str) and peer and peer not in peers, 'repeated W10 peer')
        peers.append(peer)
        tips.add(hash64(rpc(node,'getBlockDagInfo')['sink']))
    if len(tips) != 1:
        raise Pending('different selected points')
    return peers, tips.pop()


def snapshot(cli, native, tip):
    def observe(i):
        row = cli(i,'mining','tb1-direct','--pinned-block',tip,'--action','status')
        require(row['action'] == 'status' and row['readOnly'] is True and row['signed'] is False
                and row['historicalOnly'] is False
                and row['submitted'] is False and row['block'] == row['pinnedBlock'] == tip
                and row['stateRoot'] == row['committedParentStateRoot']
                and row['parent'] == row['committedParent'] and hash64(row['committedRoot'])
                and row['rulesId'] == native['tb1DirectService']['rulesId'] and hash64(row['registrationCut'])
                and hash64(row['capacityPolicy']) == native['capacityPolicy']
                and row['configuration'] == native['tb1DirectService']['configuration']
                and unsigned(row['coinbaseSpendMaturity']) == unsigned(native['coinbaseSpendMaturity'])
                and unsigned(row['parentDaa']) <= unsigned(row['daa']) <= unsigned(row['virtualDaa']),
                'invalid direct CLI status')
        direct_setup.action(native,row)
        return row
    with ThreadPoolExecutor(max_workers=2) as pool:
        rows = list(pool.map(observe,range(8)))
    # Import sessions are local to each node. The CLI checks for changes
    # across its reads. Retain them individually with the original responses.
    view = same([{k:v for k,v in row.items() if k != 'importEpoch'} for row in rows])
    return rows, view


def selected_fees(nodes, view, seats, rpc):
    fields = ('join','registration')
    inputs = [s[k] for s in seats for k in fields]
    points = [f"{hash64(x['transactionId'])}:{unsigned(x['index'],32)}" for x in inputs]
    require(len(points) == len(set(points)) == 8, 'need eight distinct initial fee inputs')
    reads = []
    for node in nodes:
        data = rpc(node,'getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=points))
        if data['sink'] != view['block'] or unsigned(data['virtualDaa']) != view['virtualDaa']:
            raise Pending('fee snapshot moved')
        require(data['available'] is True and data['reserveBalances'] == [] and
                [r['outpoint'] for r in data['outpoints']] == points, 'missing or reordered fee inputs')
        reads.append(data['outpoints'])
    coins = same(reads)
    result = [dict(seat=i) for i in range(4)]
    for i,(proposal,coin) in enumerate(zip(inputs,coins,strict=True)):
        seat = i//2
        daa = unsigned(coin['blockDaaScore'])
        require(coin['present'] is True and unsigned(coin['scriptVersion'],16) == 0
                and coin['scriptHex'] == '76c440'+hash64(seats[seat]['payer'])+'88a6'
                and unsigned(coin['amount']) == unsigned(proposal['availableSompi'])
                and type(coin['isCoinbase']) is bool, 'unavailable or changed W10 payer output')
        mature = daa + (view['coinbaseSpendMaturity'] if coin['isCoinbase'] else 0)
        require(mature <= unsigned(proposal['matureDaa']), 'fee maturity later than reserved')
        if view['daa'] < proposal['matureDaa']:
            raise Pending('fee maturity')
        result[seat][fields[i%2]] = dict(point={k:proposal[k] for k in ('transactionId','index')},
            output=dict(value=coin['amount'],scriptPublicKey='0000'+coin['scriptHex']),
            unspent=True,mature=True,acceptingDaa=daa)
    return result


def pending_direct(nodes,rpc,saved):
    """An unconfirmed relay holds the debit but cannot prove selection."""
    from testnet12_selected_carrier import transaction_hash
    by_input = {canonical(row['input']):i for i,row in saved.items()}
    require(len(nodes)==8 and len(by_input)==len(saved), 'ambiguous W12 direct relay inventory')
    seen = set()
    for node in nodes:
        pool = rpc(node,'getMempoolEntries',dict(includeOrphanPool=True,filterTransactionPool=False))
        for entry in pool['mempoolEntries']:
            tx = entry['transaction']
            for debit in tx['inputs']:
                i = by_input.get(canonical(debit['previousOutpoint']))
                if i is None:
                    continue
                require(transaction_hash(tx,identifier=True)==saved[i]['transactionId']
                        and transaction_hash(tx)==saved[i]['transactionHash'],
                        'different pending W12 payment or witness')
                seen.add(i)
    return seen


def selected_direct(nodes,rpc,row,saved):
    """Join the authenticated status row to the exact fee witness on every peer."""
    from testnet12_selected_carrier import verify_body
    block = hash64(row['block'])
    require(len(nodes)==8 and saved is not None and row['transactionId']==saved['transactionId']
            and hash64(row['acceptedChild'])!=block, 'W12 selected origin differs')
    for node in nodes:
        body = rpc(node,'getBlock',dict(hash=block,includeTransactions=True))['block']
        require(body['verboseData']['isChainBlock'] is True and
                verify_body(body,block,saved['transactionId'],saved['transactionHash']),
                'W12 selected body differs from authorized transaction')


_INITIAL_VIEW = 'tb1-initial-position-v1'
_JOB_VIEW = 'minimal-resident-job-resources-v1'
_POSITION_WAITS = (
    'another service needs the initial marker',
    'live SCHEDULE or Court load occupies the W12 initial position',
    'resident observation selected point or import epoch advanced',
    'resident observation import owner is not stable',
    'resident observation consensus instance changed',
    'candidate clock changed during resident preview',
    'virtual UTXO publication changed during resident observation',
    'historical import/pruning generation changed or incomplete',
    # palw_fast_worker_v1::current and with_gc2_candidate_clock use
    # io::ErrorKind::WouldBlock directly on a moving publication.
    'operation would block',
)
_UNSIGNED_MOVED = (
    b'error: selected tip changed during template review',
    b'error: TB1 candidate changed before fee signature or transmission',
    b'error: direct TB1 selected tip or reservation changed; retain the original signing evidence',
)


def _position_wait(error, tip):
    """Check the wRPC diagnostic of this exact unsigned read, never a substring."""
    if error.method != 'getPalwFenceSchedule' or type(error.error) is not dict:
        return False
    message = error.error.get('message')
    if type(message) is not str or len(message) > 8192:
        return False
    try:
        reply = json.loads(message,object_pairs_hook=unique)
    except (ValueError, RecursionError):
        return False
    if type(reply) is not dict or set(reply) != {'misakaRpcErrorV1'}:
        return False
    detail = reply['misakaRpcErrorV1']
    return (type(detail) is dict and detail.get('parent') == tip
            and detail.get('code') == 'NativeUnavailable' and detail.get('retry') == 'AfterStateChange'
            and detail.get('message') in _POSITION_WAITS
            and all(detail.get(k) is None for k in ('root','claim','case_id'))
            and detail.get('sources',[]) in ([],[detail['message']]))


def _job_inputs(cli, i, view, debits):
    # Each template ordinal has its own inputs. Even a skipped ordinal
    # cannot recycle the input committed to a different job.
    reads = []
    for start in range(0,len(debits),64):
        group = debits[start:start+64]
        points = [key for key,_,_ in group]
        data = cli.rpc(cli.nodes[i],'getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=points))
        if data['sink'] != view['block'] or unsigned(data['virtualDaa']) != view['virtualDaa']:
            raise Pending('W13 Job payment selection moved')
        require(data['available'] is True and data['reserveBalances'] == []
                and [coin['outpoint'] for coin in data['outpoints']] == points, 'missing Job inputs')
        for (_,fee,payer),coin in zip(group,data['outpoints'],strict=True):
            require(coin['present'] is True and unsigned(coin['scriptVersion'],16) == 0
                    and coin['scriptHex'] == '76c440'+payer+'88a6' and unsigned(coin['amount']) > fee
                    and type(coin['isCoinbase']) is bool, 'spent, underfunded or different Job payer')
            maturity = unsigned(coin['blockDaaScore'])+(view['coinbaseSpendMaturity'] if coin['isCoinbase'] else 0)
            if maturity > view['daa']:
                raise Pending('W13 Job fee input not yet mature')
        reads.extend(data['outpoints'])
    reserved = {key for key,_,_ in debits}
    pool = cli.rpc(cli.nodes[i],'getMempoolEntries',dict(includeOrphanPool=True,filterTransactionPool=False))
    for entry in pool['mempoolEntries']:
        for txin in entry['transaction']['inputs']:
            coin = txin['previousOutpoint']
            if f"{hash64(coin['transactionId'])}:{unsigned(coin['index'],32)}" in reserved:
                raise Pending('W13 Job input already pending')
    return sha256(canonical(reads)).hexdigest()


def job_position(native, service, *, cli, rows, view, root, offer, plan, terms, supplier_stock):
    """Price one prepared offer on eight independent selected readers.

    A template is permission to try. The Holder still serializes local
    pending owners and rechecks their funding before each Job signature.
    """
    from .direct_resident import source, _point
    tip = hash64(view['block'])
    require(native['tb1CarriageVersion'] == RESERVED_VERSION and len(rows) == len(cli.nodes) == 8
            and len(offer) <= 16384 and len(offer) > 956+3198 and offer[:2] == b'\x02\0'
            and offer[66:130].hex() == hash64(plan['profile']) == terms['profile']
            and offer[130:194].hex() == hash64(terms['lease']) and offer[194:258].hex() == tip
            and int.from_bytes(offer[258:266],'little') == unsigned(terms['first_sequence'])
            and offer[-352:-288].hex() == tip and hash64(root) and view['start'] is not None,
            'wrong W13 Job source, lease or selected fleet')
    digest = sha3_512(b'MISAKA/PALW/MinimalGC2/job-offer/id/v2'+offer).hexdigest()
    key = tip+'/'+offer.hex()
    index = unsigned(plan['candidateIndex'])
    bond = service['candidates'][index]['registrations'][0]['bond']
    inputs = [terms[k][0] for k in ('original_fee_inputs','review_fee_inputs')]
    # JobOfferV1 V2 trailer: OriginalFeeV1 (2716) + Review (482).
    require(_point(inputs[0]) == offer[-606:-538] and _point(inputs[1]) == offer[-172:-104]
            and inputs[0] != inputs[1], 'different W13 original or review input')
    expected = dict(offer=digest,profile=plan['profile'],lease=terms['lease'],model=plan['model'],
                    sequence=terms['first_sequence'],candidateSnapshot=hash64(offer[-416:-352].hex()),
                    bond=bond,originalInput=inputs[0],reviewInput=inputs[1],
                    deadlineMs=int.from_bytes(offer[-220:-212],'little'),
                    deadlineDaa=int.from_bytes(offer[-212:-204],'little'),
                    originalCap=int.from_bytes(offer[-538:-530],'little'),
                    reviewCap=int.from_bytes(offer[-104:-96],'little'),
                    signed=False,admissionProven=False,fundsReserved=False,pendingIncluded=False)
    payer = blake2b(offer[-3198:-606],key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
    debits = [(f"{hash64(p['transactionId'])}:{unsigned(p['index'],32)}",expected[cap],payer)
              for field,cap in (('original_fee_inputs','originalCap'),('review_fee_inputs','reviewCap'))
              for p in terms[field]]
    count = len(terms['original_fee_inputs'])
    require(2 <= count == len(terms['review_fee_inputs']) <= 1120
            and len(supplier_stock) == 2*count
            and all(unsigned(fee) > 0 and hash64(owner) != payer for _,fee,owner in supplier_stock),
            'incomplete or shared W13 supplier funding')
    debits.extend(supplier_stock)
    require(len({key for key,_,_ in debits}) == len(debits), 'repeated or incomplete W13 Job inputs')
    def read(i):
        inputs_digest = _job_inputs(cli,i,view,debits)
        try:
            v = cli.observe(i,_JOB_VIEW,key)
        except WsRpcError as error:
            if not _position_wait(error,tip):
                raise
            return None
        require(v['kind'] == _JOB_VIEW and unsigned(v['version']) == 1 and v['readOnly'] is True
                and v['found'] is True and v['selectedBlock'] == tip == rows[i]['block']
                and all(v[k] == native[k] for k in ('genesis','consensusParamsId','consensusScheduleId'))
                and hash64(v['nativeMinimalActivation']) == v['configuredMinimalActivation']
                and source.decimal(v['selectedDaa']) == unsigned(view['daa'])
                and source.decimal(v['selectedBlue']) == unsigned(view['blue'])
                and v['nativePostStateRoot'] == root, 'different W13 Job branch')
        q = v['state']
        require(all(canonical(q[k]) == canonical(value) for k,value in expected.items())
                and unsigned(q['blue']) > view['blue']
                and max(view['daa'],terms['not_before_daa']) <= unsigned(q['daa'])
                    < min(terms['expires_daa'],q['deadlineDaa'])
                and source.decimal(v['rateClockAbsoluteMs']) < q['deadlineMs']
                and 0 < unsigned(q['rewardSompi']) <= terms['maximum_total_reward_sompi']
                and 0 < q['originalCap'] <= terms['maximum_total_original_fees_sompi']
                and 0 < q['reviewCap'] <= terms['maximum_total_review_fees_sompi'],
                'different W13 Job commitments or expired authority')
        slots = q['controlSlots']
        start = 600*terms['first_sequence']
        require(type(slots) is list and slots == sorted(set(map(unsigned,slots)))
                and all(n-start in (*range(-28,29,8),*range(244,269,8)) for n in slots)
                and len(q['carrier']) == len(q['selectedTb1']) == len(plan['lease']['resources']) == 6
                and all(unsigned(cost) <= unsigned(room) for cost,room in
                        zip(q['carrier'],plan['lease']['resources'],strict=True))
                and all(q['carrier'][:5]) and all(unsigned(x)>=0 for x in q['selectedTb1'])
                and len(q['courtService']) == 3 and all(map(unsigned,q['courtService']))
                and unsigned(q['winnerMaterialBytes']) and unsigned(q['leaseBytes']) > 0
                and unsigned(q['reviewBytes']) <= q['leaseBytes'],
                'inconsistent W13 control calendar, carrier or Court resources')
        source.decimal(v['virtualGeneration'])
        if source.decimal(v['importEpoch']) != unsigned(rows[i]['importEpoch']):
            return None
        return dict(v,feeInputsSha256=inputs_digest)
    with ThreadPoolExecutor(max_workers=4) as pool:
        observations = list(pool.map(read,range(8)))
    if any(row is None for row in observations):
        raise Pending('W13 Job import epoch or selected position changed')
    same([{k:v for k,v in r.items() if k not in ('importEpoch','virtualGeneration')} for r in observations])
    return observations


def initial_position(cli, native, rows, view, fixed, seats, kind):
    """Read one immediate quote from all peers. Never multiply it by the seat count."""
    from .direct_resident import source
    name = _INITIAL_VIEW
    require(direct_setup.per_edge(native) and kind in ('register','start') and len(rows)==8,
            'missing W12 position observers')
    require(unsigned(view['daa']) <= unsigned(view['virtualDaa']) < unsigned(fixed['startUntilDaa']),
            'expired W12 start window')
    def read(i):
        try:
            row = cli.observe(i,name,view['block']+'/'+kind)
        except WsRpcError as error:
            if not _position_wait(error,view['block']):
                raise
            return None
        require(row['kind']==name and unsigned(row['version'])==1 and row['readOnly'] is True
                and row['found'] is True and row['selectedBlock']==view['block']
                and all(row[k]==native[k] for k in ('genesis','consensusParamsId','consensusScheduleId'))
                and hash64(row['nativeMinimalActivation'])==row['configuredMinimalActivation']
                and source.decimal(row['selectedDaa'])==unsigned(view['daa'])
                and source.decimal(row['selectedBlue'])==unsigned(view['blue'])
                and hash64(row['nativePostStateRoot'])==row['state']['root'],
                'different W12 selected position')
        _check_position(row['state'],native,view,fixed,seats,kind)
        source.decimal(row['virtualGeneration'])
        if source.decimal(row['importEpoch'])!=unsigned(rows[i]['importEpoch']):
            return None
        return row
    with ThreadPoolExecutor(max_workers=4) as pool:
        readings = list(pool.map(read,range(8)))
    # Finish checking every reply. A temporary hold on one peer must not
    # hide a corrupt response from another or authorize a partial quote.
    if any(row is None for row in readings):
        raise Pending('W12 position occupied or observation changed')
    common = same([{k:v for k,v in r.items() if k not in ('importEpoch','virtualGeneration')} for r in readings])
    return common['state'], readings


def _check_position(q,native,view,fixed,seats,kind):
    start = kind=='start'
    payer = None
    if start:
        debit = seats[0]['registration']
        payer = dict(transactionId=hash64(debit['transactionId']),index=unsigned(debit['index'],32))
    require(q['starting'] is start and q['parent']==view['block']
            and q['configuration']==native['tb1DirectService']['configuration']
            and q['assignment']==view['assignment'] and q['rules']==native['tb1CarriageRulesId']
            and 0 < unsigned(q['edge']) < unsigned(q['acceptingEdge'])==q['edge']+1
            and unsigned(q['blue'])>view['blue'] and view['daa']<=unsigned(q['daa'])
            < unsigned(q['untilDaa'])==fixed['startUntilDaa']
            and q['registrations']==[r['id'] if r else '0'*128 for r in view['registrations']]
            and canonical(q['startPayer'])==canonical(payer), 'wrong W12 position, deadline or payer')
    profile = native['tb1CarriageCapacity']
    operation = 'start' if start else 'join'
    require(len(q['remaining'])==len(q['envelope'])==len(profile['stage'])==6
            and q['envelope'][:2]==[profile[k][operation] for k in ('compute','transient')]
            and all(0 < unsigned(cost) <= unsigned(room) <= unsigned(limit)
                    for cost,room,limit in zip(q['envelope'],q['remaining'],profile['stage'],strict=True)),
            'insufficient W12 position envelope')


def previews(network, native, view, fixed, seats, cli):
    """Bind all four previews before the first signature. Never approve new fees on retry."""
    require(view['registrations'] == [None]*4 and view['start'] is None, 'lost original direct setup')
    grants = []
    for i,seat in enumerate(seats):
        path = network/f'node-{i+1}/keys/direct-setup.json'
        report = cli(i,'mining','tb1-direct','--pinned-block',view['block'],'--action','register','--setup',str(path))
        direct_setup.check_review(native,fixed,view,report,i,'register')
        for key,field in [('join','join'),('start','registration')]:
            proposal = seat[field]
            require(canonical(report[key+'Input']) == canonical(view['seats'][i][field]['point'])
                    and unsigned(report[key+'FeeCap']) == proposal['capSompi'], 'changed initial payment mandate')
        grants.append(hash64(report['approval']))
    require(len(set(grants)) == 4, 'reused direct grant')
    return grants


def receipt(row):
    start = row['start']
    require(all(s['stable'] is True for s in row['registrations']) and row['legacyRecoveryUsed'] is False,
            'unconfirmed direct registration')
    return dict(mode='direct',assignment=row['assignment'],configuration=row['configuration'],
                parent=hash64(start['block']),child=hash64(start['acceptedChild']),root=hash64(start['selectedRoot']),
                paymentAuthority=hash64(start['paymentAuthority']),reservations=hash64(start['reservations']),
                startTransaction=hash64(start['transactionId']),registrations=start['registrations'],
                startConsumed=True,legacyRecoveryUsed=row['legacyRecoveryUsed'])


class LocalCli:
    def __init__(self, nodes, command, rpc, guard, until, *, per_edge=False):
        self.nodes, self.command, self.rpc, self.guard, self.until = nodes, command, rpc, guard, until
        self.per_edge = per_edge

    def observe(self,i,view,key):
        self.guard()
        if view in (_INITIAL_VIEW,_JOB_VIEW):
            require(time.monotonic() < self.until, 'direct preparation expired')
        try:
            row = self.rpc(self.nodes[i],'getPalwFenceSchedule',dict(view=view,key=key))
        finally:
            if view in (_INITIAL_VIEW,_JOB_VIEW):
                self.guard()
                require(time.monotonic() < self.until, 'direct preparation expired')
        require(row['available'] is True and row['found'] is True, 'missing native schedule observation')
        return json.loads(row['viewJson'],object_pairs_hook=unique)

    def __call__(self,i,*args):
        self.guard()
        port = self.nodes[unsigned(i)]['ports']['borsh']
        cmd = [self.command[0],'--network','devnet-1','--rpc',f'127.0.0.1:{port}',*self.command[1:],*args]
        remaining = self.until-time.monotonic()
        require(remaining > 0, 'direct preparation expired')
        try:
            proc = subprocess.run(cmd,stdin=subprocess.DEVNULL,capture_output=True,timeout=min(60,remaining))
        except subprocess.TimeoutExpired:
            self.guard()
            if args[:2]==('mining','submit-paid-hex64'):
                raise direct_setup.RelayPending('timed out awaiting paid relay acknowledgement')
            if args[:2]==('mining','tb1-direct'):
                if args[-2:]==('--action','status'):
                    raise Pending('direct observation timed out')
                if (args[-4::2]==('--approved','--output-packet')
                        and Path(args[-1]).is_file() and not Path(args[-1]).is_symlink()):
                    # The next pass checks the complete journal before dispatch.
                    raise Pending('direct packet published before CLI timeout')
            raise
        self.guard()
        if proc.returncode:
            if proc.returncode in (30,39) and args[:2]==('mining','submit-paid-hex64'):
                raise direct_setup.RelayPending('native paid submission not ready or unconfirmed')
            # Only this exact preview omits the journal writer, approval
            # and output packet. Never classify a signing failure by text.
            if (self.per_edge and proc.returncode == 1 and len(args) == 8
                    and args[:3] == ('mining','tb1-direct','--pinned-block')
                    and args[4:7] in (('--action','register','--setup'),('--action','start','--setup'))
                    and proc.stderr.rstrip(b'\r\n') in _UNSIGNED_MOVED):
                raise Pending('W12 selected tip or clock changed during unsigned preview')
            if args[-2:] == ('--action','status') and any(reason in proc.stderr for reason in (
                    b'awaiting the selected child of a pending direct control',
                    b'waiting for immediate selected acceptance of direct TB1 transaction',
                    b'direct status tip or acceptance read changed', b'resident observation selected point or import epoch advanced',
                    b'selected tip, virtual DAA or import session changed',b'recovery review tip changed')):
                raise Pending('uncommitted or moving direct selection')
            raise RuntimeError(f'W10 CLI {args[:2]} exited {proc.returncode}')
        return json.loads(proc.stdout,object_pairs_hook=unique)


def pinned_document(path, digest=None):
    require(not path.is_symlink() and path.is_file() and path.stat().st_size <= 32<<20, 'invalid W10 input')
    raw = path.read_bytes()
    require(digest is None or sha256(raw).hexdigest() == digest, 'different W10 plan')
    return json.loads(raw,object_pairs_hook=unique)


def check_preparation(root, observer):
    clock = observer.clock
    require(clock.sealed and not clock.lock.closed and clock.bound['launchSha256'] == observer.digest
            and observer.ledger == clock.root.parent/'direct-verification.json'
            and clock.ledger_sha256 == sha256(observer.ledger.read_bytes()).hexdigest(),
            'W13 requires the original sealed allocation clock')
    clock.check()
    require(pinned_document(root/'direct-preparation.json') == dict(clock=str(clock.root.resolve()),
            preparationSha256=sha256(canonical(clock.prep)).hexdigest()), 'different W13 owner preparation')
    pinned_document(root/'direct-predecessor-launch.json',clock.prep['launchSha256'])
    pinned_document(root/'direct-allocation.json',clock.prep['allocationSha256'])


def market_opening(records, peers, pin, model, tip):
    """One selected listing, with a separate DAA, Blue and market clock."""
    from devnet_shared_trace import common
    if any(row['tip'] != tip for _,row in records):
        raise Pending('market tip moved')
    sample = common(records, peers)
    values = sample['values']
    if 'listing' not in values or 'virtualDaa' not in values:
        raise Pending('market not selected on eight nodes')
    listing = values['listing']
    daa = unsigned(listing['daa'])
    require(listing['model'] == model and hash64(listing['root']) and daa <= unsigned(values['virtualDaa']),
            'different market at operation opening')
    if daa < unsigned(pin['minimalGc2Activation']['activationDaa']):
        raise Pending('market not active')
    return dict(block=tip, daa=daa, virtualDaa=values['virtualDaa'], listing=listing,
                observers=sample['observers'], cycle=unsigned(listing['elapsedMs'])//120000)


class Fleet:
    """The supervisor owns process lifetime, session lock and the original cutoff."""
    def __init__(self, observer, pin, nodes, rpc):
        from paid_autonomous_four import direct_cli_args, checked_file
        observer.check_inputs()
        manifest = observer.plan
        require(observer.clock and len(nodes) == 8 and manifest['clock'] == {'mode':'wall'}
                and pin['network'] == 'devnet-1' and pin['chainClockMode'] == 'wall',
                'direct setup requires a bounded wall-clock fleet')
        self.obs, self.nodes, self.rpc = observer, nodes, rpc
        self.auth = auth = manifest['directService']
        require(set(auth) == {'serviceSha256','candidateIndex','residentSha256'}, 'unexpected direct service controls')
        args = direct_cli_args(manifest)
        require(args[0] == '--paid-devnet-profile' and args[2] == pin['manifestSha256'], 'different W10 profile')
        self.network = root = Path(args[1]).parent
        private_directory(root)
        require(root/MANIFEST == Path(args[1]), 'noncanonical W10 network')
        self.plan = plan = pinned_document(root/'direct-service-plan.json',auth['serviceSha256'])
        resident = pinned_document(root/'direct-resident-plan.json',auth['residentSha256'])
        self.index = index = unsigned(auth['candidateIndex'])
        require(resident['servicePlanSha256'] == auth['serviceSha256'] and unsigned(resident['candidateIndex']) == index
                and canonical(plan['launch']) == canonical({k:v for k,v in manifest.items() if k != 'directService'})
                and all(k in pin and canonical(v) == canonical(pin[k]) for k,v in plan['pin'].items()),
                'different launch, paid inventory or selected direct terms')
        self.native = native = pinned_document(root/'after.json')
        require(all(k in pin and canonical(v) == canonical(pin[k]) for k,v in native.items()),
                'direct installation does not match current native inspection')
        self.fixed = readback(native,(root/MANIFEST).read_bytes())
        from .direct_resident import verify_inputs
        if native.get('tb1CarriageVersion') == RESERVED_VERSION:
            check_preparation(root,observer)
            require('publication' in resident and observer.clock.long == ('longRunLimits' in plan['launch']),
                    'W13 setup requires a paid resident and a matching session')
            verify_inputs(root,auth['residentSha256'],preparing=True)
        else:
            report = compare(native,plan,fixed=self.fixed)
            require(report['candidates'][index]['projected'] is True and
                    (not observer.clock.long or report['longScenarioFits']), 'direct launch opportunity unavailable')
            verify_inputs(root,auth['residentSha256'])
        self.seats = plan['candidates'][index]['registrations']
        self.directory = observer.ledger.parent/'direct'
        self.directory.mkdir(mode=0o700,exist_ok=True)
        private_directory(self.directory)
        raw = observer.ledger.read_bytes()
        require(json.loads(raw,object_pairs_hook=unique)['directGenesis'] == native['genesis'],
                'expected a W10 verification ledger')
        self.binding = dict(genesis=native['genesis'],launchSha256=observer.digest,ledgerSha256=sha256(raw).hexdigest())
        self.command = [str(checked_file(manifest['workerBinary'])),*args]
        self.last = None

    def guard(self):
        self.healthy()
        for root in (self.network,self.directory):
            room = shutil.disk_usage(root)
            require(room.free > max((12<<30)+(512<<20),room.total//20+9_770_922), 'insufficient W10 retention space')
        require(self.obs.digest == sha256(self.obs.path.read_bytes()).hexdigest()
                and sha256(self.obs.ledger.read_bytes()).hexdigest() == self.binding['ledgerSha256'],
                'W10 session changed during preparation')

    def grants(self, view, cli, check):
        path = self.directory/'original-grants.json'
        if not os.path.lexists(path):
            require(view['registrations'] == [None]*4 and view['start'] is None, 'missing original setup authorization')
            initial = dict(view,seats=selected_fees(self.nodes,view,self.seats,self.rpc))
            check()
            direct_setup.install(self.network,selected=initial,plan_sha256=self.auth['serviceSha256'],
                                 candidate_index=self.index)
            grants = previews(self.network,self.native,initial,self.fixed,self.seats,cli)
            check()
            retained(path,canonical(dict(**self.binding,selected=initial,grants=grants)))
        record = pinned_document(path)
        require(all(record[k] == v for k,v in self.binding.items()), 'wrong original setup session')
        retained(path,canonical(record))
        # A previous grant may survive spent inputs, never changed terms.
        initial = record['selected']
        expected = direct_setup.records(self.network,self.native,self.fixed,
                                        self.plan['candidates'][self.index],initial)
        for name,value in expected:
            require(name.is_file(), 'missing initial fee or seat setup')
            retained(name,canonical(value))
        grants = record['grants']
        require(len(grants) == len(set(map(hash64,grants))) == 4, 'wrong original approvals')
        for i,row in enumerate(view['registrations']):
            if row:
                require(row['payer'] == self.seats[i]['payer'] and 0 < unsigned(row['paidSompi'])
                        <= self.seats[i]['join']['capSompi'], 'registration payer or actual fee changed')
                self.local_transaction(i,'register',row,grants[i])
        if view['start']:
            self.local_transaction(0,'start',view['start'],grants[0])
        return grants

    def local_transaction(self,i,kind,row,grant):
        path = self.network/f'node-{i+1}/keys/direct-{kind}-transaction.json'
        require(path.is_file(), 'unattributed direct transaction')
        retained(path,canonical(dict(transactionId=hash64(row['transactionId']),grant=grant)))
        if direct_setup.per_edge(self.native):
            saved = direct_setup.original(path.parent,self.native,i,kind,grant)
            selected_direct(self.nodes,self.rpc,row,saved)

    def step(self, cli):
        from . import direct_resident
        self.guard()
        peers, tip = common_tip(self.nodes,self.native,self.rpc)
        def check():
            self.guard()
            if common_tip(self.nodes,self.native,self.rpc) != (peers,tip):
                raise Pending('selected snapshot changed')
        if self.last == (peers,tip):
            return False
        if self.native.get('splitGenesis'):
            # No ROLE command before the actual selected activation cut.
            block = self.rpc(self.nodes[0],'getBlock',dict(hash=tip,includeTransactions=False))['block']
            require(block['header']['hash']==tip, 'different W14 selected header')
            if unsigned(block['header']['daaScore']) < unsigned(self.native['tb1Generation']['rules']['activation_daa']):
                return False
        rows, view = snapshot(cli,self.native,tip)
        check()
        decision = direct_setup.action(self.native,view)
        version = self.native.get('tb1CarriageVersion')
        enrolling = (decision.get('reason') == 'stable-registrations' and version in PAID_VERSIONS
                     or decision['kind'] == 'start' and version == RESERVED_VERSION)
        if enrolling and view['daa'] >= self.fixed['openDaa']:
            require(view['daa'] < self.fixed['startUntilDaa'], 'expired W10 start window')
            self.grants(view,cli,check)
            check()
            # A fast Blue/DAA cut cannot move a missing paid enrollment
            # to the other side of Start. Reuse the resident journals.
            from . import direct_operators
            resident = pinned_document(self.network/'direct-resident-plan.json',self.auth['residentSha256'])
            require(resident['servicePlanSha256'] == self.auth['serviceSha256']
                    and resident['candidateIndex'] == self.index and 'publication' in resident,
                    'missing signed enrollment plan')
            accepted = direct_operators.advance(self.network,self.native,resident,self.plan,view,cli,check,
                                                before_start=version==RESERVED_VERSION)
            check()
            if not accepted or decision['kind']=='wait':
                self.last = peers,tip
                return False
        elif decision['kind'] == 'wait' or view['daa'] < self.fixed['openDaa']:
            if direct_setup.per_edge(self.native) and any(view['registrations']):
                self.grants(view,cli,check)
                check()
            require(view['daa'] < self.fixed['startUntilDaa'], 'expired W10 start window')
            self.last = peers,tip
            return False
        if direct_setup.per_edge(self.native) and decision['kind'] in ('register','start'):
            kind = decision['kind']
            def observe():
                return initial_position(cli,self.native,rows,view,self.fixed,self.seats,kind)
            quote, readings = observe()
            check()
            view = dict(view,initialPosition=quote)
            # Import epochs and virtual generations are local. Preserve them
            # per peer and recheck each against its own pre-signing read.
            def confirm():
                check()
                if canonical(observe()[1]) != canonical(readings):
                    raise Pending('W12 position changed before signing or relay')
                check()
            digest = sha256(canonical(readings)).hexdigest()
            path = self.directory/f'position-{tip}-{digest}.json'
            retained(path,canonical(dict(**self.binding,action=kind,
                     observations=dict(zip(peers,readings,strict=True)))))
        else:
            confirm = None
        grants = self.grants(view,cli,check)
        check()
        result = direct_setup.drive(self.network,self.native,self.fixed,view,grants,cli,check,
                                    queued=lambda saved:pending_direct(self.nodes,self.rpc,saved),
                                    confirm=confirm)
        if result['kind'] == 'resident':
            records = [receipt(row) for row in rows]
            same(records)
            check()
            path = self.directory/f'selected-{tip}.json'
            if not path.exists():
                retained(path,canonical(dict(**self.binding,observations=dict(zip(peers,rows,strict=True)))))
            retained(self.directory/'start.json',canonical(dict(**self.binding,
                peerIds=dict(zip(self.plan['peers'],peers,strict=True)),
                peers=dict(zip(self.plan['peers'],records,strict=True)))))
            require(view['daa'] < self.fixed['serviceUntilDaa'], 'first service already expired')
            options = dict(observers=rows) if version == RESERVED_VERSION else {}
            if self.native.get('splitGenesis') is True:
                options['opening'] = self.obs.clock.operation['marketOpening']['listing']
            result = direct_resident.drive(self.network,self.native,view,self.auth['residentSha256'],cli,check,**options)
            check()
            require(result['kind'] in ('await-lease','await-operators','await-ready','resident-ready'), 'unexpected resident preparation status')
            if result['kind'] == 'resident-ready':
                retained(self.directory/'resident.json',canonical(dict(**self.binding,resident=result)))
                return True
        self.last = peers,tip
        return False

    def begin_market(self, pin, workers, healthy):
        from testnet12_tb1_edge_model_gate import first_listing
        """Only W14 enters operation before automatic registration."""
        from contextlib import ExitStack, closing
        from misaka_wrpc_json import WsRpc
        from devnet_shared_trace import read_local
        from palw_fleet_pin import identity, selected
        from paid_autonomous_four import confirm_decisions
        from paid_model_admission_fleet import TipMoved
        from tb1_paid_limits import verify_quotes
        self.healthy = healthy
        obs = self.obs
        model = hash64(first_listing(self.native)['model'])
        ports = [n['ports']['json'] for n in self.nodes]
        require(self.fixed.get('splitGenesis') is True and model in pin['modelDecisions']
                and len(set(ports)) == 8 and obs.clock.sealed, 'unbound W14 market')
        while True:
            self.guard()
            try:
                peers, tip = common_tip(self.nodes,self.native,self.rpc)
                require(sorted(peers) == obs.live_peers, 'changed W14 observer fleet')
                def read(port):
                    return read_local(port,pin,model,None,listing_only=True)
                with ThreadPoolExecutor(max_workers=8) as pool:
                    records = list(pool.map(read,ports))
                opening = market_opening(records, peers, pin, model, tip)
                with ExitStack() as stack:
                    readers = [stack.enter_context(closing(WsRpc(port=p,timeout=10))) for p in ports]
                    halves = [confirm_decisions(readers[i:i+4],tip,pin) for i in (0,4)]
                    point = halves[0]['point']
                    require(point == halves[1]['point'] and halves[0]['models'] == halves[1]['models']
                            and all(point[k]==opening[k] for k in ('block','daa','virtualDaa')),
                            'market and model admissions disagree')
                    opening['blue'] = unsigned(point['blue'])
                    if obs.clock.long:
                        verify_quotes(obs.plan,workers,obs.clock.until,obs.clock.resumed,point)
                    if ([identity(r) for r in readers] != opening['observers']
                            or common_tip(self.nodes,self.native,self.rpc) != (peers,tip)):
                        raise Pending('opening moved during authorization')
                    if obs.clock.resumed:
                        # The original market clock never follows the new tip.
                        original = obs.clock.operation['marketOpening']
                        require(original['listing']['model']==model
                                and original['listing']['openedMs']==opening['listing']['openedMs']
                                and original['listing']['elapsedMs']<=opening['listing']['elapsedMs']
                                and sorted(r['peer'] for r in original['observers'])==obs.live_peers
                                and all(all(header[k]==original[k] for k in ('daa','blue'))
                                        for header in (selected(r,original['block']) for r in readers)),
                                'lost W14 market opening')
                        opening = original
                self.guard()
                obs.begin_market(opening)
                return
            except (Pending, TipMoved):
                time.sleep(.5)

    def prepare(self, healthy):
        self.healthy = healthy
        deadline = self.obs.prepare_until
        if self.native.get('splitGenesis') is True:
            require(self.obs.clock.operation and self.obs.clock.operation.get('marketOpening'),
                    'W14 setup requires a selected market')
            deadline = self.obs.clock.until
        cli = LocalCli(self.nodes,self.command,self.rpc,self.guard,deadline,
                       per_edge=direct_setup.per_edge(self.native))
        while True:
            try:
                if self.step(cli):
                    return
            except Pending:
                pass
            self.guard()
            time.sleep(.5)

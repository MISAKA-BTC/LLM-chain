"""Exclusive private BASE turn between a paid Final and its MOE3 award.

Only the native producer can claim the offer (private_source::reserve_floor_finish).
This controller never submits a block or edits the native heartbeat journal.
"""
from hashlib import blake2b, sha256, sha3_512
from pathlib import Path
import os
import time

from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_trial_progress import canonical, decode, document, issue_once, linked_permit, private_directory, read, sync_directory
from testnet12_tb1_trial_fleet import _selected_body
from testnet12_tb1_retention import log_position, observation
import testnet12_tb1_award_accounting as accounting
import testnet12_tb1_service_payments as services



def check_paid_scope(profile, root, genesis, commit):
    expected = dict(DB=str(root), native=commit, genesis=genesis,
                    limits=[3000,7200,45,5554025], jobs=2, maxRequests=3)
    require(isinstance(profile,dict) and canonical({k:profile.get(k) for k in expected})==canonical(expected)
            and 'genesis' in profile, 'different verification ledger or paid scope')


def verification_binding(path, root, genesis, commit):
    """Bind the complete plan to this private run. Observations may be appended separately."""
    from devnet_verification import audit
    require(isinstance(path,Path), 'missing verification ledger')
    data = document(path)
    report = audit(path,ready=True)
    profile = decode(data['profile'])
    require(report['session']==data['session'] and report['count']==46 and canonical(data)==canonical(document(path))
            and digest64(genesis), 'different verification ledger or paid scope')
    check_paid_scope(profile,root,genesis,commit)
    plans = [[row[k] for k in ('id','criterion','plan')] for row in data['cases']]
    pin = sha256(canonical([data['schema'],data['session'],profile,plans])).hexdigest()
    return dict(path=str(path),session=data['session'],planSha256=pin)


def idle(permit, journal):
    path = permit.with_suffix('.submitted-child')
    require(not os.path.lexists(permit) and not os.path.lexists(path.with_suffix('.submitted-child.tmp'))
            and read(path, private=True).hex() == journal
            and not os.path.lexists(path.with_suffix('.submitted-child.tmp')), 'heartbeat active or changed submission')


def allowance_key(genesis, ref):
    return blake2b(b'MISAKA/producer/source-allowance/v1'+bytes.fromhex(genesis)+ref[-64:]).hexdigest()


def installed(job, parent):
    """A CLI install follows two separate durable reservations. Neither alone suffices."""
    auth = job.award
    genesis = job.session.genesis
    ref = job.job_ref
    require(digest64(genesis) and digest64(parent) and type(ref) is bytes and len(ref) == 232
            and auth['session_max_requests'] == auth['max_requests'] == 3, 'wrong source authority')
    root = Path(auth['directory'])
    private_directory(root)
    load = job.session.pins.read
    def packet(name):
        raw = load(root/name, 4096, optional=True)
        return None if raw is None else decode(raw)
    request = packet(parent+'.json')
    if request is None:
        return None
    wire = bytes.fromhex(genesis) + b'MOE2REF1' + ref
    tag = request['extraData'][:8]
    require(tag in ('MOE3SRC1','MOE3SRC2') and request == dict(parent=parent, extraData=tag+wire.hex()),
            'different source request, parent or contract')
    key = allowance_key(genesis,ref)
    indices = {}
    for kind, suffix in [('session',genesis),('source',key)]:
        rows = [packet(f'.{kind}-{suffix}-{i}.json') for i in range(3)]
        require(rows.count(request) == 1 and all(row is not None for row in rows[:rows.index(request)]),
                'missing, gapped or duplicate source grant')
        indices[kind] = rows.index(request)
    return dict(request=request, grants=indices)


def source_body(body, point, before, publication):
    h, meta, txs = body['header'], body['verboseData'], body['transactions']
    parent = before['sink']
    require(publication['request']['parent'] == parent == meta['selectedParentHash'] == point['parent']
            and [parent] == point['parents'] == h['parentsByLevel'][0]
            and point['sink'] == h['hash'] != parent and point['algo'] == h['powAlgoId'] in (6,9)
            and point['daa'] == before['virtual'] == h['daaScore'] and point['blue'] == before['blue']+1
            and point['transactions'] == len(txs) == 1 and not txs[0]['inputs'], 'not the direct native work child')
    payload = bytes.fromhex(txs[0]['payload'])
    subsidy = int.from_bytes(payload[8:16],'little')
    require(int.from_bytes(payload[:8],'little') == point['blue'] and subsidy > 0
            and payload[16:88] == b'\x00\x00\x45'+dedicated_script(publication),
            'wrong dedicated source script or zero subsidy')
    return subsidy


def _identity(path, identity):
    require(os.path.samestat(identity, path.lstat()), 'private turn replaced')


def _turn(gate, parent, poll):
    """Publish the completion offer first. Close the start gate before revoking it."""
    offer = gate.with_suffix('.'+parent+'.offer')
    finish = gate.with_suffix('.'+parent+'.finishing')
    require(not any(os.path.lexists(p) for p in (gate,offer,finish)), 'unresolved private turn')
    issue_once(offer, dict(parent=parent))
    identity = offer.lstat()
    # The native worker accepts only exactly 128 ASCII bytes.
    try:
        with linked_permit(gate, parent.encode('ascii')):
            poll(finish)
    finally:
        _identity(offer,identity)
        offer.unlink()
        sync_directory(gate.parent)
    # The producer and the unlink above race on one directory entry. If
    # the link won we must settle that child, even after a local timeout.
    if not os.path.lexists(finish):
        return False
    _identity(finish,identity)
    require(document(finish)==dict(parent=parent),'invalid completion claim')
    return True


def trace_draw(lines, parent, ref, contract, selected):
    """The native draw and the later selected block must describe the same work."""
    from paid_session_rewards import trace_source_requests
    name = {'MOE3SRC1':'Legacy','MOE3SRC2':'Expiry'}[contract]
    installed = [(parent,ref[:64].hex(),ref[-64:].hex(),name)]
    marker = '[palw-producer] award_source'
    require(all(line.count(marker)==1 and marker+' ' in line for line in lines if marker in line),
            'ambiguous producer line')
    trace = trace_source_requests([],lines,installed)
    events = trace['requests'][0]['events']
    require(not trace['malformedProducerRows'] and not trace['unmatchedProducerRows'],
            'malformed or foreign draw observation')
    # A superseded template can be discarded even after a draw won,
    # before submission. No previous submission can be attributed to this turn.
    previous = None
    for event in events[:-5]:
        phase = event['phase']
        require(phase=='read' or previous=='read' and phase in ('funding_checked','zero_issuance')
                or previous=='funding_checked' and phase in ('class_lost','network_check_error','network_lost','draw_won'),
                'unexpected phase before winning source draw')
        previous = phase
    require([e['phase'] for e in events[-5:]] ==
            ['read','funding_checked','draw_won','submitting','submitted']
            and len({(e.get('template'),e['bucket']) for e in events[-3:]})==1
            and all(e['block']==selected for e in events[-2:]), 'missing or ambiguous native draw and submission')
    return events


def trace_interval(path, identity, offset, length, parent, ref, contract, selected):
    """Replay a bounded, fixed interval. Later appends belong to other turns."""
    require(uint(offset) and uint(length) and 0 < length <= 16 << 20, 'invalid producer log interval')
    def matches(st):
        return [st.st_dev,st.st_ino]==identity and offset+length<=st.st_size
    require(matches(log_position(path)), 'producer log replaced or truncated')
    with os.fdopen(os.open(path,os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK),'rb') as f:
        require(matches(os.fstat(f.fileno())), 'producer log changed on open')
        f.seek(offset)
        raw = f.read(length)
    require(len(raw)==length and matches(log_position(path)), 'missing or changed producer log')
    events = trace_draw(raw.decode().splitlines(),parent,ref,contract,selected)
    return dict(offset=offset,length=length,sha256=sha256(raw).hexdigest(),events=events)


def match_draw_header(trace, body):
    # PALW_TICKET_NONCE_BUCKET_LOG2 = 22 for the current attempt lane.
    nonce = body['header']['nonce']
    require(uint(nonce) and nonce >> 22 == trace['events'][-1]['bucket'],
            'submitted draw differs from selected source nonce bucket')


def read_trace(path, start, parent, ref, contract, selected):
    length = log_position(path).st_size-start.st_size
    return trace_interval(path,[start.st_dev,start.st_ino],start.st_size,length,parent,ref,contract,selected)


def wait_for_draw(finish, request, check, end, *, initial, status):
    """The CLI can recheck the same parent after 5s. Keep empty parent probes short."""
    from testnet12_tb1_edge_worker.scope import FIRST_TURNS
    # The isolated first Job has no second worker window to service. Keep
    # the same installed parent and native lottery, bounded by the live guard.
    start=time.monotonic()
    until=min(end,start+(180 if FIRST_TURNS else 15))
    idle_end=min(until,start+(6 if initial else .25))
    sampled=False
    while not os.path.lexists(finish):
        check()
        now=time.monotonic()
        if now>=until:
            break
        if not os.path.lexists(request):
            if now>=idle_end:
                break
            if not sampled and now>=start+.2:
                sampled=True
                # A known BASE hold outlasting this entire offer won't be
                # advanced by the private clock. No request is eligible yet.
                remaining=status().get('cadenceRemainingMs')
                if remaining is not None and remaining>=(until-now)*1000 and not os.path.lexists(request):
                    break
        time.sleep(min(.1,until-now))
    return int((time.monotonic()-start)*1000)


class SourceStep:
    """One in-memory handoff. A prior session's file cannot restart it."""
    def __init__(self, directory, permit, fleet, before, jobs):
        self.directory, self.permit, self.fleet = directory, permit, fleet
        self.before = dict(before)
        parent = before['sink']
        require(digest64(parent) and digest64(before['parent']) and before['algo']==8
                and before['transactions']==1 and len(fleet.ids)==len(set(fleet.ids))==8
                and list(fleet.epochs)==[0]*8, 'expected quiet heartbeat on eight stable peers')
        self.journal = before['parent']+parent
        self.gate = permit.parent/'floor-parent'
        self.log = permit.parent.parent/'runtime/node-1.log'
        self.record = directory/f'source-turn-{parent}.json'
        self.jobs = jobs
        for job in jobs.values():
            require(job.session.genesis==fleet.after['genesis'] and job.award['expected_producer_peer']==fleet.ids[0]
                    and Path(job.award['directory']) == permit.parent.parent/'claim-worker-launch/producer-requests'
                    and job.done.get('Final') and job.award_block is None, 'foreign or completed source worker')

    def run(self, guard, end, *, initial=True):
        before, fleet = self.before, self.fleet
        parent = before['sink']
        def check():
            guard()
            idle(self.permit,self.journal)
            require(time.monotonic()<end,'expired private turn')
        check()
        require(fleet.fleet(synced=True)==before,'changed source parent')
        start = log_position(self.log)
        opening = dict(before=before,journal=self.journal,peers=list(fleet.ids),genesis=fleet.after['genesis'],
                       offset=start.st_size,logIdentity=[start.st_dev,start.st_ino])
        issue_once(self.record,opening)
        from testnet12_tb1_producer_snapshot import status_row
        directory = Path(next(iter(self.jobs.values())).award['directory'])
        request = directory/(parent+'.json')
        self.wait_ms=0
        def status():
            return status_row(fleet.peers[0],fleet.after,fleet.ids[0])
        def poll(finish):
            self.wait_ms=wait_for_draw(finish,request,check,end,initial=initial,status=status)
        won = _turn(self.gate,parent,poll)
        check()
        tip = fleet.fleet(synced=True)
        if not won:
            require(tip==before,'selected work without native completion claim')
            state = status()
            storage = observation(self.log, start)
            require(fleet.fleet(synced=True)==before,'changed after private turn')
            check()
            # Neither an elapsed poll nor a published request implies a lost draw.
            issue_once(self.record.with_suffix('.closed'),dict(parent=parent,selected=False,producer=state,retention=storage,
                       requestPresent=request.is_file(),waitMs=self.wait_ms,publicationProbe=initial))
            return None
        while tip==before:
            check()
            time.sleep(.1)
            tip = fleet.fleet(synced=True)
        check()
        packet = document(request)
        matches = [(n,j) for n,j in self.jobs.items()
                   if packet['extraData'][8:] == j.session.genesis+b'MOE2REF1'.hex()+j.job_ref.hex()]
        require(len(matches)==1,'unbound winning source')
        self.generation, self.job = matches[0]
        proof = installed(self.job,parent)
        require(proof and proof['request']==packet,'changed publication')
        def inspect(peer):
            body = _selected_body(peer,tip)
            return source_body(body,tip,before,proof), body['transactions'][0]['verboseData']['hash'], body
        rows = fleet._all(inspect)
        require(len(rows)==8 and len({r[:2] for r in rows})==1 and fleet.fleet(synced=True)==tip,
                'different funding source or moved tip')
        check()
        trace = read_trace(self.log,start,parent,self.job.job_ref,packet['extraData'][:8],tip['sink'])
        match_draw_header(trace,rows[0][2])
        self.tip, self.publication, self.amount = dict(tip), proof, rows[0][0]
        self.accepted = self.record.with_suffix('.selected')
        result = dict(source=tip, waitMs=self.wait_ms, publicationProbe=initial, native=trace, publication=proof, subsidySompi=self.amount, coinbaseHash=rows[0][1],
                      sourceBody=rows[0][2], openingSha256=sha256(canonical(opening)).hexdigest(),
                      generation=self.generation, before=before, parentJournal=self.journal,
                      peers=list(fleet.ids), genesis=fleet.after['genesis'])
        issue_once(self.accepted,result)
        self.saved = canonical(result)
        self.used = False
        return tip

    def prior(self, fleet, directory, permit, before):
        require(not self.used and (fleet,directory,permit)==(self.fleet,self.directory,self.permit)
                and canonical(before)==canonical(self.tip)
                and not os.path.lexists(self.gate)
                and read(self.accepted,private=True)==self.saved
                and installed(self.job,self.before['sink'])==self.publication
                and list(fleet.epochs)==[0]*8 and fleet.fleet(synced=True)==before,
                'unconfirmed source-to-award handoff')
        idle(permit,self.journal)
        self.used = True
        return self.journal

    def reconcile(self, block, child, group):
        """Only the selected accepting child can establish funding and Ticket consumption."""
        from testnet12_tb1_trial_fleet import _ReceiptReads, carrier
        fleet = self.fleet
        claimed = self.job.job_ref[:64].hex()
        require(self.used and block['parent']==self.tip['sink'] and child['parent']==block['sink']
                and child['algo']==block['algo']==8 and self.job.award_block==block['sink']
                and group['includedBlock']==block['sink'] and len(group['included'])==3
                and read(self.accepted,private=True)==self.saved
                and installed(self.job,self.before['sink'])==self.publication
                and fleet.fleet(synced=True)==child, 'wrong award child or retained source')
        baseline = document(self.directory/f'pre-award-{claimed}.json')
        require(canonical(baseline) == canonical(self.job.pre_award)
                and baseline['claim'] == claimed and baseline['genesis'] == fleet.after['genesis']
                and baseline['observers'] == list(fleet.ids) and baseline['receiptPresent'] is False
                and baseline['fundingPresent'] is False, 'changed Final accounting baseline')
        def inspect(peer):
            body = _selected_body(peer,block)
            coinbase = body['transactions'][0]
            txid = coinbase['verboseData']['transactionId']
            batch = carrier.selected_group(_ReceiptReads(peer),self.tip['sink'],child['sink'],txid)
            require(batch == (block['sink'], child['sink'],body['verboseData']['transactionIds']),
                    'funding coinbase not accepted exactly once')
            reply = peer.call('getPalwFenceSchedule',dict(view='moe3-award',key=claimed))
            doc = decode(reply['viewJson'].encode())
            record = check_receipt(self.job,self.publication,self.tip,self.amount,block,child,coinbase,reply)
            return dict(record, accounting=accounting.observe(
                peer, child, doc, dedicated_script(self.publication), block['daa']))
        results = fleet._all(inspect)
        require(len(results)==8 and all(canonical(row)==canonical(results[0]) for row in results)
                and fleet.fleet(synced=True)==child, 'different or unstable award receipts')
        result = dict(results[0], beforeAward=baseline, observers=list(fleet.ids), accepted=group, sourceRecord=sha256(self.saved).hexdigest(),
                      settlementVerified=False)
        issue_once(self.directory/f'award-{claimed}.json',result)
        return result


def check_receipt(job, publication, source, subsidy, block, child, coinbase, reply):
    ref = job.job_ref
    claim, reservation = ref[:64].hex(), ref[-64:].hex()
    now = max(child['virtual'],child['daa']+1)
    require(reply['available'] is True and reply['found'] is True and uint(reply['nowDaa'])
            and reply['nowDaa']==now, 'award not visible at accepting cut')
    row = decode(reply['viewJson'].encode())
    require(row['kind']=='palwMoe3Award' and row['claim']==claim and row['selectedBlock']==child['sink']
            and digest64(row['root']) and row['receipt'] and row['fundingOutput'], 'missing selected award')
    receipt, funding = row['receipt'], row['fundingOutput']
    used = receipt['consumedExecSlot']
    bond = job.mine['producer_bond']
    require(receipt['miner'] == accounting.point_id(bond['transactionId'], bond['index'])
            and receipt['deadlineDaa'] == job.reg['quote']['deadline']
            and uint(block['daa']) and block['daa'] <= receipt['deadlineDaa'], 'different miner or original deadline')
    require(receipt['reservation']==reservation and receipt['source']==source['sink']
            and receipt['block']==block['sink'] and receipt['model']==job.geometry['class']
            and digest64(receipt['work']) and receipt['workConsumed'] is True and used
            and used['claim']==claim and used['reservation']==reservation
            and funding['attempt']==ref[64:96].hex() and funding['sourceDaa']==str(source['daa']),
            'different work, slot, claim or original attempt')
    check_funding(publication,subsidy,coinbase,receipt,funding)
    return dict(genesis=job.session.genesis,claim=claim,original=job.done['Original'],final=job.done['Final'],
                exec=job.done['EXEC'],g14=job.done['G14'],acceptingBlock=child['sink'],root=row['root'],receipt=receipt,fundingOutput=funding)


def check_funding(publication, subsidy, coinbase, receipt, funding):
    """Use the same output and amount checks during live observation and retained replay."""
    contract = publication['request']['extraData'][:8]
    policy = {'MOE3SRC1':'original-v1','MOE3SRC2':'market-expiry-burn-v2'}[contract]
    idx = funding['index']
    require(funding['sourcePolicy']==policy and funding['transactionId']==coinbase['verboseData']['transactionId']
            and uint(idx) and idx<len(coinbase['outputs']), 'wrong issued funding outpoint')
    out = coinbase['outputs'][idx]
    script = dedicated_script(publication)
    credit = int(receipt['coinbaseSompi'])
    require(str(credit)==receipt['coinbaseSompi'] and 0<credit<=subsidy
            and uint(out['value']) and out['value']>=credit and funding['outputSompi']==str(out['value'])
            and out['scriptPublicKey']=='0000'+script.hex(), 'different dedicated award amount or destination')


def dedicated_script(publication):
    extra = publication['request']['extraData']
    version = {'MOE3SRC1': b'1', 'MOE3SRC2': b'2'}[extra[:8]]
    return b'\x76\xc4\x40'+sha3_512(b'MISAKA/private/MOE3/PQ-source/v'+version+bytes.fromhex(extra[8:])).digest()+b'\x88\xa6'


def distinct_awards(rows):
    require(len(rows)==2 and rows[0]['genesis']==rows[1]['genesis'], 'missing Job or different session')
    for name in ('claim','original','exec','g14','final','acceptingBlock'):
        values=[row[name] for row in rows]
        require(all(digest64(k) for k in values) and len(set(values))==2, 'reused award '+name)
    for name in ('work','reservation','block','source'):
        values=[row['receipt'][name] for row in rows]
        require(all(digest64(k) for k in values) and len(set(values))==2, 'reused award '+name)
    require(len({row['fundingOutput']['attempt'] for row in rows})==2
            and len({(row['fundingOutput']['transactionId'],row['fundingOutput']['index']) for row in rows})==2,
            'two awards share an attempt or funding output')


def terminal_award(fleet, owner, pair, directory, point, i, generation, row):
    """Re-read the original natural source and the same award at a stable selected tip."""
    cut, job = pair.cuts[generation], pair.jobs[generation]
    step = cut.funded
    r = row['receipt']
    saved = document(directory/f"award-{row['claim']}.json")
    require(canonical(saved)==canonical(row) and job is step.job and job.job_ref==cut.job_ref==owner.refs[i]
            and row['claim']==job.job_ref[:64].hex() and row['genesis']==fleet.after['genesis']
            and job.done==owner.accepted[i] and row['final']==job.done['Final']
            and row['exec']==job.done['EXEC'] and row['original']==job.done['Original'] and row['g14']==job.done['G14']
            and row['observers']==list(fleet.ids) and owner.awards[i]==r['block']==job.award_block==cut.award_block
            and set(cut.award_edges)=={r['block']} and r['source']==step.tip['sink']
            and read(step.accepted,private=True)==step.saved
            and installed(job,step.before['sink'])==step.publication, 'different retained award')
    def reread(peer):
        for key in (row['final'],row['beforeAward']['selected'],r['source'],r['block'],row['acceptingBlock']):
            block = peer.call('getBlock',dict(hash=key,includeTransactions=False))['block']
            require(block['verboseData']['isChainBlock'] is True and block['header']['hash']==key,
                    'retained award left the selected branch')
            if key == row['beforeAward']['selected']:
                require(block['verboseData']['selectedParentHash'] == row['final'], 'different Final child')
        reply = peer.call('getPalwFenceSchedule',dict(view='moe3-award',key=row['claim']))
        value = decode(reply['viewJson'].encode())
        current = value['receipt']
        require(reply['available'] is True and reply['found'] is True
                and reply['nowDaa']==max(point['daa']+1,point['virtual'])
                and value['kind']=='palwMoe3Award' and value['selectedBlock']==point['sink']
                and value['claim']==row['claim'] and current and current['workConsumed'] is True
                and all(current[k]==r[k] for k in ('work','source','block','reservation','model','coinbaseSompi'))
                and current['consumedExecSlot']==r['consumedExecSlot']
                and value['fundingOutput']==row['fundingOutput'] and digest64(value['root']),
                'award not retained on the terminal branch')
        result = accounting.observe(peer, point, value, dedicated_script(step.publication),
                                    row['accounting']['awardDaa'], prior=row)
        result['servicePayments'] = services.payments(peer, point, row)
        result['serviceAge'] = services.coinbase_age(peer, point, row['genesis'], result['servicePayments'])
        return result
    readings = fleet._all(reread)
    require(len(readings)==8 and len(set(map(canonical, readings)))==1 and fleet.fleet(synced=True)==point,
            'different terminal award observations')
    return step.publication['grants']['session'], dict(claim=row['claim'], **readings[0])


def finish_pair(session, directory, point):
    """Cross-check two independently funded awards before the ordinary generation-7 audit."""
    pair, owner, fleet = session.pair, session.owner, session.f
    session.guard()
    require(fleet.source_turns is True and session.complete and session.first==5 and set(pair.awards)=={5,6}
            and owner.rounds.generation['generation']==7 and owner.rounds.point==point
            and pair.award_blocks==set(owner.awards.values()) and len(pair.award_blocks)==2
            and set(owner.awards)=={0,1} and 2<=owner.count<=3 and not owner.pending
            and owner.reserved==dict(worker=0,provider=0) and len(pair.settled)==10
            and pair.settled==owner.blocks and pair.settled.isdisjoint(pair.award_blocks)
            and fleet.fleet(synced=True)==point, 'missing or unreconciled paid stages')
    rows=[pair.awards[n] for n in (5,6)]
    distinct_awards(rows)
    grants=set()
    terminal=[]
    for i,row in enumerate(rows):
        grant, result = terminal_award(fleet,owner,pair,directory,point,i,5+i,row)
        grants.add(grant)
        terminal.append(result)
    require(len(grants)==2 and max(grants)<owner.count,'source publication reused')
    require(terminal[0]['root'] == terminal[1]['root'] and
            {v['outpoint'] for v in terminal[0]['outputs']}.isdisjoint(v['outpoint'] for v in terminal[1]['outputs']),
            'different terminal state or shared funding lineage')
    services.compare_services(terminal)
    require(terminal[0]['serviceAge']['policy'] == terminal[1]['serviceAge']['policy'],
            'changed service payment age policy')
    session.guard()
    issue_once(directory/'paired-awards.json',dict(selected=point,requests=owner.count,
               jobs=rows,fees=dict(owner.total),terminalAccounting=terminal,
               settlementVerified=False,publicReproduction=False))
    pair.terminal_accounting = terminal

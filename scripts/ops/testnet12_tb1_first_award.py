"""One fresh initial Job from accepted Final through its natural source and award."""
from copy import deepcopy
from hashlib import sha256
from pathlib import Path

from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_edge_worker.scope import AWARD, FIRST_TURNS, source_plan
from testnet12_tb1_trial_progress import canonical, decode, issue_once, read
from testnet12_tb1_trial_fleet import PAID_TAGS, TAGS, _transaction, carrier, verify_selected_body
from testnet12_tb1_trial_paid import AWARD as AWARD_TAGS, initial_job_reference
from testnet12_tb1_trial_rounds import accepted_batch
from testnet12_tb1_trial_source import allowance_key, check_funding, match_draw_header, source_body, terminal_award, trace_interval


def age_window(point, policy, current):
    """Even an immediate payment cannot precede the Final child's virtual clock."""
    deadline = current['roleDeadlineExclusiveDaa']
    lower = point['virtual'] + policy['withoutAnchorDaa']
    require(current['generation'] == 1 and uint(deadline) and uint(lower), 'invalid initial age horizon')
    return dict(policy=policy, earliestPossibleDaa=lower, roleDeadlineExclusiveDaa=deadline,
                excludedByRoleDeadline=lower >= deadline, paymentObserved=False, signingAuthorized=False)


def read_window(fleet, point, current):
    from testnet12_tb1_service_payments import coinbase_policy
    require(fleet.fleet(synced=True) == point, 'moved initial age cut')
    rows = fleet._all(lambda peer: coinbase_policy(peer, point, fleet.after['genesis']))
    require(len(rows) == 8 and len(set(map(canonical, rows))) == 1 and fleet.fleet(synced=True) == point
            and list(fleet.epochs) == [0]*8, 'different initial age policy')
    return age_window(point, rows[0], current)


def save_final(session, point):
    owner, pair = session.owner, session.pair
    require(FIRST_TURNS and owner.plan.get('observation') == AWARD and source_plan(owner.plan)
            and session.f.source_turns is True and not hasattr(session,'award_start')
            and not pair.awards and not owner.awards and not owner.pending
            and pair.first_final_receipt['acceptingBlock']==point['sink']
            and pair.jobs[1].pre_award['selected']==point['sink']
            and point['daa'] <= owner.plan['jobs'][0]['watchWindow']['latestPossibleFinalDaa']+1,
            'missing or repeated initial Final baseline')
    baseline = dict(selected=point, fees=owner.total, claim=pair.first_final_receipt['claim'],
                    acceptingBlock=point['sink'], peers=list(session.f.ids))
    baseline['serviceAgeWindow'] = read_window(session.f, point, owner.rounds.committee['currentGeneration'])
    session.guard()
    issue_once(owner.rounds.directory/'first-award-start.json',baseline)
    session.award_start = deepcopy((point, owner.total))
    session.award_start_pin = sha256(canonical(baseline)).hexdigest()


def check_turn(session, point, generation):
    owner, pair = session.owner, session.pair
    job = pair.jobs[1]
    final, _ = session.award_start
    require(FIRST_TURNS and generation==session.first==1 and session.initial_window
            and owner.plan['observation']==AWARD and source_plan(owner.plan)
            and session.f.source_turns is True and session.f is pair.f is owner.rounds.fleet
            and owner.rounds.point==point and not pair.failed and owner.observer.continuous
            and final['sink']==pair.first_final_receipt['acceptingBlock']
            and point['blue']>=final['blue'] and point['daa']>=final['daa']
            and job.done['Final']==final['parent'] and uint(owner.count) and owner.count<=3,
            'changed initial award scope or Final')
    require(sha256(read(owner.rounds.directory/'first-award-start.json',private=True)).hexdigest()
            == session.award_start_pin, 'changed initial award start')
    if not pair.awards and pair.source is None and not pair.pending:
        # A last installed request is eligible only on its original parent.
        require(point['virtual'] < job.reg['quote']['deadline']
                and (owner.count<3 or (Path(job.award['directory'])/(point['sink']+'.json')).is_file()),
                'no original source opportunity remains')


def finish(session, directory, point):
    owner, pair, fleet = session.owner, session.pair, session.f
    session.guard()
    check_turn(session,point,owner.rounds.generation['generation'])
    final, fees = session.award_start
    require(session.complete and set(pair.awards)=={1} and set(owner.awards)=={0}
            and pair.award_blocks=={owner.awards[0]}=={point['parent']}
            and pair.settled.isdisjoint(pair.award_blocks) and not pair.pending
            and pair.source is None and 1<=owner.count<=3 and fleet.fleet(synced=True)==point
            and owner.total['provider']==fees['provider'] and owner.total['worker']>fees['worker'],
            'missing initial award or fee reconciliation')
    row = pair.awards[1]
    claim = row['claim']
    require(row['beforeAward']['selected']==final['sink'] and row['acceptingBlock']==point['sink']
            and row['claim']==pair.first_final_receipt['claim'], 'different initial award cut')
    grant, terminal = terminal_award(fleet,owner,pair,directory,point,0,1,row)
    session.guard()
    require(uint(grant) and grant<owner.count and terminal['root']==row['root']
            and list(fleet.epochs)==[0]*8, 'changed initial funding grant or state')
    summary = dict(selected=point,grant=grant,fees=dict(owner.total),terminal=terminal,
                   baselineSha256=session.award_start_pin,
                   awardSha256=sha256(canonical(row)).hexdigest(),
                   settlementVerified=False,publicReproduction=False)
    issue_once(directory/'first-award.json',summary)
    return final, fees, dict(award=dict(selected=point['sink'],block=point['parent'],
                                      sha256=sha256(canonical(summary)).hexdigest()))


def audit(drive, proof, observation, *, read_raw):
    """Rebind pinned terminal files to the independently replayed first five receipts."""
    def load(name, pin=None):
        raw = read_raw(drive/name)
        require(pin is None or sha256(raw).hexdigest()==pin, 'changed first award evidence')
        return decode(raw)
    claim = proof['claim']
    require(digest64(claim), 'invalid award claim')
    key = observation['award']
    summary = load('first-award.json',key['sha256'])
    row = load(f'award-{claim}.json',summary['awardSha256'])
    base = load(f'pre-award-{claim}.json')
    terminal, tip = summary['terminal'], summary['selected']
    start = load('first-award-start.json',summary['baselineSha256'])
    require(start['claim']==claim and start['peers']==row['observers']
            and start['selected']['sink']==start['acceptingBlock']==proof['acceptingBlock']
            and start['selected']['blue']==proof['blue'] and start['selected']['daa']==proof['daa']
            and canonical(start['fees'])==canonical(observation['fees'])
            and start['fees']['provider']==summary['fees']['provider']
            and start['fees']['worker']<summary['fees']['worker'], 'different Final fee baseline')
    if 'serviceAgeWindow' in start or 'serviceDelivery' in observation:
        window = age_window(start['selected'], terminal['serviceAge']['policy'],
                            load(f"view-{proof['blue']}.json")['view']['currentGeneration'])
        require(canonical(window) == canonical(start.get('serviceAgeWindow')), 'changed initial age horizon')
    receipt = row['receipt']
    used = receipt['consumedExecSlot']
    require(terminal['claim']==row['claim']==base['claim']==used['claim']==claim
            and row['genesis']==base['genesis']==proof['genesis']
            and row['observers']==base['observers']==decode(read_raw(drive.parent/'active.json'))['peers']
            and len(set(row['observers']))==len(row['observers'])==8
            and canonical(row['beforeAward'])==canonical(base)
            and base['selected']==proof['acceptingBlock']==observation['selected']
            and base['receiptPresent'] is base['fundingPresent'] is False
            and row['final']==proof['accepted']['Final']['parent']
            and row['exec']==proof['accepted']['EXEC']['parent']
            and row['original']==proof['accepted']['Original']['parent']
            and row['g14']==proof['accepted']['G14']['parent'], 'different first award baseline')
    require(terminal['selected']==tip['sink']==key['selected']==row['acceptingBlock']
            and tip['parent']==key['block']==receipt['block']==row['accepted']['includedBlock']
            and receipt['workConsumed'] is True and digest64(receipt['work'])
            and used['reservation']==receipt['reservation']==proof['reservation']
            and canonical(terminal['receipt'])==canonical(receipt)
            and canonical(terminal['fundingOutput'])==canonical(row['fundingOutput'])
            and terminal['root']==row['root'] and digest64(row['root'])
            and summary['settlementVerified'] is terminal['settlementVerified'] is row['settlementVerified'] is False
            and summary['publicReproduction'] is False and uint(summary['grant']) and uint(observation['requests'])
            and summary['grant']<observation['requests']<=3,
            'different consumed Ticket, funding or acceptance')
    child = load(f"view-{tip['blue']}.json")['row']
    packet = load(f"body-{tip['blue']-1}.json")
    block = packet['selected']
    before = load(f"view-{tip['blue']-3}.json")['row']
    require(digest64(before['sink']), 'missing source parent')
    winner = load(f"source-turn-{before['sink']}.selected",row['sourceRecord'])
    source = winner['source']
    require(winner['before']==before and winner['genesis']==proof['genesis'] and winner['generation']==1
            and winner['peers']==row['observers'] and winner['publication']['grants']['session']==summary['grant']
            and before['blue']>=proof['blue'] and source['blue']==before['blue']+1==block['blue']-1==tip['blue']-2
            and source['parent']==before['sink'] and source['algo'] in (6,9)
            and block['parent']==receipt['source']==source['sink'] and child==tip
            and block['sink']==tip['parent'] and block['daa']==source['virtual'] and tip['daa']==block['virtual']
            and row['accepted']['matchingSyncedPeers']==8 and len(set(row['accepted']['included']))==3,
            'different selected funding chain')
    prior = start['selected']
    for blue in range(proof['blue']+1, before['blue']+1):
        parent = load(f'view-{blue}.json')['row']
        require(parent['parent']==prior['sink'] and parent['blue']==blue and parent['algo']==8
                and parent['daa']==prior['virtual'], 'different post-Final branch')
        prior = parent
    require(prior==before and source['daa']==before['virtual'], 'different winning parent')

    # The Final is independently replayed by first_receipt.review before
    # this audit. Bind its full 232-byte reference, not just Claim and slot.
    ref = final_reference(load(f"body-{proof['blue']-1}.json"),proof)
    require(row['fundingOutput']['attempt']==ref[64:96].hex(), 'award refers to another Final attempt')
    opening = load(f"source-turn-{before['sink']}.json",winner['openingSha256'])
    check_source(drive,read_raw,opening,winner,ref,summary['grant'],row)
    check_batch(packet,load(f"receipts-{block['blue']}.json"),row,tip,ref,winner)


def final_reference(final, proof):
    """Recover the selected slot and attempt from the independently verified Final."""
    require(final['selected']['sink']==proof['accepted']['Final']['parent'], 'different retained Final block')
    txs = verify_selected_body(final['block'],final['selected'])['transactions']
    payload, = (bytes.fromhex(tx['payload']) for tx in txs[1:] if tx['payload'].startswith(b'MOE2REF1'.hex()))
    ref = initial_job_reference(payload,proof['claim'],proof['accepted']['EXEC']['parent'])
    require(ref[-64:].hex()==proof['reservation'], 'different Final reservation')
    return ref


def check_source(drive, read_raw, opening, winner, ref, grant, row):
    """Only the first Job uses both allowance journals exclusively."""
    before, source = winner['before'], winner['source']
    parent, genesis = before['sink'], row['genesis']
    native, publication = winner['native'], winner['publication']
    require(opening['journal']==winner['parentJournal']==before['parent']+parent
            and opening['before']==before and opening['peers']==row['observers']
            and opening['genesis']==genesis and opening['offset']==native['offset']
            and canonical(publication['grants'])==canonical(dict(session=grant,source=grant)),
            'changed opening or source allowance')
    policy = row['fundingOutput']['sourcePolicy']
    tag = {'original-v1':'MOE3SRC1','market-expiry-burn-v2':'MOE3SRC2'}.get(policy)
    require(tag is not None and publication['request']['extraData'][:8]==tag, 'source contract differs')
    check_originals(drive,read_raw,genesis,parent,ref,grant,publication['request'])
    replay = trace_interval(drive.parent/'node-1.log',opening['logIdentity'],opening['offset'],
                            native['length'],parent,ref,tag,source['sink'])
    require(canonical(native)==canonical(replay), 'changed producer draw evidence')
    body = verify_selected_body(winner['sourceBody'],source)
    match_draw_header(replay,body)
    subsidy = source_body(body,source,before,publication)
    require(uint(winner['subsidySompi']) and subsidy==winner['subsidySompi']
            and winner['coinbaseHash']==body['transactions'][0]['verboseData']['hash']
            and row['fundingOutput']['sourceDaa']==str(source['daa']), 'different source subsidy or coinbase')


def check_originals(drive, read_raw, genesis, parent, ref, grant, request):
    require(digest64(genesis) and digest64(parent) and uint(grant) and grant<3
            and set(request)=={'parent','extraData'} and request['parent']==parent
            and request['extraData'][:8] in ('MOE3SRC1','MOE3SRC2')
            and request['extraData'][8:]==genesis+b'MOE2REF1'.hex()+ref.hex(), 'wrong publication scope')
    directory = drive.parent.parent/'claim-worker-launch/producer-requests'
    key = allowance_key(genesis,ref)
    files = [parent+'.json',f'.session-{genesis}-{grant}.json',f'.source-{key}-{grant}.json']
    originals = [read_raw(directory/name) for name in files]
    require(len(set(originals))==1 and len(originals[0])<=4096 and decode(originals[0])==request,
            'different source request or reservation original')


def check_batch(packet, receipts, row, tip, ref, winner):
    """Recompute all witnesses and the complete accepting root, including coinbase."""
    block = packet['selected']
    header = packet['block']['header']
    require(header['powAlgoId']==block['algo']==tip['algo']==8
            and header['parentsByLevel'][0]==block['parents']==[winner['source']['sink']]
            and tip['parents']==[block['sink']] and packet['block']['verboseData']['selectedParentHash']==block['parent'],
            'award is not a direct selected carrier')
    source = winner['sourceBody']
    require(packet['block']['header']['acceptedIdMerkleRoot']==carrier.chained(
        source['header']['acceptedIdMerkleRoot'],source['verboseData']['transactionIds']),
        'award does not accept the selected source coinbase')
    records = accepted_batch(packet,receipts,tip['sink'],tip['daa'],lambda tx: _transaction(tx,tags=TAGS|PAID_TAGS))
    paid = {tag:item for tag,item in records if tag in PAID_TAGS}
    require(sum(tag in PAID_TAGS for tag,_ in records)==len(paid)==3 and set(paid)==set(AWARD_TAGS)
            and paid['MOE3PAY1']['payload']==b'MOE3PAY1'.hex()
            and initial_job_reference(bytes.fromhex(paid['MOE2REF2']['payload']),row['claim'],row['exec'])==ref,
            'different accepted award group')
    ids = {item['txid'] for item in paid.values()}
    # The fleet can return receipt rows in query order. The paid cut
    # retains the same rows in block order, independent of that ordering.
    included = [k for k in receipts['included'] if k in ids]
    by_id = {item['transactionId']:item for item in receipts['transactions']}
    group = dict(receipts,included=included,notIncluded=[],transactions=[by_id[k] for k in included])
    require(canonical(group)==canonical(row['accepted']), 'award group differs from full acceptance')
    coin = packet['block']['transactions'][0]
    check_funding(winner['publication'],winner['subsidySompi'],coin,row['receipt'],row['fundingOutput'])

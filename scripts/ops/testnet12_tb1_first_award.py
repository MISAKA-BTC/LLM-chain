"""One fresh initial Job from accepted Final through its natural source and award."""
from copy import deepcopy
from hashlib import sha256
from pathlib import Path

from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_edge_worker.scope import AWARD, FIRST_TURNS, source_plan
from testnet12_tb1_trial_progress import canonical, decode, issue_once, read
from testnet12_tb1_trial_source import terminal_award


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
            and summary['publicReproduction'] is False and summary['grant']<observation['requests']<=3,
            'different consumed Ticket, funding or acceptance')
    child = load(f"view-{tip['blue']}.json")['row']
    block = load(f"body-{tip['blue']-1}.json")['selected']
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

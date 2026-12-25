"""Replay reconciled first-Job stages offline. No executable or spend capability."""
from hashlib import sha256
from testnet12_mad2_payments import canonical, retained
from testnet12_public_fence_preflight import require, digest64, uint
from testnet12_tb1_trial_progress import document
from .scope import SINGLE, ONE

STAGES = ('EXEC','Original','PANEL','G14','Final')


def verify(row, receipt, *, genesis, plan_sha, selected):
    """selected maps inclusion to its direct accepting child on the rechecked branch."""
    steps = row['steps']
    require(row['version'] == SINGLE and digest64(genesis) and genesis == row['genesis']
            and row['planSha256'] == plan_sha and len(bytes.fromhex(plan_sha)) == 32
            and digest64(row['assignment']) and 1 <= len(steps) <= len(STAGES)
            and [s['stage'] for s in steps] == list(STAGES[:len(steps)])
            and (row['claim'] is None if len(steps)==1 else digest64(row['claim'])),
            'wrong checkpoint identity or stage order')
    seen, blocks = set(), set()
    previous = None
    for step in steps:
        block, child = step['included'], step['child']
        blue, daa = step['blue'], step['daa']
        require(digest64(block) and digest64(child) and block != child and block not in blocks
                and selected[block] == child and uint(blue) and uint(daa)
                and (previous is None or (blue > previous[0] and daa >= previous[1])),
                'stale, forked or repeated checkpoint')
        previous = blue, daa
        blocks.add(block)
        evidence = receipt(blue)
        require(sha256(canonical(evidence)).hexdigest() == step['receiptSha256']
                and evidence['includedBlock'] == block and evidence['matchingSyncedPeers'] == 8
                and evidence['resendAuthorized'] is False, 'receipt changed')
        tx = {t['transactionId']:t for t in evidence['transactions']}
        require(len(tx)==len(evidence['transactions']) and step['members']
                and set(step['members']) <= set(evidence['included']) and seen.isdisjoint(step['members']),
                'incomplete or reused receipt')
        for key, signed in step['members'].items():
            item = tx[key]
            accepted = item['receipt']
            require(item['state']=='Accepted' and item['signedHash']==signed==accepted['signedHash']
                    and accepted['transactionId']==key and accepted['sources']==[block]
                    and accepted['parent']==block and accepted['acceptingBlock']==child
                    and accepted['acceptingDaa']==daa, 'wrong accepting child')
            seen.add(key)
    return dict(observed=steps[-1]['stage'], claim=row['claim'], signingAuthorized=False,
                resendAuthorized=False, publicFinalVerified=False)


def replay(path, expected_sha, *, genesis, plan_sha, selected):
    row = document(path)
    require(sha256(canonical(row)).hexdigest() == expected_sha, 'untrusted checkpoint')
    return verify(row, lambda blue: document(path.parent/f'receipts-{blue}.json'),
                  genesis=genesis, plan_sha=plan_sha, selected=selected)


def capture(directory, session, block, child, receipt):
    pair = session.pair
    if pair is None or block['sink'] not in pair.settled:
        return
    owner = session.owner
    cut = pair.cuts[1]
    stage, members, _, _ = cut.edges[block['sink']]
    prior = getattr(session, '_observed_steps', ())
    require(session.shape == ONE and not pair.failed and len(prior)<len(STAGES)
            and stage == STAGES[len(prior)] and owner.accepted[0][stage] == block['sink']
            and child['parent']==block['sink'] and child['blue']>block['blue'], 'out-of-order checkpoint')
    step = dict(stage=stage, included=block['sink'], child=child['sink'], blue=block['blue'],
                daa=child['daa'], receiptSha256=sha256(canonical(receipt)).hexdigest(),
                members={k:v['signedHash'] for k,v in members.items()})
    steps = (*prior, step)
    row = dict(version=SINGLE, genesis=owner.candidate['genesis'],
               planSha256=owner.candidate['approvedPlanSha256'], assignment=cut.assignment,
               claim=cut.job_ref[:64].hex() if cut.job_ref else None, steps=steps)
    verify(row, lambda b: document(directory/f'receipts-{b}.json'), genesis=pair.f.after['genesis'],
           plan_sha=owner.candidate['approvedPlanSha256'], selected={s['included']:s['child'] for s in steps})
    raw = canonical(row)
    retained(directory/f'first-job-{stage}.json', raw)
    session._observed_steps = steps
    session.checkpoint_sha = sha256(raw).hexdigest()


def finish(rt, session, point, view):
    """Terminal callback for the one-Job parent, inside the original runtime guard."""
    session.guard()
    owner, pair = rt.owner, session.pair
    owner.observer.guard()
    require(session.shape == ONE and session.owner is owner and rt.ready and owner.bound
            and session.complete and not pair.failed and session.first == 1
            and session.f is owner.rounds.fleet is pair.f and session.started == rt.started
            and session.f.fleet(synced=True) == point == owner.rounds.point
            and owner.rounds.committee == view and view['currentGeneration']['generation']==1
            and view['selectedTip']==point['sink'] and list(session.f.ids)==rt.peers
            and list(session.f.epochs)==[0]*8 and not owner.pending
            and owner.reserved=={'worker':0,'provider':0} and pair.settled==owner.blocks
            and set(pair.cuts)==set(pair.jobs)=={1}, 'unreconciled first Final')
    job, cut, proof = pair.jobs[1], pair.cuts[1], pair.first_final_receipt
    require(job is owner.observer.jobs[0] and job.started==rt.started and job.generation==1
            and job.pending is None and not job.reviewed and job.done==owner.accepted[0]==proof['stages']
            and set(job.done)==set(STAGES) and set(job.done.values())==set(cut.edges)==pair.settled
            and len(session._observed_steps)==len(pair.settled)==5
            and proof['acceptingBlock']==session._observed_steps[-1]['child']
            and job.job_ref==cut.job_ref==owner.refs[0] and len(job.job_ref)==232
            and proof['claim']==job.job_ref[:64].hex() and proof['assignment']==cut.assignment
            and proof['matchingSyncedPeers']==8 and proof['publicFinalVerified'] is False,
            'different Job or incomplete Final evidence')
    session.guard()
    return dict(selected=point['sink'], blue=point['blue'], daa=point['daa'], firstReceipt=proof,
                requests=owner.count, fees=dict(owner.total), checkpointSha256=session.checkpoint_sha)

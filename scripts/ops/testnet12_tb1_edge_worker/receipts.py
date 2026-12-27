"""Replay reconciled first-Job stages offline. No executable or spend capability."""
from collections import Counter
from hashlib import sha256
from testnet12_mad2_payments import canonical, retained
from testnet12_public_fence_preflight import require, digest64, uint
from testnet12_tb1_trial_progress import document
from testnet12_tb1_trial_rounds import accepted_batch
from testnet12_tb1_trial_paid import initial_job_reference
from testnet12_selected_carrier import raw
from testnet12_tb1_trial_fleet import TAGS, PAID_TAGS, _transaction
from .paid_observer import GROUPS
from .scope import SINGLE, ONE

STAGES = ('EXEC','Original','PANEL','G14','Final')


def verify(row, receipt, *, body, genesis, plan_sha, selected):
    """selected maps inclusion to its direct accepting child on the rechecked branch."""
    steps = row['steps']
    require(row['version'] == SINGLE and digest64(genesis) and genesis == row['genesis']
            and row['planSha256'] == plan_sha and len(bytes.fromhex(plan_sha)) == 32
            and digest64(row['assignment']) and 1 <= len(steps) <= len(STAGES)
            and [s['stage'] for s in steps] == list(STAGES[:len(steps)])
            and (row['claim'] is None if len(steps)==1 else digest64(row['claim'])),
            'wrong checkpoint identity or stage order')
    seen, blocks, children = set(), set(), set()
    previous = job_ref = None
    for step in steps:
        block, child = step['included'], step['child']
        blue, daa = step['blue'], step['daa']
        require(digest64(block) and digest64(child) and block != child and block not in blocks
                and child not in blocks and child not in children and selected.get(block) == child and uint(blue) and uint(daa)
                and (previous is None or (blue > previous[0] and daa >= previous[1])),
                'stale, forked or repeated checkpoint')
        previous = blue, daa
        blocks.add(block)
        children.add(child)
        evidence = receipt(blue)
        require(sha256(canonical(evidence)).hexdigest() == step['receiptSha256']
                and evidence['includedBlock'] == block and evidence['matchingSyncedPeers'] == 8
                and evidence['resendAuthorized'] is False, 'receipt changed')
        packet = body(blue)
        point = packet['selected']
        require(point['blue'] == blue and point['sink'] == block and point['virtual'] == daa,
                'wrong inclusion point or accepting clock')
        records = accepted_batch(packet, evidence, child, daa,
                                 lambda tx: _transaction(tx, tags=TAGS | PAID_TAGS))
        # A block can carry unrelated ROLE work. Only count the exact paid
        # group, but authenticate the entire receipt batch including coinbase.
        paid = [(tag, record['txid']) for tag, record in records if tag in PAID_TAGS]
        members = {txid for _, txid in paid}
        require(Counter(tag for tag, _ in paid) == Counter(GROUPS[step['stage']])
                and members == step['members'].keys() and seen.isdisjoint(members)
                and all(t['signedHash'] == step['members'][t['transactionId']]
                        for t in evidence['transactions'] if t['transactionId'] in members),
                'incomplete or reused receipt')
        for tag, record in records:
            if tag in ('MOE2REF1', 'MOE2REF2'):
                ref = initial_job_reference(raw(record['payload']), row['claim'], steps[0]['included'])
                if tag == 'MOE2REF2':
                    job_ref = ref
                require(job_ref == ref, 'changed 232-byte job reference')
        seen.update(members)
    return dict(observed=steps[-1]['stage'], claim=row['claim'], signingAuthorized=False,
                resendAuthorized=False, publicFinalVerified=False)


def replay(path, expected_sha, *, genesis, plan_sha, selected):
    row = document(path)
    require(sha256(canonical(row)).hexdigest() == expected_sha, 'untrusted checkpoint')
    return verify(row, lambda blue: document(path.parent/f'receipts-{blue}.json'),
                  body=lambda blue: document(path.parent/f'body-{blue}.json'),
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
           body=lambda b: document(directory/f'body-{b}.json'),
           plan_sha=owner.candidate['approvedPlanSha256'], selected={s['included']:s['child'] for s in steps})
    from testnet12_tb1_first_court import STAGES as court_stages, capture as court_capture
    if stage in court_stages:
        session.guard()
        session.court_pins = court_capture(directory, pair.f, stage, row['claim'], child,
                                           getattr(session, 'court_pins', {}))
        session.guard()
    from .scope import FIRST_TURNS
    if stage == 'Final' and FIRST_TURNS:
        from testnet12_tb1_first_award import save_final
        save_final(session, child)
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
    from .scope import FIRST_TURNS
    final, fees, extra = point, dict(owner.total), {}
    if FIRST_TURNS:
        from testnet12_tb1_first_award import finish
        final, fees, extra = finish(session, owner.rounds.directory, point)
    return dict(selected=final['sink'], blue=final['blue'], daa=final['daa'], firstReceipt=proof,
                requests=owner.count, fees=fees, checkpointSha256=session.checkpoint_sha,
                courtPins=dict(session.court_pins), **extra)

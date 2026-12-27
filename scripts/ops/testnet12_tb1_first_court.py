"""A05. Read the three selected FOW1 edges before another private clock step."""
from hashlib import sha256
from testnet12_public_fence_preflight import require, digest64
from testnet12_tb1_claim_fleet import observe_winner, check_winner, post_final_notice, same
from testnet12_tb1_trial_progress import canonical, issue_once, decode, read as read_file

STAGES = ('Original', 'G14', 'Final')


def _file(drive, stage):
    require(stage in STAGES, 'unexpected first Court stage')
    return drive / f'first-court-{stage}.json'


def capture(directory, fleet, stage, claim, child, pins):
    """Called synchronously after the paid parent and accepting child have been verified."""
    peers = list(fleet.ids)
    require(stage in STAGES and list(pins) == list(STAGES[:STAGES.index(stage)])
            and len(set(peers)) == len(peers) == len(fleet.peers) == 8
            and len({id(peer) for peer in fleet.peers}) == 8
            and same(list(fleet.epochs), [0]*8) and digest64(claim), 'wrong first Court order or fleet')
    fleet.check()
    def read(i):
        return observe_winner(fleet.peers[i], fleet.after, peers, i, claim)
    rows = fleet._read_all(read, range(8))
    fleet.check()
    require(list(fleet.ids) == peers and len(rows) == 8
            and all(same(row[0], [0, True, child, True]) and same(row, rows[0]) for row in rows),
            'inconsistent first Court observations')
    record = dict(genesis=fleet.after['genesis'], peers=peers, claim=claim, stage=stage, rows=rows)
    issue_once(_file(directory, stage), record)
    return dict(pins, **{stage: sha256(canonical(record)).hexdigest()})


def _private(path):
    return read_file(path, private=True)


def audit(root, proof, steps, pins, *, read_raw=_private):
    """Use the independently verified receipt chain, not the child's self-reported stage."""
    drive = root/'runtime/drive'
    def read(path):
        return decode(read_raw(path))
    peers = read(root/'runtime/active.json')['peers']
    require(type(pins) is dict and set(pins) == set(STAGES)
            and [s['stage'] for s in steps] == ['EXEC','Original','PANEL','G14','Final'],
            'missing first Court stages')
    results = {}
    for step in steps:
        stage = step['stage']
        if stage not in STAGES:
            continue
        raw = read_raw(_file(drive, stage))
        snap = decode(raw)
        require(snap['stage'] == stage and sha256(raw).hexdigest() == pins[stage],
                'changed first Court capture')
        blue = step['blue']
        point = read(drive/f'view-{blue+1}.json')['row']
        edge = proof['accepted'][stage]
        require(point['sink'] == edge['acceptingBlock'] == step['child']
                and point['parent'] == edge['parent'] == step['included']
                and same(point['blue'], blue+1) and same(point['daa'], edge['acceptingDaa'])
                and same(point['daa'], step['daa']), 'different selected Court child')
        post = None
        if stage == 'Final':
            native = read_raw(root/'after.json')
            body = read(drive/f'body-{blue}.json')['block']
            anchor = dict(accepted=proof, inputs={'after.json':sha256(native).hexdigest()})
            post = post_final_notice(root, anchor, {edge['parent']:body})
        current = check_winner(snap, peers, proof, point, post=post)
        require(current['receiptPresent'] is False, 'unexpected award at pre-award child')
        if results:
            original = results['Original']
            require(same(dict(current, appliedClock=current['reservedClock']), original),
                    'changed original Court terms')
        results[stage] = current
    return results

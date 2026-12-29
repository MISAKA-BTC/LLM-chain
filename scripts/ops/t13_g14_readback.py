"""Read-only G1 SmolLM2 trace reconciliation. No claim of fresh independent execution.

The selected Original fixes the counts, roots and ticket. The selected G14
lot fixes the single reviewer. Journal agreement alone does not grant credit.
"""
import argparse
import hashlib
import os
from pathlib import Path
import stat
import struct

from testnet12_public_fence_preflight import digest64, require
from testnet12_tb1_first_checkpoint import recheck
from testnet12_tb1_edge_worker.paid_observer import DOMAIN, actor, attempt_ids, attempt_path
from testnet12_tb1_paired_inputs import PINS
from testnet12_tb1_trial_progress import canonical, decode, read

FRAME = b'MISAKA/PALW/TIR/hex64-decoder-frame/v1'


def render(frame, attempt, job):
    """Decode the four Borsh segments used by decoder_spec::input_tokens."""
    offset = 64
    parts = []
    for _ in range(4):
        require(offset + 4 <= len(frame), 'truncated frame')
        size = int.from_bytes(frame[offset:offset+4], 'little')
        offset += 4
        require(size <= (len(frame)-offset)//4, 'truncated token list')
        parts.append(list(struct.unpack_from(f'<{size}I', frame, offset)))
        offset += 4*size
    prefix, digits, middle, suffix = parts
    require(len(digits) == 16 and offset == len(frame) and len(attempt) == 32, 'wrong HEX64 frame')
    return prefix + [digits[int(c, 16)] for c in attempt.hex()] + middle + job + suffix


def check_rows(rows, mirror, replay, approval, *, geometry, frame, original, reference, lot, close, claim, reviewer):
    """Check the bounded one-slot profile against the selected bodies, not the producer's own counts."""
    require(original.startswith(b'TB1ORG01') and len(original) >= 328 and reference.startswith(b'MOE2REF2')
            and reference[8:72].hex() == claim and reference[104:168].hex() == close
            and lot.startswith(b'G14LOT01') and lot[136:200].hex() == claim
            and lot[520:584].hex() == reviewer, 'changed selected work')
    counts = struct.unpack_from('<4Q', original, 8)
    inputs, outputs, readouts, leaves = counts
    require(inputs == geometry['frameTokens'] + len(geometry['jobTokenIds'])
            and 0 < outputs <= geometry['decodeLimit'] and readouts == 32*outputs
            and inputs + outputs == leaves <= geometry['maxLeaves'], 'different SmolLM2 counts')
    roots = [original[i:i+64].hex() for i in range(40, 296, 64)]
    ticket = original[296:328]
    require(int.from_bytes(ticket, 'big') < 2**255, 'not an eligible isolated Ticket')
    require(len(rows) == len(replay) == leaves+1 and canonical(rows) == canonical(mirror)
            and canonical(replay) == canonical(approval) and canonical(rows[1:]) == canonical(replay[1:]),
            'incomplete or divergent replay')
    header, trailer = rows[0], rows[-1]
    require(trailer['claim'] == claim and canonical(trailer['body']) == canonical(dict(
        counts=list(counts), roots=roots, ticket=list(ticket))), 'different selected Original body')
    trace = rows[1:-1]
    rendered = render(frame, reference[72:104], geometry['jobTokenIds'])
    require(header['descriptor'] == geometry['descriptor'] == hashlib.blake2b(frame, key=FRAME).hexdigest()
            and header['attempt'] == reference[72:104].hex() and header['close'] == close
            and type(header['slot']) is int and header['slot'] == 0
            and header['decodeLimit'] == geometry['decodeLimit'] and len(rendered) == inputs
            and canonical(header['inputTokens']) == canonical(rendered), 'different registered input')
    panel = replay[0]
    require(panel['actor'] == reviewer and panel['claim'] == claim and panel['duty'] == lot[456:520].hex()
            and panel['original'] == lot[200:264].hex()
            and all(canonical(panel[k]) == canonical(v) for k, v in header.items() if k != 'slot'),
            'different selected replay duty')
    answer = trailer['answer']
    require(type(answer) is list and len(answer) == outputs and all(type(x) is int and 0 <= x < 2**32 for x in answer)
            and (outputs == geometry['decodeLimit'] or answer[-1] == header['eos'])
            and header['eos'] not in answer[:-1], 'wrong answer length or stop')
    expected = rendered + answer[:-1]
    for i, (row, token) in enumerate(zip(trace, expected, strict=True)):
        require(all(type(row[k]) is int for k in ('position', 'token', 'tiles', 'tileOffset'))
                and row['position'] == i and row['token'] == token and row['tiles'] == 20800
                and row['tileOffset'] == 3502208*i and digest64(row['root']), 'invalid trace position')
    return dict(positions=len(trace), tiles=sum(row['tiles'] for row in trace), roots=len(roots), answers=len(answer))


def journal(raw):
    require(0 < len(raw) <= 2 << 20 and raw.endswith(b'\n'), 'incomplete journal')
    return [decode(line) for line in raw[:-1].split(b'\n')]


def elected(observations, signers, claim, assignment, producer):
    require(all(type(s['bond']['index']) is int for s in signers), 'invalid seat index')
    members = {s['bond']['index']: s['actor'] for s in signers}
    require(len(members) == len(signers) == len(set(members.values())) == 3
            and set(members) == set(observations) and producer not in members.values(), 'aliased panel')
    approvals = []
    for seat, report in observations.items():
        require(report['actor'] == members[seat] and report['claim'] == claim and report['assignment'] == assignment
                and report['outcome'] in ('seat_not_selected', 'g14_approved'), 'different seat result')
        if report['outcome'] == 'g14_approved':
            approvals.append(report)
    require(len(approvals) == 1, 'expected one G14 approval')
    return approvals[0]


def file_identity(st):
    return st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns, st.st_nlink


def retained(path, *, tile_bytes=None, linked=False):
    """Allow the native G14 publication link only for its two journal names."""
    require(path.resolve(strict=True) == path, 'indirect evidence')
    st = path.lstat()
    require(stat.S_ISREG(st.st_mode) and st.st_uid == os.geteuid() and not st.st_mode & 0o077
            and st.st_nlink == (2 if linked else 1), 'wrong evidence custody')
    with path.open('rb') as stream:
        require(file_identity(os.fstat(stream.fileno())) == file_identity(st), 'changed evidence file')
        if tile_bytes is None:
            require(0 < st.st_size <= 2 << 20, 'oversize journal')
            data = stream.read(st.st_size+1)
            require(len(data) == st.st_size, 'truncated journal')
            digest = hashlib.sha256(data).hexdigest()
        else:
            require(st.st_size == tile_bytes, 'wrong tile file length')
            data = None
            digest = hashlib.file_digest(stream, 'sha256').hexdigest()
        require(file_identity(os.fstat(stream.fileno())) == file_identity(st) == file_identity(path.lstat()),
                'unstable evidence')
    return data, digest, file_identity(st)


def reconcile(root, raw, digest):
    cp = recheck(root, raw, digest, check_worker=True)
    proof = cp['accepted']
    require(cp['stage'] == 'Final' and cp['jobCount'] == 1 and proof['stagesChecked'] == 5,
            'missing selected first Final')
    claim = proof['claim']
    require(digest64(claim), 'missing claim')
    pins = dict(cp['inputs'])
    identities = {}

    def capture(path, **kwargs):
        data, value, identity = retained(path, **kwargs)
        name = str(path.relative_to(root))
        require(pins.setdefault(name, value) == value, 'changed observation')
        identities[path] = identity
        return data

    def doc(name):
        return decode(capture(root/name))

    def events(index):
        lines = capture(root/f'paid-worker-runtime/worker-{index}.log').splitlines()
        return [decode(line) for line in lines if line.startswith(b'{')]

    def outcome(index, names):
        matches = [e for e in events(index) if e.get('outcome') in names]
        require(len(matches) == 1, 'ambiguous worker outcome')
        return matches[0]

    drive = 'runtime/drive/'
    steps = {s['stage']: s for s in doc(drive+'first-job-Final.json')['steps']}

    def payload(stage, tag):
        step = steps[stage]
        name = drive+f"body-{step['blue']}.json"
        require(name in cp['inputs'], 'body outside checkpoint')
        body = doc(name)
        require(body['selected']['sink'] == proof['accepted'][stage]['parent'], 'different selected parent')
        tx, = [tx for tx in body['block']['transactions'][1:] if tx['payload'].startswith(tag.hex())]
        require(tx['verboseData']['transactionId'] in step['members'], 'foreign payload')
        return bytes.fromhex(tx['payload'])

    original = payload('Original', b'TB1ORG01')
    reference = payload('Original', b'MOE2REF2')
    lot = payload('G14', b'G14LOT01')
    miner = root/'miner-worker-preparation'
    panel = root/'panel-worker-preparation'
    plan = doc('runtime/approved-paid-plan.json')
    job, = plan['jobs']
    owner = job['producer']
    require(type(owner) is int and 0 <= owner < 8 and job['selectedPanelSeats'] == 1,
            'wrong first producer')
    auth = f'miner-worker-preparation/owner{owner}/'
    signers = doc(auth+'panel-signers.json')
    require(sorted(s['bond']['index'] for s in signers) == sorted(job['eligiblePanel']) == [1, 2, 3]
            and owner not in job['eligiblePanel'], 'unexpected single-Job seats')
    producer = actor(bytes.fromhex(doc(auth+'registration-authority.json')['owner_verification_key']))
    results = {i: outcome(i, ('seat_not_selected', 'g14_approved')) for i in job['eligiblePanel']}
    chosen = elected(results, signers, claim, proof['assignment'], producer)
    registration = payload('EXEC', b'TB1EXC01')
    length = int.from_bytes(registration[635:637], 'big')
    context = registration[637:637+length]
    body = context[len(DOMAIN):]
    require(len(registration) == 637+length+9255 and context.startswith(DOMAIN)
            and registration[561:571] == bytes([0, 1]) + bytes(8)
            and body[576:640].hex() == cp['model'] and int.from_bytes(body[3584:3617], 'big') == 2**255
            and actor(body[960:3552]) == producer, 'different selected G1 registration')
    submitted = outcome(0, ('original_included',))
    final = outcome(4, ('public_final',))
    close = proof['accepted']['EXEC']['parent']
    require(submitted['claim'] == final['claim'] == claim and submitted['slot'] == 0
            and submitted['execClose'] == close and submitted['originalBlock'] == chosen['originalBlock']
            == final['originalBlock'] == proof['accepted']['Original']['parent']
            and final['approvalBlock'] == chosen['approvalBlock'] == proof['accepted']['G14']['parent'],
            'different registration, Original or approval')
    source = doc('job-inputs/first-job-inputs.json')
    item, = source['jobs']
    geometry = item['geometry']
    frame = capture(root/'job-inputs/smol-frame.borsh')
    require(source['genesis'] == geometry['genesis'] == proof['genesis'] and source['candidate'] == cp['source']
            and geometry['class'] == cp['model'] and geometry['jobTokenIds'] == job['inputTokens']
            and geometry['decodeLimit'] == job['decodeLimit'] == 2 and geometry['frameTokens'] == 96
            and hashlib.sha256(frame).hexdigest() == PINS['frame'], 'different decoder or input')

    def one(base, pattern):
        paths = list(base.rglob(pattern))
        require(len(paths) == 1, 'missing or ambiguous retained journal')
        return paths[0]

    packet = one(miner, 'original.json')
    witness, guard = attempt_ids(proof['accepted']['EXEC']['signedHash'], context)
    require(witness != guard and digest64(submitted['certificate']), 'ambiguous attempt identity')
    guards = {tx: attempt_path(packet.parent, proof['genesis'], tx, 0) for tx in (witness, guard)}
    result_file = guards[guard].with_suffix('.outcome.json')
    require(set(packet.parent.glob('.palw-attempt-*.json')) == {*guards.values(), result_file}
            and not os.path.lexists(packet.with_suffix('.json.miss.json')), 'extra or missing attempt journal')
    for tx, path in guards.items():
        expected = dict(genesis=proof['genesis'], registration_tx=tx, slot=0, close=close,
                        certificate=submitted['certificate'])
        require(canonical(decode(capture(path))) == canonical(expected), 'different attempt binding')
    result_packet = decode(capture(packet))
    require(canonical(result_packet) == canonical(decode(capture(result_file)))
            and result_packet['genesis'] == proof['genesis']
            and any(bytes.fromhex(t['payload']) == original for t in result_packet['transactions']),
            'different slot outcome or Original')
    paths = [one(miner, 'original-*.jsonl'), one(panel/'provider', 'original-*.jsonl'),
             one(panel/'job-0', 'g14-*.jsonl'), one(panel/'job-0', 'panel-*.jsonl')]
    duty = lot[456:520].hex()
    require([p.name for p in paths] == [f'original-{claim}.jsonl']*2 + [f'g14-{duty}.jsonl', f'panel-{claim}.jsonl'],
            'different journal names')
    rows = [journal(capture(p, linked=i >= 2)) for i, p in enumerate(paths)]
    require(identities[paths[2]] == identities[paths[3]], 'unrelated approval link')
    result = check_rows(*rows, geometry=geometry, frame=frame, original=original, reference=reference,
                        lot=lot, close=close, claim=claim, reviewer=chosen['actor'])
    tiles = [one(base, '*.tiles') for base in (miner, panel/'provider', panel/'job-0')]
    for p in tiles:
        require(p.name == f'original-{claim}.tiles', 'different retained claim')
        capture(p, tile_bytes=result['positions']*3502208)
    require(len({pins[str(p.relative_to(root))] for p in tiles}) == 1, 'different retained tiles')
    require(all(file_identity(path.lstat()) == old for path, old in identities.items()), 'changed readback')
    return dict(result, inputs=pins, genesis=proof['genesis'], source=cp['source'], checkpoint=digest,
                claim=claim, reviewer=chosen['actor'], approval=chosen['approvalBlock'],
                selectedFinal=cp['selected'], qualification=False, signingAuthorized=False,
                publicMeasurement=False, independentReexecution=False)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('checkpoint', type=Path)
    parser.add_argument('--sha256', required=True)
    args = parser.parse_args()
    print(canonical(reconcile(args.root, read(args.checkpoint, private=True), args.sha256)).decode())

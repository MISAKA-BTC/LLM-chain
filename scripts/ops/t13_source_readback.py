"""Reconcile closed, unselected first-Job offers on a stopped private fleet.

Inputs after Final are local observations. Pin the resulting report separately.
A reservation warning is scoped to the producer, never to a specific request.
"""
import argparse
from pathlib import Path

from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_first_award import final_reference
from testnet12_tb1_first_checkpoint import recheck, sha
from paid_session_rewards import trace_source_requests
from testnet12_tb1_first_source import phases
from testnet12_tb1_retention import log_position, pressure
from testnet12_tb1_trial_progress import canonical, decode, read
from testnet12_tb1_trial_source import allowance_key


def interval(log, start, end, previous):
    """Replay a complete, line-aligned digest window. Do not guess across gaps."""
    offset, size = start['offset'], end['length']
    require(uint(offset) and uint(size) and size > 0 and previous <= offset
            and offset + size <= len(log) and (not offset or log[offset-1] == 10),
            'bad producer interval')
    lines = log[offset:offset+size]
    require(lines.endswith(b'\n'), 'partial producer line')
    pos, count, stopping, peak = offset, 0, 0, None
    for line in lines.splitlines(keepends=True):
        if b'[palw-producer] holding before inference:' in line:
            item = pressure(line)
            require(item is not None, 'unclassified producer warning')
            if item['stopping']:
                stopping += 1
            else:
                count += 1
                if peak is None or item['missingBytes'] > peak['missingBytes']:
                    peak = dict(item, offset=pos)
        pos += len(line)
    expected = dict(scope='producerLog', jobAttributed=False, qualification=False,
                    coverage='complete', offset=offset, length=size, sha256=sha(lines),
                    reservationWarnings=count, stoppingLines=stopping, peak=peak, rejectedLines=0)
    require(canonical(end) == canonical(expected), 'changed retention observation')
    return lines, pos


def grants(parent, genesis, ref, index):
    require(digest64(parent) and digest64(genesis) and len(ref) == 232
            and uint(index) and index < 3, 'invalid source grant')
    return (parent+'.json', f'.session-{genesis}-{index}.json',
            f'.source-{allowance_key(genesis, ref)}-{index}.json')


def check_publication(packet, files, event, point, proof, ref):
    require(ref[:64].hex() == proof['claim'] and ref[-64:].hex() == proof['reservation']
            and len(files) == 3 and all(item == packet for item in files)
            and decode(packet) == dict(parent=point['sink'], extraData='MOE3SRC1'+proof['genesis']+
                                       (b'MOE2REF1'+ref).hex()), 'different source allowance')
    require(event['sink'] == point['sink'] and event['stateAt'] == point['parent']
            and uint(event['headerDaa']) and event['headerDaa'] == point['daa']
            and event['reservation'] == proof['reservation'] and event['claim'] == proof['claim']
            and event['outcome'] == 'source_request_published', 'foreign source publication')


def summarize(event, lines):
    marker = '[palw-producer] award_source'
    text = lines.decode().splitlines()
    require(all(line.count(marker) == 1 and marker+' ' in line for line in text if marker in line),
            'ambiguous source event')
    key = (event['sink'], event['claim'], event['reservation'], 'Legacy')
    report = trace_source_requests([(5, 1, event)], text, [key])
    require(len(report['requests']) == 1 and not report['malformedProducerRows']
            and not report['unmatchedProducerRows'], 'unknown producer event')
    row = report['requests'][0]
    phases(row['events'])
    counts = row['phaseCounts']
    # Count event records, never independent draws, losses, or awards.
    observed = sum(counts[k] for k in ('class_lost', 'network_check_error', 'network_lost', 'draw_won'))
    return counts, observed


def reconcile(root, raw, digest):
    cp = recheck(root, raw, digest, check_worker=True)
    require(cp['stage'] == 'Final' and cp['jobCount'] == 1, 'expected first Final')
    proof, pins = cp['accepted'], {}
    drive = root/'runtime/drive'
    directory = root/'claim-worker-launch/producer-requests'

    def capture(path):
        blob = read(path, private=True)
        name = str(path.relative_to(root))
        value = sha(blob)
        require(pins.setdefault(name, value) == value, 'changed retained input')
        return blob

    def get(name):
        return decode(capture(drive/name))

    active = decode(capture(root/'runtime/active.json'))
    require(active['initialScope'] == 'isolated-first-award-v1' and active['sourceTurns'] is True,
            'wrong source scope')
    peers = active['peers']
    stop = decode(capture(root/'runtime/stopped.json'))
    require(len(set(peers)) == len(peers) == 8 and canonical(stop['exits']) == canonical([0]*8)
            and not stop['issues'], 'unconfirmed fleet stop')
    first = get('first-award-start.json')
    require(first['claim'] == proof['claim'] and first['peers'] == peers
            and first['acceptingBlock'] == proof['acceptingBlock'] == first['selected']['sink']
            and first['selected']['blue'] == proof['blue'] and first['selected']['daa'] == proof['daa'],
            'wrong award baseline')
    ref = final_reference(get(f"body-{proof['blue']-1}.json"), proof)
    path = root/'runtime/node-1.log'
    stat = log_position(path)
    native = capture(path)
    worker = capture(root/'paid-worker-runtime/worker-5.log')
    require(worker.endswith(b'\n') and native.endswith(b'\n'), 'truncated source log')
    events = [decode(line) for line in worker.splitlines()]
    publications = [e for e in events if e.get('outcome') == 'source_request_published']
    require(1 <= len(publications) <= 3, 'expected one to three offers')
    turns, names, openings = [], set(), set()
    prior, cursor, draws = None, 0, 0
    marker = b'[palw-producer] award_source'
    for i, event in enumerate(publications):
        parent = event['sink']
        group = grants(parent, proof['genesis'], ref, i)
        require(not names.intersection(group), 'repeated source parent')
        names.update(group)
        files = [capture(directory/name) for name in group]
        stem = 'source-turn-'+parent
        openings.update((stem+'.json', stem+'.closed'))
        start, close = get(stem+'.json'), get(stem+'.closed')
        point = start['before']
        require(start['peers'] == peers and start['genesis'] == proof['genesis']
                and start['logIdentity'] == [stat.st_dev, stat.st_ino]
                and start['journal'] == point['parent']+parent and point['sink'] == parent
                and uint(point['blue']) and canonical(get(f"view-{point['blue']}.json")['row']) == canonical(point),
                'different source opening')
        if prior is None:
            require(canonical(point) == canonical(first['selected']), 'missing first parent')
        else:
            require(point['blue'] == prior['blue']+1 and point['parent'] == prior['sink']
                    and point['daa'] == prior['virtual'] and point['algo'] == 8, 'changed parent chain')
        check_publication(files[0], files, event, point, proof, ref)
        producer = close['producer']
        require(close['parent'] == parent and close['selected'] is False and close['requestPresent'] is True
                and close['publicationProbe'] is True and uint(close['waitMs'])
                and producer['peer'] == peers[0] and uint(producer['draws'])
                and producer['draws'] >= draws, 'changed offer close')
        draws = producer['draws']
        lines, finish = interval(native, start, close['retention'], cursor)
        require(marker not in native[cursor:start['offset']], 'uncovered source events')
        counts, observed = summarize(event, lines)
        turns.append(dict(parent=parent, blue=point['blue'], daa=point['daa'], waitMs=close['waitMs'],
                          producerDrawCounter=producer['draws'], phaseCounts=counts,
                          observedDrawEvents=observed, retention=close['retention']))
        prior, cursor = point, finish
    require(marker not in native[cursor:] and {p.name for p in directory.iterdir()} == names
            and {p.name for p in drive.glob('source-turn-*')} == openings
            and not (drive/'first-award.json').exists(), 'incomplete or contradictory source inventory')
    return dict(checkpoint=digest, genesis=proof['genesis'], claim=proof['claim'], inputs=pins,
                published=len(turns), turns=turns, observedDrawEvents=sum(t['observedDrawEvents'] for t in turns),
                diagnosticOnly=True, qualification=False, signingAuthorized=False, settlementVerified=False)


def verify_end(report, expected, closing, closing_digest, prior):
    # Both digests must come from outside the retained log set. A match proves
    # stability since capture only, not completeness before that point.
    require(sha(canonical(report)) == expected and sha(closing) == closing_digest,
            'changed source observations or terminal view')
    last = report['turns'][-1]
    child = decode(closing)['row']
    require(last['parent'] == prior['sink'] == child['parent']
            and last['blue'] == prior['blue'] and child['blue'] == prior['blue']+1
            and child['parents'] == [prior['sink']] and child['daa'] == prior['virtual']
            and digest64(child['sink']) and child['sink'] != prior['sink']
            and child['algo'] == 8 and uint(child['transactions']) and child['transactions'] == 1,
            'expected a single-parent heartbeat immediately after the last offer')


def replay(root, raw, digest, expected, closing_digest):
    report = reconcile(root, raw, digest)
    drive = root/'runtime/drive'
    blue = report['turns'][-1]['blue']
    name = f'view-{blue}.json'
    prior = read(drive/name, private=True)
    require(sha(prior) == report['inputs']['runtime/drive/'+name], 'different last offer')
    closing = read(drive/f'view-{blue+1}.json', private=True)
    verify_end(report, expected, closing, closing_digest, decode(prior)['row'])
    require(not any(int(p.stem[5:]) > blue+1 for p in drive.glob('view-*.json')),
            'unreconciled later view')
    return report


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('checkpoint', type=Path)
    parser.add_argument('--sha256', required=True)
    parser.add_argument('--observations-sha256', required=True, help='SHA256 of the canonical retained turns report')
    parser.add_argument('--closing-view-sha256', required=True, help='separately pinned heartbeat view after last offer')
    args = parser.parse_args()
    print(canonical(replay(args.root, read(args.checkpoint, private=True), args.sha256,
                           args.observations_sha256, args.closing_view_sha256)).decode())

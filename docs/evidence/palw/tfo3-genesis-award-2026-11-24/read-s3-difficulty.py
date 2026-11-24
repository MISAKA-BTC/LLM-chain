"""Reproduce the S3 private difficulty report from stopped snapshots. Writes JSON to stdout."""
import argparse
import json
import subprocess
from decimal import Decimal, getcontext
from pathlib import Path

EVIDENCE = Path(__file__).resolve().parent
getcontext().prec = 60


def read(path):
    return json.loads(path.read_bytes())


def odds(target, quanta):
    single = Decimal(int(target) + 1) / 2**128
    loss = (1 - single) ** quanta
    return dict(ticket=str(single), atLeastOne=str(1 - loss), allLose=str(loss), expectedClaims=str(1 / (1 - loss)))


def pricing(reader, home, snapshot, peer, history=False):
    data = home.parent / f'.{home.name}.snapshots' / snapshot / 'data'
    config = read(data / 'run.json')['registration']
    policy = read(data / Path(config['bootstrap']).relative_to(home))['policyFile']
    run = data / (data / 'current').read_text().strip()
    while (run / 'warmup-resume.json').exists():
        run = data / Path(read(run / 'warmup-resume.json')['source']).relative_to(home)
    database, = (run / f'peer-{peer}').glob('*/datadir/consensus/consensus-*/CURRENT')
    mode = '--cold-difficulty-history' if history else '--cold-difficulty'
    return json.loads(subprocess.check_output(
        [reader, mode, database.parent, data / Path(policy).relative_to(home), config['salt']], timeout=300))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reader', type=Path)
    parser.add_argument('devnet_home', type=Path)
    args = parser.parse_args()
    reader, home = args.reader.resolve(strict=True), args.devnet_home.resolve(strict=True)
    terminal = read(EVIDENCE / 's3-terminal-draw.json')
    stop = read(EVIDENCE / 's3-second-claim-time-limit.json')
    checkpoint = stop['snapshot']['snapshot']
    current = pricing(reader, home, checkpoint, 0, history=True)
    for peer in (1, 2):
        other = pricing(reader, home, checkpoint, peer)
        if current | {'epochHistory': None} != other:
            raise ValueError(f'peer {peer} differs from peer 0')
    if any(row['stateRoot'] != current['root'] for row in stop['appliedPeers']):
        raise ValueError('snapshot differs from saved selected roots')
    draw = terminal['threePeers'][0]['draw']
    if any(row['draw'] != draw for row in terminal['threePeers']):
        raise ValueError('peers recorded different draws')
    if not all(int(t) > int(draw['maximumRemainingTarget']) for t in draw['tickets']):
        raise ValueError('saved terminal loss has a ticket inside its remaining target bound')
    first_snapshot = '796e4905b2a7451d8f87de43aae5d685'
    first = pricing(reader, home, first_snapshot, 0)
    claim, = [c for c in current['claims'] if c['claim'] == stop['claim']]
    prior, = [c for c in first['claims'] if c['claim'] == terminal['claim']]
    if prior['quanta'] != len(draw['tickets']):
        raise ValueError('ticket count differs from the admitted quanta')
    report = dict(identity=stop['snapshot']['identity'], checkpoint=checkpoint, agreeingPeers=3, point=current,
                  firstClaimCheckpoint=first_snapshot, firstClaimPricingPoint=first,
                  priorDraw=dict(claim=terminal['claim'], record='s3-terminal-draw.json', nativeExit=terminal['nativeExit'],
                                 **draw, odds=odds(draw['target'], prior['quanta'])),
                  currentClaim=stop['claim'], currentClaimTicketStatus='pending Final, independent Gate C and beacon',
                  currentClaimOddsAtPoint=odds(claim['targetAtPoint'], claim['quanta']))
    print(json.dumps(report, indent=2))


if __name__ == '__main__':
    main()

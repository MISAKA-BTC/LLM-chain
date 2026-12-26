"""Read-only ROLE window replay for stopped eight-node devnet trials.

Pass a saved freeze observation and the selected hash at which to end the
inspection. Blue is a file locator, never a prediction of the next block.
Only inspect release filenames. No signing, chain access or resumption.
"""
import argparse
import json
from pathlib import Path

from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_continuous_audit import check_batch, sponsor
from testnet12_tb1_trial_progress import document
from testnet12_tb1_trial_rounds import accepted_records
from testnet12_tb1_role_delivery import CONTROLS, packet_seats, presence


def segment(drive, start, end):
    """Follow selected parents backwards. Ignore unrelated branches."""
    require(digest64(start) and digest64(end), 'invalid segment')
    rows, seen = [], set()
    while True:
        require(end not in seen and digest64(end), 'invalid parent chain')
        seen.add(end)
        row = document(drive/f'request-{end}.json')['before']
        require(row['sink'] == end and uint(row['blue']) and uint(row['daa'])
                and uint(row['virtual']) and row['daa'] <= row['virtual'], 'invalid point')
        if rows:
            child = rows[-1]
            require(row['blue'] < child['blue'] and row['virtual'] == child['daa']
                    and child['parents'] == [end], 'different selected clocks or parents')
        rows.append(row)
        if end == start:
            return rows[::-1]
        end = row['parent']


def verify_control(index, wire, current, freeze, controls):
    require(wire[:8] == CONTROLS[index].encode(), 'unexpected ROLE control')
    if index == 0:
        require(len(wire) >= 72, 'truncated freeze')
    elif index == 1:
        votes = list(wire[393::4628])
        require(len(wire) == 393 + 3*4628 and votes == sorted(set(votes)) and max(votes) < 4
                and wire[136:200].hex() == current['assignment'] and wire[200] == 2
                and wire[201:265].hex() == current['roleRound'] and wire[265:329].hex() == freeze,
                'unrelated freeze certificate')
    elif index == 2:
        check_batch(wire, current['roleRound'])
    else:
        require(wire[8:] == controls[0][1][8:72] + bytes.fromhex(controls[2][0]),
                'wrong Ready cut or batch')


def replay(root, blue, end):
    drive = root/'runtime'/'drive'
    require(uint(blue) and document(drive.parent/'stopped.json') == dict(exits=[0]*8, issues=[]),
            'need a stopped eight-node trial')
    view = document(drive/f'view-{blue}.json')
    point, committee = view['row'], view['view']
    current = committee['currentGeneration']
    gen = current['generation']
    require(uint(gen) and gen > 0 and committee['network'] == 'devnet-1'
            and committee['timingInput'] == 'verified_plan' and point['blue'] == blue
            and committee['selectedTip'] == point['sink'] and committee['nowDaa'] == point['daa']
            and current['signingAuthorized'] is False, 'wrong freeze observation')
    plan = document(root/'plan.json' if gen == 1 else drive/f'generation-{gen}-start.json')
    if gen > 1:
        origin = plan['committee']['currentGeneration']
        require(all(origin[k] == current[k] for k in ('assignment','generation','roleRound','startBlock')),
                'different generation')
    proposal = plan['proposal']
    term = proposal['rounds']['ROLE']
    deadline = current['roleDeadlineExclusiveDaa']
    holders = [s['index'] for s in proposal['seats']]
    require(len(set(holders)) == len(holders) == 4 and deadline == term['deadlineExclusiveDaa']
            and point['daa'] < term['releaseFromDaa'] < deadline, 'wrong ROLE terms')
    freeze = point['sink']
    rows = segment(drive, freeze, end)
    require(rows[0] == point and len(rows) >= 2, 'missing selected child')
    controls, events = [], []
    for edge, (parent, child) in enumerate(zip(rows, rows[1:])):
        if parent['transactions'] == 1:
            continue
        score = parent['blue']
        body = document(drive/f'body-{score}.json')
        require(body['selected'] == parent, 'different saved body')
        receipts = document(drive/f'receipts-{score}.json')
        for tag, record in accepted_records(body, receipts, child):
            if tag not in CONTROLS:
                continue
            i = len(controls)
            require(i < 4 and tag == CONTROLS[i] and (edge == 0 if not i else edge > events[-1]['edge'])
                    and parent['daa'] < deadline and (i < 2 or parent['daa'] >= term['releaseFromDaa']),
                    'out-of-order or late ROLE control')
            wire = bytes.fromhex(record['payload'])
            verify_control(i, wire, current, freeze, controls)
            controls.append((parent['sink'], wire))
            events.append(dict(tag=tag, edge=edge, selectedDaa=parent['daa'], acceptedDaa=child['daa'],
                               remainingDaaAtAcceptance=max(0, deadline-child['daa'])))
    require(controls, 'no accepted ROLE freeze')
    files = [packet_seats(root, h, current['assignment'], current['roleRound'], freeze) for h in holders]
    seat = sponsor(current, list(range(4)), 2)
    return dict(generation=gen, events=events, deadlineExclusiveDaa=deadline, through=end,
                firstMissingControl=CONTROLS[len(events)] if len(events)<4 else None,
                batchSeat=seat, batchHolder=holders[seat], releaseFileSeatsAtStop=files,
                presenceAtStop=presence([i in f for i, f in enumerate(files)], files[seat]),
                batchFilesShortAtStop=len(files[seat])<3, verifiedShareContents=False,
                signingAuthorized=False, qualification=False, diagnosticOnly=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    parser.add_argument('--freeze-blue', type=int, required=True)
    parser.add_argument('--through', required=True)
    args = parser.parse_args()
    print(json.dumps(replay(args.root, args.freeze_blue, args.through), indent=2))

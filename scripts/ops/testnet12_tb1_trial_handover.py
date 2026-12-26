"""Check one retained 316 DAA role-only run, from initial Ready through N handovers.

This reads only the local trial's single-parent drive, grants and public manifest.
It does not verify seat signatures, independent node identities, faults, EXEC or
PANEL releases, a paid Claim or public activation. Never joins multiple runs.
"""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import struct

import testnet12_tb1_continuous_audit as audit
import testnet12_tb1_continuous_setup as setup
from testnet12_public_fence_preflight import require
from testnet12_tb1_ready_ledger import _accepted, _joint_observation, ready_snapshot
from testnet12_tb1_trial_progress import document, outpoint, verify_child

same = audit.same_observation
uint = audit.u


def selected_path(drive, initial, end):
    """Read backwards from the accepting child of the final activation."""
    first, last = uint(initial['blue']), uint(end['blue'])
    require(first < last and uint(end['transactions']) == 1, 'incomplete activation boundary')
    points, packets = {last: end}, {}
    child = end
    while child['blue'] > first:
        require(len(points)<=4950, 'isolated history exceeds trial limit')
        parent = audit.digest(child['parent'])
        point = document(drive/f'request-{parent}.json')['before']
        n = uint(point['blue'])
        require(first <= n < child['blue'] and point['sink'] == parent and uint(point['transactions']) > 0,
                'different parent path')
        verify_child(point, child, transactions=uint(child['transactions']))
        child = points[n] = point
        if n > first and point['transactions'] > 1:
            packets[n] = document(drive/f'body-{n}.json'), document(drive/f'receipts-{n}.json')
    require(same(points[first], initial) and len({p['sink'] for p in points.values()}) == len(points),
            'different initial observation or duplicate point')
    for kind in ('body', 'receipts'):
        require({int(p.stem.split('-')[1]) for p in drive.glob(kind+'-*.json')
                 if first < int(p.stem.split('-')[1]) < last} == packets.keys(), 'omitted payment block')
    return points, packets


class Drive:
    """The drive has full bodies only at payment points. Never use it as a complete ledger."""
    carrier = audit.Selected.carrier

    def __init__(self, points, packets):
        self.cuts = {n: p['sink'] for n, p in points.items()}
        self.by_id = {p['sink']: p for p in points.values()}
        self.blocks = {self.cuts[n]: pair[0]['block'] for n, pair in packets.items()}
        self.transactions, self.accepted, self.rows = {}, {}, {}
        for p, tx, row, receipt, _ in _accepted(points, packets):
            tid = row['transactionId']
            self.transactions[tid] = p['sink'], tx
            self.accepted[tid] = receipt['receipt']['acceptingBlock']
            self.rows[tid] = row

    def blue(self, block):
        return self.by_id[block]['blue']

    def transaction_count(self, block):
        return uint(self.by_id[block]['transactions'])

    def daa(self, block):
        return self.by_id[block]['daa']


def accounting(chain, policies, coins, tail):
    owners = {outpoint(s): i for i, policy in enumerate(policies) for s in policy['authorized_sources']}
    balances = {outpoint(c['outpoint']): c['utxoEntry'] for c in coins}
    require(len(policies) == 8 and all(len(p['authorized_sources']) == 16 for p in policies)
            and len(owners) == 128 and len(balances) == len(coins) and owners.keys() <= balances.keys(),
            'missing or overlapping reserved inputs')
    spent, fees, counts, changes = set(), [0]*8, [0]*8, set()
    for tid, (block, tx) in chain.transactions.items():
        row = chain.rows[tid]
        source, = row['inputs']
        owner = uint(row['bond'])
        require(owner < 8 and owners.pop(source, None) == owner and source not in spent, 'unreserved or reused input')
        entry = balances.pop(source)
        output, = tx['outputs']
        change = tid + ':0'
        fee = uint(row['fee'])
        if source in changes:
            require(chain.blue(chain.accepted[source.split(':')[0]]) < chain.blue(block), 'unconfirmed change')
        policy = policies[owner]
        require(entry['isCoinbase'] is False and same(entry['scriptPublicKey'], output['scriptPublicKey'])
                and uint(entry['amount']) == uint(output['value']) + fee and change not in balances and change not in spent
                and 0 < fee <= uint(policy['maximum_fee_per_action_sompi']), 'different change or fee')
        fees[owner] += fee
        counts[owner] += 1
        require(fees[owner] <= uint(policy['maximum_total_fees_sompi'])
                and counts[owner] <= uint(policy['maximum_actions']), 'exhausted duty grant')
        spent.add(source)
        changes.add(change)
        owners[change] = owner
        balances[change] = dict(entry, amount=output['value'])
    require(same(tail['counts'], counts) and same(tail['fees'], fees), 'different final accounting')
    return dict(payments=len(spent), feesSompi=sum(fees), confirmedChangeUses=len(spent & changes))


def role_controls(chain, current, proposal, ready, terms, ids, paid):
    seats = [s['index'] for s in proposal['seats']]
    control = ('TB1CRF01', 'TB1SFR01', 'TB1REL03', 'TB1CRA01')
    require([chain.rows[k]['tag'] for k in ids] == list(control), 'missing or unexpected ROLE controls')
    close, short, batch, reference = [chain.carrier(t) for t in ids]
    window = proposal['rounds']['ROLE']
    require(close[0] == chain.cuts[window['vssAndFreezeBlue'][5]]
            and close[1] == b'TB1CRF01'+bytes.fromhex(ready['readyCut'])+terms
            and chain.daa(close[0]) < window['releaseFromDaa'], 'wrong ROLE freeze')
    message = short[1]
    votes = [message[n] for n in range(393, len(message), 4628)]
    require(len(message) == 393+3*4628 and message[136:200].hex() == current['assignment']
            and message[200] == 2 and message[201:265].hex() == ready['roundRef'] == current['roleRound']
            and message[265:329].hex() == close[0] and votes == sorted(set(votes)) and max(votes) < 4
            and all(any(message[i+1:i+4628]) for i in range(393, len(message), 4628)),
            'different short freeze or seats')
    audit.check_batch(batch[1], ready['roundRef'])
    require(reference[1] == b'TB1CRA01'+bytes.fromhex(ready['readyCut']+batch[0])
            and reference[0] == current['successor']['resultBlock']
            and window['releaseFromDaa'] <= chain.daa(batch[0]) <= chain.daa(reference[0]) < window['deadlineExclusiveDaa']
            and all(chain.blue(chain.accepted[a]) <= chain.blue(chain.transactions[b][0]) for a, b in zip(ids, ids[1:])),
            'different ROLE release or deadline')
    paid.update(ids)
    return {tid: audit.sponsor(current, seats, stage) for stage, tid in enumerate(ids)}


def ready_committee(current, proposal, joint_block, joint_blue, point_blue):
    """The native selected view exposes joint Ready as soon as its block is selected."""
    if 'execWindow' not in current:
        return current  # Old RPC. All observations in this generation must match it.
    execution = proposal['rounds']['EXEC']
    window = dict(freezeBlue=execution['vssAndFreezeBlue'][5],
                  releaseFromDaa=execution['releaseFromDaa'], jointReadyBlock=None)
    require(same(current['execWindow'], window), 'unexpected opening EXEC window or premature joint')
    if uint(point_blue) >= uint(joint_blue):
        window['jointReadyBlock'] = audit.digest(joint_block)
    return dict(current, execWindow=window)


def review(session, through=6):
    require(1 <= uint(through) <= 6, 'expected 1 to 6 completed handovers')
    runtime = session/'runtime'
    drive = runtime/'drive'
    require(same(document(runtime/'stopped.json'), dict(exits=[0]*8, issues=[])), 'unclean trial stop')
    plan = document(session/'funded-plan.json')
    installed = plan['installed']
    manifest = setup.read(session/'paid-genesis-v2.borsh', private=True)
    observed = document(runtime/'observer-report.json')
    peers = observed['peers']
    require(installed['network'] == 'devnet-1' and installed['build']['privateIntegrationClock'] is True
            and sha256(manifest).hexdigest() == installed['manifestSha256']
            and installed['genesis'] == observed['initial']['genesis']
            and len(peers) == len(set(peers)) == 8 and peers == document(runtime/'active.json')['peers']
            and same(observed['epochs'], [0]*8), 'different isolated session')

    def capture(n, label):
        row = document(drive/f'generation-{n}-{label}.json')
        require(row['genesis'] == installed['genesis'] and row['peers'] == peers
                and same(row['importEpochs'], observed['epochs']), 'changed observers')
        return row

    end = capture(through+1, 'start')['selected']
    points, packets = selected_path(drive, observed['row'], end)
    children = {v["parent"]:v for v in points.values() if v != observed["row"]}
    chain = Drive(points, packets)
    tail = document(drive/f"view-{end['blue']}.json")
    require(same(tail['row'], end) and same(tail['view'], capture(through+1, 'start')['committee']),
            'unobserved final child')
    if through == 6:
        require(same(document(drive/'seventh.json'), tail['view']), 'different seventh generation')
    policies = [document(session/f'holder-{i}'/setup.FILES[setup.POLICY])['terms'] for i in range(8)]
    require(all(p['genesis'] == installed['genesis'] for p in policies), 'wrong grant network')
    require(same(observed['row'], document(session/'standby/accepted-7.json')['child']), 'different standby parent')
    summary = accounting(chain, policies, observed['coins'], tail)
    from testnet12_tb1_edge_audit import resident_originals
    require(resident_originals(session,chain,installed['genesis'],complete=through==6)==summary['payments'],
            'unmatched resident journal')

    def committee(row, number):
        view = row['committee']
        point = row['selected']
        current = view['currentGeneration']
        require(same(point, points[uint(point['blue'])]) and view['selectedTip'] == point['sink']
                and uint(view['selectedTipBlueScore']) == point['blue'] and uint(view['nowDaa']) == point['daa']
                and uint(current['generation']) == number and uint(current['keysRegistered']) == 4,
                'different selected committee')
        return current

    entry = dict(selected=observed['row'], committee=observed['view'])
    proposal = plan['proposal']
    assignments, authorities, paid, payers, history = set(), set(), set(), {}, []
    for n in range(1, through+1):
        current = committee(entry, n)
        assignments.add(audit.digest(current['assignment']))
        authorities.add(audit.digest(current['authority']))
        seats = [s['index'] for s in proposal['seats']]
        common = capture(n, 'joint')
        require('reports' not in common, 'expected eight-observer joint record')
        # _joint_observation below also checks the complete selected body,
        # direct acceptance, identity of all eight peers and retained cuts.
        joint_block = audit.digest(common['joint']['block'])
        joint_blue = chain.blue(joint_block)
        require(entry['selected']['blue'] < joint_blue, 'joint precedes selected generation')
        snapshots = {}
        for purpose in audit.pub.PURPOSES:
            snapshot = capture(n, purpose)
            snap = snapshot['snapshot']
            point = points[uint(snap['blue'])]
            expected = ready_committee(current, proposal, joint_block, joint_blue, point['blue'])
            require(same(expected, committee(dict(selected=point, committee=snapshot['committee']), n))
                    and snap['selected'] == point['sink'] and set(snap['views']) == set(peers)
                    and all(int(k) in chain.cuts and chain.cuts[int(k)] == v for k, v in snap['cuts'].items()), 'foreign Ready snapshot')
            report = ready_snapshot(current, proposal, purpose, snap)
            require(report['dealerQuorumMet'] is True and same(report, snapshot['report']), 'unconfirmed Ready')
            snapshots[purpose] = snap
            view = snap['views'][peers[0]]
            payers.update(audit.ready_payments(chain, proposal, view, point['sink'], paid))
        joint = _joint_observation(common, installed, current, proposal, peers, points, packets,
                                   snapshots, {}, {})
        jid = joint['transactionId']
        require(jid in chain.rows and chain.accepted[jid] == joint['selected'] and jid not in paid, 'unpaid joint')
        payers[jid] = audit.sponsor(current, seats, 0)
        paid.add(jid)

        certified = capture(n, 'certified')
        previous = committee(certified, n)
        expected = ready_committee(current, proposal, joint_block, joint_blue, certified['selected']['blue'])
        require(same(previous.get('execWindow'), expected.get('execWindow')), 'different certified EXEC window')
        require(all(previous[k] == current[k] for k in ('assignment','authority','startBlock','roleRound',
                                                        'roleDeadlineExclusiveDaa')), 'changed predecessor')
        entry = capture(n+1, 'start')
        nxt = committee(entry, n+1)
        records = entry['records']
        require(len(records) == 6 and same(certified['acceptedAt'], children[records[4]['selectedBlock']])
                and certified['selected']['sink'] in (records[4]['selectedBlock'], certified['acceptedAt']['sink'])
                and previous['successor']['certificateBlock'] == records[4]['selectedBlock']
                and same(entry['selected'], children[records[5]['selectedBlock']])
                and 'refusal' not in previous['successor'] and nxt['assignment'] not in assignments and nxt['authority'] not in authorities,
                'wrong certificate or successor activation')
        duty = previous['successor']
        controls = [tid for tid, (block, _) in chain.transactions.items()
                    if joint['blue'] <= chain.blue(block) < records[0]['blue'] and chain.rows[tid]['tag'] != 'TB1RDY03']
        terms = bytes.fromhex(plan['proposal']['suite']+installed['tb1Generation']['id']) + struct.pack(
            '<4QI', duty['serviceFromDaa'], duty['serviceUntilExclusive'], duty['evidenceUntilExclusive'],
            plan['proposal']['exposureSompi'], plan['proposal']['maxCandidates'])
        payers.update(role_controls(chain, previous, proposal, snapshots['ROLE']['views'][peers[0]], terms, controls, paid))
        proposal = audit.successor(chain, manifest, installed, nxt, previous, records, paid,
                                   certified['selected']['sink'], entry['selected']['sink'], accepted_at=certified['acceptedAt'])
        require(same(proposal, entry['proposal']), 'changed successor schedule')
        incoming = [s['index'] for s in proposal['seats']]
        for record in records[:4]:
            payers[record['txid']] = incoming[bytes.fromhex(record['payload'])[268]]
        payers[records[4]['txid']] = audit.sponsor(previous, seats, 2)
        payers[records[5]['txid']] = audit.sponsor(previous, incoming, 1)
        history.append(dict(generation=n, jointBlue=joint['blue'], handoverBlue=entry['selected']['blue']))
    require(paid == payers.keys() == chain.rows.keys()
            and all(chain.rows[t]['bond'] == owner for t, owner in payers.items()), 'unexpected payment or sponsor')
    return dict(status='ISOLATED_ROLE_PREFIX_ONLY', genesis=installed['genesis'], build=installed['build']['sourceCommit'],
                history=history, selectedChild=end['sink'], publicAccepted=False, **summary)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('session', type=Path)
    parser.add_argument('--through', type=int, choices=range(1, 7), default=6)
    args = parser.parse_args()
    try:
        result = review(args.session, args.through)
    except (audit.Missing, FileNotFoundError) as exc:
        parser.exit(2, f'incomplete isolated role record: {exc}\n')
    except (OSError, KeyError, TypeError, ValueError, IndexError, struct.error) as exc:
        parser.exit(1, f'invalid isolated role record: {exc}\n')
    print(json.dumps(result, indent=2))

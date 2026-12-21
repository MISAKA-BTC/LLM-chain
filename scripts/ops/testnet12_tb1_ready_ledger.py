"""Recheck a retained first-generation Ready run on eight isolated peers.

Caller supplies verified split plans, authorities and the selected trial
points from the same session. The receipts are Fleet observations, not
independent authentication of those peers. No live reads or resubmission.
Only covers the single-parent trial with Ready, one joint payment and
otherwise empty blocks between the first and last payment.
"""
from collections import Counter

import testnet12_tb1_isolated_publication as publication
import testnet12_tb1_trial_fleet as fleet
from testnet12_public_fence_preflight import digest64, require
from testnet12_tb1_trial_vss import ready_snapshot

carrier = fleet.carrier
uint = publication.tb.uint


def _accepted(points, packets):
    """Match committed carrier bodies, deferred originals and next-child receipts."""
    require(packets and len(points) >= 3, 'missing isolated payment history')
    pending, spent, seen = {}, set(), set()
    for blue in sorted(packets):
        packet, report = packets[blue]
        child, following = points[blue], points[blue+1]
        body, rows = packet['block'], packet['details']
        head, meta, txs = body['header'], body['verboseData'], body['transactions']
        ids = meta['transactionIds']
        key = child['sink']
        fleet.verify_selected_body(body, child)
        require(packet['selected'] == child and digest64(key) and head['blueScore'] == blue
                and head['powAlgoId'] == 8 and head['parentsByLevel'][0] == [child['parent']]
                and meta['selectedParentHash'] == child['parent']
                and len(txs) == len(rows)+1 == child['transactions'] > 1, 'different selected body')
        fleet.progress.verify_child(points[blue-1], child, transactions=len(txs))
        fleet.progress.verify_child(child, following, transactions=following['transactions'])
        included = packet['inclusion']
        require(included == {k: v for k, v in report.items() if k != 'transactions'}
                and included['matchingSyncedPeers'] == fleet.NODES and included['resendAuthorized'] is False
                and included['includedBlock'] == key and included['included'] == ids[1:],
                'inconsistent eight-peer inclusion')
        original = {x['transactionId']: x for x in report['transactions']}
        missing = set(original)-set(ids[1:])
        require(len(original) == len(report['transactions']) and ids[0] not in original
                and set(ids[1:]) <= original.keys()
                and included['notIncluded'] == sorted(missing) and pending.keys() <= original.keys(),
                'ambiguous or missing original')
        for txid, record in original.items():
            signature = record['signedHash']
            require(digest64(txid) and digest64(signature) and pending.get(txid, signature) == signature
                    and txid not in seen, 'repeated or changed signed original')
            if txid in missing:
                require(record['state'] == 'NotIncluded' and record['receipt'] is None, 'spurious receipt')
        deferred = pending
        pending = {k: original[k]['signedHash'] for k in missing}
        root = carrier.chained(head['acceptedIdMerkleRoot'], ids)
        if blue+1 in packets:
            require(packets[blue+1][0]['block']['header']['acceptedIdMerkleRoot'] == root, 'different child root')
        for tx, row in zip(txs[1:], rows, strict=True):
            detail = fleet._transaction(tx)
            require(all(row[k] == v for k, v in detail.items()) and len(detail['inputs']) == 1
                    and detail['inputs'][0] not in spent, 'changed payment or duplicate input')
            txid = detail['transactionId']
            record = original[txid]
            require(record['state'] == 'Accepted' and record['signedHash'] == detail['signedHash']
                    and record['receipt'] == dict(acceptingBlock=following['sink'], acceptingDaa=following['daa'],
                                                  parent=key, sources=[key], acceptedRoot=root, acceptedCount=len(ids),
                                                  transactionId=txid, signedHash=detail['signedHash']),
                    'missing or different selected acceptance')
            spent.update(detail['inputs'])
            seen.add(txid)
            yield child, tx, row, record, txid in deferred
    require(not pending, 'unresolved deferred payments')


def review(plan, generation, peers, coins, policies, points, packets, snapshots, joint):
    """Check the first split and its single-step Ready change payments.

    points maps consecutive Blue scores to retained Fleet points. packets
    maps nonempty carrier scores to (body record, receipt report) pairs.
    This check does not require equal registration or arrival order.
    """
    installed, proposal = plan['installed'], plan['proposal']
    require(len(set(peers)) == len(peers) == fleet.NODES and installed['network'] == 'devnet-1'
            and installed['build']['privateIntegrationClock'] is True and installed['shortCourtProfile'] is False
            and generation['generation'] == 1, 'wrong isolated duty')
    reports, cuts, pairs, purposes = {}, {}, {}, {}
    for purpose in publication.PURPOSES:
        snap = snapshots[purpose]
        report = ready_snapshot(generation, proposal, purpose, snap)
        require(set(snap['views']) == set(peers) and report['dealerQuorumMet'] is True
                and report['readyHolders'] == [4]*4 and points[snap['blue']]['sink'] == snap['selected'],
                'missing or inconsistent eight-peer Ready')
        purposes[next(iter(snap['views'].values()))['roundRef']] = purpose
        cuts[purpose] = {int(n): h for n, h in snap['cuts'].items()}
        require(all(points[n]['sink'] == h for n, h in cuts[purpose].items()), 'different Ready cut history')
        reports[purpose] = dict(report, carrierBlue=[])
        pairs[purpose] = set()
    require(len(purposes) == 3, 'ambiguous round references')
    left, right = joint['reports']
    require(left == right and joint['peers'] == peers and left['matchingPeers'] == 4
            and left['jointPreparationConfirmed'] is True and points[left['blue']]['sink'] == left['selected']
            and points[left['blue']]['daa'] == left['daa']
            and all(purposes.get(left['rounds'][p]['roundRef']) == p
                    and all(left['rounds'][p][field] == reports[p][field]
                            for field in ('purpose', 'readyCut', 'readyHolders', 'dealerQuorumMet', 'qualifiedDealers'))
                    for p in ('EXEC', 'PANEL')),
            'different joint observation')
    start = min(min(cuts[p]) for p in cuts)
    end = max(left['blue'], *(s['blue'] for s in snapshots.values()))
    require(packets and start < min(packets) <= max(packets) < end, 'payment outside observations')
    for n in range(start+1, end+1):
        p = points[n]
        require(p['blue'] == n and points[n-1]['blue'] == n-1 and digest64(p['sink']), 'wrong trial score')
        fleet.progress.verify_child(points[n-1], p, transactions=p['transactions'] if n in packets else 1)
    splits = {item['bond']: item['split'] for item in plan['candidates']}
    require(len(splits) == len(plan['candidates']), 'ambiguous funding')
    sources = {fleet.progress.outpoint(c['outpoint']): c for c in coins}
    require(len(sources) == len(coins), 'duplicate input snapshot')
    fees, counts, delayed = Counter(), Counter(), Counter()
    parents, joint_seen = {}, False
    changes, amounts = Counter(), Counter()
    for child, tx, row, receipt, deferred in _accepted(points, packets):
        blue, daa, bond = child['blue'], child['daa'], uint(row['bond'])
        policy = policies[bond][1]
        if row['tag'] == 'TB1JRD02':
            require(not joint_seen and left['jointBlock'] == child['sink'] and left['transactionId'] == row['transactionId']
                    and left['blue'] >= blue+1, 'different joint payment')
            before = points[blue-1]
            info = publication.inspect_first_split_joint(installed, generation, proposal, tx, policies, coins,
                                                         before['blue'], before['virtual'])
            joint_seen = True
        else:
            require(row['tag'] == 'TB1RDY03', 'unexpected trial action')
            purpose = purposes.get(carrier.raw(tx['payload'])[12:76].hex())
            require(purpose is not None, 'different Ready round')
            key = row['inputs'][0]
            if key in sources:
                info = publication.inspect_split_publication(installed, generation, proposal, tx, {bond: sources[key]},
                                                             cuts[purpose], blue, daa, policy, splits[bond], coins)
            else:
                ref = tx['inputs'][0]['previousOutpoint']['transactionId']
                require(purpose == 'ROLE' and ref in parents, 'unverified Ready change')
                info = publication.inspect_role_change_publication(
                    installed, generation, proposal, tx, cuts[purpose], blue, daa, policy, splits[bond], coins,
                    *parents.pop(ref))
                changes[bond] += 1
                amounts[bond] += info['changeSompi'] + info['feeSompi']
                limit = policy['confirmed_change']
                require(changes[bond] <= uint(limit['maximum_outputs'])
                        and amounts[bond] <= uint(limit['maximum_total_sompi']), 'change allowance exceeded')
            require(info['purpose'] == purpose and info['phase'] == 3 and reports[purpose]['blue'] >= blue+1,
                    'mismatched Ready payment')
            if purpose != 'ROLE':
                parents[row['transactionId']] = (tx, cuts[purpose], blue, daa, receipt)
            pair = info['dealer'], info['seat']
            require(pair not in pairs[purpose], 'duplicate Ready pair')
            pairs[purpose].add(pair)
            if blue not in reports[purpose]['carrierBlue']:
                reports[purpose]['carrierBlue'].append(blue)
            delayed[purpose] += int(deferred)
        require(info['feeSompi'] == uint(row['fee']) and info['bond'] == bond, 'different fee or payer')
        fees[bond] += info['feeSompi']
        counts[bond] += 1
        require(counts[bond] <= uint(policy['maximum_actions'])
                and fees[bond] <= uint(policy['maximum_total_fees_sompi']), 'payment allowance exceeded')
    require(joint_seen and all(len(rows) == 16 for rows in pairs.values()), 'incomplete payments')
    return dict(rounds=reports, totalFeesSompi=sum(fees.values()), feesByBond=dict(fees), countsByBond=dict(counts),
                accepted=sum(counts.values()), distinctInputs=sum(counts.values()), deferredAccepted=dict(delayed),
                roleInputsFromVerifiedReadyChange=sum(changes.values()), jointBlock=left['jointBlock'],
                handoverVerified=False, consumerCertificatesVerified=False)


def retained(run, panel, execution, role, joint):
    """Read only the selected parent path ending at the last observed Ready."""
    import testnet12_tb1_continuous_setup as setup
    read = fleet.progress.document
    session, drive = run.parent, run/'drive'
    plan, observed, active = read(session/'funded-plan.json'), read(run/'observer-report.json'), read(run/'active.json')
    peers = observed['peers']
    require(peers == active['peers'] and observed['epochs'] == [0]*fleet.NODES
            and observed['initial']['genesis'] == plan['installed']['genesis'], 'different observed session')
    generation = observed['view']['currentGeneration']
    policies = {}
    for i in range(fleet.NODES):
        holder = session/f'holder-{i}'
        policies[i] = (read(holder/setup.FILES['common-fees']), read(holder/setup.FILES[setup.POLICY])['terms'])
    snapshots = {}
    for name, file in [('PANEL', panel), ('EXEC', execution), ('ROLE', role)]:
        captured = read(file)
        snap = captured['panel'] if 'panel' in captured else captured['snapshot']
        committee = captured['committee']
        require(committee['currentGeneration'] == generation and committee['selectedTip'] == snap['selected'],
                'different observed assignment or selection')
        snapshots[name] = snap
    pair = read(joint)
    joint_view = pair['reports'][0]
    end = max([joint_view, *snapshots.values()], key=lambda row: uint(row['blue']))
    start = min(uint(row['vssAndFreezeBlue'][3]) for row in plan['proposal']['rounds'].values())
    require(start < end['blue'] <= uint(plan['proposal']['rounds']['ROLE']['vssAndFreezeBlue'][5]),
            'outside first-generation observation window')
    points, packets = {}, {}
    block = end['selected']
    for n in range(end['blue'], start-1, -1):
        require(digest64(block), 'invalid selected block')
        p = read(drive/f'request-{block}.json')['before']
        require(p['sink'] == block and p['blue'] == n, 'different recorded parent')
        points[n], block = p, p['parent']
        if n > start and uint(p['transactions']) > 1:
            packets[n] = (read(drive/f'body-{n}.json'), read(drive/f'receipts-{n}.json'))
    result = review(plan, generation, peers, observed['coins'], policies, points, packets, snapshots, pair)
    tail = read(drive/f'view-{max(packets)+1}.json')
    require(tail['row'] == points[max(packets)+1] and all(
        [result[key+'ByBond'].get(i, 0) for i in range(fleet.NODES)] == tail[key] for key in ('fees','counts')),
        'different final payment accounting')
    return dict(result, genesis=plan['installed']['genesis'], build=plan['installed']['build']['sourceCommit'])


if __name__ == '__main__':
    import argparse
    import json
    from pathlib import Path
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('run', 'panel', 'execution', 'role', 'joint'):
        parser.add_argument('--'+key, required=True, type=Path)
    print(json.dumps(retained(**vars(parser.parse_args())), indent=2, sort_keys=True))

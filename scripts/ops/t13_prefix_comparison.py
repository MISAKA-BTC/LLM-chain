"""Unsigned comparison against a pinned W13 owner book. No wallet, keys or RPC.

This models a *different* isolated Genesis. It emits only aggregate costs
and clock lower bounds. Neither the derived outpoints nor repriced rows are
valid W13 payments. Never install the hypothetical book as a launch plan.
"""
from hashlib import sha256
import json
from pathlib import Path

from devnet_verification import unique
from protected_claim_observation import hash64, require, unsigned
from testnet12_tb1_edge_worker import direct_allocation as funds, direct_admission as admission
from testnet12_tb1_edge_worker.direct_preflight import PERIOD, ready_floor


def split_cost(lanes):
    """Keep four owners and all 28 signed-payment shapes. Model two roots each."""
    current = funds.funding_rounds(lanes)
    chains = []
    total = 0
    for seat, lane in enumerate(lanes):
        root = lane['root']
        owner = lane['payer']
        tx = hash64(root['outpoint']['transactionId'])
        require(tx == lanes[0]['root']['outpoint']['transactionId']
                and root == funds.f.coin(tx, 41+seat, funds.OWNER_FLOAT, owner, 0)
                and len(lane['rows']) == 7
                and [r['stage'] for r in lane['rows'][:3]] == ['join','registration','ready'],
                'expected four full W13 owner floats and the two-Job inventory')
        # Keep small binding output in the fourth round, away from the
        # four simultaneous Ready outputs. Each path spends confirmed change.
        rest = sorted(lane['rows'][3:], key=lambda r:r['stage']=='modelBinding')
        for index, rows in [(41+seat, lane['rows'][:3]), (49+seat, rest)]:
            source = funds.f.coin(tx, index, funds.OWNER_FLOAT//2, owner, 0)
            chain = dict(payer=owner, root=source, rows=[])
            chains.append(chain)
            for row in rows:
                payment = dict(row, source=source['outpoint'])
                payment.update(funds._transfer(source,owner,payment))
                chain['rows'].append(payment)
                total += payment['allocationTargetSompi'] + payment['feeSompi']
                source = funds.f.coin(payment['transactionId'], 1, payment['changeSompi'], owner, 0)
            total += source['utxoEntry']['amount']
    require(total == 4*funds.OWNER_FLOAT, 'owner balance mismatch')
    return current, funds._price_chains(chains)


def compare(book):
    funds._paired_rows(book)
    old, split = split_cost(book['lanes'])
    meta = book['admission']
    interval = unsigned(meta['heartbeatIntervalMs'])
    require(interval == 120_000, 'unexpected Heartbeat interval')
    results = []
    for name, rounds, full in [('W13', old, meta['allocationFromDaa']+4),
                               ('splitOnly', split, meta['allocationFromDaa']+4),
                               ('splitAndGroupedFences', split, 9)]:
        # Earliest opening consistent with the five parent/child pairs.
        # Full=9 is a hypothesis, not a replacement for native validation.
        opening = max(full+1, rounds[-1]['childDaa']+2)
        if name != 'splitAndGroupedFences':
            opening = max(opening, meta['serviceFromDaa'])
        window = dict(meta, bindingFromDaa=opening-2, serviceFromDaa=opening, allocationFromDaa=full-4)
        binding, capital = admission.window(window, opening, meta['deadlineExclusive'])
        market = capital+2
        role = market+1
        results.append(dict(scenario=name, fullDaa=full, fundingDaa=rounds[-1]['childDaa'],
                            bindingParentDaa=binding, enrollmentParentDaa=opening, capitalChildDaa=capital,
                            marketDaa=market, roleDaa=role, earliestStableParentDaa=role+1,
                            marketMinimumMs=market*interval, stableParentMinimumMs=(role+1)*interval))
    return dict(scenarios=results, currentRounds=old, splitRounds=split,
                # Two phase offsets in a 600 s cycle, signed floor not binding.
                readyDelayConsensusMs=[ready_floor(0, offset, 0)['minimumConsensusDelayMs']
                                       for offset in (PERIOD-1, 0)],
                measured=False, launchAuthorized=False, signingAuthorized=False)


if __name__ == '__main__':
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('book', type=Path)
    parser.add_argument('sha256')
    args = parser.parse_args()
    with args.book.open('rb') as stream:
        raw = stream.read((4<<20)+1)
    require(len(raw)<=4<<20 and sha256(raw).hexdigest()==args.sha256,'wrong owner book')
    print(json.dumps(compare(json.loads(raw,object_pairs_hook=unique)),indent=2))

"""Verify registered SmolLM2 Final, award and accepted POSITION order identities on four nodes.

The buy and sell must name the awarded miner bond. --end is a selected child
committing a state at or after both acceptances. This verifies accepted order
IDs and their terms. A refunded order or unpaid sale still requires separate
balance-delta and coinbase settlement evidence before reporting a filled trade.
"""
import argparse
from contextlib import closing, ExitStack
import json
from pathlib import Path
import subprocess

from misaka_wrpc_json import WsRpc
from palw_devnet_spent import pinned_carriage
from palw_fleet_pin import observe
from protected_claim_observation import block_read, hash64, require
from protected_registration_workflow import write_new
from t12_paid_final import collect as collect_final

SMOL = 'f7e457115a244e9f0cfa795817197e6c03198d823824c4e37b6d90253d1f35386d71854af75523c6fa97660a999f8996451eb9bedc07de93e0467e7a27b74370'


def selected_orders(rpc, final, end, txids, maximum):
    """Bound the selected interval at the fixed end even if the live sink advances."""
    chain, seen, events = [final], {final}, {}
    while chain[-1] != end:
        page = rpc.call('getVirtualChainFromBlock', {'startHash':chain[-1], 'includeAcceptedTransactionIds':True,
                                                     'minConfirmationCount':None})
        require(not page['removedChainBlockHashes'], 'Final or cursor left the selected chain')
        added = page['addedChainBlockHashes']
        require(added, 'selected end unavailable on this branch')
        if end in added:
            added = added[:added.index(end)+1]
        require(len(chain)-1+len(added) <= maximum, 'series exceeds the operator scan bound')
        included = set(added)
        require(len(included) == len(added) and seen.isdisjoint(included), 'repeated selected block')
        for row in page['acceptedTransactionIds']:
            accepting = row['acceptingBlockHash']
            if accepting not in included:
                continue
            for txid in row['acceptedTransactionIds']:
                if txid in txids:
                    require(txid not in events, 'order accepted twice')
                    events[txid] = accepting
        chain.extend(added)
        seen.update(included)
    require(set(events) == set(txids), 'order lacks accepted-transaction evidence on the selected interval')
    return chain, events


def collect(args, peers):
    require(args.buy_tx != args.sell_tx, 'buy and sell require distinct transaction IDs')
    args.output.mkdir(parents=True, exist_ok=False)
    final = collect_final(peers,args.final_child,args.claim,args.marker,args.attempt,args.fixture,args.output/'final')
    claim = final['final']
    require(claim['winner']['model'] == SMOL, 'Final is for another model')
    first = observe(peers,args.end)
    checkpoint = first['checkpoint']
    require(checkpoint['genesis'] == final['fleet']['checkpoint']['genesis'], 'award is on another network')
    carriage_path = args.output/'terminal-state.borsh'
    with carriage_path.open('xb') as output:
        carriage = pinned_carriage(peers[0],args.end,output)
    require((carriage['parent'],carriage['root']) == (checkpoint['parent'],checkpoint['parentStateRoot']),
            'terminal carriage differs from checkpoint')
    for peer in peers[1:]:
        require(pinned_carriage(peer,args.end) == carriage, 'terminal state differs among four nodes')
    views = {}
    for side in ('buy','sell'):
        body_hash = getattr(args,side+'_source')
        txid = getattr(args,side+'_tx')
        source = args.output/(side+'-source.json')
        write_new(source,block_read(peers[0],body_hash,True))
        result = json.loads(subprocess.check_output([
            str(args.fixture.resolve(strict=True)), '--read-t12-position','-','testnet-12',str(carriage_path),
            carriage['parent'],carriage['root'],checkpoint['palwCommitment'],args.claim,args.attempt,claim['payout'],
            str(source),txid,side]))
        require(result['model'] == SMOL and result['claim'] == args.claim and result['attempt'] == args.attempt
                and result['reservation'] == claim['reservation'] and result['bondPayout'] == claim['payout']
                and result['minerBondTx'] == claim['minerBond']['transactionId'] and result['minerBondIndex'] == claim['minerBond']['index']
                and result['order']['sourceBlock'] == body_hash and result['order']['txid'] == txid
                and result['order']['side'] == side and result['committedRoot'] == checkpoint['palwCommitment'],
                'POSITION evidence differs from the Final or order')
        views[side] = result
    require({k:v for k,v in views['buy'].items() if k != 'order'} ==
            {k:v for k,v in views['sell'].items() if k != 'order'}, 'different terminal award or state')
    state = views['buy']
    agreed = None
    for peer in peers:
        chain, events = selected_orders(peer,claim['finalBlock'],args.end,[args.buy_tx,args.sell_tx],args.max_blocks)
        rank = {block:i for i,block in enumerate(chain)}
        require(len(chain)>1 and chain[1] == args.final_child, 'Final commitment no longer selected')
        source, award, market = state['awardSource'], state['awardBlock'], state['marketTerminal']
        require(all(b in rank for b in (source,award,market)), 'award or market settlement outside Final lineage')
        require(rank[source]+1 == rank[award] <= rank[market] < rank[events[args.buy_tx]]
                < rank[events[args.sell_tx]] < rank[args.end], 'award, allocation or accepted order out of sequence')
        for side in ('buy','sell'):
            tx_source = views[side]['order']['sourceBlock']
            accepting = events[views[side]['order']['txid']]
            require(tx_source in rank and rank[tx_source]+1 == rank[accepting],
                    'source body must be the selected parent of the accepting block')
        require(agreed is None or agreed == (chain,events), 'four nodes disagree on selected series or acceptances')
        agreed = chain, events
    last = observe(peers,args.end)
    require(first['checkpoint'] == last['checkpoint'] and
            [(n['peer'],n['importEpoch']) for n in first['nodes']] == [(n['peer'],n['importEpoch']) for n in last['nodes']],
            'terminal checkpoint or import generation changed')
    result = dict(final=claim, awardAndPositions={k:v for k,v in state.items() if k != 'order'},
                  acceptedOrders={side:dict(views[side]['order'],acceptingBlock=agreed[1][views[side]['order']['txid']])
                                  for side in ('buy','sell')}, fleet=last)
    write_new(args.output/'order-series.json',result)
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--ports',type=int,nargs=4,required=True)
    parser.add_argument('--fixture',type=Path,required=True)
    parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--max-blocks',type=int,default=4096)
    parser.add_argument('--attempt',required=True)
    for field in ('claim','marker','final-child','end','buy-source','buy-tx','sell-source','sell-tx'):
        parser.add_argument('--'+field,type=hash64,required=True)
    args = parser.parse_args()
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=p,timeout=90))) for p in args.ports]
        print(json.dumps(collect(args,peers),indent=2))

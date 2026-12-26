"""Read a bounded selected-parent interval on local Devnet peers (RFC-0014 §9.1).

This audits declared own subsidy, not fees, actual payouts or authenticated
SCHEDULE time. Header time must never be converted into a mining opportunity.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import json
from pathlib import Path
import re
import sys

sys.path.append(str(Path(__file__).resolve().parents[1] / "drills"))
from misaka_wrpc_json import WsRpc

HEARTBEAT = 8  # pow_layer0::POW_ALGO_ID_HEARTBEAT_V1
HASH = re.compile('[0-9a-f]{128}')


def check(ok, message):
    if not ok:
        raise ValueError(message)


def selected(peer, block_id):
    check(HASH.fullmatch(block_id), 'bad block id')
    block = peer.call('getBlock', dict(hash=block_id, includeTransactions=True))['block']
    h, v = block['header'], block['verboseData']
    check(h['hash'] == v['hash'] == block_id and v['isChainBlock'] is True
          and v['isHeaderOnly'] is False, 'not selected or missing body')
    parent = v['selectedParentHash']
    check(HASH.fullmatch(parent) and parent != block_id and parent in h['parentsByLevel'][0],
          'missing direct selected parent')
    blue, daa, stamp, algo = (h[k] for k in ('blueScore', 'daaScore', 'timestamp', 'powAlgoId'))
    check(all(type(x) is int and 0 <= x < 2**64 for x in (blue, daa, stamp, algo)), 'bad header')
    # CoinbaseManager::deserialize_coinbase_payload starts with two LE u64s.
    payload = block['transactions'][0]['payload']
    check(len(payload) >= 38 and len(payload) % 2 == 0 and re.fullmatch('[0-9a-f]+', payload), 'bad coinbase')
    prefix = bytes.fromhex(payload[:32])
    check(int.from_bytes(prefix[:8], 'little') == blue, 'coinbase Blue mismatch')
    subsidy = int.from_bytes(prefix[8:], 'little')
    check(algo != HEARTBEAT or subsidy == 0, 'nonzero Devnet heartbeat subsidy')
    return dict(block=block_id, parent=parent, blue=blue, daa=daa, header_ms=stamp,
                algo=algo, declared_subsidy=subsidy)


def interval(port, count, anchor=None):
    with closing(WsRpc(port=port)) as peer:
        info = peer.call('getBlockDagInfo')
        check(re.fullmatch(r'devnet(-[0-9]+)?', info['network']), 'requires local Devnet')
        if anchor is None:
            anchor = info['sink']
            # Avoid requiring peers to observe a moving sink simultaneously.
            for _ in range(3):
                anchor = selected(peer, anchor)['parent']
        rows = [selected(peer, anchor)]
        for _ in range(count):
            rows.append(selected(peer, rows[-1]['parent']))
        check(selected(peer, anchor) == rows[0], 'anchor left selected chain')
        return info['network'], rows[::-1]


def summarize(rows):
    check(len(rows) >= 2 and len({r['block'] for r in rows}) == len(rows), 'short or repeated interval')
    for p, c in zip(rows, rows[1:]):
        check(c['parent'] == p['block'] and c['blue'] > p['blue'] and c['daa'] >= p['daa'],
              'disconnected or regressing selected edge')
    children = rows[1:]
    hb = [c for c in children if c['algo'] == HEARTBEAT]
    return dict(selected_edges=len(children), heartbeat_children=len(hb),
                heartbeat_declared_subsidy=sum(c['declared_subsidy'] for c in hb),
                unchanged_daa_edges=sum(p['daa'] == c['daa'] for p, c in zip(rows, children)),
                daa_delta=rows[-1]['daa'] - rows[0]['daa'],
                header_span_ms=rows[-1]['header_ms'] - rows[0]['header_ms'],
                schedule_elapsed_ms=None, authenticated_work=None, actual_issuance=None)


def audit(ports, count):
    check(1 <= count <= 256 and 2 <= len(ports) <= 16 and len(set(ports)) == len(ports)
          and all(0 < p <= 65535 for p in ports), 'invalid ports or edge count')
    network, rows = interval(ports[0], count)
    anchor = rows[-1]['block']
    with ThreadPoolExecutor(max_workers=4) as pool:
        for observed in pool.map(lambda p: interval(p, count, anchor), ports[1:]):
            check(observed == (network, rows), 'peer disagreement on pinned interval')
    return dict(network=network, ports=ports, summary=summarize(rows), rows=rows)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--edges', type=int, default=24)
    parser.add_argument('ports', type=int, nargs='+')
    args = parser.parse_args()
    print(json.dumps(audit(args.ports, args.edges), indent=2))

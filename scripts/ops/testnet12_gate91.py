"""Offline T12-MINER-002. Recheck the 41 submissions and their 32 merge points.

A block opens its parent's state. It says nothing about the view at inference
start. Historical signing keys come from the earlier four-peer bond capture.
"""
import argparse
from collections import Counter
import gzip
from hashlib import sha256
import json
from pathlib import Path

from testnet12_audit_fixtures import read_pinned, require
from testnet12_epoch35_fees import digest
from testnet12_parent46 import ROOT_OFFSETS, check_parent, class_inventory, header_bytes, job_ticket, keyed
from testnet12_parent46_signatures import verify_witness
from testnet12_resume_observations import PEERS

PINS = {
    'source.json': '21c53c4dc975c52650909905f7813dc199346a35803121705c6d49e617438a24',
    'picked.gz': '3c51f37801d0f921d2e4f3f99328866585d24e36c95af54c1efe0af87826082f',
    'records.gz': '56bf318eb54d4a704ecd3fa44b7ff4417d21332d7c381feab3c26c0af4b8d5f6',
    'links.json': 'a349b432d88c828302b64e8da8ae3db7e3121afff16868d0fe4d539f526bfbf1',
    'records.json': 'd45446e28f712e2244b7aa2a608117f531e1ba21911ae0c850c7d64b42c54494',
    'checked.json': '989490a11e08071ed962a91f52c30cc89aaf5e7ffd3a41cf3f169a2b4b2caf54',
}
CUT = 24618


def load(root):
    folder = root / 'fence-1235'
    data = {}
    for name, pin in PINS.items():
        raw = (folder / 'gate91' / name).read_bytes()
        require(sha256(raw).hexdigest() == pin, 'changed gate91 input ' + name)
        data[name] = json.loads(gzip.decompress(raw) if name.endswith('.gz') else raw)
    data['auth'] = read_pinned(folder / 'auth90/result.json', '6782c261cfd0d3642cf887de3d88cc79dd934ae7fd5206901b45adc78a612308')
    data['keys'] = read_pinned(root / 'parent46/bond.json', '0f8f28effdd232c2b42a5859732bb35548cdbabdfdd534cd8cb2b9cb7a16e917')
    return data


def merge_rows(blocks):
    rows = []
    for b in blocks:
        h, v = b['header'], b['verboseData']
        parent = v['selectedParentHash']
        blue, red = v['mergeSetBluesHashes'], v['mergeSetRedsHashes']
        require(v['isChainBlock'] is True and v['hash'] == h['hash'] and parent in h['parentsByLevel'][0]
                and len(set(blue + red)) == len(blue) + len(red), 'invalid merge')
        rows.append([h, True, parent, blue, red])
    require(len(rows) == len({h['hash'] for h, *_ in rows}) == 32, 'wrong selected blocks')
    return rows


def fleet(data, merges):
    keys = data['keys']['b']['bond']
    records, links = data['records.json'], data['links.json']
    require(records.keys() == links.keys() == data['keys'].keys() == PEERS.keys() and len(keys) == 2, 'peer set')
    record_digest, merge_digest = digest(data['records.gz']), digest(merges)
    for peer, unit in PEERS.items():
        rec, link, prior = records[peer], links[peer], data['keys'][peer]
        profile = link['profile']
        require(rec['unit'] == link['unit'] == prior['unit'] == unit and prior['bond'] == keys
                and rec['n'] == len(data['records.gz']) == 105 and rec['digest'] == record_digest
                and link['n'] == 32 and link['digest'] == merge_digest, 'peer evidence mismatch')
        version = profile['ver']
        require(version['binary'] == '145099f419dcf57e74d34d84bc2fb0c23a0a0e4899b79007f63b1def8572d05a'
                and version['profile'] == '39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9'
                and 22760 in profile['fence'] and profile['cut'] == profile['gov'] == CUT, 'wrong admission profile')
    return keys


def check_aux(reply, roots, models, expected, heartbeat):
    h, state = reply['header'], bytes(reply['statePreimage'])
    block = keyed(b'BlockHash64', header_bytes(h, False, heartbeat=heartbeat)).hex()
    parent, daa = state[-88:-24].hex(), int.from_bytes(state[-24:-16], 'little')
    require(block == h['hash'] and parent in h['parentsByLevel'][0] and CUT <= daa <= h['daaScore'],
            'parent identity or protocol cut')
    witness = dict(parent=parent, daa=h['daaScore'], aux=roots['aux'],
                   rows=sum(row['key'][0] == 212 for row in reply['rows']))
    require(expected == witness, 'different parent report')
    # This capture shares the same fixed state layout and work rates as parent46.
    report = dict(witness, root=h['palwStateRoot'], work=[355649611200] * 2, onChain=None)
    check_parent(reply, block, report, roots, models, None)
    return parent, daa


def check_attempt(h, row, classes, keys):
    raw = bytes(h['palwCommitment'])
    model = row['classId']
    entry = classes[model]
    require(row['stateRoot'] == h['palwStateRoot'] and row['daa'] == h['daaScore']
            and row['status'] == 'Active' and row['tag'] == 0 and len(entry) == 92 and entry[72] == 1
            and entry[81:91] == bytes(10) and entry[:64] == raw[2926:2990] == bytes.fromhex(row['artifact']),
            'class or artifact mismatch')
    bond = raw[198:262].hex() + ':' + str(int.from_bytes(raw[262:266], 'little'))
    require(bond in keys, 'missing historical bond')
    verify_witness(raw, keys[bond], row['claim'], model, bond)
    anchor, _ = job_ticket(h)
    return anchor, bond


def verify(data):
    source = data['source.json']
    require(source['commit'] == '2b67d21d62e08d232139eed1afa4c9e1469e9e29', 'wrong public revision')
    merges = merge_rows(data['picked.gz'])
    keys = fleet(data, merges)
    attempts = {r['hash']: r for r in data['auth']}
    selected = {h['hash']: h for h, *_ in merges}
    models = {r['classId'] for r in attempts.values()}
    require(len(models) == 2 and len(attempts) == len(data['auth']) == 41
            and len({r['claim'] for r in data['auth']}) == 41 and not attempts.keys() & selected.keys(), 'submission coverage')
    checked = data['checked.json']
    require(checked['proofs'].keys() == attempts.keys() | selected.keys(), 'parent coverage')
    replies = data['records.gz']
    first = bytes(replies[0]['statePreimage'])
    roots = {k: first[i:i+64].hex() for k, i in ROOT_OFFSETS.items()}
    require(roots['alg'] == checked['classesRoot'] and all(r['classesRoot'] == roots['alg'] for r in attempts.values()),
            'different inventory roots')
    inventories, parents, states = {}, {}, {}
    for reply in replies:
        block, h = reply['blockHash'], reply['header']
        if block in selected:
            require(h == selected[block], 'different selected header')
        if reply['collection'] == 'classes':
            require(block in selected and block not in inventories, 'class coverage')
            inventories[block] = class_inventory(reply, roots)
        else:
            require(block in checked['proofs'] and block not in parents, 'duplicate or foreign authority opening')
            parent, daa = check_aux(reply, roots, models, checked['proofs'][block], block in selected)
            point = (daa, h['palwStateRoot'])
            require(states.setdefault(parent, point) == point, 'inconsistent state at repeated parent')
            parents[block] = (parent, daa, h)
    require(inventories.keys() == selected.keys() and parents.keys() == checked['proofs'].keys(), 'incomplete openings')
    jobs, bonds, rows = set(), set(), []
    for block, row in attempts.items():
        parent, daa, h = parents[block]
        require((parent, daa) == (row['parent'], row['parentDaa']), 'wrong attempt parent')
        matches = [m for m in merges if block in m[3] or block in m[4]]
        require(len(matches) == 1, 'ambiguous merge membership')
        header, _, merge_parent, blues, _ = matches[0]
        merge = header['hash']
        require(parents[merge][0] == merge_parent, 'wrong merge parent')
        anchor, bond = check_attempt(h, row, inventories[merge], keys)
        jobs.add(anchor)
        bonds.add(bond)
        rows.append(dict(attempt=block, num=row['num'], host=row['host'], source=parent,
                         merge=merge, parent=merge_parent, daa=header['daaScore'], color='Blue' if block in blues else 'Red'))
    require(rows == checked['result'] and {r['merge'] for r in rows} == selected.keys() and bonds == keys.keys(),
            'merge, order or signing key coverage')
    return dict(publicCommit=source['commit'], peers=len(PEERS), models=len(models), signatures=len(attempts), distinctAnchors=len(jobs),
                mergeBlocks=len(selected), mergeColors=dict(Counter(r['color'] for r in rows)),
                distinctParentBlocks=len(states), changedParent=sum(r['source'] != r['parent'] for r in rows),
                postCutOpeningsWithoutMiningAuthority=len(parents), commonAdmissionDaa=22760, contractCut=CUT,
                firstDaa=min(h['daaScore'] for _, _, h in parents.values()), lastDaa=max(h['daaScore'] for _, _, h in parents.values()),
                miningPermissionAtInferenceStart=None, bondEligibilityAtSubmission=None, claimAccepted=None,
                releaseQualification=False)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('root', type=Path)
    print(json.dumps(verify(load(parser.parse_args().root)), sort_keys=True))

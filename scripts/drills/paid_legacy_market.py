"""Seed the 2M genesis line from the isolated v9 drill's unspent main-wallet output.

Set legacy_market_seed_cap_sompi on the paid job. The native builder signs the
opening minimum in force, up to that cap. The separate service, 8K retirement
and Qwen award never spend this output. No production wallet is accepted.
"""
from types import SimpleNamespace

from check_moe3_award import read_state
from paid_moe3_source import publish
from protected_claim_observation import block_read, chain_read, hash64, require
from rfc12_acceptance_observe import rfc12_state_value


def apply(paid, peers, reader, config, directory, advance):
    cap = paid.job['legacy_market_seed_cap_sompi']
    require(type(cap) is int and 0 < cap < 2**64, 'positive integer legacy seed budget required')
    args = SimpleNamespace(reader=reader, config=config, profile='fow1-paid-qf1-v1')

    def tip():
        paid.check()
        tips = {peer.call('getBlockDagInfo')['sink'] for peer in peers}
        require(len(peers) == 3 and len(tips) == 1, 'legacy market requires three peers at one tip')
        return hash64(tips.pop())

    parent = tip()
    _, before = read_state(args, peers, parent, '--read-legacy-market', [])
    point = before['main']
    outpoint = f"{point['transactionId']}:{point['index']}"
    require(not before['present'] and 0 < before['openingSompi'] <= cap, 'fresh market or authorized seed missing')
    expected = dict(amount=before['amount'], scriptPublicKey=before['script'], isCoinbase=before['coinbase'],
                    blockDaaScore=before['daa'])
    for peer in peers:
        row = rfc12_state_value(peer, [outpoint])
        require(row['virtualSelectedParent'] == parent and row['pointStates'][outpoint] == expected,
                'drill main-wallet funding is spent or differs from genesis')
    _, built = read_state(args, peers, parent, '--build-legacy-market', [str(cap), str(paid.job['fee_cap'])])
    tx = built['transaction']
    require(len(tx['inputs']) == 1 and tx['inputs'][0]['previousOutpoint'] == point and len(tx['outputs']) == 2,
            'unexpected legacy seed funding or output count')
    sink, change = tx['outputs']
    require(built['model'] == before['model'] and sink['value'] == built['amount'] == before['openingSompi']
            and change['scriptPublicKey'] == expected['scriptPublicKey']
            and 0 < expected['amount'] - sink['value'] - change['value'] == built['fee'] <= paid.job['fee_cap'],
            'seed, change or authorized fee differs')
    require(tip() == parent, 'legacy seed parent moved')
    txid = peers[0].call('submitTransaction', dict(transaction=tx, allowOrphan=False))['transactionId']
    require(hash64(txid) == built['id'], 'unexpected seed id')
    advance(txid)
    block = tip()
    for peer in peers:
        body = block_read(peer, block, transactions=True)
        require(body['verboseData']['selectedParentHash'] == parent and any(
            t['verboseData']['transactionId'] == txid and t['payload'] == tx['payload'] for t in body['transactions']),
            'seed absent from its expected block')
    advance(None)
    child = tip()
    for peer in peers:
        accepted = chain_read(peer, block, 1, tip=child)['acceptedTransactionIds']
        require(any(row['acceptingBlockHash'] == child and row['acceptedTransactionIds'].count(txid) == 1 for row in accepted),
                'seed carrier not accepted')
    _, after = read_state(args, peers, child, '--read-legacy-market', [])
    require(after['present'] and after['model'] == before['model'] and after['seedSompi'] == built['amount'],
            'legacy market lacks the funded opening in its committed row')
    publish(directory / 'legacy-market.json', dict(model=before['model'], input=outpoint, amount=built['amount'], fee=built['fee'],
                                                    parent=parent, block=block, accepted=child, transaction=txid, state=after))

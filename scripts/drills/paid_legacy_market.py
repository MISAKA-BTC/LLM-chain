"""Seed the 2M genesis line from the isolated v9 drill's unspent main-wallet output.

Set legacy_market_seed_cap_sompi on the paid job. The native builder signs the
opening minimum in force, up to that cap. The separate service, 8K retirement
and Qwen award never spend this output. No production wallet is accepted.
"""
from types import SimpleNamespace

from check_moe3_award import read_state
from paid_moe3_source import publish
from paid_qf1_run import published_ids
from protected_claim_observation import block_read, chain_read, hash64, require
from rfc12_acceptance_observe import rfc12_state_value


def common_tip(paid, peers):
    paid.check()
    tips = {peer.call('getBlockDagInfo')['sink'] for peer in peers}
    require(len(peers) == 3 and len(tips) == 1, 'legacy market requires three peers at one tip')
    return hash64(tips.pop())


def preflight(paid, peers, reader, config):
    cap = paid.job['legacy_market_seed_cap_sompi']
    require(type(cap) is int and 0 < cap < 2**64, 'positive integer legacy seed budget required')
    args = SimpleNamespace(reader=reader, config=config, profile='fow1-paid-qf1-v1')
    parent = common_tip(paid, peers)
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
    require(expected['amount'] > before['openingSompi'], 'legacy market input cannot cover opening and fee')
    return parent, before


def apply(paid, peers, reader, config, directory, advance):
    parent, before = preflight(paid, peers, reader, config)
    cap = paid.job['legacy_market_seed_cap_sompi']
    args = SimpleNamespace(reader=reader, config=config, profile='fow1-paid-qf1-v1')
    point = before['main']
    outpoint = f"{point['transactionId']}:{point['index']}"
    _, built = read_state(args, peers, parent, '--build-legacy-market', [str(cap), str(paid.job['fee_cap'])])
    tx = built['transaction']
    require(len(tx['inputs']) == 1 and tx['inputs'][0]['previousOutpoint'] == point and len(tx['outputs']) == 2,
            'unexpected legacy seed funding or output count')
    sink, change = tx['outputs']
    require(built['model'] == before['model'] and sink['value'] == built['amount'] == before['openingSompi']
            and change['scriptPublicKey'] == before['script']
            and 0 < before['amount'] - sink['value'] - change['value'] == built['fee'] <= paid.job['fee_cap'],
            'seed, change or authorized fee differs')
    require(common_tip(paid, peers) == parent, 'legacy seed parent moved')
    txid = peers[0].call('submitTransaction', dict(transaction=tx, allowOrphan=False))['transactionId']
    require(hash64(txid) == built['id'], 'unexpected seed id')
    advance(txid)
    block = common_tip(paid, peers)
    for peer in peers:
        body = block_read(peer, block, transactions=True)
        require(body['verboseData']['selectedParentHash'] == parent
                and published_ids([tx], body['transactions']) == [txid], 'signed seed absent from its expected block')
    advance(None)
    accepting = common_tip(paid, peers)
    for peer in peers:
        path = chain_read(peer, block, 1, tip=accepting)
        matches = [row['acceptingBlockHash'] for row in path['acceptedTransactionIds']
                   for accepted in row['acceptedTransactionIds'] if accepted == txid]
        require(path['addedChainBlockHashes'] == [accepting] and matches == [accepting], 'seed carrier not accepted once')
    before_cut, unseeded = read_state(args, peers, accepting, '--read-legacy-market', [])
    require(before_cut['parent'] == block and unseeded['model'] == before['model'] and not unseeded['present'],
            'legacy market already present before seed acceptance')
    # ModelSeed folds from the accepting block's mergeset acceptance data.
    # Its immediate selected child is the first header committing the resulting row.
    advance(None)
    child = common_tip(paid, peers)
    cut, after = read_state(args, peers, child, '--read-legacy-market', [])
    require(cut['parent'] == accepting and after['present'] and after['model'] == before['model']
            and after['seedSompi'] == built['amount'], 'legacy market lacks the funded opening at acceptance')
    publish(directory / 'legacy-market.json', dict(model=before['model'], input=outpoint, amount=built['amount'], fee=built['fee'],
                                                    parent=parent, block=block, accepted=accepting, selectedChild=child,
                                                    transaction=txid, state=after))

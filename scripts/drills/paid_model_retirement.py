"""Apply one distinct model's authorized BFT retirement on the three live paid peers.

paid job legacy_retirement names model (a Hash64 or 'genesis-qwen25-a16-8k'),
case_id (Hash64), and max_burn_sompi. The named genesis choice resolves and
checks the 8K class and artifact in the actual enrolled source ledger.
It uses the enrolled v9 fixture roster, split output 18 and its opening change, the
existing producer clock and the live signature journal. The paid award and
BASE0 model are excluded by the native signer.
"""
from paid_profiles import paid_profile
import json
from types import SimpleNamespace
from time import sleep

from check_moe3_award import read_state
from paid_moe3_source import publish
from protected_claim_observation import block_read, chain_read, hash64, require


def apply(paid, peers, reader, config, evidence, advance):
    options = paid.job['legacy_retirement']
    require(isinstance(options, dict) and set(options) == {'model', 'case_id', 'max_burn_sompi'}, 'invalid model retirement inputs')
    model = options['model']
    if model != 'genesis-qwen25-a16-8k':
        model = hash64(model)
    case = hash64(options['case_id'])
    amount = options['max_burn_sompi']
    require(type(amount) is int or isinstance(amount, str) and amount.isascii() and amount.isdecimal(), 'integer burn cap required')
    cap = int(amount)
    require(0 <= cap < 1 << 128 and int(case, 16) != 0, 'invalid retirement amount or case')
    split = json.loads((config / 'paid/split.json').read_bytes())
    split_id = hash64(split['id'])
    genesis = hash64(json.loads((evidence / 'result.json').read_text())['genesis'])
    clock = paid.work / 'clock'
    args = SimpleNamespace(reader=reader, config=config, profile=paid_profile(paid.job))

    def tip():
        paid.check()
        tips = [peer.call('getBlockDagInfo')['sink'] for peer in peers]
        require(len(tips) == 3 and len(set(tips)) == 1, 'retirement requires one agreed live tip')
        return hash64(tips[0])

    def measure(child):
        return read_state(args, peers, child, '--read-legacy-retirement', [model, case])[1]

    first = tip()
    before = measure(first)
    model = hash64(before['model'])
    require(before['poolLive'] and before['opening'] is None and before['terminal'] is None, 'expected fresh case and live model pool')
    stages = []
    publish(clock / 'retirement-fee-split.json', split)
    point = dict(transactionId=split_id, index=18)
    funding = split['transaction']['outputs'][18]
    for name in ('open', 'close'):
        parent = tip()
        request = dict(genesis=genesis, parent=parent, model=model, caseId=case, fee=point,
                       feeCap=paid.job['fee_cap'], maxBurnSompi=str(cap))
        packet = clock / ('retirement-' + name + '-packet.json')
        publish(clock / ('retirement-' + name + '-request.json'), request)
        while not packet.exists():
            paid.check()
            require(tip() == parent, 'selected retirement parent moved before signing')
            sleep(0.1)
        signed = json.loads(packet.read_bytes())
        require('error' not in signed, 'native retirement ' + name + ' refused: ' + str(signed.get('error')))
        require((signed['genesis'], signed['model'], signed['parent'], signed['caseId']) == (genesis, model, parent, case),
                'different retirement signature scope')
        tx = signed['transaction']
        require(len(tx['inputs']) == len(tx['outputs']) == 1 and tx['inputs'][0]['previousOutpoint'] == point
                and funding['scriptPublicKey'] == tx['outputs'][0]['scriptPublicKey']
                and 0 < funding['value'] - tx['outputs'][0]['value'] <= paid.job['fee_cap'],
                'retirement funding or fee differs')
        require(tip() == parent, 'retirement parent moved before submission')
        txid = peers[0].call('submitTransaction', {'transaction': tx, 'allowOrphan': False})['transactionId']
        require(hash64(txid) == signed['id'], 'submitted retirement id differs')
        advance(txid)
        carrying = tip()
        for peer in peers:
            block = block_read(peer, carrying, transactions=True)
            require(block['verboseData']['selectedParentHash'] == parent and any(
                entry['verboseData']['transactionId'] == txid and entry['payload'] == tx['payload'] for entry in block['transactions']),
                'retirement body does not select its authorized parent')
        advance(None)
        observed = tip()
        # An ordinary 8K turn can add its own acceptance child as well. Read
        # the first child of the retirement carrier, which commits its state.
        child = None
        for peer in peers:
            path = chain_read(peer, carrying, paid.job['max_blocks'], tip=observed)
            added = path['addedChainBlockHashes']
            require(added and (child is None or added[0] == child), 'peers disagree on retirement acceptance')
            child = added[0]
            require([row['acceptingBlockHash'] for row in path['acceptedTransactionIds']
                     for accepted in row['acceptedTransactionIds'] if accepted == txid] == [child],
                    'retirement carrier was not accepted once at its selected child')
        state = measure(child)
        if name == 'open':
            require(state['opening'] == carrying and state['terminal'] is None, 'case opening missing')
            point = dict(transactionId=txid, index=0)
            funding = tx['outputs'][0]
        else:
            require(state['terminal'] == carrying and not state['poolLive'] and state['quorum']
                    and int(state['burnedSompi']) <= cap, 'retirement differs from authorized settlement')
        stages.append(dict(transaction=txid, parent=parent, block=carrying, selectedChild=child, state=state))
    publish(evidence / 'live-retirement.json', dict(model=model, caseId=case, stages=stages))

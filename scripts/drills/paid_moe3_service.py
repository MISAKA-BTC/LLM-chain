"""Authorize the paid drill's next BFT service period across the live registered peers."""
from paid_profiles import paid_profile
import json
import subprocess
from tempfile import NamedTemporaryFile
from time import monotonic

from palw_devnet_spent import pinned_carriage
from protected_claim_observation import block_read, require


def authorize(paid, clients, generator, config, advance):
    def tip():
        paid.check()
        tips = {c.call('getBlockDagInfo')['sink'] for c in clients}
        require(len(tips) == 1, 'BFT service peers disagree on the selected parent')
        return tips.pop()

    def phase(command, selected, anchor):
        with NamedTemporaryFile(dir=paid.work) as stream:
            cut = pinned_carriage(clients[0], selected, stream)
            stream.flush()
            require(all(cut == pinned_carriage(c, selected) for c in clients[1:]), 'BFT service carriage differs')
            header = block_read(clients[0], selected)['header']
            call = [generator, command, config, paid_profile(paid.job), stream.name, cut['parent'], cut['root'],
                    header['palwStateRoot'], paid.job['artifact'], config / 'paid/split.json', str(paid.split_daa),
                    str(anchor), str(paid.job['fee_cap'])]
            return json.loads(subprocess.check_output(call, timeout=max(1, paid.deadline - monotonic())))

    selected = tip()
    header = block_read(clients[0], selected)['header']
    with NamedTemporaryFile(dir=paid.work, mode='w') as retained:
        json.dump(header, retained)
        retained.flush()
        built = phase('--paid-service', selected, retained.name)
    period_daa = built['periodDaa']
    period = header['daaScore'] // period_daa + 1
    require(tip() == selected, 'service parent changed during authorization')
    tx, = built['transactions']
    txid = clients[0].call('submitTransaction', dict(transaction=tx, allowOrphan=False))['transactionId']
    advance(txid)
    plan_block = tip()
    for peer in clients:
        block = block_read(peer, plan_block, transactions=True)
        require(block['verboseData']['selectedParentHash'] == selected and any(
            t['verboseData']['transactionId'] == txid and t['payload'] == tx['payload'] for t in block['transactions']),
            'BFT plan was not included at its authorized parent')
    advance(None)
    confirmed = phase('--paid-service-ready', tip(), period)
    require(confirmed['parent'] == selected and confirmed['periodDaa'] == period_daa, 'different BFT plan committed')
    first = period * period_daa
    while True:
        selected = tip()
        header_now = block_read(clients[0], selected)['header']
        require(header_now['blueScore'] - header['blueScore'] <= paid.job['max_blocks'], 'service period exceeded block budget')
        daa = header_now['daaScore']
        if daa >= first:
            require(daa + 1 < first + period_daa, 'too late to fund this BFT service period')
            break
        advance(None)
    return dict(period=period, firstDaa=first, lastDaa=first+period_daa-1, planBlock=plan_block, transactionId=txid,
                selectedParent=selected, plan=confirmed)

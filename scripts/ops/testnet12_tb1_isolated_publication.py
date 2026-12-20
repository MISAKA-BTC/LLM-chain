"""Read-only checks on funded first-generation VSS and Ready observations.

A template match is not selected acceptance. The caller supplies the native
verified assignment, seats, schedule, selected phase cuts and confirmed inputs.
No private keys or RPC submissions.
"""
from hashlib import sha3_512
import struct

from testnet12_tb1_isolated_holders import isolated, require, tb

PURPOSES = ('EXEC', 'PANEL', 'ROLE')


def inspect_publication(installed, generation, proposal, transaction, confirmed_by_bond, cuts, blue, daa, fee_cap):
    require(installed['network'] == 'devnet-1' and installed['build']['privateIntegrationConfig'] is True
            and installed['shortCourtProfile'] is False and installed['genesis'] != tb.GENESIS
            and installed['tb1Generation']['rules']['genesis'] == installed['genesis']
            and tb.uint(generation['generation']) == 1 and tb.uint(generation['keysRegistered']) == 4
            and generation['stage'] == 'AwaitingRoleFreeze', 'expected selected private initial duties')
    assignment = tb.digest(generation['assignment'], 64)
    require(any(assignment) and any(tb.digest(generation['authority'], 64)), 'empty assignment or authority')
    require(transaction['subnetworkId'] == '4b'+'00'*19
            and len(transaction['inputs']) == len(transaction['outputs']) == 1, 'expected one funded lifecycle carrier')
    raw = bytes.fromhex(transaction['payload'])
    if raw[:8] == b'TB1VSP03' and len(raw) >= 145+4627:
        phase = raw[144]
        require(phase < 3 and len(raw) == 145+4627+(136, 268, 0)[phase], 'unexpected public VSS phase or length')
        ref, cut = raw[8:72], raw[72:136]
        dealer, seat = struct.unpack_from('>II', raw, 136)
        if phase < 2:
            slot, = struct.unpack_from('>I', raw, 145)
            require(slot < 4 and (slot != seat if phase == 0 else dealer == seat), 'wrong complaint or reveal')
    elif raw[:8] == b'TB1RDY03' and len(raw) == 8+204+4627 and raw[8:12] == struct.pack('>I', 64):
        phase, ref, cut = 3, raw[12:76], raw[148:212]
        dealer, seat = struct.unpack_from('>II', raw, 76)
    else:
        raise ValueError('expected common Ready or public VSS packet')
    require(dealer < 4 and seat < 4, 'unknown dealer or Holder')
    rounds = {sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+assignment+struct.pack('<Q', i)).digest(): p
              for i, p in enumerate(PURPOSES)}
    require(ref in rounds, 'different assignment round')
    purpose = rounds[ref]
    schedule = proposal['rounds'][purpose]
    scores = schedule['vssAndFreezeBlue']
    limit = schedule['releaseFromDaa']
    if purpose != 'ROLE':
        limit = min(limit, proposal['rounds']['EXEC']['releaseFromDaa'])
    require(scores[phase] < tb.uint(blue) <= scores[phase+1] and tb.uint(daa) < limit
            and any(cut) and cuts.get(scores[phase]) == cut.hex(), 'different selected cut or expired phase')
    bond = proposal['seats'][seat]
    require(bond['index'] in confirmed_by_bond, 'missing confirmed source for this Holder')
    source = confirmed_by_bond[bond['index']]
    entry, point = source['utxoEntry'], source['outpoint']
    output = transaction['outputs'][0]
    require(bond['transactionId'] == installed['premineTxid'] and tb.uint(bond['index'], 32) < 8
            and isolated.canonical(point) == isolated.canonical(transaction['inputs'][0]['previousOutpoint'])
            and entry['isCoinbase'] is False and tb.uint(entry['blockDaaScore']) <= daa
            and output['scriptPublicKey'] == entry['scriptPublicKey'], 'wrong source or change')
    if point['transactionId'] == installed['premineTxid']:
        require(tb.uint(point['index'], 32) == 41+bond['index'], 'wrong reserved Holder input')
    else:
        require(any(tb.digest(point['transactionId'], 64)) and tb.uint(point['index'], 32) == 0
                and entry['blockDaaScore'] > 0, 'invalid confirmed change')
    amount = tb.uint(output['value'])
    fee = tb.uint(entry['amount'])-amount
    require(amount and 0 < fee <= tb.uint(fee_cap), 'wrong publication fee')
    return dict(purpose=purpose, phase=phase, dealer=dealer, seat=seat, bond=bond['index'],
                feeSompi=fee, cut=cut.hex(), changeSompi=amount)


def check_ready_cut(views, generation, proposal, purpose, selected, cuts):
    """Recount an isolated four-peer Ready observation. Never infer joint PREPARED."""
    require(len(views) == 4 and all(isolated.canonical(v) == isolated.canonical(views[0]) for v in views),
            'different Ready observations')
    require(purpose in PURPOSES and tb.uint(generation['generation']) == 1
            and tb.uint(generation['keysRegistered']) == 4, 'wrong initial duty')
    assignment = tb.digest(generation['assignment'], 64)
    ref = sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+assignment
                   +struct.pack('<Q', PURPOSES.index(purpose))).hexdigest()
    row = views[0]
    scores = proposal['rounds'][purpose]['vssAndFreezeBlue']
    require(any(assignment) and any(tb.digest(selected, 64)) and row['selectedTip'] == selected
            and row['purpose'] == purpose and row['roundRef'] == ref
            and any(tb.digest(row['readyCut'], 64)) and row['readyCut'] == cuts.get(scores[4])
            and len(row['dealers']) == 4, 'different Ready round or selected cut')
    qualified, counts = [], []
    for i, dealer in enumerate(row['dealers']):
        seats = [tb.uint(h, 32) for h in dealer['readyHolders']]
        require(tb.uint(dealer['dealer'], 32) == i and seats == sorted(set(seats))
                and all(h < 4 for h in seats), 'unexpected dealer or duplicate Ready seat')
        end = dealer['vssEnd']
        require(not seats or end is not None, 'counted a Ready seat without its VSS end')
        if end is not None:
            require(any(tb.digest(end['anchor'], 64)) and end['anchor'] == cuts.get(scores[3])
                    and any(tb.digest(end['transcriptRoot'], 64)), 'wrong VSS end')
        counts.append(len(seats))
        if len(seats) >= 3:
            qualified.append(i)
    require(isolated.canonical(qualified) == isolated.canonical(row['qualifiedDealers'])
            and row['dealerQuorumMet'] is (len(qualified) >= 3), 'inconsistent Ready quorum')
    return dict(purpose=purpose, readyHolders=counts, qualifiedDealers=qualified,
                dealerQuorumMet=len(qualified) >= 3, jointPreparationConfirmed=False)

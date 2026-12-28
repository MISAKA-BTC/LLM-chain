"""Unsigned T12 ordinary v3 Holder fee runway. No grants, reservations or signatures.

The caller verifies the four selected UTXO views and the EDGE-316 proposal.
This estimates sequential spending after each change is confirmed. It does not
prove concurrent input availability or that a packet will be included on time.
"""
from testnet12_public_fence_preflight import require, uint
from testnet12_tb1_holder_authority import tb
from testnet12_tb1_selected_funding import offer_minimum


def estimate(rounds):
    """Count each holder's own controls and allow it to carry all shared controls."""
    require(set(rounds) == {'EXEC', 'PANEL', 'ROLE'}, 'need all three purposes')
    review = tb.public_capacity_review(rounds, signature_bytes=tb.COMMON_SIGNATURE_BYTES)
    sizes = {}
    seat_actions = 0
    for row in review['publicVssStageEnvelopes']:
        count = row['maxDistinctRecords']
        require(uint(count) and count and count % 4 == 0, 'invalid four-seat VSS shape')
        seat_actions += count // 4
        sizes[row['stage']] = row['payloadBytesPerRecord']
    # funding/role.rs::names: three certificates per purpose and four
    # common controls, including the ballot. Price the larger release batch.
    sizes.update(freeze=tb.SHORT_FREEZE_BYTES,
                 batch=review['execOrPanelReleaseBatchPayloadBytes']['fourHoldersFourDealers'],
                 reference=review['certificateReferencePayloadBytes'],
                 joint=8+64, roleFreeze=8+64+164, start=tb.HANDOVER_BYTES,
                 ballot=tb.HANDOVER_BYTES,
                 key=8+tb.COMMON_KEY_BODY_BYTES+2*tb.COMMON_SIGNATURE_BYTES
                     +3*(tb.COMMON_KEY_BYTES+tb.COMMON_SIGNATURE_BYTES))
    costs = {key: tb.control_fee(n) for key, n in sizes.items()}
    shared = len(rounds)*3+4
    # The first four keys and the recovery have five separate, excluded inputs.
    return dict(perActionSompi=costs, seatPerGeneration=seat_actions,
                sharedPerGeneration=shared, successorKeys=6,
                actions=(seat_actions+shared)*7+6, feeCapSompi=max(costs.values()))


def bounds(required, amounts, approved_cap):
    """Bound turnover separately from actual fees. No pooling of dust across roots."""
    count, fee = required['actions'], required['feeCapSompi']
    require(uint(count) and 0 < count <= 131072 and uint(fee) and fee
            and uint(approved_cap) and fee <= approved_cap, 'invalid fee or action bound')
    minimum = offer_minimum(fee)
    require(amounts and len(amounts) <= count and all(uint(v) and v >= minimum for v in amounts),
            'root cannot cover one payment with relayable change')
    capacity = [1+(v-minimum)//fee for v in amounts]
    require(sum(capacity) >= count, 'insufficient confirmed-change runway')
    # Native change tracking may record the final output as well, even if
    # the next spend is never authorized. Count this in receipt limits.
    total = count * max(amounts)
    require(uint(total), 'cumulative input overflow')
    return dict(maximum_actions=count, maximum_fee_per_action_sompi=fee,
                maximum_total_fees_sompi=count*fee, maximum_reserved_input_sompi=total,
                confirmed_change=dict(maximum_depth=min(count, max(capacity)),
                                      maximum_outputs=count, maximum_total_sompi=total))

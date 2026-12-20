"""Assemble four local v4 Holder requests from a pinned MSKPDV02 inspection.

Only public keys enter this module. The caller must review the actual selected
assignment, money and archive settings separately before enabling the Holder.
"""
from hashlib import blake2b, sha256
import struct

import testnet12_tb1_isolated_rules as isolated

tb = isolated.tb
require = isolated.require
# MSKPDV02: magic, u32 revision, two u64 cuts, economics digest, salt commitment.
PLAN_START = 8 + 4 + 2*8 + 32 + 64
PLAN_LEN = 64 + 4*2592 + 11*8
KEY_WIDTH = 2592
BOND_START = PLAN_START + PLAN_LEN + KEY_WIDTH
# Native CommonDutyKeyBinding with the longer proposal envelope.
BINDING_LIMIT = 8 + 64*3 + 68 + 1 + KEY_WIDTH + 3*64 + 2*4627 + 3*(KEY_WIDTH+4627) + 64 + 8 + 400


def roster(manifest, summary, materials):
    """Take owner and operator from each exact genesis bond, never from its proposed worker."""
    require(type(manifest) is bytes and manifest.startswith(b'MSKPDV02')
            and summary['network'] == 'devnet-1' and summary['genesis'] != tb.GENESIS
            and summary['manifestSha256'] == sha256(manifest).hexdigest()
            and summary['bondCount'] == 8 and summary['shortCourtProfile'] is False
            and summary['capacityPolicy'] == tb.ADOPTED_STAGE_POLICY_ID, 'expected ordinary isolated MSKPDV02')
    require(len(materials) == 4 and all(type(i) is int and 0 <= i < 8 for i in materials),
            'expected exactly four distinct isolated bonds')
    seats, owners = [], {}
    for index in materials:
        offset = BOND_START + 2*KEY_WIDTH*index
        owner = manifest[offset:offset+KEY_WIDTH]
        operator = manifest[offset+KEY_WIDTH:offset+2*KEY_WIDTH]
        require(len(operator) == KEY_WIDTH and any(owner) and any(operator), 'incomplete genesis identity')
        owners[index] = blake2b(owner).hexdigest()
        op_id = blake2b(struct.pack('<Q', len(operator)) + operator,
                        key=b'misaka-palw/state-v2/operator-id/v1').hexdigest()
        seats.append(dict(index=index, transactionId=summary['premineTxid'], operator=op_id))
    seats.sort(key=lambda seat: seat['operator'])
    require(len(set(owners.values())) == 4 and len({s['operator'] for s in seats}) == 4, 'duplicated holder')
    return seats, owners


def prepare(manifest, before, after, predecessor, materials, proposal, role_terms):
    """Return ordered unsigned requests. No file I/O or signer access."""
    seats, owners = roster(manifest, before, materials)
    generation = after['tb1Generation']
    rules = generation['rules']
    isolated.compare(before, rules, after)
    require(rules['genesis'] == before['genesis'] and rules['prior_params'] == before['consensusParamsId']
            and rules['prior_schedule'] == before['consensusScheduleId']
            and before['recoveryDaa'] < rules['activation_daa'] <= proposal['validFromDaa']
            and before['predecessorPlan'] == predecessor['predecessorPlan']
            and all(predecessor[k] == before[k] for k in ('network', 'genesis', 'manifestSha256', 'consensusParamsId',
                                                           'consensusScheduleId', 'recoveryDaa', 'capacityPolicy')),
            'different predecessor, activation or effective generation')
    expected_rules = dict(baseConsensusParamsId=predecessor['predecessorParamsId'],
                          initialRecoveryActivationDaa=before['recoveryDaa'], commonRolesActivationDaa=before['recoveryDaa'],
                          stagePolicyId=before['capacityPolicy'])
    require(proposal['ruleset'] == expected_rules and proposal['seats'] == seats, 'different roster or ruleset')
    origin = manifest[PLAN_START:PLAN_START+PLAN_LEN]
    require(tb.hash_bytes('MISAKA/private/TB1/isolated-bootstrap/v1', origin).hex() == before['predecessorPlan'],
            'different plan')
    require(role_terms[:128] == tb.digest(proposal['suite'], 64) + tb.digest(generation['id'], 64)
            and len(role_terms) == 164 and tb.hash_bytes('MISAKA/TB1/common-role/terms/v1', role_terms).hex()
            == proposal['rounds']['ROLE']['freezePolicy'], 'different ROLE commitment')
    start, end, evidence, exposure, maximum = struct.unpack('<4QI', role_terms[128:])
    require(start == proposal['serviceUntilExclusive'] and start < end < evidence
            and exposure == proposal['exposureSompi'] and maximum == proposal['maxCandidates'] == 3300
            and rules['daa_after_start'][-1][-1] <= end-start
            and proposal['rounds']['ROLE']['deadlineExclusiveDaa'] <= start,
            'inconsistent service, retained evidence or exposure')
    service_end = tb.uint(end + 2*(end-start))
    evidence_end = tb.uint(evidence + 2*(end-start))
    body = tb.body_for(proposal, struct.unpack_from('<Q', origin, 64+4*KEY_WIDTH+48)[0],
                       genesis=before['genesis'], predecessor=before['predecessorPlan'])
    bindings = tb.paid_devnet_successor_key_bindings(seats, [materials[s['index']] for s in seats], before['genesis'])
    bound = body + b''.join(tb.digest(row['keyCommitment'], 64) for row in bindings)
    require(len(bound) == 1708, 'unexpected bound request size')
    common = dict(version=4, genesis=before['genesis'], consensus_params=after['consensusParamsId'],
                  consensus_schedule=after['consensusScheduleId'], profile=before['capacityPolicy'],
                  initial_assignment=tb.hash_bytes(tb.COMMON_RECOVERY_CONTEXT, body).hex(),
                  initial_authority=tb.hash_bytes(tb.KEY_BOUND_RECOVERY_CONTEXT, bound).hex(),
                  maximum_successor_generations=3, maximum_bindings=3, not_before_daa=proposal['validFromDaa'],
                  expires_daa=service_end, drain_until_daa=evidence_end, maximum_role_exposure_sompi=exposure,
                  maximum_signed_bytes=3*BINDING_LIMIT, maximum_retained_bytes=6*BINDING_LIMIT,
                  maximum_service_until_daa=service_end, maximum_evidence_until_daa=evidence_end)
    requests = {}
    for seat in seats:
        i = seat['index']
        material = materials[i]
        worker = blake2b(tb.digest(material['signingKeyHex'], KEY_WIDTH)).hexdigest()
        require(worker not in owners.values(), 'worker is also a bond owner')
        requests[i] = dict(common, owner=owners[i], worker=worker,
                           channels=[channel['commitment'] for channel in material['channels']])
    return requests


def local_settings(manifest, summary, materials, ports, *, total, live, payload):
    """Loopback transport and separate local archive roots. No spending authority."""
    seats, _ = roster(manifest, summary, materials)
    tb.paid_devnet_successor_key_bindings(seats, [materials[s['index']] for s in seats], summary['genesis'])
    require(set(ports) == set(materials) and len(set(ports.values())) == 4
            and all(0 < tb.uint(port, 16) for port in ports.values()), 'distinct local Holder ports required')
    require(0 < tb.uint(live) <= min(128, tb.uint(total)) and total <= 4096 and tb.uint(payload)
            and 2*live*payload < 2**64, 'invalid managed archive limits')
    endpoints = {m['endpointKey']: f'127.0.0.1:{ports[i]}' for i, m in materials.items()}
    return {
        i: {
            'successor-peers.json': dict(listen=endpoints[m['endpointKey']], endpoints=endpoints.copy()),
            'managed-court-archives-v1.json': dict(
                version=1, genesis=summary['genesis'], maximum_total_claims=total, maximum_live_claims=live,
                maximum_payload_bytes_per_claim=payload, pairs=[dict(directory='archive', backup='backup')]),
        } for i, m in materials.items()
    }

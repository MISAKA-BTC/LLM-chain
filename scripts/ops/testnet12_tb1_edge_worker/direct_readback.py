"""Check native W10 readback against the exact manifest before pricing an opportunity.

Only reads public bytes. No path from a projection to a signature or a grant.
"""
from hashlib import sha256, sha3_512
import struct

from paid_direct_genesis import RULES, STAGE, operator_id
from protected_claim_observation import hash64, require, unsigned


def readback(native, wire):
    require(len(wire) == 102246 and wire[:8] == b'MSKPDW10'
            and sha256(wire).hexdigest() == native['manifestSha256']
            and native['network'] == 'devnet-1' and native['bondCount'] == 8
            and 'recoveryDaa' not in native and 'predecessorPlan' not in native
            and not any(wire[188:10644]), 'expected the pinned W10 manifest without legacy rights')
    direct = native['tb1DirectService']
    config = wire[99814:]
    digest = sha3_512(b'MISAKA/TB1/direct/genesis/v1' + RULES + config).hexdigest()
    suffix, full, opened = struct.unpack_from('<IQQ',wire,8)
    require(struct.unpack_from('<HQ',config) == (1,1) and suffix == 1 and full == native['fullDaa']
            and opened == direct['openDaa'] and digest == direct['configuration']
            and RULES.hex() == direct['rulesId'] and native['capacityPolicy'] == STAGE.hex()
            and config[1850:1914] == STAGE, 'direct configuration differs from native Genesis')
    start, until, evidence, exposure, cap, maximum, faults, managed = struct.unpack_from('<5QIBB',config,1986)
    second, saved = struct.unpack_from('<QQ',config,2416)
    require(opened == struct.unpack_from('<Q',config,1978)[0] and 14 < full < opened < start < until < evidence
            and until < second < saved and maximum >= 8 and exposure and faults <= 1 and managed <= 1,
            'invalid direct term or exposure')
    seats = []
    for i in range(4):
        offset = 10 + 460*i
        index, = struct.unpack_from('<I',config,offset)
        fields = [config[j:j+64].hex() for j in range(offset+4,offset+452,64)]
        owner, operator, *keys, payer = fields
        fee, = struct.unpack_from('<Q',config,offset+452)
        bond = 10644 + 2592 + 5184*index
        require(index < 8 and owner == operator_id(wire[bond:bond+2592]).hex()
                and operator == operator_id(wire[bond+2592:bond+5184]).hex() and fee > 0,
                'registration does not match the Genesis bond')
        seats.append(dict(owner=owner,operator=operator,keys=keys,payer=payer,feeCapSompi=fee,
                          bond=dict(transactionId=hash64(native['premineTxid']),index=index)))
    require(len({s['bond']['index'] for s in seats}) == 4 and sum(s['feeCapSompi'] for s in seats) <= cap,
            'duplicate direct bond or excess seat fees')
    return dict(openDaa=opened,startUntilDaa=start,serviceUntilDaa=until,evidenceUntilDaa=evidence,
                successorUntilDaa=second,successorEvidenceUntilDaa=saved,exposureSompi=exposure,
                cumulativeCapSompi=cap,registrations=seats,faults=faults,commonManagement=bool(managed),
                generationDescriptor=config[2352:2416].hex())


def match(native, fixed, plan, candidate):
    direct = native['tb1DirectService']
    generation = native.get('tb1Generation',{})
    minimal = native.get('minimalGc2Activation',{})
    require('assignment' in direct and 'rules' in generation and 'firstExecV4Daa' not in generation
            and minimal.get('genesis') == native['genesis'] and minimal.get('publicDeployment') is False
            and direct.get('generationDescriptor') == fixed['generationDescriptor'],
            'missing installed direct generation or isolated MinimalGC2')
    rules = generation['rules']
    require(hash64(direct['assignment']) and hash64(direct['rolePolicy'])
            and rules['genesis'] == native['genesis'] and all(rules[k] is True for k in
            ('receipt_calendar','candidate_intent','bounded_role_controls','protected_key_intake','shared_job_capacity'))
            and unsigned(minimal['activationDaa']) <= unsigned(rules['activation_daa']) == unsigned(plan['activationDaa'])
            and plan['activationDaa'] < fixed['startUntilDaa'], 'inactive direct generation')
    require(all(unsigned(candidate[k]) == fixed[k] for k in
                ('openDaa','startUntilDaa','exposureSompi','cumulativeCapSompi'))
            and candidate['commonManagement'] is fixed['commonManagement'], 'different Genesis start contract')
    for proposed, actual in zip(candidate['registrations'],fixed['registrations'],strict=True):
        require(all(proposed[k] == value for k,value in actual.items()), 'seat, keys, fee cap or bond differ from Genesis')
    for edge in candidate['seatRegistrationEdges']:
        require(plan['opportunities'][unsigned(edge)]['daa'] >= plan['activationDaa'],
                'registration before the resident generation is active')
    span = fixed['successorUntilDaa'] - fixed['serviceUntilDaa']
    for i,term in enumerate(candidate['terms']):
        until = fixed['serviceUntilDaa'] + i*span
        evidence = fixed['evidenceUntilDaa'] if not i else fixed['successorEvidenceUntilDaa'] + (i-1)*span
        require(unsigned(term['serviceUntilDaa']) == until and unsigned(term['evidenceUntilDaa']) == evidence
                and (i or unsigned(term['faults']) == fixed['faults']), 'different service, evidence or fault bounds')

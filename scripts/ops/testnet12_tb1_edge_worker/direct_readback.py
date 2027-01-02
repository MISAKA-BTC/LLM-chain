"""Check native W10 readback against the exact manifest before pricing an opportunity.

Only reads public bytes. No path from a projection to a signature or a grant.
"""
from hashlib import sha256, sha3_512
import struct

from paid_direct_genesis import CONTROL_END, MAX_WIRE, MARKET_VERSIONS, direct_wire
from paid_direct_genesis import RULES, AUTH_RULES, AUTH_DEPTH, STAGE, operator_id
from protected_claim_observation import hash64, require, unsigned


def readback(native, wire):
    require(direct_wire(wire)
            and sha256(wire).hexdigest() == native['manifestSha256']
            and native['network'] == 'devnet-1' and native['bondCount'] == 8
            and 'recoveryDaa' not in native and 'predecessorPlan' not in native
            and not any(wire[188:10644]), 'expected the pinned W10 manifest without legacy rights')
    direct = native['tb1DirectService']
    from paid_direct_genesis import WIRE_SIZE, carriage_id, SPLIT_MAGIC
    import paid_genesis_models as initial
    split = wire[:8] in (SPLIT_MAGIC, initial.MAGIC)
    if wire[:8] == initial.MAGIC:
        require('deferredListing' not in native and native.get('genesisModels') ==
                initial.decode(wire[CONTROL_END:], wire[85812:99814], native['genesis']), 'different W15 genesis registrations')
    else:
        require('genesisModels' not in native, 'legacy genesis cannot acquire W15 authorization')
    require(native.get("splitGenesis",False) is split, "changed split Genesis configuration")
    config = wire[99814:WIRE_SIZE]
    if len(wire) >= CONTROL_END:
        require(config[:2]==b'\x02\x00' and native.get('tb1CarriageRulesId')==
                carriage_id(wire[WIRE_SIZE:CONTROL_END]), 'changed W11 carriage rules')
        if wire[:8] in (b'MSKPDW12',b'MSKPDW13',SPLIT_MAGIC,initial.MAGIC):
            version = struct.unpack_from('<H',wire,WIRE_SIZE)[0]
            require(unsigned(native['tb1CarriageVersion'])==unsigned(native['tb1CarriageCapacity']['version'])==version
                    and ('directSupply' not in native or native['directSupply']['market1'] is (version in MARKET_VERSIONS)),
                    'W12 market and custody contract differ')
        if 'directSupply' in native:
            require(native['directSupply']['carriage']['rulesId']==native['tb1CarriageRulesId'],
                    'different installed carriage rules')
    else:
        require('tb1CarriageRulesId' not in native and 'carriage' not in native.get('directSupply',{}),
                'legacy Genesis cannot acquire carriage rights')
    version, generation = struct.unpack_from('<HQ',config)
    require(version in (1,2) and generation == 1, 'invalid direct Genesis version')
    rules = RULES if version == 1 else AUTH_RULES
    if version == 1:
        require('directRegistration' not in native, 'unexpected direct registration override')
    else:
        from testnet12_mad2_payments import canonical
        require(canonical(native['directRegistration']) == canonical(AUTH_DEPTH)
                and native['deferredAwardProfile'] is True and native['shortCourtProfile'] is False
                and unsigned(native['v5Registration']['fromDaa']) == direct['openDaa']
                and native['v5Registration']['postFinalPolicy']['deferred_award'] is not None,
                'missing W10 registration or original award contract')
    digest = sha3_512(b'MISAKA/TB1/direct/genesis/v1' + rules + config).hexdigest()
    suffix, full, opened = struct.unpack_from('<IQQ',wire,8)
    require(suffix == 1 and full == native['fullDaa']
            and opened == direct['openDaa'] and digest == direct['configuration']
            and rules.hex() == direct['rulesId'] and native['capacityPolicy'] == STAGE.hex()
            and config[1850:1914] == STAGE, 'direct configuration differs from native Genesis')
    start, until, evidence, exposure, cap, maximum, faults, managed = struct.unpack_from('<5QIBB',config,1986)
    second, saved = struct.unpack_from('<QQ',config,2416)
    require(opened == struct.unpack_from('<Q',config,1978)[0] and ((full,opened)==(9,10) if split else 14 < full < opened)
            and opened < start < until < evidence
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
        require(index < 8 and (not split or index==i) and owner == operator_id(wire[bond:bond+2592]).hex()
                and operator == operator_id(wire[bond+2592:bond+5184]).hex() and fee > 0,
                'registration does not match the Genesis bond')
        seats.append(dict(owner=owner,operator=operator,keys=keys,payer=payer,feeCapSompi=fee,
                          bond=dict(transactionId=hash64(native['premineTxid']),index=index)))
    require(len({s['bond']['index'] for s in seats}) == 4 and sum(s['feeCapSompi'] for s in seats) <= cap,
            'duplicate direct bond or excess seat fees')
    return dict(registrationVersion=version,openDaa=opened,startUntilDaa=start,serviceUntilDaa=until,evidenceUntilDaa=evidence,
                successorUntilDaa=second,successorEvidenceUntilDaa=saved,exposureSompi=exposure,
                cumulativeCapSompi=cap,registrations=seats,faults=faults,commonManagement=bool(managed),
                generationDescriptor=config[2352:2416].hex(), **(dict(splitGenesis=True) if split else {}))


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
    rows = plan['opportunities']
    start = unsigned(candidate['terms'][0]['startEdge'])
    depth = unsigned(native['finalityDepth'])
    require(start > 0 and depth > 0, 'missing direct start parent or native finality depth')
    parent = rows[start-1]
    policy = native.get('directRegistration')
    if fixed.get('registrationVersion',1) == 2:
        require(policy == AUTH_DEPTH and direct['rulesId'] == AUTH_RULES.hex(), 'different registration version')
    else:
        require(policy is None, 'legacy registration depth cannot be changed')
    parent_blue = unsigned(parent['blue'])
    for edge in candidate['seatRegistrationEdges']:
        at = rows[unsigned(edge)]
        require(at['daa'] >= plan['activationDaa'], 'registration before the resident generation is active')
        if policy is None:
            # Legacy calc_finality_point stops before the depth boundary.
            require(parent_blue > unsigned(at['blue']) + depth, 'registration outside native parent finality')
        else:
            require(start-1-edge >= policy['selectedEdges'] and parent_blue-at['blue'] >= policy['blue']
                    and unsigned(parent['daa'])-unsigned(at['daa']) >= policy['daa'],
                    'missing selected registration edges, Blue or DAA')
    span = fixed['successorUntilDaa'] - fixed['serviceUntilDaa']
    for i,term in enumerate(candidate['terms']):
        until = fixed['serviceUntilDaa'] + i*span
        if i:
            require(unsigned(rows[unsigned(term['startEdge'])]['daa']) >= until-span,
                    'successor would serve before its committed term')
        evidence = fixed['evidenceUntilDaa'] if not i else fixed['successorEvidenceUntilDaa'] + (i-1)*span
        require(unsigned(term['serviceUntilDaa']) == until and unsigned(term['evidenceUntilDaa']) == evidence
                and (i or unsigned(term['faults']) == fixed['faults']), 'different service, evidence or fault bounds')

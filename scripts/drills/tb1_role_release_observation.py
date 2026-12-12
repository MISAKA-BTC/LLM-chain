"""Decode four original ROLE lots from the selected parent's committed Court rows."""
import hashlib
import struct

from palw_fleet_pin import identity, selected
from protected_claim_observation import hash64, require


def u64(value):
    require(len(value) == 8, "invalid u64 in ROLE accounting")
    return int.from_bytes(value, "little")


def recovery_debit(rows, assignment, seat, bond, index, exposure, accepted, deadline):
    suffix = assignment + bytes([seat])
    offence = hashlib.sha3_512(b"MISAKA/TB1/common-duty/release-offence/v1" + suffix).digest()
    receipt = rows.get(b"BMR1/QF1/1/\x06" + offence)
    conflict = rows.get(b"TB1/common-release-conflict/v1/" + suffix)
    if receipt is None:
        return 0, conflict is not None
    filing = rows.get(b"TB1/common-release-filing/v1/" + suffix, b"")
    require(len(filing) >= 68 and len(filing) == 68 + int.from_bytes(filing[64:68], "little"),
            "Court collection has no original filing")
    require(len(receipt) >= 461 and receipt[444] in (0, 1) and len(receipt) == 461 + 64 * receipt[444],
            "invalid ROLE Court receipt length")
    require(receipt[:64] == assignment and receipt[64:128] == receipt[128:192] == receipt[192:256] == conflict
            and receipt[320:388] == bond, "Court receipt targets another ROLE seat")
    lot, _, cap, debit, _, _, filing_daa = struct.unpack_from("<7Q", receipt, 388)
    require(lot == index and cap == exposure and debit <= cap and accepted <= filing_daa < deadline,
            "Court receipt differs from original ROLE liability")
    return debit, False


def bond_reservations(rows, bond, bond_key):
    reserved, holder = 0, 0
    prefix = b"L" + bond_key
    for key, lot in rows.items():
        if not key.startswith(prefix) or len(key) != 77:
            continue
        require(len(lot) in (223, 231) and lot[213] in (0, 1) and len(lot) == 223 + 8 * lot[213]
                and lot[:68] == bond and lot[132:140] == key[-8:][::-1] and lot[-9] in (0, 1),
                "malformed sibling lot in funding source")
        balance = u64(lot[205:213])
        reserved += balance
        if lot[-9] == 0:
            continue
        subject = lot[140:204]
        if lot[204] == 4 or (lot[204] == 5 and rows.get(b"K\x07" + subject + bond_key) == bond + lot[132:140]):
            holder += balance
    return reserved, holder


def decode_role(rows, assignment_hex, daa, activation):
    assignment = bytes.fromhex(hash64(assignment_hex))
    duty = rows.get(b"TB1/common-service/v1/" + assignment, b"")
    version = rows.get(b"TB1/common-service-version/v2/" + assignment, b"")
    require(len(duty) == 552 and len(version) == 104, "missing or invalid original ROLE V2 contract")
    service, deadline, exposure = struct.unpack_from("<3Q", duty, 528)
    accepted, *indices = struct.unpack_from("<5Q", version)
    digest = hashlib.sha3_512(b"MISAKA/TB1/common-service-release/v2" + assignment + version[:40] + duty).digest()
    require(version[40:] == digest and all(indices) and 0 < activation <= accepted <= daa
            and accepted < service <= deadline and exposure > 0, "invalid ROLE V2 commitment or dates")
    seats = []
    owners, bonds = set(), set()
    for seat, index in enumerate(indices):
        pos = seat * 132
        owner, bond = duty[pos:pos + 64], duty[pos + 64:pos + 132]
        require(any(owner) and owner not in owners and bond not in bonds, "duplicate or missing original seat")
        owners.add(owner)
        bonds.add(bond)
        bond_key = bond[:64] + bond[64:][::-1]
        lot = rows.get(b"L" + bond_key + index.to_bytes(8, "big"), b"")
        require(len(lot) == 223 and lot[:68] == bond and lot[68:132] == owner and u64(lot[132:140]) == index
                and lot[140:204] == assignment and lot[204] == 5 and lot[213] == 0 and lot[214] in (0, 1),
                "original common-service lot does not match the V2 binding")
        held, remaining = bool(lot[214]), u64(lot[205:213])
        pointer = rows.get(b"K\x07" + assignment + bond_key)
        suffix = assignment + bytes([seat])
        due_key = deadline.to_bytes(8, "big") + suffix
        due = rows.get(b"TB1/common-service-due/v2/" + due_key)
        case_key = b"TB1/common-service-case/v1/" + suffix
        cases = []
        for key, value in rows.items():
            if key.startswith(case_key):
                case = key[len(case_key):]
                require(len(case) == 64 and value == case, "invalid ROLE Court case reference")
                cases.append(case)
        require(b"TB1/common-service-due/v1/" + due_key not in rows and due in (None, suffix)
                and not (cases and due) and held == bool(cases or due)
                and pointer == (bond + index.to_bytes(8, "little") if held else None), "ROLE index, pointer or case mismatch")
        debit, unresolved = recovery_debit(rows, assignment, seat, bond, index, exposure, accepted, deadline)
        require(remaining == (exposure - debit if held else 0) and (held or (daa >= deadline and not unresolved)),
                "premature release or incorrect ROLE residual")
        holder = u64(rows.get(b"TB1/held/" + bond_key, bytes(8)))
        source = rows.get(b"F" + bond_key)
        if source is not None or held:
            require(source is not None and len(source) == 148 and source[:68] == bond and source[68:132] == owner
                    and u64(source[140:]) >= index and u64(source[132:140]) >= remaining, "wrong funding source")
        reserved = 0 if source is None else u64(source[132:140])
        require((reserved, holder) == bond_reservations(rows, bond, bond_key),
                "source or holder aggregate differs from its outstanding lots")
        seats.append(dict(seat=seat, operator=owner.hex(), bondTx=bond[:64].hex(), output=int.from_bytes(bond[64:], "little"),
                          lot=index, held=held, heldSompi=remaining, courtDebitSompi=debit,
                          releasedSompi=0 if held else exposure - debit, holderTotalSompi=holder,
                          sourceReservedSompi=None if source is None else u64(source[132:140]),
                          openCases=sorted(case.hex() for case in cases)))
    return dict(assignment=assignment_hex, acceptedDaa=accepted, serviceUntilExclusive=service,
                evidenceUntilExclusive=deadline, exposureEachSompi=exposure, binding=digest.hex(), seats=seats)


def four_observations(peers, fleet, assignment, profile, expected_states, expected_root=None):
    from paid_devnet_resume import read_committed_court_rows
    cp = fleet["checkpoint"]
    descriptor = profile["commonRoleReleaseV2"]["descriptor"]
    require(cp["genesis"] == descriptor["genesis"] == profile["genesis"]
            and cp["params"] == profile["consensusParamsId"] and cp["schedule"] == profile["consensusScheduleId"],
            "ROLE profile and observed fleet differ")
    require(cp["palwCommitment"] == cp["parentStateRoot"] and expected_root in (None, cp["parentStateRoot"]),
            "ROLE selected parent state root mismatch")
    samples = []
    for rpc in peers:
        parent = selected(rpc, cp["parent"])
        rows = read_committed_court_rows(rpc, cp)
        view = decode_role(rows, assignment, parent["daa"], descriptor["activation_daa"])
        states = "".join("H" if seat["held"] else "R" for seat in view["seats"])
        require(states == expected_states, f"ROLE seats are {states}, expected {expected_states}")
        samples.append(dict(parentDaa=parent["daa"], parentBlock=parent["block"], parentStateRoot=cp["parentStateRoot"], **view))
    require(all(sample == samples[0] for sample in samples), "ROLE accounts differ across four nodes")
    for rpc, node in zip(peers, fleet["nodes"]):
        require(all(node[k] == v for k, v in identity(rpc).items()) and selected(rpc, cp["block"])["parent"] == cp["parent"],
                "peer, pruning import or selected ROLE checkpoint changed")
    return samples[0]

"""Compare pinned T12 service outpoints with one selected TB1 inventory and virtual UTXO read.

No signature, reservation or selection. A common-role inventory returns just
one eligible outpoint per operator. Absence there is not a MAD2 rejection.
"""
from hashlib import sha256
import json
from pathlib import Path
import re

from review_smol_committee_terms import read_manifest, SEAT_PRINCIPAL
from smol_admission_carriers import (CONSENT_FEE_INPUT, CONSENT_INPUT_SOMPI, SCRIPT, SERVICE_MANIFEST,
                                     point, require)


def service_points(cut):
    path = Path(__file__).resolve().parents[2] / 'docs/evidence/palw/testnet12-mad2-service-seats-public.json'
    manifest = read_manifest(cut, path.read_bytes())
    bonds = [point(row['bond']) for row in manifest['serviceSeats']]
    require(len(bonds) == len(set(bonds)) == 4 and CONSENT_FEE_INPUT not in bonds, 'invalid service seats')
    return bonds


def capture(peer, pool, cut, *, details=False):
    reply = peer.call('getPalwAcceptanceReads',
                      dict(reserveBlocks=[], outpoints=service_points(cut) + [CONSENT_FEE_INPUT]))
    result = dict(pool=pool, reads=reply)
    if details:
        # This view has a next-block clock but no authenticated sink field.
        # Retain the clock and compare all four peers inside the tip bracket.
        from testnet12_public_fence_preflight import unique_object
        result["bondDetails"] = []
        for bond in service_points(cut):
            row = peer.call("getPalwBondDetail", dict(bond=bond))
            require(row["available"] is True and row["found"] is True, "missing_service_bond_detail")
            view = json.loads(row["viewJson"], object_pairs_hook=unique_object)
            require(uint(row["nowDaa"]) and row["nowDaa"] == view["nowDaa"], "wrong_service_detail_clock")
            result["bondDetails"].append({k: view[k] for k in (
                "version", "kind", "nowDaa", "bond", "operatorId", "status", "registeredDaa", "collateralSompi")})
    return result


def uint(n, bits=64):
    return type(n) is int and 0 <= n < (1 << bits)


def review(inputs, entry, cp, virtual, cut, reasons):
    pool, reply = inputs['pool'], inputs['reads']
    digest = sha256(json.dumps(pool, sort_keys=True, separators=(',', ':'), allow_nan=False).encode()).hexdigest()
    require(digest == entry['digest'] and pool['point'] == cp['block'] and pool['commonRolesActive'] is True
            and uint(pool['exposureSompi']) and pool['exposureSompi'] == SEAT_PRINCIPAL
            and uint(pool['maxCandidates']) and pool['maxCandidates'] == 4096
            and isinstance(pool['seats'], list) and len(pool['seats']) == entry['seats'] <= 4096,
            'wrong service inventory')
    inventory = {}
    operators = set()
    for row in pool['seats']:
        bond, operator = point(row), row['operator']
        require(isinstance(operator, str) and re.fullmatch('[0-9a-f]{128}', operator)
                and int(operator, 16) and operator not in operators and bond not in inventory, 'invalid service identity')
        operators.add(operator)
        inventory[bond] = operator

    coins = reply['outpoints']
    bonds = service_points(cut)
    require(reply['available'] is True and reply['sink'] == cp['block'] and uint(reply['virtualDaa'])
            and reply['virtualDaa'] == virtual and reply['reserveBalances'] == [] and isinstance(coins, list)
            and [r['outpoint'] for r in coins] == bonds + [CONSENT_FEE_INPUT], 'wrong service UTXO view')
    for coin in coins:
        require(type(coin['present']) is bool and uint(coin['amount']) and (coin['present'] or coin['amount'] == 0),
                'invalid service UTXO')
    slots = []
    for index, bond in enumerate(bonds):
        coin = coins[index]
        slots.append(dict(slot=index, outpoint=bond, commonCandidateOperator=inventory.get(bond),
                          present=coin['present'], amountSompi=coin['amount'] if coin['present'] else None))
    if any(row['commonCandidateOperator'] is None for row in slots):
        reasons.append('mad2_service_bond_not_in_common_inventory')
    if any(not coin['present'] or coin['amount'] < SEAT_PRINCIPAL for coin in coins[:-1]):
        reasons.append('mad2_service_utxo_absent_or_below_principal')

    if "bondDetails" in inputs:
        details = inputs["bondDetails"]
        require(isinstance(details, list) and len(details) == len(slots), "incomplete_service_bond_details")
        next_daa = max(virtual, min(cp["daa"] + 1, (1 << 64) - 1))
        for slot, detail in zip(slots, details):
            operator = detail["operatorId"]
            require(uint(detail["version"]) and detail["version"] == 1 and detail["kind"] == "palwBondDetail"
                    and uint(detail["nowDaa"]) and detail["nowDaa"] == next_daa and detail["bond"] == slot["outpoint"]
                    and isinstance(operator, str) and re.fullmatch("[0-9a-f]{128}", operator) and int(operator, 16)
                    and slot["commonCandidateOperator"] in (None, operator)
                    and detail["status"] in ("active", "retiring")
                    and uint(detail["registeredDaa"]) and uint(detail["collateralSompi"]),
                    "wrong_service_bond_detail")
            slot.update(operator=operator, registeredDaa=detail["registeredDaa"], status=detail["status"],
                        collateralSompi=detail["collateralSompi"], freezeVerified=False,
                        coversCollateral=slot["present"] and slot["amountSompi"] >= detail["collateralSompi"])
        if len({s["operator"] for s in slots}) != len(slots):
            reasons.append("mad2_service_repeated_operator")
        if any(s["status"] != "active" or s["registeredDaa"] > cp["daa"] or
               s["collateralSompi"] < SEAT_PRINCIPAL for s in slots):
            reasons.append("mad2_service_status_or_collateral")
        if not all(s["coversCollateral"] for s in slots):
            reasons.append("mad2_service_utxo_below_collateral")

    fee = coins[-1]
    require(uint(fee['blockDaaScore']) and type(fee['isCoinbase']) is bool
            and uint(fee['scriptVersion'], 16) and isinstance(fee['scriptHex'], str), 'invalid consent fee metadata')
    matches = (fee['present'] and fee['amount'] == CONSENT_INPUT_SOMPI and fee['blockDaaScore'] < cp['daa']
               and format(fee['scriptVersion'], '04x') + fee['scriptHex'] == SCRIPT)
    if not matches:
        reasons.append('mad2_consent_fee_candidate_missing_or_changed')
    return dict(manifestSha256=SERVICE_MANIFEST, commonInventorySha256=digest, seats=slots,
                requiredTotalSompi=len(slots) * SEAT_PRINCIPAL, consentFeeOutpoint=CONSENT_FEE_INPUT,
                consentFeeAmountSompi=fee['amount'] if fee['present'] else None, consentFeeAmountScriptAndPriorDaaMatch=matches,
                consentFeeBlockDaa=fee['blockDaaScore'] if fee['present'] else None,
                consentFeeCoinbase=fee['isCoinbase'] if fee['present'] else None, consentFeeSpendabilityProven=False,
                enrollmentEligibilityProven=False, ownerIndependenceProven=False, reservationMadeByProbe=False)

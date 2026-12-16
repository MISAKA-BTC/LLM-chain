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


def capture(peer, pool, cut):
    reply = peer.call('getPalwAcceptanceReads',
                      dict(reserveBlocks=[], outpoints=service_points(cut) + [CONSENT_FEE_INPUT]))
    return dict(pool=pool, reads=reply)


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

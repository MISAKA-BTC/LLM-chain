"""Reconcile an archived ordinary genesis-market buy, full sell and selected payout.

Pass --manifest, --manifest-sha256 and --evidence-dir. Each named evidence file
in the manifest has a relative filename and SHA-256. The manifest identifies
the interpretation profile, ledger IDs, expected model, owner and sell move
index. Output is JSON. The evidence format is the native Mac drill's selected
trade, position, payout and four-peer checkpoint reports. A manifest or report
hash identifies bytes; it does not independently authenticate peer testimony.

The manifest has profile="ordinary-genesis-moe3-v1", ledger={genesis, params,
schedule}, model, owner, sellMoveIndex and files. files maps each name in
ROLES to {"name": "<filename>", "sha256": "<hex>"}. Supply the manifest digest
from the trusted observation record. Selected-header evidence spans the buy
preview through consumption of the sell payout in consecutive blocks.
The baseline may be earlier than the buy preview. Both subsequent market
states must match the replay. Trade burn is inferred from those cash flows.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import struct
import sys

PROFILE = "ordinary-genesis-moe3-v1"
ROLES = {
    "baseline", "buyPreview", "buySent", "buySelected", "sellPreview", "sellSent",
    "sellIncluded", "sellSelected", "payoutSelected", "payoutConsumed", "closingPin",
}
LEDGER = {"genesis": 128, "params": 64, "schedule": 64}
U64 = 2**64 - 1
U128 = 2**128 - 1


def require(condition, message):
    if not condition:
        raise ValueError(message)


def hexadecimal(value, length):
    require(isinstance(value, str) and re.fullmatch(f"[0-9a-f]{{{length}}}", value), "invalid hex identifier")
    return value


def uint(value, maximum=U64):
    if isinstance(value, str) and re.fullmatch(r"0|[1-9][0-9]*", value):
        value = int(value)
    require(type(value) is int and 0 <= value <= maximum, "invalid unsigned integer")
    return value


def unique(pairs):
    obj = {}
    for key, val in pairs:
        require(key not in obj, "duplicate JSON field: " + key)
        obj[key] = val
    return obj


def pinned(path, digest):
    data = path.read_bytes()
    require(hashlib.sha256(data).hexdigest() == hexadecimal(digest, 64), "digest mismatch: " + str(path))
    return json.loads(data, object_pairs_hook=unique)


def exact(left, right):
    # Identical JSON values, including type. bools must not stand in for integers.
    return json.dumps(left, sort_keys=True, allow_nan=False) == json.dumps(right, sort_keys=True, allow_nan=False)


def four(count):
    return type(count) is int and count == 4


def check_ledger(value, ledger):
    require(all(value[k] == v for k, v in ledger.items()), "ledger identity mismatch")


def check_peers(snapshot, ledger):
    point = snapshot["checkpoint"]
    check_ledger(point, ledger)
    peers = snapshot["nodes"]
    require(len(peers) == 4 and len({p["peer"] for p in peers}) == 4, "four distinct peers required")
    for peer in peers:
        require(isinstance(peer["peer"], str) and peer["peer"] and peer["sink"] == point["block"], "peer selection mismatch")
        check_ledger(peer, ledger)


def parse_trade(side, selected, sent, preview, spec):
    tx = selected["transaction"]
    require(four(selected["verifiedPeers"]) and exact(tx, sent) and tx["ok"] is True and tx["submitted"] is True,
            "selected and submitted trade differ")
    txid = hexadecimal(tx["txid"], 128)
    for field in ("move", "fee_sompi"):
        require(exact(tx[field], preview[field]), "preview terms changed")
    require(preview["dry_run"] is True, "unsigned preview required")
    terms = (r"Buy \{ gross: (\d+), min_atoms: (\d+), sink_index: (\d+) \}"
             if side == "buy" else r"Sell \{ atoms: (\d+), min_net: (\d+) \}")
    suffix = r", model ([0-9a-f]{128}), owner ([0-9a-f]{128}), bond None, deadline (\d+), quote (\d+) atoms, gross (\d+) sompi, net (\d+), burn (\d+), creator (\d+)"
    match = re.fullmatch("MOE3 " + terms + suffix, tx["move"])
    require(match is not None, "unexpected ordinary order envelope")
    fields = match.groups()
    model, owner = fields[-8:-6]
    deadline, atoms, gross, net, burn, creator = [uint(v, U128 if i == 1 else U64) for i, v in enumerate(fields[-6:])]
    require((model, owner) == (spec["model"], spec["owner"]), "wrong model or trader")
    require(deadline >= uint(selected["witness"]["daa"]) and atoms > 0 and gross > 0, "expired or empty trade")
    require(creator == 0 and burn == 50 * gross // 1000 and net + burn == gross, "genesis fee arithmetic differs")
    if side == "buy":
        require(uint(fields[0]) == gross and uint(fields[1], U128) <= atoms, "invalid buy limits")
        uint(fields[2], 2**32 - 1)
    else:
        require(uint(fields[0], U128) == atoms and uint(fields[1]) <= net, "invalid sell limits")
    return dict(txid=txid, atoms=atoms, gross=gross, net=net, burn=burn, carrierFee=uint(tx["fee_sompi"]))


def paired_cash_flow(buy_gross, sell_paid, buy_fee, sell_fee, *, creator_entitlements, creator_paid_to_trader):
    """Cash flows for two completed legs. Caller verifies entitlement, receipt and common control."""
    buy_gross, sell_paid, buy_fee, sell_fee = map(uint, (buy_gross, sell_paid, buy_fee, sell_fee))
    require(len(creator_entitlements) == len(creator_paid_to_trader) == 2, "expected one creator entry per leg")
    returned = 0
    for entitlement, paid in zip(creator_entitlements, creator_paid_to_trader):
        entitlement, paid = uint(entitlement), uint(paid)
        require(paid <= entitlement, "creator cash return exceeds leg entitlement")
        returned += paid
    trade_delta = sell_paid - buy_gross
    fees = buy_fee + sell_fee
    scoped_net = trade_delta + returned - fees
    return dict(tradeCashDeltaSompi=trade_delta, creatorPaidToTraderSompi=returned,
                carrierFeesSompi=fees, pairedCashDeltaSompi=scoped_net,
                outcome="LOSS" if scoped_net < 0 else "GAIN" if scoped_net > 0 else "BREAK_EVEN")


def check_position(selected, downstream, model, expected):
    pos = selected["position"]
    require(pos["quantityProfile"] == "MOE3" and exact(pos["decimals"], 8) and pos["model"] == model, "wrong position profile")
    require(pos["parent"] == selected["witness"]["block"] and pos["root"] == downstream["parentStateRoot"],
            "position differs from selected state")
    for k, value in expected.items():
        require(uint(pos[k], U128) == value, "position differs: " + k)


def reconcile(manifest, manifest_sha256, evidence_dir):
    spec = pinned(Path(manifest), manifest_sha256)
    require(spec["profile"] == PROFILE and set(spec["ledger"]) == set(LEDGER), "unsupported profile or ledger")
    ledger = {k: hexadecimal(spec["ledger"][k], length) for k, length in LEDGER.items()}
    model, owner = (hexadecimal(spec[k], 128) for k in ("model", "owner"))
    move = uint(spec["sellMoveIndex"], 2**32-1)
    files = spec["files"]
    require(set(files) == ROLES, "incomplete or unsupported evidence set")
    root = Path(evidence_dir).resolve(strict=True)
    rows = {}
    names = set()
    for role, item in files.items():
        name = Path(item["name"])
        require(name.name == str(name) and name.name not in ("", ".", "..") and name not in names, "invalid or reused filename")
        file = (root / name).resolve(strict=True)
        require(file.parent == root, "evidence outside declared directory")
        names.add(name)
        rows[role] = pinned(file, item["sha256"])

    base, buy, sell = (rows[k] for k in ("baseline", "buySelected", "sellSelected"))
    payout, consumed, pin = (rows[k] for k in ("payoutSelected", "payoutConsumed", "closingPin"))
    for snap in (base["checkpoint"], pin["pin"]):
        check_peers(snap, ledger)
    market_view = base["market"]
    require(base["fourPeersAgreed"] is True and market_view["kind"] == "palwMoe3Market"
            and market_view["model"] == model and market_view["creator"] == "genesis"
            and market_view["selectedBlock"] == base["checkpoint"]["checkpoint"]["block"]
            and market_view["authorized"] is True and market_view["tradingAuthorized"] is True
            and market_view["stopped"] is False, "baseline market or authority differs")
    points = [rows["buyPreview"]["checkpoint"], buy["checkpoint"], buy["witness"], sell["checkpoint"],
              sell["witness"], payout["checkpoint"], consumed["checkpoint"]]
    require(uint(base["checkpoint"]["checkpoint"]["blue"]) <= uint(points[0]["blue"]), "baseline follows buy")
    require(len({p["block"] for p in points}) == len(points), "repeated selected block")
    for point in points:
        check_ledger(point, ledger)
        for key in ("block", "parent", "palwCommitment", "parentStateRoot", "utxoCommitment"):
            hexadecimal(point[key], 128)
        require(point["palwCommitment"] == point["parentStateRoot"], "native PALW roots disagree")
    for prev, following in zip(points, points[1:]):
        require(following["parent"] == prev["block"] and uint(following["blue"]) == uint(prev["blue"]) + 1
                and uint(following["daa"]) >= uint(prev["daa"]), "noncontiguous selected trade evidence")
    require(rows["sellPreview"]["checkpoint"] == buy["witness"] and sell["checkpoint"] == rows["sellIncluded"]["checkpoint"]
            and exact(rows["sellIncluded"]["transaction"], sell["transaction"]) and four(rows["sellIncluded"]["verifiedPeers"]),
            "sell preview or inclusion differs")

    b, s = [parse_trade(side, rows[side+"Selected"], rows[side+"Sent"], rows[side+"Preview"]["preview"], spec)
            for side in ("buy","sell")]
    require(b["txid"] != s["txid"] and b["atoms"] == s["atoms"], "a buy and a distinct full sell are required")
    m = market_view["market"]
    inv, holders, retired, issued = [uint(m[k], U128) for k in ("inventory","holders","retired","issued")]
    real, virt, seed = [uint(m[k], U128) for k in ("realCash","virtualCash","seedFloor")]
    require(inv > 0 and inv + holders + retired == issued and seed <= real, "invalid baseline supply or reserve")
    require(b["atoms"] == inv * b["net"] // (virt + real + b["net"]), "incorrect buy curve")
    after_buy = real + b["net"]
    require(after_buy + virt <= U128 and s["gross"] == (after_buy + virt) * s["atoms"] // inv
            and s["gross"] <= after_buy - seed, "incorrect sell curve or insufficient reserve")
    final = after_buy - s["gross"]
    common = dict(issuedAtoms=issued, virtualSompi=virt, retiredAtoms=retired, seedFloorSompi=seed)
    # Selected reports describe this holder. A full sell returns its balance to its prior amount.
    before_holder = uint(buy["position"]["balanceAtoms"], U128) - b["atoms"]
    require(0 <= before_holder <= holders, "impossible opening balance")
    check_position(buy, sell["checkpoint"], model, dict(common, realSompi=after_buy, inventoryAtoms=inv-b["atoms"],
                                                        holderAtoms=holders+b["atoms"], balanceAtoms=before_holder+b["atoms"]))
    check_position(sell, payout["checkpoint"], model, dict(common, realSompi=final, inventoryAtoms=inv,
                                                           holderAtoms=holders, balanceAtoms=before_holder))
    require(four(payout["verifiedPeers"]) and four(consumed["verifiedPeers"]) and payout["receipt"] == sell["checkpoint"]
            and consumed["paidBlock"] == payout["checkpoint"]["block"] and pin["pin"]["checkpoint"] == consumed["checkpoint"],
            "payment chain differs")
    require(uint(payout["amountSompi"]) == uint(consumed["amountSompi"]) == s["net"]
            and uint(consumed["remainingPoolSompi"]) == final, "payment or final reserve differs")
    key = hashlib.blake2b(key=b"misaka-palw/state-v2/model-payout/v1")
    key.update(bytes.fromhex(model) + bytes.fromhex(s["txid"]) + struct.pack("<QI", uint(sell["witness"]["daa"]), move) + b"moe3-sell")
    require("ff" + key.hexdigest()[2:] == payout["queueKey"] == consumed["queueKey"], "wrong sell payment queue")
    require(exact(payout["outpoint"], pin["payoutOutpoint"]), "unconfirmed payout outpoint")
    hexadecimal(payout["outpoint"]["transactionId"], 128)
    uint(payout["outpoint"]["index"],2**32-1)
    for role in ("payoutSelected", "payoutConsumed"):
        item = files[role]
        require(pin["evidenceSha256"][item["name"]] == item["sha256"], "closing record references different payment evidence")

    total = b["burn"] + s["burn"]
    require(b["gross"] + real == s["net"] + final + total, "cash does not reconcile")
    # This historical profile has no creator entitlement on either leg. Its
    # two observed fees are separate from the curve burn already in net cash.
    control = paired_cash_flow(b["gross"], s["net"], b["carrierFee"], s["carrierFee"],
                               creator_entitlements=(0, 0), creator_paid_to_trader=(0, 0))
    require(control["tradeCashDeltaSompi"] == -(total + final - real), "trade cash delta differs from reserve and burn")
    return dict(profile=PROFILE, ledger=ledger, manifestSha256=manifest_sha256, model=model, owner=owner,
                ordinaryControl=control, otherOperatingCosts="NOT_OBSERVED", otherRealizedIncome="NOT_OBSERVED",
                publicProfitBound="NOT_ESTABLISHED", requiredPublicBurnRate="NOT_ESTABLISHED",
                buy=b, sell=s, openingReserveSompi=real, closingReserveSompi=final, payoutOutpoint=payout["outpoint"],
                payoutQueueKey=payout["queueKey"], payoutSompi=s["net"], inferredTradeBurnSumSompi=total,
                creatorEntitlementSompi=0, cumulativeLedgerTradeBurn="NOT_OBSERVED", otherBeneficiaryControl="NOT_OBSERVED",
                peerEvidence="saved four-peer reports", baselineBlock=base["checkpoint"]["checkpoint"]["block"],
                buySelectedBlock=points[2]["block"], sellSelectedBlock=points[4]["block"], checkpoint=points[-1]["block"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=Path, required=True)
    parser.add_argument("--manifest-sha256", required=True)
    parser.add_argument("--evidence-dir", type=Path, required=True)
    args = parser.parse_args()
    try:
        result = reconcile(args.manifest, args.manifest_sha256, args.evidence_dir)
    except (ValueError, KeyError, TypeError, OSError, ArithmeticError, struct.error) as exc:
        parser.exit(1, f"Rejected ordinary MOE3 readback: {exc}\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()

"""Prepare public T12 recovery and migration evidence. Never signs or activates."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from datetime import datetime
import hashlib
import json
from pathlib import Path
import re
import sys

import testnet12_public_fence_preflight as gate
import testnet12_pq_migration_inputs as migration
import testnet12_pq_recovery_inputs as recovery

NETWORK = "testnet-12"
OWNER_RECORD_FIELDS = ("owner", "rights", "statement", "verificationReceipt", "network", "genesis", "checkpoint",
                       "nonce", "deadlineDaa", "recipient", "pqKey")
INDEPENDENT_DIGEST_FIELDS = ("inventorySha256", "archiveSha256", "marketSha256", "enrollmentSha256")


def capture(peers, out):
    """Read the selected tip's accounts and the *parent* state it authenticates."""
    from paid_devnet_resume import read_committed_court_rows
    from palw_devnet_spent import pinned_carriage
    from palw_fleet_pin import observe
    from testnet12_offline_db_migration import economic_snapshot, obligation_snapshot

    gate.require(len(peers) == 4, "four peers required")
    block = peers[0].call("getBlockDagInfo")["sink"]
    with ThreadPoolExecutor(4) as pool:
        before = observe(peers, block, map_peers=pool.map)
        gate.snapshot(before)
        cp = before["checkpoint"]

        def read(item):
            i, rpc = item
            carriage = pinned_carriage(rpc, block, out if i == 0 else None)
            gate.require(carriage["root"] == cp["parentStateRoot"] and carriage["parent"] == cp["parent"],
                         "carriage differs from selected parent")
            return dict(parentCarriage=carriage, parentObligations=obligation_snapshot(read_committed_court_rows(rpc, cp)),
                        tipAccounting=economic_snapshot(rpc, cp))

        rows = list(pool.map(read, enumerate(peers)))
        after = observe(peers, block, map_peers=pool.map)
    gate.require(len({json.dumps(row, sort_keys=True, allow_nan=False) for row in rows}) == 1,
                 "accounting or parent inventory differs")
    record = dict(before=before, after=after, diagnosticOnly=True, **rows[0])
    stable(record)
    return record


def stable(record):
    start, peers, daa = gate.snapshot(record["before"])
    end, final_peers, final_daa = gate.snapshot(record["after"])
    cp = record["before"]["checkpoint"]
    gate.require(set(cp) == set(gate.IDENTITY) | {"block", "parent", "blue", "daa", "palwCommitment",
                 "utxoCommitment", "parentStateRoot"}, "unexpected checkpoint fields")
    gate.require(record["diagnosticOnly"] is True and start <= end and peers == final_peers
                 and daa == final_daa and cp == record["after"]["checkpoint"], "tip or import changed")
    parent = record["parentCarriage"]
    gate.require(set(parent) == {"parent", "root", "bytes", "sha256"}, "unexpected parent fields")
    gate.require(parent["root"] == cp["parentStateRoot"] and parent["parent"] == cp["parent"]
                 and gate.uint(parent["bytes"]) and 0 < parent["bytes"] <= 64 << 20, "wrong carriage")
    return cp


def capture_post(peers, out, origin):
    from palw_devnet_spent import pinned_carriage
    from palw_fleet_pin import observe

    cp = origin["checkpoint"]

    def successor(rpc):
        page = rpc.call("getVirtualChainFromBlock", dict(startHash=cp["block"],
                        includeAcceptedTransactionIds=False, minConfirmationCount=None))
        gate.require(not page["removedChainBlockHashes"] and page["addedChainBlockHashes"],
                     "selected child unavailable")
        return page["addedChainBlockHashes"][0]

    with ThreadPoolExecutor(4) as pool:
        children = list(pool.map(successor, peers))
        gate.require(len(set(children)) == 1, "different selected children")
        child = children[0]
        parent = observe(peers, cp["block"], map_peers=pool.map)
        before = observe(peers, child, map_peers=pool.map)
        gate.require(parent["checkpoint"] == cp and before["checkpoint"]["parent"] == cp["block"],
                     "historical anchor changed")
        rows = list(pool.map(lambda entry: pinned_carriage(entry[1], child, out if entry[0] == 0 else None),
                             enumerate(peers)))
        after = observe(peers, child, map_peers=pool.map)
    gate.require(all(row == rows[0] for row in rows) and before["checkpoint"] == after["checkpoint"] and
                 rows[0]["root"] == after["checkpoint"]["palwCommitment"] == origin["vestingRoot"] and
                 rows[0]["parent"] == cp["block"], "different post-state exports")
    gate.require(all((u["peer"], u["importEpoch"]) == (v["peer"], v["importEpoch"]) == (w["peer"], w["importEpoch"])
                     for u, v, w in zip(parent["nodes"], before["nodes"], after["nodes"], strict=True)),
                 "changed post-state observer")
    return dict(captureSha256=origin["captureSha256"], parent=parent, before=before, after=after, carriage=rows[0])


def capture_local(ports, dest, origin=None):
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "drills"))
    from misaka_wrpc_json import WsRpc

    gate.require(len(set(ports)) == 4 and all(0 < p < 65536 for p in ports), "invalid local ports")
    dest.mkdir(mode=0o700)
    with ExitStack() as stack:
        clients = [stack.enter_context(closing(WsRpc(port=p, timeout=120))) for p in ports]
        with (dest / ("post.borsh" if origin else "parent.borsh")).open("xb") as out:
            record = capture_post(clients, out, origin) if origin else capture(clients, out)
    # A partial export has no completed capture and cannot be used as a template.
    with (dest / ("post.json" if origin else "capture.json")).open("x") as f:
        json.dump(record, f, indent=2, sort_keys=True, allow_nan=False)
        f.write("\n")


def encoded(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()


def load(path):
    raw = recovery.read_evidence(path)
    return json.loads(raw, object_pairs_hook=gate.unique_object), hashlib.sha256(raw).hexdigest()


def source(directory):
    record, digest = load(directory / "capture.json")
    cp = stable(record)
    parent = record["parentCarriage"]
    with (directory / "parent.borsh").open("rb") as stream:
        data = stream.read(parent["bytes"] + 1)
    gate.require(len(data) == parent["bytes"] and hashlib.sha256(data).hexdigest() == parent["sha256"],
                 "parent export mismatch")
    native = record["tipAccounting"]
    amounts = native["amounts"]
    for key in ("movedSompi", "burnedSompi", "liveSompi", "createdSompi"):
        migration._quantity(amounts[key], "invalid native amount")
    gate.require(gate.digest64(native["vestingStateRoot"]) and gate.uint(native["counts"]["liveRows"])
                 and gate.uint(native["counts"]["tipDaa"]), "invalid vesting snapshot")
    migration._hash(record["parentObligations"]["courtRowsSha256"], 64, "invalid parent obligations")
    gate.require(native["counts"]["tipDaa"] == cp["daa"] and
                 int(amounts["createdSompi"]) == sum(int(amounts[k]) for k in ("movedSompi", "burnedSompi", "liveSompi")),
                 "native accounting mismatch")
    return dict(network=NETWORK, captureSha256=digest, checkpoint=cp, parentCarriage=parent,
                parentCourtSha256=record["parentObligations"]["courtRowsSha256"],
                vestingRoot=native["vestingStateRoot"], liveSompi=amounts["liveSompi"], liveRows=native["counts"]["liveRows"])


def attach_post_inventory(origin, directory):
    """Bind the old holdings to the accounting block via its selected child's commitment."""
    proof, digest = load(directory / "post.json")
    report, report_sha = load(directory / "post-market.json")
    cp = origin["checkpoint"]
    gate.require(proof["captureSha256"] == origin["captureSha256"]
                 and encoded(proof["parent"]["checkpoint"]) == encoded(cp), "unrelated post-state capture")
    child = proof["before"]["checkpoint"]
    gate.require(encoded(child) == encoded(proof["after"]["checkpoint"]) and set(child) == set(cp)
                 and child["parent"] == cp["block"] and child["blue"] > cp["blue"] and child["daa"] >= cp["daa"]
                 and child["parentStateRoot"] == origin["vestingRoot"], "wrong post-state child")
    views = []
    times = []
    for sample in (proof["parent"], proof["before"], proof["after"]):
        # A historical anchor need not be today's sink. Check the recorded selected
        # chain and observer identities separately from live cutover preflight.
        at = datetime.fromisoformat(sample["observedAt"])
        gate.require(at.tzinfo is not None, "missing post-state timezone")
        times.append(at)
        header = sample["checkpoint"]
        gate.require(all(header[k] == v for k, v in gate.IDENTITY.items()) and
                     gate.uint(header["daa"]) and gate.uint(header["blue"]) and
                     all(gate.digest64(header[k]) for k in ("block", "parent", "utxoCommitment", "palwCommitment"))
                     and header["palwCommitment"] == header["parentStateRoot"], "bad historical header")
        peers = sample["nodes"]
        gate.require(len(peers) == 4 and all(type(p["peer"]) is str and p["peer"].strip()
                     and gate.uint(p["importEpoch"]) and gate.uint(p["virtualDaa"])
                     and p["virtualDaa"] >= header["daa"] and gate.digest64(p["sink"])
                     and all(p[k] == v for k, v in gate.IDENTITY.items()) for p in peers), "invalid post-state peers")
        views.append({p["peer"]: p["importEpoch"] for p in peers})
    gate.require(times[0] <= times[1] <= times[2], "reversed post-state observations")
    gate.require(len(views[0]) == 4 and views[0] == views[1] == views[2], "post-state peer or import changed")
    carriage = proof["carriage"]
    gate.require(carriage["parent"] == cp["block"] and carriage["root"] == origin["vestingRoot"] and
                 gate.uint(carriage["bytes"]) and 0 < carriage["bytes"] <= 64 << 20, "wrong post-state carriage")
    with (directory / "post.borsh").open("rb") as stream:
        raw = stream.read(carriage["bytes"] + 1)
    gate.require(len(raw) == carriage["bytes"] and hashlib.sha256(raw).hexdigest() == carriage["sha256"],
                 "post-state export mismatch")
    market_summary(dict(origin, checkpoint=child), report)
    gate.require(report["daa"] == cp["daa"], "wrong accounting point")
    holdings = [dict(asset=r["line"], owner=r["legacyOwner"], quantity=r["atoms"]) for r in report["legacyHoldings"]]
    inventory = dict(captureSha256=digest, marketSha256=report_sha,
                     child=child["block"], exportSha256=carriage["sha256"], holdings=holdings,
                     legacyLines=[m["line"] for m in report["models"] if m["convertedAmounts"] is not None])
    if report["queuedNativePayouts"]:
        inventory["queuedNativePayouts"] = report["queuedNativePayouts"]
    return dict(origin, postInventory=inventory)


def archive_pin(origin):
    """A child-authenticated accounting point, never an authorization or a replacement for missing history."""
    gate.require("postInventory" in origin, "selected child evidence required")
    cp = origin["checkpoint"]
    return dict({k: cp[k] for k in (*gate.IDENTITY, "block", "parent", "daa", "blue",
                                     "utxoCommitment", "parentStateRoot")}, vestingStateRoot=origin["vestingRoot"])


def native_scope_result(origin, report):
    """Sizing only. Script class does not establish whether an outpoint is locked."""
    pin = archive_pin(origin)
    fields = ("genesis", "params", "schedule", "block", "daa", "blue", "vestingStateRoot", "utxoCommitment")
    counts = ("nativeCount", "otherCount")
    amounts = ("nativeSompi", "otherSompi")
    migration._keys(report, (*fields, *counts, *amounts, "scope", "activationAllowed"), "wrong native scope output")
    gate.require(report["scope"] == "precut_native_utxo_measurement_only" and report["activationAllowed"] is False
                 and all(encoded(report[k]) == encoded(pin[k]) for k in fields), "wrong native scope pin or purpose")
    for count_key, amount_key in zip(counts, amounts):
        migration._quantity(report[amount_key], "invalid native scope amount")
        count = report[count_key]
        gate.require(gate.uint(count) and int(report[amount_key]) <= count * (2**64 - 1),
                     "invalid native scope count or amount")
    return dict(scope=report["scope"], rightsVerified=False, migrationChecked=False,
                **{k: report[k] for k in (*counts, *amounts, "utxoCommitment")})


def archive_result(origin, report):
    pin = archive_pin(origin)
    fields = ("genesis", "params", "schedule", "block", "daa", "blue", "vestingStateRoot")
    counters = ("openOrders", "unpaidRefunds", "unpaidSales", "unsettledLegs")
    gate.require(type(report) is dict and set(report) == set(fields + counters) |
                 {"reconciliation", "activationAllowed", "scope"}, "wrong archive output")
    gate.require(report["scope"] == "recorded_market_liabilities_only" and report["activationAllowed"] is False
                 and all(encoded(report[k]) == encoded(pin[k]) for k in fields), "wrong archive pin or scope")
    gate.require(gate.digest64(report["reconciliation"]) and
                 all(gate.uint(report[k]) and report[k] == 0 for k in counters), "market history not reconciled")
    # The old fold's recorded liabilities are only one part of RFC-0020 §12.7.
    # Never fill independent inventory, owner consent or EVM order counts from these counters.
    return dict(scope=report["scope"], reconciliation=report["reconciliation"],
                independentOrderAuditVerified=False, marketSettlementVerified=False)


def independent_templates(origin):
    """Leave the independently obtained values blank and prefill only the pinned identities."""
    pin = archive_pin(origin)
    packet = blank(origin)
    inventory = {k: packet["assets"]["inventory"][k] for k in ("coverage", "rights", "obligations")}
    payout_links = [dict(key=row["key"], payee=row["payee"], obligationId=None, beneficiary=None,
                         verificationReceipt=None)
                    for row in origin["postInventory"].get("queuedNativePayouts", [])]
    enrollment = dict(version=1, selected_parent=pin["block"], selected_state=pin["vestingStateRoot"],
                      authority=None, authority_reference=None,
                      enrollment={field: packet["recovery"][field] for field in recovery.ENROLLMENT_FIELDS})
    return dict(digests=dict.fromkeys(INDEPENDENT_DIGEST_FIELDS), enrollment=enrollment,
                inventory=dict(pin=pin, inventory=inventory, rewardLinks=packet.get("rewardLinks", []),
                               payoutLinks=payout_links),
                market=dict(pin=pin, archiveReportSha256=None, acceptedHistorySha256=None,
                            settlementHistorySha256=None, **dict.fromkeys(migration.MARKET_COUNTS)))


def check_independent_digests(digests, manifest_sha, expected_sha, exports):
    migration._hash(expected_sha, 64, "missing independent digest manifest pin")
    gate.require(manifest_sha == expected_sha, "independent digest manifest mismatch")
    migration._keys(digests, INDEPENDENT_DIGEST_FIELDS, "independent digests")
    for field in INDEPENDENT_DIGEST_FIELDS:
        migration._hash(digests[field], 64, "missing independent file digest")
    gate.require(len(set(digests.values())) == len(INDEPENDENT_DIGEST_FIELDS), "independent file digests overlap")
    for field, (_, actual) in zip(INDEPENDENT_DIGEST_FIELDS[:3], exports, strict=True):
        gate.require(digests[field] == actual, "independent migration file digest mismatch")


def compare_migration_exports(origin, packet, inventory_export, archive_export, market_export):
    """Compare independently acquired projections; their source records still need authentication."""
    independent, inventory_sha = inventory_export
    archive, archive_sha = archive_export
    market, market_sha = market_export
    pin = archive_pin(origin)
    migration._keys(independent, ("pin", "inventory", "payoutLinks", "rewardLinks"), "independent inventory report")
    migration._keys(market, ("pin", "archiveReportSha256", "acceptedHistorySha256", "settlementHistorySha256",
                             *migration.MARKET_COUNTS), "independent market report")
    gate.require(all(encoded(report["pin"]) == encoded(pin) for report in (independent, market)),
                 "independent report checkpoint mismatch")
    gate.require(inventory_sha == packet["inventoryEvidence"], "independent inventory digest mismatch")
    inventory = packet["assets"]["inventory"]
    migration.compare_inventory(inventory, independent["inventory"])
    gate.require(encoded(independent["rewardLinks"]) == encoded(packet.get("rewardLinks", [])),
                 "reward links differ from independent export")
    obligations = {row["id"]: row for row in inventory["obligations"]}
    payouts = {row["key"]: row for row in origin["postInventory"].get("queuedNativePayouts", [])}
    links = migration._rows(independent["payoutLinks"], ("key", "obligationId", "payee", "beneficiary",
                            "verificationReceipt"), "independent payout link", key="key")
    gate.require(links.keys() == payouts.keys(), "incomplete independent native payout links")
    for key, link in links.items():
        migration._hash(link["verificationReceipt"], 64, "missing payout verification evidence")
        migration._hash(link["obligationId"], 128, "missing payout obligation id")
        debt = obligations.pop(link["obligationId"], None)
        gate.require(debt and link["payee"] == payouts[key]["payee"] and
                     link["beneficiary"] == debt["beneficiary"] and debt["quantity"] == payouts[key]["sompi"],
                     "native payout differs from preserved obligation")

    archive_result(origin, archive)
    gate.require(market["archiveReportSha256"] == archive_sha and market_sha == inventory["market"]["reconciliation"],
                 "market reconciliation digest mismatch")
    for field in ("acceptedHistorySha256", "settlementHistorySha256"):
        migration._hash(market[field], 64, "missing independent market history evidence")
    gate.require(len({inventory_sha, archive_sha, market_sha, market["acceptedHistorySha256"],
                      market["settlementHistorySha256"]}) == 5, "distinct independent records required")
    for count in migration.MARKET_COUNTS:
        migration._daa(market[count], "independent market history count")
        gate.require(market[count] == inventory["market"][count] and
                     (count not in archive or market[count] == archive[count]), "independent market history differs")
    return dict(independentInventoryCompared=True, nativePayoutObligationsCompared=len(links),
                independentMarketHistoryCompared=True, marketSettlementVerified=False)


def parent_inventory_audit(pin, packet, digests, manifest_sha, archive):
    """Report auditable inputs after the independent comparisons have succeeded."""
    roster = packet["recovery"]
    return {
        "scope": "historical_parent_inventory_evidence",
        "parentInventoryReady": False,
        "selectedPointValues": {
            "anchor": {
                "block": pin["block"], "daa_score": pin["daa"], "blue_score": pin["blue"],
                "palw_state": pin["vestingStateRoot"],
            },
            "utxo_commitment": pin["utxoCommitment"],
        },
        "enrollmentProjectionValues": {
            "prior_policy": roster["prior_policy"],
            "prior_policy_generation": roster["crypto_generation"],
            "recovery_roster": roster["roster_commitment"],
            "emergency_plan": roster["plan"]["commitment"],
        },
        "evidenceSha256": dict(digests, manifestSha256=manifest_sha),
        "marketArchiveProjection": {
            "scope": archive["scope"],
            "reconciliation": archive["reconciliation"],
        },
        "missingParentInventoryFields": {
            "evm_commitment": "selected-block EVM commitment",
            "owner_registry": "canonical owner registry from authenticated selected state",
            "key_generations": "canonical key-generation registry from authenticated selected state",
            "migration": "canonical migration commitment for authenticated legacy and PQ authorizations",
            "frozen_assets": "canonical commitment to the preserved frozen rights",
            "outstanding_contracts": "canonical commitment to retained obligations and their original terms",
            "market_close": "complete accepted order, settlement and EVM history reconciliation from the selected parent",
            "audited_code": "canonical audited code commitment",
        },
        "unverifiedRequirements": [
            "actual activation-boundary selection",
            "enrollment authority, key possession and signatures",
            "selected-state reconstruction of canonical inventory commitments",
        ],
    }


def vesting_queue_key(kind, claim, payout):
    """Mirror palw_vesting_payout_key_v1 and palw_panel_payout_key_v1."""
    if kind == "producer":
        domain, prefix, source = b"misaka-palw/state-v2/vesting-payout/v1", "00", claim
    else:
        gate.require(kind == "seat", "invalid vesting queue kind")
        domain, prefix, source = b"misaka-palw/state-v2/panel-payout/v1", "fe", payout
    return prefix + hashlib.blake2b(bytes.fromhex(source), key=domain).hexdigest()[2:]


def vesting_summary(origin):
    """Separate amounts still in vesting from entries already moved to a payout queue."""
    view = origin.get("nativeVesting")
    if view is None:
        return None
    legs = view["payees"]
    totals = {kind: sum(int(leg["sompi"]) for leg in legs if leg["kind"] == kind)
              for kind in ("producer", "seat")}
    gate.require(sum(totals.values()) + int(view["reserveSompi"]) == int(origin["liveSompi"]),
                 "vesting recipients and reserve differ from outstanding amount")
    return dict(reportSha256=view["reportSha256"], liveRows=origin["liveRows"], zeroRows=view["zeroRows"],
                liveSompi=origin["liveSompi"], producerSompi=str(totals["producer"]), seatSompi=str(totals["seat"]),
                reserveSompi=view["reserveSompi"], positivePayeeLegs=len(legs),
                distinctPositiveQueueKeys=len({vesting_queue_key(leg["kind"], leg["claim"], leg["payout"]) for leg in legs}),
                ownershipVerified=False, settlementVerified=False)


def check_vesting_replay(origin, expected, *, independent=False):
    """Compare the complete native exporter output to a separately obtained SHA-256."""
    if expected is None:
        gate.require(not independent or origin["liveRows"] == 0, "missing native vesting replay digest")
        return False
    view = origin.get("nativeVesting")
    gate.require(view is not None and view["reportSha256"] == expected, "native vesting replay mismatch")
    return True


def attach_vesting(origin, directory):
    """Join separately authenticated native legs, keeping zero rows and reserves out of owner rights."""
    report, digest = load(directory / "post-vesting.json")
    cp = origin["checkpoint"]
    gate.require(type(report["version"]) is int and report["version"] == 1 and
                 report["selectedBlock"] == cp["block"] and report["palwRoot"] == origin["vestingRoot"]
                 and gate.uint(report["daa"]) and report["daa"] == cp["daa"], "wrong vesting snapshot")
    rows = report["nativeVesting"]
    gate.require(type(rows) is list and len(rows) == origin["liveRows"], "wrong vesting count")
    seen = set()
    positive = []
    total = reserve = empty = 0
    previous = None
    for row in rows:
        claim = row["claim"]
        key = row["expiryDaa"], claim
        gate.require(gate.digest64(claim) and claim not in seen and gate.digest64(row["class"])
                     and gate.uint(row["expiryDaa"]) and gate.uint(row["finalDaa"]) and row["finalDaa"] <= cp["daa"]
                     and row["finalDaa"] <= row["expiryDaa"]
                     and (row["maturedAt"] is None or gate.uint(row["maturedAt"])
                          and row["finalDaa"] <= row["maturedAt"] <= cp["daa"])
                     and (previous is None or previous < key), "invalid vesting order or claim")
        previous = key
        seen.add(claim)
        legs = row["legs"]
        gate.require(type(legs) is list and len(legs) >= 2, "missing vesting legs")
        amount = 0
        for i, leg in enumerate(legs):
            kind = "producer" if i == 0 else "reserve" if i == len(legs) - 1 else "seat"
            gate.require(leg["kind"] == kind, "invalid vesting leg order")
            migration._quantity(leg["sompi"], "invalid leg amount")
            value = int(leg["sompi"])
            gate.require(gate.uint(value), "leg amount overflow")
            amount += value
            if kind == "reserve":
                gate.require(leg["bond"] is leg["payout"] is leg["queueKey"] is None, "reserve has a payee")
                reserve += value
            else:
                gate.require(isinstance(leg["bond"], str) and re.fullmatch(r"[a-f0-9]{128}:(0|[1-9][0-9]{0,9})", leg["bond"])
                             and int(leg["bond"].split(":")[1]) < 2**32 and gate.digest64(leg["payout"]),
                             "invalid vesting payee")
                gate.require(leg["queueKey"] == vesting_queue_key(kind, claim, leg["payout"]), "wrong vesting queue key")
                if value:
                    positive.append(dict(claim=claim, legIndex=i, **{k: leg[k] for k in ("kind", "bond", "payout", "sompi")}))
        gate.require(str(amount) == row["sompi"], "wrong vesting subtotal")
        empty += amount == 0
        total += amount
    gate.require(str(total) == report["liveSompi"] == origin["liveSompi"], "wrong native vesting sum")
    return dict(origin, nativeVesting=dict(reportSha256=digest, zeroRows=empty, reserveSompi=str(reserve), payees=positive))


def check_vesting_rights(origin, packet, rights):
    rewards = {r["id"]: r for r in rights if r["kind"] == "reward"}
    if "nativeVesting" not in origin:
        gate.require(not origin["liveRows"] and origin["liveSompi"] == "0" and not rewards,
                     "live native rewards differ or detailed export missing")
        return
    links = packet["rewardLinks"]
    legs = origin["nativeVesting"]["payees"]
    gate.require(type(links) is list and len(links) == len(legs) == len(rewards), "incomplete native rewards")
    for link, leg in zip(links, legs, strict=True):
        gate.require(set(link) == {"claim", "legIndex", "rightId", "owner", "verificationReceipt"}
                     and link["claim"] == leg["claim"] and gate.uint(link["legIndex"])
                     and link["legIndex"] == leg["legIndex"], "wrong native reward link")
        migration._hash(link["verificationReceipt"], 64, "missing payee evidence")
        right = rewards.pop(link["rightId"], None)
        gate.require(right and right["owner"] == link["owner"] and right["quantity"] == leg["sompi"],
                     "wrong native reward beneficiary or amount")


def check_positions(origin, rights):
    if "postInventory" not in origin:
        return
    legacy = set(origin["postInventory"]["legacyLines"])
    expected = sorted((r["asset"], r["owner"], r["quantity"]) for r in origin["postInventory"]["holdings"])
    actual = sorted((r["asset"], r["owner"], r["quantity"]) for r in rights
                    if r["kind"] == "position" and r["asset"] in legacy)
    gate.require(actual == expected, "missing, repeated or changed legacy POSITION")


def blank(origin):
    data = recovery.template()
    genesis = origin["checkpoint"]["genesis"]
    data.update(network=recovery.network_id(bytes.fromhex(genesis)).hex(), genesis=genesis)
    assets = migration.template()
    for holding in origin.get("postInventory", {}).get("holdings", []):
        right = dict(holding, kind="position", id=None, terms=None)
        assets["inventory"]["rights"].append(right)
        assets["migration"]["rights"].append(dict(right, disposition=None, recipient=None))
    version = 2 if "postInventory" in origin else 1
    extra = {}
    if "nativeVesting" in origin:
        version = 3
        extra["rewardLinks"] = [dict(claim=leg["claim"], legIndex=leg["legIndex"], rightId=None,
                                    owner=None, verificationReceipt=None) for leg in origin["nativeVesting"]["payees"]]
    return dict(format=f"t12-offline-inventory-{version}", source=origin, recovery=data, assets=assets,
                ownerRecords=[], enrollmentEvidence=None, inventoryEvidence=None, **extra)


def check_source(origin, packet):
    skeleton = blank(origin)
    gate.require(type(packet) is dict and packet.keys() == skeleton.keys()
                 and packet["format"] == skeleton["format"] and encoded(packet["source"]) == encoded(origin),
                 "wrong source or preparation format")
    return skeleton


def enrollment_inputs(origin, packet):
    check_source(origin, packet)
    roster = recovery.check(packet["recovery"])
    migration._hash(packet["enrollmentEvidence"], 64, "missing enrollment evidence")
    return roster


def review(origin, packet):
    """Cross-check projections. Signed bytes and ledger membership require independent verification."""
    roster = enrollment_inputs(origin, packet)
    assets = migration_inputs(origin, packet)
    gate.require(packet["enrollmentEvidence"] != packet["inventoryEvidence"], "distinct evidence required")
    return dict(scope="offline_consistency_only", captureSha256=origin["captureSha256"], recovery=roster, assets=assets)


def migration_inputs(origin, packet):
    skeleton = check_source(origin, packet)
    domain = skeleton["recovery"]
    gate.require(all(packet["recovery"][k] == domain[k] for k in ("network", "genesis")), "wrong migration domain")
    assets = migration.check(packet["assets"])
    migration._hash(packet["inventoryEvidence"], 64, "missing inventory evidence")
    rights = packet["assets"]["inventory"]["rights"]
    check_positions(origin, rights)
    check_vesting_rights(origin, packet, rights)
    dest = packet["assets"]["migration"]
    by_owner = {r["owner"]: r for r in dest["registrations"]}
    expected = {r["id"]: r["owner"] for r in dest["rights"] if r["disposition"] == "migrate"}
    seen = set()
    authorized_owners = set()
    gate.require(type(packet["ownerRecords"]) is list, "invalid owner records")
    for row in packet["ownerRecords"]:
        migration._keys(row, OWNER_RECORD_FIELDS, "wrong owner evidence fields")
        migration._hash(row["owner"], 128, "invalid owner")
        match = by_owner.get(row["owner"])
        gate.require(match and all(row[k] == match[k] for k in ("recipient", "pqKey", "statement", "verificationReceipt"))
                     and row["checkpoint"] == origin["checkpoint"]["block"]
                     and all(row[k] == domain[k] for k in ("network", "genesis")),
                     "wrong owner registration or chain")
        gate.require(row["owner"] not in authorized_owners, "reused owner statement")
        gate.require(gate.uint(row["nonce"]) and gate.uint(row["deadlineDaa"])
                     and origin["checkpoint"]["daa"] < row["deadlineDaa"] < 2**64 - 1,
                     "invalid nonce or expired migration evidence")
        authorized_owners.add(row["owner"])
        gate.require(type(row["rights"]) is list and row["rights"], "missing approved rights")
        for right in row["rights"]:
            migration._hash(right, 128, "invalid right")
            gate.require(right not in seen and expected.get(right) == row["owner"], "wrong or reused authority")
            seen.add(right)
    gate.require(seen == expected.keys(), "incomplete authorization coverage")
    return assets


def gaps(origin, packet):
    """List missing public fields without echoing supplied values or inferring a zero balance."""
    skeleton = check_source(origin, packet)
    missing = []
    row_fields = {
        "assets.inventory.rights": migration.RIGHT_FIELDS,
        "assets.migration.rights": (*migration.RIGHT_FIELDS, "disposition", "recipient"),
        "assets.inventory.obligations": migration.OBLIGATION_FIELDS,
        "assets.migration.obligations": migration.OBLIGATION_FIELDS,
        "assets.migration.registrations": migration.REGISTRATION_FIELDS,
        "ownerRecords": OWNER_RECORD_FIELDS,
    }

    def visit(form, submitted, prefix):
        if isinstance(form, dict):
            gate.require(type(submitted) is dict and submitted.keys() == form.keys(), "unexpected submission shape")
            for key, child in form.items():
                visit(child, submitted[key], f"{prefix}.{key}" if prefix else key)
        elif isinstance(form, list):
            gate.require(type(submitted) is list, "invalid collection")
            if prefix == "recovery.seats":
                gate.require(4 <= len(submitted) <= 64 and len(submitted) % 3 == 1, "invalid seat count")
                for i, row in enumerate(submitted):
                    visit(form[0], row, f"{prefix}[{i}]")
            elif prefix == "rewardLinks":
                gate.require(len(form) == len(submitted), "missing native reward links")
                for i, row in enumerate(submitted):
                    visit(form[i], row, f"{prefix}[{i}]")
            elif prefix in row_fields:
                row_form = dict.fromkeys(row_fields[prefix])
                for i, row in enumerate(submitted):
                    visit(row_form, row, f"{prefix}[{i}]")
                if form:
                    check_positions(origin, submitted)
        elif submitted is None:
            missing.append(prefix)

    visit(skeleton, packet, "")
    inventory = packet["assets"]["inventory"]
    rewards = [r for r in inventory["rights"] if r.get("kind") == "reward"]
    return dict(scope="missing_fields_only", missingFields=missing,
                nativeVestingRows=origin["liveRows"],
                expectedNativeRewards=len(origin["nativeVesting"]["payees"]) if "nativeVesting" in origin else None, suppliedNativeRewards=len(rewards),
                submittedOwnerStatements=len(packet["ownerRecords"]), captureSha256=origin["captureSha256"])


def market_summary(origin, report):
    """Check the output of palw-market-migration-audit, not the tip's EVM order history."""
    cp = origin["checkpoint"]
    gate.require(type(report["version"]) is int and report["version"] == 1 and
                 report["selectedBlock"] == cp["parent"] and report["palwRoot"] == cp["parentStateRoot"]
                 and gate.uint(report["daa"]) and report["daa"] <= cp["daa"], "market parent mismatch")
    for field in ("models", "legacyHoldings", "retainedClaims", "queuedNativePayouts"):
        gate.require(type(report[field]) is list, "invalid market export")
    models = {}
    for row in report["models"]:
        line = row["line"]
        gate.require(gate.digest64(line) and line not in models, "invalid or duplicate model")
        models[line] = row["convertedAmounts"]
    holders = {}
    seen = set()
    for row in report["legacyHoldings"]:
        line = row["line"]
        migration._hash(row["legacyOwner"], 128, "invalid legacy owner")
        pair = (line, row["legacyOwner"])
        gate.require(models.get(line) is not None and pair not in seen, "unknown or duplicate holding")
        seen.add(pair)
        for key in ("whole", "atoms"):
            migration._quantity(row[key], "invalid POSITION amount")
        gate.require(int(row["atoms"]) == int(row["whole"]) * 100_000_000, "POSITION scale mismatch")
        holders[line] = holders.get(line, 0) + int(row["atoms"])
    for line, amounts in models.items():
        if amounts is not None:
            for field in ("holderAtoms", "inventoryAtoms", "issuedAtoms", "retiredAtoms",
                          "realSompi", "lockedSeedSompi", "virtualSompi"):
                migration._quantity(amounts[field], "invalid market quantity")
                gate.require(int(amounts[field]) < 2**128, "market quantity overflow")
            gate.require(int(amounts["inventoryAtoms"]) > 0 and int(amounts["issuedAtoms"]) ==
                         sum(int(amounts[k]) for k in ("holderAtoms", "inventoryAtoms", "retiredAtoms")),
                         "POSITION supply mismatch")
            gate.require(int(amounts["realSompi"]) >= int(amounts["lockedSeedSompi"]) and
                         0 < int(amounts["realSompi"]) + int(amounts["virtualSompi"]) < 2**128,
                         "market reserve mismatch")
            gate.require(int(amounts["holderAtoms"]) == holders.get(line, 0), "POSITION totals differ")
    payouts = migration._rows(report["queuedNativePayouts"], ("key", "payee", "sompi"), "native payout", key="key")
    for payout in payouts.values():
        migration._hash(payout["payee"], 128, "invalid legacy payee")
        migration._quantity(payout["sompi"], "invalid legacy payout")
        gate.require(int(payout["sompi"]) < 2**64, "native payout exceeds u64")
    return dict(scope="parent_palw_inventory_only", marketSettlementVerified=False, parentDaa=report["daa"],
                modelLines=len(models), legacyHoldings=len(seen), distinctLegacyOwners=len({o for _, o in seen}),
                retainedClaims=len(report["retainedClaims"]),
                queuedNativePayouts=len(report["queuedNativePayouts"]),
                queuedSompi=str(sum(int(row["sompi"]) for row in report["queuedNativePayouts"])),
                captureSha256=origin["captureSha256"])


def ledger_preparation(origin, directory):
    """Derive the frozen POSITION component directly from the selected history.
    A missing component is never interpreted as an empty or approved ledger.
    """
    gate.require(directory is not None and "postInventory" in origin, "selected child evidence required")
    view = origin["postInventory"]
    report, digest = load(directory / "post-market.json")
    gate.require(digest == view["marketSha256"], "changed market export")
    cp = origin["checkpoint"]
    rows = sorted(report["legacyHoldings"], key=lambda r: (r["line"], r["legacyOwner"]))
    gate.require(not any(m["convertedAmounts"] is not None and m["moe3AlreadyExists"] is not False
                         for m in report["models"]), "overlapping legacy and MOE3 market")
    component = hashlib.sha3_512(b"MISAKA/testnet-12/precut/frozen-whole-positions/v1")
    component.update(bytes.fromhex(cp["block"]))
    for n in (cp["daa"], cp["blue"]):
        component.update(n.to_bytes(8, "little"))
    component.update(bytes.fromhex(origin["vestingRoot"]))
    component.update(len(rows).to_bytes(8, "little"))
    projected = []
    for row in rows:
        units, since = int(row["whole"]), row["holdingSinceDaa"]
        gate.require(0 < units < 2**64 and (since is None or gate.uint(since) and since <= cp["daa"]),
                     "invalid POSITION tenure or units")
        component.update(bytes.fromhex(row["line"]))
        component.update(bytes.fromhex(row["legacyOwner"]))
        component.update(units.to_bytes(8, "little"))
        component.update(b"\x00" if since is None else b"\x01" + since.to_bytes(8, "little"))
        projected.append(dict(asset=row["line"], owner=row["legacyOwner"], quantity=row["atoms"],
                              holdingSinceDaa=since, disposition="freeze", recipient=row["legacyOwner"]))
    summary = dict(version=1, selectedBlock=cp["block"], daa=cp["daa"], blue=cp["blue"],
                   palwRoot=origin["vestingRoot"], frozenWholePositions=component.hexdigest(),
                   rows=len(rows), activationAllowed=False, ledgerWrites=False)
    receipt = directory / "post-frozen-positions.json"
    compared = False
    if receipt.exists():
        actual, _ = load(receipt)
        gate.require(encoded(actual) == encoded(summary), "selected POSITION component mismatch")
        compared = True
    return dict(scope="selected_legacy_positions_only", manualSubmissionRequired=False,
                recoveryEnrollmentVerified=False, emergencyPlanVerified=False,
                inventoryComplete=False, componentReceiptMatched=compared,
                component=summary, positions=projected, captureSha256=origin["captureSha256"],
                nativeVestingReview=vesting_summary(origin),
                queuedNativePayouts=len(report["queuedNativePayouts"]),
                queuedSompi=str(sum(int(row["sompi"]) for row in report["queuedNativePayouts"])))


def safe_reason(error):
    # Parser and filesystem exceptions may contain submitted values or paths.
    if isinstance(error, FileNotFoundError):
        return "required evidence file missing"
    if type(error) is ValueError and re.fullmatch(r"[a-zA-Z0-9 _.:,-]{1,140}", str(error)):
        return str(error)
    return "invalid or unavailable evidence"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, required=True)
    parser.add_argument("--post-directory", type=Path)
    parser.add_argument("--vesting-replay-sha256",
                        help="SHA-256 of a separate native --vesting replay at the same committed root")
    parser.add_argument("--independent-inventory", type=Path,
                        help="separate JSON with pin, inventory (coverage, rights, obligations), payoutLinks and rewardLinks")
    parser.add_argument("--recorded-market-history", type=Path, help="same-pin t12-market-close JSON")
    parser.add_argument("--independent-market-history", type=Path,
                        help="same-pin JSON with archiveReportSha256, acceptedHistorySha256, settlementHistorySha256 and seven counts")
    parser.add_argument("--independent-enrollment", type=Path, help="same-pin audited recovery JSON")
    parser.add_argument("--independent-digests", type=Path, help="JSON with SHA-256 pins of independently acquired records")
    parser.add_argument("--independent-digests-sha256", help="digest manifest SHA-256 obtained from an independent source")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--capture", nargs=4, type=int, metavar="PORT")
    mode.add_argument("--capture-post", nargs=4, type=int, metavar="PORT")
    mode.add_argument("--from-ledger", action="store_true",
                      help="review selected legacy POSITION rows, native payout queues and available vesting legs")
    mode.add_argument("--template", action="store_true")
    mode.add_argument("--commitments", type=Path)
    mode.add_argument("--check-enrollment", type=Path, help="check only recovery roster, plan and declared capacity")
    mode.add_argument("--check-migration", type=Path, help="check only old ownership, evidence and dispositions")
    mode.add_argument("--check", type=Path)
    mode.add_argument("--check-independent", type=Path, help="joint check requiring four independent records and their pinned digest manifest")
    mode.add_argument("--independent-templates", action="store_true", help="print inventory, market, enrollment and digest templates")
    mode.add_argument("--gaps", type=Path)
    mode.add_argument("--market", type=Path)
    mode.add_argument("--archive-pin", action="store_true")
    mode.add_argument("--archive-report", type=Path)
    mode.add_argument("--native-scope-report", type=Path, help="check a t12-market-close --native-scope measurement at the same pin")
    args = parser.parse_args()
    result = dict(activationAllowed=False, signaturesVerified=False, ledgerWrites=False,
                  independentInventoryCompared=False, independentMarketHistoryCompared=False,
                  independentEnrollmentCompared=False,
                  marketSettlementVerified=False)
    try:
        if args.capture or args.capture_post:
            gate.require(args.vesting_replay_sha256 is None, "vesting replay requires an existing capture")
        if args.capture:
            capture_local(args.capture, args.directory)
        origin = source(args.directory)
        if args.capture_post:
            gate.require(args.post_directory is not None, "new post directory required")
            capture_local(args.capture_post, args.post_directory, origin)
            result.update(scope="post_capture_only", captureSha256=origin["captureSha256"])
            print(json.dumps(result, sort_keys=True))
            return 0
        if args.post_directory:
            origin = attach_post_inventory(origin, args.post_directory)
            if (args.post_directory / "post-vesting.json").exists():
                origin = attach_vesting(origin, args.post_directory)
        result["nativeVestingReplayDigestMatched"] = check_vesting_replay(
            origin, args.vesting_replay_sha256, independent=args.check_independent is not None)
        if args.from_ledger:
            gate.require(not any((args.independent_inventory, args.recorded_market_history,
                                 args.independent_market_history, args.independent_enrollment,
                                 args.independent_digests, args.independent_digests_sha256)),
                         "external records are not ledger inputs")
            result.update(ledger_preparation(origin, args.post_directory))
            print(json.dumps(result, sort_keys=True, allow_nan=False))
            return 0
        if args.archive_pin:
            print(json.dumps(archive_pin(origin), indent=2, sort_keys=True))
            return 0
        if args.template:
            print(json.dumps(blank(origin), indent=2, allow_nan=False))
            return 0
        if args.independent_templates:
            print(json.dumps(independent_templates(origin), indent=2, allow_nan=False))
            return 0
        paths = (args.independent_inventory, args.recorded_market_history, args.independent_market_history)
        exports = None
        independent_options = (args.independent_enrollment, args.independent_digests, args.independent_digests_sha256)
        if args.check_independent:
            gate.require(all(paths + independent_options), "four independent records and a pinned digest manifest required")
            exports = tuple(load(path) for path in paths)
            digests, manifest_sha = load(args.independent_digests)
            check_independent_digests(digests, manifest_sha, args.independent_digests_sha256, exports)
        elif any(paths + independent_options):
            gate.require(args.check or args.check_migration, "comparison files require a migration check")
            gate.require(not any(independent_options), "audit and digest options require --check-independent")
            gate.require(all(paths), "independent inventory, recorded and independent market history required")
            exports = tuple(load(path) for path in paths)
        if args.check or args.check_independent:
            packet, digest = load(args.check or args.check_independent)
            gate.require("postInventory" in origin, "post-state inventory required for migration check")
            review_result = review(origin, packet)
            compared = compare_migration_exports(origin, packet, *exports) if exports else {}
            if args.check_independent:
                pin = archive_pin(origin)
                review_result["recovery"] = recovery.compare_enrollment(
                    packet, recovery.read_evidence(args.independent_enrollment),
                    audit_sha256=digests["enrollmentSha256"], selected_parent=pin["block"],
                    selected_state=pin["vestingStateRoot"],
                )
                compared["independentEnrollmentCompared"] = True
                compared["parentInventoryAudit"] = parent_inventory_audit(pin, packet, digests, manifest_sha, exports[1][0])
            result.update(review_result, **compared, inputSha256=digest, postInventoryCompared=True)
        elif args.check_enrollment:
            packet, digest = load(args.check_enrollment)
            result.update(scope="offline_enrollment_only", recovery=enrollment_inputs(origin, packet),
                          inputSha256=digest, captureSha256=origin["captureSha256"], migrationChecked=False)
        elif args.check_migration:
            packet, digest = load(args.check_migration)
            gate.require("postInventory" in origin, "post-state inventory required for migration check")
            assets = migration_inputs(origin, packet)
            compared = compare_migration_exports(origin, packet, *exports) if exports else {}
            result.update(scope="offline_migration_only", assets=assets, **compared,
                          inputSha256=digest, captureSha256=origin["captureSha256"], enrollmentChecked=False)
        elif args.gaps:
            packet, _ = load(args.gaps)
            result.update(gaps(origin, packet))
        elif args.native_scope_report:
            report, digest = load(args.native_scope_report)
            result.update(native_scope_result(origin, report), nativeScopeSha256=digest,
                          captureSha256=origin["captureSha256"], block=origin["checkpoint"]["block"],
                          child=origin["postInventory"]["child"], postCaptureSha256=origin["postInventory"]["captureSha256"],
                          postExportSha256=origin["postInventory"]["exportSha256"])
        elif args.archive_report:
            report, digest = load(args.archive_report)
            result.update(archive_result(origin, report), archiveReportSha256=digest,
                          captureSha256=origin["captureSha256"], block=origin["checkpoint"]["block"],
                          child=origin["postInventory"]["child"], postCaptureSha256=origin["postInventory"]["captureSha256"],
                          postExportSha256=origin["postInventory"]["exportSha256"])
        elif args.market:
            report, digest = load(args.market)
            result.update(market_summary(origin, report), marketSha256=digest)
        elif args.commitments:
            packet, _ = load(args.commitments)
            check_source(origin, packet)
            result.update(scope="unsigned_references_only", **recovery.commitments(packet["recovery"]))
        else:
            result.update(scope="capture_only", captureSha256=origin["captureSha256"])
    except (OSError, KeyError, ValueError, AttributeError, TypeError, RecursionError, RuntimeError,
            OverflowError, EOFError, IndexError) as error:
        # Never echo raw input, file contents, RPC details or caller-supplied keys.
        result.update(status="incomplete", reason=safe_reason(error))
        print(json.dumps(result))
        return 2
    print(json.dumps(result, sort_keys=True, allow_nan=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())

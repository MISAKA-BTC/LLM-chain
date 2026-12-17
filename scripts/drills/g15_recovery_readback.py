"""Inventory RFC-0020 G15 coverage from pinned, previously captured isolated four-node evidence.

Supply an ordinary same-claim transfer accepted.json and the corresponding pacer's
after.json. The report identifies control observations and missing fault evidence.
Exit 2 means G15 remains unobserved. Exit 1 means an invalid input. No RPC or writes.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import sys
from uuid import UUID

CASES = {
    "tb1-randomness-failure": ("scripts/drills/tb1_common_recovery_request.py",
        "original failed round, original journal and frozen inputs, unique permitted recovery and successor round"),
    "no-natural-winner": ("docs/rfc/0004-fow1-execution-and-ticket.md",
        "original job and eligibility window, zero natural winners and zero reward, ordinary next job"),
    "single-model-stopped": ("consensus/core/src/palw_model_pause_v1.rs",
        "selected pause transition, another eligible model's accepted work, retained duties of the stopped model"),
    "all-models-or-miners-unavailable": ("scripts/drills/rfc12_acceptance_judgement.py",
        "eligible population, last safe frontier, held finality and first recovered normal job; unique settlement after restart and reorg"),
    "required-verifier-absent": ("scripts/drills/isolated-resident-controller/acceptance/observe_successor_four.py",
        "original verification contract and deadline, absence, contract-permitted reassignment or terminal attempt without credit"),
    "court-backlog": ("consensus/core/src/palw_state_v2/qf1_terminal_court/expiry_tests.rs",
        "individual unresolved duties, original deadlines and bonds, affected maturity hold, unique disposition and release"),
    "market-stopped-or-empty-reserve": ("consensus/core/src/palw_model_market_v1/moe3/trade.rs",
        "selected reserve and market state, ordinary sell refusal above reserve, unaffected transfer and service in the fault window"),
}
COMMON_MISSING = [
    "native before/during/after records bound to the same fault, original contract and profile",
    "safe and settled frontiers, ordinary payment inclusion and spendable finality, job and certification progress",
    "raw transition cause, recovery point, elapsed time and DAA, four-node converged recovery",
]


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def unique(items):
    row = {}
    for key, value in items:
        require(key not in row, "duplicate key " + key)
        row[key] = value
    return row


def read_pinned(arg):
    path, digest = arg
    data = Path(path).read_bytes()
    require(hashlib.sha256(data).hexdigest() == digest, "input SHA-256 differs: " + path)
    return json.loads(data, object_pairs_hook=unique, parse_constant=lambda x: invalid(x))


def invalid(value):
    raise ValueError("non-finite JSON value: " + value)


def eq(left, right):
    return json.dumps(left, sort_keys=True, allow_nan=False) == json.dumps(right, sort_keys=True, allow_nan=False)


def hex_id(value, digits):
    return isinstance(value, str) and re.fullmatch("[a-f0-9]{%d}" % digits, value) is not None and int(value, 16) != 0


def uint(value):
    return type(value) is int and 0 <= value < 2**64


def checkpoint(state):
    nodes = state["nodes"]
    require(eq([n["node"] for n in nodes], [1, 2, 3, 4]),
            "four distinct indexed node observations required")
    ids = [UUID(n["peerId"]) for n in nodes]
    require(len(set(ids)) == 4 and all(i.int for i in ids), "four distinct native peer IDs required")
    head = state["checkpoint"]
    profile = nodes[0]["profile"]
    require(all(hex_id(head[k], n) for k, n in (("block",128),("parent",128),("genesis",128),("params",64),
                ("schedule",64),("utxoCommitment",128),("palwCommitment",128))) and uint(head["daa"]) and uint(head["blue"])
            and hex_id(profile["profileId"],128) and profile["genesis"] == head["genesis"], "invalid checkpoint/profile")
    for node in nodes:
        snapshot = node["snapshot"]["checkpoint"]
        header = node["body"]["header"]
        require(eq(node["checkpoint"], head) and eq(node["profile"], profile) and eq(snapshot, nodes[0]["snapshot"]["checkpoint"])
                and all(eq(snapshot[k],v) for k,v in head.items()), "four-node native source differs")
        require(all(eq(header[k], head[field]) for k, field in (("hash","block"),("blueScore","blue"),
                ("daaScore","daa"),("palwStateRoot","palwCommitment"),("utxoCommitment","utxoCommitment")))
                and head["parent"] in header["parentsByLevel"][0] and node["body"]["parent"] == head["parent"], "native selected header differs")
    return dict(profile=profile["profileId"], genesis=head["genesis"], selectedBlock=head["block"],
                daa=head["daa"], blue=head["blue"], utxoCommitment=head["utxoCommitment"],
                palwCommitment=head["palwCommitment"], peerIds=[str(i) for i in ids])


def review(state, acceptance):
    require(acceptance["schema"] == "same-claim-replacement-ordinary-acceptance-v1", "wrong acceptance family")
    submitted = acceptance["submitted"]
    require(submitted["schema"] == "same-claim-replacement-transfer-submitted-v1", "ordinary transfer control required")
    txid = acceptance["transactionId"]
    require(hex_id(txid, 128) and txid == submitted["transactionId"], "transfer identity differs")
    nodes = state["nodes"]
    obs = acceptance["observations"]
    head = state["checkpoint"]
    require(eq([n["node"] for n in obs], [1, 2, 3, 4]), "four indexed transfer observations required")
    require(eq(nodes[0]["snapshot"]["checkpoint"], acceptance["source"]), "acceptance source differs")
    require(eq(submitted["context"],acceptance["context"]) and submitted["planSha256"] == acceptance["planSha256"],
            "transfer plan or context differs")
    expected = submitted["expectedOutputs"]
    require(isinstance(expected, list) and expected, "missing expected outputs")
    for node, observation in zip(nodes, obs):
        require(eq(observation["outputs"], obs[0]["outputs"]) and eq(node["transactions"][txid]["outputs"],
                [dict(scriptPublicKey=i["script"], value=i["amount"]) for i in expected]),
                "four-node accepted transaction or output evidence differs")
        require(observation["acceptingBlock"] in (head["parent"], head["block"])
                and observation["acceptingBlock"] == obs[0]["acceptingBlock"], "acceptance outside evidenced selected edge")
        backing = node["backing"]
        require(backing["available"] is True and backing["sink"] == head["block"] and uint(node["virtualDaa"])
                and eq(backing["virtualDaa"], node["virtualDaa"]), "native outpoint reads do not bind selected sink")
        require(len(observation["outputs"]) == len(expected), "wrong transfer output count")
        for index, (coin, intent) in enumerate(zip(observation["outputs"], expected)):
            point = {"transactionId": txid, "index": index}
            public = [r for r in node["publicUtxos"] if eq(r["outpoint"], point)]
            require(eq(coin["outpoint"], point) and len(public) == 1 and eq(public[0], coin), "public UTXO differs")
            native = [r for r in backing["outpoints"] if r["outpoint"] == f"{txid}:{index}"]
            require(len(native) == 1 and native[0]["present"] is True, "ordinary output missing or ambiguous")
            row = native[0]
            entry = coin["utxoEntry"]
            require(coin["address"].startswith("misakadev:") and coin["address"] == intent["address"]
                    and uint(row["amount"]) and 0 < row["amount"] and eq(row["amount"],intent["amount"])
                    and eq(entry["amount"],row["amount"]) and uint(row["blockDaaScore"]) and row["blockDaaScore"] <= head["daa"]
                    and eq(entry["blockDaaScore"],row["blockDaaScore"])
                    and entry["isCoinbase"] is row["isCoinbase"] is False and eq(row["scriptVersion"],0)
                    and isinstance(row["scriptHex"],str) and re.fullmatch("(?:[0-9a-f]{2})+",row["scriptHex"])
                    and "0000"+row["scriptHex"] == entry["scriptPublicKey"] == intent["script"],
                    "native ordinary output terms differ")
    return dict(transfer=txid, acceptingBlock=obs[0]["acceptingBlock"],
                observedUnspentAmounts=[v["amount"] for v in expected])


def selected_transfer(state, transfer, proof):
    """Match the accepted transaction against four native selected-chain histories."""
    require(proof["schema"] == "same-claim-native-worker-acceptance-proof-v1"
            and eq(proof["selectedCheckpoint"], state["checkpoint"]), "proof checkpoint mismatch")
    rows = proof["fourNodeAcceptance"]
    require(eq([row["node"] for row in rows], [1, 2, 3, 4]), "four native histories required")
    txid = transfer["transfer"]
    expected = transfer["acceptingBlock"]
    history = rows[0]["history"]
    blocks = history["addedChainBlockHashes"]
    groups = history["acceptedTransactionIds"]
    require(not history["removedChainBlockHashes"] and blocks and blocks[-1] == state["checkpoint"]["block"]
            and all(hex_id(block, 128) for block in blocks) and len(set(blocks)) == len(blocks)
            and blocks == [g["acceptingBlockHash"] for g in groups], "unexpected selected proof path")
    hits = [g["acceptingBlockHash"] for g in groups for item in g["acceptedTransactionIds"] if item == txid]
    require(hits == [expected], "ordinary transfer must be accepted exactly once on the selected path")
    index = blocks.index(expected)
    require(0 < index < len(blocks) - 1, "selected acceptance lacks inclusion or proof child")
    receipt = dict(inclusionBlock=blocks[index-1], acceptingBlock=expected, proofChild=blocks[index+1])
    for row in rows:
        require(eq(row["history"], history) and eq(row["transactions"][txid], receipt),
                "native histories disagree on the selected transfer")
    return dict(transfer=txid, **receipt)


CHECKS = ("selected-ledger-agreement", "ordinary-transfer-outputs", "court-inventory-agreement",
          "adjacent-selected-transition", "selected-transfer-acceptance")


def checks_for(state=None, acceptance=None, prior=None, proof=None):
    checks = {}
    if state is not None:
        checks["selected-ledger-agreement"] = checkpoint(state)
        snapshots = [node["snapshot"] for node in state["nodes"]]
        keys = ("courtRows", "courtRowsSha256", "courtPrefixCounts")
        if any(any(key in snapshot for key in keys) for snapshot in snapshots):
            rows = [{key: snap[key] for key in keys} for snap in snapshots]
            row = rows[0]
            require(all(eq(r, row) for r in rows) and uint(row["courtRows"])
                    and hex_id(row["courtRowsSha256"], 64) and isinstance(row["courtPrefixCounts"], dict)
                    and all(uint(v) and v <= row["courtRows"] for v in row["courtPrefixCounts"].values()),
                    "four-node Court inventories differ")
            checks["court-inventory-agreement"] = row
    if acceptance is not None:
        require(state is not None, "acceptance requires a selected checkpoint")
        checks["ordinary-transfer-outputs"] = review(state, acceptance)
    if proof is not None:
        require(acceptance is not None, "native history requires the ordinary transfer receipt")
        checks["selected-transfer-acceptance"] = selected_transfer(state, checks["ordinary-transfer-outputs"], proof)
    if prior is not None:
        require(state is not None, "prior requires a current selected checkpoint")
        old = checkpoint(prior)
        new = checks["selected-ledger-agreement"]
        require(all(eq(old[k], new[k]) for k in ("profile", "genesis", "peerIds"))
                and eq(prior["nodes"][0]["profile"],state["nodes"][0]["profile"])
                and all(eq(prior["checkpoint"][k],state["checkpoint"][k]) for k in ("params","schedule"))
                and old["selectedBlock"] == state["checkpoint"]["parent"]
                and old["blue"] < new["blue"] and old["daa"] <= new["daa"],
                "prior does not match the observed selected parent")
        checks["adjacent-selected-transition"] = dict(parent=old["selectedBlock"], child=new["selectedBlock"],
                daaDelta=new["daa"] - old["daa"], blueDelta=new["blue"] - old["blue"])
    return {name:dict(status="PASS", observation=checks[name]) if name in checks else
            dict(status="NOT_OBSERVED") for name in CHECKS}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pacer", nargs=2, metavar=("AFTER_JSON","SHA256"))
    parser.add_argument("--acceptance", nargs=2, metavar=("ACCEPTED_JSON","SHA256"))
    parser.add_argument("--prior", nargs=2, metavar=("PARENT_PACER_JSON","SHA256"))
    parser.add_argument("--proof", nargs=2, metavar=("TRANSACTION_PROOF_JSON","SHA256"))
    parser.add_argument("--check", choices=CHECKS, help="exit 0 when this individual observation passes")
    args = parser.parse_args()
    try:
        pairs = [args.pacer, args.acceptance, args.prior, args.proof]
        checks = checks_for(*(read_pinned(pair) if pair else None for pair in pairs))
        result = dict(schema="misaka.g15.evidence-inventory.v1", status="NOT_OBSERVED", checks=checks,
                      inputs={k: p[1] for k,p in zip(("pacer","acceptance","prior","proof"),pairs) if p},
                      missingForAllCases=COMMON_MISSING,
                      cases={k:dict(status="NOT_OBSERVED", source=source, missing=missing)
                             for k,(source,missing) in CASES.items()})
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0 if args.check and checks[args.check]["status"] == "PASS" else 2
    except (OSError, TypeError, ValueError, KeyError, IndexError, AttributeError) as exc:
        print(json.dumps(dict(status="INVALID_EVIDENCE",error=str(exc))),file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())

"""Read public account drill observations on a stopped fleet. No signing, RPC or chain validation."""
import argparse
import hashlib
import json
import os
from pathlib import Path

from paid_archive_file import read_public
from paid_devnet_archival_readback import sha, verify_native_profile, verify_phase
from paid_devnet_checkpoint_four import archival_stores
from paid_native_pq_account import FEES, FLOAT, check_stage, keyed, network_domain, progress, wallet_state
from paid_native_pq_history import check_fence, verify_clock_logs
from protected_claim_observation import hash64, require, unsigned


KEY_BYTES = 2592 + 64
SIGNATURE_BYTES = 4627 + 29792
AUTH_OFFSET = len(b"LMCAUTH1") + 1 + 64 + 1 + KEY_BYTES
ENROLL_BYTES = AUTH_OFFSET + SIGNATURE_BYTES


def same(actual, expected, message):
    require(progress.canonical(actual) == progress.canonical(expected), message)


def timeline(events, origin, stamp, activation, *, peers=None, genesis=None):
    repairs = {}
    points, receipts, ticks = [], [], 0
    seen = set()
    common = {"whenNs", "requestedMs"}
    stop = False
    for row in events:
        require(not stop and type(row) is dict, "extra event")
        now = unsigned(row["whenNs"]) // 1_000_000
        fields = set(row) - common
        due = len(points) in (3, 6) and len(receipts) < len(points)//3
        if fields == {"clockAcknowledged", "permittedParent", "virtualDaa"}:
            stamp += progress.HEARTBEAT_INTERVAL_MS
            require(0 < len(points) < 7 and not due and unsigned(row["clockAcknowledged"]) == 4
                    and row["permittedParent"] == points[-1]["sink"]
                    and unsigned(row["virtualDaa"]) == points[-1]["virtual"]
                    and stamp <= origin + (now-origin)*100, "wrong clock acknowledgement")
            ticks += 1
        elif fields == {"startupAttempt"}:
            attempt = row["startupAttempt"]
            require(peers and len(points) in (2, 3, 5, 6) and not due
                    and attempt["action"] in ("relay", "reconnect") and attempt["leaf"] in peers[1:]
                    and attempt["hub"] == peers[0] and attempt["genesis"] == genesis, "invalid startup recovery")
            same(attempt["parent"], points[-1], "wrong repair parent")
            name = 'startup-{}-{}-{}.json'.format(attempt["action"], points[-1]["sink"], peers.index(attempt["leaf"]))
            require(name not in repairs, "repeated startup action")
            repairs[name] = len(points), attempt
        elif due:
            require(fields == {"receipt"}, "missing acceptance record")
            receipt = row["receipt"]
            require(receipt["sources"] == [points[-2]["sink"]] and receipt["parent"] == points[-2]["sink"]
                    and receipt["acceptingBlock"] == points[-1]["sink"]
                    and unsigned(receipt["acceptingDaa"]) == points[-1]["daa"]
                    and unsigned(receipt["acceptedCount"]) > 0, "wrong receipt branch")
            hash64(receipt["acceptedRoot"])
            receipts.append(receipt)
        elif len(points) < 7:
            require(fields == {"point", "fences", "importEpochs"}, "expected selected point")
            point = row["point"]
            require(hash64(point["sink"]) not in seen and unsigned(point["blue"]) > 0
                    and unsigned(point["transactions"]) in (1, 2)
                    and activation <= unsigned(point["daa"]) <= unsigned(point["virtual"]) <= point["daa"]+1,
                    "invalid or repeated point")
            hash64(point["parentRoot"])
            seen.add(point["sink"])
            same(row["importEpochs"], [0]*4, "changed import epoch")
            require(len(row["fences"]) == 4, "missing fence")
            for f in row["fences"]:
                check_fence(f, point["virtual"], activation)
            if points:
                progress.verify_child(points[-1], point, transactions=2 if len(points) in (1, 4) else 1)
            points.append(point)
        else:
            require(fields == {"stoppedAt", "privateClock", "publicMeasurement"}
                    and row["privateClock"] is True and row["publicMeasurement"] is False, "wrong termination")
            same(row["stoppedAt"], points[-1], "wrong terminal point")
            stop = True
        require(unsigned(row["requestedMs"]) == stamp, "clock drift")
    require(stop, "incomplete account timeline")
    for index, attempt in repairs.values():
        if attempt["action"] == "reconnect" and attempt["observed"] == points[index-1]:
            same(attempt["observed"], points[index-1], "wrong reconnect parent")
        else:
            same(attempt["observed"], points[index], "wrong selected repair child")
            require(points[index]["blue"] == points[index-1]["blue"]+1, "unexpected relay child")
    return points, receipts, ticks, {name: attempt for name, (_, attempt) in repairs.items()}


def checkpoint(row, manifest, point):
    require(row["block"] == point["sink"] and row["parent"] == point["parent"]
            and row["parentStateRoot"] == point["parentRoot"] and unsigned(row["daa"]) == point["daa"]
            and unsigned(row["blue"]) == point["blue"] and row["genesis"] == manifest["genesis"]
            and row["params"] == manifest["consensusParamsId"] and row["schedule"] == manifest["consensusScheduleId"],
            "checkpoint branch mismatch")


def management(tag, keys, owner, wire):
    # Compare the two public sets in the saved payload, independently of the wallet response.
    original, successor = keys[0], keys[tag]
    require(len(original) == len(successor) == KEY_BYTES and (not tag or original != successor)
            and wire.startswith(b"LMCAUTH1"+bytes([tag])+bytes.fromhex(owner)+bytes([tag])+original)
            and len(wire) == ENROLL_BYTES + tag*(KEY_BYTES + SIGNATURE_BYTES)
            and (not tag or wire[ENROLL_BYTES:ENROLL_BYTES+KEY_BYTES] == successor), "wrong management wire")
    return dict(generation=tag, key_commitment=keyed("MISAKA/account/key-set/v1", successor).hex(),
                require_both_for_spend=bool(tag), keys=f"{tag}.pub")


def worker_change(entries, original, prior, fee, daa):
    """Observed worker UTXOs for this two-command devnet fixture only."""
    # dns_finality::split_normal_tx_fees with validator 1,000 bps and service 0.
    # Only the worker leg is observed here. No inference about final settlement.
    expected = fee - fee*1000//10000
    coins = [r for r in entries if r not in original]
    added = [r for r in coins if r not in prior]
    require(len(coins) == len(prior)+1 and all(r in coins for r in prior)
            and len(added) == 1, "changed prior worker outputs")
    row = added[0]
    point = row["outpoint"]
    coin = row["utxoEntry"]
    require(hash64(point["transactionId"]) not in {x["outpoint"]["transactionId"] for x in prior}
            and unsigned(point["index"]) == 0 and coin["isCoinbase"] is True
            and unsigned(coin["blockDaaScore"]) == daa and unsigned(coin["amount"]) == expected
            and row["address"] == original[0]["address"]
            and coin["scriptPublicKey"] == original[0]["utxoEntry"]["scriptPublicKey"], "different worker fee output")
    return coins


def check_balance(balance, manifest, point, receipt, signed, money, state, rewards):
    at = balance["checkpoint"]
    checkpoint(at, manifest, point)
    sha(balance["carriage"]["sha256"])
    require(unsigned(balance["carriage"]["bytes"]) > 0 and hash64(at["utxoCommitment"]) != manifest["utxoCommitment"]
            and hash64(at["palwCommitment"]) == state["committedRoot"]
            and unsigned(at["parentDaa"]) == state["parentDaa"] == receipt["acceptingDaa"] == unsigned(balance["feeDaa"])
            and balance["carriage"]["root"] == point["parentRoot"] and balance["carriage"]["parent"] == point["parent"]
            and unsigned(balance["remaining"]) == signed["change"] and unsigned(balance["importEpoch"]) == 0
            and unsigned(balance["virtualDaa"]) == point["virtual"]
            and unsigned(balance["nativeActivation"]) == manifest["nativePqTrial"]["activationDaa"], "wrong balance pin")
    same(balance["feeOutput"], dict(transactionId=signed["transactionId"], index=0), "wrong change")
    same(balance["protected"], money, "changed original funds")
    rows = [r for r in balance["treasury"] if r["outpoint"]["transactionId"] == manifest["premineTxid"]]
    require(len(rows) == unsigned(money["count"]) == 9
            and sum(unsigned(r["utxoEntry"]["amount"]) for r in rows) == unsigned(money["sompi"])
            and hashlib.sha256(progress.canonical(rows)).hexdigest() == money["entriesSha256"], "changed treasury or bonds")
    return worker_change(balance["treasury"], rows, rewards, signed["fee"], point["daa"])


def audit(home):
    def read(path):
        return progress.decode(read_public(home, path, 1 << 20))

    def account(name):
        return read("account/"+name)

    root = home/"crossing"
    require(not os.path.lexists(root/"heartbeat-permit.json"), "outstanding heartbeat permit")
    source = read("source-readback.json")
    manifest = read("inspection.json")["manifest"]
    trial = manifest["nativePqTrial"]
    clock = read("clock")
    activation = verify_native_profile(home, manifest, lambda name: read(name+".json"))
    prior = source["isolatedNativeCrossing"]
    require(trial["publicDeployment"] is False and trial["evmPq"] is False and prior["publicMeasurement"] is False
            and clock["genesis"] == trial["genesis"] == manifest["genesis"]
            and activation == prior["activationDaa"], "different trial")
    raw = read_public(home, "crossing/progress.jsonl", 16 << 20)
    require(raw.endswith(b"\n"), "partial clock record")
    events = [progress.decode(line) for line in raw.splitlines()]
    connected = read("connected.json")
    peers = [n["peer"] for n in read("restored.json")]
    require(len(set(peers)) == len(peers) == 4 and peers == connected["peers"]
            and connected["genesis"] == manifest["genesis"] and connected["originMs"] == prior["originMs"],
            "different clock session")
    points, receipts, ticks, repairs = timeline(events, unsigned(prior["originMs"]), unsigned(clock["timestampMs"]),
                                                activation, peers=peers, genesis=manifest["genesis"])
    require({p.name for p in root.glob("startup-*")} == set(repairs), "unreconciled startup intent")
    for name, attempt in repairs.items():
        require(read_public(home, "crossing/"+name, 32768) == progress.canonical(attempt), "changed repair intent")
    verify_clock_logs(home, clock["timestampMs"], events[-1]["requestedMs"],
                      [e["requestedMs"] for e in events if "clockAcknowledged" in e])
    require(points[0]["virtual"] == prior["terminalVirtual"], "different starting virtual score")
    checkpoint(source["checkpoint"], manifest, points[0])
    restored = read("restored-checkpoint.json")
    same(restored["checkpoint"], source["checkpoint"], "different initial checkpoint")
    same(restored["money"], source["money"], "different initial funding")
    same(read("crossing/clock"), dict(clock, timestampMs=events[-1]["requestedMs"]), "wrong retained clock")
    require(read_public(home, "crossing/heartbeat-permit.submitted-child", 128).hex()
            == points[-1]["parent"]+points[-1]["sink"], "wrong terminal journal")
    require({p.name for p in root.glob("carry-*")} == {f'carry-{p["sink"]}.json' for p in points[:6:3]},
            "wrong number of carrier attempts")
    genesis = read_public(home, "paid-genesis-short-court.borsh", 99814)
    require(len(genesis) == 99814 and hashlib.sha256(genesis).hexdigest() == manifest["manifestSha256"],
            "wrong genesis image")
    payer = genesis[13236:15828]
    script = "000076c440"+keyed("kaspa-pq-v2/address/mldsa87", payer).hex()+"88a6"
    net = network_domain("devnet-1", manifest["genesis"])
    keys = [read_public(home, f"account/{idx}.pub", KEY_BYTES) for idx in (0, 1)]
    owner = keyed("kaspa-pq-v2/address/mldsa87", keys[0][:2592]).hex()
    coin, amount = dict(transactionId=manifest["premineTxid"], index=41), FLOAT
    policy = None
    fees, rewards = [], []
    for tag, op in enumerate(("register", "rotate")):
        before, after = points[3*tag], points[3*tag+3]
        initial = wallet_state(account(op+"-before-wallets.json"), manifest, before, owner, policy)
        if tag:
            same(initial, state, "generation lost before rotation")
        request = dict(network_domain=net.hex(), owner=owner, operation=op, prior=policy,
                       new_keys=f"{tag}.pub", require_both_for_spend=bool(tag))
        same(account(op+".json"), request, "changed policy request")
        wire = bytes.fromhex(read_public(home, "account/"+op+".hex", 150000).decode("ascii"))
        policy = management(tag, keys, owner, wire)
        stage = account(op+".packet")
        same(account(op+".stale"), dict(stage, source_parent=before["sink"]), "changed stale fixture")
        funding = dict(point=coin, fee_cap=FEES[op], output=dict(value=amount, scriptPublicKey=script))
        signed = check_stage(stage, account(op+"-quote.json"), manifest, before, funding, wire, op)
        same(account(op+".submit"), dict(**signed, parent=before["sink"]), "changed submission")
        attempt = dict(transactionId=signed["transactionId"], signedHash=signed["signedHash"],
                       inputs=[progress.outpoint(coin)])
        same(read(f'crossing/carry-{before["sink"]}.json'), attempt, "different heartbeat attempt")
        receipt = receipts[tag]
        require(receipt["transactionId"] == signed["transactionId"] and receipt["signedHash"] == signed["signedHash"],
                "different signed transaction accepted")
        state = wallet_state(account(op+"-after-wallets.json"), manifest, after, owner, policy)
        row = account(op+"-accepted.json")
        balance = row["balance"]
        same(row, dict(operation=op, signed=signed, receipt=receipt, state=state, balance=balance,
                       staleResumeRejected=True, feeInput=coin), "different accepted record")
        rewards = check_balance(balance, manifest, after, receipt, signed, source["money"], state, rewards)
        coin, amount = balance["feeOutput"], signed["change"]
        fees.append(signed["fee"])
    require(sum(fees)+amount == FLOAT, "fee imbalance")
    for phase in ("restored", "no-miner", "reopened"):
        nodes = read(phase+".json")
        target = points[0] if phase == "restored" else points[-1]
        verify_phase(manifest, nodes, restored if phase == "restored" else None)
        require(nodes[0]["sink"] == target["sink"], "wrong phase sink")
        if phase == "restored":
            for node in restored["nodes"]:
                require(unsigned(node["virtualDaa"]) == target["virtual"] and unsigned(node["importEpoch"]) == 0,
                        "different restored selection")
                check_fence(node["nativeFence"], target["virtual"], activation)
        else:
            same(account(phase+"-wallets.json"), [state]*4, "changed policy after restart")
            same(account(phase+"-balance.json"), balance, "changed funds after restart")
    stores = archival_stores([home/f"node-{i}" for i in range(1, 5)])
    same(read("archival-stores.json"), stores, "different shutdown stores")
    same([r["identitySha256"] for r in stores], [r["identitySha256"] for r in source["stores"]], "different DB")
    return dict(scope="saved-observations-only", publicMeasurement=False, fees=fees, remaining=amount,
                workerOutputs=sorted(r["utxoEntry"]["amount"] for r in rewards),
                protected=source["money"], generation=policy["generation"], ticks=ticks,
                points=[[p["blue"], p["daa"], p["virtual"], p["transactions"]] for p in points])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    print(json.dumps(audit(parser.parse_args().directory), indent=2))

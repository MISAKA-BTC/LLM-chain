"""Recover a successful native send followed by an incomplete four-peer pending read."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import sys

EV = Path("/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210")
LIFE = EV / "normal_owner_replacement_v4.py"
LIFE_SHA = "c292b80f5ce12de2b8179038855e87b384e6998afdb1ddc2db3e2605376f171d"
WIRE = EV / "native_worker_wire.py"
WIRE_SHA = "034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d"


def require(ok, why):
    if not ok:
        raise ValueError(why)


def module(path, digest):
    require(path.resolve() == path and hashlib.sha256(path.read_bytes()).hexdigest() == digest,
            "changed native evidence reader")
    spec = importlib.util.spec_from_file_location(path.stem, path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def native(m, ctx, directory, argv, seed):
    intent = m.read(directory / "intent.json")
    require(intent == dict(argv=argv, cli=m.ref(ctx.cli), seedPath=str(seed) if seed else None,
            privateBytesRecorded=False, automaticRetry=False, selectedAcceptanceVerified=False),
            "original native intent differs")
    result = m.read(directory / "native-result.json")
    require(type(result["exit"]) is int and result["exit"] == 0 and result["privateBytesRecorded"] is False
            and result["privateInputRedactionEnabled"] is bool(seed), "native command did not complete")
    return m.json_output(result["stdout"])


def wallet(m, ctx, plan, review, run, mode):
    q = m.repair_review_quotes(review)
    if mode == "run-transfer":
        purpose = review["purpose"]
        require(purpose["kind"] == "registration-storage-float-topup" and purpose["owner"] == 0,
                "exact owner0 storage topup required")
        owner = m.load_keys(m.check_ref(purpose["keys"]), plan)["owners"][0]
        seed, node = m.TREASURY, 1
    else:
        owner = m.load_keys(m.check_ref(review["keys"]), plan)["owners"][0]
        seed, node = owner["seedPath"], owner["node"]
    argv = ctx.argv(node, "wallet", "send", "--key-stdin", "--to", q["to"], "--amount",
                    m.decimal(q["amountSompi"]), "--quote", m.check_ref(review["quote"]), "--yes")
    answer = native(m, ctx, run, argv, seed)
    require(answer == m.read(run / "native-answer.json") and answer["ok"] is True and answer["dryRun"] is False
            and all(answer[k] == q[k] for k in ("from","to","amountSompi","changeSompi","feeSompi"))
            and answer["inputs"] == len(q["inputs"]) and q["to"] == owner["address"],
            "native answer differs from retained reviewed quote")
    txid = answer["txid"]
    inputs = [m.token(i["outpoint"]) for i in q["inputs"]]
    expected = [(q["amountSompi"], m.repair_script(owner)), (q["changeSompi"], q["inputs"][0]["utxoEntry"]["scriptPublicKey"])]
    outputs = [dict(address=a, amount=v, script=s) for a,(v,s) in zip((q["to"],q["from"]), expected)]
    if mode == "run-transfer":
        receipt = dict(schema="same-claim-replacement-transfer-submitted-v1",
            payeeOutpoint=dict(transactionId=txid,index=0), changeOutpoint=dict(transactionId=txid,index=1))
    else:
        receipt = dict(schema="same-claim-owner0-consolidation-submitted-v1", owner=0, keys=review["keys"],
            originalFundingAcceptance=review["originalFundingAcceptance"], topupAcceptance=review["topupAcceptance"],
            receiptProducer=m.ref(LIFE))
    return argv, txid, inputs, expected, outputs, receipt, None


def registration(m, ctx, plan, review, run):
    owner = m.load_keys(m.check_ref(review["keys"]), plan)["owners"][review["owner"]]
    bundle = m.check_ref(review["bundle"])
    b = m.read(bundle)
    signed = run / "signed-bundle.json"
    s = m.read(signed)
    sign = ctx.argv(owner["node"], "bond", "register-sign", bundle, "--key-stdin", "--expect-collateral", b["collateral"],
        "--expect-payout", owner["address"], "--max-fee-sompi", b["fee_sompi"], "--accept-unverified-state",
        "UNVERIFIED_REMOTE", "--out", signed)
    answer = native(m, ctx, run / "sign", sign, owner["seedPath"])
    require(answer["signed"] == str(signed) and answer["tx_id"] == s["tx_id"] and answer["bond"] == s["bond"]
            and s["bond"] == s["tx_id"] + ":0" and s["network"] == "devnet-1"
            and s["schema"] == "misaka.palw.bond-signed.v1" and all(s[k] == b[k] for k in
            ("network_domain","pubkey","collateral","payout_payload","payer_spk","funding","fee_sompi","ruleset_id","expiry_daa")),
            "original native signed registration differs from reviewed bundle")
    relay = ctx.argv(owner["node"], "bond", "register-submit", signed, "--relay", ",".join(m.RPCS),
        "--relay-min", 4, "--max-fee-sompi", b["fee_sompi"], "--no-wait")
    answer = native(m, ctx, run / "relay", relay, None)
    require(answer["event"] == "relayed" and answer["tx_id"] == s["tx_id"] and answer["bond"] == s["bond"]
            and answer["accepted_by"] == 4, "native four-peer relay receipt differs")
    expected = [(b["collateral"],"000076c440"+b["payout_payload"]+"88a6"),(review["changeSompi"],b["payer_spk"])]
    inputs = [b["funding"]["txid"]+":"+str(b["funding"]["index"])]
    receipt = dict(schema="same-claim-replacement-registration-submitted-v1", bond=s["bond"],owner=review["owner"],
                   signed=m.ref(signed), keys=review["keys"])
    return sign, s["tx_id"], inputs, expected, [dict(address=owner["address"],amount=v,script=k) for v,k in expected], receipt, s["tx_hex"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--operation-exit", required=True, type=Path)
    args = parser.parse_args()
    sys.path.insert(0, str(EV))
    m, wire = module(LIFE,LIFE_SHA), module(WIRE,WIRE_SHA)
    end = m.read(args.operation_exit)
    intent = m.read(m.check_ref(end["intent"]))
    require(end["exit"] == 1 and end["automaticRetry"] is intent["automaticRetry"] is False
            and end["stage"] == intent["stage"] and intent["outerLocks"] is True
            and m.check_ref(end["log"]).read_text().rstrip().endswith("RuntimeError: exactly one reviewed transaction must be pending"),
            "operation did not stop at the expected post-submission pending check")
    for name,digest in intent["sourcePins"].items():
        m.check_ref(dict(path=str(EV/name),sha256=digest))
    for name,digest in intent["evidencePins"].items():
        m.check_ref(dict(path=name,sha256=digest))
    argv = intent["argv"]
    require(len(argv)==11 and argv[:4]==["/opt/homebrew/bin/python3","-Bu",str(LIFE),"--cohort-config"]
            and argv[6]=="--review" and argv[8]=="--out" and argv[10]=="--execute"
            and argv[4] in intent["evidencePins"] and argv[7] in intent["evidencePins"]
            and intent["sourcePins"].get(LIFE.name)==LIFE_SHA, "unbound root invocation")
    config,mode,review_path,run = Path(argv[4]),argv[5],Path(argv[7]),Path(argv[9])
    require(run.is_relative_to(EV) and run.resolve()==run, "noncanonical operation directory")
    schema = {"run-transfer":"same-claim-replacement-transfer-review-v1","run-consolidation":"same-claim-owner0-consolidation-review-v1",
              "run-register":"same-claim-replacement-registration-review-v1"}[mode]
    ctx=m.CohortContext(config)
    plan=m.plan_file(EV/"normal-owner-replacement-plan-420p.proposed.json")
    _,review=m.quote_doc(ctx,review_path,schema)
    details = registration(m,ctx,plan,review,run) if mode=="run-register" else wallet(m,ctx,plan,review,run,mode)
    native_argv,txid,inputs,expected,outputs,receipt,signed_hex=details
    approved=dict(sourceReview=m.ref(review_path),argv=native_argv,executeFlag=True)
    if mode=="run-consolidation":
        approved["receiptProducer"]=m.ref(LIFE)
    require(m.read(run/"review.json")==approved and review["receiptProducer"]==m.ref(LIFE),
            "retained root review or producer differs")
    with ctx.peers() as peers:
        require(len(peers)==4,"four peers required")
        rows=m.pending(ctx,peers,review["source"],inputs,expected,txid)
    if mode!="run-register":
        m.ordinary_pending(rows)
    serialized=[wire.encode(row["transaction"]).hex() for row in rows]
    require(len(set(serialized))==1 and (signed_hex is None or signed_hex==serialized[0]),"four signed native bodies differ")
    sources=["review.json", "sign/intent.json","sign/native-result.json","signed-bundle.json","relay/intent.json","relay/native-result.json"] if signed_hex else [
        "review.json","intent.json","native-result.json","native-answer.json"]
    audit = dict(schema="native-post-send-pending-recovery-v1",operationExit=m.ref(args.operation_exit),
            originalOperation=m.ref(LIFE),recoveryReader=m.ref(Path(__file__)),originalFiles=[m.ref(run/f) for f in sources],
            signaturesCreated=0,transactionsSubmitted=0,transactionId=txid)
    if (run/"submitted.json").exists():
        require(m.read(run/"submitted.json").get("recovery")==m.ref(run/"pending-recovery.json"),
                "existing submission is outside this recovery")
    pending_ref=m.ref(m.put(run/"pending-four-nodes.json",rows))
    recovery=m.ref(m.put(run/"pending-recovery.json",audit))
    receipt.update(planSha256=m.PLAN_SHA,context=m.ref(ctx.path),source=review["source"],review=m.ref(review_path),
             transactionId=txid,expectedOutputs=outputs,pending=pending_ref,selectedAcceptanceVerified=False,recovery=recovery)
    print(json.dumps(m.ref(m.put(run/"submitted.json",receipt))))


if __name__=="__main__":
    main()

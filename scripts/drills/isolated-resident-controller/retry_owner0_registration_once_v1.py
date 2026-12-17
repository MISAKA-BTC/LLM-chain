"""Review one specific incomplete owner0 signing attempt, or execute the separately authorized retry."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import os
import stat
import sys
from types import SimpleNamespace

EV = Path("/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210")
ROOT_OP = EV/"mac-candidate-retired-operations-02"
SOURCE = EV/"mac-candidate-retired-owner0-register-send-01"
REVIEW = EV/"mac-candidate-retired-owner0-register-quote-01/registration-review.json"
OUT = EV/"mac-candidate-retired-owner0-register-send-02"
ONCE = EV/"mac-candidate-retired-owner0-register-retry-01.intent.json"
V4 = EV/"normal_owner_replacement_v4.py"
V5 = EV/"normal_owner_replacement_v5.py"
PINS = {
    V4:"c292b80f5ce12de2b8179038855e87b384e6998afdb1ddc2db3e2605376f171d",
    V5:"e692d5475e2e8f1d5412d1fbe86d664897947b196092fae2a59cb14f41fd97ba",
    REVIEW:"a052e5fbc5e0943676951fe1bf42c8bc9f155f6207e4949a510eabce60697d5e",
    ROOT_OP/"owner0-register-send.exit.json":"beba8a14b968a04747f6580420c8c07ffbc7cac9b22cadb7edbda1969cb1e02a",
    SOURCE/"review.json":"47f3af8eafa54d3e4fdd3e69ad6d3952570cf85a8520cbd0565b93c990367d74",
    SOURCE/"sign/intent.json":"2537ab51b056be35560fbda5324aa2460c5b7b7ce192cc60dd1b20134ff0a4a3",
    SOURCE/"sign/native-result.json":"ca0b9b19b4f511ae7275fa2c4ac46ce3907f4c86b7bafe42ee5ec5c497cf31b0",
}


def require(ok, why):
    if not ok:
        raise RuntimeError(why)


def verify_local():
    for p,digest in PINS.items():
        require(p.resolve(strict=True)==p and hashlib.sha256(p.read_bytes()).hexdigest()==digest,
                "changed original source or evidence: "+str(p))
    require({p.name for p in SOURCE.iterdir()}=={"review.json","sign"}
            and {p.name for p in (SOURCE/"sign").iterdir()}=={"intent.json","native-result.json"},
            "original command created unexpected signed, relayed or partial outputs")
    failed=json.loads((SOURCE/"sign/native-result.json").read_bytes())
    error=json.loads(failed["stderr"].splitlines()[-1])
    require(failed["exit"]==8 and failed["stdout"]=="" and error==dict(ok=False,exitCode=8,
        error="seed must be 64 hex chars (32-byte ML-DSA-87 seed), got 0"),"unknown original signing failure")


def entrypoint(path):
    spec=importlib.util.spec_from_file_location(path.stem,path)
    mod=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def verify_review(m, ctx, plan):
    end=m.read(ROOT_OP/"owner0-register-send.exit.json")
    intent=m.read(m.check_ref(end["intent"]))
    m.check_ref(end["log"])
    for name,digest in intent["sourcePins"].items():
        m.check_ref(dict(path=str(EV/name),sha256=digest))
    for name,digest in intent["evidencePins"].items():
        m.check_ref(dict(path=name,sha256=digest))
    require(intent["argv"]==["/opt/homebrew/bin/python3","-Bu",str(V4),"--cohort-config",str(ctx.path),
            "run-register","--review",str(REVIEW),"--out",str(SOURCE),"--execute"]
            and end["exit"]==1 and intent["outerLocks"] is True and intent["automaticRetry"] is False,
            "original owner0 operation differs")
    _, review=m.quote_doc(ctx,REVIEW,"same-claim-replacement-registration-review-v1")
    require(review["owner"]==0 and review["receiptProducer"]==m.ref(V4)
            and review["fundingAcceptance"]==m.ORIGINAL_FUNDING,"original owner0 registration review required")
    repair,_=m.load_funding_repair(ctx,plan,m.check_ref(review["keys"]),m.check_ref(m.ORIGINAL_FUNDING),m.check_ref(review["fundingRepair"]))
    funding=review["actualRegistrationFunding"]
    require(funding==repair["repairedFunding"],"original repaired outpoint changed")
    owner=m.load_keys(m.check_ref(review["keys"]),plan)["owners"][0]
    seed=Path(owner["seedPath"])
    require(seed.resolve(strict=True)==seed and stat.S_IMODE(seed.stat().st_mode)==0o600,"changed owner's seed path/mode")
    bundle=m.read(m.check_ref(review["bundle"]))
    old_sign=ctx.argv(owner["node"],"bond","register-sign",m.check_ref(review["bundle"]),"--key-stdin",
        "--expect-collateral",bundle["collateral"],"--expect-payout",owner["address"],"--max-fee-sompi",bundle["fee_sompi"],
        "--accept-unverified-state","UNVERIFIED_REMOTE","--out",SOURCE/"signed-bundle.json")
    require(m.read(SOURCE/"review.json")==dict(sourceReview=m.ref(REVIEW),argv=old_sign,executeFlag=True)
            and m.read(SOURCE/"sign/intent.json")==dict(argv=old_sign,cli=m.ref(ctx.cli),seedPath=str(seed),
            privateBytesRecorded=False,automaticRetry=False,selectedAcceptanceVerified=False),"original signing invocation changed")
    with ctx.peers() as peers:
        m.exact_parent(ctx,peers,review["source"],plan)
        for peer in peers:
            values=peer.call("getUtxosByAddresses",dict(addresses=[owner["address"]]))["entries"]
            require([v for v in values if v["outpoint"]==funding["outpoint"]]==[funding],
                    "owner0 original registration funding is no longer unspent")
        m.exact_parent(ctx,peers,review["source"],plan)
    return dict(schema="one-authorized-owner0-registration-sign-retry-v1",
        previousResult=m.ref(ROOT_OP/"owner0-register-send.exit.json"),review=m.ref(REVIEW),source=review["source"],
        originalCli=m.ref(ctx.cli),originalHelper=m.ref(V4),retryHelper=m.ref(V5),coordinator=m.ref(Path(__file__)),
        payerKeyFile=str(seed),ownerKeySource="stdin",maximumAttempts=1,automaticRetry=False)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--execute",action="store_true",help="Use the separately approved single retry")
    args=parser.parse_args()
    os.umask(0o077)
    sys.path.insert(0,str(EV))
    verify_local()
    old,new=entrypoint(V4),entrypoint(V5)
    with new.normal_operation_locks(EV):
        verify_local()
        require(not os.path.lexists(ONCE) and not os.path.lexists(OUT),"retry already reserved or attempted")
        ctx=old.CohortContext(EV/"mac-candidate-retired-cohort-01.json")
        plan=old.plan_file(EV/"normal-owner-replacement-plan-420p.proposed.json")
        record=verify_review(old,ctx,plan)
        if not args.execute:
            print(json.dumps(dict(prepared=True,originalReview=record["review"],signaturesCreated=0,transactionsSubmitted=0)))
            return
        with ONCE.open("x") as f:
            json.dump(record,f,indent=2);f.write("\n");f.flush();os.fsync(f.fileno())
        parent_fd=os.open(EV,os.O_RDONLY)
        try:os.fsync(parent_fd)
        finally:os.close(parent_fd)
        receipt=new.run_register(ctx,plan,SimpleNamespace(review=REVIEW,out=OUT,execute=True))
        print(json.dumps(receipt))


if __name__=="__main__":
    main()

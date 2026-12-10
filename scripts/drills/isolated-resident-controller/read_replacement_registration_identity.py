"""Read four archived Bond details and the original signed ordinary self-registration, offline."""
import argparse
import hashlib
import json
from pathlib import Path

from replacement_operator_identity import replacement_identity, self_operated_registration


def require(condition, why):
    if not condition:
        raise ValueError(why)


def verify(submitted, observed, wire):
    refs = {}

    def read_source(path):
        raw = path.read_bytes()
        refs[str(path)] = hashlib.sha256(raw).hexdigest()
        return json.loads(raw)

    def checked(ref):
        path = Path(ref["path"])
        value = read_source(path)
        require(ref == {"path": str(path), "sha256": refs[str(path)]}, "source digest changed")
        return value

    sub=read_source(submitted)
    archived=read_source(observed)
    require(sub["schema"]=="same-claim-replacement-registration-submitted-v1", "unsupported registration")
    keys=checked(sub["keys"])
    owner=replacement_identity(keys["owners"][sub["owner"]],keys["schema"])
    review=checked(sub["review"])
    signed=checked(sub["signed"])
    pending=checked(sub["pending"])
    txid=sub["transactionId"]
    require(review["owner"]==owner["existingOwnerNumber"]==sub["owner"] and review["keys"]==sub["keys"]
            and sub["bond"]==signed["bond"]==txid+":0" and signed["tx_id"]==txid,"owner, bond or transaction differs")
    pub=bytes.fromhex(owner["publicKeyHex"])
    require(signed["pubkey"]==pub.hex() and hashlib.sha256(pub).hexdigest()==owner["publicKeySha256"], "key differs")
    signed_bytes=bytes.fromhex(signed["tx_hex"])
    require([n["node"] for n in archived]==[r["node"] for r in pending]==[1,2,3,4], "four distinct indexed peers required")
    sink=archived[0]["sink"]
    observations=[]
    for row, peer in zip(pending, archived):
        tx=row["transaction"]
        require(row["transactionId"]==tx["verboseData"]["transactionId"]==wire.transaction_id(tx)==txid,"transaction ID differs")
        # register-sign serializes mass=0. RPC annotates an otherwise identical
        # transaction with its calculated mass after acceptance into the pool.
        require(wire.encode(dict(tx,mass=0))==signed_bytes, "stored signed transaction bytes differ")
        identities=self_operated_registration(bytes.fromhex(tx["payload"]),pub)
        require(all(owner[k]==v for k,v in identities.items()), "owner or operator differs")
        detail=peer["bondDetail"]
        require(detail["available"] is True and detail["found"] is True, "missing bond detail")
        bond=json.loads(detail["viewJson"])
        require(peer["header"]["hash"]==peer["sink"]==sink and bond["bond"]==sub["bond"] and
                bond["operatorId"]==identities["operatorId"] and bond["status"]=="active" and
                bond["slashedSompi"]==0 and bond["collateralSompi"]==signed["collateral"]==owner["collateralSompi"],
                "four-peer bond identity/status/collateral differs")
        observations.append(dict(node=peer["node"],sink=sink,blue=peer["header"]["blueScore"],daa=peer["header"]["daaScore"],
                                 operatorId=bond["operatorId"],registeredDaa=bond["registeredDaa"],collateralSompi=bond["collateralSompi"]))
    return dict(transactionId=txid,bond=sub["bond"],publicKeySha256=owner["publicKeySha256"],
                archive=refs,identities=identities,nodes=observations,identityMatched=True,proofChildVerified=False)


if __name__ == "__main__":
    import importlib.util
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("submitted",type=Path);p.add_argument("observed",type=Path);p.add_argument("--native-wire",required=True,type=Path)
    a=p.parse_args()
    require(hashlib.sha256(a.native_wire.read_bytes()).hexdigest()=="034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d","unknown native wire reader")
    spec=importlib.util.spec_from_file_location("native_worker_wire",a.native_wire)
    wire=importlib.util.module_from_spec(spec);spec.loader.exec_module(wire)
    print(json.dumps(verify(a.submitted,a.observed,wire),indent=2,sort_keys=True))

"""Offline wallet spend interoperability with disposable keys and an invented input."""
import argparse
from copy import deepcopy
import json
import os
from pathlib import Path
import tempfile

from mac_paid_devnet_genesis import check_genesis_openssl
from paid_devnet_checkpoint_four import digest, save, space
from paid_falcon_wallet import account_commands, keyed, tools
from protected_claim_observation import hash64, require

CONTEXT = "MISAKA/native/utxo-spend/v1"


def manifest(net, owner, policy):
    script = "000076c440"+owner+"88a6"
    coin = dict(amount=100_000_000, scriptPublicKey=script, blockDaaScore=12, isCoinbase=False)
    prev = dict(transactionId=keyed("offline-input", net).hex(), index=0)
    item = dict(previousOutpoint=prev, signatureScript="", sequence=0,
                sigOpCount=2 if policy["require_both_for_spend"] else 1)
    tx = dict(version=0, inputs=[item], outputs=[dict(value=90_000_000, scriptPublicKey=script)],
              lockTime=0, subnetworkId="00"*20, gas=0, payload="", mass=0, id="00"*64)
    return dict(network_domain=net.hex(), owner=owner, policy=policy, transaction=tx, entries=[coin], input_index=0)


def exercise(cli, scratch):
    openssl = check_genesis_openssl()
    net = keyed("offline-wallet-spend", os.urandom(32))
    results = []
    with tempfile.TemporaryDirectory(dir=scratch) as temp:
        root = Path(temp)
        run, wallet = tools(cli, root)
        for operation, owner, policy, _ in account_commands(cli, openssl, root, net, offline=True):
            tag = policy["generation"]
            dual = policy["require_both_for_spend"]
            request = manifest(net, owner, policy)
            path = root/f"spend-{tag}.json"
            save(path, request)
            view = json.loads(wallet("auth", "spend", path))
            message = bytes.fromhex(hash64(view["digest"]))
            require(view == dict(owner=owner, generation=tag, input_index=0, digest=message.hex(), context=CONTEXT),
                    "wrong offline signing request")
            msg = root/f"spend-{tag}.msg"
            msg.write_bytes(message)

            def signatures(index):
                data = b""
                for alg in (("ML-DSA-87", "SLH-DSA-SHAKE-256s") if dual else ("ML-DSA-87",)):
                    data += run(openssl, "pkeyutl", "-sign", "-inkey", root/f"{index}-{alg}.pem",
                                "-rawin", "-in", msg, "-pkeyopt", "context-string:"+CONTEXT)
                require(len(data) == (34419 if dual else 4627), "unexpected spend signature size")
                return data

            signed = signatures(tag)
            sig = root/f"spend-{tag}.sig"
            sig.write_bytes(signed)
            witness = bytes.fromhex(wallet("auth", "spend", path, "--authorization", sig).decode())
            require(witness == b"LMCUTXO1"+(root/f"{tag}.pub").read_bytes()+signed, "wrong witness")
            reasons = {}

            def refuse(label, field=None, value=None, *, data=None, reason="invalid native spend authorization"):
                changed = deepcopy(request)
                if field:
                    target = changed
                    for key in field[:-1]:
                        target = target[key]
                    target[field[-1]] = value
                test = root/f"{tag}-{label}.json"
                save(test, changed)
                proof = sig
                if data is not None:
                    proof = test.with_suffix(".sig")
                    proof.write_bytes(data)
                err = wallet("auth", "spend", test, "--authorization", proof, reject=True)
                require(reason.encode() in err, "wrong rejection for "+label)
                reasons[label] = reason

            refuse("generation", ["policy", "generation"], tag+1)
            refuse("network", ["network_domain"], "00"*64)
            refuse("amount", ["entries", 0, "amount"], 100_000_001)
            refuse("outpoint", ["transaction", "inputs", 0, "previousOutpoint", "index"], 1)
            refuse("output", ["transaction", "outputs", 0, "value"], 90_000_001)
            refuse("owner", ["owner"], "22"*64, reason="UTXO owner differs from the account policy")
            refuse("weight", ["transaction", "inputs", 0, "sigOpCount"], 1 if dual else 2,
                   reason="input sig_op_count differs from the account policy")
            if tag:
                refuse("missing-slh", data=signed[:4627])
                refuse("prior-keys", ["policy", "keys"], f"{tag-1}.pub",
                       reason="public keys differ from the policy commitment")
                old = signatures(tag-1)
                refuse("prior-signatures", data=old)
                refuse("prior-slh", data=signed[:4627]+old[4627:])
                refuse("prior-ml", data=old[:4627]+signed[4627:])
            results.append(dict(operation=operation, generation=tag, dual=dual,
                                witnessBytes=len(witness), refused=reasons))
    return dict(scope="synthetic populated input, no selected state or broadcast", cli=digest(cli), results=results)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--scratch", type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    space(args.scratch)
    print(json.dumps(exercise(args.cli.resolve(strict=True), args.scratch.resolve(strict=True)), indent=2))

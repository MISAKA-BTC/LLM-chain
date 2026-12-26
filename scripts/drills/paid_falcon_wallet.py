"""Offline CLI interoperability with freshly generated, disposable devnet keys.

No RPC, secret inputs, or broadcast. The domain is unique to this offline
exercise and no produced command is eligible on the chain under test.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

from paid_devnet_checkpoint_four import digest, save, space
from protected_claim_observation import require


def keyed(domain, data):
    return hashlib.blake2b(data, key=domain.encode(), digest_size=64).digest()


def tools(cli, home):
    def run(*cmd, reject=False):
        result = subprocess.run(cmd, capture_output=True, stdin=subprocess.DEVNULL, cwd=home,
                                env=dict(PATH=os.defpath, HOME=str(home), RUST_MIN_STACK="67108864"), timeout=120)
        if reject:
            require(result.returncode > 0, "unexpected acceptance or signal")
            return result.stderr
        require(result.returncode == 0, result.stderr.decode(errors="replace")[:220])
        return result.stdout

    def wallet(*args, **kw):
        return run(cli, "--network", "devnet-1", "--output", "json", "wallet", *args, **kw)

    return run, wallet


def account_commands(cli, openssl, home, net, *, offline, reserve=None, guard=None):
    """Produce each packet only when the caller is ready for its generation."""
    run, wallet = tools(cli, home)
    require(offline or (callable(reserve) and callable(guard)), "live signing requires custody and stop checks")
    algs = (("ML-DSA-87", 2592, 4627), ("SLH-DSA-SHAKE-256s", 64, 29792))

    def keys(index):
        pubs = b""
        for alg, length, _ in algs:
            key = home/f"{index}-{alg}.pem"
            run(openssl, "genpkey", "-algorithm", alg, "-out", key)
            require(key.stat().st_mode & 0o777 == 0o600, "invalid key permissions")
            der = run(openssl, "pkey", "-in", key, "-pubout", "-outform", "DER")
            require(len(der) > length, "short public key")
            pubs += der[-length:]
        (home/f"{index}.pub").write_bytes(pubs)
        return pubs

    def sign(index, context, message, slh_only=False):
        sig = b""
        for alg, _, length in algs[int(slh_only):]:
            if not offline:
                guard()
            piece = run(openssl, "pkeyutl", "-sign", "-inkey", home/f"{index}-{alg}.pem",
                        "-rawin", "-in", message, "-pkeyopt", "context-string:"+context)
            require(len(piece) == length, "unexpected signature length")
            sig += piece
        return sig

    prefix = "MISAKA/account/"
    original = keys(0)
    owner = keyed("kaspa-pq-v2/address/mldsa87", original[:2592])
    prior = None
    operations = ("register", "rotate", "recover") if offline else ("register", "rotate")
    for tag, operation in enumerate(operations):
        successor = keys(tag) if tag else original
        commitment = keyed(prefix+"key-set/v1", successor)
        dual = bool(tag)
        request = dict(network_domain=net.hex(), owner=owner.hex(), operation=operation, prior=prior,
                       new_keys=f"{tag}.pub", require_both_for_spend=dual)
        manifest = home/f"{operation}.json"
        save(manifest, request)
        auth_context = prefix+operation+"/v1"
        possession = [None, prefix+"successor-possession/v1", prefix+"recovery-possession/v1"][tag]
        body = net + owner + tag.to_bytes(8, "big")
        if prior:
            body += bytes.fromhex(prior["key_commitment"]) + bytes([prior["require_both_for_spend"]])
        expected = keyed(prefix+("rotate" if prior else "register")+"/v1", body+commitment+bytes([dual]))
        view = json.loads(wallet("auth", "prepare", manifest))
        require(view == dict(networkDomain=net.hex(), owner=owner.hex(), generation=tag, keyCommitment=commitment.hex(),
                             requireBothForSpend=dual, digest=expected.hex(), authorizationDomain=auth_context,
                             possessionDomain=possession), "wrong context, key set or signing bytes")
        msg = home/f"{tag}.msg"
        msg.write_bytes(expected)
        old = max(0, tag-1)
        if not offline:
            reserve(operation, owner.hex(), expected.hex())
        authorization = sign(old, auth_context, msg, slh_only=tag == 2)
        auth = home/f"{tag}.auth"
        auth.write_bytes(authorization)
        args = ["auth", "assemble", manifest, "--authorization", auth]
        wire = b"LMCAUTH1"+bytes([tag])+owner+bytes([dual])+(home/f"{old}.pub").read_bytes()+authorization
        if prior:
            proof = home/f"{tag}.possession"
            proof.write_bytes(sign(tag, possession, msg))
            args.extend(["--possession", proof])
            wire += successor + proof.read_bytes()
        require(bytes.fromhex(wallet(*args).decode()) == wire, "different payload")
        if offline:
            changed = home/f"{tag}-other.json"
            save(changed, dict(request, network_domain=("00"*64)))
            args[2] = changed
            require(b"failed verification" in wallet(*args, reject=True), "wrong domain refusal")
        prior = dict(generation=tag, key_commitment=commitment.hex(), require_both_for_spend=dual, keys=request["new_keys"])
        yield operation, owner.hex(), prior, wire


def exercise(cli, openssl, home, native_test=None):
    run, wallet = tools(cli, home)
    out = dict(cli=digest(cli), openssl=run(openssl, "version").decode().strip(), offline=True, results=[])
    falcon = home/"falcon.sk"
    public = bytes.fromhex(wallet("falcon", "generate", "--out", falcon).decode())
    require(len(public) == 897 and falcon.stat().st_mode & 0o777 == 0o600, "invalid Falcon key output")
    before = digest(falcon)
    wallet("falcon", "generate", "--out", falcon, reject=True)
    require(before == digest(falcon), "overwrote Falcon key")
    out.update(falconPublicBytes=len(public), noOverwrite=True)
    net = keyed("offline-devnet-wallet-test", os.urandom(32))
    for operation, _, prior, wire in account_commands(cli, openssl, home, net, offline=True):
        tag = prior["generation"]
        if native_test:
            (home/f"{tag}.command").write_bytes(wire)
        out["results"].append(dict(operation=operation, generation=tag, dual=prior["require_both_for_spend"],
                                   payloadBytes=len(wire), otherDomainRefused=True))
    if native_test:
        (home/"domain").write_text(net.hex())
        result = subprocess.run([native_test, "--include-ignored", "--nocapture"], cwd=home, timeout=180,
                                env=dict(PATH=os.defpath, HOME=str(home), FALCON_FIXTURES=str(home), RUST_MIN_STACK="67108864"),
                                capture_output=True, text=True)
        require(result.returncode == 0 and "2 passed" in result.stdout, "native account tests failed: "+result.stderr[:400])
        charges = [s for s in result.stdout.splitlines() if s.startswith("generation=")]
        require(len(charges) == 2, "missing funded account results")
        out.update(nativeTest=digest(native_test), charges=charges)
    return out


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--openssl", type=Path, required=True)
    parser.add_argument("--scratch", type=Path, required=True)
    parser.add_argument("--native-test", type=Path, help="paid_falcon_account integration test executable")
    opts = parser.parse_args()
    os.umask(0o077)
    space(opts.scratch)
    with tempfile.TemporaryDirectory(dir=opts.scratch.resolve(strict=True)) as temp:
        print(json.dumps(exercise(opts.cli.resolve(strict=True), opts.openssl.resolve(strict=True), Path(temp),
                                  opts.native_test.resolve(strict=True) if opts.native_test else None), indent=2))

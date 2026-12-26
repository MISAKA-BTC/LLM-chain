"""Verify public management payloads using the pinned offline wallet. Never sign, fund or submit."""
import argparse
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from paid_archive_file import read_public
from paid_devnet_checkpoint_four import digest, save
from paid_falcon_wallet import keyed, tools
from paid_native_pq_account import network_domain, progress
from paid_native_pq_account_readback import AUTH_OFFSET, ENROLL_BYTES, KEY_BYTES, SIGNATURE_BYTES, audit, management
from protected_claim_observation import require


def replay(home, cli):
    evidence = audit(home)
    inspection = progress.decode(read_public(home, "inspection.json", 1 << 20))
    cli = cli.resolve(strict=True)
    require(digest(cli) == inspection["cli"], "wrong wallet executable")
    network = network_domain("devnet-1", inspection["manifest"]["genesis"]).hex()
    keys = [read_public(home, f"account/{tag}.pub", KEY_BYTES) for tag in (0, 1)]
    owner = keyed("kaspa-pq-v2/address/mldsa87", keys[0][:2592]).hex()
    other = keyed("kaspa-pq-v2/address/mldsa87", keys[1][:2592]).hex()
    require(owner != other, "expected distinct owner keys")
    refused, accepted = {}, []
    with TemporaryDirectory() as temp:
        root = Path(temp)
        _, wallet = tools(cli, root)
        for tag, public in enumerate(keys):
            (root/f"{tag}.pub").write_bytes(public)
        prior = None
        for tag, op in enumerate(("register", "rotate")):
            wire = bytes.fromhex(read_public(home, "account/"+op+".hex", 150000).decode("ascii"))
            policy = management(tag, keys, owner, wire)
            # Construct all paths locally. No paths or executable names from the archive.
            manifest = dict(network_domain=network, owner=owner, operation=op, prior=prior,
                            new_keys=f"{tag}.pub", require_both_for_spend=bool(tag))
            auth = root/f"{op}.sig"
            auth.write_bytes(wire[AUTH_OFFSET:ENROLL_BYTES])
            proof = root/f"{op}.proof"
            if tag:
                proof.write_bytes(wire[-SIGNATURE_BYTES:])

            def assemble(name, request, *, reason=None, possession=True, signature=auth):
                path = root/f"{op}-{name}.json"
                save(path, request)
                args = ["auth", "assemble", path, "--authorization", signature]
                if tag and possession:
                    args.extend(["--possession", proof])
                result = wallet(*args, reject=reason is not None)
                if reason is None:
                    require(bytes.fromhex(result.decode("ascii")) == wire, "different reconstructed command")
                    accepted.append(op)
                else:
                    require(reason.encode() in result, f"unexpected refusal for {op}/{name}")
                    refused[op+"/"+name] = reason

            invalid = "account authorization or successor possession failed verification"
            assemble("original", manifest)
            assemble("owner", dict(manifest, owner=other),
                     reason=invalid if tag else "invalid native owner, key set or successor generation")
            assemble("domain", dict(manifest, network_domain="00"*64), reason=invalid)
            assemble("policy", dict(manifest, require_both_for_spend=not bool(tag)), reason=invalid)
            part = root/f"{op}.partial"
            part.write_bytes(wire[AUTH_OFFSET:AUTH_OFFSET+4627])
            assemble("missing-slh", manifest, signature=part, reason=invalid)
            if tag:
                assemble("generation", dict(manifest, prior=dict(prior, generation=1)), reason=invalid)
                assemble("old-key", dict(manifest, prior=dict(prior, keys="1.pub")),
                         reason="old keys differ from the prior commitment")
                assemble("missing-possession", manifest, possession=False, reason="incorrect successor signature presence")
                assemble("old-enrollment", manifest, signature=root/"register.sig", reason=invalid)
            prior = policy
    return dict(scope="offline wallet assembly only", generation=evidence["generation"], wallet=inspection["cli"],
                reproduced=accepted, refused=refused)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--cli", type=Path, required=True)
    args = parser.parse_args()
    print(json.dumps(replay(args.directory, args.cli), indent=2))

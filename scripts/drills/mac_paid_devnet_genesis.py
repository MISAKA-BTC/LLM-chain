"""Prepare the public devnet-1 genesis input while retaining each seat's seeds locally."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import struct
import subprocess
import tempfile

# Seed-only ML-DSA-87 PrivateKeyInfo and SubjectPublicKeyInfo (RFC 9881).
PRIVATE_PREFIX = bytes.fromhex("3034020100300b060960864801650304031304228020")
PUBLIC_PREFIX = bytes.fromhex("30820a32300b060960864801650304031303820a2100")
RELEASE_PROFILE_SHA256 = "39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9"


def install(path, data):
    """Publish a complete file once, including when two processes prepare the same seat."""
    with tempfile.NamedTemporaryFile(dir=path.parent) as tmp:
        tmp.write(data)
        tmp.flush()
        os.fsync(tmp.fileno())
        try:
            os.link(tmp.name, path)
        except FileExistsError:
            pass
    return path.read_bytes()


def public_key(path):
    seed = path.read_bytes() if path.exists() else install(path, secrets.token_bytes(32))
    if len(seed) != 32 or path.stat().st_mode & 0o077:
        raise ValueError(f"invalid seed length or permissions at {path}")
    result = subprocess.run(
        ["openssl", "pkey", "-inform", "DER", "-pubout", "-outform", "DER"],
        input=PRIVATE_PREFIX + seed, stdout=subprocess.PIPE, check=True,
    )
    if len(result.stdout) != len(PUBLIC_PREFIX) + 2592 or not result.stdout.startswith(PUBLIC_PREFIX):
        raise ValueError("expected an ML-DSA-87 public key")
    return result.stdout[len(PUBLIC_PREFIX):]


def smollm2_opening():
    """Extract public TIR metadata only; the manifest stays independent of registrations and votes."""
    evidence = Path(__file__).resolve().parents[2] / "docs/evidence/palw"
    candidate = json.loads((evidence / "testnet12-smollm2-1.7b-hex64-candidate.json").read_text())
    binding = (evidence / "testnet12-smollm2-initial-binding.borsh").read_bytes()
    disclosure = bytes.fromhex(candidate["programDisclosureHex"])
    layout_len, _ = struct.unpack_from("<II", disclosure)
    layout = disclosure[8:8 + layout_len]
    # Binding version, class, container, opening version, manifest digest and program kind.
    program_length_offset = struct.calcsize("<H64s64sH64sH")
    program_size, = struct.unpack_from("<I", binding, program_length_offset)
    encoded_program = binding[program_length_offset:program_length_offset + 4 + program_size]
    return (bytes.fromhex(candidate["inventoryRoot"]) + struct.pack("<H", 1) + encoded_program
            + layout + bytes.fromhex(candidate["tokenizerId"]))


def prepare(state, smollm2=False):
    custody = [state / f"node-{i}" / "keys" for i in range(1, 5)]
    if not all(d.is_dir() for d in custody):
        raise ValueError("expected four existing seat custody directories")
    # Only the commitment to the local nonce is part of the public manifest.
    isolation = hashlib.sha3_512(bytes.fromhex((state / "genesis-salt").read_text().strip())).digest()
    predecessors = [public_key(d / "predecessor.seed") for d in custody]
    treasury = public_key(custody[0] / "treasury.seed")
    bonds = []
    for n in range(8):
        for role in ("owner", "operator"):
            bonds.append(public_key(custody[n % 4] / f"bond-{n}-{role}.seed"))
    ballots, stops, resumes = [
        [public_key(d / f"mad2-{role}.seed") for d in custody] for role in ("ballot", "stop", "resume")
    ]
    keys = [treasury, *predecessors, *bonds, *ballots, *stops, *resumes]
    if len(set(keys)) != len(keys):
        raise ValueError("duplicate Devnet public key")
    # Existing Tb1BootstrapPlan Borsh encoding. Blue positions precede their release windows.
    safety = hashlib.sha3_512(b"MISAKA/private/MODEL_SAFETY/assignment/v1" + struct.pack(">QI", 1, 1) + b"".join(stops)).digest()
    terms = safety + struct.pack(">QQI", 1, 1, 1) + b"".join(ballots)
    assignment = hashlib.sha3_512(b"MISAKA/private/MAD2/assignment/v1" + terms).digest()
    plan = assignment + b"".join(predecessors) + struct.pack("<11Q", 4, 6, 8, 10, 12, 16, 18, 24, 28, 30, 36)
    terms = bytes.fromhex(RELEASE_PROFILE_SHA256) + isolation + plan + treasury + b"".join(bonds + ballots + stops + resumes)
    manifest = b"MSKPDV01" + struct.pack("<IQQ", 1, 64, 128) + terms
    path = state / "paid-genesis-v1.borsh"
    if smollm2:
        opening = smollm2_opening()
        if len(opening) != 14002 or hashlib.sha256(opening).hexdigest() != "a60adc8cadd1e28769c30f791c6843fa01e9bc4fdf9083b589e3132e07e47924":
            raise ValueError("unexpected SmolLM2-1.7B genesis class opening")
        manifest = b"MSKPDV02" + struct.pack("<IQQ", 1, 16, 40) + terms + opening
        path = state / "paid-genesis-v2.borsh"
    if install(path, manifest) != manifest:
        raise ValueError("retained manifest differs from the current seat keys or genesis terms")
    plan_id = hashlib.sha3_512(b"MISAKA/private/TB1/isolated-bootstrap/v1" + plan).hexdigest()
    public_plan = (json.dumps({"planId": plan_id, "planBorshHex": plan.hex()}, indent=2) + "\n").encode()
    if install(state / "predecessor-plan.json", public_plan) != public_plan:
        raise ValueError("retained predecessor plan differs from the Devnet genesis")
    return hashlib.sha256(manifest).hexdigest()


def deferred_award_registration_window(manifest_summary, close_daa):
    """Derive the signed registration and quote bounds from the verified v5 profile."""
    profile = manifest_summary["v5Registration"]
    final = profile["postFinalPolicy"]
    court = profile["courtClock"]
    allowance = court["notice"] - final["notice_width_daa"]
    if close_daa < profile["fromDaa"] or allowance <= 0:
        raise ValueError("no funded v5 Final window at the candidate EXEC close")
    last_final = close_daa + allowance
    deadline_exclusive = last_final + court["hard"] + 1
    quote_deadline = max(deadline_exclusive, last_final + court["material"], last_final + court["liability"])
    if quote_deadline >= (1 << 64) - 1:
        raise ValueError("v5 funded quote deadline does not fit the consensus clock")
    return deadline_exclusive, quote_deadline


def prepare_deferred_award_manifest(state, source, source_pin):
    """Prepare v3 from the pinned public v2 manifest and keep both histories separate."""
    old = source.read_bytes()
    nonce_start = struct.calcsize("<8sIQQ32s")
    nonce_end = nonce_start + 64
    if hashlib.sha256(old).hexdigest() != source_pin or not old.startswith(b"MSKPDV02"):
        raise ValueError("expected an authenticated paid Devnet v2 manifest")
    if len(old) != 85812 + 14002:
        raise ValueError("invalid paid Devnet v2 manifest length")
    nonce = hashlib.sha3_512(b"MISAKA/isolated-devnet/deferred-award/v1" + old[nonce_start:nonce_end]).digest()
    new = b"MSKPDV03" + old[8:nonce_start] + nonce + old[nonce_end:]
    if install(state / "paid-genesis-v3.borsh", new) != new:
        raise ValueError("retained v3 manifest differs from the pinned v2 input")
    return hashlib.sha256(new).hexdigest()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("state", type=Path)
    parser.add_argument("--smollm2", action="store_true", help="commit the SmolLM2-1.7B TIR class at genesis")
    parser.add_argument("--deferred-award-from", type=Path, help="derive a separate v3 manifest from pinned v2 public inputs")
    parser.add_argument("--source-pin", help="SHA-256 of the v2 manifest")
    args = parser.parse_args()
    if args.deferred_award_from is not None:
        if not args.source_pin or args.smollm2:
            parser.error("--deferred-award-from requires --source-pin and already includes SmolLM2")
        print(prepare_deferred_award_manifest(args.state, args.deferred_award_from, args.source_pin))
    else:
        if args.source_pin:
            parser.error("--source-pin requires --deferred-award-from")
        print(prepare(args.state, args.smollm2))

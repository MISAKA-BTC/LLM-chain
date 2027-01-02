"""Prepare the public devnet-1 genesis input while retaining each seat's seeds locally."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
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


def _derive_public_key(executable, seed):
    result = subprocess.run(
        [executable, "pkey", "-inform", "DER", "-pubout", "-outform", "DER"],
        input=PRIVATE_PREFIX + seed, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        timeout=10, check=True,
    )
    if len(result.stdout) != len(PUBLIC_PREFIX) + 2592 or not result.stdout.startswith(PUBLIC_PREFIX):
        raise ValueError("expected an ML-DSA-87 public key")
    return result.stdout[len(PUBLIC_PREFIX):]


def check_genesis_openssl():
    """Test the exact seed-only DER operation before touching seat custody."""
    configured = os.environ.get("OPENSSL")
    candidates = [configured] if configured is not None else [
        "openssl", "/opt/homebrew/opt/openssl@3/bin/openssl", "/usr/local/opt/openssl@3/bin/openssl",
    ]
    for candidate in candidates:
        executable = shutil.which(candidate)
        if not executable:
            continue
        try:
            _derive_public_key(executable, bytes(32))
        except (OSError, ValueError, subprocess.SubprocessError):
            continue
        return executable
    raise ValueError("ML-DSA-87 seed-only DER requires a compatible OpenSSL. Set OPENSSL to its executable path.")


def public_key(path, executable=None):
    executable = executable or check_genesis_openssl()
    seed = path.read_bytes() if path.exists() else install(path, secrets.token_bytes(32))
    if len(seed) != 32 or path.stat().st_mode & 0o077:
        raise ValueError(f"invalid seed length or permissions at {path}")
    return _derive_public_key(executable, seed)


def smollm2_opening():
    """Extract public TIR metadata only; the manifest stays independent of registrations and votes."""
    evidence = Path(__file__).resolve().parents[2] / "docs/evidence/palw"
    candidate = json.loads((evidence / "testnet12-smollm2-1.7b-hex64-candidate.json").read_text())
    binding = (evidence / "testnet12-smollm2-initial-binding.borsh").read_bytes()
    disclosure = bytes.fromhex(candidate["programDisclosureHex"])
    return class_opening(binding, disclosure, bytes.fromhex(candidate["inventoryRoot"]), bytes.fromhex(candidate["tokenizerId"]))


def class_opening(binding, disclosure, inventory, tokenizer):
    """Reconstruct the public Borsh (inventory, class) pair. The native reader verifies it."""
    layout_len, _ = struct.unpack_from("<II", disclosure)
    layout = disclosure[8:8 + layout_len]
    # Binding version, class, container, opening version, manifest digest and program kind.
    program_length_offset = struct.calcsize("<H64s64sH64sH")
    program_size, = struct.unpack_from("<I", binding, program_length_offset)
    encoded_program = binding[program_length_offset:program_length_offset + 4 + program_size]
    if not (len(layout) == layout_len > 0 and program_size > 0 and len(encoded_program) == program_size + 4
            and len(inventory) == len(tokenizer) == 64):
        raise ValueError("incomplete TIR class opening")
    return inventory + struct.pack("<H", 1) + encoded_program + layout + tokenizer


def check_smollm2_opening(opening):
    if len(opening) != 14002 or hashlib.sha256(opening).hexdigest() != "a60adc8cadd1e28769c30f791c6843fa01e9bc4fdf9083b589e3132e07e47924":
        raise ValueError("unexpected SmolLM2-1.7B genesis class opening")


def predecessor_keys(custody, executable, *, fresh):
    """Use the holder CLI layout only for a new, exclusively created four-node drill."""
    seats = [d / "tb1-predecessor" for d in custody]
    if not fresh:
        if any(os.path.lexists(path) for path in seats):
            raise ValueError("refusing a second predecessor layout")
        return [public_key(d / "predecessor.seed", executable) for d in custody]

    # Check all seats before creating any keys. Never convert a retained signing
    # directory or publish its contents as an inventory of original journals.
    if len(custody) != 4 or any(d.is_symlink() or d.parent.is_symlink() or not d.is_dir()
                                or d.stat().st_mode & 0o077 or any(d.iterdir()) for d in custody):
        raise ValueError("expected four empty private seat directories")
    if len({(d.stat().st_dev, d.stat().st_ino) for d in custody}) != 4:
        raise ValueError("duplicate predecessor custody")
    for seat in seats:
        seat.mkdir(mode=0o700)
    return [public_key(seat / "signing.seed", executable) for seat in seats]


def mad2_assignment(ballots, stops):
    """The public MAD2 roster commitment is independent of the TB1 origin."""
    safety = hashlib.sha3_512(b"MISAKA/private/MODEL_SAFETY/assignment/v1" + struct.pack(">QI", 1, 1) + b"".join(stops)).digest()
    terms = safety + struct.pack(">QQI", 1, 1, 1) + b"".join(ballots)
    return hashlib.sha3_512(b"MISAKA/private/MAD2/assignment/v1" + terms).digest()


def genesis_terms(isolation, predecessors, treasury, bonds, ballots, stops, resumes):
    """Encode the fixed key assignments for the public manifest and its offline readback."""
    keys = [treasury, *predecessors, *bonds, *ballots, *stops, *resumes]
    if len(set(keys)) != 33 or len(keys) != 33 or any(len(k) != 2592 or not any(k) for k in keys):
        raise ValueError("duplicate or invalid Devnet public key")
    # Existing Tb1BootstrapPlan Borsh encoding. Blue positions precede their release windows.
    assignment = mad2_assignment(ballots, stops)
    plan = assignment + b"".join(predecessors) + struct.pack("<11Q", 4, 6, 8, 10, 12, 16, 18, 24, 28, 30, 36)
    terms = bytes.fromhex(RELEASE_PROFILE_SHA256) + isolation + plan + treasury + b"".join(bonds + ballots + stops + resumes)
    return plan, terms


def prepare(state, smollm2=False, short_court=False, *, deferred_listing=False, fresh_tb1=False):
    if any(os.path.lexists(state / name) for name in ("paid-genesis-w10.borsh", "tb1-direct-genesis.json")):
        raise ValueError("direct Genesis cannot acquire predecessor custody")
    if deferred_listing and (not smollm2 or short_court):
        raise ValueError("deferred listing requires the ordinary SmolLM2 devnet")
    custody = [state / f"node-{i}" / "keys" for i in range(1, 5)]
    if not all(d.is_dir() for d in custody):
        raise ValueError("expected four existing seat custody directories")
    # Only the commitment to the local nonce is part of the public manifest.
    isolation = hashlib.sha3_512(bytes.fromhex((state / "genesis-salt").read_text().strip())).digest()
    executable = check_genesis_openssl()
    if fresh_tb1 and (os.path.lexists(state / "predecessor-plan.json") or any(state.glob("paid-genesis-*.borsh"))):
        raise ValueError("expected a fresh predecessor plan and genesis")
    predecessors = predecessor_keys(custody, executable, fresh=fresh_tb1)
    treasury = public_key(custody[0] / "treasury.seed", executable)
    bonds = []
    for n in range(8):
        for role in ("owner", "operator"):
            bonds.append(public_key(custody[n % 4] / f"bond-{n}-{role}.seed", executable))
    ballots, stops, resumes = [
        [public_key(d / f"mad2-{role}.seed", executable) for d in custody] for role in ("ballot", "stop", "resume")
    ]
    plan, terms = genesis_terms(isolation, predecessors, treasury, bonds, ballots, stops, resumes)
    manifest = b"MSKPDV01" + struct.pack("<IQQ", 1, 64, 128) + terms
    path = state / "paid-genesis-v1.borsh"
    if smollm2:
        opening = smollm2_opening()
        check_smollm2_opening(opening)
        manifest = (b"MSKPDV09" if deferred_listing else b"MSKPDV02") + struct.pack("<IQQ", 1, 16, 40) + terms + opening
        path = state / "paid-genesis-v2.borsh"
        if short_court:
            manifest = b"MSKPDV04" + manifest[8:]
            path = state / "paid-genesis-short-court.borsh"
    # Preserve a pinned V manifest on restart. Fresh genesis uses allocation V4.
    if not path.exists() or path.read_bytes()[:6] != b"MSKPDV":
        manifest = b"MSKPDW" + manifest[6:]
    if install(path, manifest) != manifest:
        raise ValueError("retained manifest differs from the current seat keys or genesis terms")
    plan_id = hashlib.sha3_512(b"MISAKA/private/TB1/isolated-bootstrap/v1" + plan).hexdigest()
    public_plan = (json.dumps({"planId": plan_id, "planBorshHex": plan.hex()}, indent=2) + "\n").encode()
    if install(state / "predecessor-plan.json", public_plan) != public_plan:
        raise ValueError("retained predecessor plan differs from the Devnet genesis")
    return hashlib.sha256(manifest).hexdigest()


def prepare_direct(state, plan):
    """Create a fresh eight-node devnet-1 W10. Never migrate existing custody."""
    from paid_direct_genesis import prepare_w10
    return prepare_w10(state, plan)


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
    if hashlib.sha256(old).hexdigest() != source_pin or not old.startswith((b"MSKPDV02", b"MSKPDW02")):
        raise ValueError("expected an authenticated paid Devnet v2 manifest")
    if len(old) != 85812 + 14002:
        raise ValueError("invalid paid Devnet v2 manifest length")
    nonce = hashlib.sha3_512(b"MISAKA/isolated-devnet/deferred-award/v1" + old[nonce_start:nonce_end]).digest()
    new = old[:6] + b"03" + old[8:nonce_start] + nonce + old[nonce_end:]
    if install(state / "paid-genesis-v3.borsh", new) != new:
        raise ValueError("retained v3 manifest differs from the pinned v2 input")
    return hashlib.sha256(new).hexdigest()


def prepare_multi_claim_short_court(state, source, source_pin):
    """Pin an isolated four-Original profile while keeping the v4 ledger readable."""
    old = source.read_bytes()
    if len(old) != 85812 + 14002 or not old.startswith((b"MSKPDV04", b"MSKPDW04")) or hashlib.sha256(old).hexdigest() != source_pin:
        raise ValueError("expected a pinned short Court v4 manifest")
    nonce_start = 8 + struct.calcsize("<IQQ") + 32
    nonce_end = nonce_start + 64
    nonce = hashlib.sha3_512(b"MISAKA/isolated-devnet/multi-claim-short-court/v1" + old[nonce_start:nonce_end]).digest()
    manifest = old[:6] + b"05" + old[8:nonce_start] + nonce + old[nonce_end:]
    path = state / "paid-genesis-multi-claim-short-court.borsh"
    if install(path, manifest) != manifest:
        raise ValueError("retained multi-Claim manifest differs from the pinned v4 input")
    return hashlib.sha256(manifest).hexdigest()


def prepare_rolling_court(state, source, source_pin, terms, opening, protected_successors):
    """Commit the initial ROLE opening and the prospective horizon in a separate isolated genesis."""
    old = source.read_bytes()
    if len(old) != 85812 + 14002 or not old.startswith((b"MSKPDV05", b"MSKPDW05")) or hashlib.sha256(old).hexdigest() != source_pin:
        raise ValueError("expected a pinned short Court v5 manifest")
    terms = terms.read_bytes()
    opening = opening.read_bytes()
    if len(terms) != 164 or len(opening) != 400 or not 1 <= protected_successors <= 16:
        raise ValueError("invalid initial ROLE opening or successor horizon")
    commitment = hashlib.sha3_512(b"MISAKA/TB1/common-role/rolling-schedule/v1" + opening).digest()
    if terms[64:128] != commitment:
        raise ValueError("schedule differs from the committed ROLE terms")
    descriptor = terms + opening + bytes([protected_successors])
    nonce_start = 8 + struct.calcsize("<IQQ") + 32
    nonce_end = nonce_start + 64
    nonce = hashlib.sha3_512(b"MISAKA/isolated-devnet/rolling-court/v1" + old[nonce_start:nonce_end] + descriptor).digest()
    manifest = old[:6] + b"07" + old[8:nonce_start] + nonce + old[nonce_end:] + descriptor
    if install(state / "paid-genesis-rolling-court.borsh", manifest) != manifest:
        raise ValueError("retained rolling Court manifest differs from the pinned inputs")
    return hashlib.sha256(manifest).hexdigest()


def prepare_gc2_rolling_court(state, source, source_pin, dealer_file, dealer_pin):
    """Derive a new isolated genesis from the pinned v7 and pinned GC2 dealer terms."""
    old = source.read_bytes()
    if len(old) != 85812 + 14002 + 565 or old[:8] not in (b"MSKPDV07", b"MSKPDW07") or hashlib.sha256(old).hexdigest() != source_pin:
        raise ValueError("expected a pinned rolling Court v7 manifest")
    dealer = dealer_file.read_bytes()
    layout = struct.Struct("<QQHI64s")
    if len(dealer) != layout.size or hashlib.sha256(dealer).hexdigest() != dealer_pin:
        raise ValueError("GC2 isolated dealer descriptor length or pin mismatch")
    first, until, slots, trials, policy = layout.unpack(dealer)
    full_daa, = struct.unpack_from("<Q", old, 12)
    if not full_daa <= first < until or not 0 < slots <= trials or not any(policy):
        raise ValueError("invalid GC2 isolated dealer activation bounds")
    nonce_start = struct.calcsize("<8sIQQ32s")
    nonce_end = nonce_start + 64
    nonce = hashlib.sha3_512(b"MISAKA/isolated-devnet/gc2-rolling-court/v1" + bytes.fromhex(source_pin) + dealer).digest()
    manifest = old[:6] + b"08" + old[8:nonce_start] + nonce + old[nonce_end:] + dealer
    if install(state / "paid-genesis-gc2-rolling-court.borsh", manifest) != manifest:
        raise ValueError("retained combined manifest differs from the pinned inputs")
    return hashlib.sha256(manifest).hexdigest()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("state", type=Path, nargs="?")
    parser.add_argument("--check-openssl", action="store_true",
                        help="check ML-DSA-87 public derivation before reserving a session, without accessing seat keys")
    parser.add_argument("--smollm2", action="store_true", help="commit the SmolLM2-1.7B TIR class at genesis")
    parser.add_argument("--short-court", action="store_true", help="prepare a separate SmolLM2 genesis with deadline-based Court")
    derived = parser.add_mutually_exclusive_group()
    derived.add_argument("--direct-genesis-plan", type=Path,
                         help="fresh eight-node W10 direct service with finite public terms (paid_direct_genesis.py)")
    derived.add_argument("--deferred-award-from", type=Path, help="derive a separate v3 manifest from pinned v2 public inputs")
    derived.add_argument("--multi-claim-from", type=Path, help="derive a separate four-Original short Court manifest from pinned v4 inputs")
    derived.add_argument("--rolling-court-from", type=Path, help="derive an isolated rolling Court manifest from pinned v5 inputs")
    derived.add_argument("--gc2-rolling-court-from", type=Path, help="derive a new isolated genesis from pinned v7 and GC2 terms")
    parser.add_argument("--gc2-dealer-descriptor", type=Path, help="Borsh-encoded isolated GC2 dealer terms")
    parser.add_argument("--gc2-dealer-pin", help="adopted SHA-256 of the isolated GC2 dealer terms")
    parser.add_argument("--initial-role-terms", type=Path)
    parser.add_argument("--initial-role-opening", type=Path)
    parser.add_argument("--protected-successors", type=int)
    parser.add_argument("--source-pin", help="SHA-256 of the source manifest")
    args = parser.parse_args()
    if args.check_openssl:
        if any(value is not None and value is not False for key, value in vars(args).items() if key != "check_openssl"):
            parser.error("--check-openssl is a standalone read-only operation")
        try:
            executable = Path(check_genesis_openssl()).resolve(strict=True)
            print(json.dumps({"executable": str(executable), "sha256": hashlib.sha256(executable.read_bytes()).hexdigest(),
                              "operation": "ML-DSA-87 seed-only DER public key"}))
        except (ValueError, OSError) as error:
            parser.error(str(error))
        raise SystemExit(0)
    if args.state is None:
        parser.error("state is required when preparing a genesis")
    rolling_options = (args.initial_role_terms, args.initial_role_opening, args.protected_successors)
    if args.direct_genesis_plan is not None:
        if args.smollm2 or args.short_court or any(v is not None for v in (
                args.source_pin, args.gc2_dealer_descriptor, args.gc2_dealer_pin, *rolling_options)):
            parser.error("--direct-genesis-plan requires a fresh dedicated W10 state")
        try:
            print(prepare_direct(args.state, args.direct_genesis_plan))
        except (ValueError, OSError, subprocess.SubprocessError, RecursionError) as error:
            parser.error(str(error))
    elif args.gc2_rolling_court_from is not None:
        if not (args.source_pin and args.gc2_dealer_descriptor and args.gc2_dealer_pin) or args.smollm2 or args.short_court or any(v is not None for v in rolling_options):
            parser.error("combined v8 requires --source-pin, --gc2-dealer-descriptor and --gc2-dealer-pin")
        print(prepare_gc2_rolling_court(args.state, args.gc2_rolling_court_from, args.source_pin, args.gc2_dealer_descriptor, args.gc2_dealer_pin))
    elif args.gc2_dealer_descriptor is not None or args.gc2_dealer_pin is not None:
        parser.error("GC2 descriptor options require --gc2-rolling-court-from")
    elif args.rolling_court_from is not None:
        if not args.source_pin or args.smollm2 or args.short_court or any(value is None for value in rolling_options):
            parser.error("--rolling-court-from requires --source-pin, --initial-role-terms, --initial-role-opening and --protected-successors")
        print(prepare_rolling_court(args.state, args.rolling_court_from, args.source_pin, *rolling_options))
    elif any(value is not None for value in rolling_options):
        parser.error("initial ROLE and protected-successor options require --rolling-court-from")
    elif args.multi_claim_from is not None:
        if not args.source_pin or args.smollm2 or args.short_court:
            parser.error("--multi-claim-from requires --source-pin and already includes SmolLM2 and short Court")
        print(prepare_multi_claim_short_court(args.state, args.multi_claim_from, args.source_pin))
    elif args.deferred_award_from is not None:
        if not args.source_pin or args.smollm2 or args.short_court:
            parser.error("--deferred-award-from requires --source-pin and already includes SmolLM2")
        print(prepare_deferred_award_manifest(args.state, args.deferred_award_from, args.source_pin))
    else:
        if args.source_pin:
            parser.error("--source-pin requires a source manifest")
        print(prepare(args.state, args.smollm2 or args.short_court, args.short_court))

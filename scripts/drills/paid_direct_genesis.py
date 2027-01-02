"""Isolated devnet-1 MSKPDW10. No recovery, transaction, lease or spending authority.

Invoke mac_paid_devnet_genesis.py STATE --direct-genesis-plan PLAN.json.
Use an empty private STATE or eight fresh node-1..8/keys roots and a
genesis-salt (64 random bytes as lowercase hex). Bond i belongs only to
node-(i+1). Seats 0..3 use that node's keys as the CLI custody directory,
bond-i-owner.seed, bond-i-operator.seed and direct-payer.seed. Funding
outpoints and consent cannot be supplied before Genesis is selected.

PLAN fields are listed in terms(). The EXEC, PANEL and ROLE outer reservations
use the public RecoveryRound shape. ROLE.freezePolicy is Rules.direct_descriptor()
with genesis, prior_params and prior_schedule zeroed. Rust checks that identity
and binds the resolved successor terms after Genesis. No paid release or winning
time is derived from them. A test vector is in tests/test_paid_direct_genesis.py.
"""
import hashlib
import json
import os
from pathlib import Path
import secrets
import stat
import struct

import mac_paid_devnet_genesis as base
from tb1_common_recovery_request import ADOPTED_STAGE_POLICY_ID, uint
from tb1_recovery_request import digest

RULES = hashlib.sha3_512(b"MISAKA/TB1/direct/rules/v1TB1G1C01TB1G1R01TB1G1S01" + struct.pack("<H", 1)).digest()
AUTH_RULES = hashlib.sha3_512(b"MISAKA/TB1/direct/rules/v2TB1G1C01TB1G1R01TB1G1S01" +
                           struct.pack("<HQQQ", 2, 3, 3, 1)).digest()
AUTH_DEPTH = dict(version=2, rulesId=AUTH_RULES.hex(), selectedEdges=3, blue=3, daa=1)
G14 = hashlib.sha3_512(b"MISAKA/private/TB1/PANEL/stake-ticket/full-replay/v1" + struct.pack(">I", 1)).digest()
STAGE = bytes.fromhex(ADOPTED_STAGE_POLICY_ID)
MAX = (1 << 64) - 1
COLLATERAL = 93_906_321_001_040  # config::premine::PALW_T12_GENESIS_BOND_COLLATERAL_SOMPI
MANIFEST = "paid-genesis-w10.borsh"
SUMMARY = "tb1-direct-genesis.json"
JOB_SIGNERS = ("resident-job-input-87.seed", "bond-0-owner.seed", "resident-job-original-fee-87.seed")
# Minimal review pays under the same Original payer identity. Its UTXOs
# remain disjoint from both ordinary Holder operation and Original inputs.
PAID_SIGNERS = (*JOB_SIGNERS[:2], "ready-fee.seed")
DUTY_FILES = ("common-signing-87.seed", "common-channel-EXEC-87.seed",
              "common-channel-PANEL-87.seed", "common-channel-ROLE-87.seed")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "duplicate direct plan field")
    return result


def fields(doc, names):
    require(type(doc) is dict and set(doc) == set(names.split()), "missing or unexpected direct plan field")


def identifier(value):
    require(type(value) is str, "expected public digest")
    return digest(value, 64)


def rounds(rows, opened, until):
    fields(rows, "EXEC PANEL ROLE")
    encoded = bytearray()
    for purpose in ("EXEC", "PANEL", "ROLE"):
        row = rows[purpose]
        fields(row, "vssAndFreezeBlue releaseFromDaa deadlineExclusiveDaa freezePolicy")
        cuts = row["vssAndFreezeBlue"]
        require(type(cuts) is list and len(cuts) == 6 and [uint(v) for v in cuts] == sorted(set(cuts))
                and 0 < cuts[0] and cuts[-1] < MAX, "invalid outer Blue schedule")
        release, deadline = uint(row["releaseFromDaa"]), uint(row["deadlineExclusiveDaa"])
        require(opened < release < deadline <= until, "outer reservation outside the first term")
        freeze = identifier(row["freezePolicy"])
        require(purpose != "PANEL" or freeze == G14, "PANEL requires one complete G14 replay")
        encoded.extend(struct.pack("<8Q", *cuts, release, deadline) + freeze)
    ex, pa = rows["EXEC"], rows["PANEL"]
    a, b = ex["vssAndFreezeBlue"], pa["vssAndFreezeBlue"]
    require(a[5] < b[5] and ex["releaseFromDaa"] < pa["releaseFromDaa"]
            and a[5] >= max(a[4], b[4]) + 2, "missing joint preparation or reversed EXEC/PANEL")
    return bytes(encoded)


def terms(plan):
    plan = dict(plan)
    split = plan.pop("splitGenesis", False)
    require(type(split) is bool, "invalid split Genesis selector")
    fields(plan, """fullDaa openDaa startUntilExclusive serviceUntilExclusive evidenceUntilExclusive
        exposureSompi cumulativeCap feeCaps maxCandidates faultBound commonManagement suite rounds
        successorUntilExclusive successorEvidenceUntilExclusive""")
    full, opened, start, until, evidence = (uint(plan[k]) for k in (
        "fullDaa", "openDaa", "startUntilExclusive", "serviceUntilExclusive", "evidenceUntilExclusive"))
    require(((full, opened)==(9,10) if split else 14 < full < opened) and opened < start < until < evidence < MAX, "invalid activation or first-term bounds")
    successor, retained = uint(plan["successorUntilExclusive"]), uint(plan["successorEvidenceUntilExclusive"])
    require(until < successor < retained < MAX, "invalid successor duty or evidence bounds")
    exposure, total = uint(plan["exposureSompi"]), uint(plan["cumulativeCap"])
    caps = plan["feeCaps"]
    require(type(caps) is list and len(caps) == 4 and all(uint(v) >= 2 for v in caps)
            and sum(caps) <= total < MAX and 0 < exposure <= COLLATERAL, "invalid direct fee or exposure limits")
    maximum, fault = uint(plan["maxCandidates"], 32), uint(plan["faultBound"], 8)
    require(maximum >= 8 and fault <= 1 and type(plan["commonManagement"]) is bool,
            "invalid candidate or fault assumptions for eight Genesis bonds")
    return (STAGE + identifier(plan["suite"])
            + struct.pack("<6QIB?", opened, start, until, evidence, exposure, total, maximum, fault, plan["commonManagement"])
            + rounds(plan["rounds"], opened, until) + struct.pack("<QQ", successor, retained))


def private_dir(path):
    info = path.lstat()
    require(stat.S_ISDIR(info.st_mode) and not info.st_mode & 0o077 and info.st_uid == os.getuid(),
            "expected a private directory owned by the operator")
    return info.st_dev, info.st_ino


def create(path, data):
    # No reuse of a file created by another concurrent setup.
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as output:
        output.write(data)
        output.flush()
        os.fsync(output.fileno())


def fresh(state):
    private_dir(state)
    nodes = [state / f"node-{n}" for n in range(1, 9)]
    salt = state / "genesis-salt"
    if not any(state.iterdir()):
        for node in nodes:
            node.mkdir(mode=0o700)
            (node / "keys").mkdir(mode=0o700)
        create(salt, (secrets.token_hex(64)+"\n").encode())
    require({p for p in state.glob("node-*")} == set(nodes)
            and not any(state.glob("paid-genesis-*"))
            and not any(os.path.lexists(state/name) for name in ("predecessor-plan.json", SUMMARY, "db")),
            "W10 requires a fresh eight-node session")
    custody = [n / "keys" for n in nodes]
    require(len({private_dir(d) for d in (state, *nodes, *custody)}) == 17
            and all(set(node.iterdir()) == {keys} and not any(keys.iterdir()) for node, keys in zip(nodes, custody)),
            "expected eight empty independent custody directories")
    info = salt.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_uid == os.getuid()
            and not info.st_mode & 0o077 and info.st_size in (128, 129), "invalid private Genesis salt")
    raw = salt.read_bytes()
    require(all(c in b"0123456789abcdef" for c in raw[:128]) and raw[128:] in (b"", b"\n")
            and raw[:128] != b"0"*128, "invalid Genesis salt")
    return custody, hashlib.sha3_512(bytes.fromhex(raw[:128].decode("ascii"))).digest()


def operator_id(public):
    return hashlib.blake2b(struct.pack("<Q", len(public)) + public, key=b"misaka-palw/state-v2/operator-id/v1").digest()


def seat_bytes(index, owner, operator, duty, payer, cap):
    keys = [hashlib.sha3_512(b"MISAKA/TB1/common-role/channel-key/v2" + key).digest() for key in duty]
    address = hashlib.blake2b(payer, key=b"kaspa-pq-v2/address/mldsa87").digest()
    return (struct.pack("<I", index) + operator_id(owner) + operator_id(operator)
            + b"".join(keys) + address + struct.pack("<Q", cap))


# W11 appends the bounded control contract. Never interpret a W10 suffix
# or a launch option as new rights. Keep the original session filename.
CARRIAGE = struct.Struct("<HQQQ4B2BQQQQ")
WIRE_SIZE = 102246
import paid_genesis_models as initial
CONTROL_END = WIRE_SIZE + CARRIAGE.size
MAX_WIRE = CONTROL_END + initial.LIMIT
CARRIAGE_DOMAIN = b"MISAKA/TB1/carriage/rules/v1"


EDGE_DOMAIN = b"MISAKA/TB1/carriage/edge/v1/genesis/65536/history1/stage1"
MARKET_DOMAIN = EDGE_DOMAIN+b"/T13-MARKET-1/custody1"
CARRIAGE_DOMAINS = {1:CARRIAGE_DOMAIN, 2:EDGE_DOMAIN, 3:MARKET_DOMAIN,
                    4:EDGE_DOMAIN+b"/paid1", 5:MARKET_DOMAIN+b"/paid1", 6:MARKET_DOMAIN+b"/paid1/control1"}
CARRIAGE_MAGIC = {1:b"MSKPDW11", 2:b"MSKPDW12", 3:b"MSKPDW12", 4:b"MSKPDW13", 5:b"MSKPDW13", 6:b"MSKPDW13"}
EDGE_VERSIONS = (2,3,4,5,6)
MARKET_VERSIONS = (3,5,6)
PAID_VERSIONS = (4,5,6)
RESERVED_VERSION = 6
SPLIT_MAGIC = b"MSKPDW14"


def carriage_id(raw):
    version, = struct.unpack_from("<H",raw)
    require(len(raw)==CARRIAGE.size and version in CARRIAGE_DOMAINS, "unknown carriage profile")
    return hashlib.sha3_512(CARRIAGE_DOMAINS[version]+raw).hexdigest()


def direct_wire(raw):
    if len(raw)==WIRE_SIZE:
        return raw[:8]==b"MSKPDW10"
    if raw[:8] in (initial.LEGACY_MAGIC, initial.MAGIC):
        if not CONTROL_END < len(raw) <= MAX_WIRE:
            return False
        try:
            base.check_smollm2_opening(raw[85812:99814])
            initial.decode(raw[CONTROL_END:], raw[85812:99814])
        except (ValueError, struct.error):
            return False
    elif len(raw)!=CONTROL_END:
        return False
    version, = struct.unpack_from("<H",raw,WIRE_SIZE)
    if raw[:8] in (SPLIT_MAGIC, initial.LEGACY_MAGIC, initial.MAGIC):
        return version == RESERVED_VERSION and struct.unpack_from("<IQQ", raw, 8) == (1,9,10)
    return raw[:8] == CARRIAGE_MAGIC.get(version)


def carriage_wire(r):
    fields = ("version","originMs","intervalMs","slotLimit","order","faults","quorum",
              "skewMs","signatureMs","propagationMs","verificationMs")
    require(type(r) is dict and set(r)==set(fields) and type(r['order']) is list and len(r['order'])==4
            and all(type(n) is int and 0<=n<=MAX for n in r['order']+[r[k] for k in fields if k!='order']),
            "invalid TB1 carriage terms")
    cost = 2*r['skewMs'] + 2*r['signatureMs'] + 3*r['propagationMs'] + 2*r['verificationMs']
    require(r['version'] in CARRIAGE_DOMAINS and r['intervalMs'] in (1000,2000)
            and sorted(r['order'])==list(range(4)) and (r['faults'],r['quorum'])==(1,3)
            and min(r['originMs'],r['slotLimit'],r['signatureMs'],r['propagationMs'],r['verificationMs'])>0
            and cost < r['intervalMs'] and r['originMs']+r['intervalMs']*r['slotLimit']<=MAX,
            "invalid TB1 carriage calendar, duty order or response bounds")
    return CARRIAGE.pack(*(r[k] for k in fields[:4]), *r['order'], *(r[k] for k in fields[5:]))


def checked_plan(plan):
    """Check the complete unsigned plan identically at ROLE binding and before key creation."""
    plan = dict(plan)
    # Only fresh creation reaches here. Restore always reads the exact
    # signed wire version. An explicit v1 is kept for compatibility fixtures.
    version = plan.pop("registrationVersion", 2)
    require(type(version) is int and version in (1,2), "unknown direct registration profile")
    rules = RULES if version == 1 else AUTH_RULES
    extension = b""
    if "carriage" in plan:
        require(version == 2 and plan["faultBound"] == 1, "carriage requires authenticated four-seat registration")
        extension = carriage_wire(plan.pop("carriage"))
    if "genesisModels" in plan:
        require(type(plan["genesisModels"]) is list, "expected explicit W15 catalog")
    catalog = plan.pop("genesisModels", None)
    suffix = terms(plan)
    split = plan.get("splitGenesis", False)
    require(not split or extension and struct.unpack_from("<H", extension)[0]==RESERVED_VERSION,
            "split Genesis requires reserved control")
    opening = base.smollm2_opening()
    base.check_smollm2_opening(opening)
    require(catalog is None or split, "W15 requires split Genesis")
    inventory = initial.encode(catalog, opening) if catalog is not None else b""
    return version, rules, extension, suffix, split, opening, inventory


def prepare_w10(state, plan_path):
    with Path(plan_path).open("rb") as source:
        raw = source.read(16_385)
    require(len(raw) <= 16_384, "oversized direct plan")
    plan = json.loads(raw, object_pairs_hook=unique)
    version, rules, extension, suffix, split, opening, inventory = checked_plan(plan)
    executable = base.check_genesis_openssl()
    custody, nonce = fresh(state)
    seen, public = set(), set()

    def provision(path, *, storage=False):
        seed = secrets.token_bytes(32)
        tag = hashlib.sha256(seed).digest()
        require(any(seed) and tag not in seen, "repeated or empty key material")
        seen.add(tag)
        create(path, seed)
        if storage:
            return
        key = base._derive_public_key(executable, seed)
        require(len(key) == 2592 and any(key) and key not in public, "duplicate or empty Genesis public key")
        public.add(key)
        return key

    treasury = provision(custody[0] / "treasury.seed")
    bonds = [provision(home / f"bond-{i}-{role}.seed") for i, home in enumerate(custody) for role in ("owner", "operator")]
    ballots, stops, resumes = [[provision(home / f"mad2-{role}.seed") for home in custody[:4]]
                               for role in ("ballot", "stop", "resume")]
    seats = bytearray()
    for i, home in enumerate(custody[:4]):
        directory = home / "common-87-keys"
        directory.mkdir(mode=0o700)
        duty = [provision(directory / name) for name in DUTY_FILES]
        provision(directory / "storage.key", storage=True)
        payer = provision(home / "direct-payer.seed")
        provision(home / "ready-fee.seed")
        seats.extend(seat_bytes(i, bonds[2*i], bonds[2*i+1], duty, payer, plan["feeCaps"][i]))

    # The reward signer is the registered owner of the funding bond.
    # Keep the two other Job keys independent of that existing identity.
    for name in (JOB_SIGNERS[0], JOB_SIGNERS[2]):
        provision(custody[0] / name)
    config = struct.pack("<HQ", version, 1) + bytes(seats) + suffix
    configuration = hashlib.sha3_512(b"MISAKA/TB1/direct/genesis/v1" + rules + config).hexdigest()
    # The original fixed manifest prefix retains only the independent MAD2 assignment.
    magic = CARRIAGE_MAGIC[struct.unpack_from("<H",extension)[0]] if extension else b"MSKPDW10"
    if split:
        magic = initial.MAGIC if inventory else SPLIT_MAGIC
    prefix = (struct.pack("<8sIQQ", magic, 1, plan["fullDaa"], plan["openDaa"])
              + bytes.fromhex(base.RELEASE_PROFILE_SHA256) + nonce + base.mad2_assignment(ballots, stops)
              + bytes(4*2592 + 11*8) + treasury + b"".join(bonds + ballots + stops + resumes))
    require(len(prefix) == 85812 and len(config) == 2432, "unexpected W10 wire extent")
    manifest = prefix + opening + config + extension + inventory
    pin = hashlib.sha256(manifest).hexdigest()
    metadata = dict(network="devnet-1", manifestSha256=pin, planSha256=hashlib.sha256(raw).hexdigest(),
                    tb1DirectService=dict(configuration=configuration, rulesId=rules.hex(), openDaa=plan["openDaa"]))
    if extension:
        metadata["tb1CarriageRulesId"] = carriage_id(extension)
    create(state / SUMMARY, (json.dumps(metadata, sort_keys=True)+"\n").encode())
    create(state / MANIFEST, manifest)
    return pin

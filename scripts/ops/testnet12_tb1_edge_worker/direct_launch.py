"""Build a bare W10 archive fleet and the later isolated P2 inspection commands.

The owner supplies the fixed executable pins and the native inspection. No
subprocess, signing, peer connection or clock operation runs in this module.
Never start a P2 archive on a predecessor database. The native application
performs the four-store audit again in every activating process.
"""
from hashlib import file_digest, sha256
import json
import mmap
import os
from pathlib import Path
import re
import stat

from devnet_verification import unique
from mac_paid_devnet_genesis import RELEASE_PROFILE_SHA256
from paid_devnet_checkpoint_four import fresh_eight_plan, node_argv, space
from paid_direct_genesis import MAX_WIRE, direct_wire
from paid_direct_genesis import DUTY_FILES, JOB_SIGNERS, MANIFEST, SUMMARY
from tb1_session import audit, GROUPS
from protected_claim_observation import consensus_params_id, hash64, require, unsigned
from testnet12_mad2_payments import canonical, private_directory, retained
import testnet12_tb1_trial_local as local
from .direct_readback import readback

PORTS = ("p2p", "borsh", "json", "grpc", "evm")
IDENTITY = ("genesis", "consensusParamsId", "consensusScheduleId", "consensusIdentityId", "manifestSha256")


def regular(path):
    meta = path.lstat()
    require(path.is_absolute() and path.resolve(strict=True) == path and stat.S_ISREG(meta.st_mode),
            "expected a canonical regular file")
    return meta


def document(path, size):
    require(0 < regular(path).st_size <= size, "empty or oversized launch input")
    with path.open("rb") as source:
        raw = source.read(size+1)
    require(0 < len(raw) <= size, "oversized launch input")
    return raw


def pinned(entry):
    require(type(entry) is dict and set(entry) == {"path", "sha256"} and type(entry["path"]) is str,
            "expected one absolute file and SHA256")
    path = Path(entry["path"])
    require(str(path) == entry["path"] and regular(path).st_size > 0, "invalid pin path")
    with path.open("rb") as source:
        require(file_digest(source, "sha256").hexdigest() == entry["sha256"], "file differs from its pin")
    return path


def executable(entry, commit):
    path = pinned(entry)
    require(os.access(path, os.X_OK), "non-executable candidate")
    with path.open("rb") as source, mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as image:
        require(image.find(commit.encode("ascii")) >= 0, "candidate lacks the full embedded commit")
    return path


def profile(root):
    private_directory(root)
    wire = document(root/MANIFEST, MAX_WIRE)
    economics = root/"economics.json"
    require(direct_wire(wire)
            and sha256(document(economics, 16384)).hexdigest() == wire[28:60].hex() == RELEASE_PROFILE_SHA256,
            "expected W10 with the adopted release profile")
    return ["devnet-1", str(root/MANIFEST), sha256(wire).hexdigest(), str(economics)], wire


def inspection(root, node_binary, source_commit):
    """For the initial native --print-paid-devnet-genesis read before prepare()."""
    require(re.fullmatch("[0-9a-f]{40}", source_commit) and int(source_commit, 16), "full commit required")
    node = executable(node_binary, source_commit)
    original, _ = profile(root)
    return [str(node), "--print-paid-devnet-genesis", *original]


def check_custody(root):
    """Inspect file identities and modes only. Never read or emit private bytes."""
    seen = set()
    for i in range(8):
        home = root/f"node-{i+1}"
        keys = home/"keys"
        private_directory(home)
        private_directory(keys)
        paths = [keys/f"bond-{i}-{role}.seed" for role in ("owner", "operator")]
        if not i:
            paths.extend(keys/name for name in ("treasury.seed",JOB_SIGNERS[0],JOB_SIGNERS[2]))
        if i < 4:
            common = keys/"common-87-keys"
            private_directory(common)
            paths += [keys/"direct-payer.seed", keys/"ready-fee.seed", *(keys/f"mad2-{k}.seed" for k in ("ballot", "stop", "resume")),
                      *(common/name for name in (*DUTY_FILES, "storage.key"))]
        require(not any(os.path.lexists(keys/name) for name in ("predecessor.seed", "tb1-predecessor")),
                "legacy signing roots on direct Genesis")
        for path in paths:
            meta = regular(path)
            identity = meta.st_dev, meta.st_ino
            require(meta.st_uid == os.geteuid() and meta.st_nlink == 1 and meta.st_size == 32
                    and stat.S_IMODE(meta.st_mode) == 0o600 and identity not in seen,
                    "invalid or shared W10 custody")
            seen.add(identity)


def fleet(root, node, original, port_base, *, heartbeat=None, prefix_flags=None):
    require(type(port_base) is int and 1024 <= port_base <= 65535-74, "invalid private listener allocation")
    prefix = prefix_flags is not None
    require(prefix == (heartbeat is None), "prefix must not produce heartbeats")
    topology, specs = [], []
    for index in range(8):
        home = root/f"node-{index+1}"
        private_directory(home)
        ports = {name: port_base+10*index+j for j, name in enumerate(PORTS)}
        # Reuse the checkpoint launcher. Its positional order has JSON first.
        argv = node_argv(node, original, home,
                         [ports[name] for name in ("p2p", "json", "borsh", "grpc", "evm")],
                         index, True, heartbeat if index == 0 else None)
        store = home/"db"
        if prefix:
            argv[1] = "--stage-paid-p2-prefix"
            argv[6:6] = prefix_flags
            if index:
                argv.remove("--unsaferpc")
            argv[argv.index(f"--appdir={store}")] = f"--appdir={home/'p2-db'}"
            store = home/"p2-db"
        require(not os.path.lexists(store), "fresh archive path already occupied")
        topology.append(dict(ports=ports, argv=argv[1:]))
        specs.append(dict(argv=argv, environment=local.environment(home), cwd=str(home)))
    return dict(profile=original, node=topology), specs


def prepare(root, *, source_commit, node_binary, cli_binary, native, port_base):
    """Build the ordinary pre-P2 node specs. No worker or activation permission."""
    inspect = inspection(root, node_binary, source_commit)
    cli = executable(cli_binary, source_commit)
    require(not os.path.samefile(inspect[0], cli), "node and CLI must be separate")
    original, wire = profile(root)
    fixed = readback(native, wire)
    meta = json.loads(document(root/SUMMARY, 4096), object_pairs_hook=unique)
    require(inspect[2:] == original and meta["manifestSha256"] == original[2]
            and meta["network"] == original[0] and meta["tb1DirectService"] == native["tb1DirectService"]
            and native["build"]["sourceCommit"] == source_commit
            and native["build"]["privateIntegrationConfig"] is True
            and hash64(native["genesis"]) and hash64(native["utxoCommitment"])
            and all(consensus_params_id(native[k]) for k in ("consensusParamsId", "consensusScheduleId", "consensusIdentityId"))
            and not set(native).intersection(("tb1Generation", "isolatedGc2", "minimalGc2Activation", "commonRoleReleaseV2",
                                             "initialP2Candidate", "fourDbBootstrapInventory", "falconTrial", "nativePqTrial"))
            and [s["bond"]["index"] for s in fixed["registrations"]] == list(range(4)),
            "not the original pinned W10 predecessor")
    from paid_direct_genesis import CONTROL_END
    if len(wire) >= CONTROL_END:
        # No installed supply yet. The paid supervisor checks supply before launch.
        from .direct_preflight import require_genesis_capacity
        require_genesis_capacity(native)
    check_custody(root)
    # No CLI address override, private permit, source producer or time controls.
    treasury = local.dev_address(wire[10644:10644+2592])
    topology, specs = fleet(root, inspect[0], original, port_base, heartbeat=treasury)
    launch = dict(network="devnet-1", sourceCommit=source_commit, nodeBinary=node_binary, workerBinary=cli_binary,
                  releaseProfileSha256=RELEASE_PROFILE_SHA256, clock=dict(mode="wall"), workers=[],
                  **{k: native[k] for k in IDENTITY})
    # Only the leaves have loopback addPeer enabled. No public discovery.
    links = [dict(node=i, method="addPeer", params=dict(peerAddress=dict(ip=local.HOST, port=port_base),
                                                       isPermanent=True)) for i in range(1, 8)]
    return dict(kind="w10-predecessor-v1", topology=topology, launch=launch, specs=specs, links=links,
                portBase=port_base, inspection=inspect, launchAuthorized=False, signingAuthorized=False)


def install(root, *, verification, **inputs):
    """Seal inputs for the existing supervisor. It owns guards, processes and stops."""
    prepared = prepare(root, **inputs)
    from . import direct_fees
    native = inputs["native"]
    direct_fees.check(native, readback(native, profile(root)[1]))
    original = document(verification, 8<<20)
    ledger = json.loads(original,object_pairs_hook=unique)
    require(all(k in ledger for k in ("commit","binarySha256","suites","tb1"))
            and "sourceLedgerSha256" not in ledger, "expected a fresh 46-case and six-group TB1 plan")
    require((ledger.get("paidModelProfile") == "W15") == ("genesisModels" in native),
            "verification model profile differs from Genesis")
    verification_pin = fresh_eight_plan(verification, inputs["source_commit"])
    report = audit(verification,ready=True)
    require(report["commit"] == inputs["source_commit"]
            and report["binarySha256"] == inputs["node_binary"]["sha256"]
            and len(report["tb1"]["NOT_RUN"]) == len(GROUPS)
            and verification_pin["planSha256"] == sha256(original).hexdigest()
            and verification.read_bytes() == original, "different candidate or prior TB1 session")
    prepared["launch"]["session"] = report["session"]
    space(root)
    local.free_ports(dict(ports=[list(row["ports"].values()) for row in prepared["topology"]["node"]], candidates=[]))
    topology = root/"direct-predecessor-topology.json"
    data = canonical(prepared["topology"])
    retained(topology, data)
    prepared["launch"].update(topology=dict(path=str(topology), sha256=sha256(data).hexdigest()),
                              verification=verification_pin)
    retained(root/"direct-predecessor-launch.json", canonical(prepared))
    return prepared


def _session_input(root, entry, maximum):
    path = Path(entry["path"])
    require(path.is_relative_to(root) and "keys" not in path.relative_to(root).parts
            and regular(path).st_size <= maximum, "expected a bounded public input from this session")
    raw = document(path, maximum)
    require(set(entry) == {"path", "sha256"} and str(path) == entry["path"]
            and sha256(raw).hexdigest() == entry["sha256"], "changed public input")
    return raw


def _json(root, entry, maximum):
    return json.loads(_session_input(root, entry, maximum), object_pairs_hook=unique)


def _flags(flag, entry):
    return [flag, entry["path"], entry["sha256"]]


def _sources(root, launch, sources):
    """Original inventory only. Native code authenticates all journal and DB contents."""
    inventory = _json(root, sources, 128 << 10)
    require(set(inventory) == {"version", "journalBaseline", "journalBaselineSha256", "sources"}
            and unsigned(inventory["version"]) == 1 and len(inventory["sources"]) == 4,
            "four original DBs required without exports, import or report overwrites")
    baseline = _json(root, dict(path=inventory["journalBaseline"], sha256=inventory["journalBaselineSha256"]), 64 << 20)
    point = baseline["checkpoint"]
    require(unsigned(baseline["verifiedPeers"]) == 4 and hash64(point["block"])
            and point["genesis"] == launch["genesis"] and point["params"] == launch["consensusParamsId"]
            and point["schedule"] == launch["consensusScheduleId"]
            and set(baseline["journals"]) == {"1", "2", "3", "4"}, "foreign journal baseline")
    identities, nodes = set(), set()
    for index, source in enumerate(inventory["sources"], 1):
        require(set(source) == {"consensusDb", "journal", "archive"}
                and baseline["journals"][str(index)], "missing original journal or unexpected source")
        db = Path(source["consensusDb"])
        home = next((root/f"node-{n}" for n in range(1, 9) if db.is_relative_to(root/f"node-{n}"/"db")), None)
        require(home is not None and home not in nodes and db.resolve(strict=True) == db, "foreign or repeated W10 source")
        nodes.add(home)
        identities.add(document(db/"IDENTITY", 256))
        for field in ("archive", "journal"):
            path = Path(source[field])
            require(path.resolve(strict=True) == path and path.is_dir() and path.is_relative_to(home)
                    and not path.is_relative_to(home/"keys") and not path.is_relative_to(home/"p2-db"),
                    "noncanonical or unrelated predecessor material")
        require(any(Path(source["journal"]).iterdir()), "empty original signing journal")
    require(len(identities) == 4, "four distinct RocksDB identities required")
    return point


def audit_argv(root, launch, *, sources, terms=None, p2=None):
    """First inspect exact proposed terms, then reinspect the pinned native Borsh candidate."""
    require((terms is None) != (p2 is None) and launch["clock"] == {"mode": "wall"}
            and launch["network"] == "devnet-1", "one W10 audit stage required")
    argv = inspection(root, launch["nodeBinary"], launch["sourceCommit"])
    require(argv[4] == launch["manifestSha256"], "different W10 audit profile")
    point = _sources(root, launch, sources)
    if terms is not None:
        spec = _json(root, terms, 32768)
        anchor = spec["bootstrap"]
        work = spec["confirmation_work_le"]
        require(unsigned(spec["version"]) == 2 and spec["genesis"] == launch["genesis"]
                and anchor["block"] == point["block"] and anchor["legacy_schedule"] == point["schedule"]
                and consensus_params_id(anchor["legacy_identity"]) == launch["consensusIdentityId"]
                and (unsigned(anchor["daa_score"]), unsigned(anchor["blue_score"])) == (unsigned(point["daa"]), unsigned(point["blue"]))
                and point["daa"] < unsigned(spec["activation_daa"]) < unsigned(spec["exec_annex"]["activation_daa"])
                and type(work) is list and len(work) == 64 and all(unsigned(b, 8) == b for b in work) and any(work)
                and unsigned(spec["confirmation_depth"]) > 0, "wrong predecessor checkpoint or confirmation work")
        argv += _flags("--initial-p2-terms", terms)
    else:
        require(_session_input(root, p2, 4096).startswith(b"MSKGC203"), "expected a binary P2 EXEC annex")
        argv += _flags("--gc2-isolated-profile", p2)
    return argv + _flags("--gc2-bootstrap-sources", sources)


def candidate_bytes(launch, native, *, checkpoint):
    """Read the native result only. Never synthesize commitments or edit a DB marker."""
    require(native["build"]["sourceCommit"] == launch["sourceCommit"] and native["network"] == "devnet-1"
            and native["genesis"] == launch["genesis"] and native["manifestSha256"] == launch["manifestSha256"]
            and "minimalGc2Activation" not in native and "tb1Generation" not in native, "foreign P2 inspection")
    reports = native["fourDbBootstrapInventory"]
    require(len(reports) == 4 and all(canonical(row) == canonical(reports[0]) for row in reports),
            "different native reports across four DBs")
    row = reports[0]
    require(hash64(row["point"]) == checkpoint["block"] and unsigned(row["daa"]) == checkpoint["daa"]
            and unsigned(row["blue"]) == checkpoint["blue"]
            and re.fullmatch("[0-9a-f]{128}", row["evm"])
            and all(hash64(row[k]) for k in ("palw", "utxo", "effectiveOrder", "certifiedIndex",
                                             "pendingLiabilities", "retainedMaterial")), "different P2 checkpoint")
    proposed = native["initialP2Candidate"]
    wire = bytes.fromhex(proposed["manifestHex"])
    require(proposed["activationAuthorized"] is False and wire.hex() == proposed["manifestHex"]
            and 8 < len(wire) <= 4096 and wire.startswith(b"MSKGC203") and hash64(proposed["profileId"])
            and sha256(wire).hexdigest() == proposed["sha256"], "wrong P2 candidate or digest")
    return wire


def _audited(root, launch, sources, p2, native):
    argv = audit_argv(root, launch, sources=sources, p2=p2)
    point = _sources(root, launch, sources)
    checked = candidate_bytes(launch, native, checkpoint=point)
    proposed, profile = native["initialP2Candidate"], native["isolatedGc2"]
    require(proposed["matchesPinnedBootstrap"] is True
            and proposed["inputProfileId"] == proposed["profileId"] == profile["profileId"]
            and checked == _session_input(root, p2, 4096)
            and profile["bootstrapBlock"] == point["block"] and unsigned(profile["bootstrapDaa"]) == point["daa"]
            and unsigned(profile["bootstrapBlue"]) == point["blue"]
            and point["daa"] < unsigned(profile["activationDaa"]) < unsigned(profile["execAnnex"]["activationDaa"]),
            "P2 has not been re-audited with its exact accepted source inventory")
    return argv


def prefix(root, launch, *, sources, p2, native, port_base, history=None, follow=False):
    """Independent replay below H. One optional W13 receiver waits for the complete fleet."""
    from paid_direct_genesis import RESERVED_VERSION
    require(type(follow) is bool and (not follow or
            (history is not None and native.get('tb1CarriageVersion')==RESERVED_VERSION)),
            'W13 follow needs the original replay')
    argv = _audited(root, launch, sources, p2, native)
    if history is not None:
        index = _json(root,history,8<<20)
        point = _sources(root,launch,sources)
        require(index["genesis"] == launch["genesis"] and index["sink"] == point["block"]
                and index["blocks"] and index["blocks"][-1]["block"] == point["block"],
                "different predecessor replay point")
        argv += _flags("--prefix-history",history)
    topology, specs = fleet(root, argv[0], argv[2:6], port_base, prefix_flags=argv[6:])
    if follow:
        specs[0]['argv'].insert(6,'--prefix-follow')
        topology['node'][0]['argv']=specs[0]['argv'][1:]
    return dict(kind="w10-p2-prefix-v1", topology=topology, specs=specs, clock=dict(mode="wall"),
                prefixEndExclusive=native["isolatedGc2"]["execAnnex"]["activationDaa"],
                launchAuthorized=False, signingAuthorized=False)


def minimal_inspection(root, launch, *, sources, p2, native, parents, policy, generation=None):
    """Build only the inspection after four actual prefix parents and ordered shutdown."""
    argv = _audited(root, launch, sources, p2, native)
    require(len(parents) == 4 and len({r["peer"] for r in parents}) == 4
            and all(r["stopped"] is True and r["genesis"] == launch["genesis"]
                    and r["params"] == native["consensusParamsId"] and r["schedule"] == native["consensusScheduleId"]
                    and canonical(r["anchor"]) == canonical(parents[0]["anchor"]) for r in parents),
            "four matching prefix parents and stop receipts required")
    anchor = parents[0]["anchor"]
    trial = _json(root, policy, 65536)
    base = native["isolatedGc2"]
    minimal = trial["release"]["minimal"]
    require(trial["market"] and trial["release"]["tx"] and hash64(anchor["block"]) and hash64(anchor["palw_state"])
            and unsigned(anchor["blue_score"]) > base["bootstrapBlue"]
            and base["activationDaa"] <= unsigned(anchor["daa_score"]) < base["execAnnex"]["activationDaa"]
            and canonical(minimal["adoption_anchor"]) == canonical(anchor)
            and minimal["base_profile_id"] == base["profileId"] and minimal["genesis"] == launch["genesis"]
            and minimal["prior_params_id"] == native["consensusParamsId"]
            and minimal["prior_schedule_id"] == native["consensusScheduleId"]
            and minimal["prior_identity_id"] == native["consensusIdentityId"]
            and unsigned(minimal["activation_daa"]) == base["execAnnex"]["activationDaa"], "wrong Minimal adoption anchor")
    argv += _flags("--minimal-gc2-activation", policy)
    if generation is not None:
        rules = _json(root, generation, 4096)
        require(not set(rules).intersection(("first_exec_v4_daa", "succession"))
                and rules["genesis"] == launch["genesis"]
                and unsigned(rules["activation_daa"]) > minimal["activation_daa"], "wrong generation scope")
        argv += _flags("--tb1-generation-rules", generation)
    return argv


def paid_profile(root, launch, *, sources, p2, native, parents, policy, generation, installed):
    """Fields for the paid supervisor, never an approval. Insert flags after the four Genesis arguments."""
    argv = minimal_inspection(root, launch, sources=sources, p2=p2, native=native, parents=parents,
                              policy=policy, generation=generation)
    original, wire = profile(root)
    fixed = readback(installed, wire)
    require(argv[2:6] == original and installed["genesis"] == launch["genesis"]
            and installed["build"]["sourceCommit"] == launch["sourceCommit"]
            and installed["build"]["privateIntegrationConfig"] is True
            and installed["consensusIdentityId"] == native["consensusIdentityId"]
            and all(consensus_params_id(installed[key]) and installed[key] != native[key]
                    for key in ("consensusParamsId", "consensusScheduleId"))
            and all(canonical(installed[key]) == canonical(native[key])
                    for key in ("isolatedGc2", "fourDbBootstrapInventory", "premineTxid", "utxoCommitment"))
            and not set(installed).intersection(("commonRoleReleaseV2", "initialP2Candidate", "prospectiveCapacity",
                                                 "falconTrial", "nativePqTrial")), "different paid predecessor or build")
    minimal = installed["minimalGc2Activation"]
    require(minimal["inputSha256"] == policy["sha256"] and minimal["inputPath"] == policy["path"]
            and minimal["genesis"] == launch["genesis"] and minimal["publicDeployment"] is False
            and minimal["baseProfileId"] == native["isolatedGc2"]["profileId"]
            and unsigned(minimal["activationDaa"]) == native["isolatedGc2"]["execAnnex"]["activationDaa"]
            and canonical(minimal["adoptionAnchor"]) == canonical(parents[0]["anchor"])
            and minimal["priorParamsId"] == native["consensusParamsId"]
            and minimal["priorScheduleId"] == native["consensusScheduleId"]
            and minimal["priorIdentityId"] == native["consensusIdentityId"], "different Minimal activation")
    service, metadata = installed["tb1DirectService"], installed["tb1Generation"]
    rules = _json(root, generation, 4096)
    require(set(metadata) == {"rules", "id", "inputSha256"} and metadata["inputSha256"] == generation["sha256"]
            and hash64(metadata["id"]) and canonical(metadata["rules"]) == canonical(rules)
            and consensus_params_id(rules["prior_params"]) == minimal["marketTrial"]["paramsId"]
            and consensus_params_id(rules["prior_schedule"]) == minimal["marketTrial"]["scheduleId"]
            and rules["activation_daa"] < fixed["startUntilDaa"]
            and all(rules[k] is True for k in ("candidate_intent", "receipt_calendar", "bounded_role_controls",
                                               "protected_key_intake", "shared_job_capacity"))
            and rules["restart"] and len(rules["edge_commitments"]) == 3
            and all(hash64(h) for h in rules["edge_commitments"])
            and service["generationDescriptor"] == fixed["generationDescriptor"]
            and hash64(service["assignment"]) and hash64(service["rolePolicy"]), "different direct generation")
    pins = dict(gc2IsolatedProfile=p2, gc2BootstrapSources=sources, minimalGc2Activation=policy, tb1Generation=generation)
    return dict(profile=original, flags=argv[6:], topology=pins,
                launch={**pins, **{k: installed[k] for k in IDENTITY}})


def paid_nodes(root, predecessor, paid, producer):
    """Keep the original eight local listeners. Only P2 stores can progress."""
    original = predecessor["topology"]
    require(unsigned(producer) < 8 and len(original["node"]) == 8
            and original["profile"] == paid["profile"], "different paid inventory")
    nodes = []
    for i, node in enumerate(original["node"], 1):
        home = root/f"node-{i}"
        store = home/"p2-db"
        require(store.resolve(strict=True) == store and store.is_dir()
                and not os.path.samefile(home/"db", store), "expected a separate P2 store")
        args = node["argv"]
        require(args[:5] == ["--paid-devnet-node", *paid["profile"]]
                and [a for a in args if a.split("=",1)[0] == "--appdir"] == [f"--appdir={home/'db'}"]
                and "--palw-produce" not in args, "unexpected predecessor topology")
        flags = [f"--appdir={store}" if a.startswith("--appdir=") else a for a in args[5:]]
        if i == producer+1:
            flags.append("--palw-produce")
        nodes.append(dict(ports=node["ports"].copy(), argv=[*args[:5], *paid["flags"], *flags]))
    return dict(profile=paid["profile"], node=nodes, **paid["topology"])


def _model_inventory(root, installed, service, resident, model_assets, continuation):
    from . import direct_models
    config = resident["gateways"]
    require(type(continuation) is bool, "expected explicit continuation choice")
    if "longRunLimits" not in service["launch"]:
        require(model_assets is None and unsigned(config["version"]) == 1, "unexpected short-session model index")
        return resident
    require(continuation and model_assets is not None and set(config) == {"version", "limits"}
            and unsigned(config["version"]) == 2, "expected the full resident model inventory")
    pin = direct_models.prepare(root, installed, service, model_assets)
    return dict(resident, gateways=dict(config, model=pin))


def seal_paid(root, *, allocation_sha256, installed, service, resident, job, holder, producer_fee=None,
              continuation=False, model_assets=None, clock=None, **audit_inputs):
    """Assemble the unsigned W10 launch from the confirmed predecessor, never a run grant."""
    from paid_direct_profile import direct_profile
    from . import direct_holder, direct_job, direct_resident
    from .direct_allocation import f

    def read(name):
        return json.loads(document(root/name, 8<<20), object_pairs_hook=unique)

    def save(name, value):
        raw = canonical(value)
        path = root/name
        retained(path, raw)
        return dict(path=str(path), sha256=sha256(raw).hexdigest())

    private_directory(root)
    predecessor = read("direct-predecessor-launch.json")
    original = predecessor["launch"]
    allocation = read("direct-allocation.json")
    require(predecessor["kind"] == "w10-predecessor-v1" and allocation["version"] == 1
            and f.pin(allocation) == allocation_sha256 and allocation["launchSha256"] == f.pin(predecessor)
            and allocation["session"] == original["session"]
            and canonical(_json(root, original["topology"], 1<<20)) == canonical(predecessor["topology"]),
            "different W10 allocation, session or topology")
    if "genesisModels" in installed:
        rows = installed["genesisModels"]
        from paid_genesis_models import job_catalog
        require(service["launch"].get("genesisModels", rows) == rows
                and service["pin"].get("genesisModels", rows) == rows
                and service["pin"]["modelDecisions"] == job_catalog(rows, fleet=continuation),
                "different W15 launch catalog or authorization")
        # Supply the native inventory before any fleet, funding or timetable checks.
        service = dict(service, pin=dict(service["pin"], genesisModels=rows),
                       launch=dict(service["launch"], genesisModels=rows))
    else:
        require("genesisModels" not in service["launch"] and "genesisModels" not in service["pin"],
                "legacy launch cannot use W15 scope")
    from paid_direct_genesis import RESERVED_VERSION
    from .direct_preflight import require_supply, unsigned_preparation
    if installed.get("tb1CarriageVersion") == RESERVED_VERSION:
        require(clock is not None, "W13 requires the original funding clock")
        clock.check_scope(service["launch"], f.pin(predecessor), allocation_sha256)
        long_session = "longRunLimits" in service["launch"]
        if not long_session or "paidPair" in allocation:
            from . import direct_allocation as funds
            require("paidPair" in allocation and producer_fee is None and continuation is long_session
                    and (not long_session or installed.get("splitGenesis") is True and model_assets is not None),
                    "expected selected paired outputs and explicit W14 fleet authority for continuation")
            service, resident = funds.bind_pair(allocation, service, resident, job, funds._duty(root), long_session=long_session)
            producer_fee = funds.selected_producer(allocation, read("direct-allocation-confirmed.json"),
                                                   read("direct-predecessor-checkpoint.json"))
        if installed.get("splitGenesis") is True:
            from .direct_activation import check_opening
            from .direct_preflight import Timeline
            calendar = read("direct-initial-calendar.json")
            require(calendar["registrationInOperation"] is True, "different W14 calendar")
            check_opening(Timeline(dict(service,activationDaa=calendar["roleDaa"])), service, calendar)
        unsigned_preparation(installed, service, readback(installed,profile(root)[1]), resident["candidateIndex"])
    else:
        require_supply(installed, service)
    paid = paid_profile(root, original, installed=installed, **audit_inputs)
    minimal = installed["minimalGc2Activation"]
    require(minimal["jobClass"] == hash64(minimal["admittedResourcesPolicyId"])
            and minimal["minimalProfileId"] == hash64(resident["profile"])
            and installed["directRegistration"]["version"] == 2, "missing per-Job resource contract")
    launch = service["launch"].copy()
    require(not set(launch).intersection(("directHolder","directService","topology"))
            and all(canonical(launch[k]) == canonical(v) for k,v in original.items()
                    if k not in ("workers","topology","consensusParamsId","consensusScheduleId"))
            and all(k not in launch or canonical(launch[k]) == canonical(v) for k,v in paid["launch"].items()),
            "paid launch changes the original session or activation")
    index = unsigned(resident["candidateIndex"])
    registrations = service["candidates"][index]["registrations"]
    require(len(registrations) == len(allocation["lanes"]) == 4
            and all(all(canonical(row[k]) == canonical(v) for k,v in lane["registration"].items())
                    for row,lane in zip(registrations,allocation["lanes"],strict=True))
            and canonical(launch.get("longRunLimits",service)["budgetSompi"]) == canonical(allocation["budgetSompi"]),
            "changed registered payment or session ceiling")
    topology = paid_nodes(root,predecessor,paid,launch["sourceProducer"])
    production(root,topology,installed,launch["sourceProducer"],producer_fee,
               minimal["adoptionAnchor"]["block"],allocation,service["models"])
    resident = _model_inventory(root, installed, service, resident, model_assets, continuation)
    if continuation:
        from . import direct_continuation
        resident = dict(resident, continuationSha256=direct_continuation.prepare(root, resident, service, native=installed))
    grant = direct_holder.grant_from_allocation(root,installed,profile=resident["profile"],**holder)
    from . import direct_publication, direct_gateways
    require(launch["sourceProducer"] == 0, "W10 publisher requires the local heartbeat and award producer")
    direct_publication.validate(resident,service,grant)
    direct_holder.stage(root,paid,installed,topology,grant,publishing=True)
    direct_gateways.stage(root,paid,installed,topology,plan=resident,service=service)
    launch.update(paid["launch"], topology=save("direct-paid-topology.json",topology))
    save("after.json",installed)
    service_pin = save("direct-service-plan.json",dict(service,launch=launch))
    require(resident.get("servicePlanSha256",service_pin["sha256"]) == service_pin["sha256"],
            "resident grant already bound to another service")
    terms = dict(resident, servicePlanSha256=service_pin["sha256"])
    terms["materialsSha256"] = direct_job.prepare(root,terms,job)
    resident_pin = save("direct-resident-plan.json",terms)
    manifest = dict(launch,directService=dict(candidateIndex=index, serviceSha256=service_pin["sha256"],
                                               residentSha256=resident_pin["sha256"]))
    direct_profile(manifest,topology).check_native(installed)
    direct_holder.validate(root,manifest,topology,installed)
    direct_job.verify(root,terms,job)
    direct_resident.verify_inputs(root,resident_pin["sha256"],preparing=True)
    entry = save("direct-paid-launch.json",manifest)
    if installed.get("tb1CarriageVersion") == RESERVED_VERSION:
        _handoff(root, clock, manifest, entry["sha256"], f.pin(predecessor), allocation_sha256)
    return entry


def _handoff(root, clock, manifest, digest, predecessor, allocation):
    """Retain the original suite. Only the bound copy can start the paid fleet."""
    from tb1_session import bind_launch, ready_for_launch
    clock.check_scope(manifest, predecessor, allocation)
    source = document(clock.ledger, 8<<20)
    require(sha256(source).hexdigest() == manifest["verification"]["planSha256"]
            and sha256(canonical(manifest)).hexdigest() == digest, "changed preparation plan")
    data = json.loads(source,object_pairs_hook=unique)
    bind_launch(data, manifest, digest, manifest["genesis"])
    path = clock.root.parent/"direct-verification.json"
    raw = canonical(data)
    retained(path, raw)
    ready_for_launch(path, manifest, launch_digest=digest)
    require(raw == document(path,8<<20) and canonical(manifest) == document(root/"direct-paid-launch.json",8<<20),
            "different paid launch or verification plan")
    require(clock.seal_direct(manifest, predecessor, allocation, sha256(raw).hexdigest()) == digest,
            "different sealed launch")


def production(root, topology, native, producer, entry, tip, allocation, models):
    """Attach selected fee evidence and the original identities of eight producers.

    The EXEC annex is a market service. It never supplies an additional
    selected edge in the TB1 preparation or release projections.
    """
    from .direct_allocation import f
    from testnet12_tb1_edge_float import sponsor_public
    original, wire = profile(root)
    check_custody(root)
    require(topology["profile"] == original and len(topology["node"]) == 8
            and unsigned(producer) < 8 and native["manifestSha256"] == original[2]
            and "producerPinnedTip" not in topology and "producerFeeCandidates" not in topology,
            "different W10 producer topology")
    premine = hash64(native["premineTxid"])
    reserved = allocation["otherReservationsSompi"]
    point = f.point(entry["outpoint"])
    amount = unsigned(entry["utxoEntry"]["amount"])
    taken = {f.point(p) for m in models.values() for p in m["inputs"]}
    taken.update((premine,i) for i in range(8))
    paired = "paidPair" in allocation
    if paired:
        from .direct_allocation import _paired_rows
        source = _paired_rows(allocation)["producer"]
        require(producer == 0 and point == (source["transactionId"], 0)
                and amount == source["allocationTargetSompi"] and entry["address"] == source["address"]
                and point not in {f.point(p) for p in allocation["protected"]},
                "different selected producer split")
    else:
        require(point in {f.point(p) for p in allocation["protected"]}
                and 0 < amount <= unsigned(reserved["allocationsIncludingSplit"])-unsigned(reserved["splitFees"]),
                "producer fee missing or outside the original allocation")
    for lane in allocation["lanes"]:
        taken.add(f.point(lane["root"]["outpoint"]))
        if 'secondRoot' in lane:
            taken.add(f.point(lane['secondRoot']['outpoint']))
        for row in lane["rows"]:
            taken.add((row["transactionId"], 1))
            if not paired or row["stage"] != "producer":
                taken.add((row["transactionId"], 0))
    require(point not in taken, "shared producer fee")
    args = []
    for i,node in enumerate(topology["node"]):
        key = root/f"node-{i+1}"/"keys"/f"bond-{i}-owner.seed"
        begin = 13236+5184*i
        owner = wire[begin:begin+2592]
        require(sponsor_public(key) == owner and node["argv"].count("--palw-produce") == int(i == producer)
                and not any(a.split("=",1)[0] in ("--palw-producer-key","--palw-producer-bond","--paid-exec-realtime",
                    "--palw-exec-realtime","--palw-fee-outpoint","--palw-producer-pay-address") for a in node["argv"]),
                "unexpected producer override or Genesis owner")
        flags = ["--paid-exec-realtime",f"--palw-producer-key={key}",f"--palw-producer-bond={premine}:{i}"]
        if i == producer:
            address = local.dev_address(owner)
            require(entry["address"] == address, "producer fee does not pay the selected Genesis owner")
            flags += [f"--palw-producer-pay-address={address}",f"--palw-fee-outpoint={point[0]}:{point[1]}"]
        args.append(flags)
    topology.update(producerPinnedTip=hash64(tip),producerFeeCandidates=[entry])
    for node,flags in zip(topology["node"],args,strict=True):
        node["argv"].extend(flags)

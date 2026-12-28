"""Local short-Court startup and DB reopen check. No market activation or paid Claim.

A new isolated genesis, four or eight fresh stores and one ordinary heartbeat miner.
This checks the common parent and premine only. It does not cross a pruning point.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import socket
import subprocess
import time

import paid_native_pq_trial as native_pq
from paid_archive_file import read_public
from mac_paid_devnet_genesis import RELEASE_PROFILE_SHA256, prepare
from misaka_wrpc_json import WsRpc, WsRpcError
from palw_devnet_spent import pinned_carriage
from palw_fleet_pin import observe, observe_eight_local
from protected_claim_observation import require
from testnet12_role_recovery import node_stack_prefix


def digest(path):
    # System Python on macOS may predate hashlib.file_digest.
    sha = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            sha.update(block)
    return sha.hexdigest()


def save(path, value):
    with path.open("x") as stream:
        json.dump(value, stream, sort_keys=True, indent=2)
        stream.write("\n")


def initial_money(peer, address, txid):
    rows = peer.call("getUtxosByAddresses", {"addresses": [address]})["entries"]
    rows.sort(key=lambda row: row["outpoint"]["index"])
    require([row["outpoint"]["index"] for row in rows] == [*range(8), 40]
            and all(r["outpoint"]["transactionId"] == txid for r in rows), "premine changed")
    require(all(type(r["utxoEntry"]["amount"]) is int and r["utxoEntry"]["amount"] > 0 for r in rows),
            "invalid premine amount")
    wire = json.dumps(rows, sort_keys=True, separators=(",", ":")).encode()
    return dict(entriesSha256=hashlib.sha256(wire).hexdigest(), count=len(rows),
                sompi=sum(r["utxoEntry"]["amount"] for r in rows))


def checkpoint(peers, block, manifest, address):
    def read():
        if len(peers) == 8:
            return observe_eight_local(peers, block)
        return observe(peers, block, include_selected_daa=True, include_parent_daa=True)

    require(block != manifest["genesis"], "no heartbeat observed")
    report = read()
    point = report["checkpoint"]
    require(point["genesis"] == manifest["genesis"] and point["params"] == manifest["consensusParamsId"]
            and point["schedule"] == manifest["consensusScheduleId"], "wrong checkpoint profile")
    require(point["utxoCommitment"] == manifest["utxoCommitment"], "heartbeat changed genesis funds")
    images = [pinned_carriage(c, block) for c in peers]
    funds = [initial_money(c, address, manifest["premineTxid"]) for c in peers]
    require(all(r == images[0] and r["root"] == point["parentStateRoot"] and r["parent"] == point["parent"]
                for r in images) and all(f == funds[0] for f in funds), "peer states differ")
    final = read()
    require(report["checkpoint"] == final["checkpoint"] and report["nodes"] == final["nodes"]
            and all(row["sink"] == block for row in final["nodes"]), "selection changed during read")
    return dict(report, carriage=images[0], money=funds[0])


def check_reopen(before, after):
    require(all(before[field] == after[field] for field in ("checkpoint", "money", "carriage")),
            "committed state changed after database reopen")


def space(home):
    require(shutil.disk_usage(home).free >= 12 * 2**30 + 80 * 2**20, "low disk, stopping private trial")


def falcon_terms(raw):
    # Re-encoding untrusted JSON into the pinned descriptor would silently
    # discard an earlier copy of a duplicate setting.
    def unique(pairs):
        obj = dict(pairs)
        require(len(obj) == len(pairs), "duplicate Falcon setting")
        return obj
    return json.loads(raw, object_pairs_hook=unique)


def falcon_file(home, base, terms):
    expected = {"activation_daa", "register_from", "spend_from", "generation", "suite",
                "slh_verify_gas", "recovery_generation", "recovery_roster"}
    require(set(terms) == expected, "expected exactly the Falcon trial settings and public roster")
    path = home / "paid-falcon.json"
    save(path, dict(version=1, genesis=base["genesis"], prior_params_id=base["consensusParamsId"],
                    prior_schedule_id=base["consensusScheduleId"], **terms))
    return ["--paid-falcon", str(path), digest(path)]


def check_falcon(manifest, point, readings):
    trial = manifest["falconTrial"]
    fields = ("activationDaa", "registerFrom", "spendFrom", "generation", "suite", "recoveryGeneration",
              "recoverySeats", "slhVerifyGas")
    require(all(type(trial.get(k)) is int and 0 <= trial[k] < 2**64 for k in fields), "invalid Falcon integer")
    require(0 < trial["suite"] < 2**32 and trial["slhVerifyGas"] > 0
            and 4 <= trial["recoverySeats"] <= 64 and trial["recoverySeats"] % 3 == 1,
            "invalid Falcon suite, verification gas or roster")
    require(type(point["parentDaa"]) is int and 0 <= point["parentDaa"] < trial["activationDaa"]
            <= trial["registerFrom"] < trial["spendFrom"] < 2**64 - 1
            and trial["publicDeployment"] is False, "not a pre-activation trial")
    require(len(readings) == 4 and all(row == readings[0] for row in readings), "wallet status differs")
    for row in readings:
        # Python equality alone would admit True as generation 1 and 0.0
        # as the selected parent DAA. Check every peer before comparing.
        for k in fields:
            require(type(row.get(k)) is int and row[k] == trial[k], "Falcon profile mismatch "+k)
        for key, expected in (("genesis", "genesis"), ("paramsId", "params"), ("scheduleId", "schedule"),
                              ("committedBy", "block"), ("selectedParent", "parent"), ("parentDaa", "parentDaa"),
                              ("root", "parentStateRoot"), ("committedRoot", "palwCommitment")):
            require(type(row.get(key)) is type(point[expected]) and row[key] == point[expected],
                    "wrong Falcon header or identity "+key)
        require(row["phase"] == "before-pq", "wrong Falcon phase")


def restore_inputs(source, home, stores, *, native=False, prior=None):
    """Use only small cold copies of this drill's isolated stores. No key copy or argv replay."""
    def read(path):
        return json.loads(read_public(source, path.relative_to(source), 1 << 20))

    old = read(source/"inspection.json")["manifest"]
    label = "nativePqTrial" if native else "falconTrial"
    require(old["network"] == "devnet-1" and old["build"]["privateIntegrationConfig"] is True
            and old[label]["publicDeployment"] is False, "not a private trial")
    before = prior["checkpoint"] if prior else read(source/"reopened-checkpoint.json")
    point = before["checkpoint"]
    require(point["genesis"] == old["genesis"], "wrong checkpoint genesis")
    if prior:
        require(native and point["daa"]+1 == old[label]["activationDaa"], "wrong resumption boundary")
    elif native:
        require(point["parentDaa"] >= old[label]["activationDaa"], "expected active native checkpoint")
    else:
        require(point["blue"] == 1 and point["daa"] < old[label]["activationDaa"], "expected first checkpoint")
    genesis = read_public(source, "paid-genesis-short-court.borsh", 1 << 20)
    require(hashlib.sha256(genesis).hexdigest() == old["manifestSha256"], "prior genesis digest differs")
    with (home/"paid-genesis-short-court.borsh").open("xb") as stream:
        stream.write(genesis)
    miner = "--palw-heartbeat-miner-address="
    addresses = {arg[len(miner):] for path in (source/"node-1").glob("[0-9]*.json")
                 for arg in read(path) if isinstance(arg, str) and arg.startswith(miner)}
    require(len(addresses) == 1, "missing original public premine address")
    copy_stopped_stores(source, home, stores, old)
    return old, before, addresses.pop()


def copy_stopped_stores(source, home, stores, old):
    def read(path):
        return json.loads(read_public(source, path.relative_to(source), 1 << 20))

    for store in stores:
        origin = source/store.name/"db"
        require(origin.resolve(strict=True) == origin, "unexpected database path")
        marker = read(origin/"rfc12-private-probe-v1.json")
        require(marker["genesis"] == old["genesis"] and marker["consensusParamsId"] == old["consensusParamsId"],
                "prior DB owner mismatch")
        def inventory(root):
            files = {}
            size = 0
            for f in root.rglob("*"):
                require(not f.is_symlink() and (f.is_file() or f.is_dir()), "unexpected entry in cold store")
                if f.is_file():
                    size += f.stat().st_size
                    require(size <= 32*2**20, "only short-history DBs may be copied")
                    files[str(f.relative_to(root))] = digest(f)
            return files
        def stopped():
            result = subprocess.run(["lsof", "-t", "+D", origin], capture_output=True, timeout=30)
            require(result.returncode == 1 and not result.stdout and not result.stderr, "prior store may be active")
        stopped()
        space(home)
        files = inventory(origin)
        copy = shutil.copytree(origin, store/"db", symlinks=True)
        stopped()
        require(files == inventory(copy) == inventory(origin), "store changed during cold copy")


def check_before_pq(conn, tip):
    errors = []
    for key, reason in (("bad", "expected selected hash and owner"),
                        (tip+":"+"11"*64, "missing active PQ point")):
        try:
            conn.call("getPalwFenceSchedule", dict(view="paid-pq-account-v1", key=key))
        except WsRpcError as e:
            require(reason in str(e), "wrong account read failure "+str(e)[:300])
            errors.append(reason)
        else:
            raise ValueError("unexpected account observation before activation")
    return errors


def node_argv(node, profile, store, ports, index, all_archival, miner=None):
    names = ("listen", "rpclisten-json", "rpclisten-borsh", "rpclisten", "evm-rpc-listen")
    argv = [str(node), "--paid-devnet-node", *profile, "--devnet", "--nodnsseed", "--disable-upnp",
            "--nologfiles", "--outpeers=0", "--async-threads=2", "--ram-scale=0.25", "--utxoindex",
            f"--appdir={store}/db", *(f"--{n}=127.0.0.1:{p}" for n, p in zip(names, ports))]
    if all_archival or index % 2 == 0:
        argv.append("--archival")
    if index:
        argv.append("--unsaferpc")  # loopback peer setup and pinned startup relay only
    if miner is not None:
        require(index == 0, "unexpected heartbeat producer")
        argv.append("--palw-heartbeat-miner-address=" + miner)
    return argv


def archival_observation(peer, genesis):
    return storage_observation(peer, genesis, True)


def storage_observation(peer, genesis, archival):
    reply = peer.call("getPalwFenceSchedule", {"view": "pruned-storage", "key": ""})
    require(reply.get("available") is True and reply.get("found") is True, "missing native storage view")
    return require_storage(json.loads(reply["viewJson"]), genesis, archival)


def require_archival(doc, genesis):
    return require_storage(doc, genesis, True)


def require_storage(doc, genesis, archival):
    require(type(doc) is dict and type(doc.get("version")) is int and doc["version"] == 1
            and doc.get("kind") == "palwPrunedStorage" and type(archival) is bool and doc.get("isArchival") is archival
            and doc.get("utxoIndex") is True and doc.get("pruningPoint") == genesis,
            "unexpected storage mode, index, or genesis pruning point")
    return doc


def archival_stores(stores):
    """Match the four distinct RocksDB identities required by GC2 bootstrap."""
    require(len(stores) == 4, "expected four independent stores")
    return independent_stores(stores)


def independent_stores(stores):
    require(len(stores) in (4, 8), "invalid number of independent stores")
    seen = set()
    result = []
    for store in stores:
        require(not store.is_symlink(), "noncanonical node directory")
        base = store.resolve(strict=True)
        directory = base / "db/misaka-devnet-1/datadir/consensus"
        files = list(directory.glob("consensus-*/IDENTITY"))
        require(len(files) == 1 and files[0].is_file() and files[0].resolve(strict=True) == files[0],
                "expected one canonical native consensus database")
        identity = read_public(store, files[0].relative_to(base), 256)
        require(0 < len(identity) <= 256 and identity not in seen, "missing or duplicate RocksDB identity")
        seen.add(identity)
        result.append(dict(consensusDb=str(files[0].parent), identitySha256=hashlib.sha256(identity).hexdigest()))
    return result


def new_output(directory):
    # The private clock reader requires canonical names. Resolve only the
    # existing parent, then create the final component exclusively in main.
    require(directory.name not in ("", ".", ".."), "expected new output directory")
    home = directory.parent.resolve(strict=True) / directory.name
    require(not os.path.lexists(home), "expected unused output directory")
    return home


def fresh_eight_plan(path, commit):
    from devnet_verification import audit
    report = audit(path, ready=True)
    data = json.loads(path.read_bytes())
    require(len(report["groups"]["NOT_RUN"]) == 46 and commit in re.findall(r"(?<![0-9a-f])[0-9a-f]{40}(?![0-9a-f])", data["profile"]),
            "fresh eight-node plan must include this source and all 46 unstarted cases")
    return dict(session=report["session"], source=commit, planSha256=digest(path), nodes=8)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, required=True, help="new directory outside checkout")
    parser.add_argument("--node", type=Path, required=True, help="misaka-rfc12-private-node")
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    trial = parser.add_mutually_exclusive_group()
    trial.add_argument("--native-pq-daa", type=int, help="fresh native-only trial with four local recovery seats")
    trial.add_argument("--falcon-terms", nargs=2, metavar=("FILE", "SHA256"),
                        help="opt in to fresh paid Falcon profile and four authenticated wallet status reads")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--eight-plan", type=Path, help="fresh mixed-storage checkpoint with eight isolated nodes and a new 46-case plan")
    mode.add_argument("--reopen-falcon", type=Path, help="stopped first-block Falcon drill directory; copy DBs, never mine")
    mode.add_argument("--resume-native-pq", type=Path, help="continue a verified pre-activation timeout on cold copies")
    mode.add_argument("--reopen-native-pq", type=Path, help="stopped native crossing; read four archival copies without mining")
    mode.add_argument("--account-ibd", type=Path, help="one rotated account hub, three new stores, no mining")
    mode.add_argument("--account-undo", type=Path, nargs=4, metavar=("PAID", "BASE", "PREFIX", "EMPTY"),
                      help="follow an empty archival tip from three shallow rotated copies without mining or signing")
    mode.add_argument("--account-prefix", type=Path, nargs=2, metavar=("PAID", "BASE"),
                      help="replay archived blocks through rotation acceptance on three isolated copies")
    mode.add_argument("--account-reorg", type=Path, nargs=3, metavar=("PAID", "BASE", "EMPTY"),
                      help="one enrolled hub and three short empty-branch peers without mining or signing")
    mode.add_argument("--all-archival", action="store_true",
                      help="fresh stores only; verify all four archival nodes on startup and after reopening each DB")
    parser.add_argument("--extend-native-empty", action="store_true",
                        help="extend an activated cold copy by ten coinbase-only blocks before stopping")
    parser.add_argument("--account-custody", type=Path, help="isolated original custody for a paid native registration and rotation")
    parser.add_argument("--cross-native-pq", action="store_true",
                        help="fresh four-store private clock drill through the native activation and next child")
    parser.add_argument("--port-base", type=int, default=41250)
    parser.add_argument("--timeout", type=int, default=900, help="seconds per startup or convergence wait")
    args = parser.parse_args()
    if args.eight_plan and (args.falcon_terms or args.native_pq_daa is not None):
        parser.error("eight-node checkpoint requires fresh plain short-Court terms")
    count = 8 if args.eight_plan else 4
    if args.extend_native_empty and (not args.reopen_native_pq or args.account_custody):
        parser.error("empty extension requires an activated restore without custody")
    if args.account_custody and not args.reopen_native_pq:
        parser.error("account payment requires a stopped native crossing")
    if (args.reopen_native_pq or args.resume_native_pq or args.account_ibd or args.account_prefix or args.account_reorg or args.account_undo) and (args.falcon_terms or args.native_pq_daa is not None or args.cross_native_pq):
        parser.error("native restore requires only the previous trial")
    if args.cross_native_pq and (not args.all_archival or args.native_pq_daa is None or not 40 < args.native_pq_daa <= 128):
        parser.error("crossing requires --all-archival and --native-pq-daa in 41..128")
    if args.native_pq_daa is not None and (args.reopen_falcon or not 0 < args.native_pq_daa < 2**64-1):
        parser.error("native PQ requires a fresh genesis and finite positive DAA")
    require(re.fullmatch("[0-9a-f]{40}", args.commit) and 1024 <= args.port_base <= 65535 - (count - 1) * 10 - 4
            and 1 <= args.timeout <= 3600, "invalid build, timeout or ports")
    repo = Path(__file__).resolve().parents[2]
    economics = repo / "misaka/apps/dnsseeder/tests/t12-24618.json"
    require(digest(economics) == RELEASE_PROFILE_SHA256, "wrong economics")
    cli, node = args.cli.resolve(strict=True), args.node.resolve(strict=True)
    plan = fresh_eight_plan(args.eight_plan, args.commit) if args.eight_plan else None
    home = new_output(args.directory)
    require(not home.resolve().is_relative_to(repo), "use an isolated directory outside checkout")
    space(home.parent)
    ports = [[args.port_base + 10*i + j for j in range(5)] for i in range(count)]
    with ExitStack() as stack:
        for group in ports:
            for port in group:
                stack.enter_context(socket.socket()).bind(("127.0.0.1", port))
    os.umask(0o077)
    prefix = node_stack_prefix()
    home.mkdir(mode=0o700)
    if plan:
        save(home / "session.json", plan)
    env = dict(HOME=str(home), PATH=os.defpath, RUST_MIN_STACK="67108864", RAYON_NUM_THREADS="2", RUST_BACKTRACE="1")
    require(args.commit in subprocess.check_output([cli, "--version"], cwd=home, env=env,
                                                   text=True, timeout=30).split(), "wrong CLI build")
    stores = [home / f"node-{i+1}" for i in range(count)]
    for store in stores:
        (store / "keys").mkdir(parents=True)
    prior = None
    restore = args.reopen_falcon or args.reopen_native_pq or args.resume_native_pq or args.account_ibd or args.account_prefix or args.account_reorg or args.account_undo
    ibd = None
    if args.account_ibd or args.account_prefix or args.account_reorg or args.account_undo:
        if args.account_undo:
            from paid_native_pq_undo import AccountUndo
            sources = [p.resolve(strict=True) for p in args.account_undo]
            require(all(not home.is_relative_to(p) for p in sources), "keep undo stores separate")
            ibd = AccountUndo(*sources, home, stores, cli, node)
            args.all_archival = True
        elif args.account_prefix:
            from paid_native_pq_prefix import AccountPrefix
            sources = [p.resolve(strict=True) for p in args.account_prefix]
            require(all(not home.is_relative_to(p) for p in sources), "keep replay stores separate")
            ibd = AccountPrefix(*sources, home, stores, cli, node)
            args.all_archival = True
        elif args.account_reorg:
            from paid_native_pq_account_reorg import AccountReorg
            sources = [p.resolve(strict=True) for p in args.account_reorg]
            require(all(not home.is_relative_to(p) for p in sources), "keep fork stores separate")
            ibd = AccountReorg(*sources, home, stores, cli, node)
            args.all_archival = True
        else:
            from paid_native_pq_account_ibd import AccountIbd
            ibd = AccountIbd(args.account_ibd.resolve(strict=True), home, stores, cli, node)
        original, fixed_clock, address = ibd.original, ibd.clock, ibd.address
        args.native_pq_daa = original["nativePqTrial"]["activationDaa"]
        pin = original["manifestSha256"]
    elif restore:
        require(args.falcon_terms or args.reopen_native_pq or args.resume_native_pq, "reopen requires the same public Falcon terms")
        source_home = restore.resolve(strict=True)
        require(not home.resolve().is_relative_to(source_home), "use a separate output directory")
        if args.reopen_native_pq:
            from paid_native_pq_crossing import observe_reopen
            from paid_native_pq_restore import prepare_restore, inspect_wallets
            args.all_archival = True
            args.native_pq_daa, fixed_clock = prepare_restore(source_home, home)
        if args.resume_native_pq:
            from paid_native_pq_restore import prepare_interruption
            prior = prepare_interruption(source_home, home, digest(cli), digest(node))
            args.all_archival = args.cross_native_pq = True
            args.native_pq_daa = prior["activationDaa"]
        original, retained, address = restore_inputs(source_home, home, stores, native=not args.reopen_falcon, prior=prior)
        pin = original["manifestSha256"]
    else:
        (home / "genesis-salt").write_text(secrets.token_hex(32))
        pin = prepare(home, smollm2=True, short_court=True, fresh_tb1=True)
    profile = ["devnet-1", str(home / "paid-genesis-short-court.borsh"), pin, str(economics)]
    manifest = json.loads(subprocess.check_output([node, "--print-paid-devnet-genesis", *profile],
                                                  cwd=home, env=env, timeout=args.timeout))
    require(manifest["network"] == "devnet-1" and manifest["manifestSha256"] == pin
            and manifest["build"]["privateIntegrationConfig"] is True
            and manifest["build"]["sourceCommit"] == args.commit, "wrong node build or genesis")
    if args.falcon_terms:
        source, expected = args.falcon_terms
        with Path(source).open("rb") as stream:
            raw = stream.read(16385)
        require(len(raw) <= 16384 and hashlib.sha256(raw).hexdigest() == expected, "wrong Falcon terms pin")
        base = manifest
        profile.extend(falcon_file(home, base, falcon_terms(raw)))
        manifest = json.loads(subprocess.check_output([node, "--print-paid-devnet-genesis", *profile],
                                                      cwd=home, env=env, timeout=args.timeout))
        trial = manifest["falconTrial"]
        require(trial["inputSha256"] == profile[-1] and trial["genesis"] == base["genesis"]
                and trial["priorParamsId"] == base["consensusParamsId"]
                and trial["priorScheduleId"] == base["consensusScheduleId"]
                and all(base[k] == manifest[k] for k in ("network","genesis","manifestSha256","utxoCommitment","build"))
                and all(base[k] != manifest[k] for k in ("consensusParamsId", "consensusScheduleId")),
                "Falcon trial changed genesis or missed a consensus binding")
    if args.native_pq_daa is not None:
        base = manifest
        path = home / "paid-native-pq.json"
        if not restore:
            save(path, native_pq.trial_input(base, args.native_pq_daa, stores))
        profile.extend(["--paid-native-pq", str(path), digest(path)])
        manifest = json.loads(subprocess.check_output([node, "--print-paid-devnet-genesis", *profile],
                                                      cwd=home, env=env, timeout=args.timeout))
        native_pq.verify_summary(base, manifest, args.native_pq_daa, profile[-1])
        save(home / "base-manifest.json", base)
    save(home / "inspection.json", dict(manifest=manifest, node=digest(node), cli=digest(cli), nodeStackPrefix=prefix))
    if restore:
        label = "falconTrial" if args.reopen_falcon else "nativePqTrial"
        require(all(original[k] == manifest[k] for k in ("genesis", "manifestSha256", "consensusParamsId",
                    "consensusScheduleId", label, "premineTxid", "utxoCommitment")), "incompatible prior trial")
    else:
        key = stores[0] / "keys/treasury.seed"
        address = json.loads(subprocess.check_output(
            [cli, "--network", "devnet-1", "--output", "json", "key", "address", "--key-stdin"],
            input=key.read_bytes().hex()+"\n", cwd=home, env=env, text=True, timeout=30))["address"]
    require(address.startswith("misakadev:"), "wrong receiver network")
    crossing = account = None
    if args.account_custody:
        from paid_native_pq_account import AccountRun
        account = AccountRun(home, manifest, args.timeout, space, args.account_custody, cli, env, profile, address)
    if args.extend_native_empty:
        from paid_native_pq_history import extension_anchor
        prior = extension_anchor(source_home, json.loads(read_public(home, "source-readback.json", 1 << 20)))
        check_reopen(prior["checkpoint"], retained)
    if args.cross_native_pq or args.extend_native_empty:
        from paid_native_pq_crossing import Crossing, observe_reopen
        crossing = Crossing(home, manifest, args.timeout, space, prior=prior)
    active, requested = {}, set()

    def start(i, mine=False):
        space(home)
        require(i not in active and (i == 0 or not mine), "unexpected node or miner")
        requested.discard(i)
        argv = node_argv(node, profile, stores[i], ports[i], i, args.all_archival, address if mine else None)
        log = stores[i] / f"{time.time_ns()}.log"
        save(log.with_suffix(".json"), argv)
        driver = crossing or account
        node_env = dict(env, **driver.environment(i, log, mine)) if driver else env
        if ibd or (args.reopen_native_pq and not driver):
            require(not mine, "native restore cannot mine")
            node_env = dict(env, **fixed_clock)
            if args.account_prefix and i:
                node_env["MISAKA_PAID_DEVNET_CLOCK"] = str(ibd.receiver_clock)
        with log.open("x") as stream:
            active[i] = subprocess.Popen([*prefix, *argv], cwd=stores[i], env=node_env, start_new_session=True,
                                         stdout=stream, stderr=subprocess.STDOUT)

    def stop(indices):
        owned = [active[i] for i in indices]
        for proc in owned:
            if proc.poll() is None:
                proc.send_signal(signal.SIGINT)
        for i, proc in zip(indices, owned):
            try:
                proc.wait(90)
            except subprocess.TimeoutExpired:
                proc.terminate()
                proc.wait(60)
            del active[i]
        require(all(proc.returncode == 0 for proc in owned), "private node did not stop cleanly")

    def connect(i):
        return WsRpc("127.0.0.1", ports[i][1], timeout=10)

    def status(i, *, link=True):
        with closing(connect(i)) as peer:
            info, state = peer.call("getInfo"), peer.call("getPalwNodeStatus")
            require(state["genesisHash"] == manifest["genesis"] and info["isUtxoIndexed"]
                    and all(state[k] == manifest[k] for k in ("consensusParamsId", "consensusScheduleId")),
                    "wrong node identity or index")
            if link and i and i not in requested:
                peer.call("addPeer", dict(peerAddress=dict(ip="127.0.0.1", port=ports[0][0]), isPermanent=True))
                requested.add(i)
            connected = [p["id"] for p in peer.call("getConnectedPeerInfo")["peerInfo"]]
            row = dict(peer=info["p2pId"], links=connected, synced=info["isSynced"],
                       sink=peer.call("getBlockDagInfo")["sink"])
            if plan and row["synced"]:
                row["storage"] = storage_observation(peer, manifest["genesis"], i % 2 == 0)
            elif args.all_archival and row["synced"]:
                row["storage"] = archival_observation(peer, manifest["genesis"])
            return row

    def converge(name, *, genesis=False, cold=False):
        until = time.monotonic()+args.timeout
        with ThreadPoolExecutor(4) as pool:
            while time.monotonic() < until:
                space(home)
                require(all(p.poll() is None for p in active.values()), "node exited during checkpoint")
                try:
                    # Do not schedule permanent connections while the hub is still loading its DB.
                    rows = [status(0), *pool.map(status, range(1, count))]
                except (ConnectionError, TimeoutError):
                    time.sleep(1)
                    continue
                ids = [r["peer"] for r in rows]
                sink = rows[0]["sink"]
                if (len(set(ids)) == count and set(rows[0]["links"]) == set(ids[1:])
                        and all(r["links"] == [ids[0]] for r in rows[1:])
                        and (sink == manifest["genesis"]) == genesis
                        and all((genesis or cold or r["synced"]) and r["sink"] == sink for r in rows)):
                    save(home / f"{name}.json", rows)
                    return sink, rows
                time.sleep(.5)
        raise TimeoutError(name)

    def sample(name):
        block, observed = converge(name)
        with ExitStack() as stack:
            rows = checkpoint([stack.enter_context(closing(connect(i))) for i in range(count)], block, manifest, address)
        if args.all_archival or plan:
            require(len(rows["nodes"]) == len(observed) == count, "incomplete storage observations")
            for pos, (entry, status_row) in enumerate(zip(rows["nodes"], observed), 1):
                require(entry["peer"] == status_row["peer"], "peer changed after storage observation")
                entry.update(node=pos, storage=status_row["storage"])
        if args.falcon_terms:
            def inspect(i):
                command = [cli, "--network", "devnet-1", "--output", "json", "--rpc", f"127.0.0.1:{ports[i][2]}",
                           "--paid-devnet-profile", *profile[1:], "wallet", "falcon", "status"]
                return json.loads(subprocess.check_output(command, cwd=home, env=env, timeout=args.timeout))
            with ThreadPoolExecutor(4) as pool:
                readings = list(pool.map(inspect, range(4)))
            check_falcon(manifest, rows["checkpoint"], readings)
            save(home / f"{name}-wallets.json", readings)
        if crossing:
            if name == "restored":
                observe_reopen(connect, rows, args.native_pq_daa, prior["terminal"])
            elif not name.startswith("boundary-"):
                observe_reopen(connect, rows, args.native_pq_daa, terminal)
        elif args.reopen_native_pq:
            first = retained["nodes"][0]
            observe_reopen(connect, rows, args.native_pq_daa, dict(sink=first["sink"], daa=first["selectedDaa"],
                                                                  virtual=first["virtualDaa"]))
        elif args.native_pq_daa is not None:
            native_pq.verify_pre_activation(rows, args.native_pq_daa)
        save(home / f"{name}-checkpoint.json", rows)
        return rows

    def interrupted(*_):
        raise InterruptedError("stopping isolated trial")

    signal.signal(signal.SIGTERM, interrupted)
    try:
        for i in range(count):
            start(i, mine=(not restore or prior is not None or account is not None) and i == 0)
        if args.account_prefix:
            ibd.replay(connect, status, active, ports, args.timeout)
            stop(list(active))
            print(json.dumps(ibd.finish()))
            return
        if ibd:
            for phase in ("synced", "restarted"):
                if phase == "restarted":
                    for i in range(4):
                        start(i)
                isolated = ibd.before_links(phase, status, active, args.timeout)
                if args.account_undo and phase == "synced":
                    ibd.observe(connect, "before", isolated)
                if args.account_reorg:
                    ibd.observe_fork(connect, "disconnected" if phase == "restarted" else "before")
                if phase == "restarted":
                    ibd.confirm("disconnected", ibd.sink, isolated, connect, manifest, profile, env, ports)
                block, rows = converge(phase)
                ibd.confirm(phase, block, rows, connect, manifest, profile, env, ports)
                if args.account_reorg:
                    ibd.observe_fork(connect, phase)
                stop(list(active))
                ibd.shutdown(phase)
            print(json.dumps(ibd.report()))
            return
        if account:
            before = sample("restored")
            check_reopen(retained, before)
            account.exercise(before["nodes"], active, connect, ports, prefix)
            for phase, group in (("no-miner", [0]), ("reopened", [1, 2, 3])):
                stop(group)
                for i in group:
                    start(i)
                block, _ = converge(phase)
                require(block == account.result["point"]["sink"], "selected payment tip changed")
                account.confirm(connect, phase)
            stop(list(active))
            databases = archival_stores(stores)
            require([r["identitySha256"] for r in databases] == [r["identitySha256"] for r in account.source["stores"]],
                    "account branch changed database identities")
            save(home/"archival-stores.json", databases)
            print(json.dumps(account.result))
            return
        if args.reopen_native_pq and not crossing:
            before = sample("restored")
            check_reopen(retained, before)
            inspect_wallets(cli, home, env, ports, profile, args.timeout, manifest, before)
            after = sample("observed")
            check_reopen(before, after)
            require(before["nodes"] == after["nodes"], "changed selection during native wallet read")
            stop(list(active))
            saved = json.loads(read_public(home, "source-readback.json", 1 << 20))
            databases = archival_stores(stores)
            require([r["identitySha256"] for r in databases] == [r["identitySha256"] for r in saved["stores"]],
                    "different archival DB identities")
            print(json.dumps(dict(scope="native status on four cold copies, no signing or mining",
                                  source=original["build"]["sourceCommit"], candidate=args.commit,
                                  checkpoint=before["checkpoint"], money=before["money"], carriage=before["carriage"],
                                  databases=databases)))
            return
        if args.reopen_falcon:
            result = sample("restored")
            check_reopen(retained, result)
            refusals = []
            for i in range(4):
                with closing(connect(i)) as peer:
                    refusals.append(check_before_pq(peer, result["checkpoint"]["block"]))
            print(json.dumps(dict(scope="pre-PQ database upgrade, no keys, no mining", refusals=refusals,
                                  source=original["build"]["sourceCommit"], candidate=args.commit,
                                  checkpoint=result["checkpoint"], money=result["money"], carriage=result["carriage"])))
            return
        if crossing:
            if args.extend_native_empty:
                restored = sample("restored")
                check_reopen(retained, restored)
                connected = restored["nodes"]
            elif prior:
                from paid_native_pq_restore import resume_probe
                _, connected = converge("resumed", cold=True)
                with ExitStack() as stack:
                    resumed = resume_probe([stack.enter_context(closing(connect(i))) for i in range(count)],
                                           manifest, address, prior)
                require([r["peer"] for r in connected] == [r["peer"] for r in resumed["nodes"]], "cold peers changed")
                save(home/"resumed-checkpoint.json", resumed)
            else:
                _, connected = converge("genesis", genesis=True)
            terminal, boundary = crossing.run(connected, active, connect, sample, ports, prefix)
        converge("heartbeat")
        stop([0])
        start(0)
        before = sample("stopped-mining")
        if plan:
            original_stores = independent_stores(stores)
            save(home / "initial-stores.json", original_stores)
        followers = list(range(1, count)) if args.all_archival or plan else [2, 3]
        stop(followers)
        for i in followers:
            start(i)
        after = sample("reopened")
        check_reopen(before, after)
        if crossing:
            check_reopen(boundary, after)
    finally:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        stop(list(active))
    report = dict(scope="short history, no paid claim, no market, no pruning point crossed",
                  checkpoint=before["checkpoint"], money=before["money"], carriage=before["carriage"])
    if plan:
        require(plan == fresh_eight_plan(args.eight_plan, args.commit), "plan changed during observation")
        reopened = independent_stores(stores)
        require(original_stores == reopened, "database identity changed across restart")
        report["isolatedStartup"] = plan
        report["mixedStorage"] = [dict(node=row["node"], peer=row["peer"], storage=row["storage"], **database)
                                  for row, database in zip(after["nodes"], reopened, strict=True)]
        save(home / "mixed-stores.json", report["mixedStorage"])
    if args.extend_native_empty:
        report["isolatedEmptyExtension"] = dict(parent=prior["terminal"]["sink"], tip=terminal["sink"])
    elif crossing:
        report["isolatedNativeCrossing"] = manifest["nativePqTrial"]
    elif args.native_pq_daa is not None:
        report["nativePqPreActivation"] = manifest["nativePqTrial"]
    if args.all_archival:
        report["reopenedStorage"] = [dict(node=row["node"], peer=row["peer"], storage=row["storage"], **database)
                                     for row, database in zip(after["nodes"], archival_stores(stores))]
        save(home / "archival-stores.json", report["reopenedStorage"])
    print(json.dumps(report))


if __name__ == "__main__":
    main()

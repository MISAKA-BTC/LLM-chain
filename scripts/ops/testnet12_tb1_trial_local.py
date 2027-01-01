"""Fresh 316 DAA paid devnet-1. Set PYTHONPATH=scripts/ops:scripts/drills.

prepare creates new private genesis custody and checks two native inspections.
run owns four foreground nodes until STOP, timeout or interruption. observe
checks an already synced fleet without moving its clock. Only run --heartbeat
enables a local miner with an isolated clock and per-parent permit. The launcher
never issues permits, moves the clock, signs or contacts public peers.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from hashlib import blake2b, file_digest, sha256, sha3_512
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import socket
import subprocess
import time

import mac_paid_devnet_genesis as genesis
from misaka_wrpc_json import WsRpc
from testnet12_role_recovery import node_stack_prefix
import testnet12_tb1_isolated_holders as holders
import testnet12_tb1_isolated_rules as isolated
from testnet12_tb1_continuous_setup import decode, read
from testnet12_mad2_payments import canonical, private_directory, retained

require = holders.require
NODE = 'misaka-rfc12-private-node'
ECONOMICS = Path(__file__).resolve().parents[2] / 'misaka/apps/dnsseeder/tests/t12-24618.json'
LISTENERS = ('listen', 'rpclisten-borsh', 'rpclisten-json', 'rpclisten', 'evm-rpc-listen')
HOST = '127.0.0.1'


def space(root):
    free = shutil.disk_usage(root).free
    if free < 12*(1 << 30):
        error = ValueError('below 12 GiB stop threshold')
        error.free_bytes = free
        raise error


def binaries(build):
    pin = decode(read(build/'build.json'))['pin']
    require(re.fullmatch('[0-9a-f]{40}', pin) and read(build/'build.exit').strip() == b'0', 'unverified build')
    outputs = decode(read(build/'output.json'))
    for name in (NODE, 'misaka'):
        entry = outputs[name]
        path = build/'bin'/name
        require(entry['embedded'] is True and path.resolve(strict=True) == path and path.is_file()
                and path.stat().st_size == entry['size'] and os.access(path, os.X_OK), 'unexpected build output')
        with path.open('rb') as stream:
            require(file_digest(stream, 'sha256').hexdigest() == entry['sha256'], 'binary digest mismatch')
    return dict(directory=str(build), commit=pin, outputs={k: outputs[k] for k in (NODE, 'misaka')})


def dev_address(key):
    # Version 2 (PubKeyHashMlDsa87), 65 bytes with the address payload.
    require(len(key) == holders.KEY_WIDTH and any(key), 'missing genesis address key')
    payload = blake2b(key, key=b'kaspa-pq-v2/address/mldsa87').digest()
    data = int.from_bytes(b'\x02'+payload, 'big')
    words = [(data >> s) & 31 for s in range(515, -1, -5)]
    checksum = 1
    for word in [ord(c) & 31 for c in 'misakadev'] + [0] + words + [0]*8:
        top = checksum >> 35
        checksum = ((checksum & 0x07ffffffff) << 5) ^ word
        for i, mask in enumerate((0x98f2bc8e61, 0x79b76d99e2, 0xf33e5fb3c4, 0xae2eabe2a8, 0x1e4f43e470)):
            if top & (1 << i):
                checksum ^= mask
    words.extend(((checksum ^ 1) >> s) & 31 for s in range(35, -1, -5))
    return 'misakadev:' + ''.join('qpzry9x8gf2tvdw0s3jn54khce6mua7l'[w] for w in words)


def topology(root, base):
    require(type(base) is int and 1024 <= base <= 65535-47, 'invalid isolated port range')
    ports = [[base+10*i+j for j in range(len(LISTENERS))] for i in range(4)]
    candidates = [dict(bond=i, port=base+40+i, root=str(root/f'holder-{i}'), node=i % 4) for i in range(8)]
    return dict(portBase=base, ports=ports, candidates=candidates)


def free_ports(layout):
    with ExitStack() as stack:
        for port in [p for row in layout['ports'] for p in row] + [r['port'] for r in layout['candidates']]:
            stack.enter_context(socket.socket()).bind((HOST, port))


def environment(home):
    return dict(HOME=str(home), PATH=os.defpath, RUST_MIN_STACK='67108864', RAYON_NUM_THREADS='2', RUST_BACKTRACE='1')


def description(root, build, base, manifest, installed):
    offsets = [holders.BOND_START+2*i*holders.KEY_WIDTH for i in range(8)] + [holders.BOND_START-holders.KEY_WIDTH]
    addresses = [dev_address(manifest[o:o+holders.KEY_WIDTH]) for o in offsets]
    require(len(set(addresses)) == 9, 'repeated owner or treasury')
    generation = installed['tb1Generation']
    return dict(**topology(root, base), build=build, addresses=addresses, heartbeatAddress=addresses[-1],
                profile=['devnet-1', str(root/'paid-genesis-v2.borsh'), sha256(manifest).hexdigest(), str(root/'economics.json')],
                extra=['--tb1-generation-rules', str(root/'generation.json'), generation['inputSha256']])


def first_candidate():
    from testnet12_tb1_edge_model_gate import SMOL, INVENTORY, CONTAINER, digest
    evidence = Path(__file__).resolve().parents[2]/'docs/evidence/palw'
    raw = read(evidence/'testnet12-smollm2-1.7b-hex64-candidate.json')
    require(sha256(raw).hexdigest() == '651696893bd17042a94bfb61902b1c0a621cf3de18749203f588b10b51bb631a',
            'changed first listing candidate')
    src = decode(raw)
    require(src['classId'] == SMOL and src['inventoryRoot'] == INVENTORY, 'unexpected first listing model')
    return dict(classId=SMOL, inventoryRoot=INVENTORY, container=CONTAINER,
                descriptor=digest(src['descriptor']), programDisclosureHex=src['programDisclosureHex'])


def inspect_genesis(root, node, profile, *extra):
    # Match the supervised node's main stack even from an ordinary Mac shell.
    argv = [*node_stack_prefix(), node, '--print-paid-devnet-genesis', *profile, *extra]
    return decode(subprocess.check_output(argv, cwd=root, env=environment(root), timeout=120))


def inspect_listing(root, cfg, after):
    """Only the verified node which will run this session may project its MAD2 opening."""
    from testnet12_tb1_edge_model_gate import check_deferred_listing, digest
    check_deferred_listing(after)
    candidate = first_candidate()
    node = Path(cfg['build']['directory'])/'bin'/NODE
    result = inspect_genesis(root, node, cfg['profile'], *cfg['extra'],
                             '--tb1-first-listing', canonical(candidate).decode())
    opening = result.pop('firstListing', None)
    require(canonical(result) == canonical(after) and isinstance(opening, dict), 'wrong first listing node or profile')
    wire = bytes.fromhex(''.join(candidate[k] for k in ('classId', 'inventoryRoot', 'container', 'programDisclosureHex')))
    expected = dict(generation=1, artifactRoot=candidate['inventoryRoot'], descriptor=candidate['descriptor'],
                    kernelContract=digest(opening['kernelContract']),
                    registrationRef=sha3_512(b'MISAKA/MAD2/registered-hex64/v1'+wire).hexdigest())
    require(canonical(opening) == canonical(expected), 'different first listing registration')
    return opening


def job_listing(root, jobs):
    """Recheck the installed opening and the actual Job payload without using a separate loader."""
    require(jobs == root/'job-inputs', 'unexpected job input directory')
    retained_opening = read(root/'first-listing.json', private=True)
    _, manifest, _ = load_session(root, launch=True)
    require(manifest.startswith((b'MSKPDV09', b'MSKPDW09')) and read(root/'first-listing.json', private=True) == retained_opening,
            'first listing changed or unavailable')
    candidate = first_candidate()
    del candidate['container']
    require(canonical(decode(read(jobs/'smol-devnet-candidate.json', private=True))) == canonical(candidate),
            'different job candidate')
    return decode(retained_opening)


def prepare(root, build, trial_file, activation, base, *, edge_spec=None, first_exec_v4=False):
    require(root.is_absolute() and root.parent.resolve(strict=True) == root.parent
            and not root.is_relative_to(build) and not os.path.lexists(root), 'need a new absolute session directory')
    require(not first_exec_v4 or (edge_spec is not None and activation == 141),
            'first EXEC requires the paid edge profile at DAA 141')
    space(root.parent)
    layout = topology(root, base)
    free_ports(layout)
    artifacts = binaries(build)
    economics = read(ECONOMICS)
    require(sha256(economics).hexdigest() == genesis.RELEASE_PROFILE_SHA256, 'wrong release economics')
    witness = decode(read(trial_file))
    trial = isolated.candidate_trial(witness)
    require(holders.tb.uint(trial['service']) == 316 and 40 < holders.tb.uint(activation) < 2**64-1,
            'expected a 316 DAA trial and activation after recovery')
    spec = decode(read(edge_spec)) if edge_spec is not None else None
    if first_exec_v4:
        from testnet12_tb1_edge_worker.calendar_check import check_paid_successor
        # The isolated descriptor fixes the complete shift range at 0..15.
        check_paid_successor(trial['successor'], spec['services'], 15)
    root.mkdir(mode=0o700)
    private_directory(root)
    for i in range(4):
        store = root/f'node-{i+1}'
        store.mkdir(mode=0o700)
        (store/'keys').mkdir(mode=0o700)
    for row in layout['candidates']:
        Path(row['root']).mkdir(mode=0o700)
    retained(root/'economics.json', economics)
    retained(root/'trial.json', canonical(witness))
    retained(root/'genesis-salt', (secrets.token_hex(64)+'\n').encode())
    pin = genesis.prepare(root, smollm2=True, short_court=False, deferred_listing=first_exec_v4)
    path = root/'paid-genesis-v2.borsh'
    manifest = read(path, private=True)
    require(manifest.startswith((b'MSKPDV09', b'MSKPDW09') if first_exec_v4 else (b'MSKPDV02', b'MSKPDW02')) and sha256(manifest).hexdigest() == pin, 'unexpected genesis manifest')
    profile = ['devnet-1', str(path), pin, str(root/'economics.json')]
    env = environment(root)
    version = subprocess.check_output([build/'bin/misaka', '--version'], cwd=root, env=env, timeout=30, text=True)
    require(artifacts['commit'] in version.split(), 'CLI commit mismatch')

    def inspect(*extra):
        return inspect_genesis(root, build/'bin'/NODE, profile, *extra)

    before = inspect()
    if first_exec_v4:
        from testnet12_tb1_edge_model_gate import check_deferred_listing
        check_deferred_listing(before)
    require(before['build']['sourceCommit'] == artifacts['commit'] and before['bondCount'] == 8
            and before['deferredAwardProfile'] is False and before['recoveryDaa'] == 40,
            'wrong private build or profile')
    if edge_spec is None:
        rules = isolated.descriptor(before, pin, trial, activation)
    else:
        import testnet12_tb1_edge_booking as booking
        base_rules = isolated.descriptor(before, pin, trial, activation, restart=spec['restart'])
        data = canonical(base_rules)
        path = root/'preview-generation.json'
        retained(path, data)
        inspection = inspect('--tb1-generation-rules', str(path), sha256(data).hexdigest(),
                             '--tb1-edge-preview', canonical([spec['services'], spec['follow_plan']]).decode())
        preview = inspection.pop('tb1EdgePreview')
        isolated.compare(before, base_rules, inspection)
        edge = booking.verified_edge(spec, preview)
        rules = isolated.descriptor(before, pin, trial, activation, restart=spec['restart'], edge=edge)
        retained(root/'edge-review.json', canonical([spec, preview]))
    raw = isolated.generation_bytes(dict(rules=rules, firstExecV4Daa=142)) if first_exec_v4 else canonical(rules)
    retained(root/'generation.json', raw)
    after = inspect('--tb1-generation-rules', str(root/'generation.json'), sha256(raw).hexdigest())
    require(('firstExecV4Daa' in after['tb1Generation']) == first_exec_v4, 'unexpected first EXEC mode')
    isolated.compare(before, rules, after)
    config = description(root, artifacts, base, manifest, after)
    if first_exec_v4:
        retained(root/'first-listing.json', canonical(inspect_listing(root, config, after)))
    for name, value in [('before', before), ('after', after), ('start', config)]:
        retained(root/(name+'.json'), canonical(value))
    return dict(root=str(root), genesis=after['genesis'], commit=artifacts['commit'], manifestSha256=pin,
                activationDaa=activation, rulesId=after['tb1Generation']['id'], started=False, signingAuthorized=False)


def load_session(root, *, launch=False):
    private_directory(root)
    space(root)
    def doc(name):
        return decode(read(root/(name+'.json'), private=True))

    cfg, before, after = doc('start'), doc('before'), doc('after')
    manifest = read(root/'paid-genesis-v2.borsh', private=True)
    pin = sha256(manifest).hexdigest()
    trial = isolated.candidate_trial(doc('trial'))
    if manifest.startswith((b'MSKPDV09', b'MSKPDW09')):
        from testnet12_tb1_edge_model_gate import check_deferred_listing
        check_deferred_listing(before)
        require(after['tb1Generation'].get('firstExecV4Daa') == 142, 'missing private first EXEC activation')
    else:
        require(manifest.startswith((b'MSKPDV02', b'MSKPDW02')) and 'deferredListing' not in before, 'different paid genesis')
    require(before['build']['sourceCommit'] == cfg['build']['commit']
            and before['bondCount'] == 8 and before['deferredAwardProfile'] is False and trial['service'] == 316
            and sha256(read(root/'economics.json', private=True)).hexdigest() == genesis.RELEASE_PROFILE_SHA256,
            'profile or build changed')
    rules = isolated.reproduce(before, pin, trial, after)
    if 'edge_commitments' in rules or os.path.lexists(root/'edge-review.json'):
        import testnet12_tb1_edge_booking as booking
        spec, preview = doc('edge-review')
        edge = booking.verified_edge(spec, preview)
        require(rules == isolated.descriptor(before, pin, trial, rules['activation_daa'],
                                            restart=spec['restart'], edge=edge), 'changed service templates')
        require(read(root/'preview-generation.json', private=True) == canonical(isolated.descriptor(
            before, pin, trial, rules['activation_daa'], restart=spec['restart'])), 'changed preview predecessor')
    require(read(root/'generation.json', private=True) == isolated.generation_bytes(after['tb1Generation']), 'generation rules changed')
    artifacts = binaries(Path(cfg['build']['directory'])) if launch else cfg['build']
    require(canonical(cfg) == canonical(description(root, artifacts, cfg['portBase'], manifest, after)),
            'session paths, binaries or ports changed')
    if launch and manifest.startswith((b'MSKPDV09', b'MSKPDW09')):
        require(read(root/'first-listing.json', private=True) == canonical(inspect_listing(root, cfg, after)),
                'first listing changed after preparation')
    for i in range(4):
        private_directory(root/f'node-{i+1}')
    for row in cfg['candidates']:
        private_directory(Path(row['root']))
    return cfg, manifest, after


def command(root, cfg, i):
    home = root/f'node-{i+1}'
    args = [str(Path(cfg['build']['directory'])/'bin'/NODE), '--paid-devnet-node', *cfg['profile'], *cfg['extra'],
            '--devnet', '--nodnsseed', '--disable-upnp', '--nologfiles', '--outpeers=0', '--async-threads=2',
            '--ram-scale=0.25', '--utxoindex', f'--appdir={home}/db',
            *(f'--{name}={HOST}:{port}' for name, port in zip(LISTENERS, cfg['ports'][i], strict=True))]
    if i % 2 == 0:
        args.append('--archival')
    if i:
        # Private nodes reject --connect and --addpeer. Permit local addPeer only on the leaves.
        args.append('--unsaferpc')
    return args


def launch_settings(root, cfg, i, origin):
    argv = command(root, cfg, i)
    env = environment(root/f'node-{i+1}')
    if origin is not None:
        # The Rust miner reads its permit only when the private clock is active.
        directory = root/'run'
        env.update(KASPA_TEST_CLOCK_ISOLATED='1', MISAKA_PAID_DEVNET_CLOCK=str(directory/'clock'),
                   MISAKA_PAID_DEVNET_CLOCK_FROM_MS=str(origin))
        if i == 0:
            env.update(MISAKA_PRIVATE_HEARTBEAT_PERMIT=str(directory/'heartbeat-permit.json'),
                       MISAKA_PRIVATE_HEARTBEAT_NONCE_DIR=str(directory/'nonce'))
            argv.append('--palw-heartbeat-miner-address='+cfg['heartbeatAddress'])
    return argv, env


def peer(cfg, i):
    return WsRpc(HOST, cfg['ports'][i][2], timeout=5)


def identity(client, after):
    status = client.call('getPalwNodeStatus', {})
    info = client.call('getInfo', {})
    require(status['genesisHash'] == after['genesis'] and info['isUtxoIndexed'] is True and info['p2pId']
            and all(status[k] == after[k] for k in ('consensusParamsId', 'consensusScheduleId')),
            'wrong private observer or UTXO index')
    return info['p2pId']


def connect(cfg, after, check, *, count=4):
    require(count in (4,8) and len(cfg['ports']) == count, 'different private fleet size')
    ids, requested = [], set()
    while True:
        check()
        try:
            with ExitStack() as stack:
                peers = [stack.enter_context(closing(peer(cfg, i))) for i in range(count)]
                current = [identity(p, after) for p in peers]
                require(len(set(current)) == count and (not ids or ids == current), 'duplicate or replaced process identity')
                ids = current
                ready = True
                for i, p in enumerate(peers):
                    links = [v['id'] for v in p.call('getConnectedPeerInfo', {})['peerInfo']]
                    expected = set(ids[1:] if i == 0 else ids[:1])
                    require(set(links) <= expected and len(set(links)) == len(links), 'unexpected peer')
                    if set(links) != expected:
                        ready = False
                        if i and i not in requested:
                            p.call('addPeer', dict(peerAddress=dict(ip=HOST, port=cfg['ports'][0][0]), isPermanent=True))
                            requested.add(i)
                if ready:
                    return ids
        except (ConnectionError, TimeoutError):
            pass
        time.sleep(.5)


def verify_funds(peers, cfg, manifest, after):
    def sample():
        return holders.observe_unspent(peers, manifest, after, cfg['addresses'])

    cut = sample()
    require(cut['preparation'] == cut['recovery'] == 'absent', 'TB1 preparation or recovery already present')
    def balances(client):
        entries = client.call('getUtxosByAddresses', dict(addresses=cfg['addresses']))['entries']
        require(holders.intact_premine(manifest, after, entries) == cut['allocation']
                and holders.check_fee_sources(client, cut, entries) == 9, 'changed fee sources')
        return sorted(entries, key=lambda row: row['outpoint']['index'])

    with ThreadPoolExecutor(4) as pool:
        results = list(pool.map(balances, peers))
    require(results.count(results[0]) == 4 and sample() == cut, 'different or moving selected allocation')
    return dict(cut=cut, rows=results[0], signingAuthorized=False, submitted=False)


def observe(root):
    cfg, manifest, after = load_session(root)
    connected = decode(read(root/'connected.json', private=True))
    require(connected['genesis'] == after['genesis'] and not (root/'stopped.json').exists(), 'wrong or stopped session')
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(peer(cfg, i))) for i in range(4)]
        require([identity(p, after) for p in peers] == connected['peers'], 'observer identity changed')
        result = verify_funds(peers, cfg, manifest, after)
    output = root/f'unspent-{time.time_ns()}.json'
    retained(output, canonical(result))
    return dict(output=str(output), **result['cut'])


def exit_detail(logs, number, proc, code):
    log = logs/f'node-{number}.log'
    reason = f'exit {code}'
    if code < 0:
        try:
            reason += f' ({signal.Signals(-code).name})'
        except ValueError:
            pass
    try:
        with log.open('rb') as stream:
            stream.seek(max(0, stream.seek(0, os.SEEK_END)-8192))
            tail = stream.read(8192).lower()
        if b'stack overflow' in tail or b'overflowed its stack' in tail:
            reason += ', stack overflow'
    except OSError:
        pass
    return f'node-{number} PID {proc.pid} {reason}, log {log}'


def stop_nodes(active, logs):
    exits, issues = [], []
    for number, proc in enumerate(active, 1):
        try:
            if proc.poll() is None:
                proc.send_signal(signal.SIGINT)
        except OSError as err:
            issues.append(f'node-{number} interrupt failed: {err}')
    for number, proc in enumerate(active, 1):
        try:
            try:
                code = proc.wait(timeout=90)
            except subprocess.TimeoutExpired:
                proc.terminate()
                code = proc.wait(timeout=60)
        except (OSError, subprocess.TimeoutExpired) as err:
            code = None
            issues.append(f'node-{number} PID {proc.pid} shutdown unconfirmed: {err}')
        exits.append(code)
        if code:
            issues.append(exit_detail(logs, number, proc, code))
    return exits, issues


def run(root, timeout, *, heartbeat=False):
    require(timeout > 0, 'a positive shutdown deadline is required')
    cfg, _, after = load_session(root, launch=True)
    if heartbeat:
        require(after['build'].get('privateIntegrationClock') is True, 'heartbeat requires the private clock build')
    # RUST_MIN_STACK affects Rust workers. The main thread inherits the soft
    # stack limit at exec. Raise it in each Darwin child only, preserving PID.
    prefix = node_stack_prefix()
    free_ports(cfg)
    require(not (root/'STOP').exists() and all(not os.path.lexists(root/f'node-{i+1}'/'db') for i in range(4)),
            'stopped session or prior database')
    # Exclusive run directory, including across two competing launchers.
    logs = root/'run'
    logs.mkdir(mode=0o700)
    origin = None
    if heartbeat:
        origin = time.time_ns()//1_000_000
        (logs/'nonce').mkdir(mode=0o700)
        retained(logs/'clock', canonical(dict(version=1, genesis=after['genesis'], timestampMs=origin)))
    active = []
    started = time.monotonic()
    shutdown = False

    class StopRequested(Exception):
        pass

    def stop_requested(*_):
        nonlocal shutdown
        shutdown = True

    def check():
        space(root)
        for number, proc in enumerate(active, 1):
            code = proc.poll()
            if code is not None:
                phase = 'operation' if ready else 'startup'
                raise RuntimeError(f'private node exited during {phase}: {exit_detail(logs, number, proc, code)}')
        if time.monotonic()-started >= timeout:
            raise TimeoutError('private session deadline')
        if shutdown or (root/'STOP').exists():
            raise StopRequested

    prior = {sig: signal.signal(sig, stop_requested) for sig in (signal.SIGINT, signal.SIGTERM)}
    ready = False
    failure = None
    try:
        for i in range(4):
            check()
            home = root/f'node-{i+1}'
            argv, env = launch_settings(root, cfg, i, origin)
            require(not os.path.lexists(logs/'heartbeat-permit.json'), 'unexpected permit before connection')
            log = logs/f'node-{i+1}.log'
            try:
                with log.open('xb') as out:
                    proc = subprocess.Popen(prefix + argv, cwd=home, env=env, start_new_session=True,
                                            stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
                    active.append(proc)
            except OSError as err:
                err.add_note(f'node-{i+1} startup failed, log {log}')
                raise
            retained(logs/f'node-{i+1}.json', canonical(dict(pid=proc.pid, argv=argv, stackPrefix=prefix)))
        ids = connect(cfg, after, check)
        check()
        snapshot = dict(genesis=after['genesis'], peers=ids, ports=cfg['ports'], pids=[p.pid for p in active],
                        heartbeatNode=0 if heartbeat else None, originMs=origin,
                        signingAuthorized=False, submitted=False)
        retained(root/'connected.json', canonical(snapshot))
        ready = True
        print(canonical(snapshot).decode(), flush=True)
        while True:
            check()
            time.sleep(1)
    except StopRequested:
        pass
    except BaseException as err:
        failure = err
        raise
    finally:
        try:
            exits, issues = stop_nodes(active, logs)
            record = dict(exits=exits, connected=ready)
            if issues:
                record['diagnostics'] = issues
            retained(root/'stopped.json', canonical(record))
            if issues:
                raise RuntimeError('unclean private node shutdown: ' + ' | '.join(issues))
        except Exception as cleanup:
            if failure is None:
                raise
            failure.add_note(f'Shutdown diagnostics: {cleanup}')
        finally:
            for sig, handler in prior.items():
                signal.signal(sig, handler)
    return dict(stopped=True, connected=ready, exits=exits)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    create = commands.add_parser('prepare')
    for name in ('root', 'build', 'trial'):
        create.add_argument('--'+name, type=Path, required=True)
    for name in ('activation-daa', 'port-base'):
        create.add_argument('--'+name, type=int, required=True)
    create.add_argument('--first-exec-v4', action='store_true', help='activate initial paid EXEC at private DAA 142')
    create.add_argument('--edge-spec', type=Path, help='unsigned isolated restart, EXEC/PANEL/ROLE templates and follow_plan')
    launch = commands.add_parser('run')
    launch.add_argument('--root', type=Path, required=True)
    launch.add_argument('--heartbeat', action='store_true', help='enable permit-controlled private heartbeat on node 1')
    launch.add_argument('--timeout', type=int, required=True, help='maximum session duration in seconds')
    commands.add_parser('observe').add_argument('--root', type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    if args.command == 'prepare':
        report = prepare(args.root, args.build, args.trial, args.activation_daa, args.port_base, edge_spec=args.edge_spec, first_exec_v4=args.first_exec_v4)
    elif args.command == 'run':
        report = run(args.root, args.timeout, heartbeat=args.heartbeat)
    else:
        report = observe(args.root)
    print(canonical(report).decode(), flush=True)


if __name__ == '__main__':
    main()

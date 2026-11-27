"""Materialize the P200 native factory and invoke the owned registration workflow."""
import argparse
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import subprocess
import sys

from palw_devnet_volume import S3_DEFAULT_RUN_GROWTH, S3_FREE_FLOOR, live_free_floor, live_growth_budget, volume_writer
from protected_private_registration_run import RegistrationWorkflow, registration_peer, studio_peer_plan, write_new
from rfc12_acceptance_observe import sha256_file

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
PROFILE = HERE / 'profiles/tfo3'
TOOLS = ('misaka-rfc12-private-node', 'misaka', 'palw-class', 'palw-evidence',
         'misaka-studiod', 'protected-receipt-observe', 'misaka-palw-gateway',
         'misaka-palw-fp-rail', 'palw-tir-fp-worker', 'palw-protected-material', 'protected_capital_assignment')
SEATS = ((2, 3, 4), (0, 5, 6), (1, 7))


def read(path):
    return json.loads(Path(path).read_bytes())


def peers(base, *, isolate_executor=False):
    if not 1024 <= base <= 65535 - 42:
        raise ValueError('port-base must leave space for all loopback listeners')
    result = []
    # The genesis Studio executor runs alone. Every other selectable seat lives on
    # a different peer, including seats used for the independent certification.
    seats = ((2, 3, 4, 5), (0,), (1, 6, 7)) if isolate_executor else SEATS
    for index, (primary, *extras) in enumerate(seats):
        ports = {name: base + 10 * index + n for n, name in enumerate(('p2p', 'grpc', 'borsh', 'json'))}
        result.append(dict(ports, seat=primary, extraSeats=extras))
    return result


def preflight(args):
    errors, artifacts, binaries = [], {}, {}
    for name, expected in read(PROFILE / 'model-sha256.json').items():
        parent = args.models if name in ('model.palwtir', 'tokenizer.json') else PROFILE
        path = (parent / name).resolve()
        if not path.is_file():
            errors.append(f'missing model input: {path}')
        elif sha256_file(path) != expected:
            errors.append(f'model input checksum mismatch: {path}')
        else:
            artifacts[name] = str(path)
    for name in TOOLS:
        candidate = args.bin_dir / name
        if name in ('protected_capital_assignment', 'protected-receipt-observe') and not candidate.is_file():
            candidate = args.bin_dir / 'examples' / name
        resolved = str(candidate.resolve()) if candidate.is_file() else shutil.which(name)
        if not resolved or not os.access(resolved, os.X_OK):
            errors.append(f'missing executable: {name} (bin-dir or PATH)')
        else:
            binaries[name] = str(Path(resolved).resolve())
    listeners = [p[k] for p in peers(args.port_base) for k in ('p2p','grpc','borsh','json')]
    for port in listeners + [args.port_base + n for n in (40, 41, 42)]:
        try:
            with socket.socket() as probe:
                probe.bind(('127.0.0.1', port))
        except OSError as error:
            errors.append(f'loopback port {port}: {error}')
    parent = args.home.resolve()
    while not parent.exists():
        parent = parent.parent
    free = shutil.disk_usage(parent).free
    if free < args.min_free_bytes:
        errors.append(f'available bytes {free} below requested {args.min_free_bytes}')
    return dict(stage='offline', errors=errors, freeBytes=free, minFreeBytes=args.min_free_bytes,
                artifacts=artifacts, binaries=binaries)


def initialize(args, report):
    home = args.home.resolve()
    home.mkdir(parents=True, mode=0o700, exist_ok=True)
    if any(p.name != 'fast' or p.is_symlink() or not p.is_dir() for p in home.iterdir()):
        raise ValueError('initialization needs an empty home or a home containing only fast results')
    tools, files = report['binaries'], report['artifacts']
    base = args.port_base
    node = tools['misaka-rfc12-private-node']
    salt_prefix = b'MISAKA/TFO3/G2/' if args.genesis_model else b'MISAKA/P200/V1/'
    if args.short_award:
        salt_prefix = b'MISAKA/TFO3/S3/'
    salt = (salt_prefix + secrets.token_bytes(17)).hex()
    policy = read(PROFILE / 'policy.json')
    policy['tokenizer_policy_path'] = str(PROFILE / 'tokenizer-policy.borsh')
    write_new(home / 'policy.json', policy)
    write_new(home / 'planning.json', policy['planning']['declaration'])
    with (home / 'bootstrap.log').open('xb') as log:
        subprocess.run([node, '--private-probe-profile=protected-v3', '--private-probe-salt=' + salt,
                        '--private-probe-protected-policy=' + str(home / 'policy.json'), '--testnet', '--netsuffix=12',
                        '--private-probe-export-bootstrap=' + str(home / 'bootstrap')],
                       stdout=log, stderr=subprocess.STDOUT, timeout=300, check=True)
    manifest = home / 'bootstrap/manifest.json'
    boot = read(manifest)
    if boot['profile']['protectedClaimPrivatePolicyV3']['activationDaa'] != 200 or len(boot['seats']) != 8:
        raise ValueError('native export differs from P200 activation or seat count')
    producer, registrant = (boot['seats'][i]['bond'] for i in (0, 7))
    topology = peers(base, isolate_executor=args.genesis_model or args.short_award)
    reg = dict(read(PROFILE / 'registration.json'), bootstrap=str(manifest), salt=salt,
               cli=tools['misaka'], palwClass=tools['palw-class'], artifact=files['model.palwtir'],
               container=files['smollm2-135m-t12.palwart'], semantics=files['class-semantics.borsh'],
               rawTokenizer=files['tokenizer.json'], eogOpening=files['eog-opening.borsh'],
               policy=policy['tokenizer_policy_path'], keyFile=str(manifest.parent / registrant['seedFile']),
               bond=registrant['bondOutpoint'], nonce=secrets.token_hex(64))
    if args.genesis_model or args.short_award:
        reg['genesisClassId'] = read(PROFILE / 'studio.json')['node']['free_prompt']['tir_class_id']
    owner = registration_peer(dict(registration=reg, peers=topology), boot)
    reg.update(jsonPort=topology[owner]['json'], borshPort=topology[owner]['borsh'])
    write_new(home / 'publisher.json', dict(publisher=tools['palw-protected-material'], tokenizer=reg['rawTokenizer'],
              hf_descriptor=files['artifact-reference.hfa1'], artifact=reg['artifact'],
              replay_budget=str(PROFILE / 'replay-budget.json'), protected_planning=str(home / 'planning.json'),
              output_root=str(home / 'publication')))
    settings = read(PROFILE / 'studio.json')
    models = home / 'studio-models'
    models.mkdir()
    settings['models_dir'] = str(models)
    settings['server']['port'] = base + 41
    settings['node'].update(misaka_rpc=f'ws://127.0.0.1:{base+12}', misaka_cli_path=tools['misaka'],
                            producer_key_path=str(manifest.parent / producer['seedFile']))
    settings['node']['free_prompt'].update(
        gateway_path=tools['misaka-palw-gateway'], rail_path=tools['misaka-palw-fp-rail'],
        worker_path=tools['palw-tir-fp-worker'], listen=f'127.0.0.1:{base+42}', artifact=reg['artifact'],
        tokenizer=reg['rawTokenizer'], tir_semantics=reg['semantics'], rpc_json=f'ws://127.0.0.1:{base+13}',
        bond=producer['bondOutpoint'], evidence_provider=f'http://127.0.0.1:{base+40}',
        private_protected=dict(genesis_salt=salt, publisher_config=str(home / 'publisher.json')))
    write_new(home / 'studio.json', settings)
    cfg = dict(node=node, peers=topology, registration=reg, fundCarriersFromPrivateGenesis=True,
               provider=dict(executable=tools['palw-evidence'], port=base+40, maxStoreGiB=1),
               studio=dict(port=base+41, executable=tools['misaka-studiod'], settings=str(home / 'studio.json'),
                           models=str(models), receiptValidator=tools['protected-receipt-observe'], producerPeer=1,
                           capitalAssignmentSigner=tools['protected_capital_assignment'],
                           timeoutSeconds=432000, prompt='Continue the sequence: one, two,', maxTokens=1),
               startupTimeoutSeconds=900, stepSettleSeconds=240, stepTimeoutSeconds=300, maximumClockSteps=60000,
               initialTimestampMs=boot['genesisTimestampMs'])
    # Use the same constructors that validate the inputs at actual registration.
    RegistrationWorkflow(reg, home / 'validation', None)
    studio_peer_plan(cfg, boot)
    write_new(home / 'run.json', cfg)
    provenance = dict(profile='tfo3', mode='short' if args.short_award else 'full', genesis=boot['profile']['genesis'],
                      consensusParamsId=boot['profile']['consensusParamsId'], networkDomain=boot['networkDomain'],
                      commit=subprocess.check_output(['git','-C',str(ROOT),'rev-parse','HEAD'], text=True).strip(),
                      binarySha256={k:sha256_file(v) for k,v in tools.items()},
                      executables=tools, modelSha256=read(PROFILE / 'model-sha256.json'), seats=[[peer["seat"], *peer["extraSeats"]] for peer in topology],
                      inputSha256={str(path):sha256_file(path) for path in (
                          *files.values(), manifest, home / 'policy.json', home / 'planning.json',
                          home / 'publisher.json', home / 'studio.json', home / 'run.json',
                          Path(boot['policyFile']), manifest.parent / 'tokenizer-policy.borsh',
                          PROFILE / 'tokenizer-policy.borsh', PROFILE / 'replay-budget.json')})
    write_new(home / 'environment.json', provenance)
    return provenance


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=('doctor','init','diagnose','up','down','test','snapshot','restore','storage'))
    parser.add_argument('scenario', nargs='?', metavar='SCENARIO_OR_SNAPSHOT')
    parser.add_argument('--profile', choices=('tfo3',), default='tfo3')
    parser.add_argument('--mode', choices=('fast','full'), default='full')
    parser.add_argument('--home', type=Path, default=Path('.palw-devnet/tfo3'))
    parser.add_argument('--holder-dir', type=Path, action='append', default=[],
                        help='include QF1 End disclosures directly in this holder directory in the storage report (repeatable)')
    parser.add_argument('--fast-binary', type=Path, help='built kaspa-consensus-core libtest executable')
    parser.add_argument('--models', type=Path, default=Path('models'))
    parser.add_argument('--bin-dir', type=Path, default=ROOT / 'target/release')
    parser.add_argument('--port-base', type=int, default=54700)
    parser.add_argument('--min-free-bytes', type=int, default=536870912, help='minimum free bytes before initialization and to keep during snapshot or restore')
    profiles = parser.add_mutually_exclusive_group()
    profiles.add_argument('--short-award', action='store_true', help='initialize with the Studio genesis model and S3 funded collateral, heartbeat and receipt difficulty')
    profiles.add_argument('--genesis-model', action='store_true', help='initialize with the Studio TIR model at genesis')
    from palw_devnet_snapshot import DEFAULT_MAX_GENERATIONS, DEFAULT_MAX_SNAPSHOT_BYTES
    parser.add_argument('--max-snapshot-generations', type=int, default=DEFAULT_MAX_GENERATIONS)
    parser.add_argument('--max-snapshot-bytes', type=int, default=DEFAULT_MAX_SNAPSHOT_BYTES,
                        help='retained logical bytes per devnet snapshot store, including rollback homes')
    parser.add_argument('--registered', action='store_true', help='require a reusable, pre-inference registration snapshot')
    parser.add_argument('--pin-reason', help='keep a milestone and record its issue or release condition')
    parser.add_argument('--rolling', action='store_true', help='retain the newest two rolling snapshots alongside saved milestones')
    parser.add_argument('--online', action='store_true', help='inspect the selected state on all three configured peers')
    parser.add_argument('--config', type=Path, help='existing P200 run.json for online observation')
    parser.add_argument('--databases', type=Path, help='owned directory containing peer-0..2 for persisted fee outputs')
    parser.add_argument('--claim', help='native claim id for diagnose')
    parser.add_argument('--prompt', help='submit this prompt as a fresh live Studio inference')
    parser.add_argument('--settlement-budget', nargs=2, type=int, metavar=('SECONDS', 'MIN_FREE_BYTES'),
                        help='resume one validated award payout, stopping at either limit')
    parser.add_argument('--max-volume-growth-bytes', type=int,
                        help='stop the live run when observed host free space drops by this many bytes (S3 default: 256 MiB per run)')
    parser.add_argument('--resume-node', type=Path, help='resume on a rebuilt private node, recording its path and SHA-256')
    parser.add_argument('--resume-gateway', type=Path, help='use a rebuilt local gateway for a new Studio request on a registered snapshot')
    parser.add_argument('--after-ticket-loss', action='store_true', help='run a new Studio job on the existing ledger after a confirmed terminal loss')
    args = parser.parse_args()
    if args.max_volume_growth_bytes is not None and (args.command != 'up' or args.max_volume_growth_bytes <= 0):
        parser.error('--max-volume-growth-bytes requires up and a positive limit')
    if args.after_ticket_loss and (args.command != 'up' or not (args.home / 'current').is_file()):
        parser.error('--after-ticket-loss requires up on an existing private home')
    if args.resume_gateway is not None and args.command != 'up':
        parser.error('--resume-gateway requires up')
    if args.resume_node is not None and args.command != 'up':
        parser.error('--resume-node requires up')
    if args.prompt is not None and (args.command, args.scenario, args.mode) != ('test', 'award', 'full'):
        parser.error('--prompt requires a live test award')
    if args.prompt is not None and not args.prompt.strip():
        parser.error('--prompt must contain text')
    try:
        if (args.short_award or args.genesis_model) and args.command not in ('init', 'up'):
            parser.error('select a genesis profile with init or up')
        if args.settlement_budget and (args.command != 'up' or min(args.settlement_budget) <= 0 or args.after_ticket_loss):
            parser.error('--settlement-budget requires up, positive limits and an existing award')
        if args.rolling and (args.command != 'snapshot' or args.registered):
            parser.error('--rolling requires a non-registration snapshot')
        if args.pin_reason is not None and (args.command != 'snapshot' or args.rolling or not args.pin_reason.strip()):
            parser.error('--pin-reason requires a non-rolling snapshot and a reason')
        if args.registered and args.command != 'snapshot':
            parser.error('--registered is only valid with snapshot')
        if args.min_free_bytes < 0:
            parser.error('min-free-bytes must be nonnegative')
        home = args.home.resolve()
        if args.command in ('up', 'init') and args.short_award:
            args.min_free_bytes = max(args.min_free_bytes, S3_FREE_FLOOR)
        if args.command == 'up' and (home / 'run.json').is_file():
            saved_cfg = read(home / 'run.json')
            args.min_free_bytes = live_free_floor(saved_cfg, args.min_free_bytes)
            args.max_volume_growth_bytes = live_growth_budget(saved_cfg, args.max_volume_growth_bytes)
        elif args.command == 'up' and args.short_award and args.max_volume_growth_bytes is None:
            args.max_volume_growth_bytes = S3_DEFAULT_RUN_GROWTH
        if (args.command in ('test','restore')) != bool(args.scenario):
            parser.error('test requires a scenario and restore requires a snapshot ID')
        if args.command == 'storage':
            from palw_devnet_storage import storage_report
            print(json.dumps(storage_report(home, args.holder_dir), indent=2))
            return 0
        if args.command in ('snapshot','restore'):
            from palw_devnet_snapshot import lifecycle_lock, snapshot, restore
            budget = dict(max_generations=args.max_snapshot_generations, max_bytes=args.max_snapshot_bytes)
            with volume_writer(home.parent, args.min_free_bytes), lifecycle_lock(home):
                if args.command == 'restore':
                    result = restore(home, args.scenario, min_free_bytes=args.min_free_bytes, **budget)
                else:
                    result = snapshot(home, registered=args.registered, rolling=not (args.registered or args.pin_reason),
                                      pin_reason=args.pin_reason, min_free_bytes=args.min_free_bytes, **budget)
            print(json.dumps(result))
            return 0
        if args.mode == 'fast':
            if args.command != 'test':
                parser.error('fast mode runs native test fixtures')
            from palw_devnet_fast import run_fast, run_saved_draw
            if args.scenario == 'draw':
                return run_saved_draw(ROOT, home, args.bin_dir)
            return run_fast(ROOT, home, args.scenario, args.fast_binary)
        if args.command == 'test' and args.scenario != 'award':
            parser.error('this scenario is currently available in fast mode')
        if args.command in ('up', 'down', 'test'):
            from palw_devnet_run import serve, control, wait_command
            if args.command == 'up':
                from palw_devnet_snapshot import lifecycle_lock
                if args.settlement_budget and not (home / 'run.json').is_file():
                    raise ValueError('bounded settlement requires an existing devnet home')
                with volume_writer(home.parent, args.min_free_bytes, args.max_volume_growth_bytes or 0), lifecycle_lock(home):
                    if not (home / 'run.json').is_file():
                        report = preflight(args)
                        if report['errors']:
                            print(json.dumps(report, indent=2))
                            return 2
                        initialize(args, report)
                    cfg = read(home / 'run.json')
                    if args.short_award or args.genesis_model:
                        expected = (b'MISAKA/TFO3/S2/', b'MISAKA/TFO3/S3/') if args.short_award else (b'MISAKA/TFO3/G1/', b'MISAKA/TFO3/G2/')
                        if not bytes.fromhex(cfg['registration']['salt']).startswith(expected):
                            raise ValueError('the existing home belongs to a different genesis profile')
                    return serve(home, cfg, args.resume_node, args.resume_gateway, after_ticket_loss=args.after_ticket_loss,
                                 settlement_budget=args.settlement_budget, max_volume_growth=args.max_volume_growth_bytes, minimum_free=args.min_free_bytes)
            out = control(home, args.scenario or args.command, args.prompt)
            return wait_command(home, out, args.scenario or args.command)
        if args.online or args.command == 'diagnose':
            if args.command == 'init' or (args.command == 'diagnose' and not args.claim):
                parser.error('use doctor --online or diagnose --claim ID')
            from palw_devnet_live import observe
            result = observe(read(args.config or args.home / 'run.json'), args.databases,
                             args.claim if args.command == 'diagnose' else None)
            print(json.dumps(result, indent=2))
            if args.command == 'diagnose':
                return 0 if result['found'] or any(p['diagnosticAvailable'] for p in result['peers']) else 2
            readiness = result['native']
            return 2 if readiness['issues'] or readiness['referencePrice']['status'] != 'priced' else 0
        result = preflight(args)
        if not result['errors'] and args.command == 'init':
            from palw_devnet_snapshot import lifecycle_lock
            with volume_writer(home.parent, args.min_free_bytes), lifecycle_lock(home):
                result = initialize(args, result)
        print(json.dumps(result, indent=2))
        return 2 if result.get('errors') else 0
    except (OSError, ValueError, KeyError, RuntimeError, subprocess.SubprocessError) as error:
        print(json.dumps(dict(stage=args.command, error=str(error))), file=sys.stderr)
        return 1

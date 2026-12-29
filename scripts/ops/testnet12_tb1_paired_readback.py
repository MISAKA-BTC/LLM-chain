"""Restart eight stopped G1 databases as isolated observers only. No signing or production."""
from pathlib import Path
import os
import subprocess
import time

from testnet12_public_fence_preflight import require
from testnet12_mad2_payments import private_directory
from testnet12_tb1_trial_progress import canonical, document, issue_once
from testnet12_tb1_edge_runtime import eight_ports, single_writer
from testnet12_tb1_edge_restart import inventory, join, await_restart_ports
from testnet12_tb1_paired_admission import digest
import testnet12_tb1_paired_build as bundle
import testnet12_tb1_continuous_setup as setup
import testnet12_tb1_trial_local as local


def approvals(root, genesis, funded):
    report = document(root/'verify/verify.json')
    require(report['genesis']==genesis and report['network']=='devnet-1' and report['phase']=='verify'
            and report['allSignaturesVerified'] is True and report['successors']==6
            and set(report['authorities'])==set(map(str,range(8))), 'unverified G1 resident set')
    records = {}
    for kind in (setup.DUTY,setup.POLICY,setup.CONTINUE):
        unique = set()
        for i in range(8):
            home = root/f'holder-{i}'
            path = root/(f'duty-proof-{i}.json' if kind==setup.DUTY else f'{kind}-receipt-{i}.json')
            rec = document(path)
            identity = report['authorities'][str(i)][kind]
            require(rec['authority']==identity and rec['genesis']==genesis and rec['bond']==i
                    and rec['signed']==digest(home/setup.FILES[kind]) and identity not in unique
                    and (kind==setup.DUTY or rec['plan']==funded)
                    and not any(os.path.lexists(home/stop) for stop in setup.STOPS),
                    'changed G1 delegation or receipt')
            unique.add(identity)
            records[path.name] = digest(path)
    return records


def settings(root,cfg,i,origin):
    home = root/f'node-{i+1}'
    private_directory(home)
    db = home/'db'
    require(db.resolve(strict=True)==db and db.is_dir() and any(db.iterdir()),'missing stopped database')
    argv = local.command(root,cfg,i)
    require(not any(a.startswith('--palw-') for a in argv), 'unexpected worker or heartbeat setting')
    env = dict(local.environment(home),KASPA_TEST_CLOCK_ISOLATED='1',
               MISAKA_PAID_DEVNET_CLOCK=str(root/'run/clock'),MISAKA_PAID_DEVNET_CLOCK_FROM_MS=str(origin))
    return argv,env


def compare(old,new):
    for report in (old,new):
        require(len(report['peers'])==len(set(report['peers']))==8 and len(report['epochs'])==8
                and len(report['splits'])==175 and report['view']['selectedTip']==report['row']['sink']
                and report['view']['initialRecovery']['state']=='authorized'
                and report['view']['currentGeneration']['generation']==1
                and report['view']['currentGeneration']['keysRegistered']==4,'missing G1 restart evidence')
    for key in ('row','view','coins','splits','initial','origin'):
        require(canonical(old[key])==canonical(new[key]),'changed restart '+key)
    if 'coinbaseSpendPolicy' in old or 'coinbaseSpendPolicy' in new:
        require(isinstance(old.get('coinbaseSpendPolicy'), dict)
                and canonical(old['coinbaseSpendPolicy']) == canonical(new.get('coinbaseSpendPolicy')),
                'changed restart coinbase policy')


def stopped_before_production(root, retention_pin=None):
    """Accept a failed retention check only for isolated, signer-free readback."""
    from testnet12_tb1_edge_worker.paid_observer import Pins
    from hashlib import sha256
    logs = root/'runtime'
    if retention_pin is None:
        def unused():
            require(not os.path.lexists(logs), 'prior producer runtime')
        return unused
    pins = Pins()
    private_directory(logs)
    room = logs/'retention-room.json'
    stopped = logs/'stopped.json'
    raw = pins.read(room, 4096)
    pins.read(stopped, 4096)
    check = document(room)
    require(sha256(raw).hexdigest() == retention_pin and canonical(check) == raw
            and set(check) == {'reserveBytes','freeBytes','attemptBytes','missingBytes','signingAuthorized'}
            and check['signingAuthorized'] is False
            and all(type(n) is int and 0 < n < 2**64 for k,n in check.items() if k != 'signingAuthorized')
            and check['attemptBytes'] == 9_770_922 and check['reserveBytes'] >= 8 << 30
            and check['reserveBytes'] + check['attemptBytes'] - check['freeBytes'] == check['missingBytes']
            and canonical(document(stopped)) == canonical(dict(exits=[], issues=[])),
            'unconfirmed retention refusal')

    def never_started():
        private_directory(logs)
        pins.guard()
        require(set(logs.iterdir()) == {room, stopped} and not any((root/'run').glob('floor-parent*'))
                and not any(os.path.lexists(root/k) for k in ('paid-worker-runtime', 'STOP', 'watch-failure.json',
                     'run/diagnostic.json', 'run/heartbeat-permit.json', 'run/heartbeat-permit.submitted-child.tmp')),
                'prior producer activity or stop')

    never_started()
    return never_started


def restart(root, *, release, funded, expected, extra_base, deadline, guard, retention_pin=None):
    """Expected is a pin held outside the stopped DBs. Caller enforces the original preparation deadline."""
    guard()
    inactive = stopped_before_production(root, retention_pin)
    inactive()
    require(local.HOST=='127.0.0.1' and 0 < deadline-time.monotonic() <= 3000
            and not any(os.path.lexists(root/f) for f in ('paid-worker-runtime','STOP','observer-restart',
                                                         'run/heartbeat-permit.json','run/diagnostic.json'))
            and document(root/'stopped.json')==dict(connected=True,exits=[0]*4)
            and document(root/'readers/stopped.json')==dict(exits=[0]*4,issues=[]),'unconfirmed initial fleet stop')
    cfg,wire,native = local.load_session(root,launch=True)
    bundle.verify_tools(Path(cfg['build']['directory']),cfg['build'],release)
    require(wire.startswith((b'MSKPDV09', b'MSKPDW09')) and native['network']=='devnet-1'
            and native['build']['privateIntegrationClock'] is True and native['genesis']!=local.holders.tb.GENESIS,
            'wrong observer profile')
    cfg = eight_ports(cfg,extra_base)
    outputs = inventory(root,funded)
    old = document(root/'readers/observer-report.json')
    stamp = document(root/'run/clock')
    origin = document(root/'connected.json')['originMs']
    ref = document(root/'standby/inventory.json')['row']
    signatures = approvals(root,native['genesis'],funded)
    require(digest(root/'readers/observer-report.json')==expected and ref==old['row']
            and stamp==old['initial'] and origin==old['origin'] and native['genesis']==stamp['genesis']
            and (root/'run/heartbeat-permit.submitted-child').read_bytes().hex()==ref['parent']+ref['sink'],
            'different initial selected point')
    args = [settings(root,cfg,i,origin) for i in range(8)]
    logs = root/'observer-restart'
    logs.mkdir(mode=0o700)
    active = []
    with single_writer(root/'run') as locked:
        def check():
            guard()
            locked()
            inactive()
            local.space(root)
            require(time.monotonic()<deadline and all(p.poll() is None for p in active)
                    and not any(os.path.lexists(root/f) for f in ('STOP','run/heartbeat-permit.json','paid-worker-runtime'))
                    and document(root/'run/clock')==stamp,'changed clock or stopped observer')
        try:
            retries = await_restart_ports(cfg,check)
            issue_once(logs/'start.json',dict(genesis=native['genesis'],funded=funded,prior=expected,
                                             signatures=signatures,retries=retries,signers=0,production=False))
            for i,(argv,env) in enumerate(args):
                check()
                home = root/f'node-{i+1}'
                with (logs/f'node-{i+1}.log').open('xb') as stream:
                    proc = subprocess.Popen(local.node_stack_prefix()+argv,cwd=home,env=env,
                                            start_new_session=True,stdin=subprocess.DEVNULL,
                                            stdout=stream,stderr=subprocess.STDOUT)
                    active.append(proc)
                issue_once(logs/f'node-{i+1}.json',dict(pid=proc.pid,argv=argv))
            report = join(root,cfg,wire,native,ref,outputs,check,[],check_policy='coinbaseSpendPolicy' in old)
            report.update(origin=origin,initial=stamp)
            check()
            compare(old,report)
            require(approvals(root,native['genesis'],funded)==signatures and inventory(root,funded)==outputs
                    and digest(root/'readers/observer-report.json')==expected, 'changed records during recovery')
            issue_once(logs/'observer-report.json',report)
        finally:
            exits,issues = local.stop_nodes(active,logs)
            issue_once(logs/'stopped.json',dict(exits=exits,issues=issues))
            require(exits==[0]*len(active) and not issues,'unclean readback shutdown')
    guard()
    inactive()
    require(len(active)==8 and document(root/'run/clock')==stamp,'incomplete stopped readback')
    return report

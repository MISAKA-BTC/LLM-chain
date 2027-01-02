"""Four independent owner wallets under the existing isolated preparation lock.

No entry point, external payment, permit creation or independent session timer.
The parent owns the live eight-node fleet and the original session guard.
"""
import os
import signal
import shutil
import subprocess
import tempfile
import time

from protected_claim_observation import require, unsigned
from testnet12_mad2_payments import canonical, private_directory, retained
from . import direct_allocation as allocation
from .direct_fleet import Pending

f, pay = allocation.f, allocation.pay


def commands(root, prepared, book):
    """Derive every allowed invocation from the locked predecessor and its plan."""
    cfg, topology = prepared['launch'], prepared['topology']
    require(book['launchSha256'] == f.pin(prepared) and book['session']==cfg['session']
            and cfg['network']=='devnet-1' and cfg['clock']==dict(mode='wall')
            and len(topology['node'])==8 and len(book['lanes'])==4, 'different predecessor wallet plan')
    issued = {}
    for i,lane in enumerate(book['lanes']):
        home = root/f'node-{i+1}'
        require(unsigned(lane['seat'])==i, 'different wallet seat')
        base = allocation.wallet_command('',topology,i)[1:]
        for row in lane['rows']:
            terms = f.terms(dict(identity=book['identity'],payer=lane['payer']),row,dict(outpoint=row['source']))
            for args,owner in [(terms['quoteArgs'],None),
                               (pay._send(terms['walletFields']),home/'keys'/f'bond-{i}-owner.seed')]:
                key = tuple(base+args)
                require(key not in issued, 'repeated wallet command')
                issued[key] = (home/'journal',owner,lane['payer'])
    return issued


def inspect(root, prepared, book):
    from . import direct_launch as launch
    cfg = prepared['launch']
    binary = cfg['workerBinary']
    cli = launch.executable(binary,cfg['sourceCommit'])
    inventory = commands(root,prepared,book)
    args = list(inventory)
    data = canonical(args)
    require(0 < len(args) <= 256 and len(data) <= 1<<20, 'wallet inventory outside native bounds')
    with tempfile.TemporaryDirectory() as folder:
        result = subprocess.run([str(cli),'--check-argv'],input=data,capture_output=True,timeout=60,
                                cwd=folder,env=dict(HOME=folder,LC_ALL='C'))
    expected = dict(mode='parse-only-v1',commit=cfg['sourceCommit'],
                    paths=['wallet quote-send' if owner is None else 'wallet send' for _,owner,_ in inventory.values()])
    require(result.returncode == 0 and not result.stderr and pay._same(f.json_bytes(result.stdout),expected)
            and launch.pinned(binary)==cli, 'wallet CLI changed or rejected the reviewed arguments')
    return dict(**expected,planSha256=f.pin(book),argvSha256=f.pin(args),binarySha256=binary['sha256'])


def _invoke(root, prepared, book, guard):
    from . import direct_launch as launch
    import testnet12_tb1_paired_wallet as wallet
    reviewed = commands(root,prepared,book)
    cfg = prepared['launch']
    runtime = root/'runtime'
    allocation._directory(runtime)
    def invoke(argv, *, cwd, key_path):
        guard()
        cli = launch.executable(cfg['workerBinary'],cfg['sourceCommit'])
        allowed = reviewed.get(tuple(argv[1:]))
        require(argv[0]==str(cli) and allowed is not None and (cwd,key_path)==allowed[:2]
                and launch.profile(root)[0]==prepared['topology']['profile'], 'unreviewed direct wallet invocation')
        private_directory(cwd)
        secret = None
        if key_path is not None:
            def custody():
                meta = launch.regular(key_path)
                require(meta.st_uid==os.geteuid() and meta.st_nlink==1 and meta.st_size==32
                        and not meta.st_mode & 0o077, 'unsafe direct wallet signer')
                return key_path, wallet._stamp(meta)
            identity = custody()
            require(launch.local.dev_address(allocation.sponsor_public(key_path))==allowed[2],
                    'different direct wallet payer')
            secret = lambda: wallet._private_line(identity,custody)
        return wallet._execute(root,cli,argv[1:],cwd,guard,secret)
    return invoke


def last_proposal(wire):
    """Exclusive wall-clock safety stop only. Native selected time still governs acceptance."""
    from paid_direct_genesis import CONTROL_END, CARRIAGE, WIRE_SIZE, EDGE_VERSIONS, direct_wire
    version, origin, interval, count, *_, skew, sign, propagate, verify = CARRIAGE.unpack(wire[WIRE_SIZE:CONTROL_END])
    require(version in EDGE_VERSIONS and direct_wire(wire), 'expected W12 wallet calendar')
    return origin + count*interval - skew - 2*sign - 3*propagate - 2*verify


def predecessor_rule(wire):
    """Only time bounds from the manifest authenticated by direct_launch.readback."""
    from paid_direct_genesis import CONTROL_END, CARRIAGE, RESERVED_VERSION, WIRE_SIZE, carriage_wire, direct_wire
    require(direct_wire(wire) and wire[:8] in (b'MSKPDW13', b'MSKPDW14', b'MSKPDW15', b'MSKPDW16'), 'different W13 manifest')
    version,origin,interval,count,*tail = CARRIAGE.unpack(wire[WIRE_SIZE:CONTROL_END])
    rule = dict(version=version,originMs=origin,intervalMs=interval,
                slotLimit=count,order=tail[:4],faults=tail[4],quorum=tail[5],skewMs=tail[6],
                signatureMs=tail[7],propagationMs=tail[8],verificationMs=tail[9])
    require(version==RESERVED_VERSION and carriage_wire(rule)==wire[WIRE_SIZE:CONTROL_END], 'different W13 calendar')
    return rule


def _funding_calendar(native, wire):
    """A pre-P2 source split is not an installed paid service or a slot grant."""
    from paid_direct_genesis import AUTH_DEPTH, RESERVED_VERSION
    from . import direct_preflight, direct_launch, direct_fees
    if native.get('tb1CarriageVersion') != RESERVED_VERSION:
        direct_preflight.require_supply(native)
        return last_proposal(wire)
    fixed = direct_launch.readback(native,wire)
    direct_preflight.require_genesis_capacity(native)
    require(native['directRegistration']==AUTH_DEPTH and native['build']['privateIntegrationConfig'] is True
            and not set(native).intersection(('isolatedGc2','minimalGc2Activation','tb1Generation','directSupply')),
            'expected bare W13 predecessor before owner splits')
    direct_fees.check(native,fixed)
    count = predecessor_rule(wire)['slotLimit']
    # Necessary floor only. Never use this count as selected authority.
    end = last_proposal(wire)
    phases = native['tb1CarriageCapacity']['controlPhases']
    turns = 2*sum(row[2]+1 for row in phases)
    require(count-(count+3)//4 >= turns, 'insufficient W13 physical slots for two Jobs')
    return end


def _review(root, native, verification, approved_sha256, cfg, inputs):
    from . import direct_launch as launch
    plan = launch.fresh_eight_plan(verification,cfg['sourceCommit'])
    report = launch.audit(verification,ready=True)
    require(pay._same(plan,cfg['verification']) and report['session']==cfg['session']
            and report['binarySha256']==cfg['nodeBinary']['sha256']
            and len(report['tb1']['NOT_RUN'])==len(launch.GROUPS), 'different or started verification ledger')
    book = allocation.plan(root,native,**inputs)
    require(f.pin(book)==approved_sha256, 'different original owner budget')
    return book


def open_preparation(root, native, *, verification, approved_sha256, first_paid_final, started,
                     long_run_limits=None, **inputs):
    """Lock the finite funding and time windows before any W13 owner signs."""
    from tb1_paid_limits import SessionClock
    from paid_direct_genesis import RESERVED_VERSION
    from . import direct_launch as launch
    require(native['tb1CarriageVersion']==RESERVED_VERSION, 'expected a W13 predecessor')
    prepared = pay._read(root/'direct-predecessor-launch.json')
    cfg = prepared['launch']
    book = _review(root, native, verification, approved_sha256, cfg, inputs)
    require(book['launchSha256']==f.pin(prepared) and cfg['genesis']==native['genesis'],
            'different preparation owner plan')
    if 'genesisModels' in native:
        rows = native['genesisModels']
        from paid_genesis_models import job_catalog
        job_catalog(rows, fleet=long_run_limits is not None)
        require(book.get('genesisModels') == rows and 'paidPair' in book,
                'W15 must fund the exact Genesis catalog for this session')
    scope = dict(cfg,firstPaidFinal=first_paid_final)
    if 'paidPair' in book and ('continuation' in book['paidPair'] or long_run_limits is not None):
        allocation.continuation_budget(book,long_run_limits)
    if long_run_limits is not None:
        require(pay._same(book['budgetSompi'],long_run_limits['budgetSompi']), 'changed owner ceilings')
        scope['longRunLimits'] = long_run_limits
    end = _funding_deadline(native, launch.profile(root)[1])
    require(time.time_ns()//1_000_000 < end, 'expired W13 calendar')
    clock = SessionClock(verification, scope, f.pin(prepared), started, allocation_sha256=approved_sha256)
    try:
        retained(root/'direct-preparation.json',canonical(dict(clock=str(clock.root.resolve()),
                 preparationSha256=f.pin(clock.prep))))
        clock.check_allocation(f.pin(prepared), approved_sha256)
        return clock
    except BaseException:
        clock.lock.close()
        raise


def _funding_deadline(native, wire):
    from paid_direct_genesis import RESERVED_VERSION
    end = _funding_calendar(native,wire)
    if native.get('tb1CarriageVersion')==RESERVED_VERSION:
        from .direct_carriage import PERIOD
        end -= PERIOD + native['tb1CarriageCapacity']['controlPhases'][-1][1]
    return end


def fund_predecessor(root, native, *, verification, approved_sha256, guard, clock, observe=None, **inputs):
    """Parent calls this inside its guarded predecessor phase, before the P2 cut.

    On restart the same book, original deadline and pinned ledger are required.
    An ambiguous native send can only be reconciled from its original journal.
    """
    from . import direct_launch as launch
    from paid_autonomous_four import rpc
    guard()
    clock.check()
    wire = launch.profile(root)[1]
    from paid_direct_genesis import RESERVED_VERSION
    end = _funding_deadline(native,wire)
    reserved = native.get('tb1CarriageVersion')==RESERVED_VERSION
    if reserved:
        prepared = pay._read(root/'direct-predecessor-launch.json')
        predecessor = f.pin(prepared)
        require(clock.ledger == verification and pay._same(pay._read(root/'direct-preparation.json'),
                dict(clock=str(clock.root.resolve()),preparationSha256=f.pin(clock.prep))),
                'unbound owner preparation')
    preparation_until = clock.until

    def active():
        guard()
        if reserved:
            clock.check_allocation(predecessor, approved_sha256)
        clock.check()
        require(clock.operation is None and not clock.lock.closed and clock.until == preparation_until
                and time.time_ns()//1_000_000 < end, 'inactive preparation or expired W12 calendar')
        launch.space(root)
        require(0 < preparation_until-time.monotonic() <= 3000, 'outside original preparation window')
    active()
    prepared = pay._read(root/'direct-predecessor-launch.json')
    require(not reserved or f.pin(prepared)==predecessor, 'changed predecessor launch')
    cfg = prepared['launch']
    require(clock.bound['session']==cfg['session'] and clock.bound['genesis']==native['genesis'],
            'different original preparation clock')
    book = _review(root, native, verification, approved_sha256, cfg, inputs)
    review = inspect(root,prepared,book)
    retained(root/'direct-wallet-review.json',canonical(dict(review,preparationSha256=f.pin(clock.prep))))
    invoke = _invoke(root,prepared,book,active)
    while True:
        active()
        try:
            result = allocation.advance(root,native,approved_sha256=approved_sha256,rpc=rpc,
                                        guard=active,invoke=invoke,observe=observe,**inputs)
        except Pending:
            result = None
        active()
        if result is not None:
            require(result['planSha256']==approved_sha256 and result['kind'] in ('confirmed','await-selection'),
                    'unexpected owner allocation response')
            if result['kind']=='confirmed':
                require(pay._same(pay._read(root/'direct-allocation-confirmed.json'),result)
                        and len(result['receipts'])*2==len(review['paths']), 'incomplete selected owner funding')
                return result
        time.sleep(min(.5,max(0,preparation_until-time.monotonic())))


def _run_nodes(root, prepared, native, guard, fund):
    """Only the first replay process can receive the post-verification W13 clock request."""
    from .direct_launch import PORTS, local
    nodes = prepared['topology']['node']
    layout = dict(ports=[[row['ports'][name] for name in PORTS] for row in nodes], candidates=[])
    require(len(nodes)==len(prepared['specs'])==8, 'incomplete W13 fleet')
    local.free_ports(layout)
    prefix = local.node_stack_prefix()
    replay = prepared.get('kind')=='w10-p2-prefix-v1'
    receivers = [i for i,spec in enumerate(prepared['specs']) for arg in spec['argv'] if arg=='--prefix-follow']
    require(not receivers or (replay and receivers==[0]), 'unexpected prefix clock recipient')
    logs = root/('direct-prefix-run' if replay else 'direct-predecessor-run')
    logs.mkdir(mode=0o700)
    active, stopped = [], False

    def interrupt(*_):
        nonlocal stopped
        stopped = True

    def check():
        require(not stopped and not os.path.lexists(root/'STOP'), 'predecessor stopped')
        guard()
        room = shutil.disk_usage(root)
        require(room.free > max((12<<30)+(512<<20),room.total//20+9_770_922),
                'insufficient W13 preparation space')
        require(all(proc.poll() is None for proc in active), 'predecessor node exited')

    prior = {}
    try:
        for sig in (signal.SIGINT, signal.SIGTERM):
            prior[sig] = signal.signal(sig,interrupt)
        for number,spec in enumerate(prepared['specs'],1):
            check()
            with (logs/f'node-{number}.log').open('xb') as stream:
                pipe = bool(receivers) and number==1
                proc = subprocess.Popen([*prefix,*spec['argv']],cwd=spec['cwd'],env=spec['environment'],
                                        stdin=subprocess.PIPE if pipe else subprocess.DEVNULL,stdout=stream,stderr=subprocess.STDOUT,
                                        start_new_session=True)
                active.append(proc)
            retained(logs/f'node-{number}.json',canonical(dict(pid=proc.pid,specSha256=f.pin(spec))))
        if replay:
            from .direct_bootstrap import wait_replay
            callback = fund
            if receivers:
                def callback(check,peers,ids):
                    return fund(check,peers,ids,active[0].stdin)
            result = wait_replay(layout,native,check,callback)
            check()
            return result
        ids = local.connect(layout,native,check,count=8)
        check()
        retained(logs/'connected.json',canonical(dict(peers=ids,genesis=native['genesis'],
                                                       predecessorSha256=f.pin(prepared))))
        result = fund(check,ids)
        check()
        return result
    finally:
        try:
            if receivers and active and active[0].stdin and not active[0].stdin.closed:
                try:
                    active[0].stdin.close()
                except OSError:
                    pass
            exits,issues = local.stop_nodes(active,logs)
            retained(logs/'stopped.json',canonical(dict(exits=exits,issues=issues,pids=[p.pid for p in active])))
            require(not issues and exits == [0]*len(active), 'unclean predecessor shutdown')
        finally:
            for sig,handler in prior.items():
                signal.signal(sig,handler)


def run_predecessor(root, native, *, guard, verification, approved_sha256, first_paid_final, started,
                    long_run_limits=None, **inputs):
    """Fresh isolated owner stage. Parent retains the returned lock through native activation and sealing."""
    from palw_fleet_pin import observe_eight_local
    from . import direct_bootstrap
    from . import direct_launch as launch
    guard()
    prepared = pay._read(root/'direct-predecessor-launch.json')
    cfg = prepared['launch']
    # Never run a stored argument vector without reconstructing the exact isolated commands.
    current = launch.prepare(root,source_commit=cfg['sourceCommit'],node_binary=cfg['nodeBinary'],
                             cli_binary=cfg['workerBinary'],native=native,port_base=prepared['portBase'])
    current['launch'].update(session=cfg['session'],verification=cfg['verification'],topology=cfg['topology'])
    require(pay._same(current,prepared) and pay._same(launch._json(root,cfg['topology'],1<<20),current['topology']),
            'changed predecessor process or topology')
    launch.executable(first_paid_final['reader'],cfg['sourceCommit'])
    book = allocation.plan(root,native,**inputs)
    require(f.pin(book)==approved_sha256, 'unapproved owner budget')
    inspect(root,current,book)
    clock = open_preparation(root,native,verification=verification,approved_sha256=approved_sha256,
                             first_paid_final=first_paid_final,started=started,long_run_limits=long_run_limits,**inputs)
    try:
        predecessor = f.pin(current)
        end = _funding_deadline(native,launch.profile(root)[1])

        def active():
            guard()
            clock.check_allocation(predecessor,approved_sha256)
            require(time.time_ns()//1_000_000 < end, 'expired W13 calendar')

        def fund(check,ids):
            checkpoint = {}

            def observe(peers, sink, receipts):
                check()
                result = observe_eight_local(peers,sink)
                point = result['checkpoint']
                require([n['peer'] for n in result['nodes']]==ids and all(n['sink']==sink for n in result['nodes'])
                        and point['block']==sink!=native['genesis'] and point['genesis']==native['genesis']
                        and point['params']==native['consensusParamsId'] and point['schedule']==native['consensusScheduleId'],
                        'different W13 owner checkpoint')
                journals = direct_bootstrap.journal_rows(root,book,receipts)
                bodies = direct_bootstrap.capture(root,peers[0],point,receipts,check)
                checkpoint.update(result,journalsSha256=f.pin(journals),bodies=bodies)

            paid = fund_predecessor(root,native,verification=verification,approved_sha256=approved_sha256,
                                    guard=check,clock=clock,observe=observe,**inputs)
            require(checkpoint and paid['kind']=='confirmed', 'missing eight-node owner checkpoint')
            return dict(confirmationSha256=f.pin(paid),preparationSha256=f.pin(clock.prep),**checkpoint)

        active()
        for i in range(1,5):
            (root/f'node-{i}'/'predecessor-openings').mkdir(mode=0o700)
        report = _run_nodes(root,current,native,active,fund)
        active()
        retained(root/'direct-predecessor-checkpoint.json',canonical(report))
        confirmation = pay._read(root/'direct-allocation-confirmed.json',4<<20)
        direct_bootstrap.owner_sources(root,current,report,book,confirmation,active)
        return clock,report
    except BaseException:
        clock.lock.close()
        raise

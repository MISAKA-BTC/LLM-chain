"""Join four readers, then restart all eight at the accepted final split. No clock advance."""
from contextlib import ExitStack, closing, contextmanager
from hashlib import sha256
import errno
import os
import subprocess
import time

from paid_devnet_resume import read_view
from testnet12_mad2_payments import canonical, private_directory, retained
from testnet12_tb1_trial_limits import TOTAL_SECONDS
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_runtime import eight_ports, single_writer, bind_nodes
from testnet12_tb1_edge_source import settings, source, check_retention
from testnet12_tb1_trial_progress import document, sample
import testnet12_tb1_trial_local as local


def inventory(root, pin):
    raw = local.read(root/'funded-plan.json',private=True)
    require(sha256(raw).hexdigest()==pin,'different signed split plan')
    rows = local.decode(raw)['candidates']
    outputs = {}
    for i,row in enumerate(rows):
        tx = row['split']['transaction']
        require(row['bond']==i and len(tx['outputs'])==(16,16,16,16,27,26,29,29)[i],'wrong split shape')
        for j,out in enumerate(tx['outputs']):
            outputs[tx['verboseData']['transactionId']+':'+str(j)] = (out['value'],out['scriptPublicKey'])
    require(len(outputs)==175 and sum(v for v,_ in outputs.values())==8*10**10-8*10**6-4*652062,
            'incomplete split inventory')
    return outputs


def verify_coins(peer, ref, expected):
    observed = []
    for offset in range(0,len(expected),64):
        points = list(expected)[offset:offset+64]
        reply = peer.call('getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=points))
        require(reply['available'] is True and reply['sink']==ref['sink'] and reply['virtualDaa']==ref['virtual']
                and [c['outpoint'] for c in reply['outpoints']]==points,'different observer branch')
        for c in reply['outpoints']:
            require(c['present'] is True and c['isCoinbase'] is False and 0<c['blockDaaScore']<=ref['virtual']
                    and expected[c['outpoint']]==(c['amount'],format(c['scriptVersion'],'04x')+c['scriptHex']),
                    'wrong selected split')
        observed.extend(reply['outpoints'])
    return observed


def join(root,cfg,wire,n,ref,expected,guard,previous,check_policy):
    deadline = time.monotonic()+240
    def check():
        guard()
        require(time.monotonic()<deadline,'observer sync deadline')
    with ExitStack() as stack:
        peers = []
        for i in range(8):
            while True:
                check()
                try:
                    peers.append(stack.enter_context(closing(local.peer(cfg,i))))
                    break
                except (ConnectionError,TimeoutError):
                    time.sleep(.4)
        ids = [local.identity(p,n) for p in peers]
        require(len(set(ids))==8 and ids[:len(previous)]==previous,'wrong observer identities')
        for p in peers[1:]:
            links = [item['id'] for item in p.call('getConnectedPeerInfo',{})['peerInfo']]
            require(links in ([],ids[:1]),'foreign observer')
            if not links:
                p.call('addPeer',dict(peerAddress=dict(ip=local.HOST,port=cfg['ports'][0][0]),isPermanent=True))
        def observe():
            return [sample(p,n,ids,i) for i,p in enumerate(peers)]
        while True:
            check()
            scores = [p.call('getBlockDagInfo',{}) for p in peers]
            if all(d['virtualDaaScore']==ref['virtual'] and d['sink']==ref['sink'] for d in scores):
                first = observe()
                if all(sync and good and s==ref for _,sync,s,good in first):
                    break
            time.sleep(.5)
        key = wire[local.holders.PLAN_START:local.holders.PLAN_START+local.holders.PLAN_LEN].hex()
        views = [read_view(p,'tb1-committee',key) for p in peers]
        require(views.count(views[0])==8 and views[0]['selectedTip']==ref['sink']
                and views[0]['initialRecovery']['state']=='authorized'
                and views[0]['currentGeneration']['keysRegistered']==4,'different TB1 committee')
        splits = [verify_coins(p,ref,expected) for p in peers]
        from smol_admission_carriers import point
        coins = [sorted(p.call('getUtxosByAddresses',dict(addresses=cfg['addresses']))['entries'],
                        key=lambda c:point(c['outpoint'])) for p in peers]
        report = dict(peers=ids,row=ref,view=views[0],coins=coins[0],splits=splits[0],epochs=[s[0] for s in first])
        if check_policy:
            from testnet12_tb1_service_payments import paid_opening_policy
            policy = paid_opening_policy(peers, ref, n['genesis'], 8)
            require(canonical(policy) == canonical(document(root/'opening.json').get('coinbaseSpendPolicy')),
                    'changed paid opening policy')
            report['coinbaseSpendPolicy'] = policy
        check()
        require(splits.count(splits[0])==8 and coins.count(coins[0])==8 and first==observe(),'inconsistent restart balances')
        return report


def await_restart_ports(cfg, guard, *, clock=time.monotonic, sleep=time.sleep):
    """After both shutdown receipts, retry only a busy port, never force reuse."""
    until = clock() + 65
    attempts = 0
    while True:
        guard()
        try:
            local.free_ports(cfg)  # One fresh, exclusive bind of the entire set.
        except OSError as error:
            if error.errno != errno.EADDRINUSE:
                raise
            remaining = until - clock()
            if remaining <= 0:
                raise
            sleep(min(remaining, .5))
            attempts += 1
            continue
        guard()
        return attempts


@contextmanager
def observers(root, *, extra_base, funded_sha256, watch, restart, source_turns=False, verification=None):
    """First call while the initial four run. Second call after clean shutdown and key installation."""
    require(__debug__ and watch.root==root and watch.guard() is True and watch.authority.check_setup(),
            'missing preparation authority')
    cfg,wire,n = local.load_session(root,launch=True)
    cfg = eight_ports(cfg,extra_base)
    initial = document(root/'connected.json')
    ref = document(root/'standby/accepted-7.json')['child']
    require(document(root/'standby/inventory.json')['row']==ref and initial['genesis']==n['genesis'],
            'different final split')
    expected = inventory(root,funded_sha256)
    require(type(source_turns) is bool and (not source_turns or restart), 'invalid source handoff mode')
    from testnet12_tb1_edge_worker.scope import PAIRED, FIRST_MODE, AWARD
    first = restart and os.getenv('RETRY_SCOPE') == FIRST_MODE
    check_policy = os.getenv('RETRY_SCOPE') in (PAIRED,AWARD)
    require((restart and os.getenv('RETRY_SCOPE') in (PAIRED,AWARD))==source_turns
            and (source_turns or first or verification is None),'different paired source profile')
    if first:
        from testnet12_tb1_first_inventory import restart_binding
        binding = restart_binding(verification, root, n)
        require(TOTAL_SECONDS == 7200 and time.monotonic() < watch.authority.started+3000,
                'expired first preparation')
    elif source_turns:
        from testnet12_tb1_edge_worker.paired_parent import require_profile
        from testnet12_tb1_trial_source import verification_binding
        require_profile()
        binding = verification_binding(verification,root,n['genesis'],cfg['build']['commit'])
        require(TOTAL_SECONDS<=7200 and time.monotonic()<watch.authority.started+3000,
                'expired preparation or unsupported private scope')
    if source_turns:
        gate = root/'run/floor-parent'
        require(not any(gate.parent.glob('floor-parent*')), 'prior floor turn requires reconciliation')
    launch = source(root,funded_sha256)
    if source_turns:
        launch['floorParent'] = str(gate)
        if first:
            launch['initialScope'] = FIRST_MODE
    origin = initial['originMs']
    stamp = document(root/'run/clock')
    end = watch.authority.started+TOTAL_SECONDS
    logs = root/('runtime' if restart else 'readers')
    logs.mkdir(mode=0o700)
    active = []
    try:
        with single_writer(root/'run') as lock:
            def guard():
                lock()
                if source_turns or first:
                    require(time.monotonic()<watch.authority.started+3000, 'preparation expired')
                local.space(root)
                require(watch.guard() is True and watch.authority.check_setup() and time.monotonic()<end-45
                        and not os.path.lexists(root/'run/heartbeat-permit.json')
                        and not os.path.lexists(root/'run/heartbeat-permit.submitted-child.tmp')
                        and document(root/'run/clock')==stamp and all(p.poll() is None for p in active),
                        'clock moved or interrupted observer')
            guard()
            if restart:
                require(document(root/'stopped.json')==dict(connected=True,exits=[0]*4)
                        and document(root/'readers/stopped.json')==dict(exits=[0]*4,issues=[])
                        and (root/'run/heartbeat-permit.submitted-child').read_bytes().hex()==ref['parent']+ref['sink'],
                        'unconfirmed initial shutdown')
                check_retention(root/'node-1/db',record=logs/'retention-room.json')
                install(root,cfg,wire,n,ref,stamp)
                retries = await_restart_ports(cfg,guard)
                retained(logs/'port-check.json',canonical(dict(retries=retries,qualification=False)))
            else:
                require(not os.path.lexists(root/'stopped.json'),'original fleet exited')
                local.free_ports(dict(ports=cfg['ports'][4:],candidates=cfg['candidates']))
            for i in range(0 if restart else 4,8):
                guard()
                home = root/f'node-{i+1}'
                if not restart:
                    home.mkdir(mode=0o700,exist_ok=True)
                private_directory(home)
                args,env = settings(root,cfg,i,origin,launch) if restart else local.launch_settings(root,cfg,i,origin)
                with (logs/f'node-{i+1}.log').open('xb') as out:
                    p = subprocess.Popen(local.node_stack_prefix()+args,cwd=home,env=env,start_new_session=True,
                                         stdin=subprocess.DEVNULL,stdout=out,stderr=subprocess.STDOUT)
                    active.append(p)
                retained(logs/f'node-{i+1}.json',canonical(dict(pid=p.pid,argv=args)))
            report = join(root,cfg,wire,n,ref,expected,guard,[] if restart else initial['peers'],check_policy)
            report.update(origin=origin,initial=stamp)
            retained(logs/'observer-report.json',canonical(report))
            if restart:
                old = document(root/'readers/observer-report.json')
                if check_policy:
                    require(canonical(report['coinbaseSpendPolicy']) == canonical(old['coinbaseSpendPolicy']),
                            'changed coinbase policy on restart')
                require(all(report[k]==old[k] for k in ('view','row','coins','splits','origin','initial')),'changed after restart')
                record = dict(pids=[p.pid for p in active],end=end,peers=report['peers'],
                              verified=sha256(canonical(report)).hexdigest())
                if source_turns:
                    record.update(sourceTurns=True,verification=binding)
                if first:
                    require(restart_binding(verification,root,n) == binding, 'changed first plan on restart')
                    record.update(initialScope=FIRST_MODE,verification=binding)
                bind_nodes(root,record,extra_base,report,funded_sha256=funded_sha256)
                retained(logs/'active.json',canonical(record))
            guard()
        yield report
    finally:
        exits,issues = local.stop_nodes(active,logs)
        retained(logs/'stopped.json',canonical(dict(exits=exits,issues=issues)))
        require(not issues and exits==[0]*len(active),'unclean observer shutdown')


def install(root,cfg,wire,n,ref,stamp):
    """Install the verified owner copies under service locks, only after eight-reader agreement."""
    import fcntl
    import stat
    import testnet12_tb1_continuous_setup as setup
    from testnet12_tb1_edge_float import sponsor_public
    report = document(root/'readers/observer-report.json')
    approved = document(root/'verify/verify.json')
    require(report['initial']==stamp and report['row']==ref and len(set(report['peers']))==8
            and approved['genesis']==n['genesis'] and approved['network']=='devnet-1'
            and approved['successors']==6 and approved['allSignaturesVerified'] is True,'wrong approval')
    routes = document(root/'holder-0'/setup.ROUTES)['endpoints']
    require(len(routes)==8 and set(routes.values())=={'127.0.0.1:'+str(c['port']) for c in cfg['candidates']},
            'foreign service addresses')
    with ExitStack() as stack:
        copies = []
        for i,c in enumerate(cfg['candidates']):
            holder = root/f'holder-{i}'
            private_directory(holder)
            private_directory(root/f'node-{i+1}/db')
            path = holder/'.holder-service.lock'
            fd = os.open(path,os.O_RDWR|os.O_NOFOLLOW|os.O_CREAT|os.O_NONBLOCK,0o600)
            stack.callback(os.close,fd)
            info = os.fstat(fd)
            require(stat.S_ISREG(info.st_mode) and info.st_uid==os.geteuid() and info.st_nlink==1
                    and not info.st_mode & 0o077,'wrong service lock')
            fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB)
            route = document(holder/setup.ROUTES)
            require(route['listen']=='127.0.0.1:'+str(c['port']) and route['endpoints']==routes
                    and not any(os.path.lexists(holder/name) for name in (*setup.STOPS,setup.PIN,'ready-fees.json',
                                'initial-successor-schedule.borsh')) and not list(holder.glob('autonomous-reservation-*')),
                    'wrong holder or existing activity')
            for kind in (setup.DUTY,setup.POLICY,setup.CONTINUE):
                rec = document(root/(f'duty-proof-{i}.json' if kind==setup.DUTY else f'{kind}-receipt-{i}.json'))
                require(rec['authority']==approved['authorities'][str(i)][kind]
                        and sha256(setup.read(holder/setup.FILES[kind],private=True)).hexdigest()==rec['signed'],
                        'changed authority')
            owner = root/f'node-{1+i%4}/keys/bond-{i}-owner.seed'
            off = local.holders.BOND_START+2*i*local.holders.KEY_WIDTH
            key = wire[off:off+local.holders.KEY_WIDTH]
            require(sponsor_public(owner)==key,'unregistered holder key')
            for name in ('resident-duty-owner-87.seed','ready-fee.seed'):
                dest = holder/name
                require(not os.path.lexists(dest) or sponsor_public(dest)==key,'unknown service key')
                copies.append((dest,owner,key))
        for dest,owner,key in copies:
            with os.fdopen(os.open(owner,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK),'rb') as stream:
                seed = stream.read(33)
            require(len(seed)==32 and sponsor_public(owner)==key,'changed owner key')
            retained(dest,seed)
            require(sponsor_public(dest)==key,'changed installed key')

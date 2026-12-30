"""In-memory handoff for the isolated edge profile. No signing or process launch."""
from .scope import layout, SETUP_PAYERS, ONE, FIRST
from copy import deepcopy
import fcntl
from hashlib import sha256
import math
import os
from pathlib import Path
import stat
import time

from . import paid_runtime as runtime
provider = runtime.transition.provider
funding = provider.funding
w = runtime.w
from testnet12_public_fence_preflight import require, digest64
same, parse = runtime.same, runtime.parse
STATIC = frozenset(('root', 'candidate', 'native', 'topology', 'plan', 'source', 'keys',
                    'worker_wallets', 'nonces', 'panel_archive', 'clock', 'post'))


def worker_ports(argv, ports):
    """Map each private node's pinned listener order to the launcher's named ports."""
    from testnet12_tb1_trial_local import LISTENERS
    names = ('p2p', 'borsh', 'json', 'grpc', 'evm')
    require(len(ports) == len(names) and all(type(p) is int and 1024 <= p <= 65535 for p in ports)
            and len(set(ports)) == len(ports), 'invalid paid listener allocation')
    for flag, port in zip(LISTENERS, ports, strict=True):
        require([arg for arg in argv if arg.split('=', 1)[0] == '--'+flag]
                == [f'--{flag}=127.0.0.1:{port}'], 'paid listener differs from live node')
    return dict(zip(names, ports, strict=True))


def launch_identity(base, native, profile, origin, *, ordered=False):
    """Complete the private launch before hashing the approval, never at worker start."""
    require(type(ordered) is bool, 'invalid launch mode')
    if ordered:
        require(origin is None and base['clock'] == {'mode':'wall'}, 'ordered launch requires ordinary clock')
        clock = dict(mode='wall')
    else:
        require(type(origin) is int and origin > 0 and base['clock']['mode'] == 'accelerated'
                and same(base['clock'].get('originMs',origin), origin), 'conflicting launch identity')
        clock = dict(base['clock'],originMs=origin)
    require(profile[0] == native['network'] == 'devnet-1'
            and native['genesis'] == base['genesis']
            and native['build']['sourceCommit'] == base['sourceCommit']
            and native['manifestSha256'] == profile[2]
            and base['workers'] == [], 'unbound isolated launch')
    pins = {k: native[k] for k in ('manifestSha256', 'consensusParamsId', 'consensusScheduleId')}
    require(all(base.get(k, v) == v for k, v in pins.items()), 'conflicting launch identity')
    return dict(base, **pins, clock=clock)


def _checkpoint(p, report, pin):
    """Reconcile the already sealed allocation, including all 49 original receipts."""
    confirmed = report['confirmed']
    peers = p['peers']
    rows = p['chain']['requirements']
    require(funding.pin(report) == pin and report['planSha256'] == funding.pin(p)
            and report['status'] == 'CONFIRMED' and all(report[k] is False for k in funding.SAFE)
            and p['identity']['sourceCommit'] == provider.COMMIT
            and p['identity']['network'] == 'devnet-1' and len(set(peers)) == len(peers) == 8
            and confirmed['nodes'] == peers[:4] and confirmed['genesis'] == p['identity']['genesis']
            and digest64(report['block']) and confirmed['block'] == report['block'] == report['receipts'][-1]['acceptingBlock']
            and len(report['views']) == 4 and len(rows) == len(confirmed['outputs']) == len(report['receipts']) == 49
            and [r['label'] for r in rows] == p['chain']['purposes'] and len(set(p['chain']['purposes'])) == 49
            and [r['stage'] for r in rows[:9]] == ['modelBinding', *provider.FEES]
            and {r['stage'] for r in rows[9:]} == set(w.STAGES), 'wrong original funding checkpoint')
    expected = {}
    last = 0
    for row, output, receipt in zip(rows, confirmed['outputs'], report['receipts'], strict=True):
        key = funding.point(output)
        daa = w.integer(receipt['acceptingDaa'], 'accepted DAA', 1)
        require(key == (receipt['transactionId'], 0) and key not in expected
                and row['label'] == receipt['label'] == output['label'] == output['sourceLabel']
                and output['purpose'] == row['stage'] and output['address'] == row['address']
                and w.integer(output['amountSompi'], 'funded', 1) == row['allocationTargetSompi']
                and 0 < row['feeCapSompi'] < row['allocationTargetSompi']
                and digest64(receipt['acceptingBlock']) and last <= daa < 732,
                'changed payer, amount, order, receipt or fee cap')
        expected[key] = funding.coin(*key, output['amountSompi'], output['address'], daa)
        last = daa
    require(set(map(tuple, p['protected'])).isdisjoint(expected)
            and funding.point(report['remaining']['outpoint']) == (report['receipts'][-1]['transactionId'], 1)
            and funding.point(p['root']['outpoint']) not in expected
            and 0 < w.integer(report['feeSompi'], 'split fee') <= p['chain']['maximumSplitFeeSompi']
            and p['root']['utxoEntry']['amount'] == sum(x['amountSompi'] for x in confirmed['outputs'])
                + report['feeSompi'] + report['remaining']['utxoEntry']['amount'],
            'protected inventory or unbalanced split')
    for view in report['views']:
        indexed = {funding.point(coin['outpoint']): coin for coin in view}
        require(len(view) == len(indexed) == 49 and indexed.keys() == expected.keys()
                and all(same(indexed[k], coin) for k, coin in expected.items()),
                'missing, duplicated or inconsistent original UTXO')
    return {funding.point(row): expected[funding.point(row)] for row in confirmed['outputs'][7:]}


def _check_source(static, manifest, raw, launch, p):
    c, n, plan = static['candidate'], static['native'], static['plan']
    source = static['source']
    genesis = c['genesis']
    ordered = plan.get('observation') == FIRST
    if ordered:
        from .job_plan import derive
        from .ordered_preflight import estimate
        from testnet12_tb1_trial_progress import read
        require(launch['clock'] == {'mode':'wall'} and type(manifest) is bytes
                and manifest.startswith((b'MSKPDV09',b'MSKPDW09'))
                and source.get('selectedSeries') is True and raw == w.encode(plan),
                'ordered pair requires the original ordinary launch')
        estimate(n)
        expected = derive(n,source,read(Path(static['root'])/'economics.json',private=True),first_window=True)
        require(same(list(expected),[plan,static['clock'],static['post']]),'ordered contract differs')
    else:
        require('selectedSeries' not in source and launch['clock']['mode'] == 'accelerated',
                'wrong plan, source or private launch')
    require(type(raw) is bytes and same(parse(raw), plan) and sha256(raw).hexdigest() == c['approvedPlanSha256']
            and type(manifest) is bytes and manifest.startswith((b'MSKPDV02', b'MSKPDV09', b'MSKPDW02', b'MSKPDW09'))
            and sha256(manifest).hexdigest() == n['manifestSha256'] == c['profile'][2]
            == plan['manifestSha256'] == p['manifestSha256']
            and digest64(genesis) and genesis == n['genesis'] == launch['genesis'] == source['genesis']
            == plan['genesis'] == static['keys']['genesis']
            and p['identity'] == dict(network='devnet-1', genesis=genesis, sourceCommit=provider.COMMIT,
                                      consensusParamsId=c['params'], consensusScheduleId=c['schedule'])
            and plan['consensusParams'] == c['params'] and plan['consensusSchedule'] == c['schedule']
            and provider.COMMIT == c['sourceCommit'] == launch['sourceCommit']
            and n['build']['privateIntegrationClock'] is True
            and not launch.get('workers') and launch['sourceProducer'] == 0
            and launch['nodeBinary'] == c['nodeBinary'] and launch['workerBinary'] == c['cliBinary']
            and launch['tb1Generation'] == c['tb1Generation']
            and '--palw-produce' in static['topology']['node'][0]['argv'], 'wrong plan, source or private launch')
    # A new session must bind its shared ceiling and the actual split cost
    # before a Runtime can consume the one-use approval.
    if 'firstExecV4Daa' in n['tb1Generation']:
        # Reject incomplete manifests before the model and TB1 drive consumes
        # the original setup window. This never replaces native launch.prepare.
        origin = None if ordered else w.launch.read(Path(static['root'])/'connected.json')['originMs']
        require(same(launch, launch_identity(launch, n, c['profile'], origin, ordered=ordered)),
                'incomplete initial worker manifest')
        flags, metadata = w.launch.generation_pin(launch['tb1Generation'], genesis)
        w.launch.check_generation_metadata(n, metadata)
        seen = set()
        for node in static['topology']['node']:
            w.launch.check_generation_argv(node['argv'], flags)
            ports = node['ports']
            values = [ports.get(k) for k in ('p2p','borsh','json','grpc','evm')]
            require(ports == worker_ports(node['argv'], values) and seen.isdisjoint(values),
                    'reused or altered private listeners')
            seen.update(values)
    current = manifest.startswith((b'MSKPDV09', b'MSKPDW09'))
    if layout(plan) == ONE:
        from .first_window import active_at
        require(current and active_at(n) is not None, 'single Final requires activated private EXEC')
        require(raw == w.encode(plan), 'first worker requires exact approved plan bytes')
    require(not current or 'maximumRequestsTotal' in plan, 'missing shared request limit')
    if current or 'fundingSplitFeeUpperBound' in plan['money']:
        require(same(plan['money'].get('fundingSplitFeeUpperBound'), p['chain']['maximumSplitFeeSompi']),
                'different split fee ceiling')
    runtime.budget(plan)
    for i in range(8):
        w.arg_prefix(c, n, static['topology'], i)
    root = Path(static['root'])
    commands = [] if ordered else [launch['clock']['command']]
    for name in [launch['sourceDirectory'], *commands, *(j['job'] for j in source['jobs'])]:
        require(Path(w.absolute(name)).is_relative_to(root), 'cross-session worker input')
    require(len(static['nonces']) == len(set(static['nonces'])) == layout(plan).jobs
            and all(type(x) is bytes and len(x) == 32 for x in static['nonces'])
            and len(source['jobs']) == len({item['sha256'] for item in source['jobs']}) == layout(plan).jobs
            and len({item['job'] for item in source['jobs']}) == layout(plan).jobs, 'different jobs or repeated nonce')
    for auth, item in zip(plan['jobs'], source['jobs'], strict=True):
        geometry = item['geometry']
        require(geometry['genesis'] == genesis and geometry['class'] == plan['model']['classId']
                and geometry['jobTokenIds'] == auth['inputTokens'] and geometry['decodeLimit'] == auth['decodeLimit']
                and sorted(auth['eligiblePanel']) == [1, 2, 3] and auth['producer'] not in (1, 2, 3),
                'job geometry, class or eligible seats differ')


def protected_inventory(p):
    # Original split roots, distinct from the 128 live rolling ROLE outpoints.
    roots = set(map(tuple, p['protected']))
    require(len(p['protected']) == len(roots) == 174, 'missing or reused protected output')
    funding.protected_roots(roots, p['root']['outpoint']['transactionId'])
    return roots


def _inventory(static, manifest, model_rows, verified_public, p, report, coins):
    """Derive only the original reservation tuples. No fictional G5 roles or auxiliary state."""
    plan, n = static['plan'], static['native']
    root = Path(static['root'])
    holders = static['keys']['holders']
    by_bond = {funding.point(h['bond']): h for h in holders}
    require(len(holders) == 8 and set(by_bond) == {(n['premineTxid'], i) for i in range(8)},
            'missing or repeated genesis bond')
    keys = [manifest[provider.BOND_START+i*provider.KEY_WIDTH:provider.BOND_START+(i+1)*provider.KEY_WIDTH]
            for i in range(16)]
    owners = [job['producer'] for job in plan['jobs']]
    split_owners = [o for o,_ in SETUP_PAYERS] if layout(plan) == ONE else owners
    holders_by_slot = [by_bond[n['premineTxid'], i] for i in range(8)]
    for i, holder in enumerate(holders_by_slot):
        require(holder['ownerAddress'] == provider.dev_address(keys[2*i]), 'wrong public holder address')
        for k in ('ownerKey','operatorKey'):
            require(Path(w.absolute(holder[k])).is_relative_to(root), 'foreign holder metadata')
    static['public_owners'] = {i: keys[2*i].hex() for i in owners}
    static['panel_actors'] = {i: provider.actor(keys[2*i+1]) for i in (1, 2, 3)}
    wallets = static['worker_wallets']
    for wallet in wallets:
        require(Path(w.absolute(wallet['payerKeyFile'])).is_relative_to(root), 'foreign payer metadata')
    worker = w.unique(w.setup_requirements(plan, wallets, funding.treasury.worker_amounts(split_owners),
                                            holders=holders), 'label')
    terms = p['chain']['requirements']
    ordered = [worker[r['label']] for r in terms[9:]]
    roles = protected_inventory(p)
    rebuilt = funding.treasury.unsigned_chain(p['root'], roles, holders_by_slot[0]['ownerAddress'],
                                               model_rows, ordered, split_owners)
    require(same(rebuilt, p['chain']), 'funding plan differs from reviewed job and model costs')
    static['protected'] = [funding.out(*k) for k in sorted(roles)]
    static['requirements'] = dict(genesis=n['genesis'], requirements=ordered,
        protectedOutpoints=[deepcopy(p['root']['outpoint']), deepcopy(report['remaining']['outpoint'])])
    reserved = roles | set(by_bond) | {funding.point(x) for x in static['requirements']['protectedOutpoints']}
    require(reserved.isdisjoint(coins), 'worker conflicts with role, genesis or change')
    outputs = w.unique(report['confirmed']['outputs'], 'label')
    bindings = {}
    for job, stage, index, label in w.labels(plan['jobs']):
        row = worker[label]
        key = funding.point(outputs[label])
        bindings[key] = (job['slot'], stage, index, row['feeCapSompi'], row['allocationTargetSompi'], row['payerKeyFile'])
    payer = w.unique(wallets, 'role')['paid-workers-0']
    path = payer['payerKeyFile']
    stages = w.unique(model_rows, 'stage')
    require(len(stages) == 8 and stages['committeeEnrollment']['address'] == p['payer']
            == provider.dev_address(manifest[provider.BOND_START-provider.KEY_WIDTH:provider.BOND_START])
            and all(row['address'] == payer['payerAddress'] and row.get('payerKeyFile', path) == path
                    for k, row in stages.items() if k != 'committeeEnrollment')
            and all(x[-1] != path for x in bindings.values())
            and all(v is payer or (v['payerKeyFile'] != path and v['payerAddress'] != payer['payerAddress'])
                    for v in wallets), 'provider payer or enrollment differs')
    panel = {}
    for i, stage in enumerate(provider.CLOSE[:layout(plan).jobs]):
        row = stages[stage]
        key = funding.point(outputs[row['label']])
        script = coins[key]['utxoEntry']['scriptPublicKey']
        require(provider.estimate(script)[2] <= row['feeCapSompi'] == plan['feeLimits']['maxProviderCloseFeeEach']
                and row['allocationTargetSompi'] == provider.AMOUNT, 'wrong provider fee')
        provider._operator(static, manifest, verified_public, dict(payer_seed=path, output=dict(scriptPublicKey=script)))
        panel[key] = (i, 'providerClose', 0, row['feeCapSompi'], row['allocationTargetSompi'], path)
    shape = layout(plan)
    active = bindings.keys() | panel.keys()
    require(len(bindings) == shape.fees and len(panel) == shape.jobs and len(active)==shape.inputs
            and active <= coins.keys() and sum(x[4] for x in bindings.values()) == shape.amount(plan['money']),
            'incomplete fee inventory')
    if shape == ONE:
        omitted = coins.keys() - active
        require(len(omitted) == 21, 'unexpected spare account')
        static['requirements']['protectedOutpoints'].extend(funding.out(*k) for k in sorted(omitted))
        static['requirements']['requirements'] = [r for r in ordered if r['owner'] == 6]
    return bindings, panel


def connection(*, point, report_pin, report, funding_plan, started, plan_bytes, static, manifest,
               launch_base, final_node, model_rows, verified_public, observe, selected_committee,
               requests, funds, outer_guard):
    """Return (bridge, owner). Parent alone supplies the independent approval and consumes it."""
    require(set(static) == STATIC and not runtime.transition.DYNAMIC.intersection(static)
            and type(started) in (int,float) and math.isfinite(started)
            and 0 < started <= time.monotonic() < started + runtime.SETUP_SECONDS
            and type(final_node) is int and 0 <= final_node < 8
            and all(callable(fn) for fn in (observe, selected_committee, requests, funds, outer_guard))
            and outer_guard() is True, 'missing monitor, stale start or preloaded live state')
    static, launch_base, p, report, models, public = deepcopy(
        (static, launch_base, funding_plan, report, model_rows, verified_public))
    coins = _checkpoint(p, report, report_pin)
    require(digest64(point['sink']) and point['sink'] != report['block']
            and report['receipts'][-1]['acceptingDaa'] <= w.integer(point['daa'], 'assignment child') < 732,
            'handoff not at the early capital child')
    _check_source(static, manifest, plan_bytes, launch_base, p)
    bindings, panel = _inventory(static, manifest, models, public, p, report, coins)
    if layout(static['plan']) == ONE:
        from testnet12_tb1_first_inventory import check_worker
        check_worker(static, p, report, point['daa'], coins, bindings, panel)
    bridge = dict(static=static, launch_base=launch_base, final_node=final_node, model_rows=models,
                  panel=panel, verified_public=public, cwd=Path(static['root']), funding_plan=p,
                  report=report, report_pin=report_pin, observe=observe, selected_committee=selected_committee)
    owner = dict(started=started, candidate=deepcopy(static['candidate']), plan_bytes=plan_bytes,
                 bindings=bindings, panel=deepcopy(panel), protected=deepcopy(static['protected']),
                 requests=requests, funds=funds, outer_guard=outer_guard)
    count = requests()
    require(type(count) is int and count == 0 and outer_guard() is True
            and started <= time.monotonic() < started + runtime.SETUP_SECONDS, 'nonfresh or expired worker inputs')
    return bridge, owner


class FeeViews:
    """Supervisor.funds(point, keys) with fresh, coincident eight-peer UTXO reads."""

    def __init__(self, fleet, funding_plan, report, report_pin):
        self.expected = _checkpoint(funding_plan, report, report_pin)
        self.fleet = fleet
        self.ids = tuple(funding_plan['peers'])
        self.peers = tuple(fleet.peers)
        self.identity = deepcopy(funding_plan['identity'])
        self._failed = False
        require(len(self.peers) == len(set(map(id, self.peers))) == 8, 'duplicate observers')

    def _selected(self, point):
        f = self.fleet
        require(tuple(f.ids) == self.ids and len(f.peers) == len(self.peers)
                and all(a is b for a,b in zip(f.peers, self.peers, strict=True))
                and all(f.after[k] == v for k,v in self.identity.items() if k != 'sourceCommit')
                and f.after['build']['sourceCommit'] == self.identity['sourceCommit']
                and f.fleet(synced=True) == point and same(list(f.epochs), [0]*8), 'different live fleet or tip')

    def __call__(self, point, keys):
        require(not self._failed, 'coin observer sealed')
        self._failed = True
        self._selected(point)
        needed = {key:self.expected[key] for key in keys}
        require(0 < len(needed) == len(keys), 'missing or repeated fee observation')
        addresses = sorted({row['address'] for row in needed.values()})

        def one(peer):
            # A carrier being reviewed may itself be in the pool. This check is
            # for the selected UTXO, not blanket authorization of a pending spend.
            data = peer.call('getUtxosByAddresses', dict(addresses=addresses))['entries']
            selected = {}
            for entry in data:
                key = funding.point(entry['outpoint'])
                if key in needed:
                    require(key not in selected and same(entry, needed[key]),
                            'duplicate or changed selected payment')
                    selected[key] = deepcopy(entry)
            require(selected.keys() == needed.keys(), 'missing or spent selected payment')
            return [selected[k] for k in keys]

        observations = self.fleet._all(one)
        self._selected(point)
        require(len(observations) == 8 and all(same(x, observations[0]) for x in observations),
                'unconfirmed observer responses')
        self._failed = False
        return dict(zip(self.ids[:4], observations[:4], strict=True))


class RequestCount:
    """Count the Rust writer's durable shared grants, including interrupted offers."""

    def __init__(self, root, source_directory, genesis):
        self.path = Path(source_directory)
        root = Path(root)
        runtime.private(root)
        require(self.path != root and self.path.is_relative_to(root) and digest64(genesis), 'foreign request directory')
        self.genesis = genesis
        self.identity = self._directory()
        self.names = tuple(f'.session-{genesis}-{i}.json' for i in range(3))
        self.records = ()
        self.failed = False

    def _directory(self):
        runtime.private(self.path)
        info = self.path.lstat()
        return info.st_dev, info.st_ino

    def _request(self, fd, name):
        flags = os.O_NOFOLLOW | os.O_NONBLOCK | os.O_RDONLY
        with os.fdopen(os.open(name, flags, dir_fd=fd), 'rb') as stream:
            s = os.fstat(stream.fileno())
            require(stat.S_ISREG(s.st_mode) and s.st_nlink == 1 and s.st_uid == os.geteuid()
                    and not s.st_mode & 0o077 and 0 < s.st_size <= 4096, 'unsafe request record')
            raw = stream.read(4097)
        end = os.stat(name, dir_fd=fd, follow_symlinks=False)
        stamp = lambda x: (x.st_dev, x.st_ino, x.st_ctime_ns, x.st_mtime_ns, x.st_size)
        require(stamp(s) == stamp(end) and len(raw) == s.st_size, 'unstable request record')
        row = parse(raw)
        require(set(row) == {'parent','extraData'} and digest64(row['parent'])
                and type(row['extraData']) is str and row['extraData'], 'malformed shared request')
        return stamp(s), sha256(raw).hexdigest()

    def __call__(self):
        require(not self.failed, 'request observer sealed')
        self.failed = True
        fd = os.open(self.path, os.O_NOFOLLOW | os.O_DIRECTORY | os.O_RDONLY)
        try:
            # Match selected_award.rs::try_offer. Never wait indefinitely or
            # infer zero from a busy writer or an unreadable/incomplete grant.
            for attempt in range(11):
                try:
                    fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    if attempt == 10:
                        raise
                    time.sleep(.01)
            s = os.fstat(fd)
            require(self._directory() == self.identity == (s.st_dev, s.st_ino), 'replaced source directory')
            names = {name for name in os.listdir(fd) if name.startswith('.session-')}
            require(len(names) <= 3 and names == set(self.names[:len(names)]), 'unknown, excess or gapped shared slots')
            records = tuple(self._request(fd, name) for name in self.names[:len(names)])
            require(self._directory() == self.identity and records[:len(self.records)] == self.records
                    and len({r[1] for r in records}) == len(records), 'deleted, changed or duplicate shared reservation')
            self.records = records
            self.failed = False
            return len(records)
        finally:
            os.close(fd)

"""Drive one approved fresh private G5/G6 session. No standalone authority.

The pinned operator supplies its funding, custody
and runtime adapters. This module owns the transitions and final stop check.
"""
from contextlib import contextmanager
from hashlib import sha256
import os
from pathlib import Path
import time

from devnet_verification import audit
from testnet12_public_fence_preflight import digest64, require
from testnet12_tb1_edge_restart import observers
from testnet12_tb1_edge_runtime import eight_ports
from testnet12_tb1_edge_worker.calendar_check import check_paid_successor
from testnet12_tb1_edge_worker import job_plan
from testnet12_tb1_edge_worker.paired_parent import PAIR, require_profile, lifetime
from testnet12_tb1_edge_worker.paired_watch import Watch
from testnet12_tb1_edge_worker.paired_authority import Authority
from testnet12_tb1_edge_worker.paid_observer import same, Pins
from testnet12_tb1_trial_progress import canonical, decode, document, issue_once, private_directory, read
from testnet12_tb1_trial_source import check_paid_scope, verification_binding
import testnet12_tb1_trial_local as local
import testnet12_tb1_paired_build as paired_build
import testnet12_tb1_paired_resources as paired_resources
import testnet12_tb1_paired_inputs as inputs
import testnet12_tb1_paired_inventory as inventory
import testnet12_tb1_paired_opening as projection
import testnet12_tb1_paired_startup as startup
import testnet12_tb1_paired_admission as admission


@contextmanager
def _stage(context):
    """A context that suppresses a failed inner step must not advance the drive."""
    completed = False
    with context as value:
        yield value
        completed = True
    require(completed, 'incomplete private stage')


def _fresh(plan, root, commit):
    private_directory(plan.parent)
    data = document(plan)
    checked = audit(plan, ready=True)
    require(checked['count'] == len(checked['groups']['NOT_RUN']) == 46
            and all(not any(r[k] for k in ('result','next','evidence')) for r in data['cases'])
            and same(data, document(plan)), 'need a fresh stable 46-case plan')
    check_paid_scope(decode(data['profile']), root, None, commit)
    return data


def _calendar(trial, spec):
    require(type(trial['service']) is int and trial['service'] == 316
            and same(trial['successor_windows'], [[156,162],[162,170],[284,316]])
            and same(trial['windows'], [[136,143],[144,152],[284,316]]), 'wrong paired release windows')
    check_paid_successor(trial['successor'],spec['services'],15)
    return sha256(canonical([trial,spec])).hexdigest()


def calendar():
    directory = Path(job_plan.__file__).resolve().parent
    trial = directory/'trial.json'
    spec = directory/'trial-spec.json'
    return trial, spec, _calendar(decode(read(trial)),decode(read(spec)))


def preflight(plan, root, build, *, release):
    """Run before starting the private authority or creating any session DB."""
    require_profile()
    return _preflight(plan,root,build,release=release,fresh=_fresh)


def _preflight(plan,root,build,*,release,fresh):
    require(root.is_absolute() and root.parent.resolve(strict=True) == root.parent
            and not os.path.lexists(root) and not plan.is_relative_to(root)
            and not root.is_relative_to(build) and local.HOST == '127.0.0.1', 'expected fresh private root')
    for name in ('verification.json','paired-start.json','paired-closed.json','paired-authority',
                 'first-start.json','first-closed.json','first-authority'):
        require(not os.path.lexists(plan.parent/name), 'prior private trial')
    artifacts = local.binaries(build)
    require(artifacts['commit'] == job_plan.provider.COMMIT, 'worker and candidate source differ')
    paired_build.check(build, artifacts, release)
    paired_build.verify_tools(build, artifacts, release)
    original=fresh(plan,root,artifacts['commit'])
    paired_build.verify_revisions(build,artifacts,release)
    return original, artifacts


def _stopped(root):
    for name, exits in [('stopped.json',dict(connected=True,exits=[0]*4)),
                        ('readers/stopped.json',dict(exits=[0]*4,issues=[]))]:
        require(same(document(root/name), exits), 'unconfirmed split shutdown')


def _terminal(root, receipt, binding, native, start):
    logs = root/'runtime'
    require(same(document(logs/'paid-parent-result.json'),receipt)
            and receipt['sessionComplete'] is True and receipt['qualification'] is False
            and receipt['publicReproduction'] is False and receipt['settlementVerified'] is False
            and receipt['source'] == native['build']['sourceCommit'] and receipt['genesis'] == native['genesis']
            and same(receipt['verification'],binding) and receipt['started'] == start
            and start <= receipt['finished'] <= time.monotonic() < start+7200,
            'unconfirmed paired observation')
    group = receipt['observation']
    raw = read(logs/'drive/paired-awards.json', private=True)
    awards = decode(raw)
    require(sha256(raw).hexdigest() == group['pairedAwardsSha256']
            and awards['selected']['sink'] == group['selected'] and group['generation'] == 7
            and type(group['requests']) is int and 2 <= group['requests'] <= 3
            and same(awards['requests'],group['requests']) and same(awards['fees'],group['fees'])
            and awards['settlementVerified'] is False and awards['publicReproduction'] is False
            and [j['generation'] for j in group['jobs']] == [5,6]
            and len({j['claim'] for j in group['jobs']}) == len({j['award'] for j in group['jobs']}) == 2,
            'missing independent paired awards')
    for job, row in zip(group['jobs'],awards['jobs'],strict=True):
        require(job['claim'] == row['claim'] and job['award'] == row['receipt']['block']
                and job['blocks']['Final'] == row['final'], 'changed award receipt')
    heartbeat = document(logs/'drive/heartbeat-exit.json')
    require(same(receipt['heartbeat'],heartbeat)
            and same(receipt['lifetime'],lifetime(root,receipt,heartbeat,PAIR))
            and sha256(read(root/'paid-worker-runtime/stopped.json',private=True)).hexdigest()
            == receipt['workerStopSha256'], 'changed process records')


def opening_material(original,artifacts,release,calendar_pin,base,extra_base):
    """Build the unsigned opening for independent review without starting a session."""
    return dict(plan=sha256(canonical(original)).hexdigest(),build=artifacts,release=release,
                inputPins=inputs.PINS,calendar=calendar_pin,base=base,extraBase=extra_base)


def run_reviewed(plan, root, build, *, review, release, assets, base, extra_base, stop_paths=()):
    """Trusted local caller supplies the independently pinned review before startup."""
    from testnet12_tb1_paired_runner import Runner
    runner=Runner(review)
    return run(plan,root,build,release=release,assets=assets,heartbeat=runner.heartbeat,runner=runner,
               base=base,extra_base=extra_base,stop_paths=stop_paths,
               new_authority=lambda:Authority(plan,root,review))


def run(plan: Path, root: Path, build: Path, *, release, assets, new_authority, heartbeat,
        runner, base, extra_base, stop_paths=()):
    """Use the original private parent. A returned receipt only covers the two awards."""
    return _run(plan,root,build,release=release,assets=assets,new_authority=new_authority,
                heartbeat=heartbeat,runner=runner,base=base,extra_base=extra_base,
                stop_paths=stop_paths,initial=False)


def _run(plan,root,build,*,release,assets,new_authority,heartbeat,runner,base,extra_base,stop_paths,initial):
    if initial:
        import testnet12_tb1_first_trial as first_trial
        from testnet12_tb1_edge_worker.first_authority import FirstAuthority, FirstWatch
        original, artifacts = first_trial.preflight(plan,root,build,release=release)
        profile_name, watch_type, auth_type = 'first', FirstWatch, FirstAuthority
        binding_for, terminal = first_trial.binding, first_trial.terminal
    else:
        original, artifacts = preflight(plan,root,build,release=release)
        profile_name, watch_type, auth_type = 'paired', Watch, Authority
        binding_for, terminal = verification_binding, _terminal
    records = inputs.verify(assets)
    commit = artifacts['commit']
    inputs.verify_inspector(assets, records, commit)
    target = plan.parent/'verification.json'
    trial, spec, calendar_pin = calendar()
    local.free_ports(eight_ports(local.topology(root,base),extra_base))
    # Exclusive before the first use, including when setup never succeeds.
    opening_path=plan.parent/(profile_name+'-start.json')
    opening_record=opening_material(original,artifacts,release,calendar_pin,base,extra_base)
    issue_once(opening_path,opening_record)
    opening_pins=Pins()
    opening_raw=opening_pins.read(opening_path)
    require(opening_raw==canonical(opening_record),'changed paired opening')
    authority = new_authority()
    try:
        if initial:
            require(type(authority) is FirstAuthority and type(runner) is first_trial.FirstRunner
                    and heartbeat==runner.heartbeat, 'wrong initial runner')
        else:
            require(callable(getattr(authority,'approve_pair',None)), 'missing paid approval provider')
        watch = watch_type(root, authority, (*stop_paths, build, plan.parent))
        watch.opening = opening_pins
        watch.opening_sha256 = sha256(opening_raw).hexdigest()
    except BaseException:
        authority.close()
        raise
    start = watch.started
    with watch.supervise():
        def setup():
            opening_pins.guard()
            require(watch.guard() and authority.check_setup() and time.monotonic() < start+3000,
                    'revoked or late paired setup')
        setup()
        local.prepare(root,build,trial,141,base,edge_spec=spec,first_exec_v4=True)
        setup()
        cfg, wire, native = local.load_session(root, launch=True)
        genesis = native['genesis']
        recorded_spec, _ = document(root/'edge-review.json')
        require(_calendar(document(root/'trial.json'),recorded_spec) == calendar_pin
                and wire.startswith((b'MSKPDV09', b'MSKPDW09')) and native['tb1Generation']['firstExecV4Daa'] == 142
                and same(native['tb1Generation']['rules']['daa_after_start'], [[156,162],[162,170],[284,316]])
                and same(cfg['build'],artifacts) and native['build']['sourceCommit'] == commit
                and native['network'] == 'devnet-1' and digest64(genesis)
                and native['build']['privateIntegrationClock'] is True
                and native['deferredAwardProfile'] is False and not os.path.lexists(root/'connected.json')
                and same(original,document(plan) if initial else _fresh(plan,root,commit)), 'changed plan or private candidate')
        profile = dict(decode(original['profile']), genesis=genesis)
        staged = dict(original,profile=canonical(profile).decode())
        issue_once(target, staged)
        binding = binding_for(target,root,genesis,commit)
        require(same(staged,document(target)), 'changed initial verification ledger')

        def verify():
            require(same(original,document(plan)) and same(binding,binding_for(target,root,genesis,commit)),
                    'different paired plan')
        setup()
        paired_build.probe(root, cfg, native)
        require(same(local.binaries(build),artifacts) and paired_build.identify(build,artifacts) == release,
                'changed release before funding')
        setup()
        verify()
        make_inputs = inputs.prepare_first if initial else inputs.prepare
        approved = make_inputs(root,native,wire,assets,records,setup)
        setup()
        verify()
        if initial:
            staged_inventory = first_trial.inventory.stage(watch,cfg,wire,native,assets,records,approved,ledger=target)
        else:
            staged_inventory = inventory.stage(watch,cfg,wire,native,decode(approved))
        setup()
        verify()
        def opening_guard():
            setup()
            verify()

        projected = projection.project(root,build,release,opening_guard)
        opening_guard()
        from testnet12_tb1_edge_worker.scope import FIRST_TURNS
        source_turns = not initial or FIRST_TURNS
        with _stage(startup.nodes(watch,cfg,native,opening_guard)):
            with _stage(heartbeat(watch)) as miner:
                reserved = startup.confirm(watch,cfg,wire,native,release,projected,miner,opening_guard,
                                           source_turns=source_turns)
            opening_guard()
            require(sha256(read(root/'reserved-inputs.json',private=True)).hexdigest() == reserved,
                    'changed pre-funding reservations')
            require(miner.poll() is not None, 'initial heartbeat still active')
            funded,duties = admission.fund_connected(watch,cfg,wire,native,release=release,
                                   projected=projected,reserved=reserved,heartbeat=heartbeat,guard=opening_guard)
            setup()
            verify()
            for name, pin in [('funded-plan.json',funded),('edge-duties.json',duties)]:
                require(sha256(read(root/name,private=True)).hexdigest() == pin, 'different funding or duties')
            args = dict(extra_base=extra_base,funded_sha256=funded,watch=watch)
            with _stage(observers(root,restart=False,**args)) as first:
                setup()
                require(len(first['peers']) == len(set(first['peers'])) == 8, 'incomplete reader set')
                opening = canonical([first[k] for k in ('view','row','coins','splits','origin','initial')])
        _stopped(root)
        verify()
        setup()
        restarted = observers(root,restart=True,source_turns=source_turns,verification=target,**args)
        with _stage(watch.hold(restarted)) as live:
            active = document(root/'runtime/active.json')
            require(same(active['verification'],binding)
                    and canonical([live[k] for k in ('view','row','coins','splits','origin','initial')]) == opening,
                    'restart changed split or paired plan')
            setup()
            verify()
            if initial:
                inv = first_trial.inventory.prepare(watch,cfg,wire,native,assets,records,approved,
                        funded=funded,peers=live['peers'],staged=staged_inventory,ledger=target)
                res = first_trial.FirstResources(watch,inv,extra_base,funded)
            else:
                source, expected = inputs.recheck(root,native,wire,assets,records,approved)
                setup()
                inv = inventory.prepare(watch,cfg,wire,native,funded,live['peers'],source=source,staged=staged_inventory)
                require(canonical(inv.source) == approved and same(expected,inv.plan), 'wrong G5/G6 worker inputs or plan')
                res = paired_resources.Resources(watch,inv,extra_base,funded)
            setup()
            verify()
            result = runner.run(watch,res,extra_base=extra_base,funded=funded,duties=duties)
            receipt = read(root/'runtime/paid-parent-result.json',private=True)
            require(same(result,decode(receipt)), 'different provisional receipt')
            require(watch.guard(), 'lost paired watch')
            terminal(root,result,binding,native,start)
    verify()
    _stopped(root)
    frozen = decode(receipt)
    terminal(root,frozen,binding,native,start)
    require(receipt == read(root/'runtime/paid-parent-result.json',private=True), 'replaced paired receipt')
    watch.check_closed()
    end = dict(verification=binding,
               fleetStopped=True,qualification=False,settlementVerified=False,publicReproduction=False)
    end[profile_name+'ResultSha256'] = sha256(receipt).hexdigest()
    if initial:
        end.update(firstObservationComplete=True,sessionComplete=False)
        if FIRST_TURNS:
            require('award' in result['observation'], 'missing initial award')
            end.update(firstAwardComplete=True)
    if isinstance(authority, auth_type):
        end['authorityClosedSha256']=authority.verify_closed(frozen)
    issue_once(plan.parent/(profile_name+'-closed.json'),end)
    return end

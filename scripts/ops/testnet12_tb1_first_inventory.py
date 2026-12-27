"""First Job only. Prepare fresh local payer custody and the unsigned 49-output request."""
import os
from pathlib import Path

from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_worker.scope import ONE, FIRST_MODE, FIRST_TURNS, first_active, layout
from testnet12_tb1_edge_worker.paid_observer import same
from testnet12_tb1_trial_progress import canonical, decode, document, issue_once, read
import testnet12_tb1_paired_inventory as inventory
import testnet12_tb1_paired_inputs as inputs
import testnet12_tb1_first_funding as funding


def _binding(path, root, genesis):
    """Check the dedicated fresh 46-row plan, never a paired authorization."""
    from devnet_verification import audit

    require(isinstance(path, Path) and path.is_absolute() and path.resolve(strict=True) == path,
            'missing initial verification plan')
    data = document(path)
    result = audit(path, ready=True)
    profile = decode(data['profile'])
    expected = dict(scope=FIRST_MODE, jobs=1, paid=[1], model='SmolLM2-1.7B', maxRequests=3,
                    limits=[3000,7200,45,5554025], DB=str(root), genesis=genesis,
                    native=inventory.jobs.provider.COMMIT, network='devnet-1', public=False)
    if FIRST_TURNS:
        expected['sourceTurns'] = True
    else:
        require('sourceTurns' not in profile, 'unexpected source turns on Final-only plan')
    require(same(data, document(path)) and result['session'] == data['session']
            and result['count'] == len(result['groups']['NOT_RUN']) == 46
            and all(not any(r[k] for k in ('result','next','evidence')) for r in data['cases'])
            and isinstance(profile,dict) and 'genesis' in profile
            and same({k:profile.get(k) for k in expected},expected),
            'wrong initial verification plan')
    return dict(path=str(path), session=data['session'], planSha256=inventory.jobs.funding.pin(data))


def fresh(path, root):
    require(root.is_absolute() and root.parent.resolve(strict=True) == root.parent
            and not os.path.lexists(root), 'expected unused first root')
    return _binding(path, root, None)


def binding(path, root, native):
    require(root.resolve(strict=True) == root, 'expected first root')
    return _binding(path, root, native['genesis'])


def restart_binding(path, root, native):
    """Only a staged first inventory can be used at the eight-observer restart."""
    require(os.getenv('RETRY_SCOPE') == FIRST_MODE and not os.path.lexists(root/inventory.RECORD),
            'foreign first restart')
    record = document(root/inventory.FIRST_RECORD)
    verification = binding(path, root, native)
    require(record['scope'] == FIRST_MODE and record['genesis'] == native['genesis']
            and same(record['verification'], verification), 'different first restart plan')
    return verification


def check_active(root, active, verification):
    require(first_active(active)
            and same(active.get('verification'), verification)
            and not os.path.lexists(root/'runtime/stopped.json'), 'different first observer scope')


def _guard(watch):
    root = watch.root
    require(os.getenv('RETRY_SCOPE') == FIRST_MODE and watch.guard() is True
            and watch.authority.check_setup() is True
            and not any(os.path.lexists(path) for path in (
                root/inventory.RECORD, root/'job-inputs'/inputs.REPORT,
                root/'run/diagnostic.json', root/'STOP')), 'not an active first Job setup')


def _rebuild(watch, cfg, wire, native, assets, records, approved, *, create):
    root = watch.root
    def guard():
        _guard(watch)
    guard()
    require(cfg['build']['commit'] == native['build']['sourceCommit'] == inventory.jobs.provider.COMMIT
            and cfg['profile'] == ['devnet-1', str(root/'paid-genesis-v2.borsh'),
                                   native['manifestSha256'], str(root/'economics.json')]
            and cfg['extra'] == ['--tb1-generation-rules', str(root/'generation.json'),
                                 native['tb1Generation']['inputSha256']]
            and same(document(root/'after.json'), native) and same(document(root/'start.json'), cfg)
            and not os.path.lexists(root/'paid-input-plan.json'), 'different or reused initial setup')
    source, plan = inputs.recheck_first(root, native, wire, assets, records, approved, guard)
    economics = read(root/'economics.json', private=True)
    checked, clock, post = inventory.jobs.derive(native, source, economics, first_window=True, single_final=True)
    require(same(checked, plan) and layout(plan) == ONE and plan['observation'] == FIRST_MODE,
            'changed first Job plan')
    listing = inventory.local.job_listing(root, root/'job-inputs')
    public = inventory.custody(root, wire, native, guard, create=create)
    item = inventory._assemble(root, wire, native, source, listing, public, plan, clock, post)
    guard()
    return item


def _snapshot(item, verification):
    return dict(inventory._snapshot(item), scope=FIRST_MODE, verification=verification)


def stage(watch, cfg, wire, native, assets, records, approved, *, ledger):
    """Before peers connect. Do not issue the paired inventory or create a second Job."""
    verification = binding(ledger, watch.root, native)
    item = _rebuild(watch, cfg, wire, native, assets, records, approved, create=True)
    require(verification == binding(ledger, watch.root, native), 'changed first plan during staging')
    snapshot = _snapshot(item, verification)
    issue_once(watch.root/inventory.FIRST_RECORD, snapshot)
    raw = canonical(snapshot)
    require(read(watch.root/inventory.FIRST_RECORD, private=True) == raw, 'changed first inventory')
    _guard(watch)
    return raw


def prepare(watch, cfg, wire, native, assets, records, approved, *, staged, funded, peers, ledger):
    """Match the reviewed restart and issue one unsigned request. No wallet or launch approval."""
    root = watch.root
    verification = restart_binding(ledger, root, native)
    active = document(root/'runtime/active.json')
    check_active(root, active, verification)
    require(read(root/inventory.FIRST_RECORD, private=True) == staged
            and document(root/inventory.FIRST_RECORD)['verification'] == verification, 'foreign staged plan')
    item = _rebuild(watch, cfg, wire, native, assets, records, approved, create=False)
    snapshot = canonical(_snapshot(item, verification))
    def guard():
        _guard(watch)
        check_active(root, document(root/'runtime/active.json'), verification)
        require(same(active, document(root/'runtime/active.json')) and snapshot == staged == read(root/inventory.FIRST_RECORD, private=True)
                and approved == read(root/'job-inputs'/inputs.FIRST_REPORT, private=True),
                'different first inventory or material')
    guard()
    payers = {i: w['payerAddress'] for i,w in zip(inventory.PAYERS,item.wallets,strict=True)}
    check = funding.review(root, native, wire, assets, records, approved, guard,
                           funded_sha256=funded, peers=peers, payers=payers)
    require(check['planSha256'] == inventory.jobs.funding.pin(item.plan)
            and check['sourceSha256'] == inventory.jobs.funding.pin(item.source),
            'different initial assignment')
    guard()
    request = inventory.opening.review_paid(root, funded, peers, item.model_rows, item.worker_rows,
                                            item.owners, cfg, wire, native)
    pin = inventory.jobs.funding.pin(request)
    guard()
    require(pin == check['fundingSha256']
            and same(check['purposes'], funding.partition(item.plan, item.keys['holders'], item.wallets,
                                                        item.model_rows, item.worker_rows, request)),
            'changed first funding handoff')
    require(verification == binding(ledger, root, native), 'changed first plan during handoff')
    guard()
    issue_once(root/'paid-input-plan.json', request)
    guard()
    require(verification == binding(ledger, root, native)
            and read(root/'paid-input-plan.json', private=True) == inventory.jobs.funding.encoded(request),
            'different retained funding request')
    item.plan_pin = pin
    return item


def confirmed(plan, request, report, *, request_pin, report_pin, selected_daa):
    """Reconcile the original wallet. An accepted allocation is not a live reservation."""
    from testnet12_tb1_edge_worker import worker_connection as worker
    coins = worker._checkpoint(request, report, report_pin)
    return _allocation(plan, request, report, request_pin, selected_daa, coins)


def _allocation(plan, request, report, request_pin, selected_daa, coins):
    from testnet12_tb1_edge_worker import worker_connection as worker
    import testnet12_tb1_job_funds as funds

    require(layout(plan) == ONE and plan['observation'] == FIRST_MODE
            and inventory.jobs.funding.pin(request) == request_pin
            and request['manifestSha256'] == plan['manifestSha256']
            and same(request['identity'], dict(network='devnet-1', genesis=plan['genesis'],
                     sourceCommit=inventory.jobs.provider.COMMIT, consensusParamsId=plan['consensusParams'],
                     consensusScheduleId=plan['consensusSchedule'])), 'foreign initial wallet')
    worker.protected_inventory(request)
    job, = plan['jobs']
    audit = funds.inspect(job, **funds.retained_inputs(job, request, report, selected_daa))
    labels = funds.purposes(job)
    active = {worker.funding.point(o) for o in report['confirmed']['outputs'] if o['label'] in labels}
    held = coins.keys() - active
    require(len(active) == len(held) == ONE.inputs and active <= coins.keys()
            and report['receipts'][-1]['acceptingDaa'] <= selected_daa,
            'inconsistent original first allocation')
    return dict(audit, active=sorted(active), held=sorted(held))


def check_worker(static, request, report, selected_daa, coins, bindings, panel):
    """After the worker checkpoint, compare actual bindings with the first Job's purposes."""
    data = _allocation(static['plan'], request, report, report['planSha256'], selected_daa, coins)
    held = {inventory.jobs.funding.point(o) for o in static['requirements']['protectedOutpoints']}
    labels = inventory.jobs.w.unique(report['confirmed']['outputs'], 'label')
    terms = inventory.jobs.w.unique(static['requirements']['requirements'], 'label')
    require(len(terms) == len(bindings) == ONE.fees and len(panel) == ONE.jobs
            and len(held) == len(static['requirements']['protectedOutpoints']) == ONE.inputs + 2
            and set(data['active']) == bindings.keys() | panel.keys()
            and not (set(data['active']) & held)
            and held == set(data['held']) | {inventory.jobs.funding.point(request['root']['outpoint']),
                                            inventory.jobs.funding.point(report['remaining']['outpoint'])},
            'first worker selected a protected or unassigned input')

    for job, stage, index, label in inventory.jobs.w.labels(static['plan']['jobs']):
        key = inventory.jobs.funding.point(labels[label])
        term = terms[label]
        require(key in bindings and same(bindings[key], (job['slot'], stage, index, term['feeCapSompi'],
                                     term['allocationTargetSompi'], term['payerKeyFile'])),
                'different first worker assignment')
    payer = inventory.jobs.w.unique(static['worker_wallets'], 'role')['paid-workers-0']
    close = inventory.jobs.provider.CLOSE[0]
    key = inventory.jobs.funding.point(labels['model.' + close])
    require(key in panel and same(panel[key], (0, 'providerClose', 0,
            static['plan']['feeLimits']['maxProviderCloseFeeEach'], inventory.jobs.provider.AMOUNT,
            payer['payerKeyFile'])), 'different first provider assignment')

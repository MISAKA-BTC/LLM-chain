"""Bind the W13 plan to the observed predecessor, then inspect Minimal and ROLE in order.

Only the native pre-Genesis descriptor has empty identity fields. Its output never
authorizes activation. The funding and prefix stages retain one preparation lock.
"""
import json
import os
import re
import time

from devnet_verification import unique
import paid_direct_genesis as genesis
from paid_autonomous_four import _preflight_output
from protected_claim_observation import consensus_params_id, hash64, require, unsigned
from tb1_paid_limits import durations
from tb1_common_recovery_request import ISOLATED_CONTROLS, isolated_generation_rule_id
from testnet12_exec_carriers import network_domain
from testnet12_mad2_payments import canonical, private_directory
from . import direct_bootstrap as bootstrap, direct_launch as launch, direct_wallet
from .direct_allocation import pay, f


def _extend(target, **observed):
    require(type(target) is dict and target.keys().isdisjoint(observed), 'pre-filled observation')
    target.update(observed)


def _role(template, genesis_id, params, schedule):
    rules = dict(template)
    _extend(rules, genesis=genesis_id, prior_params=params, prior_schedule=schedule)
    require(not {'first_exec_v4_daa', 'succession'}.intersection(rules)
            and rules['receipt_calendar'] is True and rules['restart']
            and all(rules.get(name) is True for name, _ in ISOLATED_CONTROLS)
            and len(rules['edge_commitments']) == len(set(rules['edge_commitments'])) == 3
            and all(hash64(h) for h in rules['edge_commitments']), 'incomplete W13 ROLE controls')
    return rules


def _term_span(role, start, end, evidence):
    # Rules::fits and next_terms. A relative deadline may be exactly the end
    # of a term, but both endpoints of the following term must still fit.
    span = unsigned(end) - unsigned(start)
    windows = role['daa_after_start']
    require(len(windows) == 3 and len(windows[2]) == 2 and 0 < unsigned(windows[2][1]) <= span
            and end < unsigned(evidence) and evidence + span < 1 << 64, 'ROLE exceeds successor duty or retention')


def bind_genesis(directory, plan, role, *, node_binary, source_commit, deadline):
    """Run before creating keys. Keep public inputs outside the fresh Genesis directory."""
    private_directory(directory)
    require(re.fullmatch('[0-9a-f]{40}', source_commit) and int(source_commit, 16)
            and deadline is not None, 'bounded native descriptor inspection required')
    node = launch.executable(node_binary, source_commit)
    plan = json.loads(canonical(plan))
    require(plan['carriage']['version'] == genesis.RESERVED_VERSION and plan['faultBound'] == 1
            and plan.get('registrationVersion', 2) == 2
            and 0 < unsigned(role['activation_daa']) < unsigned(plan['startUntilExclusive']),
            'wrong W13 version or ROLE cut')
    _term_span(role, plan['serviceUntilExclusive'], plan['successorUntilExclusive'], plan['successorEvidenceUntilExclusive'])
    genesis.carriage_wire(plan['carriage'])
    descriptor = _descriptor(directory, node, source_commit, role, deadline)
    _extend(plan['rounds']['ROLE'], freezePolicy=descriptor)
    genesis.checked_plan(plan)
    raw = canonical(plan)
    require(len(raw) <= 16_384, 'oversized direct plan')
    return bootstrap._save(directory/'direct-genesis-plan.json', raw)


def _descriptor(directory, node, source_commit, role, deadline):
    rules = _role(role, '0'*128, '0'*64, '0'*64)
    entry = bootstrap._save(directory/'direct-role-descriptor.json', canonical(rules))
    argv = [str(node), *launch._flags('--print-direct-role-descriptor', entry)]
    raw = _preflight_output(argv, 3000, deadline, env=launch.local.environment(directory), cwd=directory)
    require(0 < len(raw) <= 4096, 'invalid descriptor output')
    result = json.loads(raw, object_pairs_hook=unique)
    require(set(result) == {'generationDescriptor', 'sourceCommit', 'activationApproved'}
            and result['sourceCommit'] == source_commit and result['activationApproved'] is False,
            'wrong descriptor source or authorization')
    bootstrap._save(directory/'direct-role-readback.json', raw)
    return hash64(result['generationDescriptor'])


def _check(cfg, fixed, proposal, policy, role):
    """Known inputs must agree before entering any funding lane."""
    _term_span(role, fixed['serviceUntilDaa'], fixed['successorUntilDaa'], fixed['successorEvidenceUntilDaa'])
    network = network_domain('devnet-1', cfg['genesis']).hex()
    annex = proposal['exec_annex']
    release = policy['release']
    minimal = release['minimal']
    cut = unsigned(annex['activation_daa'])
    require(proposal['version'] == 2 and proposal['header_version'] == 3 and annex['version'] == 1
            and 0 < unsigned(proposal['activation_daa']) < cut < unsigned(role['activation_daa']) < fixed['startUntilDaa']
            and policy['version'] == minimal['version'] in (7, 8)
            and all(unsigned(row['activation_daa']) == cut for row in
                    (minimal, minimal['schedule'], minimal['profile'], release['tx'], policy['market']))
            and hash64(annex['tx_profile']) == minimal['schedule']['purpose_domain']
            and hash64(annex['schedule_id']) == minimal['profile']['carrier_policy']
            and minimal['profile']['network'] == network and release['tx']['provisional'] is True
            and hash64(release['tx']['t13_market_1']), 'different W13 annex, market, network or activation')
    require(not {'genesis', 'network'}.intersection(proposal)
            and not {'genesis', 'network', 'base_profile_id', 'adoption_anchor', 'prior_params_id',
                     'prior_schedule_id', 'prior_identity_id'}.intersection(minimal)
            and 'bootstrap' not in proposal, 'unexpected fixed observations')
    # palw_gc2::MaturityRules::validate. The actual bootstrap DAA is checked
    # against the observed parent in _terms before the native profile audit.
    maturity = proposal['maturity']
    depth = unsigned(maturity['max_original_depth'])
    progress = unsigned(maturity['max_progress_bytes'])
    custody = unsigned(maturity['max_custody_bytes'])
    require(0 < unsigned(maturity['from_daa']) <= cut and depth > 0
            and progress >= 216 * depth + 150 and custody >= max(216 * depth + 506, 5921)
            and custody + progress < 1 << 64, 'invalid original confirmation budget at the Minimal cut')
    bounds, cert, dealer = proposal['history'], proposal['certification'], proposal['dealer']
    require(unsigned(bounds['max_accepted_transactions'], 32) > 0
            and 2 <= unsigned(bounds['max_merge_groups'], 32) <= 1 + unsigned(bounds['max_parent_reads'], 32)
            and bounds['max_parent_reads'] <= unsigned(bounds['max_parent_edges'], 32)
            and unsigned(dealer['enroll_until_daa']) > max(cut, unsigned(dealer['from_daa']))
            and 0 < unsigned(dealer['max_active_slots'], 16) <= unsigned(dealer['max_trials'], 32)
            and hash64(dealer['capacity_policy']), 'insufficient P2 history or dealer bounds')
    require(0 < unsigned(cert['faults'], 16) and 3*cert['faults']+1 <= unsigned(cert['max_positions'], 16)
            and 0 < unsigned(cert['max_certificates_per_block'], 16) <= unsigned(cert['max_observed_certificates'], 32)
            and all(unsigned(cert[key], bits) for bits, key in (
                (32, 'max_population'), (16, 'max_reservations_per_panel'), (64, 'minimum_liability_per_position'),
                (64, 'max_replay_window_daa'), (32, 'max_certificate_bytes'))), 'insufficient P2 certification')
    work = proposal['confirmation_work_le']
    require(type(work) is list and len(work) == 64 and all(unsigned(b, 8) == b for b in work)
            and any(work) and unsigned(proposal['confirmation_depth'], 32) > 0, 'missing P2 confirmation budget')
    # Check the envelope only. Final rules_id uses the post-Minimal identities.
    isolated_generation_rule_id(_role(role, cfg['genesis'], cfg['consensusParamsId'], cfg['consensusScheduleId']))


def _terms(cfg, proposal, point):
    require(point['genesis'] == cfg['genesis'] and point['params'] == cfg['consensusParamsId']
            and point['schedule'] == cfg['consensusScheduleId']
            and unsigned(point['daa']) < min(proposal['activation_daa'], proposal['maturity']['from_daa']), 'missed or foreign predecessor')
    spec = json.loads(canonical(proposal))
    _extend(spec, genesis=cfg['genesis'], network=network_domain('devnet-1', cfg['genesis']).hex())
    spec['bootstrap'] = dict(block=hash64(point['block']), daa_score=point['daa'], blue_score=unsigned(point['blue']),
            legacy_identity=cfg['consensusIdentityId'], legacy_schedule=point['schedule'])
    return spec


def inspect_paid(root, clock, cfg, prefix, *, policy, role, guard):
    """The second inspection may only add generation, never change the Minimal trial."""
    native = prefix['native']
    base = native['isolatedGc2']
    trial = json.loads(canonical(policy))
    minimal = trial['release']['minimal']
    annex = base['execAnnex']
    require(annex['activationDaa'] == minimal['activation_daa']
            and annex['txProfileId'] == minimal['schedule']['purpose_domain']
            and annex['scheduleId'] == minimal['profile']['carrier_policy'], 'changed P2 annex')
    _extend(minimal, genesis=cfg['genesis'], network=network_domain('devnet-1', cfg['genesis']).hex(),
            base_profile_id=base['profileId'], adoption_anchor=prefix['parents'][0]['anchor'],
            prior_params_id=native['consensusParamsId'], prior_schedule_id=native['consensusScheduleId'],
            prior_identity_id=native['consensusIdentityId'])
    guard()
    inputs = dict(prefix, policy=bootstrap._save(root/'direct-minimal.json', canonical(trial)))

    def inspect(name):
        guard()
        argv = launch.minimal_inspection(root, cfg, **inputs)
        guard()
        raw = _preflight_output(argv, clock.prep['preparationSeconds'], clock.until,
                                env=launch.local.environment(root), cwd=root)
        guard()
        require(0 < len(raw) <= 8 << 20, 'invalid paid inspection length')
        result = json.loads(raw, object_pairs_hook=unique)
        bootstrap._save(root/name, raw)
        return result

    first = inspect('direct-minimal-readback.json')
    view = first['minimalGc2Activation']
    market = view['marketTrial']
    require('tb1Generation' not in first and 'initialP2Candidate' not in first
            and first['build']['sourceCommit'] == cfg['sourceCommit']
            and all(pay._same(first[k], native[k]) for k in ('genesis', 'network', 'manifestSha256',
                'consensusIdentityId', 'isolatedGc2', 'fourDbBootstrapInventory', 'premineTxid', 'utxoCommitment'))
            and view['publicDeployment'] is False and view['inputSha256'] == inputs['policy']['sha256']
            and view['inputPath'] == inputs['policy']['path']
            and pay._same(view['adoptionAnchor'], minimal['adoption_anchor'])
            and consensus_params_id(market['paramsId']) == first['consensusParamsId'] != native['consensusParamsId']
            and consensus_params_id(market['scheduleId']) == first['consensusScheduleId'] != native['consensusScheduleId'],
            'different native Minimal trial')
    rules = _role(role, cfg['genesis'], market['paramsId'], market['scheduleId'])
    expected = isolated_generation_rule_id(rules)
    inputs['generation'] = bootstrap._save(root/'direct-generation.json', canonical(rules))
    installed = inspect('direct-generation-readback.json')
    require(pay._same(installed['minimalGc2Activation'], view) and installed['tb1Generation']['id'] == expected
            and all(installed[k] != first[k] for k in ('consensusParamsId', 'consensusScheduleId')),
            'changed Minimal trial or generation ID')
    launch.paid_profile(root, cfg, installed=installed, **inputs)
    guard()
    return dict(inputs, installed=installed)


def bind_market(root, cfg, market, deadline):
    """Only an unbound wallet schedule may be used for a new W13 run."""
    require(set(market) == {'contract', 'market', 'schedule', 'profile'}
            and market['contract'] == 'W13-MARKET-1-wallet-v8' and deadline is not None,
            'expected W13 market and wallet contract')
    entry = bootstrap._save(root/'direct-market-input.json', canonical(market))
    argv = launch.inspection(root, cfg['nodeBinary'], cfg['sourceCommit'])
    require(argv[4] == cfg['manifestSha256'], 'different market Genesis')
    raw = _preflight_output(argv + launch._flags('--derive-w13-market', entry), 3000, deadline,
                            env=launch.local.environment(root), cwd=root)
    require(0 < len(raw) <= 131072, 'invalid market readback length')
    view = json.loads(raw, object_pairs_hook=unique)
    policy, annex = view['policy'], view['execAnnex']
    minimal = policy['release']['minimal']
    profile = minimal['profile']
    require(view['activationAuthorized'] is False and view['sourceCommit'] == cfg['sourceCommit']
            and view['genesis'] == cfg['genesis'] and view['manifestSha256'] == cfg['manifestSha256']
            and view['inputSha256'] == entry['sha256'] and unsigned(policy['version']) == 8
            and policy['release']['version'] == 2 and minimal['version'] == 8
            and unsigned(view['listingLanes']) > 0 and unsigned(profile['origin_ms']) <= unsigned(view['genesisTimestampMs'])
            and pay._same(policy['market'], market['market'])
            and all(hash64(profile[k]) for k in ('job_class', 'carrier_policy', 'network'))
            and profile['carrier_policy'] == profile['review']['clock_policy'] == profile['retarget']['clock_policy']
            and profile['carrier_policy'] == annex['schedule_id'] and hash64(annex['tx_profile']) == minimal['schedule']['purpose_domain']
            and annex['activation_daa'] == market['market']['activation_daa'], 'different W13 market derivation')
    # Byte-level check all caller-supplied limits, including nested amounts, costs and clocks.
    def unchanged(origin, bound):
        if type(origin) is dict:
            return type(bound) is dict and all(k in bound and unchanged(v, bound[k]) for k, v in origin.items())
        return pay._same(origin, bound)

    require(all(unchanged(market[k], minimal[k]) for k in ('schedule', 'profile')), 'changed market limits')
    bootstrap._save(root/'direct-market-readback.json', raw)
    return policy, annex


def prepare_paid(root, native, *, activation, started, guard, approved_sha256, **owner):
    """Advance an installed, unsigned predecessor under its original bounds.

    Return the locked clock and audited inputs to seal_paid. The caller retains
    the lock through sealing. No post-funding override of the plan is accepted.
    """
    private_directory(root)
    guard()
    prepared = pay._read(root/'direct-predecessor-launch.json')
    cfg = prepared['launch']
    require(cfg['sourceCommit'] == native['build']['sourceCommit']
            and re.fullmatch('[0-9a-f]{40}', cfg['sourceCommit']) and int(cfg['sourceCommit'], 16)
            and native['tb1CarriageVersion'] == genesis.RESERVED_VERSION
            and cfg['network'] == 'devnet-1' and cfg['clock'] == {'mode': 'wall'}
            and cfg['genesis'] == native['genesis'], 'wrong W13 predecessor')
    content = launch._json(root, activation, 131072)
    require(set(content) == {'role', 'market', 'proposal'}, 'unknown activation input')
    fixed = launch.readback(native, launch.profile(root)[1])
    role = content['role']
    node = launch.executable(cfg['nodeBinary'], cfg['sourceCommit'])
    duration, _ = durations(dict(cfg, firstPaidFinal=owner['first_paid_final'],
                                 **({'longRunLimits': owner['long_run_limits']} if owner.get('long_run_limits') is not None else {})))
    descriptor = _descriptor(root, node, cfg['sourceCommit'], role, started + duration)
    require(descriptor == fixed['generationDescriptor'], 'different ROLE descriptor before funding')
    guard()
    policy, annex = bind_market(root, cfg, content['market'], started + duration)
    proposal = dict(content['proposal'])
    _extend(proposal, exec_annex=annex)
    _check(cfg, fixed, proposal, policy, role)
    if owner.get('paid_pair') is not None:
        from .direct_admission import initial_calendar
        book = direct_wallet.allocation.plan(root,native,**{k:owner[k] for k in
            ('seats','budget_sompi','reserved_sompi','protected','paid_pair')})
        require(f.pin(book)==approved_sha256,'changed MAD2 funding')
        remaining = started + duration - time.monotonic()
        calendar = initial_calendar(book, proposal, role, fixed, remaining)
        bootstrap._save(root/'direct-initial-calendar.json', canonical(calendar))
    predecessor = f.pin(prepared)
    bootstrap._save(root/'direct-activation-pin.json', canonical(dict(activation=activation,
            predecessorSha256=predecessor, allocationSha256=approved_sha256, descriptor=descriptor)))

    def check():
        guard()
        require(not os.path.lexists(root/'STOP') and pay._same(launch._json(root, activation, 131072), content)
                and f.pin(pay._read(root/'direct-predecessor-launch.json')) == predecessor,
                'stopped or changed activation plan')

    check()
    clock, report = direct_wallet.run_predecessor(root, native, guard=check, approved_sha256=approved_sha256,
                                                started=started, **owner)
    try:
        def active():
            check()
            clock.check_allocation(predecessor, approved_sha256)
            launch.space(root)

        active()
        require(report['preparationSha256'] == f.pin(clock.prep)
                and pay._same(report, pay._read(root/'direct-predecessor-checkpoint.json')),
                'different owner checkpoint')
        terms = _terms(cfg, proposal, report['checkpoint'])
        entry = bootstrap._save(root/'direct-initial-p2-terms.json', canonical(terms))
        prefix = bootstrap.run_prefix(root, clock, terms=entry, guard=active)
        result = inspect_paid(root, clock, cfg, prefix, policy=policy, role=role, guard=active)
        active()
        return clock, result
    except BaseException:
        clock.lock.close()
        raise


def _ledger(session, commit, binary, *, w15=False):
    from tb1_session import create
    doc = create(session, commit, binary, w15=w15)
    version = "W15" if w15 else "W13"
    doc['profile'] = f'{version} v6 / devnet-1 / 8台・通常時計・新規Genesis / {commit}'
    entries = dict(mining='direct_resident, paid_autonomous_four, tb1_selected_series',
                   market='moe3_order, court6h, settlement', combined='direct_models, tb1_control_history',
                   rewards='moe3_award, paid_submission, direct_continuation',
                   recovery='common_role, gc2_bootstrap, direct_restart')
    owners = {case: (name, suite) for name, suite in doc['suites'].items() for case in suite['cases']}
    for row in doc['cases'] + doc['tb1']:
        key = row['id']
        name, suite = owners[key]
        signals = ' '.join(suite['signals'].get(key, row.get('expected', {})))
        require(signals, 'missing observation plan')
        row['plan'] = (f"{version} v6の受付契約を {entries[name]} で確認。8台の選択親と原本から {signals} を"
                       f"照合し {suite['file']} の {key} に記録する。")
        if key in ('A05', 'B04', 'B08', 'B09', 'B10', 'B11', 'B13', 'B14', 'D11'):
            row['plan'] += f' RFC-0020 court-p2pの{5 if w15 else 6}モデル×7条件、直接・公開通信、全台の受信量、署名と精算を分離する。'
        row['result'] = '会期開始前。役務・資金・選択位置の実測なし。'
        row['next'] = '同一候補の原期限と予約を確認し、受理原本・署名・台帳を記録する。'
    return doc


def fresh(directory, *, session, plan, activation, funding, node_binary, cli_binary, source_commit,
          port_base, started, preparation_seconds, guard):
    """Provision and inspect an empty isolated session. Never start, sign or transfer.

    The funding caller must review the resulting allocation against the entire
    service plan before passing its digest to prepare_paid with the same start.
    """
    private_directory(directory)
    require(not any(directory.iterdir()) and 0 < unsigned(preparation_seconds) <= 3000
            and set(activation) == {'role', 'market', 'proposal'}, 'expected a fresh W13 session and complete inputs')
    # Snapshot inputs before calling a guard or an external inspector.
    plan, activation, funding, node_binary, cli_binary = json.loads(
        canonical([plan, activation, funding, node_binary, cli_binary]), object_pairs_hook=unique)
    root = directory/'setup'
    deadline = started + preparation_seconds

    def check():
        guard()
        require(started <= time.monotonic() < deadline and not os.path.lexists(directory/'STOP')
                and not os.path.lexists(root/'STOP'), 'stopped or expired W13 setup')
        launch.space(directory)

    check()
    require(launch.executable(cli_binary, source_commit) != launch.executable(node_binary, source_commit),
            'expected distinct Node and CLI')
    ledger = directory/'verification.json'
    bootstrap._save(ledger, canonical(_ledger(session, source_commit, node_binary['sha256'], w15='genesisModels' in plan)))
    launch.audit(ledger, ready=True)
    plan_pin = bind_genesis(directory, plan, activation['role'], node_binary=node_binary,
                            source_commit=source_commit, deadline=deadline)
    check()
    root.mkdir(mode=0o700)
    digest = genesis.prepare_w10(root, launch.pinned(plan_pin))
    check()
    original = bootstrap._save(root/'direct-original.json', canonical(activation))
    require(json.loads(launch.document(root/genesis.SUMMARY, 4096), object_pairs_hook=unique)['planSha256']
            == plan_pin['sha256'], 'different Genesis plan')
    bootstrap._save(root/'economics.json', launch.local.ECONOMICS.read_bytes())
    argv = launch.inspection(root, node_binary, source_commit)
    paired = funding.get('paid_pair') is not None
    if paired:
        argv.extend(['--tb1-first-listing', canonical(launch.local.first_candidate()).decode()])
    raw = _preflight_output(argv, preparation_seconds, deadline, env=launch.local.environment(root), cwd=root)
    check()
    require(0 < len(raw) <= 8 << 20, 'invalid Genesis inspection length')
    native = json.loads(raw, object_pairs_hook=unique)
    require(native['manifestSha256'] == digest and native['tb1CarriageVersion'] == genesis.RESERVED_VERSION,
            'different bare Genesis')
    if paired:
        listing = dict(opening=native.pop('firstListing'), window=native.pop('firstListingWindow'))
        bootstrap._save(root/'direct-first-listing.json', canonical(listing))
        raw = canonical(native)
    native_pin = bootstrap._save(root/'direct-native-genesis.json', raw)
    prepared = launch.install(root, verification=ledger, source_commit=source_commit, node_binary=node_binary,
                              cli_binary=cli_binary, native=native, port_base=port_base)
    cfg = prepared['launch']
    fixed = launch.readback(native, launch.profile(root)[1])
    policy, annex = bind_market(root, cfg, activation['market'], deadline)
    proposal = dict(activation['proposal'])
    _extend(proposal, exec_annex=annex)
    _check(cfg, fixed, proposal, policy, activation['role'])
    require(fixed['generationDescriptor'] == launch._json(directory, plan_pin, 16384)['rounds']['ROLE']['freezePolicy'],
            'different initial ROLE contract')
    check()
    if paired:
        # One purpose-specific payer, outside all bond, committee and Job keys.
        # A resume reads it from the original directory and cannot mint another.
        import secrets
        genesis.create(root/'node-1'/'model-payer.seed', secrets.token_bytes(32))
    book = direct_wallet.allocation.plan(root, native, **funding)
    if paired:
        from .direct_admission import preparation
        calendar = preparation(book,proposal,deadline - time.monotonic())
        bootstrap._save(root/'direct-listing-calendar.json', canonical(calendar))
    parsed = direct_wallet.inspect(root, prepared, book)
    check()
    book_pin = bootstrap._save(root/'direct-owner-proposal.json', canonical(book))
    require(parsed['planSha256'] == book_pin['sha256'], 'different owner command plan')
    require(pay._same(launch._json(root, original, 131072), activation), 'activation inputs changed during setup')
    check()
    return bootstrap._save(directory/'unsigned-setup.json', canonical(dict(
        session=session, sourceCommit=source_commit, native=native_pin, verification=cfg['verification'],
        genesisPlan=plan_pin, predecessorSha256=f.pin(prepared), activation=original,
        wallet=parsed, allocation=book_pin, preparationSeconds=preparation_seconds,
        startedMonotonicNs=int(started*1_000_000_000), launchAuthorized=False, signingAuthorized=False)))


def check_opening(timeline, service, calendar):
    """A control opportunity cannot stand in for a DAA-producing parent."""
    edge = unsigned(service['marketReadyEdge'])
    require(edge <= timeline.begin and timeline.rows[edge]['daa'] >= calendar['marketDaa']
            and timeline.rows[edge]['realMs'] >= calendar['marketMinimumMs'],
            'premature W14 market or operation anchor')
    for candidate in service['candidates']:
        first = min(map(unsigned,candidate['seatRegistrationEdges']))
        start = unsigned(candidate['terms'][0]['startEdge'])
        require(timeline.begin < first < start < timeline.end
                and timeline.rows[first]['daa'] >= calendar['roleDaa']
                and timeline.rows[start-1]['daa'] >= calendar['earliestStartParentDaa'],
                'premature W14 registration or unstable Start parent')


def _pair_plan(root, native, cfg, book, content, draft):
    """Bind the two-Job schedule before any owner dispatch. No simulated decision or profile."""
    from . import direct_carriage, direct_job, direct_holder, direct_preflight, direct_publication
    from .job_plan import SMOL
    allocation = direct_wallet.allocation
    wire = launch.profile(root)[1]
    fixed = launch.readback(native, wire)
    proposal = content['proposal']
    require(set(draft) == {'service','resident','job','holder'} and 'paidPair' in book
            and 'continuation' not in book['paidPair']
            and max(r['matureDaa'] for lane in book['lanes'] for r in lane['rows'])
                < min(proposal['activation_daa'], proposal['maturity']['from_daa']),
            'missing paired funding or late predecessor')
    service, resident, job, holder = (draft[k] for k in ('service','resident','job','holder'))
    require('decision' not in resident and 'profile' not in resident and 'admission' not in job
            and 'accepted' not in job['request'] and 'decision' not in service['models'][SMOL]
            and 'modelDecisions' not in service['pin'] and unsigned(resident['candidateIndex']) == 0
            and len(service['candidates']) == 1, 'unexpected prior decision, profile or scenario')
    launch_plan = service['launch']
    _extend(launch_plan, **{k:v for k,v in cfg.items() if k not in ('topology','consensusParamsId','consensusScheduleId')})
    require('longRunLimits' not in launch_plan and not {'topology','directService','directHolder',
            'consensusParamsId','consensusScheduleId'}.intersection(launch_plan)
            and launch_plan['workers'] == [] and launch_plan['firstPaidFinal']['selectedSeries'] is True,
            'different two-Job launch')
    _extend(service, kind='tb1-direct-preflight-v1', genesis=cfg['genesis'], sourceCommit=cfg['sourceCommit'],
            budgetSompi=book['budgetSompi'], activationDaa=content['role']['activation_daa'],
            **{k:native['tb1DirectService'][k] for k in ('configuration','rulesId')})
    _extend(service['pin'], genesis=cfg['genesis'], network='devnet-1', chainClockMode='wall')
    service, resident = allocation.bind_pair(book,service,resident,job,allocation._duty(root))
    candidate = service['candidates'][0]
    _extend(candidate, **{k:fixed[k] for k in ('openDaa','startUntilDaa','exposureSompi','cumulativeCapSompi','commonManagement')})
    for lane, row in zip(book['lanes'],candidate['registrations'],strict=True):
        require(0 < unsigned(row['bondAvailableSompi']) <= genesis.COLLATERAL,
                'unbacked Genesis duty')
        _extend(row, **lane['registration'])
    term = candidate['terms'][0]
    _extend(term, seats=[r['operator'] for r in candidate['registrations']],
            **{k:fixed[k] for k in ('serviceUntilDaa','evidenceUntilDaa','faults')})
    model = service['models'][SMOL]
    load = direct_preflight._vector(model['concurrentResources'])
    timeline = direct_preflight.Timeline(service)
    require(any(load) and hash64(model['authority']) == resident['fundingAuthority']
            and unsigned(model['effectiveEdge']) < timeline.begin and unsigned(model['matureEdge']) <= timeline.begin
            and len({hash64(v) for v in model['reservations']}) == len(model['reservations']) >= 2
            and unsigned(service['marketReadyEdge']) <= timeline.begin
            and service['originMs'] == content['market']['profile']['origin_ms'],
            'missing authority, maturity, market or two independent reservations')
    capacity = direct_carriage.profile_bounds(native)
    report = {}
    direct_preflight._candidate(timeline,service,candidate,dict(jobs=2,concurrentResources=load),report,
                                commissioned=True,per_edge=True,phases=capacity['controlPhases'],
                                market_operation=native.get('splitGenesis') is True)
    direct_preflight.pair_calendar(direct_wallet.predecessor_rule(wire), capacity,
                                   service['originMs'], term['coverageUntilMs'], report['pair'])
    direct_carriage.require_lease_resources(native,resident['lease']['resources'])
    for lane,port,limits in zip(book['lanes'],holder['ports'],holder['limits'],strict=True):
        require('service_income' not in limits, 'initial short pair requires independent funds')
        direct_holder._limits(dict(port=port,payer=allocation.f.script(lane['readyAddress'])[10:-4],
                                   limits=limits,inputs=lane['ready']))
    direct_publication._settings(resident)
    direct_job.local_opening(SMOL,job)
    direct_job._court(native,dict(palw_common_duty=allocation._duty(root)),job)
    return dict(service=service, resident=resident, job=job, holder=holder)


def _attach_selection(root, prepared, inspected, clock):
    """Only the stopped P2 snapshot supplies the eight peers and the actual model decision."""
    from paid_autonomous_four import resident_pair_inventory
    from .job_plan import SMOL
    prefix = pay._read(root/'direct-prefix-checkpoint.json', 8<<20)
    installed = inspected['installed']
    activation = installed['minimalGc2Activation']
    admission = prefix['admission']
    nodes = admission['nodes']
    require(prefix['preparationSha256'] == f.pin(clock.prep)
            and pay._same(prefix['anchor'], activation['adoptionAnchor'])
            and admission['point']['block'] == prefix['anchor']['block']
            and pay._same(nodes,prefix['nodes']) and len(nodes) == len({r['peer'] for r in nodes}) == 8
            and all(n['sink'] == admission['point']['block'] and n['genesis'] == installed['genesis'] for n in nodes),
            'different selected model or preparation')
    from paid_model_admission_fleet import selected_reference
    decision = selected_reference(admission['models'][SMOL][1]['model'])
    service, resident, job = (prepared[k] for k in ('service','resident','job'))
    _extend(service, peers=[n['peer'] for n in nodes])
    if "genesisModels" in installed:
        require(installed["genesisModels"][0]["acceptedModel"] == decision, "changed genesis activation")
        _extend(service["pin"], genesisModels=installed["genesisModels"])
    _extend(service['pin'], modelDecisions={SMOL:decision})
    _extend(service['models'][SMOL], decision=decision)
    _extend(resident, profile=hash64(activation['minimalProfileId']), decision=decision)
    _extend(job, admission=admission)
    _extend(job['request'], accepted=decision)
    resident_pair_inventory(service['launch'], service, resident)


def prepare_and_seal_pair(directory, *, setup, funding, draft, assets, guard):
    """Start the approved isolated predecessor, keep its original clock and seal the paid pair."""
    private_directory(directory)
    root = directory/'setup'
    guard()
    review = launch._json(directory, setup, 1<<20)
    require(setup['path'] == str(directory/'unsigned-setup.json') and review['launchAuthorized'] is False
            and review['signingAuthorized'] is False, 'expected the unsigned setup record')
    started = unsigned(review['startedMonotonicNs']) / 1_000_000_000
    until = started + unsigned(review['preparationSeconds'])

    def active():
        guard()
        require(started <= time.monotonic() < until and not os.path.lexists(directory/'STOP')
                and not os.path.lexists(root/'STOP') and launch.pinned(setup) == directory/'unsigned-setup.json',
                'stopped, changed or expired paired setup')
        launch.space(directory)

    active()
    funding,draft = json.loads(canonical([funding,draft]), object_pairs_hook=unique)
    predecessor = pay._read(root/'direct-predecessor-launch.json')
    cfg = predecessor['launch']
    native = launch._json(root, review['native'], 8<<20)
    book = launch._json(root, review['allocation'], 4<<20)
    digest = review['allocation']['sha256']
    content = launch._json(root, review['activation'], 131072)
    require(f.pin(predecessor) == review['predecessorSha256'] and cfg['session'] == review['session']
            and cfg['sourceCommit'] == review['sourceCommit'] and cfg['verification'] == review['verification']
            and pay._same(book,direct_wallet.allocation.plan(root,native,**funding))
            and pay._same(direct_wallet.inspect(root,predecessor,book),review['wallet']),
            'changed unsigned allocation or wallet plan')
    # Reject an impossible market opening before model inspection or owner
    # dispatch. Recompute against the native policy in prepare_paid as well.
    from .direct_admission import initial_calendar
    readback = pay._read(root/'direct-market-readback.json')
    require(readback['sourceCommit'] == cfg['sourceCommit'] and readback['genesis'] == cfg['genesis']
            and readback['inputSha256'] == f.pin(content['market'])
            and pay._same(readback['policy']['market'],content['market']['market']),
            'different unsigned market calendar')
    proposal = dict(content['proposal'])
    _extend(proposal, exec_annex=readback['execAnnex'])
    remaining = until - time.monotonic()
    require(proposal['exec_annex']['activation_daa'] == content['market']['market']['activation_daa'],
            'different unsigned market and annex activation')
    fixed = launch.readback(native, launch.profile(root)[1])
    calendar = initial_calendar(book, proposal, content['role'], fixed, remaining)
    if calendar['registrationInOperation']:
        from .direct_preflight import Timeline
        service = draft['service']
        timeline = Timeline(dict(service,activationDaa=calendar['roleDaa']))
        check_opening(timeline, service, calendar)
    from . import direct_job
    material = direct_job.inspect_pair(root,native,guard=active,deadline=until,
        model=draft['resident']['gateways']['model'],**assets)
    _extend(draft['job'], **material)
    for order in draft['resident']['originalProduction']['jobs']:
        _extend(order, prompt=material['prompt'])
    prepared = _pair_plan(root,native,cfg,book,content,draft)
    first = prepared['service']['launch']['firstPaidFinal']
    require(first['preparationSeconds'] == review['preparationSeconds'], 'changed preparation duration')
    pin = bootstrap._save(root/'direct-pair-before-funding.json', canonical(prepared))
    active()
    clock, inspected = prepare_paid(root,native,activation=review['activation'],started=started,guard=active,
        approved_sha256=digest,verification=directory/'verification.json',first_paid_final=first,**funding)
    try:
        active()
        require(pay._same(launch._json(root,pin,32<<20),prepared), 'changed service after owner confirmation')
        _attach_selection(root,prepared,inspected,clock)
        active()
        return launch.seal_paid(root,allocation_sha256=digest,clock=clock,**inspected,**prepared)
    finally:
        clock.lock.close()

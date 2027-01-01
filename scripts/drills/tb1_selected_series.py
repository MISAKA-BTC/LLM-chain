"""Read two isolated miner turns without preselecting a Claim or future EXEC."""
from contextlib import ExitStack, closing
from hashlib import blake2b, sha256
import json
import os
from pathlib import Path
import sys
import time

from protected_claim_observation import hash64, require, unsigned
from t12_paid_profiles import pinned_json, _file
from t12_paid_replay import CANDIDATE, CANDIDATE_SHA, journal_pin, read_journal
from tb1_session import unique


def targets(plan, *, fresh=False, planning=False):
    from paid_autonomous_four import eligible_after, job_directory, job_selector, checked_file, series_selectors
    if 'directService' in plan:
        return direct_targets(plan)
    spec = plan['firstPaidFinal']
    require(spec.get('selectedSeries') is True and set(spec) == {
        'selectedSeries', 'reader', 'preparationSeconds', 'sessionSeconds', 'dedicatedEstimateSompi'}
        and 'longRunLimits' not in plan and 'fleetRegistry' not in plan
        and plan['clock'] == {'mode': 'wall'}, 'expected isolated short series only')
    miner, = [w for w in plan['workers'] if w['command'] == 'mine-paid-series']
    manifest = checked_file(miner['manifest'])
    jobs = pinned_json(miner['manifest'])
    outbox = Path(miner['outbox']).resolve(strict=True)
    selectors = series_selectors(manifest, jobs, outbox)
    candidate = pinned_json(dict(path=CANDIDATE, sha256=CANDIDATE_SHA))
    require(len(selectors) == 2, 'expected two paid assignments')
    hash64(selectors[0])
    require(selectors[1].startswith(('successor-of:', 'eligible-after:')) and jobs.get('follow_on') is None
            and not any(job.get('shared_exec') for job in jobs['assignments']),
            'expected selected first assignment and its successor')
    journal = outbox/'miner-series-authority.json'
    if fresh:
        require(not os.path.lexists(journal) and not os.path.lexists(outbox/'.follow-on-series.json'),
                'previous miner authority')
    elif journal.exists():
        from paid_autonomous_four import check_retained_jobs
        check_retained_jobs(manifest, jobs, journal)
        require(json.loads(_file(journal, 1 << 20), object_pairs_hook=unique).get('afterSelectedFinal') is True,
                'missing Final ordering in retained miner authority')
    require(jobs['genesis'] == plan['genesis'] and len(selectors) == 2
            and miner['modelIds'] == [candidate['classId']]*2, 'need two sequential SmolLM2 jobs')
    rows = []
    for entry, selector in zip(jobs['assignments'], selectors, strict=True):
        request = manifest.parent / entry['mine_request']
        raw = _file(request, 64 << 10)
        registration = _file(manifest.parent / entry['request'], 64 << 10)
        mine = json.loads(raw, object_pairs_hook=unique)
        opening = json.loads(registration, object_pairs_hook=unique)
        slot = unsigned(mine['slot'])
        require(mine['operation']['stage'] == 'mine', 'invalid Original authorization')
        directory = request.parent.resolve(strict=True)
        panels = set()
        for worker in plan['workers']:
            if worker['command'] != 'follow-paid-claim' or job_selector(worker['assignment']) != selector:
                continue
            grant = pinned_json(worker['request'])
            op = grant['operation']
            if op['stage'] == 'replay':
                require(unsigned(grant['slot']) == slot, 'different G14 slot')
                root = op.get('replay_directory') or checked_file(worker['request']).parent
                panels.add(Path(root).resolve(strict=True))
        require(panels and directory not in panels and all(p.is_dir() for p in panels),
                'missing separate G14 custody directories')
        job_dir = outbox / job_directory(selector)
        if selector == selectors[0]:
            binding = None
        else:
            suffix = blake2b(b'registration.json').hexdigest()
            binding = job_dir/f'.palw-successor-{suffix}.json'
        if fresh:
            require(not os.path.lexists(job_dir) and not any(directory.glob('original-*.jsonl'))
                    and not any(next(p.glob(pattern), None) for p in panels for pattern in ('panel-*.jsonl','g14-*.jsonl')),
                    'previous paid assignment or worker journals')
        signer_pins = []
        if entry.get('panel_signers'):
            raw_signers = _file(manifest.parent / entry['panel_signers'], 1 << 20)
            signer_pins.append(sha256(raw_signers).hexdigest())
            for signer in json.loads(raw_signers, object_pairs_hook=unique):
                signer_pins.append(sha256(_file(signer['funding'], 64 << 10)).hexdigest())
        rows.append(dict(signerPins=signer_pins, miner=str(directory), panels=sorted(map(str, panels)), slot=slot,
                         decision=hash64(opening['accepted']), binding=str(binding) if binding else None, selector=selector,
                         predecessor=selector.split(':')[1] if binding else None,
                         firstAuthority=selectors[1].split(':')[1] if not binding else None, journal=str(journal),
                         mineDigest=sha256(raw).hexdigest(), requestDigest=sha256(registration).hexdigest()))
    require(rows[0]['miner'] != rows[1]['miner'] and rows[0]['decision'] == rows[1]['decision'],
            'use independent Original directories for the same approved decision')
    if selectors[1].startswith('eligible-after:'):
        origin, accepted, _ = eligible_after(selectors[1])
        require(origin == rows[0]['firstAuthority'] and accepted == rows[0]['decision'],
                'eligible assignment differs from the original YES')
    if not planning:
        require(plan.get('selectedInputsSha256') == target_digest(rows), 'changed short series inputs')
    return rows


def worker_pair(row, genesis):
    from t12_final_discovery import journal_target
    originals = list(Path(row['miner']).glob('original-*.jsonl'))
    require(len(originals) <= 1, 'ambiguous Original journals')
    if not originals:
        return None
    producer = originals[0]
    claim = hash64(producer.stem.removeprefix('original-'))
    matches = []
    for directory in row['panels']:
        for path in Path(directory).glob('g14-*.jsonl'):
            pin = journal_pin(path)
            header = read_journal(*pin)[0]
            if header['claim'] == claim:
                require(path.name == 'g14-' + hash64(header['duty']) + '.jsonl', 'wrong duty journal')
                matches.append(pin)
    require(len(matches) <= 1, 'ambiguous selected replay journals')
    if not matches:
        return None
    require(Path(row['journal']).is_file(), 'missing miner authority')
    if row['binding'] is None:
        binding = dict(assignment=row['selector'], authority=row['firstAuthority'], genesis=genesis)
    else:
        path = Path(row['binding'])
        require(path.parent.resolve(strict=True) == path.parent, 'unexpected miner outbox')
        binding = json.loads(_file(path, 2048), object_pairs_hook=unique)
        if row['predecessor'] is not None:
            require(binding.pop('predecessor', None) == row['predecessor'], 'wrong predecessor authority')
        if row.get('selector', '').startswith('eligible-after:'):
            from paid_autonomous_four import eligible_after
            origin, accepted, hops = eligible_after(row['selector'])
            require(origin == row['predecessor'] and accepted == row['decision'] == binding.pop('accepted', None)
                    and unsigned(binding.pop('max_hops', None)) == hops, 'different eligible binding')
    require(set(binding) == {'assignment', 'genesis', 'authority'} and binding['genesis'] == genesis,
            'different miner binding')
    evidence = dict(producer=journal_pin(producer), replay=matches[0], slot=row['slot'],
                    selectedBinding=binding, decision=row['decision'])
    require(journal_target(evidence)[0] == claim, 'Original journal name differs from Claim')
    return evidence


def bind_receipt(evidence, receipt):
    binding, cohort = evidence['selectedBinding'], receipt['cohort']
    require(binding['genesis'] == receipt['genesis']
            and all(hash64(binding[k]) == cohort[k] for k in ('assignment', 'authority'))
            and receipt['winner']['accepted'] == evidence['decision']
            and unsigned(receipt['slot']) == evidence['slot'], 'different selected paid Job')
    return dict(evidence, registration=hash64(receipt['winner']['registration']),
                reservation=hash64(receipt['reservation']))


def _ancestry(cohort):
    """Validate the native reader's newest-first chain, including its shared prefix."""
    generation = unsigned(cohort['generation'])
    edges = cohort.get('ancestry')
    require(generation > 0 and type(edges) is list and len(edges) == min(generation - 1, 64),
            'incomplete selected handover history')
    assignment, authority = hash64(cohort['assignment']), hash64(cohort['authority'])
    assignments, authorities, blocks = {assignment}, {authority}, set()
    for index, edge in enumerate(edges):
        require(type(edge) is dict and set(edge) == {
            'assignment', 'authority', 'generation', 'predecessor', 'parentAssignment', 'block'},
            'unexpected selected handover record')
        require(unsigned(edge['generation']) == generation - index
                and edge['assignment'] == assignment and edge['authority'] == authority
                and (index or edge['predecessor'] == cohort['predecessor']),
                'disconnected selected handover')
        assignment, authority = hash64(edge['parentAssignment']), hash64(edge['predecessor'])
        block = hash64(edge['block'])
        require(assignment not in assignments and authority not in authorities and block not in blocks,
                'repeated selected handover')
        assignments.add(assignment)
        authorities.add(authority)
        blocks.add(block)
    require(edges or cohort['predecessor'] is None, 'unexpected initial predecessor')
    return edges


def ordered(first, second, *, selector=None):
    a, b = first['final'], second['final']
    require(a['genesis'] == b['genesis'] and a['winner']['model'] == b['winner']['model']
            and a['winner']['accepted'] == b['winner']['accepted']
            and a['winner']['registration'] != b['winner']['registration']
            and all(a[k] != b[k] for k in ('claim', 'reservation', 'close', 'attempt', 'finalBlock'))
            and a['cohort']['assignment'] != b['cohort']['assignment'], 'expected distinct selected Jobs')
    prior, current = a['cohort'], b['cohort']
    distance = unsigned(current['generation']) - unsigned(prior['generation'])
    if selector is None or selector.startswith('successor-of:'):
        require(distance == 1 and prior['authority'] == current['predecessor']
                and selector in (None, 'successor-of:' + hash64(prior['authority'])),
                'expected consecutive selected Jobs')
        return []
    from paid_autonomous_four import eligible_after
    origin, accepted, hops = eligible_after(selector)
    require(origin == prior['authority'] and accepted == a['winner']['accepted'] and 1 <= distance <= hops,
            'selected successor outside authorized handover range')
    history, edges = _ancestry(prior), _ancestry(current)
    origin_edge = edges[distance - 1]
    require(origin_edge['predecessor'] == origin and origin_edge['parentAssignment'] == prior['assignment']
            and edges[distance:] == history[:len(edges) - distance], 'different selected ancestry')
    return [edge['block'] for edge in edges[:distance]]


def target_digest(rows):
    return sha256(json.dumps(rows, sort_keys=True, separators=(',', ':')).encode()).hexdigest()


def verify_fleets(reports, fleets, expected_peers=None):
    """Bind the native four-node reads to the same eight selected imports on both turns."""
    require(len(reports) == len(fleets) == 2, 'two selected fleet observations required')
    previous = prior_subset = None
    for report, fleet in zip(reports, fleets, strict=True):
        final, before, checkpoint = report['final'], report['fleet'], fleet['checkpoint']
        require(checkpoint == before['checkpoint'] and checkpoint['parent'] == hash64(final['finalBlock'])
                and checkpoint['block'] == hash64(final['committingChild'])
                and checkpoint['palwCommitment'] == hash64(final['committedRoot'])
                and checkpoint['genesis'] == hash64(final['genesis']), 'different selected Final checkpoint')
        peers = {}
        for node in fleet['nodes']:
            peer = node['peer']
            require(isinstance(peer, str) and peer.strip() and peer not in peers
                    and all(node[k] == checkpoint[k] for k in ('genesis', 'params', 'schedule'))
                    and unsigned(node['selectedDaa']) == unsigned(checkpoint['daa']), 'different local observer')
            peers[peer] = unsigned(node['importEpoch'])
        subset = {node['peer']: unsigned(node['importEpoch']) for node in before['nodes']}
        require(len(peers) == 8 and len(subset) == len(before['nodes']) == 4
                and subset.items() <= peers.items() and (previous is None or previous == peers)
                and (prior_subset is None or prior_subset == subset)
                and (expected_peers is None or set(expected_peers) == peers.keys()),
                'different peer or import generation in selected series')
        previous = peers
        prior_subset = subset
    return sorted(previous)


def latency_reader():
    directory = str(Path(__file__).resolve().parents[1]/'ops')
    if directory not in sys.path:
        sys.path.append(directory)
    import t13_resident_latency
    return t13_resident_latency


def direct_targets(plan):
    from paid_direct_profile import direct_profile, _pinned
    from tb1_paid_limits import durations
    from paid_model_admission_fleet import BASE
    topology = pinned_json(plan['topology'])
    profile = direct_profile(plan,topology)
    require(profile and plan['clock'] == {'mode':'wall'} and plan['firstPaidFinal']['selectedSeries'] is True,
            'expected a pinned W10 market release')
    durations(plan)
    root = Path(profile.profile[1]).parent
    auth = plan['directService']
    config = json.loads(_pinned(root,dict(path=str(root/'direct-resident-plan.json'),
                                         sha256=auth['residentSha256']),32<<20),object_pairs_hook=unique)
    service = profile.service
    model = hash64(config['model'])
    require(model == service['firstModel'] != BASE and config['decision'] == service['models'][model]['decision']
            and 2 <= len(config['job']['original_fee_inputs']) == len(config['job']['review_fee_inputs'])
            and len(service['peers']) == len(set(service['peers'])) == 8,
            'incomplete resident first-pair approval')
    extension = config.get('continuationSha256')
    if 'continuationSha256' in config:
        import re
        require('longRunLimits' in plan and isinstance(extension,str)
                and re.fullmatch('[0-9a-f]{64}',extension) and int(extension,16),
                'unapproved resident continuation')
    # The launch already pins both plans. A digest of the launch inside its own service plan is circular.
    from paid_direct_genesis import MAX_WIRE
    from tb1_control_history import contract
    candidate = service['candidates'][auth['candidateIndex']]
    control = contract(_file(Path(profile.profile[1]), MAX_WIRE), plan['manifestSha256'],
                       profile.minimal['base_profile_id'], max(service['activationDaa'],candidate['openDaa']),
                       candidate['terms'][0]['seats'])
    return dict(genesis=plan['genesis'],model=model,decision=hash64(config['decision']),profile=hash64(config['profile']),
                **({'carriage':control} if control else {}),
                slots=len(config['job']['original_fee_inputs']),peers=service['peers'],residentSha256=auth['residentSha256'],
                otherDecisions={hash64(m):hash64(d['decision']) for m,d in service['models'].items()
                                if 'longRunLimits' in plan and m not in (model,BASE)},
                params=plan['consensusParamsId'],schedule=plan['consensusScheduleId'],continuationSha256=extension)


def _resident_read(peer, scope, tip, first, count, start, check, reader=None, *, intake=False):
    """No transactions. Query the exact same selected sink throughout the native reads."""
    from palw_fleet_pin import identity, selected
    from devnet_genesis_service import native_digest,target_offers
    latency = latency_reader()
    pin = identity(peer)
    require(all(pin[k] == scope[k] for k in ('genesis','params','schedule')), 'different W10 observer')
    roots = set()

    def query(kind, suffix):
        check()
        response = peer.call('getPalwFenceSchedule',dict(view=kind,key=tip['block']+'/'+suffix))
        require(response['available'] is True and response['found'] is True
                and unsigned(response['nowDaa']) == tip['daa'], 'unavailable selected resident view')
        doc = json.loads(response['viewJson'],object_pairs_hook=unique)
        require(doc['found'] is True and doc['selectedBlock'] == tip['block'] and doc['kind'] == kind
                and doc['readOnly'] is True and unsigned(doc['version']) == 1
                and doc['genesis'] == pin['genesis'] and doc['consensusParamsId'] == pin['params']
                and doc['consensusScheduleId'] == pin['schedule'] and doc['importEpoch'] == str(pin['importEpoch'])
                and doc['selectedBlue'] == str(tip['blue']) and doc['selectedDaa'] == str(tip['daa'])
                and hash64(doc['nativeMinimalActivation']) == doc['configuredMinimalActivation'],
                'foreign selected W10 state')
        roots.add((hash64(doc['nativePostStateRoot']),doc['nativeMinimalActivation']))
        return doc['state']

    cycles,claims = [],{}
    lease = scope['lease']
    jobs = []
    for seq in range(first,scope['initialEnd']):
        c = query(latency.CYCLE,f'{lease}/{seq}')
        cycles.append(c)
        offers = target_offers(c,scope)
        jobs.extend(offers)
        # A later Claim must never delay the first receipt or supply it.
        wanted = {o['id'] for o in offers} if len(jobs)<=count else set()
        for slot in (c.get('exec') or {}).get('slots',[]):
            if slot['offer'] in wanted and slot['claim'] is not None:
                key = hash64(slot['claim'])
                require(key not in claims and len(claims)<2, 'unexpected extra resident Claim')
                claims[key] = query(latency.CLAIM,key)
        if len(jobs) >= 2 and scope['continuationSha256']:
            break
    if len(jobs)<(2 if intake else count) or (intake and jobs[1]['accepted']['block']==tip['block']):
        return None
    if len([r for r in claims.values() if r['nativeFinal']]) < count:
        return None
    require(len(roots)==1 and selected(peer,tip['block'])==tip, 'mixed selected snapshots')
    root,activation = roots.pop()
    points = set()
    from paid_direct_genesis import EDGE_VERSIONS
    originals = {} if scope.get('carriage',{}).get('version') in EDGE_VERSIONS else None
    for c in cycles:
        points.add(c['lease']['acceptedBlock'])
        if c['ready']:
            points.add(c['ready']['accepted']['block'])
        points.update(o['accepted']['block'] for o in c['offers'])
        points.update(cert['accepted']['block'] for cert in c['certificates'])
    for row in claims.values():
        if row['dualApproval']:
            points.add(row['dualApproval']['accepted']['block'])
        if row['nativeFinal']:
            if originals is not None:
                receipt = row.get('originalPayment')
                require(type(receipt) is dict, 'missing selected W12 Original debit')
                originals[receipt['source']['block']] = hash64(receipt['transaction'])
                points.update(receipt[key]['block'] for key in ('source','accepted'))
            block = row['nativeFinal']['block']
            if block == tip['block']:
                return None
            points.add(block)
    check()
    from tb1_control_history import path
    require(('carriage' in scope) == (reader is not None), 'missing or unexpected W11 reader')
    full = path(peer, scope['genesis'] if reader else start, tip['block'], check)
    require(start in full[:-1] and identity(peer) == pin, 'selected path lost direct start or changed import epoch')
    blocks = full[full.index(start):]
    points.add(blocks[1])
    if intake or count==2:
        second = jobs[1]['accepted']['block']
        require(second in blocks[:-1], 'missing second Job in selected ancestry')
        points.add(blocks[blocks.index(second)+1])
    for claim in claims.values():
        if claim['nativeFinal']:
            block = claim['nativeFinal']['block']
            require(block in blocks[:-1], 'missing Final in selected ancestry')
            points.update((block,blocks[blocks.index(block)+1]))
    headers = []
    for block in sorted(points):
        check()
        headers.append(selected(peer,block))
    body = dict(cycles=cycles,claims=claims,blocks=blocks,tip=tip,points=headers,
                nativePostStateRoot=root,activation=activation)
    if reader:
        body['carriage'] = reader.collect(peer, pin, tip['block'], full, check,
                                          activations=(start,cycles[0]['lease']['acceptedBlock']), originals=originals)
        require(identity(peer) == pin and selected(peer,tip['block']) == tip, 'changed W11 checkpoint or import')
    return pin['peer'],dict(importEpoch=pin['importEpoch'],selectedSha256=native_digest(body)),body


def _resident_pair(local, root, scope, guard, pins):
    from concurrent.futures import ThreadPoolExecutor
    from devnet_genesis_service import START,RESIDENT,HISTORY,INTAKE,DIRECT_PAIR,native_series,bound_observers,second_intake
    from palw_fleet_pin import selected, identity
    from misaka_wrpc_json import WsRpcError
    from tb1_short_plan import _publish, _encode
    def load(name):
        return json.loads(_file(root/name,4<<20),object_pairs_hook=unique)
    def save(name,value):
        path = root/name
        raw = _encode(value)
        require(len(raw) <= 32<<20, 'selected evidence exceeds the shutdown reader limit')
        _publish(path,raw,lambda _:None)
        return sha256(raw).hexdigest()

    start,resident = load(START),load(RESIDENT)
    grant = resident['resident']
    first = unsigned(grant['firstSequence'])
    require(grant['endSequenceExclusive']-first == scope['slots'], 'wrong approved initial intake range')
    scope.update(lease=hash64(grant['lease']),initialEnd=min(unsigned(grant['leaseEndSequenceExclusive']),
                                                              unsigned(grant['endSequenceExclusive'])))
    anchor = hash64(grant['initialSourceAnchor'])
    binding = {k:scope[k] for k in ('genesis','launchSha256','ledgerSha256')}
    observers = [identity(p) for p in local]
    readers = {}
    if 'carriage' in scope:
        from tb1_control_history import Reader
        readers = {id(p):Reader(pin,scope['carriage']) for p,pin in zip(local,observers,strict=True)}
    peers = [o['peer'] for o in observers]
    bound_observers(start,peers,scope['peers'],live=True)
    def sink(p):
        return hash64(p.call('getBlockDagInfo')['sink'])
    saved = []
    previous = None
    with ThreadPoolExecutor(max_workers=8) as pool:
        for count,intake in ((1,False),(1,True),(2,False)):
            while True:
                guard()
                head = sink(local[0])
                if head == previous or any(sink(p)!=head for p in local[1:]):
                    time.sleep(.5)
                    continue
                tip = selected(local[0],head)
                def observe(p):
                    return _resident_read(p,scope,tip,first,count,anchor,guard,readers.get(id(p)),intake=intake)
                tasks = []
                try:
                    # W11 must not serialize two long history scans against a moving sink.
                    if readers:
                        tasks = [pool.submit(observe,p) for p in local]
                        rows = [task.result() for task in tasks]
                        initial = rows[0]
                        if initial is None:
                            previous = head
                            continue
                    else:
                        initial = observe(local[0])
                        if initial is None:
                            previous = head
                            continue
                        tasks = [pool.submit(observe,p) for p in local[1:]]
                        rows = [initial,*[task.result() for task in tasks]]
                except (WsRpcError,ValueError):
                    for task in tasks:
                        task.exception()
                    guard()
                    if any(sink(p)!=head for p in local):
                        continue
                    raise
                if any(row is None for row in rows):
                    continue
                require(all(selected(p,head)==tip for p in local) and [identity(p) for p in local] == observers and [r[0] for r in rows] == peers,
                        'changed initial observer or import generation')
                evidence = dict(**binding,scope=scope,selected=initial[2],observers={p:r for p,r,_ in rows})
                finals = native_series(evidence,start,resident,scope,peers,count)
                pins()
                require(load(START)==start and load(RESIDENT)==resident,'changed direct setup evidence')
                if intake:
                    require(finals==saved, 'first Final changed before second intake')
                    admitted = second_intake(evidence,finals[0])
                    intake_digest = save(INTAKE,evidence)
                elif count == 1:
                    (root/'first-paid-final').mkdir(mode=0o700)
                    first_digest = save('first-paid-final/report.json',evidence)
                    saved = finals
                    save('first-selected.json',dict(launchSha256=scope['launchSha256'],workerStart=scope['baseline'],
                         reportSha256=first_digest,claim=finals[0]['claim'],finalBlock=finals[0]['finalBlock'],
                         observedNs=time.monotonic_ns(),qualification=False))
                else:
                    require(finals[:1] == saved,'first native Final left the selected path')
                    require(second_intake(evidence,finals[0])==admitted, 'different second Job after intake')
                    second_digest = save(HISTORY,evidence)
                    save('selected-pair.json',dict(scope=DIRECT_PAIR,launchSha256=scope['launchSha256'],
                         workerStart=scope['baseline'],reports=[first_digest,second_digest],intakeSha256=intake_digest,
                         claims=[j['claim'] for j in finals],qualification=False))
                break


def run(launch, digest, root, deadline, inputs_digest, baseline, ledger_digest=None):
    from misaka_wrpc_json import WsRpc
    from paid_autonomous_four import checked_file
    from paid_model_admission_fleet import observer_ports
    from palw_fleet_pin import observe_eight_local, selected
    from protected_registration_workflow import write_new
    from t12_paid_final import ordinary_profile, collect_discovered
    pin = dict(path=launch, sha256=digest)
    plan = pinned_json(pin)
    rows = targets(plan)
    require(target_digest(rows) == inputs_digest, 'different authorized series')
    reader = checked_file(plan['firstPaidFinal']['reader'])
    if 'directService' not in plan:
        isolated, ports = ordinary_profile(launch)
    all_ports = observer_ports(pinned_json(plan['topology'])['node'], eight=True)

    def check():
        require(time.monotonic() < deadline, 'paid series observation expired')

    def pins():
        check()
        require(pinned_json(pin) == plan and checked_file(plan['firstPaidFinal']['reader']) == reader
                and targets(plan) == rows, 'changed paid series')

    names = ('first-paid-final', 'second-paid-final')
    with ExitStack() as stack:
        connections = {port: stack.enter_context(closing(WsRpc(port=port, timeout=30))) for port in all_ports}
        if 'directService' in plan:
            require(ledger_digest and len(ledger_digest)==64, 'missing initial ledger pin')
            scope = dict(rows,launchSha256=digest,baseline=hash64(baseline),ledgerSha256=ledger_digest)
            return _resident_pair(list(connections.values()),root,scope,check,pins)
        peers = [connections[port] for port in ports]
        local = list(connections.values())
        reports = []
        previous = hash64(baseline)
        for row, name in zip(rows, names, strict=True):
            check()
            evidence = worker_pair(row, plan['genesis'])
            while evidence is None:
                check()
                time.sleep(min(1, max(0, deadline-time.monotonic())))
                evidence = worker_pair(row, plan['genesis'])
            report = collect_discovered(peers, evidence, reader, root/name, until=deadline,
                                        isolated=isolated, watch=check, check_pins=pins)
            final = report['final']
            handovers = []
            if not reports:
                cohort = final['cohort']
                require(row['selector'] == cohort['assignment'] and row['firstAuthority'] == cohort['authority'],
                        'first paid assignment differs from authorization')
            else:
                handovers = ordered(reports[0], report, selector=row['selector'])
            for peer in local:
                check()
                blue = selected(peer, final['close'])['blue']
                require(selected(peer, previous)['blue'] < blue,
                        'EXEC did not follow the prior selected milestone')
                for block in handovers:
                    check()
                    parent_blue = selected(peer, block)['blue']
                    require(parent_blue < blue, 'selected handovers reordered before EXEC')
                    blue = parent_blue
            reports.append(report)
            previous = final['finalBlock']
            if len(reports) == 1:
                # Publish atomically. The second turn may still miss eligibility.
                from tb1_short_plan import _publish, _encode
                pins()
                raw = _file(root/name/'report.json', 4 << 20)
                require(json.loads(raw, object_pairs_hook=unique) == report, 'changed first Final')
                mark = dict(launchSha256=digest, workerStart=baseline, reportSha256=sha256(raw).hexdigest(),
                            claim=final['claim'], finalBlock=previous, observedNs=time.monotonic_ns(), qualification=False)
                _publish(root/'first-selected.json', _encode(mark), lambda _: None)
        # The first Final could have left the selected chain during the second turn.
        digests, fleets = [], []
        for row, report, name in zip(rows, reports, names, strict=True):
            check()
            before = report['fleet']
            current = observe_eight_local(local, before['checkpoint']['block'])
            fleets.append(current)
            evidence = worker_pair(row, plan['genesis'])
            bind_receipt(evidence, report['final'])
            require(all(evidence[key][1] == report['workerReplay'][label + 'JournalSha256']
                        for key, label in [('producer','producer'), ('replay','replay')]), 'journal changed after Final')
            raw = _file(root/name/'report.json', 4 << 20)
            require(json.loads(raw, object_pairs_hook=unique) == report, 'changed Final report')
            digests.append(sha256(raw).hexdigest())
        verify_fleets(reports, fleets)
        pins()
        write_new(root/'selected-pair.json', dict(scope='two isolated paid Finals', launchSha256=digest,
                  workerStart=baseline, claims=[r['final']['claim'] for r in reports],
                  reports=digests, fleets=fleets, selector=rows[1]['selector'], qualification=False))


if __name__ == '__main__':
    _, launch, digest, root, until, inputs, baseline, *ledger = sys.argv
    run(Path(launch), digest, Path(root), float(until), inputs, baseline,*ledger)

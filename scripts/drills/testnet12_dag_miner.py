"""Read-only paid-series occurrence diagnostics. Never attests to a win or inclusion."""
import hashlib
import json
from collections import defaultdict

from paid_inference_timing import match_paid_starts, read_observations
from testnet12_dag_parallel import anchor_timing, decimal, digest, distinct, label, number, require, rows

PHASES = ('inference_started', 'inference_finished', 'paid_ticket_evaluated')


def attempts(events, genesis, configs):
    observed = {}
    for row in events:
        kind = row['kind']
        if kind not in PHASES:
            continue
        node = row['node_id']
        require(row['config_sha256'] == configs[node] and row['genesis'] == genesis
                and row['identity_complete'] is True and row['job_id_basis'] == 'signed_exec_slot_reservation'
                and row['timestamp_basis'] == 'occurrence' and row['role'] == 'miner',
                'unexpected paid inference origin')
        attempt = label(row['attempt_id'])
        require(attempt.startswith(row['observer_session_id']+':'), 'attempt belongs to another process')
        identity = dict(node=node, pid=row['process_id'], bootId=label(row['boot_id']),
                        network=digest(row['network_id']), descriptor=digest(row['descriptor']),
                        registration=digest(row['registration_id']), slot=decimal(row['exec_slot']),
                        reservation=digest(row['job_id']), executionAnchor=digest(row['execution_anchor']),
                        attemptLabel=digest(row['attempt_label'], 64), attemptId=attempt)
        # Older snapshots have no model fields. Never infer these from the
        # selected slot or accept an identity change at finish / Ticket.
        identity.update(model=row.get('model_id'), inventory=row.get('inventory_root'),
                        owner=row.get('owner_id'), producer=row.get('producer_id'),
                        workerPath=row.get('worker_path'))
        ns = decimal(row['host_monotonic_ns'])
        if kind == PHASES[0]:
            require(attempt not in observed and row['details']['outcome'] == 'started', 'repeated inference start')
            observed[attempt] = dict(**identity, startNs=ns, stage='started')
            continue
        record = observed.get(attempt)
        require(record and all(record[k] == v for k, v in identity.items()), 'attempt changed during inference')
        if kind == PHASES[1]:
            require(record['stage'] == 'started' and ns >= record['startNs'], 'wrong inference finish order')
            record.update(finishNs=ns, inferenceNs=ns-record['startNs'],
                          stage='finished' if row['details']['outcome'] == 'ok' else 'failed')
            continue
        won = row['details']['qualified']
        require(record['stage'] == 'finished' and ns >= record['finishNs'] and type(won) is bool
                and (won or row.get('claim_id') is None), 'ticket without successful inference')
        record.update(ticketNs=ns, stage='qualified' if won else 'miss',
                      claim=digest(row['claim_id']) if won else None)
    return list(observed.values())


def join_slots(records, cycle):
    # paid_hex64 job_id denotes the signed reservation, not offer.job.
    anchor = cycle['executionAnchor']
    require(anchor is not None, 'EXEC not yet selected')
    slots = cycle['slots']
    linked = []
    for row in records:
        if row['executionAnchor'] != anchor:
            continue
        require(row['slot'] < len(slots), 'unknown EXEC slot')
        slot = slots[row['slot']]
        require(row['reservation'] == slot['reservation'], 'changed EXEC reservation')
        match = slot['claim'] is not None and slot['claim'] == row.get('claim')
        link = dict(attemptId=row['attemptId'], job=slot['job'], reservation=slot['reservation'],
                    selectedClaim=slot['claim'], sameClaim=match)
        if match and 'outcomes' in cycle:
            outcome = cycle['outcomes']['slots'][row['slot']]
            require(outcome['claim'] == row['claim'] and outcome['slot'] == row['slot']
                    and all(outcome[k] == row[k] for k in ('registration', 'attemptLabel') if k in outcome),
                    'selected claim differs from miner registration or attempt')
            link.update(checkedRegistration='registration' in outcome, checkedAttempt='attemptLabel' in outcome,
                        finalId=outcome.get('finalId'), certificate=outcome.get('certificate'))
        linked.append(link)
    return linked


def overlap(events, threshold):
    """Sweep half-open intervals. Retries of one identity never add a seat."""
    active = defaultdict(int)
    peak = duration = 0
    previous = None
    for ns, delta, identity in sorted(events):
        if previous is not None and ns > previous:
            peak = max(peak, len(active))
            if len(active) >= threshold:
                duration += ns - previous
        active[identity] += delta
        if not active[identity]:
            del active[identity]
        previous = ns
    return peak, duration


def fleet_overlap(records, plan):
    """Measure completed computation only. A Ticket miss is still inference."""
    expected = {job['reservation']: (review, job)
                for review in plan['reviews'] for job in review['jobs']}
    intervals = []
    for row in records:
        if row['reservation'] not in expected:
            continue
        review, job = expected[row['reservation']]
        require(row['workerPath'] == 'paid_hex64' and row['network'] == plan['network']
                and row['bootId'] == plan['bootId'] and row['node'] == review['nodeId']
                and row['producer'] == review['miner'] and row['executionAnchor'] == job['execClose']
                and all(row[k] == review[k] for k in ('model', 'inventory', 'owner'))
                and all(row[k] == job[k] for k in ('registration', 'descriptor', 'slot')),
                'attempt identity differs from fleet plan')
        if row['stage'] in ('finished', 'qualified', 'miss'):
            intervals.append((row['startNs'], row['finishNs'], row['model']))
    result = {}
    for phase in plan['windows']:
        start, end = phase['startNs'], phase['endNs']
        required = {r['model'] for r in plan['reviews']} - {phase['affected']}
        observed = set()
        events = []
        for a, b, model in intervals:
            left, right = max(start, a), min(end, b)
            if left < right and model in required:
                events.extend([(left, 1, model), (right, -1, model)])
                observed.add(model)
        peak, duration = overlap(events, len(required))
        result[phase['name']] = dict(requiredModels=sorted(required), completedModels=sorted(observed),
            observedPeakModels=peak, simultaneousNs=duration, fullOverlapObserved=duration > 0)
    return result


def inference_overlap(records):
    """Measure [start, finish) for distinct reservations on one host boot per EXEC."""
    groups = defaultdict(list)
    for r in records:
        groups[r['bootId'], r['executionAnchor']].append(r)
    observations = []
    for (boot, anchor), group in sorted(groups.items()):
        events = []
        complete = {r['reservation'] for r in group if r['stage'] in ('finished', 'qualified', 'miss')}
        for r in group:
            if r['stage'] in ('finished', 'qualified', 'miss') and r['finishNs'] > r['startNs']:
                events.extend([(r['startNs'], 1, r['reservation']), (r['finishNs'], -1, r['reservation'])])
        peak, duration = overlap(events, 2)
        observations.append(dict(bootId=boot, executionAnchor=anchor, completedReservations=len(complete),
                                 excludedAttempts=sum(r['stage'] in ('failed', 'started') for r in group),
                                 peakConcurrentReservations=peak, parallelNs=duration))
    return observations


def replay_pair(award, manifest, files, events, read, *, fleet=False):
    """Rebuild the exact award-time prefix, then cross-check the stopped log."""
    timing = dict(award['paidInferenceTiming'])
    evidence = award['evidence']
    mode = manifest['clock']['mode']
    require(award['outcome'] == 'four_node_award_overlap'
            and evidence['genesis'] == manifest['genesis']
            and award['timingSourceCommit'] == manifest['sourceCommit']
            and award['clockMode'] == mode, 'award belongs to another run')
    local = {item['path'].rsplit('/', 1)[-1]: item for item in files}
    cut = {}
    for snapshot in rows(timing.pop('telemetryFiles'), len(files)):
        # Never open a path supplied by the report. Archives can be relocated.
        name = snapshot['path'].rsplit('/', 1)[-1]
        require(name in local and name not in cut, 'unknown or repeated award telemetry')
        size = number(snapshot['observedBytes'], 1)
        seq = number(snapshot['lastSequence'], 1)
        require(size <= local[name]['observedBytes'] and seq <= local[name]['lastSequence'],
                'award prefix extends beyond stopped log')
        raw = read('timing/'+name)
        require(hashlib.sha256(raw).hexdigest() == local[name]['prefixSha256']
                and raw[size-1:size] == b'\n' and raw.count(b'\n', 0, size) == seq
                and hashlib.sha256(raw[:size]).hexdigest() == snapshot['prefixSha256'],
                'award telemetry prefix changed')
        cut[name] = seq
    # Other fleet miners may open their first session after this pair.
    # Never omit a session of the measured miner or change a legacy replay.
    if not fleet:
        require(cut.keys() == local.keys(), 'missing award telemetry session')
    prefix = [r for r in events if int(r['observation_seq']) <= cut.get(r['output_basename'], 0)]
    archived = 'settlementPolicy' not in award.get('timingProfile', {})
    actual = match_paid_starts(prefix, evidence, mode, archived=archived)
    if fleet:
        require(all(r['output_basename'] in cut for r in events if r['node_id'] == actual['nodeId']),
                'missing award miner session')
    require(actual == match_paid_starts(events, evidence, mode, archived=archived),
            'later observations change award timing')
    # Earlier reports lack these fields. Both identities must still be derived
    # from occurrences and the original ledger references, even on legacy runs.
    if 'intervalPolicy' not in timing:
        # Replay the archived clock flag with its original meaning. This is
        # a format compatibility check, never a verdict on a new pair.
        actual.pop('intervalPolicy')
        actual['wallClockQualification'] = mode == 'wall' and actual['within600Seconds']
    timing.setdefault('nodeId', actual['nodeId'])
    timing['jobs'] = [dict(job) for job in rows(timing['jobs'], 2)]
    for job, expected in zip(timing['jobs'], actual['jobs'], strict=True):
        job.setdefault('execClose', expected['execClose'])
    require(json.dumps(timing, sort_keys=True) == json.dumps(actual, sort_keys=True),
            'reported award timing differs from paid worker occurrences')
    return actual


def stopped_miners(directory, cycle=None, *, fleet_plan=None):
    inputs = {}

    def read(name, limit=4 << 20):
        path = directory / name
        require(path.is_file() and not path.is_symlink(), 'missing or indirect input '+name)
        with path.open('rb') as f:
            raw = f.read(limit+1)
        require(len(raw) <= limit, 'oversized '+name)
        inputs[name] = hashlib.sha256(raw).hexdigest()
        return raw

    def load(name):
        return json.loads(read(name), object_pairs_hook=distinct)

    manifest = load('manifest.json')
    genesis = digest(manifest['genesis'])
    commit = digest(manifest['sourceCommit'], 40)
    binary = digest(manifest['workerBinary']['sha256'], 64)
    pids, configs, misses = {}, {}, defaultdict(list)
    for i, worker in enumerate(rows(manifest['workers'], 256)):
        if worker['command'] != 'mine-paid-series':
            continue
        node = f'miner-{i}'
        start = load(f'worker-{i}-started.json')
        config = 'timing/'+node+'.json'
        settings = load(config)
        require(start['index'] == i and start['sourceCommit'] == commit and start['binarySha256'] == binary
                and start['executable'] == manifest['workerBinary']['path']
                and settings['node_id'] == node and settings['run_id'] == 'local-paid'
                and start['timingConfig'].endswith('/'+config), 'worker identity changed')
        configs[node] = inputs[config]
        pids[node] = {number(start['pid'], 1)}
        for line in read(f'worker-{i}.stdout', 16 << 20).splitlines():
            if not line.startswith(b'{'):
                continue
            packet = json.loads(line, object_pairs_hook=distinct)
            if packet.get('outcome') == 'ticket_misses_target':
                packet = packet['record']
            result = packet.get('result')
            if not isinstance(result, dict) or result.get('outcome') != 'ticket_misses_target':
                continue
            target = digest(result['target'], 66)
            ticket = digest(result['ticket'], 64)
            require(result['transactions'] == [] and target == packet['targetHex']
                    and int(ticket, 16) >= int(target, 16), 'inconsistent CLI miss')
            key = (node, packet['registrationKey'], packet['close'], number(packet['slot']),
                   packet['descriptor'], packet['attempt'])
            misses[key].append(dict(ticket=ticket, target=target))
    require(pids and not (directory/'timing').is_symlink(), 'no local paid-series telemetry')
    require(sum(1 for _ in (directory/'timing').glob('events.*.jsonl')) <= 16 * len(pids),
            'too many worker sessions')
    events, files = read_observations(directory/'timing', pids, binary, stopped=True)
    for item in files:
        name = item['path'].split('/')[-1]
        status = load('timing/'+name+'.status.json')
        require(status['output_basename'] == name and status['source_build_sha256'] == binary
                and status['node_id'] in pids and status['run_id'] == 'local-paid'
                and decimal(status['last_written_sequence']) == item['lastSequence']
                and decimal(status['written_bytes']) == item['observedBytes']
                and hashlib.sha256(read('timing/'+name)).hexdigest() == item['prefixSha256'],
                'telemetry changed or has an unrecorded suffix')
    require(files, 'no telemetry snapshots')
    records = attempts(events, genesis, configs)
    require(len({r['network'] for r in records}) <= 1, 'mixed network domains')
    first = defaultdict(dict)
    for r in records:
        if r['stage'] == 'miss':
            key = tuple(r[k] for k in ('node', 'registration', 'executionAnchor', 'slot', 'descriptor', 'attemptLabel'))
            if misses[key]:
                r['cliMiss'] = misses[key].pop()
        key = (r['reservation'], r['executionAnchor'], r['slot'])
        times = first[(r['node'], r['bootId'])]
        times[key] = min(times.get(key, r['startNs']), r['startNs'])
    require(not any(misses.values()), 'CLI miss without matching telemetry')
    clocks = []
    for (node, boot), times in first.items():
        ordered = sorted(times.values())
        clocks.append(dict(node=node, bootId=boot, intervalsNs=[b-a for a, b in zip(ordered, ordered[1:])],
                           byExecutionAnchor=anchor_timing((key[1], ns) for key, ns in times.items())))
    report = dict(qualification=False, diagnosticOnly=True, genesis=genesis, sourceCommit=commit,
                  workerSha256=binary, clockMode=manifest['clock']['mode'], observedStarts=len(records),
                  observedQualified=sum(r['stage'] == 'qualified' for r in records),
                  observedMisses=sum(r['stage'] == 'miss' for r in records),
                  cliCheckedMisses=sum('cliMiss' in r for r in records),
                  attempts=records, clocks=clocks, inferenceOverlap=inference_overlap(records), inputs=inputs)
    award = directory/'award-report.json'
    if award.exists() or award.is_symlink():
        summary = load('award-report.json')
        if summary['outcome'] in ('paid_fleet_worker_failure', 'incomplete_model_award_pairs'):
            require(summary.get('qualification') is False and isinstance(summary.get('reviews'), dict),
                    'invalid failed fleet report')
            # Diagnose timing independently. No failed or partial review
            # contributes awards, even for miners that remained operational.
            report['failedFleet'] = dict(outcome=summary['outcome'], qualification=False,
                                         reviewedAwardsAccepted=0, reportSha256=inputs['award-report.json'])
        elif 'reviews' in summary:
            from paid_fleet_slots import fleet_reviews
            pairs = fleet_reviews(summary, report, initial=manifest.get('genesisModels'))
            replayed = {}
            for model, pair in pairs.items():
                require(load('award-report.json.' + model + '.json') == pair, 'individual award report differs')
                replayed[model] = replay_pair(pair, manifest, files, events, read, fleet=True)
                for job in replayed[model]['jobs']:
                    winners = [r for r in records if r.get('claim') == job['claim']]
                    require(winners and all(r['model'] == model and r['reservation'] == job['job']
                                            for r in winners), 'award model differs from miner')
            report['replayedPairs'] = replayed
        else:
            report['replayedPair'] = replay_pair(summary, manifest, files, events, read)
    if cycle is not None:
        require(cycle['genesis'] == genesis and cycle['params'] == manifest['consensusParamsId'], 'different miner ledger')
        report['selectedSlots'] = join_slots(records, cycle)
    if fleet_plan is not None:
        from paid_inference_timing import measure_fleet_cadence
        require(fleet_plan['genesis'] == genesis and fleet_plan['sourceCommit'] == commit and
                fleet_plan['workerSha256'] == binary and fleet_plan['clockMode'] == report['clockMode'],
                'fleet plan differs from recorded run')
        report['fleetCadence'] = measure_fleet_cadence(events, fleet_plan)
        report['fleetOverlap'] = fleet_overlap(records, fleet_plan)
    return report

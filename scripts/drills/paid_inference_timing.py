"""Measure ordinary local paid-miner inference against the four-node award review."""
from collections import defaultdict
from concurrent.futures import Future
import json
import hashlib
import os
from pathlib import Path
import re
import subprocess
from threading import Thread
import time

from protected_claim_observation import hash64, require
from rfc12_acceptance_observe import sha256_file


def _exclusive(path):
    return open(path, 'xb', opener=lambda name, flags: os.open(name, flags, 0o600))


def _save(path, data):
    with _exclusive(path) as stream:
        stream.write(json.dumps(data, sort_keys=True).encode() + b'\n')
        stream.flush()
        os.fsync(stream.fileno())


def _public_record(line):
    # Do not archive the full miner packet, signed transactions, arguments or stderr.
    if not line.startswith(b'{'):
        return None
    packet = json.loads(line)
    def fields(names, numbers):
        out = {k: packet[k] for k in names}
        require(all(isinstance(x, str) and re.fullmatch('[0-9a-f]{128}', x) for x in out.values()),
                'invalid miner observation digest')
        for key in numbers:
            value = packet[key]
            require(type(value) is int and 0 <= value < 2**64, 'invalid miner observation number')
            out[key] = value
        return out

    if packet.get('outcome') == 'original_included':
        return dict(fields(('claim', 'originalBlock', 'execClose', 'certificate', 'sink', 'selectedParent', 'stateRoot'),
                           ('slot', 'deadline')), outcome='original_included')
    if packet.get('outcome') == 'ticket_misses_target':
        packet = packet['record']
    result = packet.get('result')
    if not isinstance(result, dict) or result.get('outcome') != 'ticket_misses_target':
        return None  # A recovered miss without a new execution has no result packet.
    out = fields(('registrationKey', 'close', 'descriptor'), ('slot',))
    require(result['transactions'] == [] and packet['targetHex'] == result['target']
            and re.fullmatch('[0-9a-f]{66}', result['target']) and re.fullmatch('[0-9a-f]{64}', result['ticket'])
            and re.fullmatch('[0-9a-f]{64}', packet['attempt']), 'invalid miner miss')
    return dict(out, targetHex=packet['targetHex'], attempt=packet['attempt'],
                result={k: result[k] for k in ('outcome', 'ticket', 'target', 'transactions')})


def _capture(source, output, path, done):
    # Only publish a stopped, complete stream. A lost writer or a truncated
    # line must leave the required .stdout absent for the offline reader.
    try:
        with source, output:
            while line := source.readline((16 << 20) + 1):
                require(len(line) <= 16 << 20 and line.endswith(b'\n'), 'incomplete or oversized miner stdout')
                row = _public_record(line)
                if row is not None:
                    output.write(json.dumps(row).encode() + b'\n')
                    require(output.tell() <= 16 << 20, 'oversized stopped miner stdout')
            output.flush()
            os.fsync(output.fileno())
        os.link(output.name, path)
        os.unlink(output.name)
    except BaseException as exc:
        done.set_exception(exc)
    else:
        done.set_result(None)


class PaidInferenceTiming:
    def __init__(self, directory, workers, *, fleet=None, report=None):
        self.captures = []
        self.fleet = fleet
        if fleet is not None:
            root = directory.parent.resolve(strict=True)
            require(directory.name == 'timing' and root.is_dir() and not directory.parent.is_symlink()
                    and not os.path.lexists(directory), 'expected a new timing directory in a dedicated run directory')
            require(report is None or (report.name == 'award-report.json' and report.parent.resolve(strict=True) == root),
                    'fleet award report must be award-report.json beside timing')
            require(not os.path.lexists(root / 'award-report.json'), 'stale fleet award report')
            binary = fleet['workerBinary']
            require(len(workers) == len(fleet['workers']) <= 256 and
                    Path(binary['path']).resolve(strict=True) == Path(workers[0][0]).resolve(strict=True)
                    and sha256_file(workers[0][0]) == binary['sha256'], 'changed fleet worker identity')
            for i, worker in enumerate(fleet['workers']):
                if worker['command'] == 'mine-paid-series':
                    for suffix in ('-started.json', '.stdout', '.stdout.partial'):
                        require(not os.path.lexists(root / f'worker-{i}{suffix}'), 'existing miner evidence')
            # Never copy launch inputs such as a heartbeat permit or fee authorizations.
            canonical = json.dumps(fleet, sort_keys=True).encode()
            public = dict(genesis=fleet['genesis'], sourceCommit=fleet['sourceCommit'],
                          consensusParamsId=fleet['consensusParamsId'], clock=dict(mode=fleet['clock']['mode']),
                          workerBinary=dict(path=binary['path'], sha256=binary['sha256']),
                          workers=[dict(command=w['command']) for w in fleet['workers']],
                          launchManifestCanonicalSha256=hashlib.sha256(canonical).hexdigest())
            path = root / 'manifest.json'
            if os.path.lexists(path):
                require(not path.is_symlink() and path.is_file() and path.stat().st_size <= 4 << 20
                        and json.dumps(json.loads(path.read_bytes()), sort_keys=True).encode() in
                        (canonical, json.dumps(public, sort_keys=True).encode()), 'different worker evidence manifest')
            else:
                _save(path, public)
        directory.mkdir(mode=0o700)
        self.directory = directory.resolve()
        self.configs = {}
        self.pids = {}
        self.binary = sha256_file(workers[0][0])
        for index, command in enumerate(workers):
            miner = fleet['workers'][index]['command'] == 'mine-paid-series' if fleet is not None else 'mine-paid-series' in command
            if not miner:
                continue
            node = f'miner-{index}'
            config = self.directory / f'{node}.json'
            config.write_text(json.dumps(dict(version=1, run_id='local-paid', node_id=node,
                output=str(self.directory / 'events'), maximum_bytes=4 << 20, maximum_sessions=16)))
            self.configs[index] = config
            self.pids[node] = set()

    def start(self, index, command, popen):
        config = self.configs[index]
        env = dict(os.environ, PALW_RUNTIME_EVENTS_CONFIG=str(config))
        if self.fleet is None:
            proc = popen(command, env=env)
        else:
            root = self.directory.parent
            path = root / f'worker-{index}.stdout'
            output = _exclusive(path.with_suffix('.stdout.partial'))
            proc = None
            try:
                proc = popen(command, env=env, stdout=subprocess.PIPE)
                _save(root / f'worker-{index}-started.json', dict(index=index, pid=proc.pid, binarySha256=self.binary,
                      sourceCommit=self.fleet['sourceCommit'], executable=self.fleet['workerBinary']['path'],
                      timingConfig=str(config)))
                done = Future()
                Thread(target=_capture, args=(proc.stdout, output, path, done), daemon=True).start()
                self.captures.append(done)
            except BaseException:
                if proc is not None:
                    if proc.poll() is None:
                        proc.terminate()
                    try:
                        proc.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait()
                    proc.stdout.close()
                output.close()
                raise
        self.pids[config.stem].add(proc.pid)
        return proc

    def check_capture(self, *, stopped=False):
        for done in self.captures:
            if stopped or done.done():
                done.result(timeout=10)

    def _observations(self):
        return read_observations(self.directory, self.pids, self.binary)

    def model_cadence(self, review):
        rows, files = self._observations()
        result = measure_model_cadence(rows, review)
        result['telemetryFiles'] = files
        return result

    def fleet_cadence(self, plan):
        rows, files = self._observations()
        result = measure_fleet_cadence(rows, plan)
        result['telemetryFiles'] = files
        return result

    def model_isolation(self, control, candidate, fault_names):
        # Use a single snapshot of the supervised miners, including any retries.
        rows, files = self._observations()
        result = measure_model_isolation(rows, control, candidate, fault_names)
        result['telemetryFiles'] = files
        return result

    def report(self, evidence, chain_clock_mode):
        rows, files = self._observations()
        result = match_paid_starts(rows, evidence, chain_clock_mode)
        result['telemetryFiles'] = files
        return result


def read_observations(directory, pids, binary, *, stopped=False):
    rows = []
    files = []
    for path in sorted(directory.glob('events.*.jsonl')):
        status_path = path.with_name(path.name + '.status.json')
        if stopped:
            require(not path.is_symlink() and path.is_file() and not status_path.is_symlink()
                    and status_path.is_file() and status_path.stat().st_size <= 65536, 'invalid stopped event path')
        for retry in range(4):
            try:
                status = json.loads(status_path.read_bytes())
                break
            except json.JSONDecodeError:
                if retry == 3:
                    raise
                time.sleep(.02)

        require(status['state'] == 'active' and status['dropped_events'] == '0', 'miner telemetry lost events')
        size = int(status['written_bytes'])
        require(0 < size <= 4 << 20, 'invalid telemetry size')
        with path.open('rb') as stream:
            data = stream.read(size)
        require(len(data) == size, 'short telemetry snapshot')
        events = [json.loads(line) for line in data.splitlines()]
        require(events and len(events) == int(status['last_written_sequence']), 'incomplete miner telemetry')
        for n, row in enumerate(events, 1):
            require(row['schema'] == 'palw-runtime-events-v1' and row.get('_fixture') is None
                    and row['run_id'] == 'local-paid' and row['observer_session_id'] == status['observer_session_id']
                    and row['process_id'] in pids.get(row['node_id'], ()) and row['source_build_sha256'] == binary
                    and row['output_basename'] == path.name and int(row['observation_seq']) == n
                    and row['dropped_before'] == '0', 'unexpected miner occurrence source')
            if stopped:
                require(status['schema'] == 'palw-runtime-events-status-v1'
                        and status['node_id'] == row['node_id'] and status['output_basename'] == path.name
                        and row['observer_session_id'].startswith(str(row['process_id'])+'-')
                        and row['process_start_identity']['pid'] == row['process_id'],
                        'stopped telemetry worker identity differs')
            if row.get('worker_path') == 'paid_hex64':
                rows.append(row)
        files.append(dict(path=str(path), observedBytes=len(data), lastSequence=len(events),
                          prefixSha256=hashlib.sha256(data).hexdigest()))
    return rows, files


class NonConsecutiveAwards(ValueError):
    """Both awards have observed starts, but another Job intervened."""


def _selected_identity(award, *, archived):
    # The registration key and producer actor are not the carrier transaction
    # hash and bond outpoint. Older reports can lack the selected slot identity.
    if 'identityScope' not in award and (archived or 'canonicalAttempt' not in award):
        return {}
    require(award.get('identityScope') == 'selected_awarded_slot_only', 'missing selected award identity')
    return {field: hash64(award.get(key)) for field, key in (
        ('registration_id', 'registrationKey'), ('model_id', 'model'), ('inventory_root', 'inventory'),
        ('descriptor', 'descriptor'), ('owner_id', 'owner'), ('producer_id', 'producer'))}


def _exec_slot(value):
    # Native telemetry uses decimal strings. Older normalized events use ints.
    if type(value) is str:
        require(re.fullmatch(r'0|[1-9][0-9]{0,19}', value), 'invalid paid EXEC slot')
        value = int(value)
    require(type(value) is int and 0 <= value < 2**64, 'invalid paid EXEC slot')
    return value


def match_paid_starts(rows, evidence, chain_clock_mode, *, archived=False):
    require(chain_clock_mode in ('wall', 'accelerated'), 'missing or unknown chain clock')
    # The supervisor may observe multiple miners. Identify the award worker
    # before grouping attempts, so a different worker cannot mask a retry.
    claims = {evidence[name]['claim'] for name in ('first', 'second')}
    miners = {r['node_id'] for r in rows if r['kind'] == 'paid_ticket_evaluated'
              and r.get('claim_id') in claims}
    require(len(miners) == 1, 'job starts do not belong to the same ordinary miner')
    miner = miners.pop()
    starts = defaultdict(list)
    attempts = defaultdict(dict)
    boots = set()
    networks = set()
    runtime = any(r['node_id'] == miner and 'observer_session_id' in r for r in rows)
    for row in rows:
        if row['node_id'] != miner:
            continue
        require(row['genesis'] == evidence['genesis'] and row['timestamp_basis'] == 'occurrence'
                and row['role'] == 'miner' and row['boot_id'], 'invalid paid inference occurrence')
        kind = row['kind']
        if kind not in ('inference_started', 'inference_finished', 'paid_ticket_evaluated'):
            continue
        _exec_slot(row.get('exec_slot'))
        if runtime:
            session = row.get('observer_session_id')
            pid = row.get('process_id')
            require(type(pid) is int and pid > 0 and isinstance(session, str) and session.startswith(f'{pid}-')
                    and isinstance(row.get('attempt_id'), str) and row['attempt_id'].startswith(session+':')
                    and row.get('identity_complete') is True
                    and row.get('worker_path') == 'paid_hex64' and isinstance(row.get('network_id'), str) and row['network_id']
                    and row.get('job_id_basis') == 'signed_exec_slot_reservation', 'invalid paid inference runtime identity')
            networks.add(row['network_id'])
            require(len(networks) == 1, 'paid inference changed network')
        stamp = row['host_monotonic_ns']
        require(type(stamp) is str and stamp.isascii() and stamp.isdecimal(), 'invalid inference occurrence time')
        boots.add(row['boot_id'])
        phases = attempts[row['attempt_id']]
        require(kind not in phases, 'duplicate paid attempt phase')
        phases[kind] = row
        if kind == 'inference_started':
            starts[row['job_id']].append(row)
    require(len(boots) == 1, 'missing or incompatible local boot clocks')
    require(evidence['first']['execClose'] and evidence['second']['execClose']
            and evidence['first']['execClose'] != evidence['second']['execClose'],
            'parallel slots in one EXEC do not measure a successor interval')
    jobs = []
    for name in ('first', 'second'):
        award = evidence[name]
        require(type(award.get('slot')) is int and 0 <= award['slot'] < 2**64, 'invalid awarded EXEC slot')
        hits = [p for p in attempts.values() if p.get('paid_ticket_evaluated', {}).get('claim_id') == award['claim']]
        require(hits and award['finalMarker'] and award['award'], 'awarded Claim lacks a new miner Ticket')
        identity = _selected_identity(award, archived=archived)
        work = hash64(award.get('work')) if identity and 'canonicalAttempt' in award else None
        for phases in hits:
            require(all(k in phases for k in ('inference_started', 'inference_finished', 'paid_ticket_evaluated')),
                    'awarded Claim lacks a complete observed inference')
            begin, end, ticket = (phases[k] for k in ('inference_started', 'inference_finished', 'paid_ticket_evaluated'))
            require(begin['node_id'] and all(r['node_id'] == begin['node_id'] for r in (end, ticket)),
                    'paid attempt crossed miner workers')
            require(all(r['job_id'] == award['reservation'] and r['execution_anchor'] == award['execClose']
                        and _exec_slot(r['exec_slot']) == award['slot']
                        and r['attempt_label'] == (award['containerAttempt'] if 'canonicalAttempt' in award else award['attempt'])
                        and r['canonical_attempt'] == award.get('canonicalAttempt')
                        and (work is None or r.get('work_key') == work)
                        and all(r.get(field) == value for field, value in identity.items())
                        for r in (begin, end, ticket))
                    and end['details']['outcome'] == 'ok' and ticket['details']['qualified'] is True
                    and int(begin['host_monotonic_ns']) <= int(end['host_monotonic_ns']) <= int(ticket['host_monotonic_ns']),
                    'miner occurrence differs from the reviewed job')
        job = award['reservation']
        # A reservation can be retried after a branch change. Only a start on
        # the reviewed EXEC anchor and slot measures this selected job.
        selected = [r for r in starts[job]
                    if r['execution_anchor'] == award['execClose'] and _exec_slot(r['exec_slot']) == award['slot']]
        # The two-award review certifies one slot per EXEC. An additional
        # slot requires the full selected-slot inventory (measure_model_cadence).
        # Do not silently use the winning slot's later start.
        require(all(r['job_id'] == job and _exec_slot(r['exec_slot']) == award['slot']
                    for group in starts.values() for r in group if r['execution_anchor'] == award['execClose']),
                'parallel starts require a complete selected EXEC slot review')
        # A retry can have its own attempt or work, but it must belong to the
        # selected registration to determine the first start of this job.
        require(all(r.get(k) == v for r in selected for k, v in identity.items()),
                'selected start belongs to another paid registration')
        selected_start = min(int(r['host_monotonic_ns']) for r in selected)
        jobs.append(dict(job=job, execClose=award['execClose'], claim=award['claim'], finalMarker=award['finalMarker'], award=award['award'],
                         firstInferenceStartNs=selected_start, qualifiedAttempts=[p['inference_started']['attempt_id'] for p in hits]))
    first, second = jobs
    began, ended = (j['firstInferenceStartNs'] for j in jobs)
    require(first['job'] != second['job'] and first['claim'] != second['claim'] and began < ended,
            'expected two distinct newly inferred jobs in order')
    if any(began <= int(r['host_monotonic_ns']) <= ended
           for job, group in starts.items() if job not in (first['job'], second['job'])
           for r in group):
        raise NonConsecutiveAwards('another job started between the reviewed pair')
    elapsed = ended - began
    within_target = elapsed <= 600_000_000_000
    return dict(chainClockMode=chain_clock_mode, wallClockQualification=chain_clock_mode == 'wall',
                intervalPolicy='measurement-only',
                clock='CLOCK_MONOTONIC', bootId=boots.pop(), nodeId=miner, jobs=jobs, intervalNs=elapsed,
                targetSeconds=600, within600Seconds=within_target, faultCadenceStatus='UNOBSERVED')


def measure_model_cadence(rows, review):
    """Measure one ordinary miner over a continuous range of reviewed EXEC slots.

    Use the selected ledger to supply all expected reservations in order, including
    Ticket misses. Compare the checked registration and bonded producer IDs
    emitted by the worker with the review. Verify phase coverage separately. This metric alone cannot certify a Claim or a release.
    """
    jobs = review['jobs']
    phases = review['phases']
    require(review['clock'] == 'CLOCK_MONOTONIC' and phases and len(jobs) >= 3
            and all(review[k] for k in ('genesis', 'network', 'bootId', 'nodeId', 'model', 'inventory', 'owner', 'miner')),
            'incomplete observation scope')
    expected = {job['reservation']: job for job in jobs}
    require(len(expected) == len(jobs) and all(expected), 'duplicate or missing reservation')
    anchors = {}
    slots = set()
    for job in jobs:
        require(job['registration'] and job['descriptor'] and job['execClose']
                and type(job['slot']) is int and job['slot'] >= 0, 'incomplete reviewed EXEC identity')
        anchor = job['execClose']
        key = anchor, job['slot']
        require(key not in slots, 'different reservations share an EXEC slot')
        slots.add(key)
        require(anchor not in anchors or anchor == next(reversed(anchors)),
                'reviewed EXEC repeated after its successor')
        anchors.setdefault(anchor, []).append(job['reservation'])
    for name, bounds in phases.items():
        lo, hi = bounds
        require(name and type(lo) is int and type(hi) is int and 0 < lo < hi, 'invalid phase window')
    left = min(lo for lo, _ in phases.values())
    right = max(hi for _, hi in phases.values())
    first = {}
    for row in rows:
        if row['kind'] != 'inference_started' or row['node_id'] != review['nodeId']:
            continue
        require(row.get('_fixture') is None and row['worker_path'] == 'paid_hex64'
                and row['role'] == 'miner' and row['timestamp_basis'] == 'occurrence'
                and row['job_id_basis'] == 'signed_exec_slot_reservation'
                and row['identity_complete'] is True and row['boot_id'] == review['bootId']
                and row['network_id'] == review['network'] and row['genesis'] == review['genesis'],
                'incompatible miner clock or event identity')
        raw = row['host_monotonic_ns']
        require(isinstance(raw, str) and raw.isascii() and raw.isdecimal() and int(raw) > 0,
                'invalid inference occurrence time')
        ns = int(raw)
        key = row['job_id']
        job = expected.get(key)
        if not job:
            require(not left <= ns <= right, 'unreviewed start inside observation window')
            continue
        require(row.get('model_id') == review['model'] and row.get('inventory_root') == review['inventory']
                and row.get('owner_id') == review['owner'] and row.get('producer_id') == review['miner'],
                'miner or model differs from reviewed registration')
        require(row['registration_id'] == job['registration'] and row['descriptor'] == job['descriptor']
                and row['exec_slot'] == str(job['slot']) and row['execution_anchor'] == job['execClose'],
                'inference differs from reviewed slot')
        first[key] = min(ns, first.get(key, ns))
    require(first.keys() == expected.keys(), 'expected inference start missing')
    require(all(left <= ns <= right for ns in first.values()), 'reviewed start outside observation window')
    # Ledger order is authoritative. Never sort distinct EXECs by observed
    # start time. Slots within one EXEC can start in either order.
    starts = [min(first[key] for key in reservations) for reservations in anchors.values()]
    intervals = [b - a for a, b in zip(starts, starts[1:])]
    require(all(ns > 0 for ns in intervals), 'non-increasing EXEC starts')
    ordered = sorted(intervals)
    # Nearest-rank percentiles. Never reset the sequence at a phase transition.
    def percentile(p):
        return ordered[(p * len(ordered) - 1) // 100] if ordered else None

    details = {}
    for name, (lo, hi) in phases.items():
        inside = [i for i, (a, b) in enumerate(zip(starts, starts[1:])) if lo <= a < b <= hi]
        crossing = [i for i, (a, b) in enumerate(zip(starts, starts[1:])) if a < lo < b or a < hi < b]
        details[name] = dict(startNs=lo, endNs=hi, internalIntervals=inside, boundaryIntervals=crossing)
    insufficient = [name for name, phase in details.items() if len(phase['internalIntervals']) < 2]
    limit = 600_000_000_000
    breaches = [i for i, ns in enumerate(intervals) if ns > limit]
    # No concluding start is available to time a stall at the edge of a capture.
    gaps = [starts[0] - left, right - starts[-1]]
    status = ('EXCEEDED' if breaches else 'INSUFFICIENT' if insufficient or max(gaps) > limit
              else 'OBSERVED_WITHIN_TARGET')
    return dict(scope='INFERENCE_INTERVALS_ONLY', publicQualification=False,
                model=review['model'], inventory=review['inventory'], owner=review['owner'],
                miner=review['miner'], nodeId=review['nodeId'],
                bootId=review['bootId'], clock=review['clock'], genesis=review['genesis'], network=review['network'],
                reservations=list(expected), reservationStartsNs=[first[key] for key in expected],
                executionAnchors=list(anchors), startsNs=starts, intervalsNs=intervals, phases=details,
                p50Ns=percentile(50), p95Ns=percentile(95), p99Ns=percentile(99),
                maxNs=max(ordered, default=None), targetNs=limit,
                exceededIntervals=breaches, insufficientPhases=insufficient, edgeGapsNs=gaps, status=status)


def measure_model_isolation(rows, control, candidate, fault_names):
    """Check timing only, using the fault schedule pinned before the run.

    A spans every phase. B is measured over the common healthy parallel window.
    The ledger, funding, actual fault effects and recovery need separate receipts.
    """
    stages = ('before', 'voting', 'activation', 'parallel', 'stopVote', 'afterStop')
    require(isinstance(fault_names, (list, tuple)) and fault_names
            and all(isinstance(name, str) and name.startswith('fault/') and len(name) > 6 for name in fault_names)
            and len(set(fault_names)) == len(fault_names), 'missing or duplicate planned faults')
    periods = control['phases']
    require(set(periods) == set(stages).union(fault_names), 'missing or unexpected model phase')
    require(candidate['phases'] == {'parallel': periods['parallel']}, 'B must cover the healthy parallel window')
    require(all(control[k] == candidate[k] for k in ('bootId', 'network', 'genesis', 'clock'))
            and all(control[k] != candidate[k] for k in ('model', 'inventory', 'nodeId')),
            'need different models and workers in one observation session')
    require(not {job['reservation'] for job in control['jobs']}.intersection(
        job['reservation'] for job in candidate['jobs']), 'same reservation attributed to two models')
    a = measure_model_cadence(rows, control)
    b = measure_model_cadence(rows, candidate)
    require({(j['execClose'], j['slot']) for j in control['jobs']}.isdisjoint(
        (j['execClose'], j['slot']) for j in candidate['jobs']), 'same EXEC slot attributed to two models')
    require(all(periods[left][1] <= periods[right][0] for left, right in zip(stages, stages[1:])),
            'model phases overlap or are out of order')
    for name in fault_names:
        lo, hi = periods[name]
        require(periods['before'][1] <= lo < hi <= periods['afterStop'][0]
                and (hi <= periods['parallel'][0] or lo >= periods['parallel'][1]),
                'fault outside B lifetime or within healthy parallel window')
    states = {a['status'], b['status']}
    status = 'EXCEEDED' if 'EXCEEDED' in states else (
        'INSUFFICIENT' if 'INSUFFICIENT' in states else 'OBSERVED_WITHIN_TARGET')
    fault_cadence = {}
    for name in fault_names:
        phase = a['phases'][name]
        indexes = sorted(set(phase['internalIntervals'] + phase['boundaryIntervals']))
        largest = max((a['intervalsNs'][i] for i in indexes), default=None)
        fault_status = 'INSUFFICIENT'
        if largest is not None and largest > a['targetNs']:
            fault_status = 'EXCEEDED'
        elif name not in a['insufficientPhases'] and status == 'OBSERVED_WITHIN_TARGET':
            fault_status = 'OBSERVED_WITHIN_TARGET'
        fault_cadence[name] = dict(status=fault_status, maxIntervalNs=largest, targetNs=a['targetNs'],
                                   intervalIndexes=indexes)
    return dict(scope='MODEL_ISOLATION_INTERVALS_ONLY', publicQualification=False,
                status=status, control=a, candidate=b, plannedFaults=list(fault_names), faultCadence=fault_cadence)


def measure_fleet_cadence(rows, plan):
    """Measure all paid models in one host-clock window. This does not prove
    a fault happened, a Job was selected, or an award was settled. The caller
    supplies the independently checked EXEC inventory, including Ticket misses.
    """
    from paid_model_admission_fleet import BASE, expected_ids
    from protected_claim_observation import hash64

    paid = set(expected_ids(plan['registered'], initial=plan.get('genesisModels'))) - {BASE}
    require(isinstance(plan['bootId'], str) and plan['bootId'].strip().lower() not in ('', 'unavailable', 'unknown'),
            'missing boot identity')
    reviews = plan['reviews']
    require(len(reviews) == len(paid) and {r['model'] for r in reviews} == paid,
            'need one review for every paid model, excluding BASE')
    phases = plan['windows']
    require(phases and phases[0]['kind'] == 'parallel', 'missing healthy parallel window')
    seen = {}
    by_model = {k: {} for k in paid}
    previous = 0
    for item in phases:
        name = item['name']
        affected = item['affected']
        kind = item['kind']
        lo, hi = item['startNs'], item['endNs']
        require(isinstance(name, str) and name and name not in seen and
                type(lo) is int and type(hi) is int and 0 < lo < hi < 2**64 and lo >= previous,
                'invalid or overlapping fleet phase')
        require((kind == 'parallel' and affected is None) or
                (kind in ('stop', 'error', 'expiry') and affected in paid), 'invalid affected model')
        seen[name] = item
        previous = hi
        for model in paid - {affected}:
            by_model[model][name] = [lo, hi]

    # One supervisor can run several models under one worker. Route by the
    # selected reservation, never by an untrusted model tag on an occurrence.
    jobs, slots, workers = {}, set(), set()
    for r in reviews:
        require(r['genesis'] == plan['genesis'] and r['network'] == plan['network'] and
                r['clock'] == 'CLOCK_MONOTONIC' and r['bootId'] == plan['bootId'],
                'mixed ledger or host clock')
        for field in ('model', 'inventory', 'miner', 'owner', 'network', 'genesis'):
            hash64(r[field])
        workers.add(r['nodeId'])
        for job in r['jobs']:
            key = hash64(job['reservation'])
            slot = hash64(job['execClose']), job['slot']
            require(key not in jobs and slot not in slots, 'shared reservation or EXEC slot')
            slots.add(slot)
            jobs[key] = (r['model'], r['nodeId'])
    grouped = {k: [] for k in paid}
    for row in rows:
        if row['kind'] != 'inference_started':
            continue
        key = row['job_id']
        if key not in jobs:
            raw = row['host_monotonic_ns']
            require(isinstance(raw, str) and raw.isascii() and raw.isdecimal() and int(raw) > 0, 'invalid clock')
            if not phases[0]['startNs'] <= int(raw) < previous:
                continue
            require(row['node_id'] not in workers and row.get('model_id') not in paid,
                    'unreviewed paid inference in fleet recording')
            continue
        model, node = jobs[key]
        require(row['node_id'] == node and row.get('model_id') == model, 'misrouted paid occurrence')
        grouped[model].append(row)

    results = {}
    for r in reviews:
        model = r['model']
        # Include the full span so that the affected worker's recovery is
        # visible without imposing its outage on healthy workers' intervals.
        req = dict(r, phases=dict(by_model[model], __span__=[phases[0]['startNs'], previous]))
        require('__span__' not in seen, 'reserved phase name')
        try:
            results[model] = measure_model_cadence(grouped[model], req)
        except ValueError as exc:
            results[model] = dict(status='INSUFFICIENT', reason=str(exc))
    windows = {}
    for name, phase in seen.items():
        checks = {}
        left, right = phase['startNs'], phase['endNs']
        for key, result in results.items():
            if key == phase['affected']:
                continue
            window = result.get('phases', {}).get(name)
            if window is None:
                checks[key] = dict(status='INSUFFICIENT')
                continue
            times = result['startsNs']
            starts = [t for t in times if left <= t < right]
            # Include gaps crossing healthy phase boundaries. A scheduled
            # interruption is excluded only for its own model.
            outages = [(p['startNs'], p['endNs']) for p in phases if p['affected'] == key]
            intervals = [b - a for a, b in zip(times, times[1:])
                         if a < right and left < b and not any(a < end and start < b for start, end in outages)]
            mx = max(intervals, default=None)
            edge = max(starts[0] - window['startNs'], window['endNs'] - starts[-1]) if starts else None
            status = ('EXCEEDED' if mx is not None and mx > result['targetNs'] else
                      'INSUFFICIENT' if len(starts) < 3 or edge is None or edge > result['targetNs']
                      else 'OBSERVED_WITHIN_TARGET')
            checks[key] = dict(status=status, maxNs=mx, edgeNs=edge, internalIntervals=max(0, len(starts) - 1))
        states = {c['status'] for c in checks.values()}
        status = ('EXCEEDED' if 'EXCEEDED' in states else 'INSUFFICIENT' if 'INSUFFICIENT' in states
                  else 'OBSERVED_WITHIN_TARGET')
        affected = phase['affected']
        affected_starts = None if affected is None else sum(
            left <= int(r['host_monotonic_ns']) < right for r in grouped[affected])
        windows[name] = dict(kind=phase['kind'], affected=affected, startNs=left, endNs=right,
                             affectedStarts=affected_starts, measurements=checks, status=status)
    return dict(scope='INFERENCE_INTERVALS_ONLY', publicQualification=False, genesis=plan['genesis'],
                bootId=plan['bootId'], windows=windows, models=results, recoveryOnly=BASE,
                faultEvidence='NOT_CHECKED', awardEvidence='NOT_CHECKED',
                selectedSlotProvenance='SUPPLIED_BY_CALLER',
                unscheduledFaultKinds=sorted({'stop','error','expiry'} - {p['kind'] for p in phases}))

"""Bounded live observations for one admitted two-job Devnet miner.

A diagnostic cannot authorize another job, extend the controller deadline,
or decide unattended acceptance. Start only with the launcher's in-memory
prepare() and confirm_decisions() results.
"""
from concurrent.futures import Future
from contextlib import ExitStack, closing
import hashlib
import json
from pathlib import Path
import subprocess
import sys
from threading import Lock, Thread
import time

from misaka_wrpc_json import WsRpc
from paid_autonomous_four import checked_file, confirm_decisions, journal_digest, publish_review, required_pairs, rpc
from paid_model_admission_fleet import BASE, TipMoved
from paid_model_settlement import OBSERVATION_LIMIT, inspect_prepared, receipt_bytes
from palw_fleet_pin import selected
from protected_claim_observation import hash64, require, unsigned


class WorkerBinaryChanged(ValueError):
    pass


def seal_stage_packets(session, workers, stages):
    """Bind retained packets to the six selected outcomes before the holder drains."""
    for slot, claim in enumerate(stages['claims']):
        for stage, receipt in claim['receipts'].items():
            worker = workers[unsigned(receipt['workerIndex'])]
            packet = Path(worker['outputPacket'])
            directory = session / 'panel-worker-preparation' / f'job-{slot + 1}'
            require(packet.parent == directory and packet.name.endswith('-paid.json'),
                    'signed output outside the selected job')
            if receipt['packetPresent']:
                require(packet.is_file() and packet.resolve(strict=True) == packet
                        and 0 < packet.stat().st_size <= 16 << 20, 'invalid retained follower packet')
                with packet.open('rb') as stream:
                    receipt['packetSha256'] = hashlib.file_digest(stream, 'sha256').hexdigest()
            else:
                require(stage != 'replay' and not packet.exists() and not packet.is_symlink(),
                        'missing replay or inconsistent follower packet')


def check_observer_support(manifest, profile):
    """Refuse an old worker or a missing model binding in the unsigned inspection."""
    models = required_pairs(profile)
    workers = [w for w in manifest['workers'] if w['command'] == 'mine-paid-series']
    require(len(models) == 1 and BASE not in models and len(workers) == 1
            and workers[0].get('modelIds') == list(models)*2, 'missing single-model binding')
    cli = checked_file(manifest['workerBinary'])
    help_text = subprocess.check_output([cli, 'mining', 'mine-paid-series', '--help'],
                                        timeout=10, stdin=subprocess.DEVNULL, text=True)
    require(all(flag in help_text for flag in ('--inspect-rewards', '--expected-reward-peer', '--checkpoint')),
            'worker lacks peer-pinned reward inspection')
    return cli


def worker_window(blue, deadline):
    # Match the Rust event producer's boot identity and CLOCK_MONOTONIC.
    # On macOS Python's monotonic_ns uses a different clock.
    if sys.platform == 'darwin':
        boot = subprocess.check_output(['/usr/sbin/sysctl', '-n', 'kern.bootsessionuuid'],
                                       text=True, stdin=subprocess.DEVNULL, timeout=3).strip()
        prefix = 'macos:'
    elif sys.platform.startswith('linux'):
        boot = Path('/proc/sys/kernel/random/boot_id').read_text().strip()
        prefix = 'linux:'
    else:
        raise ValueError('unsupported miner clock')
    now = time.monotonic_ns()
    limit = int(deadline * 10**9)
    require(boot and 0 < now < limit, 'missing boot identity or expired worker window')
    return dict(blue=unsigned(blue), bootId=prefix+boot, controllerStartNs=now,
                nativeStartNs=time.clock_gettime_ns(time.CLOCK_MONOTONIC), deadlineNs=limit)


def attach_observer(directory, manifest, profile, nodes, commands, review, block, facts, *, common_tip=None, deadline=None):
    """Bind the eight-node operator to its own four selected observers."""
    profile['requireSelectedEconomics'] = True
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=nodes[i]['ports']['json'], timeout=3)))
                 for i in profile['observationNodes']]
        for peer in peers:
            info = peer.call('getServerInfo')
            require(info['networkId'] == profile['network'] and info['hasUtxoIndex'] is True
                    and info['isSynced'] is True, 'reward observer needs matching network, sync and UTXO index')
        try:
            admission = confirm_decisions(peers, block, profile)
        except TipMoved:
            if common_tip is not None and common_tip() != block:
                return None
            raise
    require([n['peer'] for n in admission['nodes']] == [f['peerId'] for f in facts],
            'worker admission used different live peers')
    if common_tip is not None and common_tip() != block:
        return None
    return RewardWatch(directory, manifest, profile, nodes, commands, review, admission, external_review=True, deadline=deadline)


class RewardWatch:
    def __init__(self, directory, manifest, profile, nodes, commands, review, admission, *, external_review=False, deadline=None):
        models = required_pairs(profile)
        require(len(models) == 1 and BASE not in models and admission is not None
                and set(admission['models']) == models, 'expected one admitted paid model')
        self.model, = models
        miners = [(w, cmd) for w, cmd in zip(manifest['workers'], commands, strict=True)
                  if w['command'] == 'mine-paid-series']
        require(len(miners) == 1 and miners[0][0]['modelIds'] == [self.model]*2
                and profile['modelJobCounts'][self.model] == 2, 'expected one two-job miner')
        worker, command = miners[0]
        self.command = command.copy()
        self.binary = (checked_file(manifest['workerBinary']) if external_review
                       else check_observer_support(manifest, profile))
        self.outbox = Path(worker['outbox']).resolve(strict=True)
        series = checked_file(worker['manifest'])
        self.series_digest = journal_digest(series.read_bytes())
        require(command[0] == review[0] == self.binary and 'review-continuous-awards' in review
                and command[-6:] == ['mining', 'mine-paid-series', '--manifest', series,
                                     '--outbox', self.outbox], 'different prepared miner')
        self.identities = [(n['peer'], n['importEpoch']) for n in admission['nodes']]
        require(len(self.identities) == len({p for p, _ in self.identities}) == 4, 'invalid starting observers')
        self.start = hash64(admission['point']['block'])
        self.manifest, self.profile, self.nodes = manifest, profile, nodes
        self.commands, self.review = commands, review
        self.external_review = external_review
        self.supplied = None
        self.settled = self.ended_without_settlement = False
        self.record = None
        self.base = directory / 'reward-observations'
        self.base.mkdir(mode=0o700)
        digest = hashlib.sha256(json.dumps(manifest, sort_keys=True).encode()).hexdigest()
        self.window = None if deadline is None else worker_window(admission['point']['blue'], deadline)
        record = dict(qualification=False, sourceCommit=manifest['sourceCommit'],
                       genesis=profile['genesis'], model=self.model, workerStartBlock=self.start,
                       observers=self.identities, launchManifestCanonicalSha256=digest,
                       workerSha256=manifest['workerBinary']['sha256'], seriesSha256=worker['manifest']['sha256'],
                       seriesJournalDigest=self.series_digest)
        if self.window is not None:
            record['workerWindow'] = self.window
        publish_review(self.base / 'start.json', record)
        self.start_sha256 = hashlib.sha256((self.base / 'start.json').read_bytes()).hexdigest()
        self.lock = Lock()
        self.closed = self.truncated = False
        self.partial = None
        self.child = self.pending = self.last = self.report = None
        self.next_read = self.count = self.total = 0
        self.retry_at = None
        self.retry_used = False

    def check_start(self, peers, snapshot, report):
        require([(n['peer'], n['importEpoch']) for n in snapshot['nodes']] == self.identities,
                'observer or import generation changed')
        headers = [selected(peer, self.start) for peer in peers]
        require(all(h == headers[0] for h in headers), 'different worker-start header')
        if self.window is not None:
            require(self.window['blue'] == unsigned(headers[0]['blue']), 'different worker-start Blue score')
        if report is not None:
            e = report['evidence']
            require(all(unsigned(headers[0]['blue']) < unsigned(e[k]['registrationBlue'])
                        for k in ('first', 'second')), 'award predates worker start')

    def read_only(self, argv):
        expected = self.command.copy()
        expected[expected.index('--rpc')+1] = argv[argv.index('--rpc')+1]
        require(argv[0] == self.binary and ((argv[:-5] == expected and
                argv[-5:-3] == ['--inspect-rewards', '--expected-reward-peer'] and argv[-2] == '--checkpoint') or
                (argv[:-4] == self.review and argv[-4::2] == ['--first-claim', '--second-claim'])),
                'unexpected observation command')
        with self.lock:
            require(not self.closed and self.child is None, 'inactive or overlapping observer')
            self.child = proc = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                               stderr=subprocess.PIPE)
        try:
            return receipt_bytes(proc)
        finally:
            with self.lock:
                self.child = None

    def _sample(self, future, report):
        try:
            # Hash the large executable before opening the short four-peer read.
            try:
                executable = checked_file(self.manifest['workerBinary'])
            except (ValueError, OSError):
                raise WorkerBinaryChanged('worker binary changed') from None
            if executable != self.binary:
                raise WorkerBinaryChanged('worker binary changed')
            sinks = {hash64(rpc(self.nodes[i], 'getBlockDagInfo')['sink']) for i in self.profile['observationNodes']}
            if len(sinks) != 1:
                raise TipMoved('observers not at common tip')
            block, = sinks
            row = inspect_prepared(self.manifest, report, block, self.profile, self.nodes, self.commands, session=self)
            require(len(row['nativeReadings']) == 1 and row['nativeReadings'][0]['series'] == self.series_digest,
                    'reward manifest differs from the series admitted at launch')
            if report is not None:
                row['awardReview'] = report
                row['workerStartBlock'] = self.start
                row['observers'] = self.identities
                row['startSha256'] = self.start_sha256
                if self.external_review:
                    if self.window is not None:
                        row['nativeReadCompletedNs'] = time.clock_gettime_ns(time.CLOCK_MONOTONIC)
                    row['readCompletedNs'] = time.monotonic_ns()
                    row['deadlineNs'] = self.deadline_ns
                    require(row['readCompletedNs'] < self.deadline_ns and unsigned(row['checkpoint']['daa']) <= 2034,
                            'reward reading outside original window')
            else:
                jobs = row['nativeReadings'][0]['quote']['seriesJobs']
                if not self.external_review and len(jobs) == 2 and all(j['status'] == 'awarded' for j in jobs):
                    a, b = [hash64(j['claim']) for j in jobs]
                    # Keep the stable native reading even if the controller
                    # stops the separate review before its process returns.
                    with self.lock:
                        require(not self.closed, 'observer closed')
                        self.partial = row.copy()
                    try:
                        raw = self.read_only([*self.review, '--first-claim', a, '--second-claim', b])
                        report = json.loads(raw)
                        require([report['evidence'][k]['claim'] for k in ('first', 'second')] == [a, b],
                                'unexpected award order')
                    except Exception as exc:
                        report = None
                        row['awardReviewError'] = type(exc).__name__
                    # Keep this observation diagnostic. Re-pin the review and
                    # receipts together at the next common point before credit.
            future.set_result((row, report, False))
        except Exception as exc:
            # Never store command lines, authority inputs or CLI stderr.
            moved = self.external_review and report is not None and isinstance(exc, TipMoved)
            future.set_result((dict(qualification=False, error=type(exc).__name__), None, moved))

    def _collect(self):
        if self.pending is None or not self.pending.done():
            return
        row, self.report, moved = self.pending.result()
        self.pending = self.partial = None
        self._record(row)
        if moved and not self.retry_used:
            self.retry_at = time.monotonic() + .5

    def _record(self, row):
        # Keep transitions, not a disk history of unchanged tips.
        if 'error' in row:
            state = row['error']
        else:
            q = row['nativeReadings'][0]['quote']
            state = (row['scope'], row.get('awardReviewError'), q['seriesJobs'], q['claims'])
        if state != self.last:
            size = len(json.dumps(row).encode()) + 1
            if self.total + size > OBSERVATION_LIMIT or self.count >= 256:
                # Do not terminate miners or their existing duties on a
                # diagnostic quota. A truncated record cannot qualify.
                self.truncated = True
                publish_review(self.base / 'truncated.json', dict(qualification=False, observations=self.count,
                               reason='observation_limit', recordedBytes=self.total))
                return
            path = self.base / f'{self.count:03}.json'
            publish_review(path, row)
            self.record = dict(file=path.name, sha256=hashlib.sha256(path.read_bytes()).hexdigest())
            self.total += size
            self.count += 1
            self.last = state
        # Only a reviewed four-peer reading can finish the settlement
        # wait. A released reservation is terminal for that job, never a
        # settlement. Keep observing another job with outstanding custody.
        pair = row.get('models', {}).get(self.model, [])
        # These are the native terminal custody phases. A Court ruling
        # alone may precede the actual forfeiture. Continue through it.
        failed = ('unawardedReservationReleased', 'workerForfeited', 'marketExpired', 'marketRetained')
        has_failure = any(c['status'] in failed for c in pair)
        reviewed = (not self.truncated and not row.get('additionalClaims') and len(pair) == 2
                    and isinstance(row.get('awardReview'), dict))
        terminal = all(c['status'] in failed or (c['status'] == 'marketFilled' and c['settled'] is True)
                       for c in pair)
        self.ended_without_settlement = reviewed and terminal and has_failure
        self.settled = reviewed and terminal and not has_failure and row.get('settledClaims') == 2

    def tick(self, *, reviewed_poll=False):
        self._collect()
        now = time.monotonic()
        if self.closed or self.truncated or self.pending is not None:
            return
        if self.window is not None and time.monotonic_ns() >= self.window['deadlineNs']:
            return
        retry = now < self.next_read
        if retry and (not reviewed_poll or self.retry_at is None or now < self.retry_at):
            return
        if not (self.outbox / 'miner-series-authority.json').is_file():
            return
        if self.supplied is not None and (self.settled or self.ended_without_settlement or self.frontier_reached
                                          or time.monotonic_ns() >= self.deadline_ns):
            return
        # Only poll_pair checks the holder frontier. Keep the original regular
        # schedule and never give an early retry a retry of its own.
        self.retry_at = None
        self.retry_used = retry
        if not retry:
            self.next_read = now + 15
        self.pending = Future()
        report = self.supplied if self.external_review else self.report
        Thread(target=self._sample, args=(self.pending, report), daemon=True).start()

    def supply_pair(self, result, deadline):
        """Start the reviewed readings while the original followers finish."""
        require(self.external_review and self.supplied is None and result['workerStartBlock'] == self.start,
                'different or duplicate live review')
        self.deadline_ns = int(deadline * 10**9)
        if self.window is not None:
            timing = result['paidInferenceTiming']
            require(self.deadline_ns == self.window['deadlineNs'] and timing['bootId'] == self.window['bootId']
                    and timing['clock'] == 'CLOCK_MONOTONIC', 'worker clock or deadline changed')
        self.before_review = self.pending
        self.supplied = {k: result[k] for k in ('outcome', 'evidence', 'peers')}
        self.next_read = 0
        self.frontier_reached = False

    def poll_pair(self, at_frontier):
        self._collect()
        if self.settled or self.ended_without_settlement or self.truncated or time.monotonic_ns() >= self.deadline_ns:
            return False
        if self.pending is not None and self.pending is not self.before_review:
            return True
        # Only a reviewed reading can still count at the frontier. Never
        # spend the remaining holder drain on diagnostics or the 15 s timer.
        if self.frontier_reached or at_frontier():
            self.frontier_reached = True
            return False
        if time.monotonic_ns() >= self.deadline_ns:
            return False
        self.tick(reviewed_poll=True)
        return True

    def observe_pair(self, guard, at_frontier):
        """Finish an in-flight reading within its deadline. Do not start one at the frontier."""
        while time.monotonic_ns() < self.deadline_ns:
            guard(setup=False)
            if not self.poll_pair(at_frontier):
                break
            time.sleep(.5)
        self._collect()
        return self.settled

    def close(self):
        with self.lock:
            if self.closed:
                return
            self.closed = True
            if self.child is not None:
                self.child.kill()
                self.child.wait()
        self._collect()
        if self.partial is not None:
            self._record(self.partial)
            self.partial = None


def trace_source_requests(publications, producer_lines, installed=()):
    """Join offline CLI and producer records. No effect on RewardWatch or its verdict.

    A request may produce several draws, or none. Keep the log order and
    report only explicit phases. Even 'submitted' says nothing about selection.
    Each installed row is (parent, claim, reservation, contract) from the
    producer's parent file, including on versions predating CLI publication logs.
    """
    import re

    requests = {}

    def request(parent, claim, reservation):
        key = (hash64(parent), hash64(claim), hash64(reservation))
        row = requests.setdefault(parent, dict(parent=parent, claim=claim, reservation=reservation,
                                               installedContract=None, published=None, events=[]))
        require(len(requests) <= 256 and key == (parent, row['claim'], row['reservation']),
                'conflicting or excessive source requests')
        return row

    for parent, claim, reservation, contract in installed:
        row = request(parent, claim, reservation)
        require(row['installedContract'] is None and contract in ('Legacy', 'Expiry', 'Deferred'),
                'duplicate or unknown source contract')
        row['installedContract'] = contract
    for worker, line, event in publications:
        require(event['outcome'] == 'source_request_published', 'expected a published source request')
        row = request(event['sink'], event['claim'], event['reservation'])
        require(row['published'] is None, 'duplicate source publication')
        row['published'] = dict(workerIndex=unsigned(worker), line=unsigned(line), headerDaa=unsigned(event['headerDaa']))

    pattern = re.compile(
        r'\[palw-producer\] award_source phase=(\w+) parent=([0-9a-f]{128}) claim=([0-9a-f]{128}) '
        r'reservation=([0-9a-f]{128}) contract=(Legacy|Expiry|Deferred) '
        r'bucket=(?:None|Some\(([0-9]{1,20})\)) block=(?:None|Some\(([0-9a-f]{128})\))'
        r'(?: template=([0-9a-f]{128}))?$')
    pre_draw = ('read', 'funding_checked', 'zero_issuance')
    draws = ('class_lost', 'network_check_error', 'network_lost', 'draw_won')
    blocks = ('submitting', 'submitted', 'external_selected')
    malformed = unmatched = recorded = 0
    for line_number, line in enumerate(producer_lines, 1):
        if '[palw-producer] award_source ' not in line:
            continue
        match = pattern.search(line.rstrip())
        if not match:
            malformed += 1
            continue
        phase, parent, claim, reservation, contract, bucket, block, template = match.groups()
        if (phase not in pre_draw + draws + blocks or (bucket is None) != (phase in pre_draw)
                or (block is not None) != (phase in blocks) or (bucket and int(bucket) >= 2**64)
                or (template is not None and (bucket is None or int(bucket) >= 1 << 42))
                or block == '0'*128):
            malformed += 1
            continue
        row = requests.get(parent)
        if (not row or (claim, reservation) != (row['claim'], row['reservation'])
                or row['installedContract'] not in (None, contract)):
            unmatched += 1
            continue
        recorded += 1
        require(recorded <= 16384, 'excessive source observations')
        event = dict(line=line_number, phase=phase, contract=contract,
                     bucket=None if bucket is None else int(bucket), block=block)
        if template is not None:
            event['template'] = template
        row['events'].append(event)

    for row in requests.values():
        phases = [event['phase'] for event in row['events']]
        row['phaseCounts'] = {phase: phases.count(phase) for phase in pre_draw + draws + blocks}
        # A bucket is local to a template. Never infer distinct jobs or
        # independent lotteries from a legacy log or a count of draws.
        tagged = [(e['template'],e['bucket']) for e in row['events'] if e['phase'] in draws and 'template' in e]
        if tagged:
            row['drawCoordinates'] = dict(observed=len(tagged), distinct=len(set(tagged)),
                repeated=len(tagged)-len(set(tagged)), untagged=sum(row['phaseCounts'][p] for p in draws)-len(tagged))
    return dict(diagnosticOnly=True, qualification=False, settlement=None, selectedAward=None,
                requests=list(requests.values()), unmatchedProducerRows=unmatched, malformedProducerRows=malformed)

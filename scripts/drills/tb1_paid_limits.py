"""Bounds for the ordinary eight-node paid Devnet launcher.

The launch digest in the session ledger covers the *whole* finite worker
inventory.  Limits are absolute session amounts, never rates per day/model.
"""
import fcntl
from hashlib import sha256
import json
import os
from pathlib import Path
import time

from protected_claim_observation import hash64, require, unsigned
from tb1_session import digest as valid_digest, unique
from devnet_verification import RUN_SECONDS

NS = 1_000_000_000


def durations(plan):
    spec = plan['firstPaidFinal']
    prep = unsigned(spec['preparationSeconds'])
    run = unsigned(spec['sessionSeconds'])
    long = 'longRunLimits' in plan
    require(0 < prep <= 3000 and (0 < run <= RUN_SECONDS if long else prep <= run <= 7200),
            'outside isolated session limits')
    if not long:
        require(unsigned(spec.get('dedicatedEstimateSompi', 5_554_025)) == 5_554_025,
                'different dedicated genesis fee estimate')
    return prep, run


def _json(record):
    return json.dumps(record, sort_keys=True, separators=(',', ':'), allow_nan=False).encode()


def _save(path, record):
    # O_EXCL, including on resume. A torn record is a hard stop, never a
    # reason to allocate a second window.
    with path.open('xb') as file:
        file.write(_json(dict(record, recordSha256=sha256(_json(record)).hexdigest())))
        file.flush()
        os.fsync(file.fileno())
    directory = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


def _load(path):
    require(not path.is_symlink() and path.is_file(), 'missing paid session record')
    data = json.loads(path.read_bytes(), object_pairs_hook=unique)
    require(data.pop('recordSha256', None) == sha256(_json(data)).hexdigest(),
            'changed paid session record')
    return data


def _direct_scope(plan):
    # The parent-dependent installation and worker files are not known at
    # the first owner split. These fields must already be final.
    keys = ('network','session','sourceCommit','nodeBinary','workerBinary','manifestSha256',
            'genesis','verification','clock','firstPaidFinal')
    require(plan['network'] == 'devnet-1' and plan['clock'] == {'mode':'wall'}
            and plan['firstPaidFinal']['selectedSeries'] is True and plan['verification']['nodes'] == 8,
            'expected an isolated direct preparation')
    scope = {key:plan[key] for key in keys}
    if 'longRunLimits' in plan:
        scope['longRunLimits'] = plan['longRunLimits']
    return sha256(_json(scope)).hexdigest()


class SessionClock:
    """Keep preparation and operation separate, counting downtime in both.

    Guard with wall time as well as monotonic time, so neither process restarts
    nor sleep can renew the lease. A reset of monotonic time can only shorten
    the estimate based on wall time. A wall rollback before the anchor stops.
    """
    def __init__(self, ledger, plan, digest, started, *, allocation_sha256=None):
        prep, self.seconds = durations(plan)
        self.long = 'longRunLimits' in plan
        self.bound = dict(session=plan['session'], genesis=hash64(plan['genesis']), launchSha256=digest,
                          preparationSeconds=prep, sessionSeconds=self.seconds)
        self.allocating = allocation_sha256 is not None
        self.sealed = False
        if self.allocating:
            require(valid_digest(allocation_sha256) and valid_digest(digest) and 'directService' not in plan,
                    'invalid allocation or already installed service')
            self.bound.update(allocationSha256=allocation_sha256,scopeSha256=_direct_scope(plan))
        self.ledger = ledger
        self.root = ledger.parent / 'paid-session-clock'
        self.root.mkdir(mode=0o700, exist_ok=True)
        require(not self.root.is_symlink(), 'invalid paid clock directory')
        self.lock = os.fdopen(os.open(self.root / 'lock', os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600), 'r+b')
        try:
            fcntl.flock(self.lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self._open(started, prep, plan)
        except BaseException:
            self.lock.close()
            raise

    def _open(self, started, prep, plan):
        anchor = self.root / 'preparation.json'
        run = self.root / 'operation.json'
        if not os.path.lexists(anchor):
            require(all(p.name == 'lock' for p in self.root.iterdir()), 'lost paid preparation record')
            elapsed = time.monotonic() - started
            require(0 <= elapsed < prep, 'paid preparation expired')
            _save(anchor, dict(self.bound, wallNs=time.time_ns() - int(elapsed * NS),
                               monotonicNs=int(started * NS)))
        self.prep = _load(anchor)
        link = self.root/'paid-launch.json'
        self.prep_bound = self.bound
        if self.allocating:
            require(not os.path.lexists(link) and not os.path.lexists(run), 'owner preparation is already sealed')
        elif 'allocationSha256' in self.prep:
            require('directService' in plan and sha256(_json(plan)).hexdigest() == self.bound['launchSha256']
                    and self.prep['scopeSha256'] == _direct_scope(plan)
                    and os.path.lexists(link), 'different or unsealed direct preparation')
            self.prep_bound = dict(self.bound,launchSha256=self.prep['launchSha256'])
            self.ledger_sha256 = sha256(self.ledger.read_bytes()).hexdigest()
            require(_load(link) == dict(self.bound,verificationSha256=self.ledger_sha256,
                                        preparationSha256=sha256(_json(self.prep)).hexdigest()),
                    'different sealed direct launch')
            self.sealed = True
        else:
            require(not os.path.lexists(link), 'lost original allocation clock')
        require(all(self.prep[k] == v for k,v in self.prep_bound.items()), 'different paid session or limits')
        self.resumed = os.path.lexists(run)
        require(not self.resumed or self.long, 'short session already entered operation')
        if self.resumed:
            self.operation = _load(run)
            require(self.operation['preparationSha256'] == sha256(_json(self.prep)).hexdigest()
                    and 0 <= self.operation['wallNs'] - self.prep['wallNs'] < prep * NS,
                    'different paid operation start')
            self.until = self._deadline(self.operation, self.seconds)
        else:
            self.operation = None
            require(not any(self.root.glob('elapsed-*.json')) and not os.path.lexists(self.root / 'running'),
                    'lost paid operation start')
            self.until = self._deadline(self.prep, prep)
        self.check()

    def _deadline(self, record, duration):
        expected = self.prep_bound if record is self.prep else self.bound
        require(all(record[k] == v for k, v in expected.items()), 'different paid session or limits')
        self.wall_start = unsigned(record['wallNs'])
        self.wall_stop = self.wall_start + duration * NS
        return min(unsigned(record['monotonicNs']) / NS + duration,
                   time.monotonic() + (self.wall_stop - time.time_ns()) / NS)

    def expired(self):
        return self._expired_at(time.time_ns(), time.monotonic())

    def _expired_at(self, wall_ns, monotonic):
        require(self.wall_start <= wall_ns, 'paid session wall clock moved backwards')
        return wall_ns >= self.wall_stop or monotonic >= self.until

    def check(self):
        require(not self.expired(),
                'paid preparation expired' if self.operation is None else 'paid session expired')

    def check_allocation(self, predecessor, allocation):
        self.check()
        require(self.allocating and not self.lock.closed and self.operation is None
                and not os.path.lexists(self.root/'paid-launch.json')
                and self.bound['launchSha256'] == predecessor and self.bound['allocationSha256'] == allocation
                and self.prep == _load(self.root/'preparation.json'), 'different or sealed owner preparation')

    def check_scope(self, plan, predecessor, allocation):
        self.check_allocation(predecessor, allocation)
        require(self.bound['scopeSha256'] == _direct_scope(plan), 'changed direct session scope')

    def seal_direct(self, plan, predecessor, allocation, verification_sha256):
        """Keep the immutable preparation anchor, including for a short pair."""
        self.check_scope(plan, predecessor, allocation)
        require('directService' in plan and valid_digest(verification_sha256), 'missing paid installation')
        final = dict(self.bound)
        del final['scopeSha256'],final['allocationSha256']
        final.update(launchSha256=sha256(_json(plan)).hexdigest(), verificationSha256=verification_sha256,
                     preparationSha256=sha256(_json(self.prep)).hexdigest())
        self.check()
        _save(self.root/'paid-launch.json',final)
        self.check()
        return final['launchSha256']

    def begin(self, *, market=None):
        require(not self.allocating and not self.lock.closed, 'owner preparation cannot start operation')
        self.check()
        if self.sealed:
            require(sha256(self.ledger.read_bytes()).hexdigest() == self.ledger_sha256
                    and self.prep == _load(self.root/'preparation.json'), 'changed direct preparation or suite')
        if self.operation is None:
            anchor = dict(self.bound, preparationSha256=sha256(_json(self.prep)).hexdigest(),
                          monotonicNs=int(time.monotonic() * NS), wallNs=time.time_ns())
            if market is not None:
                require(self.sealed, 'market operation requires a sealed launch')
                anchor['marketOpening'] = market
            self.check()
            _save(self.root / 'operation.json', anchor)
            self.operation = anchor
            self.until = self._deadline(anchor if self.long else self.prep, self.seconds)
        require(market is None or self.operation.get('marketOpening') == market,
                'different market operation anchor')
        if not os.path.lexists(self.root / 'running'):
            _save(self.root / 'running', self.operation)
        require(_load(self.root / 'running') == self.operation, 'different paid operation record')
        self.check()
        return self.until

    def sample(self, children, workers, final_checked):
        """Record elapsed time and test expiry at the same instant. No qualification."""
        now = time.time_ns()
        steady = time.monotonic()
        expired = self._expired_at(now, steady)
        elapsed = now - self.operation['wallNs']
        monotonic = int(steady * NS) - self.operation['monotonicNs']
        # The 12h sample cannot be advanced by changing either clock alone.
        path = self.root / f'elapsed-{RUN_SECONDS}.json'
        if self.long and self.seconds == RUN_SECONDS and min(elapsed, monotonic) >= RUN_SECONDS * NS and not os.path.lexists(path):
            _save(path, dict(self.bound, operationSha256=sha256(_json(self.operation)).hexdigest(),
                             observedWallNs=now, elapsedNs=elapsed, monotonicElapsedNs=monotonic, resumed=self.resumed,
                             nodes=[p.poll() for p in children], workers=[p.poll() for p in workers],
                             firstFinalObserved=final_checked, qualification=False))
        return expired


# Existing ceilings, not a grant to spend. Dedicated genesis inputs and split
# fees are distinct. The latter are included in allocationsIncludingSplit.
CEILINGS = dict(allocationsIncludingSplit=41_222_000_000, committee=80_661_332_052,
                capital=20_165_333_013, roles=800_000_000, twoClaims=7_153_322_890_026,
                external=0, dedicatedGenesisFees=5_554_025, splitFees=24_500_000)


def scope(plan, pin, count, first_model):
    from paid_model_admission_fleet import BASE, expected_ids
    limits = plan['longRunLimits']
    require(set(limits) == {'modelJobCounts', 'sessionMaxRequests', 'budgetSompi', 'fundingLimitSompi',
                            'followerFeesSompi', 'authoritySha256'}, 'incomplete long-run limits')
    paid = set(expected_ids(pin['fleetRoots'], initial=pin.get('genesisModels'))) - {BASE}
    if 'genesisModels' in pin or 'genesisModels' in plan:
        initial = pin.get('genesisModels')
        require(isinstance(initial, list) and initial == plan.get('genesisModels')
                and initial[0]['model'] == first_model
                and pin['modelDecisions'] == {r['model']:r['acceptedModel'] for r in initial}
                and all(pin['fleetRoots'][r['model']] == r['artifact'] for r in initial),
                'different W15 model selection or inventory root')
    counts = limits['modelJobCounts']
    require(count == 8 and pin['network'] == 'devnet-1' and pin['genesis'] == plan['genesis']
            and plan['clock'] == {'mode': 'wall'} and pin['chainClockMode'] == 'wall'
            and first_model in paid and set(counts) == paid == set(pin['modelDecisions'])
            and len({hash64(h) for h in pin['modelDecisions'].values()}) == len(paid)
            and all(unsigned(n) >= 2 for n in counts.values()) and counts == pin['modelJobCounts'],
            'expected all authorized paid models with successors on eight isolated nodes')
    award = pin['awardSource']
    maximum = unsigned(limits['sessionMaxRequests'], 16)
    require(isinstance(award['peer'], str) and award['peer'].strip() and 0 < maximum == unsigned(award['sessionMaxRequests'])
            and len(award['maxRequests']) >= sum(counts.values())
            and all(0 < unsigned(n) <= maximum for n in award['maxRequests']),
            'different shared reward request limit')
    budget, fees = limits['budgetSompi'], limits['followerFeesSompi']
    require(set(budget) == set(CEILINGS) and all(unsigned(budget[k]) <= v for k, v in CEILINGS.items())
            and set(fees) == {'replay', 'final', 'award'} and all(unsigned(v) > 0 for v in fees.values())
            and 0 < unsigned(limits['fundingLimitSompi'])
            and budget['splitFees'] + limits['fundingLimitSompi'] + sum(fees.values()) <= budget['allocationsIncludingSplit'],
            'unapproved or unfunded session cost ceilings')


def _point(row):
    return hash64(row['transactionId']), unsigned(row['index'], 32)


def _read(path):
    return json.loads(path.read_bytes(), object_pairs_hook=unique)


def _series(plan):
    from paid_autonomous_four import checked_file
    for index, worker in enumerate(plan['workers']):
        if worker['command'] == 'mine-paid-series':
            path = checked_file(worker['manifest'])
            yield index, worker, path.parent, _read(path)


def authority_digest(plan):
    """Seal indirect worker grants in launch order, never open referenced seeds."""
    from paid_autonomous_four import checked_file
    digests = []

    def bind(path):
        require(path.is_file() and not path.is_symlink(), 'missing worker grant')
        raw = path.read_bytes()
        digests.append(sha256(raw).hexdigest())
        return raw

    for _, _, base, series in _series(plan):
        bind(base / series['follow_on']['original'])
        for entry in series['assignments']:
            for name in ('request', 'mine_request'):
                bind(base / entry[name])
            if entry.get('panel_signers'):
                for signer in json.loads(bind(base / entry['panel_signers']), object_pairs_hook=unique):
                    bind(Path(signer['funding']))
            role = entry['role_inputs']
            for name in ('plan_funding', 'deal_funding', 'ordinary_c1_funding', 'owner_grant', 'plan_draft', 'policy'):
                bind(base / role[name])
            for file in role['service_funding'] + role['panel_specs']:
                bind(base / file)
    for worker in plan['workers']:
        if worker['command'] == 'follow-paid-claim':
            checked_file(worker['request'])
    return sha256(_json(digests)).hexdigest()


def inventory(plan, pin, count, reports, reserved, *, direct_models=None):
    """Extend native key checks with cross-series ROLE reservations and cost caps."""
    from paid_autonomous_four import checked_file
    from t12_paid_replay import CANDIDATE, CANDIDATE_SHA
    raw = CANDIDATE.read_bytes()
    require(sha256(raw).hexdigest() == CANDIDATE_SHA, 'different approved model profile')
    first = json.loads(raw)['classId']
    scope(plan, pin, count, first)
    limits = plan['longRunLimits']
    require(authority_digest(plan) == limits['authoritySha256'], 'changed worker grant')
    stages = dict(replay=0, final=0, award=0)
    protected, used = set(), set(reserved)
    for worker, report in zip(plan['workers'], reports, strict=True):
        if worker['command'] == 'mine-paid-series':
            for job in report['jobs']:
                used.update(map(_point, job['fundingInputs']))
            continue
        operation = _read(checked_file(worker['request']))['operation']
        stage = operation['stage']
        fees = list(operation['fees'])
        if operation.get('responsibility'):
            protected.add(_point(operation['responsibility']['bond']))
            fees.append(operation['responsibility']['fee'])
        points = {_point(f['point']) for f in fees}
        require(stage == report['stage'] and len(points) == len(fees)
                and points == set(map(_point, report['fundingInputs'])), 'different follower fee reservations')
        for fee in fees:
            require(0 < unsigned(fee['fee_cap']) < unsigned(fee['output']['value']), 'invalid follower fee')
            stages[stage] += fee['fee_cap']
        used.update(points)
    require(all(0 < n <= limits['followerFeesSompi'][k] for k, n in stages.items()),
            'follower fees exceed session budget')
    starts, successors, funding, first_slot = set(), set(), 0, False
    if direct_models is not None:
        require(set(direct_models) == set(pin['modelDecisions'])
                and pin['modelJobCounts'][first] >= 3, 'different resident and external inventory')
        starts.add(first)
        successors.add(first)
        first_slot = True
        funding = unsigned(direct_models[first]['limitSompi'])
        totals = dict.fromkeys(set(direct_models) - starts, 0)
        allocated = {k:set(map(_point,row['inputs'])) for k,row in direct_models.items()}
        require(allocated[first] <= reserved, 'missing resident input reservations')
    for index, worker, base, series in _series(plan):
        goal = series['follow_on']
        require(unsigned(goal['pipeline_version']) == 1, 'independent follow-on pipeline required')
        caps = goal['funding_limits_sompi']
        models = worker['modelIds']
        # A series with a relative successor runs sequentially. Each model
        # needs a separate miner that can start before any predecessor ends.
        if isinstance(series['assignments'][0]['assignment'], str):
            starts.add(models[0])
        for model, entry, cap, job in zip(models, series['assignments'], caps, reports[index]['jobs'], strict=True):
            funding += unsigned(cap)
            if direct_models is not None:
                require(model in totals and set(map(_point, job['fundingInputs'])) <= allocated[model],
                        'external miner duplicates resident or uses another model allocation')
                totals[model] += cap
                require(totals[model] <= unsigned(direct_models[model]['limitSompi']),
                        'external miner exceeds model limit')
            selector = entry['assignment']
            if isinstance(selector, dict) and 'successor_of_job' in selector:
                require(models[selector['successor_of_job']] == model, 'successor changes paid model')
                successors.add(model)
            elif model == first and job['slot'] == plan['firstPaidFinal']['slot']:
                first_slot = True
            role = entry['role_inputs']
            protected.update(map(_point, role['dealer_bonds']))
            mine = _read(base / entry['mine_request'])['operation']
            protected.add(_point(mine['producer_bond']))
            if mine.get('supplier'):
                protected.add(_point(mine['supplier']['bond']))
            if entry.get('panel_signers'):
                protected.update(_point(s['bond']) for s in _read(base / entry['panel_signers']))
            for file in [role['plan_funding'], role['deal_funding'], role['ordinary_c1_funding'], *role['service_funding']]:
                point = _point(_read(base / file)['point'])
                require(point not in used, 'overlapping ROLE and worker fee reservations')
                used.add(point)
    require(used.isdisjoint(protected), 'bond reserved as a fee input')
    require(starts == set(pin['modelDecisions']), 'missing parallel paid miner')
    require(first_slot and successors == starts, 'missing first slot or paid successor')
    require(0 < funding <= limits['fundingLimitSompi'], 'miner limits exceed session budget')


def verify_quotes(plan, commands, deadline, resumed, checkpoint):
    """Recheck native prospective reservations; future admissions remain conditional."""
    from paid_autonomous_four import _preflight_output
    selected = str(unsigned(checkpoint['daa'])) + ':' + hash64(checkpoint['block'])
    for index, _, _, series in _series(plan):
        raw = _preflight_output([*commands[index], '--quote', '--checkpoint', selected], 180, deadline)
        quote = json.loads(raw, object_pairs_hook=unique)
        require(quote['outcome'] == 'finite_series_unsigned_preflight' and quote['genesis'] == plan['genesis']
                and quote['submitted'] is False and unsigned(quote['signatures']) == 0
                and quote['capacity']['status'] in ('exact-prospective-set-fits', 'future-demands-pending'),
                'native prospective capacity unavailable')
        caps = series['follow_on']['funding_limits_sompi']
        require(unsigned(quote['fundingLimitSompi']) == sum(caps), 'different native funding limit')
        for i, (job, cap) in enumerate(zip(quote['jobs'], caps, strict=True)):
            require(unsigned(job['job']) == i and job['assignment'] == series['assignments'][i]['assignment'],
                    'different quoted job')
            # A retained registration may already own the Court reservation.
            # The native resume path refuses a second registration signature.
            registration = job['registrationQuote']
            if (resumed and registration['status'] == 'retained-registration-requires-normal-resume'
                    and registration['freshSignatureAllowed'] is False):
                continue
            require(registration['status'] in ('native-unsigned-admission-quote', 'awaiting-selected-assignment',
                                                'awaiting-selected-PREPARED', 'awaiting-actual-close-candidate',
                                                'awaiting-original-owner-opening', 'awaiting-selected-allocation'),
                    'registration is closed, unavailable or already sealed')
            envelope = job['prerequisites']['fundingEnvelope']
            require(unsigned(envelope['limitSompi']) == cap and envelope['shortageSompi'] == '0'
                    and envelope['hasCourtReservation'] is False and 0 < int(envelope['knownMaximumSompi']) <= cap,
                    'unavailable or over-budget job reservation')
    require(authority_digest(plan) == plan['longRunLimits']['authoritySha256'], 'changed worker grant')

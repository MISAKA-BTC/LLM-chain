"""RFC-0014 prospective direct service screen. No transactions or clock control.

The diagnostic input is a projection, not a Genesis or a signed authority.
Use absolute selected edges with independent clocks (see test_tb1_direct_preflight).
No DAA/Blue/Work rate is inferred and omitted opportunities are never filled in.
Each candidate has its own finite signed bounds and carrier reservation estimates.
"""
from bisect import bisect_left, bisect_right
from collections import defaultdict
import re

from devnet_verification import MARKET_CYCLES, RATE_PERIOD_MS, RUN_MS
from paid_direct_genesis import EDGE_VERSIONS
from protected_claim_observation import hash64, require, unsigned
from tb1_paid_limits import durations, scope

# palw_fast_final600, cycle::PreparationPhasesV1::CANDIDATE,
# fast_vss::{transition,release}, resident_authority::lease_window.
PERIOD = 600_000
LOOKAHEAD = 2
CLOSE_LEAD = 30_000
PHASES = ('exchange', 'complaints', 'reveals', 'consistency', 'readyPackets')
AXES = ('edge', 'daa', 'blue', 'clockMs', 'work', 'realMs')
RESOURCES = ('computeMass', 'transientMass', 'verification', 'io', 'transport', 'retained')
ROLE = ('normalRole', 'recoveryRole', 'substitution', 'handover')
JOB = ('job', 'queueFreeze', 'execFreeze', 'execStable', 'execShares', 'execCertificate',
       'claim', 'panelFreeze', 'panelStable', 'panelShares', 'panelCertificate', 'g14', 'final')
STAGES = ('registration', 'start', 'lease', *ROLE, *PHASES, 'jointReady', *JOB)


def _position_bounds(native, capacity):
    """Necessary positions only, relative to the last registration and cycle S.

    The authenticated registration anchor is its source block. Its accepting
    child may be the first depth edge. The Start candidate cannot be one of
    the three edges its parent must already cover (direct::registration_cut).
    """
    from paid_direct_genesis import AUTH_DEPTH
    from .direct_carriage import ORDINARY
    depth = native.get('directRegistration')
    require(depth == AUTH_DEPTH and all(unsigned(depth[k]) for k in ('version','selectedEdges','blue','daa')),
            'different W12 selected registration depth')
    parent = depth['selectedEdges']
    registration = dict(startParentDelta=dict(edges=parent, blue=depth['blue'], daa=depth['daa']),
                        earliestStartEdgeDelta=parent+1, earliestStartChildDelta=parent+2,
                        earliestLeaseEdgeDelta=parent+3, earliestLeaseChildDelta=parent+4)
    # A recovery source timestamp is a lower bound on the accepting
    # child's prefix. Intersect the allowed source prefix interval with
    # that implied by the debit. No service slot or plan supplies a draw.
    recovery = capacity['originalRecovery']
    lo, hi = recovery['fromMs'], recovery['throughMs']
    paths = {}
    for mode in ('idle','burst','cooldown'):
        delay = recovery[mode+'Ms']
        latest = hi-delay
        paths[mode] = dict(latestSourcePrefixMs=latest, earliestDebitMs=unsigned(lo+delay),
                           shortageMs=max(0,lo-latest), intersects=lo<=latest)
    return dict(registration=registration,
                original=dict(installed=recovery['installed'], fromMs=lo, throughMs=hi,
                              minimumDistinctPositions=2, recovery=paths,
                              recoveryFits=any(p['intersects'] for p in paths.values()),
                              ordinaryStages=list(ORDINARY)))


def initial_supply(native, plan=None, *, live_job=None):
    """Necessary bound for W10 through W13 before any paid Final, independent of a simulated timeline.

    At Genesis count only the recovery path. No natural draws are booked.
    The W13 live read is scoped to the current prepared offer and does not
    approve a future offer, release, or finalization.
    """
    if live_job is not None:
        from paid_direct_genesis import RESERVED_VERSION
        require(plan is not None and native.get('tb1CarriageVersion') == RESERVED_VERSION
                and 'directSupply' in native and 'tb1CarriageRulesId' in native,
                'selected Job preview requires installed W13')
    data = native.get('directSupply')
    capacity = None
    if 'tb1CarriageRulesId' in native:
        from . import direct_carriage
        capacity = direct_carriage.profile_bounds(native)
        if capacity.get('perEdge'):
            capacity['preFinal'] = _position_bounds(native,capacity)
        if 'directSupply' not in native and capacity['available']:
            reason = 'no adopted native W12 supply' if capacity.get('perEdge') else 'no adopted native W11 supply'
            if 'paidVersion' in capacity:
                reason = f"W13 v{capacity['paidVersion']} predecessor has no installed paid service or selected authority"
            return dict(windows={},capacity=capacity,sufficient=False,marketPositions=0,
                        unreservedDrawsCredited=0,reason=reason)
    require(type(data) is dict and (data.get('market1') is True or capacity is not None and data.get('market1') is False)
            and data.get('roundCarriesPosition') is False
            and ('carriage' in data)==('tb1CarriageRulesId' in native), 'missing or unsupported native TB1 supply')
    recovery = data['recovery']
    expected = dict(idle_ms=120_000,interval_ms=120_000,burst_limit=4,
                    cooldown_ms=180_000,max_inactivity_ms=240_000)
    require(recovery == expected and all(unsigned(v) for v in recovery.values())
            and [unsigned(data[k]) for k in ('closeLeadMs','execEndMs','panelStartMs','panelEndMs')]
                == [CLOSE_LEAD,30_000,240_000,270_000], 'different T13 recovery or independent round windows')
    cut = unsigned(data['activationDaa'])
    if 'minimalGc2Activation' in native:
        require(cut == unsigned(native['minimalGc2Activation']['activationDaa']), 'different Minimal supply cut')
    if plan is not None:
        require(unsigned(data['originMs']) == plan['originMs']
                and cut <= unsigned(plan['activationDaa']), 'different native supply origin or activation')
    windows = {}
    # Inclusive millisecond endpoints. Queue and EXEC freeze precede S.
    for name,lo,hi in (('freeze',-data['closeLeadMs'],-1), ('exec',0,data['execEndMs']),
                       ('panel',data['panelStartMs'],data['panelEndMs'])):
        upper = 1 + (hi-lo)//recovery['interval_ms']
        phase = (capacity or {}).get('controlPhases', {}).get(name)
        needed = phase['minimumPositions'] if phase else 2
        windows[name] = dict(fromMs=lo, throughMs=hi, minimumPositions=needed,
                             recoveryUpperBound=upper, additionalPositions=max(0,needed-upper))
    result = dict(windows=windows, intervalMs=recovery['interval_ms'], marketPositions=0,
                  unreservedDrawsCredited=0, sufficient=all(w['additionalPositions']==0 for w in windows.values()))
    if 'carriage' in data:
        result['capacity'] = capacity
        result['carriage'] = direct_carriage.diagnostic(native,plan)
        # Neither the slot count nor retrospective measurements authorize a
        # new admission. The active native supply reader is required first.
        if 'controlPhases' in capacity:
            # Necessary physical bound only. Calendar slots are shared across
            # stages and markets. No tally here creates a selected position.
            rule = data['carriage']
            count = rule['slotLimit']
            live = count - (count + 3)//4
            turns = sum(w['minimumPositions'] for w in capacity['controlPhases'].values())
            result['physicalBound'] = dict(totalSlots=count, worstOneStopped=live,
                minimumTurns=turns, oneRetry=1, deficit=max(0,turns+1-live),
                selectedPositionsCredited=0)
        result['sufficient'] = (result['carriage']['qualification']
                                and result['carriage']['sufficient']
                                and capacity['firstCapacityShortage'] is None
                                and not result.get('physicalBound',{}).get('deficit',0))
        if live_job is not None:
            # Only the exact unsigned Job at this selected parent. Never merge
            # observations supplied by the service plan or extrapolate a pair.
            from .direct_fleet import job_position
            observations = job_position(native,plan,**live_job)
            result['scope'] = 'first-job-selected-parent'
            result['observations'] = observations
            result['sufficient'] = (len(observations) == 8 and capacity['firstCapacityShortage'] is None
                                    and capacity['listing']['selected'] is True and not result['physicalBound']['deficit'])
    return result


def _capacity_reason(capacity):
    missing = ''
    if capacity['available']:
        first = capacity['firstCapacityShortage']
        if first:
            missing += f", first capacity shortage at {first['stage']}"
            for axis, cost in first['axes'].items():
                missing += f", {axis} requires {cost['required']} with {cost['remaining']} available"
        if capacity.get('perEdge'):
            if 'preFinal' in capacity:
                depth = capacity['preFinal']['registration']['startParentDelta']
                missing += (f", Start parent needs {depth['edges']} selected edges"
                            f", Blue +{depth['blue']} and DAA +{depth['daa']} after last registration")
            original = capacity['originalRecovery']
            if original['shortageMs']:
                source = 'installed' if original['installed'] else 'conditional'
                missing += (f", {source} recovery Original debit earliest S+{original['earliestDebitMs']} ms"
                            f" exceeds S+{original['throughMs']} by {original['shortageMs']} ms"
                            ", require an eligible ordinary Original source and in-window UTXO acceptance")
            for axis, cost in capacity['roleOverlapIfUnsplit']['axes'].items():
                if cost['deficit']:
                    missing += f", unsplit ROLE overlap would lack {cost['deficit']} {axis} Mass"
            held = capacity['listing'].get('ifThreeRetentionRows')
            if held and held['oneLane']['deficit']:
                missing += (f", one untransferred market with three retained rows would lack "
                            f"{held['oneLane']['deficit']} bytes before receipts and history")
            if 'paidVersion' in capacity:
                return missing + ', W13 requires selected paid authority, unspent inputs and reservations'
            return missing + ', W12 requires selected reservations and observed ordinary supply'
        for axis in ('transient','compute'):
            bound = capacity[axis]
            missing += (f", {axis} Mass requires SCHEDULE >= {bound['scheduleMinimum']} "
                        f"and <= {bound['scheduleMaximum']} (deficit {bound['deficit']})")
        if capacity['listing']['selected'] is True:
            missing += f", listing stock deficit >= {capacity['listing']['minimumDeficit']} bytes"
        stock = capacity['preparation']
        if stock['minimumDeficit']:
            missing += (f", preparation stock requires >= {stock['minimum']} with {stock['limit']} available"
                        f" (deficit >= {stock['minimumDeficit']} bytes before receipts and indexes)")
    else:
        missing += ', '+capacity['reason']
    return missing


def require_genesis_capacity(native):
    """Reject an impossible W11 before building the predecessor fleet."""
    from .direct_carriage import profile_bounds
    capacity = profile_bounds(native)
    require('directSupply' not in native and (not capacity['available']
            or native['tb1CarriageCapacity']['schedule'] is None
            and capacity['listing']['selected'] is None), 'expected bare W11 capacity')
    if not capacity['available'] or capacity['firstCapacityShortage']:
        raise ValueError('W11 Genesis cannot reserve initial service' + _capacity_reason(capacity))


def require_supply(native, plan=None, *, live_job=None):
    supply = initial_supply(native,plan,live_job=live_job)
    if live_job is not None:
        require(supply.get('scope') == 'first-job-selected-parent' and supply['sufficient'],
                'missing W13 selected Job resources')
        return supply['observations']
    missing = ', '.join(f"{k}={w['additionalPositions']}" for k,w in supply['windows'].items()
                        if w['additionalPositions'])
    if 'carriage' in supply:
        physical = supply.get('physicalBound')
        if physical and physical['deficit']:
            missing += f", physical slot deficit {physical['deficit']} with one stopped seat and one retry"
        missing += ', no authenticated prospective TB1 control and ordinary supply'
    if 'capacity' in supply:
        missing += _capacity_reason(supply['capacity'])
    if not supply['windows']:
        missing = supply['reason']+missing
    require(supply['sufficient'], 'uncovered pre-Final selected positions: '+missing)


def intake_sequence(clock, origin):
    require(unsigned(clock) >= unsigned(origin), 'SCHEDULE before origin')
    cycle, offset = divmod(clock-origin, PERIOD)
    n = cycle + 1 + int(offset >= PERIOD-CLOSE_LEAD)
    unsigned(origin + n*PERIOD)
    return n


def _values(row):
    return tuple(unsigned(row[k], 512 if k == 'work' else 64) for k in AXES)


def _vector(row):
    require(type(row) is list and len(row) == len(RESOURCES), 'expected six resource columns')
    return tuple(map(unsigned, row))


class Timeline:
    def __init__(self, plan):
        self.rows = rows = plan['opportunities']
        require(type(rows) is list and rows, 'missing selected opportunities')
        self.origin = unsigned(plan['originMs'])
        self.clocks = []
        for i, row in enumerate(rows):
            values = _values(row)
            require(row['edge'] == i and row['clockMs'] >= self.origin,
                    'missing selected edge or clock before origin')
            if i:
                require(row['blue'] > rows[i-1]['blue'] and all(a <= b for a,b in zip(last,values)),
                        'selected clock rollback or non-child')
            last = values
            self.clocks.append(row['clockMs'])
        self.begin = unsigned(plan['operationEdge'])
        prep, run = durations(plan['launch'])
        require(self.begin < len(rows) and rows[self.begin]['realMs'] < prep*1000,
                'operation anchor outside original preparation')
        self.long = 'longRunLimits' in plan['launch']
        self.stop = unsigned((rows[self.begin]['realMs'] if self.long else 0) + run*1000)
        self.end = bisect_left(rows, self.stop, key=lambda r:r['realMs'])
        self.activation = unsigned(plan['activationDaa'])

    def coverage(self):
        begin = self.rows[self.begin]
        # At expiry the observer records the last selected point. Do not
        # admit a carrier at expiry or credit a later point to this session.
        end = bisect_right(self.rows, self.stop, key=lambda r:r['realMs'])-1
        # SCHEDULE is origin + selected RateClock elapsed. Count market
        # boundaries on the latter, even when the origin is unaligned.
        samples = [v-self.origin for v in self.clocks[self.begin:end+1]]
        gaps = sum(b//RATE_PERIOD_MS > a//RATE_PERIOD_MS+1 for a,b in zip(samples,samples[1:]))
        elapsed = samples[-1]-samples[0]
        real = self.rows[end]['realMs']-begin['realMs']
        return dict(operation=begin, last=self.rows[end], wallDurationMs=real,
                    wallCoverage=self.long and real == RUN_MS, marketDurationMs=elapsed,
                    observedPeriods=elapsed//RATE_PERIOD_MS, missingIntervals=gaps,
                    marketCoverage=self.long and real == RUN_MS and not gaps
                    and elapsed//RATE_PERIOD_MS >= MARKET_CYCLES)

    def find(self, previous, stage, *, since=0, through=None, delta=None):
        first = max(previous+1,bisect_left(self.clocks,since))
        if delta is not None:
            for k, amount in zip(AXES, _values(delta)):
                target = unsigned(self.rows[previous][k]+amount, 512 if k == 'work' else 64)
                first = bisect_left(self.rows, target, lo=first, key=lambda r:r[k])
        require(first < self.end and (through is None or self.clocks[first] <= through),
                f'{stage} no selected opportunity within original bounds from edge {previous}')
        return first


def _point(entry):
    return hash64(entry['transactionId']), unsigned(entry['index'],32)


def _fleet(plan, timeline):
    launch, pin, models = plan['launch'], plan['pin'], plan['models']
    require(launch['genesis'] == pin['genesis'] == plan['genesis']
            and launch['sourceCommit'] == plan['sourceCommit'] and launch['clock'] == {'mode':'wall'}
            and pin['chainClockMode'] == 'wall' and pin['network'] == 'devnet-1'
            and len(set(plan['peers'])) == len(plan['peers']) == 8
            and all(type(p) is str and p.strip() for p in plan['peers']), 'wrong launch or fleet')
    if timeline.long:
        scope(launch, pin, 8, plan['firstModel'])
        limit = launch['longRunLimits']
        require(re.fullmatch('[0-9a-f]{64}', limit['authoritySha256']), 'missing signed inventory digest')
        cap = unsigned(limit['fundingLimitSompi'])
    else:
        from .job_plan import SMOL
        require(pin['modelJobCounts'] == {SMOL:2} and plan['firstModel'] == SMOL
                and 0 < unsigned(pin['awardSource']['sessionMaxRequests']) <= 3,
                'short profile requires two SmolLM2 Jobs and shared three-request ceiling')
        from tb1_paid_limits import CEILINGS
        budget = plan['budgetSompi']
        require(set(budget) == set(CEILINGS) and all(unsigned(budget[k]) <= v for k,v in CEILINGS.items()),
                'unapproved short run costs')
        cap = budget['allocationsIncludingSplit']-budget['splitFees']
    require(set(models) == set(pin['modelDecisions']) == set(pin['modelJobCounts']), 'wrong paid model set')
    payments, reservations = set(), set()
    spent = 0
    minimum = [0]*len(RESOURCES)
    for model, row in models.items():
        # Model-specific simultaneous baseline, excluding the per-stage
        # carriers priced in _capacity (charge each reservation only once).
        load = _vector(row['concurrentResources'])
        require(any(load), 'missing model reservations')
        minimum = [unsigned(a+b) for a,b in zip(minimum,load)]
        require(hash64(row['decision']) == pin['modelDecisions'][model] and hash64(row['authority'])
                and unsigned(row['effectiveEdge']) < timeline.begin
                and unsigned(row['matureEdge']) <= timeline.begin, 'model authorization or maturity unavailable')
        for key, seen in (('inputs',payments), ('reservations',reservations)):
            count = unsigned(pin['modelJobCounts'][model])
            # A Minimal Job spends independent Original and review fees.
            required = 2*count if key == 'inputs' else count
            require(count > 0 and type(row[key]) is list and len(row[key]) >= required,
                    'missing per-Job reservation or independent Original and review inputs')
            for entry in row[key]:
                item = _point(entry) if key == 'inputs' else hash64(entry)
                require(item not in seen, 'reused paid input or capacity reservation')
                seen.add(item)
        require(0 < unsigned(row['limitSompi']) <= unsigned(row['availableSompi']), 'model funds insufficient')
        spent = unsigned(spent+row['limitSompi'])
    require(spent <= cap, 'aggregate funding ceiling exceeded')
    return dict(models=len(models), jobs=sum(pin['modelJobCounts'].values()), fundingSompi=spent,
                concurrentResources=minimum)


def _capacity(candidate, events, fleet, timeline):
    # Absolute half-open intervals include existing obligations, stock and
    # protected lanes. Combine every change on one edge before testing limits.
    limits = _vector(candidate['capacity'])
    stages = set(STAGES).union(stage for _,stage in events)
    costs = {k:_vector(candidate['costs'][k]) for k in stages}
    require(all(limits) and all(any(v) for v in costs.values()), 'unpriced carrier')
    changes = defaultdict(lambda: [0]*len(limits))

    def add(edge, vector, sign):
        for i,v in enumerate(vector):
            changes[edge][i] += sign*v

    # Costs carry per-edge usage plus *new* stock. Existing obligations
    # and all other concurrent work arrive as separately bounded holds.
    add(timeline.begin, fleet['concurrentResources'], 1)
    add(timeline.end, fleet['concurrentResources'], -1)
    for hold in candidate['holds']:
        lo,hi = unsigned(hold['fromEdge']),unsigned(hold['untilEdge'])
        require(lo < hi, 'empty reservation')
        amount = _vector(hold['resources'])
        add(lo,amount,1)
        add(hi,amount,-1)
    for edge, stage in events:
        add(edge,costs[stage],1)
        add(edge+1,(*costs[stage][:5],0),-1)
        # Keep new stock through the projection. Forecasts cannot rely
        # on GC or settlement releasing an unobserved pending obligation.
    current, peak = [0]*len(limits), [0]*len(limits)
    for edge, delta in sorted(changes.items()):
        for i,d in enumerate(delta):
            current[i] += d
            require(current[i] <= limits[i],
                    f'edge {edge} {RESOURCES[i]} needs {current[i]}, available {limits[i]}')
            peak[i] = max(peak[i],current[i])
    return dict(zip(RESOURCES,peak))


def lease_deadline(origin, sequence):
    return unsigned(unsigned(origin) + (unsigned(sequence)-LOOKAHEAD)*PERIOD)


def ready_floor(origin_ms, selected_start_ms, signed_first):
    """Independent consensus-clock calculation. No conversion to elapsed wall time."""
    delta = unsigned(unsigned(selected_start_ms)-unsigned(origin_ms))
    first = max(unsigned(signed_first), unsigned(delta//PERIOD + LOOKAHEAD + 2))
    preparation = lease_deadline(origin_ms, first)
    ready = unsigned(preparation+900_001)
    return dict(firstSequence=first, preparationFromMs=preparation, jointReadyFromMs=ready,
                minimumConsensusDelayMs=ready-selected_start_ms)


def _round(t, lease, n, duty):
    start = unsigned(t.origin+n*PERIOD)
    prep = unsigned(start-LOOKAHEAD*PERIOD)
    require(t.clocks[lease] <= prep and unsigned(start+21_600_000) <= duty['coverageUntilMs'],
            'insufficient signed preparation or retention coverage')
    cuts = {}
    prior = lease
    # Private exchange, then (previous cut, current cut] for each packet phase.
    for i,stage in enumerate(PHASES):
        prior = cuts[stage] = t.find(prior,stage,since=prep+i*180_000+int(i>0),through=prep+(i+1)*180_000)
    ready = cuts['jointReady'] = t.find(prior,'jointReady',since=prep+900_001,through=start-1)
    require(t.rows[ready]['daa'] < duty['serviceUntilDaa'], 'Ready outside signed service')
    return dict(sequence=n,startMs=start,intakeCut=start-CLOSE_LEAD,stages=cuts)


def _phase_positions(t, phases, s, edge, until_daa, until_ms):
    """Necessary selected edges only. Never infer authority from a calendar.

    Adjacent phase bounds are inclusive. In particular an edge at S+240s
    cannot be both the last Original turn and the first PANEL turn.
    """
    cursor = edge
    end = bisect_left(t.rows, until_daa, lo=edge, hi=t.end, key=lambda row:row['daa'])
    available = {}
    for name, phase in phases.items():
        lower = phase['fromMs']
        if lower is not None:
            cursor = bisect_left(t.clocks, unsigned(s+lower), lo=cursor, hi=end)
        hi = min(until_ms-1,unsigned(s+phase['throughMs']))
        stop = bisect_right(t.clocks,hi,lo=cursor,hi=end)
        needed = phase['minimumPositions']
        require(stop-cursor >= needed,
                f'W13 {name} needs {needed} distinct selected edges through {hi}, available {stop-cursor}')
        available[name] = dict(firstEdge=cursor, lastEdge=cursor+needed-1, throughMs=hi)
        cursor += needed
    return available


def _job(t, cycle, previous, contract, duty, next_start, *, phases=None):
    # Only the first eligible intake is bound. A downstream failure does
    # not retarget the accepted Job to a later cycle.
    stages = {}
    s, cut = cycle['startMs'],cycle['intakeCut']
    ready = cycle['stages']['jointReady']
    require(unsigned(contract['readyFromDaa']) <= t.rows[ready]['daa'] <= unsigned(contract['readyThroughDaa']),
            'Ready outside the original Job opening')
    edge = t.find(max(ready,previous), 'job', through=cut-1)
    require(edge < next_start and intake_sequence(t.clocks[edge],t.origin) == cycle['sequence'],
            'no current assignment for selected admission')
    stages['job'] = edge
    # fast_jobs::collection freezes on the first edge crossing the cut.
    stages['queueFreeze'] = t.find(edge,'queueFreeze',since=cut,through=s-1)
    def step(name, parent, lo, hi, gate=None):
        stages[name] = t.find(stages[parent],name,since=lo,through=hi,
                              delta=contract[gate] if gate else None)
    step('execFreeze','queueFreeze',cut,s-1)
    step('execStable','execFreeze',cut,s+30_000,'stable')
    step('execShares','execStable',s,s+30_000)
    step('execCertificate','execShares',s,s+30_000)
    step('claim','execCertificate',s+210_000,s+240_000,'inference')
    step('panelFreeze','claim',s+210_000,s+269_999)
    step('panelStable','panelFreeze',s+210_000,s+270_000,'stable')
    step('panelShares','panelStable',s+240_000,s+270_000)
    step('panelCertificate','panelShares',s+240_000,s+270_000)
    end = unsigned(contract['deadlineMs'])-1
    earliest = s+240_000
    review_end = end
    if phases:
        review_end = min(end,s+phases['review']['throughMs'])
        earliest = s+phases['final']['fromMs']
        end = min(end,s+phases['final']['throughMs'])
    # S+450s reserves the full 180s replay contingency after PANEL.
    # The native calendar has no G14 embargo. Keep the late turns in
    # _phase_positions, price actual completion from the signed replay delta.
    step('g14','panelCertificate',s+240_000,review_end,'replay')
    step('final','g14',earliest,end,'finality')
    require(t.rows[stages['panelCertificate']]['daa'] < duty['serviceUntilDaa']
            and t.rows[stages['final']]['daa'] < unsigned(contract['deadlineDaa'])
            and t.rows[stages['final']]['daa'] < duty['evidenceUntilDaa'], 'original DAA deadline missed')
    return dict(sequence=cycle['sequence'], positions={k:t.rows[v] for k,v in stages.items()},
                jobToFinalMs=t.rows[stages['final']]['realMs']-t.rows[edge]['realMs'])


def _registrations(t, plan, candidate, regs, first):
    # Match the pre-Genesis seat order and both fee slots without deriving a
    # Genesis hash or fabricating an application from their commitments.
    seats = candidate['registrations']
    budget = (plan['launch']['longRunLimits'] if t.long else plan)['budgetSompi']
    require(len(seats) == 4 and [s['operator'] for s in seats] == first['seats']
            and unsigned(candidate['openDaa']) <= t.rows[min(regs)]['daa']
            and candidate['startUntilDaa'] < unsigned(first['serviceUntilDaa']),
            'wrong ordered roster or direct start window')
    before = t.rows[first['startEdge']-1]
    seen = {_point(entry) for row in plan['models'].values() for entry in row['inputs']}
    identities = set()
    fees = 0
    for edge,seat in zip(regs,seats):
        at = t.rows[edge]
        for k,n in zip(AXES,_values(candidate['stableRegistration'])):
            require(before[k]-at[k] >= n, f'registration not stable on {k}')
        require(len(seat['keys']) == 4 and hash64(seat['payer'])
                and unsigned(seat['bondActivationDaa']) <= at['daa']
                and 0 < unsigned(candidate['exposureSompi']) <= unsigned(seat['bondAvailableSompi']),
                'inactive or unbacked start seat')
        for key in (seat['owner'],seat['operator'],*seat['keys']):
            require(hash64(key) not in identities, 'overlapping initial seat identities')
            identities.add(key)
        for entry in (seat['bond'],seat['join'],seat['registration']):
            point = _point(entry)
            require(point not in seen, 'conflicting start input')
            seen.add(point)
        total = 0
        for entry in (seat['join'],seat['registration']):
            require(unsigned(entry['matureDaa']) <= at['daa']
                    and 0 < unsigned(entry['capSompi']) <= unsigned(entry['availableSompi']),
                    'unavailable initial seat fees')
            total += entry['capSompi']
        require(total <= unsigned(seat['feeCapSompi']), 'initial fee commitment exceeded')
        fees = unsigned(fees+seat['feeCapSompi'])
    require(fees <= unsigned(candidate['cumulativeCapSompi']) <= budget['roles']
            and 4*candidate['exposureSompi'] <= budget['committee'], 'initial aggregate commitment exceeded')
    return fees


def _accepted_child(t, carrier, name, until_daa, *, through=None):
    # The next selected child accepts this carrier. The worker may use
    # that authority only on a subsequent edge. Never search past a late
    # child, or use a DAA/Blue increment as a proxy for this position.
    child = carrier+1
    require(child < t.end and t.rows[child]['daa'] < until_daa
            and (through is None or t.clocks[child] <= through),
            f'{name} missing accepting child within original bounds at edge {child}')
    return child


def _candidate(t, plan, candidate, fleet, result, *, commissioned=False, per_edge=False, phases=None, market_operation=False):
    terms = candidate['terms']
    require(len(terms) == (7 if t.long else 1), 'need seven ordinary assignments for a long run')
    starts = [unsigned(term['startEdge']) for term in terms]
    require(starts == sorted(set(starts)) and starts[-1] < t.end, 'missing ordinary handover opportunity')
    rows = t.rows
    regs = list(map(unsigned, candidate['seatRegistrationEdges']))
    require(len(regs) == len(set(regs)) == 4 and min(regs)>0 and max(regs)<starts[0]
            and rows[starts[0]]['daa'] < unsigned(candidate['startUntilDaa']),
            'direct start needs four prior registrations in the original start window')
    if market_operation:
        require(commissioned and per_edge and phases and unsigned(plan['marketReadyEdge']) <= t.begin < min(regs),
                'W14 needs a reserved market opening before registration')
    for k,n in zip(AXES,_values(candidate['registrationFloor'])):
        require(rows[min(regs)][k] >= n, f'premature registration on {k}')
    if per_edge:
        from paid_direct_genesis import AUTH_DEPTH
        last, parent = rows[max(regs)], rows[starts[0]-1]
        for key, bound in (('edge','selectedEdges'),('blue','blue'),('daa','daa')):
            require(parent[key]-last[key] >= AUTH_DEPTH[bound], f'missing selected registration {key} depth')
        result['startChild'] = rows[_accepted_child(t,starts[0],'start',candidate['startUntilDaa'])]
    result['seatFeeCapsSompi'] = _registrations(t,plan,candidate,regs,terms[0])
    result['registrations'] = [rows[e] for e in regs]
    result['firstService'] = rows[starts[0]]
    intervals = [rows[b]['realMs']-rows[a]['realMs'] for a,b in zip(starts,starts[1:])]
    result.update(handoverIntervalsMs=intervals, sixHandoversMs=sum(intervals),
                  withinComparisonBand=t.long and 6*3_600_000 <= sum(intervals) <= 6*5_400_000,
                  generations=[],pair=[])
    events = [(edge,'registration') for edge in regs]
    last_end = 0
    first_cycles = []
    for i,(start,duty) in enumerate(zip(starts,terms)):
        require(duty['type'] == ('direct' if not i else 'normal'),
                'only normal handovers count')
        seats = list(map(hash64,duty['seats']))
        require(len(set(seats)) == len(seats) == 4 and unsigned(duty['faults']) <= 1,
                'invalid four-seat fault assumption')
        if i:
            incoming = duty['incoming']
            active = set(terms[i-1]['seats'])
            standby = list(map(hash64,incoming['reserves']))
            quorum = list(map(hash64,incoming['signers']))
            require(standby and len(set(standby)) == len(standby) and not set(standby).intersection(seats)
                    and 3 <= len(set(quorum)) == len(quorum) <= 4 and set(quorum) <= active,
                    'missing standby or predecessor quorum')
            normal,recovery,substitution,handover = edges = [unsigned(incoming[k]) for k in ROLE]
            require(starts[i-1] < min(normal,recovery) and max(normal,recovery) < handover < start
                    and normal < substitution < start
                    and rows[max(substitution,handover)]['daa'] < terms[i-1]['serviceUntilDaa'],
                    'late or unauthorized handover preparation')
            events.extend(zip(edges,ROLE))
        events.append((start,'start'))
        at = rows[start]
        require(t.activation <= at['daa'] < unsigned(duty['serviceUntilDaa']) < unsigned(duty['evidenceUntilDaa']) < 2**64-1
                and unsigned(duty['leaseVersion']) == 3, 'inactive or unbounded resident duty')
        floor = ready_floor(t.origin, at['clockMs'], duty['firstSequence'])
        n = floor['firstSequence']
        end = unsigned(duty['endSequenceExclusive'])
        require(last_end <= n < end <= n+1120, 'empty, overlapping or oversized resident lease')
        last_end = end
        unsigned(duty['coverageUntilMs'])
        deadline = floor['preparationFromMs']
        setup = duty.get('leaseSetup')
        if setup is not None:
            require(unsigned(setup['realMs']) > 0, 'missing lease preparation duration')
        # Price all four consents, exchange, fee checks and selection before
        # the first preparation phase. Never shift an accepted start.
        lease = t.find(start,'lease',through=deadline,delta=setup)
        round_anchor = lease
        if per_edge and not i:
            lease = max(lease,result['startChild']['edge']+1)
            round_anchor = _accepted_child(t,lease,'lease',duty['serviceUntilDaa'],through=deadline)
            result['leaseChild'] = rows[round_anchor]
        require(lease < (starts[i+1] if i+1 < len(starts) else t.end)
                and rows[lease]['daa'] < duty['serviceUntilDaa'], 'lease after initial service')
        events.append((lease,'lease'))
        if commissioned and not i:
            # W13 reserved control: the three paid operator acceptances
            # belong to Genesis. Do not price them again alongside VSS.
            early = phases is not None
            edge = max(regs) if early else lease
            result['operatorRegistrations'] = []
            for _ in range(3):
                edge = t.find(edge,'operator')
                events.append((edge,'operator'))
                result['operatorRegistrations'].append(rows[edge])
            if early:
                require(edge < start, 'missing three Genesis operator acceptances before Start')
            committed = t.find(edge,'operatorChild')
            require(committed <= (start if market_operation else t.begin) and rows[committed]['daa'] < duty['serviceUntilDaa'],
                    'missing operator confirmation by Start or operation anchor')
            result['operatorsConfirmed'] = rows[committed]
        next_start = starts[i+1] if i+1<len(starts) else t.end
        usable = []
        for sequence in range(n,end):
            cycle = _round(t,round_anchor,sequence,duty)
            events.extend((edge,k) for k,edge in cycle['stages'].items())
            ready = cycle['stages']['jointReady']
            eligible = max(ready+1,t.begin)
            if (eligible < next_start and rows[eligible]['daa'] < duty['serviceUntilDaa']
                    and intake_sequence(t.clocks[eligible],t.origin) == sequence):
                usable.append(sequence)
                if not i:
                    first_cycles.append(cycle)
        result['generations'].append(dict(generation=i+1,start=at,lease=rows[lease],
                                           leaseDeadlineMs=deadline,leaseSlackMs=deadline-t.clocks[round_anchor],
                                           leaseSetupRealMs=rows[lease]['realMs']-at['realMs'],
                                           firstSequence=n,endSequenceExclusive=end,intakeSequences=usable,
                                           jointReadyFromMs=floor['jointReadyFromMs']))
    require(first_cycles and len(plan['pairContracts']) == 2, 'missing first-term intake or pair')
    ready = rows[first_cycles[0]['stages']['jointReady']]
    result['jointReady'] = ready
    anchor = rows[t.begin]['realMs']
    result['preparationSlackMs'] = durations(plan['launch'])[0]*1000-(anchor if market_operation else ready['realMs'])
    if market_operation:
        require(t.begin < ready['edge'] < t.end, 'first Joint Ready outside operation')
        result['operationToReadyMs'] = ready['realMs']-anchor
        result['operatorConfirmationCut'] = starts[0]
    else:
        require(ready['edge'] <= t.begin, 'first Joint Ready outside preparation')
        result['readyToOperationMs'] = anchor-ready['realMs']
    result['initialRounds'] = [dict(sequence=c['sequence'], startMs=c['startMs'],
                                    positions={k:rows[e] for k,e in c['stages'].items()})
                               for c in first_cycles]
    result['genesisToReadyMs'] = ready['realMs']-rows[0]['realMs']
    previous = t.begin-1
    contracts = list(plan['pairContracts'])
    if market_operation and t.long:
        # The resident continuation uses the same signed Job template.
        # Its third turn inherits the existing cuts, never a renewed deadline.
        require(unsigned(plan['pin']['modelJobCounts'][plan['firstModel']]) >= 3,
                'missing W14 continuation authority')
        contracts.append(contracts[-1])
    for ordinal,contract in enumerate(contracts):
        # If a prior Final used up a whole intake, skip the unused window.
        # A bound Job failure never retries a different round.
        cycle = next((c for c in first_cycles if previous+1 < t.end
                      and t.clocks[previous+1] < c['intakeCut']),None)
        require(cycle is not None, 'no further initial-term Job intake')
        job = _job(t,cycle,previous,contract,terms[0],starts[1] if t.long else t.end,phases=phases)
        if phases:
            job['phaseLowerBounds'] = _phase_positions(
                t,phases,cycle['startMs'],job['positions']['job']['edge'],
                min(terms[0]['serviceUntilDaa'],contract['deadlineDaa']),contract['deadlineMs'])
        first_cycles = [c for c in first_cycles if c['sequence'] > cycle['sequence']]
        if ordinal < 2:
            result['pair'].append(job)
        else:
            result['continuation'] = job
        events.extend((p['edge'],stage) for stage,p in job['positions'].items())
        previous = job['positions']['final']['edge']
        if per_edge:
            checks = {}
            final_cut = contract['deadlineMs']-1
            if phases:
                final_cut = min(final_cut,cycle['startMs']+phases['final']['throughMs'])
                checks['g14'] = rows[_accepted_child(t,job['positions']['g14']['edge'],'g14',
                    min(terms[0]['serviceUntilDaa'],contract['deadlineDaa']),
                    through=min(contract['deadlineMs']-1,cycle['startMs']+phases['review']['throughMs']))]
                require(checks['g14']['edge'] < job['positions']['final']['edge'], 'Final before G14 acceptance')
                checks['job'] = rows[_accepted_child(t,job['positions']['job']['edge'],'job',
                    min(terms[0]['serviceUntilDaa'],contract['deadlineDaa']),through=cycle['intakeCut']-1)]
            for stage, through in (('execFreeze',cycle['startMs']-1),
                                   ('execCertificate',cycle['startMs']+30_000),
                                   ('claim',cycle['startMs']+240_000),
                                   ('panelCertificate',min(cycle['startMs']+270_000,contract['deadlineMs']-1)),
                                   ('final',final_cut)):
                edge = job['positions'][stage]['edge']
                until = min(terms[0]['serviceUntilDaa'],contract['deadlineDaa'])
                checks[stage] = rows[_accepted_child(t,edge,stage,until,through=through)]
            job['acceptingChildren'] = checks
            # The second offer is new only after the first selected Final
            # has been observed. Its preparation may already be underway.
            previous = checks['final']['edge']
        if len(result['pair']) == 1:
            result['genesisToFirstFinalMs'] = rows[previous]['realMs']-rows[0]['realMs']
    require((not t.long or previous < starts[1]) and rows[previous]['daa'] < terms[0]['serviceUntilDaa'],
            'continuation Final after change of assignment' if len(contracts)>2 else 'second Final after change of assignment')
    # Template ordinals are indexed by sequence, including unspent gaps.
    slots = result.get('continuation',result['pair'][1])['sequence'] - result['generations'][0]['firstSequence'] + 1
    # W10 resident Original reserves two additional supplier response
    # inputs per template ordinal. They cannot fund Job or review packets.
    required = (4 if commissioned else 2)*(slots + plan['pin']['modelJobCounts'][plan['firstModel']] - len(contracts))
    result['firstModelInputsRequired'] = required
    require(len(plan['models'][plan['firstModel']]['inputs']) >= required,
            'missing Original and review inputs for skipped sequences')
    result['peak'] = _capacity(candidate,events,fleet,t)
    result['intakeSlots'] = sum(len(g['intakeSequences']) for g in result['generations'])
    require(result['intakeSlots'] >= fleet['jobs'], 'insufficient independent intake sequences')
    result['projected'] = True


def registration_window(native, candidate, timeline):
    """Diagnostic for the original native stability floor, even on a rejected plan."""
    depth = unsigned(native['finalityDepth'])
    start = unsigned(candidate['terms'][0]['startEdge'])
    regs = list(map(unsigned,candidate['seatRegistrationEdges']))
    require(len(set(regs)) == len(regs) == 4 and 0 < min(regs) <= max(regs) < start,
            'missing four earlier seat registrations')
    rows = timeline.rows
    last, parent = rows[max(regs)], rows[start-1]
    if 'directRegistration' in native:
        policy = native['directRegistration']
        minimum = unsigned(last['blue']+unsigned(policy['blue']))
        return dict(registrationVersion=2, lastRegistration=last, startParent=parent,
                    earliestParentBlue=minimum, missingBlue=max(0,minimum-parent['blue']),
                    missingDaa=max(0,last['daa']+unsigned(policy['daa'])-parent['daa']),
                    missingEdges=max(0,max(regs)+unsigned(policy['selectedEdges'])-(start-1)))
    minimum = unsigned(last['blue']+depth+1)
    return dict(finalityDepth=depth, lastRegistration=last, startParent=parent,
                earliestParentBlue=minimum, missingBlue=max(0,minimum-parent['blue']),
                blueAvailableByOperation=rows[timeline.begin]['blue'],
                meetsBlueFloorByOperation=rows[timeline.begin]['blue'] >= minimum)


def _projection_inputs(native, plan):
    service = native['tb1DirectService']
    require(native['network'] == 'devnet-1' and plan['kind'] == 'tb1-direct-preflight-v1'
            and hash64(native['genesis']) == plan['genesis']
            and hash64(service['rulesId']) == plan['rulesId']
            and hash64(service['configuration']) == plan['configuration']
            and re.fullmatch('[0-9a-f]{40}',plan['sourceCommit'])
            and plan['sourceCommit'] == native['build']['sourceCommit'], 'different direct service profile')
    t = Timeline(plan)
    fleet = _fleet(plan,t)
    require(unsigned(plan['marketReadyEdge']) <= t.begin and plan['candidates'], 'missing opening market or candidate')
    coverage = t.coverage()
    supply = None
    if 'directRegistration' in native or 'directSupply' in native:
        supply = initial_supply(native,plan)
    return t, fleet, coverage, supply


def _screen_candidate(native, plan, fixed, t, fleet, supply, candidate, report):
    if fixed is not None:
        from .direct_readback import match
        report['registrationWindow'] = registration_window(native,candidate,t)
        match(native,fixed,plan,candidate)
    per_edge = native.get('tb1CarriageVersion') in EDGE_VERSIONS
    if per_edge:
        from paid_direct_genesis import AUTH_DEPTH
        require(native.get('directRegistration') == AUTH_DEPTH and supply
                and supply.get('capacity',{}).get('perEdge'), 'missing W12 registration or capacity')
    _candidate(t,plan,candidate,fleet,report,commissioned='directRegistration' in native,per_edge=per_edge,
               phases=supply['capacity'].get('controlPhases') if per_edge else None,
               market_operation=native.get('splitGenesis') is True)


def pair_calendar(rule, capacity, origin_ms, coverage_until_ms, pair, *, continuation=None):
    """Same physical bound before funding and after policy installation."""
    from . import direct_carriage
    require(len(pair) == 2, 'missing W13 pair calendar')
    lease_end = unsigned(coverage_until_ms)
    windows = []
    jobs = [*pair,continuation] if continuation is not None else pair
    for job in jobs:
        start = unsigned(origin_ms + job['sequence']*direct_carriage.PERIOD)
        for name,phase in capacity['controlPhases'].items():
            # Even ignoring conflicts with selected reservations a finite
            # Genesis calendar must cover both Jobs through the last child.
            lo = (job['positions']['job']['clockMs'] if phase['fromMs'] is None
                  else start + phase['fromMs'])
            hi = min(lease_end-1,job['phaseLowerBounds'][name]['throughMs'])
            windows.append((job['sequence'], name, lo, hi, phase['minimumPositions']))
    return direct_carriage.pair_slot_floor(rule, windows)


def unsigned_preparation(native, plan, fixed, index):
    """Screen installed W13 files before there is a selected Lease.

    This may prepare the supervisor inputs only. Each registration needs a
    live position. The resident checks the prepared Job before signing.
    """
    from paid_direct_genesis import RESERVED_VERSION
    from . import direct_carriage, direct_fees
    require(native.get('tb1CarriageVersion') == RESERVED_VERSION and fixed is not None
            and native['build']['privateIntegrationConfig'] is True, 'expected installed isolated W13')
    t, fleet, coverage, supply = _projection_inputs(native,plan)
    chosen = plan['candidates'][unsigned(index)]
    candidate = {}
    _screen_candidate(native,plan,fixed,t,fleet,supply,chosen,candidate)
    candidate['projected'] = False
    require(not t.long or coverage['wallCoverage'] and coverage['marketCoverage'],
            'incomplete W13 operation coverage')
    candidate['carriage'] = direct_carriage.diagnostic(native,plan,chosen,candidate)
    capacity = supply['capacity']
    require(capacity['listing']['selected'] is True and capacity['firstCapacityShortage'] is None
            and not supply['physicalBound']['deficit'], 'insufficient installed W13 capacity')
    direct_fees.check(native,fixed,chosen['registrations'])
    candidate['physicalSlotFloor'] = pair_calendar(direct_carriage.rules(native), capacity,
        plan['originMs'], chosen['terms'][0]['coverageUntilMs'], candidate['pair'],
        continuation=candidate.get('continuation'))
    return candidate


def compare(native, plan, *, fixed=None):
    """Screen untrusted isolated projections. Never creates an execution grant."""
    t, fleet, coverage, supply = _projection_inputs(native,plan)
    reports = []
    for candidate in plan['candidates']:
        report = dict(projected=False)
        try:
            _screen_candidate(native,plan,fixed,t,fleet,supply,candidate,report)
            if supply is not None and not supply['sufficient']:
                report['timelineFits'] = True
                report['projected'] = False
                if 'carriage' in supply:
                    from . import direct_carriage
                    report['carriage'] = direct_carriage.diagnostic(native,plan,candidate,report)
                first = supply.get('capacity', {}).get('firstCapacityShortage')
                if first:
                    deadline = None
                    if first['stage'] == 'registration':
                        deadline = dict(daaExclusive=candidate['startUntilDaa'])
                    elif first['stage'] == 'lease':
                        deadline = dict(daaExclusive=candidate['terms'][0]['serviceUntilDaa'],
                                        clockMsInclusive=report['generations'][0]['leaseDeadlineMs'])
                    report['firstCapacityShortage'] = dict(first, deadline=deadline)
                require_supply(native,plan)
        except (ValueError, KeyError, TypeError, IndexError) as exc:
            report['projected'] = False
            report['blocked'] = f'{type(exc).__name__}: {exc}'
        reports.append(report)
    return dict(kind=plan['kind'],genesis=plan['genesis'],rulesId=plan['rulesId'],
                configuration=plan['configuration'],commit=plan['sourceCommit'],fleet=fleet,
                initializationMs=t.rows[0]['realMs'],coverage=coverage,candidates=reports,initialSupply=supply,
                longScenarioFits=t.long and coverage['wallCoverage'] and coverage['marketCoverage']
                and any(r['projected'] for r in reports), assumption='projectedSelectedOpportunities',
                manifestChecked=fixed is not None, qualification=False,launchAuthorized=False,signingAuthorized=False)

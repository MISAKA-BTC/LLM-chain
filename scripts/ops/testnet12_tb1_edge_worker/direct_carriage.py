"""Prospective and retrospective checks for bounded TB1 control carriage.

Counts are opportunities, never a permission or a selected edge. A selected
read must be supplied by the pinned native history reader, independently
of any plan. The old W10 bootstrap has no such authority. Even a complete
retrospective comparison cannot grant a future slot or a public activation.
"""
import tb1_control_history as control_history
from paid_direct_genesis import CARRIAGE, CARRIAGE_DOMAINS, EDGE_VERSIONS, MARKET_VERSIONS, PAID_VERSIONS, RESERVED_VERSION, carriage_id, STAGE, carriage_wire

from protected_claim_observation import hash64, require, unsigned

INTERVALS = (1_000,2_000)
POLICIES = dict(clockPolicy='tb1-time-quorum-v1',parentStallPolicy='next-certified-slot-v1',
                selectionPolicy='gc2-security-parent-v1')
DELAYS = ('skewMs','signatureMs','propagationMs','verificationMs')
PERIOD = 600_000
WINDOWS = {'freeze':(-30_000,-1),'exec':(0,30_000),'panel':(240_000,270_000)}
# A derived cut may coincide with a real operation but cannot supply a
# carrier. The FFEXE002 transaction and all disclosures share ONE edge.
ORDINARY = ('job','claim','g14','final')
DERIVED = ('queueFreeze','panelFreeze')
CONTROL = ('registration','start','lease','vss','jointReady','execFreeze','execStable',
           'execShares','execCertificate','panelStable','panelShares','panelCertificate')
STAGES = ('jointReady','job','queueFreeze','execFreeze','execStable','execShares','execCertificate',
          'claim','panelFreeze','panelStable','panelShares','panelCertificate','g14','final')
BUDGET = ('computeMass','transientMass','storageMass','verification','io','transport','retained','signatures','stock','feeSompi')


def rules_id(rule,interval):
    raw = CARRIAGE.pack(rule['version'],rule['originMs'],interval,rule['slotLimit'],*rule['order'],
                        rule['faults'],rule['quorum'],*(rule[k] for k in DELAYS))
    return carriage_id(raw)


# fast_cycle_vss and fast_vss::transition::independent_stock_floor.
# This covers one independent EXEC/PANEL pair. The selected writer prices
# receipts, indexes, service lots and any additional active preparations.
_PUBLIC = 8 + 2*64 + 2*4 + 1 + 4 + 4*66 + control_history.SIGNATURE_BYTES
_READY = 8 + 4 + 64 + 2*4 + 2*64 + control_history.SIGNATURE_BYTES
PAIR_STOCK = 2*(80*(_PUBLIC+1024) + 16*(_READY+1024)) + 65_536


def profile_bounds(native):
    """Read the W11 fixed split or W12 individual floors, even before Minimal.

    Solve two inequalities on one immutable SCHEDULE partition. A later
    lease does not spend a registration slot. Its floor still constrains
    how large the partition must be at installation.
    """
    view = native.get('tb1CarriageCapacity')
    if view is None:
        return dict(available=False,reason='native W11 capacity readback unavailable',launchAuthorized=False)
    require(type(view) is dict and unsigned(view['version']) in CARRIAGE_DOMAINS
            and unsigned(native.get('tb1CarriageVersion',1))==view['version'] and native['network']=='devnet-1'
            and hash64(view['genesis'])==native['genesis']
            and hash64(view['rulesId'])==native['tb1CarriageRulesId']
            and hash64(view['policy'])==native['capacityPolicy']==STAGE.hex(), 'different W11 capacity contract')
    schedule = view['schedule']
    market = view['market1']
    require(schedule is None or type(schedule) is list and len(schedule)==6 and all(map(unsigned,schedule)),
            'invalid W11 SCHEDULE partition')
    require((market is None or type(market) is bool)
            and ('directSupply' not in native or market is native['directSupply']['market1'] and schedule is not None),
            'different adopted market contract')
    require(unsigned(view['retainedStage'])==9_437_184, 'different funded W11 envelope')
    if view['version'] != 1:
        return _edge_bounds(view,native)
    def axis(index,name,expected):
        data = view[name]
        stage,join,lease,release = [unsigned(data[k]) for k in ('stage','join','lease','planRelease')]
        require((stage,join,lease,release)==expected, 'different funded W11 envelope')
        lower,upper = unsigned(lease+release),stage-join
        require(unsigned(data['scheduleMinimum'])==lower and unsigned(data['scheduleMaximum'])==upper
                and unsigned(data['minimum'])==unsigned(join+lower)
                and unsigned(data['deficit'])==max(0,lower-upper), 'different W11 static partition bounds')
        bound = dict(data,formula='lease + planRelease <= SCHEDULE <= stage - join',
                     insideOnlyDeficit=max(0,lower-stage))
        if schedule is not None:
            require(schedule[index] <= stage, 'SCHEDULE exceeds the native stage')
            bound.update(configured=schedule[index],insideDeficit=max(0,lower-schedule[index]),
                         outsideDeficit=max(0,schedule[index]-upper))
        return bound
    compute = axis(0,'compute',(100_000,66_834,56_019,38_673))
    transient = axis(1,'transient',(260_000,224_496,181_236,111_852))
    # Listing is conditional on the separately adopted TX version. Do
    # not add stock to mass, or charge a listing lane to a bare Genesis.
    listing = dict(selected=market)
    required = unsigned(view['listingLane'])
    require(required == 39*(5*PAIR_STOCK + 9*65_536), 'different native listing lane')
    if market is True:
        limit = min(view['retainedStage'],schedule[5]) if schedule is not None else view['retainedStage']
        require(required>0 and unsigned(view['listingDeficit'])==max(0,required-limit),
                'different W11 listing floor')
        listing.update(required=required,limit=limit,minimumDeficit=view['listingDeficit'])
    else:
        require(view['listingDeficit'] is None, 'unselected market cannot spend a TB1 stock reservation')
    # fast_cycle::market_preparation_fits charges the first paid pair in
    # addition to every listing lane. One lane is a necessary lower bound.
    stock = PAIR_STOCK + (required if market is True else 0)
    limit = view['retainedStage'] if schedule is None else min(schedule[5],view['retainedStage'])
    preparation = dict(paidPair=PAIR_STOCK,minimum=stock,limit=limit,minimumDeficit=max(0,stock-limit))
    result = dict(available=True,compute=compute,transient=transient,listing=listing,preparation=preparation,launchAuthorized=False,
                  resume='re-evaluate the native fixed partition and signed duties under an adopted compatible profile')
    result['firstCapacityShortage'] = _first_capacity_shortage(result)
    return result


def listing_pressure(lanes, stage, schedule, protected):
    """Conditional floors only. Never treat a model count as selected lanes.

    Match venue/supply/capacity::stage_peak before any transfer. A separate
    39-cycle reservation does not itself release the current originals.
    Both numbers exclude actual receipts, indexes and restoration overhead.
    """
    require(unsigned(lanes) <= 256 and unsigned(protected) <= unsigned(stage)
            and unsigned(schedule) <= stage, 'invalid W12 listing reservation')
    provisional = lanes*(5*PAIR_STOCK+9*65_536)
    floor = unsigned(PAIR_STOCK+provisional)
    room = min(stage-protected,schedule)
    return dict(lanes=lanes,untransferred=provisional,marketPerReplica=unsigned(39*provisional),
                required=floor,remaining=room,deficit=max(0,floor-room))


def original_recovery(view,native):
    """The recovery source must fit both the proposal and actual debit.
    All offsets use the signed cycle start. Bare Genesis is conditional."""
    installed = 'directSupply' in native
    policy = native['directSupply']['recovery'] if installed else dict(
        idle_ms=120000,interval_ms=120000,burst_limit=4,cooldown_ms=180000)
    idle = unsigned(policy['idle_ms'])
    cooldown = unsigned(policy['cooldown_ms'])
    burst = unsigned(policy['interval_ms']) if unsigned(policy['burst_limit'])>1 else cooldown
    debit = unsigned(210000+min(idle,burst))
    expected = dict(installed=installed,fromMs=210000,throughMs=240000,idleMs=idle,burstMs=burst,
                    cooldownMs=cooldown,earliestDebitMs=debit,shortageMs=max(0,debit-240000),
                    withinWindow=debit<=240000)
    actual = view.get('originalRecovery')
    require(type(actual) is dict and set(actual)==set(expected) and
            all(type(actual[k]) is type(v) and actual[k]==v for k,v in expected.items()),
            'different W12 native Original recovery bounds')
    return expected


def _edge_bounds(view, native):
    # Only necessary inequalities. No presumed positions, custodians,
    # transfers, acceptance children or reusable payment inputs.
    stage = view['stage']
    require(type(stage) is list and [unsigned(x) for x in stage]==
            [100_000,260_000,16_384,134_217_728,4_194_304,9_437_184]
            and unsigned(view['retainedStage'])==stage[5]
            and unsigned(view['paidPair'])==PAIR_STOCK
            and unsigned(view['listingLane'])==39*(5*PAIR_STOCK+9*65_536),
            'different W12 native envelope')
    schedule = view['schedule']
    require(schedule is None or all(v<=s for v,s in zip(schedule,stage,strict=True)),
            'W12 schedule exceeds stage')
    market = view['market1']
    require(market is None or market is (view['version'] in MARKET_VERSIONS), 'different W12 market version')
    if 'directSupply' in native:
        r = native['directSupply']['carriage']
        require(unsigned(r['version'])==view['version'] and r['rulesId']==view['rulesId'],
                'different W12 selected rules')
    limit = stage[5] if schedule is None else schedule[5]
    result = dict(available=True,perEdge=True,launchAuthorized=False,originalRecovery=original_recovery(view,native),
                  listing=dict(selected=market,bytesPerLane=view['listingLane'],custodyConfirmed=False),
                  preparation=dict(paidPair=PAIR_STOCK,minimum=PAIR_STOCK,limit=limit,
                                   minimumDeficit=max(0,PAIR_STOCK-limit)),
                  firstCapacityShortage=None,
                  resume='price selected positions, payments, dependencies, custody and acceptance children')
    if view['version'] in PAID_VERSIONS:
        result['paidVersion'] = view['version']
    if view['version'] == RESERVED_VERSION:
        # Read the very same phase table that quote() and admission use.
        # The first lower bound depends on the selected Job parent.
        phases = view.get('controlPhases')
        expected = [[None,-30001,2],[-30000,-1,4],[0,30000,5],[210000,240000,3],
                    [240000,270000,5],[450000,480000,3],[480000,510000,2]]
        require(phases == expected and all(type(v) is int or v is None for row in phases for v in row),
                'different W13 native control phases')
        names = ('job','freeze','exec','original','panel','review','final')
        result['controlPhases'] = {
            name:dict(fromMs=lo,throughMs=hi,minimumPositions=count)
            for name,(lo,hi,count) in zip(names,phases,strict=True)}
    else:
        require('controlPhases' not in view, 'reserved calendar on a fixed schedule')
    axes = ('compute','transient')
    if view['version'] in MARKET_VERSIONS:
        # The three independent policy retention rows are conditional;
        # neither reserve all lanes nor exempt any previously selected one.
        held = 3*1_048_576
        result['listing'].update(activeLanes=None,transferredBytesCredited=0,
                provisionalPerLane=listing_pressure(1,stage[5],limit,0)['untransferred'],
                ifThreeRetentionRows=dict(protected=held,oneLane=listing_pressure(1,stage[5],limit,held)))
    # A Genesis read cannot establish a split or disjoint clock windows.
    # Report the overlap independently of the unconditional structural floors.
    overlap = result['roleOverlapIfUnsplit'] = dict(selected=False,axes={})
    # SCHEDULE phases 6 and 7 reserve the same interval. The initial
    # ROLE freeze and release may only be separated by the selected reader.
    result['planWithServiceIfConcurrent'] = dict(selected=False,axes={})
    for axis,name,expected in zip(range(2),axes,((66_834,23_520,56_019,38_673,32_285,38_673,32_493),
                                               (224_496,51_240,181_236,111_852,86_300,111_852,87_132)),strict=True):
        data = view[name]
        require(unsigned(data['stage'])==stage[axis] and
                tuple(unsigned(data[k]) for k in ('join','start','lease','planRelease','serviceShort',
                                                   'roleRelease','roleCertificate'))==expected,
                'different W12 funded envelope')
        require(unsigned(data.get('planReference'))==(18_337,30_508)[axis],
                'different W12 funded release reference')
        full = unsigned(data['planRelease']+data['planReference'])
        result[name] = dict(data,planPublication=full)
        role = max(data['roleRelease'],data['roleCertificate'])
        conditional = min(stage[axis]-role,schedule[axis] if schedule else stage[axis])
        demand = unsigned(full+data['serviceShort'])
        result['planWithServiceIfConcurrent']['axes'][name] = dict(
            required=demand,remaining=conditional,deficit=max(0,demand-conditional))
        room = stage[axis]-data['roleRelease']-data['roleCertificate']
        if schedule is not None:
            room = min(room,schedule[axis])
        overlap['axes'][name] = dict(remaining=room,required=data['serviceShort'],
                                     deficit=max(0,data['serviceShort']-room))
    for op in ('join','start','lease','planPublication','serviceShort','preparation'):
        needs = {}
        if op=='preparation':
            if limit<PAIR_STOCK:
                needs['retained'] = dict(required=PAIR_STOCK,remaining=limit,deficit=PAIR_STOCK-limit)
        else:
            for i,axis in enumerate(axes):
                need = result[axis][op]
                room = schedule[i] if schedule and op in ('serviceShort','planPublication') else stage[i]
                if need>room:
                    needs[axis] = dict(required=need,remaining=room,deficit=need-room)
        if needs:
            result['firstCapacityShortage'] = dict(stage=op,axes=needs,deadline=None,resume=result['resume'])
            break
    return result


def require_lease_resources(native, resources):
    """Necessary floors only. The native admission prices the complete UTXOs."""
    cap = profile_bounds(native)
    require(cap['available'] and type(resources) is list and len(resources)==6,
            'missing W11 lease resources or native prices')
    # Inputs, outputs and transaction framing always add bytes beyond the
    # payload and header. No inferred fee, storage mass or available UTXO.
    transport = control_history.PROOF_BYTES + control_history.LEASE_PAYLOAD + 1
    # This check is for the first direct lease only. The Start pays the
    # admission packet. Later signed cycles must still cover every actual
    # original, including the complete three-signature stability packet.
    operation = 'serviceShort' if cap.get('perEdge') else 'lease'
    floors = (cap['compute'][operation],cap['transient'][operation],
              control_history.minimum_signatures('lease',1),transport+1,transport,
              cap['preparation']['minimum']+1)
    for key, n, floor in zip(('computeMass','transientMass','verification','io','transport','retained'),
                             resources,floors,strict=True):
        require(unsigned(n)>=floor, f'W11 lease {key} requires at least {floor}, authorized {n}')
    if cap.get('perEdge'):
        view = native['tb1CarriageCapacity']
        ceilings = view['schedule'] if view['schedule'] is not None else view['stage']
        # Actual plans, history and outstanding duties may leave less.
        for i,(n,limit) in enumerate(zip(resources,ceilings,strict=True)):
            require(n <= limit, f'W12 lease axis {i} exceeds the native ceiling {limit}')


def opening_lease_stock(native, resources, listing, first, end):
    from testnet12_tb1_edge_model_gate import first_listing
    """Check the W14 first listing against the actual lease before any consent.

    The listing opens at a RateClock offset, with 40 starts 900 s apart.
    A lane that overlaps several cycles owns one peak, not 40 peaks.
    The native lease still prices all active lanes, encoded rows and earlier
    holds against the selected state. No prospective handoff frees stock.
    """
    require(native.get('splitGenesis') is True and unsigned(first)<unsigned(end)
            and hash64(listing['model'])==first_listing(native)['model']
            and unsigned(listing['settledRounds'])<=40, 'different opening or lease')
    require_lease_resources(native, resources)
    start = unsigned(listing['openedMs'])
    overlapping = [r for r in range(listing['settledRounds'],40)
                   if first <= unsigned(start + r*900_000)//PERIOD < end]
    stage = native['tb1CarriageCapacity']['retainedStage']
    room = listing_pressure(int(bool(overlapping)),stage,resources[5],0)
    # The first lease and its indexes always add positive encoded bytes.
    require(room['required'] < room['remaining'],
            f"W14 first lease needs more than {room['required']} retained bytes before transfer")
    return dict(rounds=overlapping,stock=room,transferredBytesCredited=0)


def _first_capacity_shortage(capacity):
    # Before policy installation there is no concrete JOIN position. Report
    # the impossible split without assuming that all stage mass is available.
    axes = ('compute', 'transient')
    if 'configured' not in capacity['compute']:
        stages = [('partition', 'scheduleMinimum', 'scheduleMaximum')]
    else:
        stages = [('registration', 'join', None), ('lease', 'scheduleMinimum', 'configured')]
    for stage, need, room in stages:
        deficits = {}
        for name in axes:
            bound = capacity[name]
            remaining = bound[room] if room else bound['stage'] - bound['configured']
            if bound[need] > remaining:
                deficits[name] = dict(required=bound[need], remaining=remaining, deficit=bound[need]-remaining)
        if deficits:
            return dict(stage=stage, axes=deficits, deadline=None, resume=capacity['resume'])
    return None


def _latency(rule):
    return unsigned(2*rule['signatureMs']+3*rule['propagationMs']+2*rule['verificationMs'])


def rules(native):
    data = native['directSupply']
    r = data['carriage']
    require(type(r) is dict and set(r)=={'version','rulesId','genesis','activationDaa','originMs',
            'intervalMs','slotLimit','operators','order','faults','quorum',*POLICIES,*DELAYS}
            and all(r[k]==v for k,v in POLICIES.items()) and native['network']=='devnet-1'
            and unsigned(r['version']) in CARRIAGE_DOMAINS and unsigned(native.get('tb1CarriageVersion',1))==r['version']
            and hash64(r['genesis'])==native['genesis']
            and unsigned(native['directRegistration']['version'])==2
            and unsigned(r['activationDaa'])==unsigned(native['tb1DirectService']['openDaa'])
            and unsigned(r['originMs'])>0
            and unsigned(r['intervalMs']) in INTERVALS and unsigned(r['slotLimit'])>0
            and type(r['order']) is list and sorted(map(unsigned,r['order']))==list(range(4))
            and type(r['operators']) is list and len(r['operators'])==len(set(map(hash64,r['operators'])))==4
            and unsigned(r['faults'])==1 and unsigned(r['quorum'])==3
            and all(unsigned(r[k])>0 for k in DELAYS[1:]), 'unknown control carriage rules or roster')
    raw = carriage_wire({k:r[k] for k in ('version','originMs','intervalMs','slotLimit','order','faults','quorum',*DELAYS)})
    require(carriage_id(raw)==hash64(r['rulesId'])==native.get('tb1CarriageRulesId'),
            'no certified slot time or different control carriage rules ID')
    return r


def _slot_candidates(rule, step, lo, hi):
    origin,limit,skew = rule['originMs'],rule['slotLimit'],rule['skewMs']
    delay = _latency(rule)
    first = max(0,(lo-origin)//step)
    end = min(limit,1+(hi-origin)//step)
    possible,complete = [],[]
    if 2*skew+delay<step:
        for k in range(first,end):
            begin = origin+k*step
            stamp = max(lo,begin+skew)
            if stamp<begin+step-skew-delay and stamp<=hi:
                possible.append(k)
                if stamp+delay+skew<=hi:
                    complete.append(k)
    return first,end,possible,complete


def pair_slot_floor(rule, windows):
    """Pack the pair in order, including one retry per phase.

    Check all possible offsets of a single absent seat. The same slot
    cannot serve two windows even when their clock endpoints intersect.
    This only checks physical time. The selected native booking still
    has to protect the market, the control mask and existing authority.
    """
    step = rule['intervalMs']
    next_free = [0]*4
    result = []
    for sequence, name, lo, hi, needed in windows:
        require(unsigned(lo) <= unsigned(hi) <= lo+PERIOD and unsigned(needed)>0,
                'invalid physical slot window')
        _, _, _, complete = _slot_candidates(rule, step, lo, hi)
        for missing in range(4):
            live = [k for k in complete if k >= next_free[missing] and k % 4 != missing]
            require(len(live) >= needed+1,
                    f"W13 {name} physical slots exhausted in cycle {sequence} with one outage and retry")
            next_free[missing] = live[needed]+1
        result.append(dict(sequence=sequence, phase=name, positions=needed, retries=1,
                           lastSlotByOutageOffset=[v-1 for v in next_free]))
    return result


def _bounds(rule,step,start,name,*,window=None):
    """Inclusive clock cuts intersect half-open physical slots.

    A slot can certify a stamp in [open+skew, close-skew-latency).
    For the conservative count the last verification must also fit
    before the original cut. A stopped seat never donates its own slot.
    """
    lo,hi = [unsigned(start+delta) for delta in WINDOWS[name]] if window is None else window
    require(unsigned(lo) <= unsigned(hi) <= lo+PERIOD, 'invalid physical slot window')
    first,end,possible,complete = _slot_candidates(rule,step,lo,hi)
    # The rotation starts at the first unused authority slot. Rotating
    # the list permutes seats without changing the minimum over outages.
    remaining = [sum(1 for k in complete if k%4!=i) for i in range(4)]
    worst = min(remaining)
    return dict(fromMs=lo,throughMs=hi,intersectingSlots=max(0,end-first),
                stampOpportunities=len(possible),completeByCut=len(complete),
                worstOneStopped=worst,maximumLost=len(complete)-worst,
                minimumPositions=2,minimumShortfall=max(0,2-worst),
                minimumDerivedPositions=int(name=='freeze'),selectedPositionsCredited=0)


def comparison(rule,start):
    candidates = []
    for step in INTERVALS:
        finite = rule['originMs']+step*rule['slotLimit'] < 1<<64
        turn = _latency(rule)+2*rule['skewMs']
        candidates.append(dict(intervalMs=step,rulesId=rules_id(rule,step),configured=rule['intervalMs']==step,
                          validCalendar=finite and step>turn,
                          slotRangeFinite=finite,requiredWidthMs=turn+1,slackMs=step-turn-1,
                          windows={name:_bounds(rule,step,start,name) for name in WINDOWS} if finite else {},
                          reservedDraws=0,guaranteedHeartbeats=0,signingAuthorized=False))
    return candidates


def shortage(stage,reason,*,required=1,remaining=0,deadline=None):
    return dict(stage=stage,reason=reason,required=required,remaining=remaining,deadline=deadline,
                resume='re-read the same native selected history, authority, unspent inputs and reservations before expiry')


def diagnostic(native,plan=None,candidate=None,report=None):
    rule = rules(native)
    # All ordinary positions remain necessary. The two automatic freezes
    # require existing authenticated activity even with perfect attendance.
    result = dict(rulesId=rule['rulesId'],intervalMs=rule['intervalMs'],faults=rule['faults'],
                  roster=rule['operators'],order=rule['order'],quorum=rule['quorum'],
                  ordinaryPerJob=list(ORDINARY),derivedCuts=list(DERIVED),jobs=[],
                  illustrativeWindows=comparison(rule,unsigned(native['directSupply']['originMs']+PERIOD)),
                  firstShortage=shortage('registration','no native selected registration and child',
                      deadline={'daaExclusive':candidate['startUntilDaa']} if candidate else None),
                  sufficient=False,qualification=False,launchAuthorized=False,signingAuthorized=False)
    if report and report.get('pair'):
        require(unsigned(candidate['openDaa'])==rule['activationDaa'] and candidate['terms'][0]['seats']==rule['operators'],'carriage operator order differs from Genesis')
        jobs = list(report['pair'])
        if 'continuation' in report:
            jobs.append(report['continuation'])
        for job in jobs:
            seq = unsigned(job['sequence'])
            start = unsigned(plan['originMs']+seq*PERIOD)
            result['jobs'].append(dict(sequence=seq,startMs=start,comparison=comparison(rule,start),
                                       originalDeadline={k:plan['pairContracts'][min(1,len(result['jobs']))][k]
                                           for k in ('deadlineDaa','deadlineMs')}))
    return result



def _slot(rule,carrier,parent,point,prior):
    """Recompute the non-signature part of carriage::prepare on a checked original."""
    k = control_history.slot(rule,carrier,prior,initial=True)
    require(rule['originMs']<=parent['clockMs']<carrier['stampMs']
            and point['clockMs']<carrier['deadlineMs']
            and rule['activationDaa']<=point['daa']<unsigned(carrier['deadlineDaa'])<(1<<64)-1
            and point['work']==parent['work'] and all(parent['clockMs']<v['timeMs'] for v in carrier['timeVotes']),
            'expired, repeated, overweight or unassigned control slot')
    require(all(unsigned(carrier['measurement'][k])<=rule[k] for k in DELAYS),
            'measured control latency exceeds original bounds')
    return k


class Deficit(ValueError):
    def __init__(self,stage,reason,**fields):
        super().__init__(reason)
        self.details = shortage(stage,reason,**fields)


def _stock(carrier):
    # Available is from the native reservation AFTER protected Court,
    # market and other work. Do not sum capacity snapshots across edges.
    resources = {}
    for name in BUDGET:
        before,cost = (unsigned(carrier[k][name]) for k in ('available','spent'))
        if cost>before:
            raise Deficit(carrier['original'],name,required=cost,remaining=before,
                          deadline={k:carrier[k] for k in ('deadlineMs','deadlineDaa') if k in carrier})
        resources[name] = before-cost
    return resources


def _route(rows,rule,tip):
    """Every record is a selected point. Effects reference one real carrier.

    The native reader must verify original bytes, signatures, payment,
    reservation and the parent under normal candidate and fork choice
    rules. This local pass cannot replace that verification.
    """
    require(type(rows) is list and rows and rows[0]['block']==rule['genesis'] and rows[-1]['block']==tip,
            'missing Genesis or selected tip')
    seen = set()
    slots = -1
    effects = {}
    charged = control_history.Consumption()
    positions = []
    for i,row in enumerate(rows):
        require(unsigned(row['edge'])==i and hash64(row['block']) not in seen and hash64(row['stateRoot']),
                'duplicate or skipped selected edge')
        seen.add(row['block'])
        for key in ('daa','blue','work','clockMs'):
            unsigned(row[key],512 if key=='work' else 64)
        if not i:
            continue
        parent = rows[i-1]
        require(row['parent']==parent['block'] and row['parentStateRoot']==parent['stateRoot']
                and hash64(row['palwCommitment']) and all(row[k]>=parent[k] for k in ('daa','blue','work','clockMs')),
                'unselected sibling, missing parent state or clock rollback')
        if i==len(rows)-1:
            require(not row.get('effects'), 'selected acceptance lacks a committing child')
            break
        dedicated = row['lane']=='control'
        require(dedicated or row['lane']=='ordinary','unknown or non-position carrier')
        carrier = row['carrier']
        if dedicated or row['effects']:
            original = hash64(carrier['original'])
            # The native reservation covers a term or Lease, while ordinary
            # one-shot payments still require their own reservation.
            charged.add(carrier,('control',hash64(carrier['term'])) if dedicated else ('ordinary',original))
            packet = carrier['transactions']
            remaining = _stock(carrier)
            if dedicated:
                purpose = carrier['purpose']
                require((purpose in CONTROL or (rule['version'] in control_history.PAID_VERSIONS and purpose in control_history.PAID+('operator',)))
                        and carrier['spent']['feeSompi']>0 and carrier['spent']['signatures']>=4
                        and len(packet)==control_history.members(purpose)
                        and row['palwCommitment']==parent['stateRoot']
                        and unsigned(rows[i+1]['daa'])<unsigned(carrier['deadlineDaa'])
                        and carrier['childAcceptance']==[dict(transactionId=tx,index=k+1)
                            for k,tx in enumerate(carrier['transactions'])],
                        'empty or ineligible control carrier')
                control_history.check_charge(purpose,len(packet),carrier['spent'])
                slots = _slot(rule,carrier,parent,row,slots)
                require((carrier['round'] is None if purpose in ('registration','start','lease','operator')
                         else hash64(carrier['round'])), 'wrong control round scope')
            if dedicated and carrier['purpose'] in control_history.PAID+('operator',):
                require(sum(e['stage']==carrier['purpose'] for e in row['effects'])==1,
                        'paid carriage without its unique native effect')
            positions.append(dict(edge=i,parent=parent['block'],block=row['block'],child=rows[i+1]['block'],
                    stateRoot=row['stateRoot'],original=original,lane=row['lane'],slot=slots if dedicated else None,
                    blue=row['blue'],daa=row['daa'],work=row['work'],clockMs=row['clockMs'],
                    remaining=remaining,feeSompi=carrier['spent']['feeSompi'],measurement=carrier.get('measurement')))
        for effect in row['effects']:
            stage = effect['stage']
            n = effect.get('sequence')
            if n is not None:
                unsigned(n)
            key = (stage,n,effect.get('seat'))
            require(key not in effects and hash64(effect['id'])
                    and (not dedicated or stage in DERIVED or stage==carrier['purpose']),
                    'duplicate effect or ordinary acceptance on control-only carriage')
            effects[key] = (row,effect['id'])
    return effects,positions


def _check_pair(rows,events,plan,candidate,head,history,finals,observed,*,version):
    per_edge = version in EDGE_VERSIONS
    """Join the existing full Minimal replay observations to the checked trace."""
    def locate(stage,sequence=None,seat=None,*,block=None,identity=None):
        item = events.get((stage,sequence,seat))
        if item is None:
            raise Deficit(stage,f'missing selected original for sequence {sequence} seat {seat}',
                          deadline={'serviceUntilDaa':first['serviceUntilDaa']})
        row,key = item
        require((block is None or row['block']==block) and (identity is None or key==identity),
                f'wrong native original or selected block for {stage}')
        return row

    def reaches(previous,current,minimum,stage):
        for axis,value in minimum.items():
            if axis=='realMs':
                for times in observed.values():
                    gap = times[current['edge']]-times[previous['edge']]
                    if gap<unsigned(value)*1_000_000:
                        raise Deficit(stage,'not enough measured elapsed time',required=value,remaining=gap//1_000_000)
                continue
            actual = current[axis]-previous[axis]
            if actual<unsigned(value,512 if axis=='work' else 64):
                raise Deficit(stage,axis,required=value,remaining=actual)

    first = candidate['terms'][0]
    service = locate('start',block=head['parent'],identity=head['startTransaction'])
    require(service['daa']<candidate['startUntilDaa'] and head['child']==rows[service['edge']+1]['block'],
            'late start or missing committing child')
    for i,original in enumerate(head['registrations']):
        reg = locate('registration',seat=i,identity=original)
        require(candidate['openDaa']<=reg['daa'] and reg['edge']<service['edge'],'out-of-window registration')
        reaches(reg,rows[service['edge']-1],candidate['stableRegistration'],'registration')
        if per_edge:
            from paid_direct_genesis import AUTH_DEPTH
            reaches(reg,rows[service['edge']-1],dict(edge=AUTH_DEPTH['selectedEdges'],
                    blue=AUTH_DEPTH['blue'],daa=AUTH_DEPTH['daa']),'registration')
    selected = history['selected']
    cycles = {int(c['sequence']):c for c in selected['cycles']}
    lease = locate('lease',block=selected['cycles'][0]['lease']['acceptedBlock'],identity=finals[0]['lease'])
    require(lease['edge']>service['edge'],'lease before selected start')
    if per_edge:
        require(rows[service['edge']+1]['daa'] < candidate['startUntilDaa']
                and lease['edge'] > service['edge']+1, 'lease before accepting start child')
        require(rows[lease['edge']+1]['daa'] < first['serviceUntilDaa']
                and all(row['edge'] > lease['edge']+1 for (stage,_,_), (row,_) in events.items()
                        if stage in CONTROL and stage not in ('registration','start','lease')),
                'cycle before accepting lease child')
        require(locate('job',finals[1]['sequence'])['edge'] > locate('final',finals[0]['sequence'])['edge']+1,
                'second Job before observed first Final')
    enrollment = [locate('operator',seat=i)['edge'] for i in (5,6,7)]
    lower = service['edge']
    if version in control_history.PAID_VERSIONS:
        lower = max(locate('registration',seat=i)['edge'] for i in range(4))
        require(all(rows[e]['lane'] != 'control' or e < service['edge'] for e in enrollment),
                'initial authority used after Start')
    require(len(set(enrollment))==3 and min(enrollment)>lower
            and max(enrollment)+1<locate('job',finals[0]['sequence'])['edge'],
            'three selected Panel enrollments and committing child required')
    for result,contract in zip(finals,plan['pairContracts'],strict=True):
        n = result['sequence']
        cycle = cycles[n]
        start = unsigned(plan['originMs']+PERIOD*n)
        require(str(start)==cycle['cycleStartMs'],'different SCHEDULE origin')
        claim = selected['claims'][result['claim']]
        points = {stage:locate(stage,n) for stage in STAGES}
        sequence = [lease['edge']]+[p['edge'] for p in points.values()]
        require(sequence==sorted(set(sequence)), 'insufficient distinct authenticated positions')
        for name,anchor,ident in (
            ('jointReady',cycle['ready']['accepted']['block'],cycle['ready']['id']),
            ('job',result['jobBlock'],result['job']),
            ('execFreeze',cycle['exec']['accepted']['block'],result['execFreeze']),
            ('execCertificate',result['execRelease'],None),('claim',claim['original']['block'],result['claim']),
            ('panelFreeze',None,result['panelFreeze']),('panelCertificate',result['panelRelease'],None),
            ('g14',claim['dualApproval']['accepted']['block'],claim['dualApproval']['id']),
            ('final',result['finalBlock'],claim['nativeFinal']['id'])):
            locate(name,n,block=anchor,identity=ident)
        for name,(lo,hi) in WINDOWS.items():
            stages = {'freeze':('queueFreeze','execFreeze'),'exec':('execShares','execCertificate'),
                      'panel':('panelShares','panelCertificate')}[name]
            require(all(start+lo<=points[stage]['clockMs']<=start+hi for stage in stages),
                    f'{name} missed its original publication window')
        require(str(points['job']['clockMs'])==cycle['offers'][0]['acceptedClockMs']
                and str(points['jointReady']['clockMs'])==cycle['ready']['accepted']['clockMs']
                and points['job']['clockMs']<start-30_000 and start+210_000<=points['claim']['clockMs']<=start+240_000
                and points['panelFreeze']['clockMs']<start+270_000
                and points['final']['daa']<min(first['serviceUntilDaa'],contract['deadlineDaa'])
                and points['final']['clockMs']<contract['deadlineMs'],'original Job, service or Final deadline missed')
        if version == RESERVED_VERSION:
            child = points['final']['edge']+1
            require(child < len(rows) and start+480_000 <= points['final']['clockMs']
                    <= rows[child]['clockMs'] <= start+510_000
                    and rows[child]['clockMs'] < contract['deadlineMs']
                    and rows[child]['daa'] < min(first['serviceUntilDaa'],contract['deadlineDaa']),
                    'W13 missing timely Final or accepting child')
        if per_edge:
            paid = claim['originalPayment']
            debit = locate('claim',n)['edge']+1
            accepted = paid['accepted']['block']
            if rows[debit]['block'] != accepted:
                # The actual debit can be later. It cannot be inferred from
                # a source, a template preview or an uncharged child.
                debit = next((i for i in range(debit,len(rows)) if rows[i]['block']==accepted),None)
            require(debit is not None and rows[debit]['clockMs']==int(paid['acceptedClockMs'])
                    and start+210_000<=rows[debit]['clockMs']<=start+240_000
                    and debit<points['panelCertificate']['edge'], 'missing original fee acceptance within the signed window')
        for old,new,key in (('execFreeze','execStable','stable'),('panelFreeze','panelStable','stable'),
                             ('execCertificate','claim','inference'),('panelCertificate','g14','replay'),
                             ('g14','final','finality')):
            reaches(points[old],points[new],contract[key],new)



CONTROL_VIEW = control_history.VIEW
RECEIPT_FIELDS = ('term','original','validationReceipt','authority','fees','reservation','round','transactions',
                  'slot','seat','stampMs','operator','activeMask','firstSlot','endSlot','deadlineMs',
                  'deadlineDaa','timeVotes','purpose')


def control_receipt(peer,pin,tip,rule,row,child):
    # Independent of the timing journal. This call rebuilds the original
    # from GC2, its parent UTXOs and the accepting child's ordered fold.
    require(pin['genesis']==rule['genesis'], 'different control receipt Genesis')
    state = control_history.read_receipt(peer,pin,tip,child['block'])
    expected = dict(rulesId=rule['rulesId'],carrier=row['block'],parent=row['parent'],parentStateRoot=row['parentStateRoot'],
                    daa=row['daa'],blue=row['blue'],accepting=child['block'],acceptingDaa=child['daa'],
                    acceptingBlue=child['blue'],acceptingClockMs=child['clockMs'])
    expected.update({k:row['carrier'][k] for k in RECEIPT_FIELDS})
    require(all(type(state[k]) is type(v) and state[k]==v for k,v in expected.items())
            and all(unsigned(state['spent'][k])==unsigned(row['carrier']['spent'][k]) for k in BUDGET if k!='stock')
            and unsigned(state['acceptingClockMs'])<unsigned(state['deadlineMs']),
            'selected receipt differs from carrier or original deadline')
    return state


def measure(native,plan,index,*,history,start,resident,peers,read_native,guard):
    """Diagnostic replay against eight pinned readers, never launch input.

    read_native(peer, tip, rules_id) must read authenticated originals from
    ordinary candidate validation and their locally recorded monotonic
    observation times. No reader is installed by a plan or by this helper.
    A reader digest, a timing projection and a replay result cannot lift
    require_supply. Checkpoint, import and block headers are independently
    re-read via the ordinary RPC.
    """
    from devnet_genesis_service import native_series,bound_observers,native_digest
    from palw_fleet_pin import identity,selected
    rule = rules(native)
    candidate = plan['candidates'][unsigned(index)]
    report = diagnostic(native,plan,candidate)
    stage = 'registered native reader'
    try:
        require(callable(read_native) and callable(guard) and len(peers)==8,'missing native reader or peer')
        guard()
        pins = [identity(p) for p in peers]
        labels = [p['peer'] for p in pins]
        scope = history['scope']
        heads = bound_observers(start,labels,plan['peers'],live=True)
        head = heads[labels[0]]
        require(scope['genesis']==rule['genesis']==plan['genesis']
                and scope['model']==plan['firstModel'] and scope['decision']==plan['models'][scope['model']]['decision']
                and scope['params']==native['consensusParamsId'] and scope['schedule']==native['consensusScheduleId']
                and plan['sourceCommit']==native['build']['sourceCommit']
                and head['assignment']==native['tb1DirectService']['assignment']
                and head['configuration']==plan['configuration']==native['tb1DirectService']['configuration']
                and rule['operators']==candidate['terms'][0]['seats'] and plan['launch']['clock']=={'mode':'wall'},
                'different candidate, assignment, profile or observer binding')
        stage = 'selected series'
        finals = native_series(history,start,resident,scope,labels,2)
        tip = history['selected']['tip']['block']
        observed = {}
        common = None
        for peer,pin in zip(peers,pins,strict=True):
            stage = 'native selection'
            guard()
            require(all(pin[k]==scope[k] for k in ('params','schedule','genesis'))
                    and pin['importEpoch']==history['observers'][pin['peer']]['importEpoch'],
                    'foreign observer or changed import')
            evidence = read_native(peer,tip,rule['rulesId'])
            require(all(evidence[k]==scope[k] for k in ('launchSha256','ledgerSha256','genesis'))
                    and evidence['rulesId']==rule['rulesId'] and evidence['tip']==tip and evidence['peer']==pin['peer']
                    and evidence['session']==plan['launch']['session'], 'different selected original scope')
            rows = evidence['selected']
            digest = native_digest(rows)
            require(common is None or digest==common,'divergent eight-node selected history')
            common = digest
            times = list(map(unsigned,evidence['monotonicNs']))
            require(len(times)==len(rows) and times==sorted(times) and times[-1]>times[0],
                    'missing or rolled back monotonic observation')
            observed[pin['peer']] = times
            for at,row in enumerate(rows[1:],1):
                guard()
                if at+1<len(rows) and row['lane']=='control':
                    control_receipt(peer,pin,tip,rule,row,rows[at+1])
                check = selected(peer,row['block'])
                require(all(row[k]==check[k] for k in ('block','parent','daa','blue','palwCommitment')),
                        'native selection differs from independent selected header')
            require(identity(peer)==pin and peer.call('getBlockDagInfo')['sink']==tip,
                    'selected tip or import changed during replay')
        stage = 'authenticated edges'
        events,positions = _route(rows,rule,tip)
        first_allowed = max(rule['activationDaa'],unsigned(native['isolatedGc2']['activationDaa']),
                            unsigned(native['minimalGc2Activation']['activationDaa']),
                            unsigned(native['tb1Generation']['rules']['activation_daa']))
        for position in positions:
            if position['lane']=='control':
                row = rows[position['edge']]
                require(row['carrier']['term']==head['assignment'] and row['daa']>=first_allowed and row['securityParent']==row['parent']
                        and row['gc2Profile']==hash64(native['isolatedGc2']['profileId']),
                        'control before activation or different GC2 SecurityParent')
        blocks = [r['block'] for r in rows]
        require(blocks[blocks.index(head['parent']):]==history['selected']['blocks'],
                'different selected start or Final ancestry')
        stage = 'first-term original'
        _check_pair(rows,events,plan,candidate,head,history,finals,observed,version=rule['version'])
        guard()
        report.update(positions=positions,observedNs=observed,selectedSha256=common,
                      measuredFeesSompi=unsigned(sum(p['feeSompi'] for p in positions)),
                      firstShortage=shortage('authorization','historical replay cannot authorize future supply'))
    except Deficit as error:
        report['firstShortage'] = error.details
    except (KeyError,ValueError,IndexError,TypeError) as error:
        report['firstShortage'] = shortage(stage,str(error))
    return report

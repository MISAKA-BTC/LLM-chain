"""Explicit, finite W10 continuation for a NEW ordered v2 Job template.

Before seal_paid, pass continuationSha256=prepare(root, resident, service)
in the new resident plan. The outer session digest pins that plan, the
materials and the actual service manifest. This file is a local restriction,
never a signature, a lease, a source of funds or evidence of a Final.

The first Holder's stopAfterPair=False uses the native ordered path. Each
other model keeps its own independent worker grant (no Final dependency).
This inventory does not create the other five templates or imply that all
six can use the same independent round.
"""
from bisect import bisect_left
from hashlib import sha256
import os
from struct import unpack_from

from protected_claim_observation import hash64, require, unsigned
from testnet12_mad2_payments import canonical, private_directory, retained
from . import direct_job, direct_original, direct_preflight as preflight, direct_resident as resident

FILE = 'direct-continuation.json'
MAX = (1 << 64)-1
COSTS = ('maximum_total_reward_sompi', 'maximum_total_original_fees_sompi',
         'maximum_total_review_fees_sompi')


def _digest(value):
    return sha256(canonical(value)).hexdigest()


def _inventory(plan, service):
    launch = service['launch']
    model = hash64(plan['model'])
    require('longRunLimits' in launch and plan['kind'] == 'tb1-direct-resident-v1'
            and model == service['firstModel'] and launch['session'], 'new paid long session required')
    # Recheck the same six decisions, shared cost ceilings, disjoint points
    # and reservations even before the launch topology has been sealed.
    preflight._fleet(service,preflight.Timeline(service))
    limits = launch['longRunLimits']
    roots = service['pin']['fleetRoots']
    require(type(roots) is dict and all(hash64(value) for value in roots.values()),
            'missing registered TIR roots for the paid fleet')
    models = {}
    for key, funding in service['models'].items():
        models[hash64(key)] = dict(mode='ordered-pair-then-follow' if key == model else 'independent',
                                   decision=funding['decision'], authority=funding['authority'],
                                   maximumJobs=limits['modelJobCounts'][key], limitSompi=funding['limitSompi'],
                                   inventorySha256=_digest(funding))
    index = unsigned(plan['candidateIndex'])
    terms = {k:v for k,v in plan.items() if k not in ('continuationSha256','materialsSha256','servicePlanSha256')}
    return dict(kind='tb1-direct-continuation-v1', session=launch['session'], genesis=hash64(service['genesis']),
                sourceCommit=service['sourceCommit'], profile=hash64(plan['profile']), model=model,
                candidateIndex=index, candidateSha256=_digest(service['candidates'][index]),
                termsSha256=_digest(terms), limits=limits, models=models, fleetRoots=roots,
                stopAfterPair=False, projectedModel=model, otherWorkerGrantsVerified=False,
                successorIntakeProven=False, qualification=False)


def _stock(plan,service,candidate,points,count):
    """Account for V2 enrollment and each Original's two supplier responses.

    The Holder's separate startup check binds the exact confirmed allocation,
    producer, Ready and remaining ROLE funds once the launch is assembled.
    """
    require(type(plan.get('operators')) is list and len(plan['operators'])==3
            and type(plan.get('originalProduction')) is dict, 'missing W10 operators or supplier authority')
    taken = {preflight._point(p) for m in service['models'].values() for p in m['inputs']}
    taken.update(preflight._point(s[k]) for s in candidate['registrations'] for k in ('bond','join','registration'))
    roles = unsigned(candidate['cumulativeCapSompi'])
    for i,row in enumerate(plan['operators'],5):
        fee = row['fee']
        point = preflight._point(fee)
        require(unsigned(row['seat'])==i and point not in taken
                and 0<unsigned(fee['capSompi'])<unsigned(fee['availableSompi']),
                'shared or insufficient operator registration input')
        taken.add(point)
        roles = unsigned(roles+fee['capSompi'])
    require(roles<=service['launch']['longRunLimits']['budgetSompi']['roles'],
            'operator registrations exceed the ROLE budget')
    production = plan['originalProduction']
    jobs = production['jobs']
    require(type(jobs) is list and len(jobs)==count<=512,'missing or excessive Original template ordinals')
    approved = {resident._point(p) for p in service['models'][plan['model']]['inputs']}
    used = set(points)
    totals = [0,0,0]
    for i,entry in enumerate(jobs):
        supplier = entry['supplier']
        responses = {resident._point(p) for p in supplier['responseInputs']}
        require(unsigned(entry['ordinal'])==i and len(supplier['responseInputs'])==len(responses)==2
                and responses<=approved and responses.isdisjoint(used),
                'missing or reused supplier response input')
        used.update(responses)
        costs = [unsigned(supplier['principal']),unsigned(supplier['maximumTotalFee']),
                 sum(map(unsigned,supplier['responseFees']))]
        require(len(supplier['responseFees'])==2 and min(supplier['responseFees'])>0 and min(costs)>0,
                'missing supplier response authority')
        totals = [unsigned(a+b) for a,b in zip(totals,costs)]
    caps = [unsigned(production[k]) for k in direct_original.CAPS]
    require(all(total<=cap for total,cap in zip(totals,caps)), 'supplier stock exceeds original caps')
    # Only the first two lots can be backed by the separately locked
    # two-Claim balance. direct_original._terms reopens the native policy.
    if 'twoClaimReserveSompi' in service['models'][plan['model']]:
        first = sum(unsigned(row['supplier']['principal']) for row in jobs[:2])
        require(first < unsigned(service['models'][plan['model']]['twoClaimReserveSompi'])
                and 0 < first < caps[0], 'missing separate continuation collateral')
        return sum(caps)-first
    return sum(caps)


def prepare(root, plan, service, *, native=None):
    """Retain public inputs only, before any signature or installed template."""
    private_directory(root)
    keys = root/'node-1'/'keys'
    private_directory(keys)
    require(not any(os.path.lexists(keys/name) for name in (
        resident.ORDER, resident.TEMPLATE, 'resident-job-template-authority', 'resident-job-template-v1.borsh',
        'direct-resident', 'direct-holder-ready-v1'))
        and not any(os.path.lexists(root/name) for name in ('direct-resident-origin.json','direct-resident-plan.json')),
        'cannot convert an existing pair or running session to a continuation')
    doc = _inventory(plan, service)
    digest = _digest(doc)
    require(plan.get('continuationSha256',digest) == digest, 'different continuation pin')
    candidate = service['candidates'][doc['candidateIndex']]
    validate(dict(plan,continuationSha256=digest),service,candidate,None)
    _screen(plan,service,candidate,native=native)
    retained(root/FILE,canonical(doc))
    return digest


def validate(plan, service, candidate, fixed):
    """Check terms before material construction and again before signing."""
    doc = _inventory(plan,service)
    require(_digest(doc) == plan['continuationSha256'] and doc['candidateSha256'] == _digest(candidate),
            'different session, model inventory or continuation authority')
    model, job, worker, lease = plan['model'],plan['job'],plan['worker'],plan['lease']
    funding = service['models'][model]
    count = len(job['original_fee_inputs'])
    # Even skipped ordinals require their own signed originals. The native
    # template could spend every slot, so never exceed the approved Job count.
    points = [resident._point(p) for name in ('original_fee_inputs','review_fee_inputs') for p in job[name]]
    caps = [unsigned(job[k]) for k in COSTS]
    require(3 <= count <= min(1120,doc['models'][model]['maximumJobs'])
            and unsigned(job['jobs_per_cycle']) == 1 and len(job['review_fee_inputs']) == count
            and len(set(points)) == 2*count and set(points) <= {resident._point(p) for p in funding['inputs']}
            and plan['fundingAuthority'] == funding['authority'] and plan['decision'] == funding['decision']
            and unsigned(job['w_job_max'],128) and min(caps) > 0
            and sum(caps)+_stock(plan,service,candidate,points,count) <= funding['limitSompi'],
            'unfunded, repeated or excessive continuation Jobs')
    duties = candidate['terms']
    last = unsigned(job['maximum_successor_generations'],16)
    ceiling = unsigned(lease['maximum_successor_generations'],16)
    require(len(duties) == 7 and last <= ceiling < len(duties)
            and ceiling < unsigned(lease['maximum_leases']) <= unsigned(worker['maximum_leases']) <= 256
            and all(unsigned(d['leaseVersion']) == 3 for d in duties[:ceiling+1])
            and 2 <= unsigned(lease['cycles_per_lease']) <= 1120
            and lease['end_sequence_exclusive'] == duties[ceiling]['endSequenceExclusive']
            and unsigned(worker['first_sequence']) <= unsigned(lease['first_sequence'])
            < unsigned(lease['end_sequence_exclusive']) <= unsigned(worker['end_sequence_exclusive']) < MAX
            and worker['end_sequence_exclusive']-worker['first_sequence'] <= 1120
            and unsigned(worker['maximum_actions']) >= count,
            'Job cannot use an unsigned worker, generation or lease range')
    require(unsigned(worker['not_before_daa']) <= unsigned(lease['not_before_daa'])
            <= unsigned(job['not_before_daa']) < unsigned(job['expires_daa'])
            <= unsigned(lease['expires_daa']) <= unsigned(worker['expires_daa']) < MAX
            and job['expires_daa'] <= unsigned(duties[last]['serviceUntilDaa'])
            and unsigned(lease['maximum_service_until_daa']) == duties[ceiling]['serviceUntilDaa']
            and unsigned(lease['maximum_evidence_until_daa']) == duties[ceiling]['evidenceUntilDaa']
            and all(unsigned(d['coverageUntilMs']) == lease['coverage_until_ms'] for d in duties[:ceiling+1]),
            'continuation exceeds original time or coverage authority')
    if fixed is not None:
        require(fixed['registrationVersion'] == 2 and duties[0]['serviceUntilDaa'] == fixed['serviceUntilDaa']
                and duties[0]['evidenceUntilDaa'] == fixed['evidenceUntilDaa'],
                'changed initial registration or duty')


def window(plan, candidate, first, end):
    """The signed worker may span terms. The initial lease still ends in G1."""
    job, lease = plan['job'], plan['lease']
    until = unsigned(unsigned(first)+len(job['original_fee_inputs']))
    last = unsigned(job['maximum_successor_generations'])
    require(unsigned(plan['worker']['first_sequence']) <= first and first+3 <= unsigned(end)
            == min(first+lease['cycles_per_lease'],lease['end_sequence_exclusive'])
            <= candidate['terms'][0]['endSequenceExclusive']
            and until <= min(candidate['terms'][last]['endSequenceExclusive'],plan['worker']['end_sequence_exclusive'])
            and (last > 0 or until <= end), 'no room for the pair and third intake in the initial lease')


def projected(plan, service, candidate, *, materials=None, timeline=None, policy=None):
    """A possible third intake, never an admission or a substitute for Final."""
    duty = service['candidates'][unsigned(plan['candidateIndex'])]
    timeline = timeline or preflight.Timeline(service)
    job, lease = plan['job'],plan['lease']
    initial_duty = duty['terms'][0]
    generation = candidate['generations'][0]
    initial = generation['firstSequence']
    require(candidate['projected'] is True and len(candidate.get('operatorRegistrations',()))==3
            and candidate['operatorsConfirmed']['edge']<=candidate.get('operatorConfirmationCut',timeline.begin)
            and ('operatorConfirmationCut' not in candidate or
                 timeline.begin < candidate['operatorConfirmationCut'] == initial_duty['startEdge'])
            and all(unsigned(row['fee']['matureDaa'])<=generation['lease']['daa'] for row in plan['operators']),
            'operator registration or fee maturity missing at commissioning')
    end = min(initial+lease['cycles_per_lease'],lease['end_sequence_exclusive'])
    window(plan,duty,initial,end)
    second = candidate['pair'][1]
    require(second['sequence'] < end, 'initial lease cannot contain the second Job')
    if materials is not None:
        # JobTemplateV2::draft retains the original review deadlines. The
        # initial ReviewRandomnessScopeV1 cannot outlive the signed service.
        # A successor starts at or after that cut and needs a fresh contract.
        opening,_,review = materials
        lower,upper,deadline = unpack_from('<QQQ',opening,3385)
        review_ms,review_daa = unpack_from('<QQ',review,262)
        require(policy is not None and direct_job._review_policy(policy)==review[2:66]
                and lower<=upper<deadline and 0<review_daa<=min(deadline,initial_duty['serviceUntilDaa'])
                and review_daa<initial_duty['evidenceUntilDaa'] and 0<review_ms<=initial_duty['coverageUntilMs'],
                'review exceeds the initial service or original contract')
        # Mirror native minimal_review/window.rs, including both sequential
        # responses, every replacement and startup after the late Original.
        duration = unsigned(unsigned(policy['randomness']['certificate_end_ms'])
                            +2*(1+unsigned(policy['max_replacements'],16))*unsigned(policy['response_timeout_ms'])
                            +unsigned(policy['supply']['startup_timeout_ms']))
    def available(cycle, edge):
        daa = timeline.rows[edge]['daa']
        if not job['not_before_daa'] <= daa < job['expires_daa']:
            return False
        if materials is None:
            return True
        ready = timeline.rows[cycle['stages']['jointReady']]
        # Even an immediate EXEC cannot save a trial whose first possible
        # Original already misses the DAA or clock cut. This lower bound
        # does not assert inference, selection or a third Final.
        claim = bisect_left(timeline.clocks,cycle['startMs']+210_000,lo=edge+1,hi=timeline.end)
        return (lower <= ready['daa'] <= upper and daa < review_daa and claim<timeline.end
                and timeline.clocks[claim]<=cycle['startMs']+240_000 and timeline.rows[claim]['daa']<review_daa
                and unsigned(cycle['startMs']+240_000+duration) < review_ms)
    for job_row in candidate['pair']:
        cycle = preflight._round(timeline,generation['lease']['edge'],job_row['sequence'],initial_duty)
        require(available(cycle,job_row['positions']['job']['edge']),'initial pair outside original continuation windows')
        if materials is not None:
            require(job_row['positions']['claim']['daa']<review_daa
                    and job_row['positions']['final']['daa']<deadline,
                    'projected pair exceeds original Claim or Job deadline')
    after = second.get('acceptingChildren',second['positions'])['final']['edge']+1
    if 'continuation' in candidate:
        third = candidate['continuation']
        cycle = preflight._round(timeline,generation['lease']['edge'],third['sequence'],initial_duty)
        edge = third['positions']['job']['edge']
        require(second['sequence'] < third['sequence'] < min(end,initial+len(job['original_fee_inputs']))
                and edge >= after and available(cycle,edge), 'ineligible third intake after selected pair')
        if materials is not None:
            require(third['acceptingChildren']['claim']['daa'] < review_daa
                    and third['acceptingChildren']['g14']['clockMs'] < review_ms
                    and third['acceptingChildren']['final']['daa'] < deadline,
                    'third acceptance outside original review or Job deadline')
        return third['sequence']
    until = min(end,initial+len(job['original_fee_inputs']))
    for sequence in generation['intakeSequences']:
        if not second['sequence'] < sequence < until:
            continue
        cycle = preflight._round(timeline,generation['lease']['edge'],sequence,initial_duty)
        edge = max(after,cycle['stages']['jointReady']+1)
        if (edge < min(duty['terms'][1]['startEdge'],timeline.end) and timeline.clocks[edge]<cycle['intakeCut']
                and timeline.rows[edge]['daa']<initial_duty['serviceUntilDaa'] and available(cycle,edge)
                and preflight.intake_sequence(timeline.clocks[edge],timeline.origin)==sequence):
            return sequence
    raise ValueError('no eligible third intake after the projected pair within the initial lease')


def _screen(plan,service,candidate,materials=None,policy=None,*,native=None):
    timeline = preflight.Timeline(service)
    report = {}
    per_edge = native is not None and native.get('tb1CarriageVersion') in preflight.EDGE_VERSIONS
    phases = None
    if per_edge:
        from .direct_carriage import profile_bounds
        phases = profile_bounds(native).get('controlPhases')
    preflight._candidate(timeline,service,candidate,preflight._fleet(service,timeline),report,
                         commissioned=True,per_edge=per_edge,phases=phases,
                         market_operation=per_edge and native.get('splitGenesis') is True)
    projected(plan,service,report,materials=materials,timeline=timeline,policy=policy)


def verify_inputs(network, plan, service, candidate, fixed):
    validate(plan,service,candidate,fixed)
    raw = resident._pin(network/FILE,plan['continuationSha256'])
    require(raw == canonical(_inventory(plan,service)), 'changed continuation inventory')
    job,fee,review = resident._materials(
        resident._pin(network/'direct-job-materials.borsh',plan['materialsSha256']),plan)
    count = len(plan['job']['original_fee_inputs'])
    prices = (job[3749:3757],fee[2660:2668],review[378:386])
    require(all(0 < count*int.from_bytes(price,'little') <= plan['job'][name]
                for name,price in zip(COSTS,prices,strict=True)),
            'continuation stock exceeds the signed reward or fee caps')
    native = resident._document(resident._read(network/'after.json'))
    profile = direct_job.active_profile(network,native,service,plan)
    require(job[:64].hex()==plan['decision']
            and job[256:320].hex()==job[3541:3605].hex()==service['pin']['fleetRoots'][plan['model']],
            'different TIR root or admission in the continuation template')
    direct_original._terms(native,plan,service,job,review)
    _screen(plan,service,candidate,(job,fee,review),profile['review'],native=native)

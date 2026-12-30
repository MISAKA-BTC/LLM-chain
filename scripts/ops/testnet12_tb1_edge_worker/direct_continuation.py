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
from hashlib import sha256
import os
from struct import unpack_from

from protected_claim_observation import hash64, require, unsigned
from testnet12_mad2_payments import canonical, private_directory, retained
from . import direct_preflight as preflight, direct_resident as resident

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
                termsSha256=_digest(terms), limits=limits, models=models, stopAfterPair=False)


def prepare(root, plan, service):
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
    validate(dict(plan,continuationSha256=digest),service,service['candidates'][doc['candidateIndex']],None)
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
            and unsigned(job['w_job_max'],128) and min(caps) > 0 and sum(caps) <= funding['limitSompi'],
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
    require(unsigned(plan['worker']['first_sequence']) <= first and first+2 <= unsigned(end)
            == min(first+lease['cycles_per_lease'],lease['end_sequence_exclusive'])
            <= candidate['terms'][0]['endSequenceExclusive']
            and until <= min(candidate['terms'][last]['endSequenceExclusive'],plan['worker']['end_sequence_exclusive'])
            and (last > 0 or until <= end), 'no room for the pair or finite continuation in the selected range')


def projected(plan, service, candidate, *, materials=None, timeline=None):
    """A possible third intake, never an admission or a substitute for Final."""
    duty = service['candidates'][unsigned(plan['candidateIndex'])]
    timeline = timeline or preflight.Timeline(service)
    job, lease = plan['job'],plan['lease']
    initial = candidate['generations'][0]['firstSequence']
    end = min(initial+lease['cycles_per_lease'],lease['end_sequence_exclusive'])
    window(plan,duty,initial,end)
    second = candidate['pair'][1]
    require(second['sequence'] < end, 'initial lease cannot contain the second Job')
    if materials is not None:
        # These are the native StaticJobV1 opening fields and the original
        # review cut. Ready DAA is independent of admission DAA. The native
        # worker still rechecks the full response window at each actual cut.
        opening,_,review = materials
        lower,upper,deadline = unpack_from('<QQQ',opening,3385)
        review_ms,review_daa = unpack_from('<QQ',review,262)
    def available(cycle, edge):
        daa = timeline.rows[edge]['daa']
        if not job['not_before_daa'] <= daa < job['expires_daa']:
            return False
        if materials is None:
            return True
        ready = timeline.rows[cycle['stages']['jointReady']]
        return (lower <= ready['daa'] <= upper and daa < min(review_daa,deadline)
                and unsigned(cycle['startMs']+240_000) < review_ms)
    for job_row in candidate['pair']:
        cycle = preflight._round(timeline,candidate['generations'][0]['lease']['edge'],
                                 job_row['sequence'],duty['terms'][0])
        require(available(cycle,job_row['positions']['job']['edge']),'initial pair outside original continuation windows')
    after = second['positions']['final']['edge']+1
    until = initial + len(job['original_fee_inputs'])
    for i, generation in enumerate(candidate['generations'][:job['maximum_successor_generations']+1]):
        first = generation['firstSequence']
        cutoff = min(first+lease['cycles_per_lease'],until)
        for sequence in generation['intakeSequences']:
            if not second['sequence'] < sequence < cutoff:
                continue
            cycle = preflight._round(timeline,generation['lease']['edge'],sequence,duty['terms'][i])
            edge = max(after,cycle['stages']['jointReady']+1)
            next_start = duty['terms'][i+1]['startEdge'] if i+1<len(duty['terms']) else timeline.end
            if (edge < min(next_start,timeline.end) and timeline.clocks[edge] < cycle['intakeCut']
                    and timeline.rows[edge]['daa'] < duty['terms'][i]['serviceUntilDaa'] and available(cycle,edge)
                    and preflight.intake_sequence(timeline.clocks[edge],timeline.origin) == sequence):
                return sequence
    raise ValueError('no eligible third intake after the projected pair within the signed range')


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
    timeline = preflight.Timeline(service)
    report = {}
    preflight._candidate(timeline,service,candidate,preflight._fleet(service,timeline),report)
    projected(plan,service,report,materials=(job,fee,review),timeline=timeline)

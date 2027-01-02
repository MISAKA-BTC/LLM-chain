"""Offline joins for stopped_miners and a measure_fleet_cadence plan.

Supply a list of native review-continuous-awards reports at one checkpoint,
or diagnostic --capture-cycle --outcomes reports (including --profile-wide).
The latter describe minimal resident offers, not the ordinary TB1 grant.
Capture provenance, registration coverage and selection outside the supplied
records remain unverified. No report from this module qualifies a run.
"""
from collections import defaultdict

from paid_model_admission_fleet import BASE, expected_ids
from testnet12_dag_miner import join_slots
from testnet12_dag_parallel import container_attempt_label, digest, label, number, require, rows
from testnet12_exec_carriers import network_domain


def _inventory(plan, miner):
    paid = set(expected_ids(plan['registered'], initial=plan.get('genesisModels'))) - {BASE}
    require(miner['diagnosticOnly'] is True and miner['qualification'] is False
            and all(plan[k] == miner[k] for k in ('sourceCommit', 'workerSha256', 'clockMode', 'genesis'))
            and plan['network'] == network_domain('devnet-1', plan['genesis']).hex(),
            'wrong miner run or Devnet domain')
    digest(plan['sourceCommit'], 40)
    digest(plan['workerSha256'], 64)
    require(len(plan['reviews']) == len(paid) and {r['model'] for r in plan['reviews']} == paid,
            'expected all paid model reviews')
    expected, positions = {}, set()
    for r in plan['reviews']:
        require(r['jobs'] and r['clock'] == 'CLOCK_MONOTONIC'
                and all(r[k] == plan[k] for k in ('genesis', 'network', 'bootId')), 'wrong review scope')
        for job in r['jobs']:
            key = digest(job['reservation'])
            pos = digest(job['execClose']), number(job['slot'])
            require(key not in expected and pos not in positions, 'duplicate reservation or EXEC slot')
            positions.add(pos)
            expected[key] = dict(node=label(r['nodeId']), bootId=label(r['bootId']), network=r['network'],
                                 model=r['model'], inventory=digest(r['inventory']), owner=digest(r['owner']),
                                 producer=digest(r['miner']), registration=digest(job['registration']),
                                 descriptor=digest(job['descriptor']), executionAnchor=pos[0], slot=pos[1])
    observed, attempts = defaultdict(list), set()
    records = miner['attempts']
    require(number(miner['observedStarts']) == len(records), 'incomplete miner recording')
    for a in records:
        key, identifier = a['reservation'], label(a['attemptId'])
        require(key in expected and identifier not in attempts and a['workerPath'] == 'paid_hex64'
                and number(a['slot']) == expected[key]['slot']
                and all(a[k] == v for k, v in expected[key].items()), 'foreign or repeated miner attempt')
        attempts.add(identifier)
        digest(a['attemptLabel'], 64)
        require(a['stage'] in ('started', 'failed', 'finished', 'miss', 'qualified'), 'unknown miner phase')
        if a['stage'] == 'qualified':
            digest(a['claim'])
        else:
            require(a.get('claim') is None, 'Claim without qualified Ticket')
        observed[key].append(a)
    require(observed.keys() == expected.keys(), 'missing planned miner attempt')
    return expected, observed


def _awards(report, genesis):
    e = report['evidence']
    peers = report['peers']
    shared = report['outcome'] == 'four_node_shared_exec_awards'
    require((shared or report['outcome'] == 'four_node_award_overlap') and e['genesis'] == genesis
            and len(peers) == len({label(p['node']) for p in peers}) == len({p['rpc'] for p in peers}) == 4,
            'invalid four-node review')
    scope = (tuple(sorted((p['node'], p['rpc']) for p in peers)), digest(report['finalObservedSink']),
             digest(e['tip']), digest(e['tipParent']), digest(e['tipRoot']))
    a, b = e['first'], e['second']
    require(shared == (a['execClose'] == b['execClose'])
            and (a['registrationBlue'] == b['registrationBlue'] if shared else a['registrationBlue'] < b['registrationBlue']),
            'wrong EXEC pair order')
    for row in (a, b):
        number(row['registrationBlue'])
        for k in ('award', 'work', 'original', 'finalMarker', 'registrationTx', 'execCertificate'):
            digest(row[k])
        if 'canonicalAttempt' in row:
            attempt = container_attempt_label(row['canonicalAttempt']).hex()
            require(attempt == row['containerAttempt'] and 'attempt' not in row, 'wrong GC2 attempt')
        else:
            require('containerAttempt' not in row, 'ambiguous legacy attempt')
            attempt = digest(row['attempt'], 64)
        yield scope, row, attempt


def fleet_reviews(summary, miner, *, initial=None):
    """Validate the supervisor envelope. Distinct selected tips stay distinct."""
    require(summary['outcome'] == 'four_node_model_award_pairs' and summary['qualification'] is False
            and not summary.get('workerFailures'), 'incomplete or failed fleet awards')
    pairs = summary['reviews']
    require(isinstance(pairs, dict) and BASE not in pairs, 'need every paid pair')
    expected_ids([BASE,*pairs], initial=initial)
    cohort, tips, claims, slots = None, {}, set(), set()
    for model, pair in pairs.items():
        digest(model)
        require(pair['timingSourceCommit'] == miner['sourceCommit'] and pair['clockMode'] == miner['clockMode']
                and pair['outcome'] == 'four_node_award_overlap', 'wrong fleet timing scope')
        for point, row, _ in _awards(pair, miner['genesis']):
            peers, _, tip, parent, root = point
            key = (peers, digest(pair['workerStartBlock']))
            require(cohort in (None, key) and tips.setdefault(tip, (parent, root)) == (parent, root),
                    'different observers, start block or conflicting reviewed tip')
            cohort = key
            slot = digest(row['execClose']), number(row['slot'])
            require(row['model'] == model and digest(row['claim']) not in claims and slot not in slots,
                    'different model or repeated awarded Claim or slot')
            claims.add(row['claim'])
            slots.add(slot)
    return pairs


def _minimal(report, plan, observed):
    require(report['diagnosticOnly'] is True and report['qualification'] is False
            and report['genesis'] == plan['genesis'] and digest(report['params'], 64) == plan['consensusParamsId']
            and 4 <= len({label(p) for p in report['peers']}) == len(report['peers']) <= 8,
            'wrong minimal capture scope')
    scope = (tuple(sorted(report['peers'])), *(digest(report[k]) for k in
             ('tip', 'stateRoot', 'profile', 'fastProfile', 'effectiveOrderRoot', 'certifiedIndexRoot')))
    cycles = report.get('cycles', [report])
    require(cycles and sum(len(c['slots']) for c in cycles) == number(report['offers'], 1),
            'incomplete cycle capture')
    for c in cycles:
        anchor = digest(c['executionAnchor'])
        slots, outcomes = rows(c['slots'], 64), rows(c['outcomes']['slots'], 64)
        require(c['frozen'] is True and c['fastProfile'] == report['fastProfile']
                and number(c['sequence']) == number(report['sequence'])
                and number(c['offers'], 1) == len(slots) == len(outcomes), 'incomplete EXEC outcomes')
        for i, (s, o) in enumerate(zip(slots, outcomes)):
            require(number(s['slot']) == number(o['slot']) == i and s['claim'] == o['claim']
                    and s['reservation'] in observed, 'foreign or misaligned minimal slot')
            records = observed[s['reservation']]
            links = join_slots(records, c)
            require(len(links) == len(records), 'minimal anchor differs')
            if s['claim'] is not None:
                require(o['admissionPending'] is False and any(link['sameClaim'] for link in links)
                        and digest(o['registration']) == records[0]['registration'], 'unconfirmed minimal registration')
            yield scope, dict(s, model=s['modelClass'], execClose=anchor), o.get('attemptLabel')


def check_fleet_slots(plan, miner, captures):
    """Compare only observed projections. Reject contradictions and list uncovered reservations."""
    expected, observed = _inventory(plan, miner)
    if len(captures) == 1 and 'reviews' in captures[0]:
        pairs = fleet_reviews(captures[0], miner, initial=plan.get('genesisModels'))
        require(set(pairs) == {r['model'] for r in plan['reviews']}, 'unexpected reviewed model')
        # These observations may span many tips. Keep the single-checkpoint
        # invariant of the flat capture format, including its duplicate checks.
        per_model = {}
        for model, pair in pairs.items():
            part = check_fleet_slots(plan, miner, [pair])
            require(all(v['selectedIdentityChecked'] for v in part['reviewed'].values()),
                    'fleet awards need selected slot identities')
            per_model[model] = dict(tip=pair['evidence']['tip'], root=pair['evidence']['tipRoot'],
                                    finalObservedSink=pair['finalObservedSink'], reviewed=part['reviewed'])
        return dict(scope='PER_MODEL_AWARD_PAIRS', diagnosticOnly=True, qualification=False,
                    publicQualification=False, complete=False, recoveryOnly=BASE, byModel=per_model,
                    commonCheckpointVerified=False, settlement='NOT_CHECKED')
    scope = kind = None
    links, claims, closes = {}, set(), {}
    for report in captures:
        mode = 'TB1_AWARD_PAIRS' if 'outcome' in report else 'MINIMAL_RESIDENT'
        require(kind in (None, mode), 'mixed EXEC contracts')
        kind = mode
        tb1 = mode == 'TB1_AWARD_PAIRS'
        entries = _awards(report, plan['genesis']) if tb1 else _minimal(report, plan, observed)
        for point, row, attempt in entries:
            require(scope is None or scope == point, 'mixed selected checkpoints')
            scope = point
            key, claim = digest(row['reservation']), row['claim']
            require(key in expected and key not in links, 'unknown or repeated selected reservation')
            job = expected[key]
            require((row['model'], row['execClose'], number(row['slot'])) ==
                    (job['model'], job['executionAnchor'], job['slot']), 'different model or EXEC slot')
            extended = False
            if tb1:
                fields = dict(registrationKey='registration', owner='owner', producer='producer',
                              inventory='inventory', descriptor='descriptor')
                if 'identityScope' in row or any(k in row for k in fields):
                    require(row.get('identityScope') == 'selected_awarded_slot_only' and
                            all(row.get(k) == job[v] for k, v in fields.items()),
                            'different or incomplete awarded EXEC identity')
                    extended = True
                close = (row['registrationBlue'], row['registrationTx'], row['execCertificate'])
                require(closes.setdefault(row['execClose'], close) == close, 'different EXEC certificate')
            if claim is not None:
                require(digest(claim) not in claims, 'repeated selected Claim')
                claims.add(claim)
                require(any(a['stage'] == 'qualified' and a['claim'] == claim
                            and (attempt is None or a['attemptLabel'] == attempt) for a in observed[key]),
                        'selected Claim differs from miner Ticket')
            links[key] = dict(model=job['model'], execClose=row['execClose'], slot=row['slot'], claim=claim,
                              attemptLabelChecked=claim is not None and attempt is not None,
                              registrationKeyChecked=extended or (not tb1 and claim is not None),
                              selectedIdentityChecked=extended)
    # registrationTx is a transaction hash, miner is a bond outpoint. Neither
    # identifies the registration key or the producer actor in paid_hex64.
    return dict(diagnosticOnly=True, qualification=False, publicQualification=False, complete=False,
                scope=kind or 'UNOBSERVED', recoveryOnly=BASE, reviewed=links,
                uncoveredReservations=sorted(expected.keys() - links.keys()),
                localOnlyFields=([] if links and all(v['selectedIdentityChecked'] for v in links.values())
                                 else ['owner', 'producer', 'inventory', 'descriptor']),
                canonicalAttemptChecked=False, selectedSlotInventory='NOT_ESTABLISHED', ordinaryTb1Awards=len(claims) if kind == 'TB1_AWARD_PAIRS' else 0)

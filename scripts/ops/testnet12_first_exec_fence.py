"""RFC-0012 §3.5, RC3 -> v4 for new openings only.

This route cannot assert lifetime non-use for an existing market. Preserve
every existing allocation and sign no transfer. Recollect immediately before
the cut. A saved snapshot is suitable for native rehearsal only.
"""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256

from testnet12_first_lead import _read_fleet, check_allocation, rc3_allocation_view
from testnet12_first_lead_bootstrap import _census_digest
from testnet12_first_lead_history import RC3, FIRST_FROM, SPAN
from testnet12_mad2_first_preflight import document
from testnet12_mad2_handoff import same
from testnet12_mad2_models import REFERENCE
from testnet12_mad2_payments import canonical
from testnet12_paid_producer import _pin
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_rc3 import PROFILE


def roster():
    return sorted(row['classId'] for row in document(REFERENCE.read_bytes())['classes'])


def prospective(peers, snapshot, profile):
    require(sha256(profile).hexdigest() == PROFILE and len(peers) == 4
            and len({p['peer'] for p in peers}) == 4
            and all(p['peer'] and uint(p['importEpoch']) and all(p[k] == v for k, v in RC3.items()) for p in peers),
            'not four independent RC3 peers')
    prev = document(profile)
    cp, models, budget = snapshot['point'], snapshot['models'], snapshot['budget']
    daa, block = cp['daa'], cp['block']
    require(uint(daa) and daa >= FIRST_FROM and daa + 100 + 2*SPAN < 2**64
            and uint(cp['nowDaa']) and daa <= cp['nowDaa'] < daa + 100 and uint(cp['blue'])
            and digest64(block) and int(block, 16) and budget['tipBlock'] == block
            and budget['allocationRollPending'] is False
            and budget.get('firstLeadPool') is budget.get('firstExecPool') is None
            and 'palw_first_lead_t12' not in prev and sorted(models) == roster(),
            'wrong selected point, allocation or prior profile')
    view = rc3_allocation_view(RC3, cp, budget)
    for model, status in models.items():
        check_allocation(cp, status, view, class_id=model)
    opened = snapshot['opening']
    expected = {k for k, v in models.items() if v['marketExists'] and v['effectiveAdmissionYes'] is True}
    require(0 < len(opened) == len(expected) <= 7 and {r['model'] for r in opened} == expected,
            'incomplete opening census')
    blocks = {}
    for row in opened:
        blue, key = row['blue'], row['block']
        require(uint(blue) and 0 < blue <= cp['blue'] and digest64(key) and int(key,16)
                and uint(row['daa']) and 32101 <= row['daa'] <= daa and same(row['generation'], 1)
                and blocks.setdefault(blue, key) == key
                and models[row['model']]['marketMigrationPending'] is False, 'ambiguous opening')
    require(len(set(blocks.values())) == len(blocks), 'repeated opening block')
    order = sorted(blocks)
    cohort = sorted((order.index(r['blue']), r['model']) for r in opened)
    # An unverified old opening can never acquire a second first entitlement.
    history = dict(through_daa=daa, selected_block=block, unused_mask=0,
                   census=_census_digest(block, daa, cohort, 0))
    fence = dict(prior_params=RC3['params'], prior_schedule=RC3['schedule'], genesis=RC3['genesis'],
                 activation_daa=daa+100, openings=[[b,blocks[b]] for b in order]+[None]*(7-len(order)),
                 exec_history=history)
    return canonical(dict(prev, palw_first_lead_t12=fence))


def prepare(clients, expected, profile):
    """Same selected parents, imported state and daemon identities on both sides of the read."""
    reads = _read_fleet(clients, expected, roster(), RC3)
    snapshot = reads[0][1]
    require(all(same(s, snapshot) for _, s in reads), 'different selected snapshots')
    result = prospective([p for p, _ in reads], snapshot, profile)

    def confirm(client, who):
        identity, point, parents = _pin(client, RC3)
        require(same(identity, who) and same(point, snapshot['point'])
                and same(sorted(parents), snapshot['parents']), 'fleet moved during first EXEC census')

    with ThreadPoolExecutor(max_workers=4) as pool:
        list(pool.map(confirm, clients, expected))
    return result, reads


def review(reads, profile, candidate):
    """Identify all exclusions on a fresh opening-only candidate. Never grant an old model."""
    require(len(reads) == 4 and all(same(s, reads[0][1]) for _, s in reads),
            'candidate review requires four identical snapshots')
    current = reads[0][1]
    require(prospective([p for p, _ in reads], current, profile) == candidate,
            'different activation, prior profile, census or old-market grant')
    rule = document(candidate)['palw_first_lead_t12']
    checkpoint = rule['exec_history']
    opened = sorted(current['opening'], key=lambda x: (x['blue'], x['model']))
    return dict(scope='futureOpeningsOnly', selectedBlock=checkpoint['selected_block'],
                selectedDaa=checkpoint['through_daa'], activationDaa=rule['activation_daa'],
                profileSha256=sha256(candidate).hexdigest(),
                excludedFromInitialGrant=[dict(model=r['model'], decisionBlock=r['block'],
                                               decisionDaa=r['daa']) for r in opened],
                lifetimeNonUseConfirmed=False, migrationAuthorized=False,
                deploymentAuthorized=False, signingAuthorized=False)

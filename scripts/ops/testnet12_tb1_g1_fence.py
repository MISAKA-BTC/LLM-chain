"""Offline RFC-0006 §9.2 T12-G1-316-v1 overlay delta. No profile or signing export.

Only a rehearsal on a saved service capture. The observation does not certify
that the peers are live, that deployment is ready, or that the old and new
native binaries agree. Never give the diagnostic report to OverrideParams.
"""
import argparse
from hashlib import sha256, sha3_512
import json
from pathlib import Path
from struct import pack
from uuid import UUID

import testnet12_tb1_g1_adoption as g1
from testnet12_first_exec_preflight import service_observation
from testnet12_mad2_first_preflight import document, validate_overlay
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import canonical
from testnet12_public_fence_preflight import SELECTED_CANDIDATE_LEAD_DAA, digest64, require, uint
from testnet12_tb1_rc3 import PROFILE, RELEASE

# linux-identity-399.json in docs/evidence/palw/testnet12-fence-30835-rc1
# is the ordinary predecessor. RC3 adds only the first MAD2 cut (32101).
# These historical pins cannot replace the target binary's own schedule review.
RC3_FENCES = (750, 1000, 1300, 1700, 2000, 3600, 5300, 5395, 5490, 5585,
              15500, 18400, 18640, 22649, 22760, 22850, 24618, 32101)
KEY = 'palw_tb1_generation'
MAX = (1 << 64) - 1


def _point(snapshot, prior):
    require(set(snapshot) == {'obs', 'obs2', 'states'}
            and all(type(a) is list and len(a) == 4 for a in snapshot.values())
            and same(snapshot['obs'], snapshot['obs2']), 'incomplete or moving four-peer capture')
    observations, states = snapshot['obs'], snapshot['states']
    peers = set()
    for (who, cp, parents), (peer, state) in zip(observations, states, strict=True):
        require(same(who, peer) and set(who) == set(prior) | {'peer', 'importEpoch'}
                and uint(who['importEpoch']) and all(who[k] == v for k, v in prior.items()),
                'different peer, epoch, network or predecessor')
        name = who['peer']
        require(isinstance(name, str) and str(UUID(name)) == name and UUID(name).int
                and name not in peers, 'missing or duplicate RC3 peer')
        peers.add(name)
        require(same([cp, parents], observations[0][1:]) and same(state, states[0][1])
                and same(cp, state['point']) and same(parents, state['parents']),
                'inconsistent selected state or parent set')

    cp, parents = observations[0][1:]
    state = states[0][1]
    require(set(cp) == {'block', 'parent', 'blue', 'daa', 'virtualDaa', 'nowDaa',
                        'palwCommitment', 'utxoCommitment'}
            and all(digest64(cp[k]) for k in ('block', 'parent', 'palwCommitment', 'utxoCommitment'))
            and cp['parent'] != cp['block'] and type(parents) is list
            and all(map(digest64, parents)) and sorted(set(parents)) == parents
            and cp['block'] in parents, 'invalid selected header or parent set')
    daa = cp['daa']
    require(all(uint(cp[k]) for k in ('blue', 'daa', 'virtualDaa', 'nowDaa'))
            and RC3_FENCES[-1] <= daa <= cp['virtualDaa']
            and cp['nowDaa'] == max(daa+1, cp['virtualDaa']) < daa+100
            and 0 < cp['blue'] < MAX, 'invalid RC3 clock')
    committee = state['committee']
    require(service_observation(cp, committee)['status'] == 'initialRecoveryMissing'
            and committee['initialRecovery'] == {'state': 'absent'}
            and committee['bootstrapPreparation'] == {'state': 'absent', 'block': None}
            and committee['tb1BootstrapPlanId'] == g1.tb.PREDECESSOR
            and committee['commonRolesActivationDaa'] == 24618
            and committee['committeeSize'] == 4 and same(committee['faultToleranceF'], 1),
            'different or already used TB1 bootstrap')
    for field, kind in [('assignment', 'palwCapitalAssignment'), ('budget', 'palwModelAllocation'),
                        ('model', 'palwMad2Admission')]:
        row = state[field]
        require(row['kind'] == kind and same(row['version'], 1) and same(row['nowDaa'], cp['nowDaa'])
                and (row['selectedBlock'] == cp['block'] and same(row['selectedDaa'], daa)
                     if field == 'model' else row['tipBlock'] == cp['block']), 'unbound service view')
    require(same(state['assignment']['fence'], state['budget']['fence']), 'different capital fences')
    return cp


def _prior(profile, release, prior):
    if release is not None:
        require(type(release) is bytes and sha256(release).hexdigest() == RELEASE, 'different RC3 release')
        desc = document(release)
        require(desc['network'] == 'testnet-12' and desc['genesis'] == prior['genesis']
                and desc['external_profile']['profile_sha256'] == PROFILE
                and desc['consensus_params_fingerprint'] == prior['params']
                and desc['consensus_schedule_id'] == prior['schedule'], 'unbound RC3 release')
    if profile is None:
        return None
    require(type(profile) is bytes and sha256(profile).hexdigest() == PROFILE, 'different RC3 override')
    base = document(profile)
    require(set(base) == {'palw_common_duty', 'palw_mad2_first'} and KEY not in base
            and base['palw_mad2_first']['activation_daa'] == RC3_FENCES[-1],
            'unexpected override or existing generation')
    validate_overlay({'palw_common_duty': base['palw_common_duty']}, base)
    return base


def _successor(p, at, expected):
    # Rules::calendar_id v1 uses the fixed Borsh input. Omit every optional
    # profile, including receipt_calendar, restart, edge and follow plans.
    prior = p['predecessor']
    rule = dict(prior_params=prior['params'], prior_schedule=prior['schedule'], genesis=prior['genesis'],
                activation_daa=at, blue_after_result=p['successor'], daa_after_start=p['windows'],
                max_shift=p['maxShift'])
    wire = (bytes.fromhex(prior['params'] + prior['schedule'] + prior['genesis']) + pack('<Q', at)
            + b''.join(pack('<6Q', *row) for row in p['successor'])
            + b''.join(pack('<2Q', *row) for row in p['windows']) + pack('<B', p['maxShift']))
    digest = sha3_512(b'MISAKA/TB1/selected-generation/rules/v1' + wire).hexdigest()
    require(len(wire) == 329 and digest == g1.tb.generation_rule_id(rule)
            and (expected is None or expected == digest), 'mismatched successor rule ID')
    return rule, digest


def review(snapshot, *, fence_schedule=RC3_FENCES, annual_catalog=(), profile=None, release=None,
           expected_rule_id=None):
    """Compute only selected + 100. No override for the DAA and no ROLE opening."""
    p = g1.policy()
    prior = p['predecessor']
    base = _prior(profile, release, prior)
    try:
        cp = _point(snapshot, prior)
    except (KeyError, TypeError, IndexError, AttributeError) as exc:
        raise ValueError('malformed service capture') from exc
    require(SELECTED_CANDIDATE_LEAD_DAA == 100, 'different G1 lead')
    at = cp['daa'] + SELECTED_CANDIDATE_LEAD_DAA
    require(at + 7*p['serviceSpan'] + p['evidenceTail'] < MAX, 'insufficient finite DAA horizon')
    for scores in (fence_schedule, annual_catalog):
        require(type(scores) in (list, tuple) and all(uint(x) and 0 < x < MAX for x in scores)
                and list(scores) == sorted(set(scores)), 'invalid native schedule')
        require(at not in scores, 'activation collides with another fence or annual edition')
    require(tuple(fence_schedule) == RC3_FENCES and not annual_catalog, 'unexpected predecessor schedule')
    rule, digest = _successor(p, at, expected_rule_id)
    delta = {KEY: rule}
    return dict(profile=p['profile'], predecessor=prior, selectedDaa=cp['daa'], selectedBlock=cp['block'],
                selectedBlue=cp['blue'], captureSha256=sha256(canonical(snapshot)).hexdigest(),
                activationDaa=at, successorRule=digest, overrideDelta=delta,
                priorProfileChecked=base is not None, priorReleaseChecked=release is not None,
                canonicalMergedSha256=sha256(canonical({**base, **delta})).hexdigest() if base is not None else None,
                diagnosticOnly=True, signingAuthorized=False, deploymentAuthorized=False,
                activationConfirmed=False, fenceVerified=False, nativeValidationConfirmed=False,
                liveAnchorVerified=False, reservationVerified=False)


def validate(snapshot, report, **kwargs):
    """Re-derive from the capture, not the DAA, hash or rule supplied by a report."""
    require(same(report, review(snapshot, **kwargs)), 'different report, activation, rule or source')
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('capture', type=Path)
    parser.add_argument('--sha256', required=True, help='SHA256 of the original service capture bytes')
    parser.add_argument('--profile', type=Path, required=True)
    parser.add_argument('--release', type=Path, required=True)
    parser.add_argument('--expected-rule-id')
    args = parser.parse_args()
    raw = args.capture.read_bytes()
    require(sha256(raw).hexdigest() == args.sha256, 'different service file')
    report = review(document(raw), profile=args.profile.read_bytes(), release=args.release.read_bytes(),
                    expected_rule_id=args.expected_rule_id)
    print(json.dumps(report, indent=2, sort_keys=True))


if __name__ == '__main__':
    main()

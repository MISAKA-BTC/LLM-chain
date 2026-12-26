"""T12-EDGE-316. Rebuild the public descriptor from the selected T12 predecessor.
No Devnet identities, authority, signatures, absolute clocks or genesis files.
"""
from hashlib import sha256
from pathlib import Path
from struct import pack

import testnet12_tb1_g1_fence as legacy
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import canonical, document
from testnet12_public_fence_preflight import require, uint
from testnet12_tb1_edge_booking import verified_edge
from testnet12_tb1_g1_adoption import PRIOR, policy, tb
from testnet12_tb1_isolated_rules import follow_bytes

NAME = 'T12-EDGE-316-v1'
LEAD = 20
LIMIT = 3246
DIR = Path(__file__).resolve().parent
PINS = DIR.parents[1] / 'consensus/core/src/palw_tb1/common_rebootstrap/g1'
INITIAL = [[135,189,206,224,240,269],[36,85,101,119,135,286],[287,341,358,375,391,564]]


def descriptor(at):
    require(uint(at) and 33520 < at < legacy.MAX - 7*316 - 144, 'bad EDGE-316 horizon')
    rule = document((PINS/'edge316.json').read_bytes())
    require(rule['activation_daa'] == 0, 'expected an unbound template')
    trial = document((DIR/'testnet12_tb1_edge_worker/trial-continuity.json').read_bytes())
    spec = document((DIR/'testnet12_tb1_edge_worker/trial-spec.json').read_bytes())
    quote = document((DIR/'testnet12_tb1_edge_worker/edge316-demand.json').read_bytes())
    require(trial['service'] == 316 and same(trial['initial'], INITIAL)
            and same(trial['windows'], policy()['windows']), 'changed first Job')
    pins = dict(genesis=PRIOR['genesis'], prior_params=PRIOR['params'], prior_schedule=PRIOR['schedule'],
                activation_daa=0, blue_after_result=trial['successor'], daa_after_start=trial['successor_windows'],
                receipt_calendar=True, max_shift=15, restart=spec['restart'], **verified_edge(spec, quote))
    require(same(rule, pins), 'different native or service contract')
    return dict(rule, activation_daa=at)


def rule_id(rule):
    require(same(rule, descriptor(rule['activation_daa'])), 'different EDGE-316 rule')
    base = dict(rule)
    commitments = b''.join(tb.digest(x, 64) for x in base.pop('edge_commitments'))
    follow = follow_bytes(base.pop('follow_plan'))
    tb.generation_rule_id(base)
    windows = base.pop('restart')
    value = bytes.fromhex(tb.generation_rule_id(base))
    for tag, data in [('edges', commitments), ('follow', follow),
                      ('restart', pack('<3Q', *(windows[k] for k in ('normal_until_offset','from_offset','until_offset'))))]:
        value = tb.hash_bytes('MISAKA/TB1/selected-generation/'+tag+'/v1', value + data)
    return value.hex()


def review(snapshot, *, profile=None, expected_rule_id=None):
    base = legacy._prior(profile, None, PRIOR)
    cp = legacy._point(snapshot, PRIOR)
    at = cp['daa'] + LEAD
    require(cp['nowDaa'] < at and at not in legacy.RC3_FENCES, 'stale EDGE-316 observation')
    rules = descriptor(at)
    identity = rule_id(rules)
    require(expected_rule_id is None or expected_rule_id == identity, 'stale EDGE-316 rule')
    delta = {legacy.KEY: rules}
    return dict(profile=NAME, selectedDaa=cp['daa'], selectedBlock=cp['block'], activationDaa=at,
                successorRule=identity, overrideDelta=delta, captureSha256=sha256(canonical(snapshot)).hexdigest(),
                canonicalMergedSha256=sha256(canonical({**base, **delta})).hexdigest() if base else None,
                diagnosticOnly=True, signingAuthorized=False, activationConfirmed=False, deploymentAuthorized=False)


def role_terms(start, rules):
    p = policy()
    require(uint(start) and rules['activation_daa'] <= start < legacy.MAX - 776, 'bad EDGE-316 start')
    root = rule_id(rules)
    terms = dict(next_suite=p['suite'], next_schedule=root, service_from_daa=start+316,
                 service_until_exclusive=start+632, evidence_until_exclusive=start+776,
                 exposure_sompi=p['exposureSompi'], max_candidates=LIMIT)
    raw = bytes.fromhex(p['suite'] + root) + pack('<4QI', start+316, start+632, start+776, p['exposureSompi'], LIMIT)
    return terms, raw

"""Read-only G1-316 native review of the first recovery against four live templates.

No packet export or voting. A successor opening does not exist at this stage.
The caller must pin the release digest and independent service identities.
"""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import struct

from testnet12_first_exec_preflight import service_observation
from testnet12_mad2_first_preflight import document
from testnet12_public_fence_preflight import require, digest64, uint
from testnet12_paid_producer import _view
from testnet12_tb1_rc3 import PROFILE
import testnet12_tb1_g1_adoption as g

native = g.candidate.review
same = native.same
tb = g.tb


def release_inputs(prior, upgraded, release, release_sha256, rule_id):
    """Accept only the single approved delta over the exact external RC3 profile."""
    require(sha256(prior).hexdigest() == PROFILE and sha256(release).hexdigest() == release_sha256,
            "different release or RC3 predecessor")
    base, updated, desc = map(document, (prior, upgraded, release))
    key = "palw_tb1_generation"
    require(key not in base and key in updated and same(updated, dict(base, **{key: updated[key]})),
            "unrelated override changes")
    rules = updated[key]
    activation = tb.uint(rules['activation_daa'])
    policy = g.policy()
    require(32101 < activation < 2**64-1 and same(rules, dict(
        genesis=g.PRIOR['genesis'], prior_params=g.PRIOR['params'], prior_schedule=g.PRIOR['schedule'],
        activation_daa=activation, max_shift=policy['maxShift'], blue_after_result=policy['successor'],
        daa_after_start=policy['windows'])) and tb.generation_rule_id(rules) == rule_id, "different G1-316 rule")
    identity = dict(genesis=desc['genesis'], params=desc['consensus_params_fingerprint'],
                    schedule=desc['consensus_schedule_id'])
    require(desc.get('network') == 'testnet-12' and desc['external_profile']['profile_sha256'] == sha256(upgraded).hexdigest()
            and identity['genesis'] == g.PRIOR['genesis']
            and all(any(tb.digest(identity[k],32)) and identity[k] != g.PRIOR[k] for k in ('params','schedule')),
            "wrong release network or missing generation fingerprint")
    return identity, rules


def _initial(anchor, point, candidate, rules, bindings):
    """Use the stable ancestor only for membership, never as the new agreement clock."""
    policy = g.policy()
    a, b = candidate['daa'], candidate['blue']
    require(digest64(anchor) and anchor != point['block'] and point['daa'] >= rules['activation_daa'],
            'invalid finality reference or generation Fence not yet selected')
    native.check_candidate(candidate, point, candidate['palwStateRoot'], point['virtualDaa'])
    terms, raw = g.candidate.role_terms(a, policy['serviceSpan'], tb.generation_rule_id(rules))
    role = tb.hash_bytes('MISAKA/TB1/common-role/terms/v1', raw).hex()
    seats = [{k:r[k] for k in ('operator','transactionId','index')} for r in bindings]
    rounds = {p:dict(vssAndFreezeBlue=[tb.uint(b+n) for n in cuts], freezePolicy=freeze,
                     releaseFromDaa=tb.uint(a+lo), deadlineExclusiveDaa=tb.uint(a+hi))
              for p,cuts,(lo,hi),freeze in zip(('EXEC','PANEL','ROLE'),policy['initial'],policy['windows'],
                    (policy['execPolicy'],policy['panelPolicy'],role),strict=True)}
    proposal = dict(ruleset=dict(native.RULES), stableAnchor=anchor, validFromDaa=a,
                    deadlineExclusiveDaa=a+16, suite=policy['suite'], seats=seats, rounds=rounds,
                    serviceFromDaa=a+16, serviceUntilExclusive=a+316, evidenceUntilExclusive=a+460,
                    exposureSompi=policy['exposureSompi'], maxCandidates=policy['maxCandidates'])
    return proposal, terms


def _observe(peer, expected, identity, rules, resources):
    who, cp, parents = native._pin(peer, identity)
    require(same(who,expected), "service identity changed")
    point = dict(cp, **identity)
    cut = native.boundary(peer)
    epoch = who["importEpoch"]
    require(cut['sink']==cp['block'] and same(parents,cut['parents'])
            and same(cut['virtualDaa'],cp['virtualDaa']) and same(cut['importState']['importSessionEpoch'],epoch),
            "different selected state")
    def unused():
        state = _view(peer, 'tb1-committee', '')
        require(service_observation(cp,state)['status']=='initialRecoveryMissing', 'recovery not unused')
        return state
    state = unused()
    root = native.post_root(peer, point, epoch)
    candidate = native.read_candidate(peer, point, root, cut)
    anchor = native.stable_anchor(peer,point)
    manifest,bindings = resources[:2]
    proposal,terms = _initial(anchor,point,candidate,rules,bindings)
    report = g.review(proposal,terms,rules,g.PRIOR)
    release = struct.unpack_from("<Q", manifest, 64+4*2592+6*8)[0]
    body = tb.body_for(proposal, release) + b''.join(tb.digest(r['keyCommitment'],64) for r in bindings)
    require(len(body)==1708 and body[824:888].hex()==report['firstSchedule'], 'wrong initial body')
    answer = tb.review_selected_assignment(peer, body, manifest, b'', pay_address=native.ADDRESS,
                                           expected_candidate=candidate)
    require(answer['point']==cp['block'] and same(answer['daa'],cp['daa']) and answer['lifecycleSlotClear'] is True
            and same(answer['candidateClock'],[candidate['daa'],candidate['blue']])
            and answer['committedRoot']==root and answer['assignment']==tb.hash_bytes(tb.KEY_BOUND_RECOVERY_CONTEXT,body).hex()
            and answer['commonRecoveryRuleset']==tb.PUBLIC_T12_RECOVERY, 'native assignment mismatch')
    require(same(unused(),state) and anchor==native.stable_anchor(peer,point)
            and same(native.read_candidate(peer,point,root,cut),candidate)
            and native.post_root(peer,point,epoch)==root and same(native.boundary(peer),cut)
            and same(native._pin(peer,identity),(who,cp,parents)), 'changed admission inputs')
    return dict(point=point, candidate=candidate, stableAnchor=anchor, native=answer,
                firstSchedule=report['firstSchedule'], successorRule=report['successorRule'],
                bodySha256=sha256(body).hexdigest(), remainingRoleBytes=report['remainingRoleBytes'])


def collect(peers, expected, prior, upgraded, release, release_sha256, rule_id):
    identity,rules = release_inputs(prior,upgraded,release,release_sha256,rule_id)
    require(len(peers)==len(expected)==4 and len({id(p) for p in peers})==4
            and len({r['peer'] for r in expected})==4
            and all(r['peer'] and uint(r['importEpoch']) and all(r[k]==v for k,v in identity.items()) for r in expected),
            'expected four independent upgraded services')
    resources = native.inputs()
    with ThreadPoolExecutor(4) as pool:
        rows = list(pool.map(lambda pair:_observe(*pair,identity,rules,resources),zip(peers,expected,strict=True)))
        require(all(same(row,rows[0]) for row in rows), 'different four-node preview')
        final = list(pool.map(lambda p:native._pin(p,identity),peers))
    require(all(same(who,ref) and same(dict(cp,**identity),rows[0]['point'])
                and same(parents,rows[0]['candidate']['parents'])
                for (who,cp,parents),ref in zip(final,expected,strict=True)), 'fleet moved during review')
    return dict(**rows[0], matchingPeers=4, profile=g.PROFILE, previewOnly=True, submitted=False,
                paymentAuthorized=False, signingAuthorized=False, reservationsVerified=False)


def _duty(preview, rules):
    """Rebuild commitments from the agreed template. Never consume a supplied ROLE result."""
    manifest, bindings, _, _ = native.inputs()
    proposal, terms = _initial(preview['stableAnchor'], preview['point'], preview['candidate'], rules, bindings)
    checked = g.review(proposal, terms, rules, g.PRIOR)
    report = g.candidate.gen.prepare_review(proposal, terms, rules, g.PRIOR, indexed=True)
    a, span = proposal['validFromDaa'], report['serviceSpanDaa']
    end, evidence = g.candidate.service_horizon(a, 7, span)
    _, wire = g.candidate.role_terms(a, span, report['ruleId'])
    old = struct.unpack_from("<Q", manifest, 64+4*2592+6*8)[0]
    bound = tb.body_for(proposal, old) + b''.join(tb.digest(r['keyCommitment'],64) for r in bindings)
    require(sha256(bound).hexdigest() == preview['bodySha256']
            and preview['native']['assignment'] == report['keyBoundAssignment']
            and preview['firstSchedule'] == checked['firstSchedule'] == report['initialScheduleId']
            and preview['successorRule'] == checked['successorRule'] == report['ruleId']
            and span == 316 and report['blueStride'] == 0 and report['daaStride'] == span
            and not report['diagnosticPolicy'], 'different G1 Holder commitment')
    return dict(validFromDaa=a, deadlineExclusiveDaa=proposal['deadlineExclusiveDaa'],
                exposureSompi=terms['exposure_sompi'], roleTermsSha256=sha256(wire).hexdigest(),
                rolePolicy=proposal['rounds']['ROLE']['freezePolicy'],
                generationSevenServiceEnd=end, generationSevenEvidenceEnd=evidence,
                **{k:report[k] for k in ('serviceSpanDaa','ruleId','dutyAssignment','keyBoundAssignment',
                                         'blueStride','daaStride','initialFeeEstimate')})


def review_holders(peers, expected, prior, upgraded, release, release_sha256, rule_id,
                   *, inventory, cli=None, copies=None, split_inventories=None):
    """Public G1-316 read-only checks. No offline trial, authorization or worker install."""
    import testnet12_tb1_holder_authority as authority
    identity, rules = release_inputs(prior, upgraded, release, release_sha256, rule_id)
    peers = tuple(peers)
    def preview():
        return collect(peers, expected, prior, upgraded, release, release_sha256, rule_id)
    start = preview()
    basis = _duty(start, rules)
    result = authority.inventory_preflight(inventory, expected, identity, basis)
    if copies is not None:
        require(cli is not None and split_inventories is not None
                and all(not s['missing'] for s in result['seats']), 'incomplete Holder or split inventory')
        result = authority._fleet(authority._reconcile_terms, cli, inventory, expected, copies, identity,
                                  basis, start['point']['daa'], clients=peers, split_inventories=split_inventories)
        require(same(dict(result['selectedFunding']['point'], **identity), start['point'])
                and same(result['selectedFunding']['virtualParents'], start['candidate']['parents'])
                and all(r['admissionFrom'] <= basis['validFromDaa'] < r['admissionUntilExclusive']
                        for r in result['authorities']), 'Holder or payment view differs from preview')
        require(same(start, preview()), 'changed native preview during Holder inspection')
        from testnet12_tb1_ordinary_funding import confirm_unlocked, funding
        points = list(funding.opening_inputs())
        for bundle in copies.values():
            payer = document(bundle['operation-policy'])['terms']
            fees = document(bundle['common-fees'])
            sources, named = authority.fee_sources(payer, fees, set(points))
            points.extend(sources + named)
        require(len(points) == result['selectedFunding']['outpoints'] and len(copies) == 4,
                'incomplete source inventory')
        confirm_unlocked(peers, expected, identity, result['selectedFunding']['point'],
                         result['selectedFunding']['virtualParents'], points)
    return dict(result, templateDaa=basis['validFromDaa'], deadlineExclusiveDaa=basis['deadlineExclusiveDaa'],
                firstSchedule=start['firstSchedule'], successorRule=start['successorRule'],
                generationSevenEvidenceEnd=basis['generationSevenEvidenceEnd'], previewOnly=True,
                storageVerified=False, relayVerified=False, signingAuthorized=False, paymentAuthorized=False,
                reservationsVerified=False, nativeAdmissionConfirmed=False, submitted=False)

"""RFC-0006 §9.2 Testnet12 G1-316 fixed contract. No signing, fee, network or on-chain writes."""
from hashlib import sha3_512
from struct import pack
from testnet12_first_exec_preflight import RC3
from testnet12_public_fence_preflight import require
import testnet12_tb1_generation_candidate as candidate

tb = candidate.tb
INITIAL = ((148,204,225,244,263,269),(36,88,108,128,148,286),(287,341,358,375,391,564))
SUCCESSOR = ((172,224,244,262,278,331),(71,120,139,155,172,347),(350,404,422,438,454,625))
WINDOWS = ((136,143),(144,152),(284,316))
PROFILE = 'T12-G1-316-v1'
PRIOR = dict(genesis='a27f8f44fe4d91a5bed940be9dbd6d260ccb95cc00d948b1c08ddb6bd1a5f02542a6cf35c7a4d959ba4863ac1557861671763e5cc22937c697870283a8ca1f23',
             params='16c4e75434e577f7668aea6c1a14b3e974b1c02d523a34d5728c12c2567afa5c',
             schedule='dc53cf7b750edc2a8a871fd59fdc00bfd572d06a567f5b3a72e6e9ef1d264bcd')


def policy():
    require(RC3 == PRIOR and tb.GENESIS == PRIOR['genesis'], 'unexpected Testnet12 predecessor')
    ctx = bytes.fromhex(PRIOR['genesis']+tb.PUBLIC_T12_RECOVERY+tb.ADOPTED_STAGE_POLICY_ID)
    require(len(ctx) == 160, 'invalid G1 context')
    suite = sha3_512(b'MISAKA/TB1/testnet12/generation/suite/v1'+ctx+
                     b'AL-VSS/p521/4/1/ML-DSA-87/ML-KEM-768/AES-256-GCM/SHA3-512/SHAKE256').digest()
    execution = sha3_512(b'MISAKA/TB1/testnet12/generation/EXEC/v1'+ctx+suite+
                         b'MOE3/FOW1/unique-ticket/short-freeze').hexdigest()
    panel = sha3_512(b'MISAKA/private/TB1/PANEL/stake-ticket/full-replay/v1'+pack('>I',1)).hexdigest()
    require((suite.hex(),execution,panel)==(candidate.SUITE,candidate.EXEC,candidate.review.PANEL)
            and candidate.MAXIMUM==3300 and candidate.review.EXPOSURE==100_000_000,
            'wrong generation profile')
    return dict(profile=PROFILE, predecessor=dict(PRIOR), suite=suite.hex(), execPolicy=execution,
                panelPolicy=panel, initial=list(map(list,INITIAL)), successor=list(map(list,SUCCESSOR)),
                windows=list(map(list,WINDOWS)), maxShift=15, activationDaa=None, validFromDaa=None,
                recoverySpan=16, serviceSpan=316, evidenceTail=144, exposureSompi=100_000_000,
                maxCandidates=3300, quorum=3, dutyKeys=4, signingAuthorized=False, activationConfirmed=False)


def review(proposal, terms, rules, predecessor, *, opening=None):
    """Only validate externally derived records. No invented shift, ROLE outcome or Fence."""
    p = policy()
    require(predecessor==p['predecessor'], 'wrong prior profile')
    activation=tb.uint(rules['activation_daa'])
    require(candidate.review.RULES['commonRolesActivationDaa'] < activation < 2**64-1,
            'invalid Fence')
    expected=dict(prior_params=predecessor['params'], prior_schedule=predecessor['schedule'],
                  genesis=predecessor['genesis'], activation_daa=activation, blue_after_result=p['successor'],
                  daa_after_start=p['windows'], max_shift=p['maxShift'])
    require(candidate.review.same(rules, expected), 'different successor rule or optional profile')
    for name in ('EXEC','PANEL','ROLE'):
        values = proposal['rounds'][name]['vssAndFreezeBlue']
        require(len(values)==6 and all(type(v) is int for v in values), 'invalid Blue cut')
    a=tb.uint(proposal['validFromDaa'])
    blue=tb.uint(proposal['rounds']['EXEC']['vssAndFreezeBlue'][0]-INITIAL[0][0])
    require(a>=activation and blue>0 and any(tb.digest(proposal['stableAnchor'],64)), 'invalid anchor')
    record,raw=candidate.role_terms(a,p['serviceSpan'],tb.generation_rule_id(expected))
    require(len(raw)==164 and candidate.review.same(terms,record), 'different ROLE terms')
    role=tb.hash_bytes('MISAKA/TB1/common-role/terms/v1',raw).hex()
    _,bindings,_,_=candidate.review.inputs()
    seats=[{k:row[k] for k in ('operator','transactionId','index')} for row in bindings]
    rounds={name:dict(vssAndFreezeBlue=[blue+i for i in cuts],freezePolicy=root,
                      releaseFromDaa=a+lo, deadlineExclusiveDaa=a+hi)
            for name,cuts,root,(lo,hi) in zip(('EXEC','PANEL','ROLE'),INITIAL,
                    (p['execPolicy'],p['panelPolicy'],role),WINDOWS,strict=True)}
    first=dict(ruleset=candidate.review.RULES,stableAnchor=proposal['stableAnchor'],validFromDaa=a,
               deadlineExclusiveDaa=a+16,suite=p['suite'],seats=seats,rounds=rounds,
               serviceFromDaa=a+16,serviceUntilExclusive=a+316,evidenceUntilExclusive=a+460,
               exposureSompi=p['exposureSompi'],maxCandidates=p['maxCandidates'])
    require(candidate.review.same(proposal,first),'different first assignment')
    report=candidate.gen.prepare_review(first,record,expected,predecessor,indexed=True,opening=opening)
    bindings=candidate.binding_plan(report['dutyAssignment'],bindings)
    fees=candidate.opening_fees(report['initialFeeEstimate'],bindings)
    return dict(profile=PROFILE, firstSchedule=report['initialScheduleId'], successorRule=report['ruleId'],
                remainingRoleBytes=report['remainingBytes'], referenceFees=fees, signingAuthorized=False,
                liveAnchorVerified=False, fenceVerified=False, reservationVerified=False,
                nativeAdmissionConfirmed=False, resultVerified=False, submitted=False)

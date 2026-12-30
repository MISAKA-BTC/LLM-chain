"""Recompute the isolated paid budget before opening the session. No I/O."""
from copy import deepcopy
from hashlib import sha256
import json

from . import paid_runtime as rt
from testnet12_public_fence_preflight import require as need

SMOL = ('f7e457115a244e9f0cfa795817197e6c03198d823824c4e37b6d90253d1f3538'
        '6d71854af75523c6fa97660a999f8996451eb9bedc07de93e0467e7a27b74370')
ARTIFACT = '23ae215b3f4f8eb1d1438cc8e469493a7332750c01e8e512021e7eb71825b45f'
w=rt.w
provider=rt.transition.provider
funding=provider.funding
t=funding.treasury
OWNERS=(6,7)
def derive(native,source,raw,*,first_window=False,single_final=False):
    need(source['candidate']==native['build']['sourceCommit']==provider.COMMIT,
         'private rule mismatch: different paid worker build')
    ordered = first_window and not single_final
    need((source.get('selectedSeries') is True) if ordered else 'selectedSeries' not in source,
         'different initial or subsequent Job contract')
    return _calculate(native,source,raw,first_window=first_window,single_final=single_final)


def paired_preview(native,source,raw):
    """Unsigned timing and volume estimates only, also for an older stopped build."""
    from testnet12_public_fence_preflight import digest64
    import re
    need(digest64(native['genesis']) and re.fullmatch('[a-f0-9]{40}',source['candidate']),
         'invalid preview identity')
    plan,_,_=_calculate(native,source,raw,first_window=False,single_final=False)
    rows=[]
    for slot,job in enumerate(plan['jobs']):
        geometry=source['jobs'][slot]['geometry']
        size=geometry['workMaterialBytes']
        need(type(size) is int and size>0, 'invalid work material size')
        rows.append(dict(generation=5+slot, window=job['watchWindow'], workMaterialBytes=size,
                         winnerReservedBytes=geometry['winnerReservedBytes']))
    return dict(genesis=native['genesis'], build=source['candidate'], worker=provider.COMMIT,
                sameBuild=source['candidate']==provider.COMMIT, projections=rows,
                signingAuthorized=False, launchAuthorized=False, qualification=False)


def _calculate(native,source,raw,*,first_window,single_final):
    from .first_window import MODE, active_at
    from .scope import FIRST_MODE
    need(type(single_final) is bool and (not single_final or first_window), "single requires first EXEC")
    count=1 if single_final else 2
    need(type(first_window) is bool and (not first_window or active_at(native) is not None),
         'initial observation requires the isolated first EXEC profile')
    need(sha256(raw).hexdigest()=='39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9','economics pin')
    rules=native['tb1Generation']['rules']
    cut=native['recoveryDaa']
    need(native['network']=='devnet-1' and native['genesis']==source['genesis']==rules['genesis']
         and source['candidate']==native['build']['sourceCommit'] and native['build']['privateIntegrationClock'] is True
         and (native['fullDaa'],cut)==(16,40) and native['shortCourtProfile'] is native['deferredAwardProfile'] is False
         and rules['receipt_calendar'] is True and rules['daa_after_start']==[[156,162],[162,170],[284,316]],'private rule mismatch')
    need(rules['activation_daa']==141 and native['build']['privateIntegrationConfig'] is True
         and len(rules['edge_commitments'])==3 and rules['follow_plan'], 'missing paid generation profile')
    duty=json.loads(raw)['palw_common_duty']
    clock=dict(duty['court_clock'],from_daa=cut)
    post=dict(duty['post_final'],from_daa=cut)
    principal=duty['bond_policy']['registrant_principal']
    need((principal,post['miner_liability_sompi'],post['panel_liability_sompi'])==
         (20165333013,1778248056000,1778248056000),'different principal')
    liability=dict(minerPerJob=post['miner_liability_sompi'],selectedPanelPerJob=post['panel_liability_sompi'],
                   supplierPerJob=principal,combinedTwoJobMaximum=7153322890026,supplierResponseFeesMaxEach=1675050000)
    fee=dict(maxProviderCloseFeeEach=5000000,maxBootstrapCarrierFees={k:t.BOOT[k] for k in provider.FEES[:-2]},
         maximumBootstrapAndTwoCloseFeesTotal=12848661,job36NonResponseCarrierFeePerInput=5000000,
         jobOrdinaryFeeMaximumFor36=180000000,serviceResponseFeePerTurn=650000,serviceReferenceFeePerTurn=325000,
         supplierTwoFeeUpperBound=3350100000,sourceProducerSpends=0)
    money=dict(job40=sum(t.worker_amounts(OWNERS).values()),genesisModelFundingAndClose8=8*416625000,
        additionalTwoDedicatedGenesisInputFees=dict(modelBinding=t.BINDING_CAP,initialCertificate=t.RECOVERY_CAP),
        contingentTwoClaimLiability=7153322890026,sourceSpendSompi=0,externalDepositSompi=0,
        fundingSplitFeeUpperBound=49*t.SPLIT_CAP,modelCapital=principal,committeeBond4=4*principal)
    need(money['job40']==34998500000 and sum(t.BOOT.values())==fee['maximumBootstrapAndTwoCloseFeesTotal']
         and source['sha256']==ARTIFACT and len(source['jobs'])==count,'fee or source changed')
    windows={}
    jobs=[]
    for slot,(item,text) in enumerate(zip(source['jobs'],(b'Blue',b'Green')[:count],strict=True)):
        geo=item['geometry']
        need(geo['genesis']==native['genesis'] and geo['class']==SMOL and item['sha256']==sha256(text).hexdigest()
             and geo['jobTokenIds']==[[23390],[15420]][slot] and geo['decodeLimit']==2
             and geo['winnerReservedBytes']==20089560 and geo['courtPolicyFromDaa']==cut
             and (geo['allocationFromDaa'],geo['allocationEpochDaa'],geo['seasoningEpochs'])==(12,720,1),'job changed')
        start=141+((0 if first_window else 4)+slot)*316
        (exec_lo,exec_hi),(panel_lo,panel_hi),_=rules['daa_after_start']
        if first_window and slot==0:
            (exec_lo,exec_hi),(panel_lo,panel_hi)=(136,143),(144,152)
        close=start+exec_lo-1
        last,expiry,quote=w.ordinary_windows(close,clock,post)
        # PANEL ends exclusively, PostFinalTerms::notice_until accepts last_final_daa itself.
        need(start+exec_hi<=start+panel_lo<start+panel_hi and start+panel_hi-1<=last<expiry<=quote
             and (slot or start<=(157 if first_window else 1454)<close<start+exec_lo),'incompatible EXEC/PANEL/Final')
        window=dict(latestExecCloseDaa=close,panelReleaseDaa=start+panel_lo,latestPossibleFinalDaa=last)
        windows['generation'+str(slot)]=window
        jobs.append(dict(slot=slot,producer=OWNERS[slot],supplier=slot+4,inputTokens=deepcopy(geo['jobTokenIds']),
             decodeLimit=2,eligiblePanel=[1,2,3],selectedPanelSeats=1,maximumSourceParentRequests=3,
             supplierMaxUntilExclusive=quote+1,watchWindow=deepcopy(window)))
    plan=dict(genesis=native['genesis'],manifestSha256=native['manifestSha256'],consensusParams=native['consensusParamsId'],
        consensusSchedule=native['consensusScheduleId'],premineTxid=native['premineTxid'],jobs=jobs,feeLimits=fee,
        liability=liability,money=money,roles=dict(originalWindowBounds=windows),maximumRequestsTotal=3,
        model=dict(classId=SMOL,capitalBond=0,capitalSompi=principal,registeredCommitteeBonds=[4,5,6,7]))
    if first_window:
        plan['observation']=FIRST_MODE if single_final else MODE
    rt.budget(plan)
    return plan,clock,post

def rows(plan,holders,wallets,treasury_address):
    payer=w.unique(wallets,'role')['paid-workers-0']
    need(payer['payerAddress']!=treasury_address and len(set(x['payerAddress'] for x in wallets))==len(wallets),
         'shared payer')
    models=[dict(label='model.'+k,stage=k,address=treasury_address if k=='committeeEnrollment' else payer['payerAddress'],
                 allocationTargetSompi=416625000,feeCapSompi=t.BOOT[k]) for k in provider.FEES]
    workers=w.setup_requirements(plan,wallets,t.worker_amounts(OWNERS),holders=holders)
    return models,workers

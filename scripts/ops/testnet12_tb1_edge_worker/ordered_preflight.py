"""Read-only opportunity estimates for direct Genesis and legacy isolated G1/G2.

No artificial clock input. These estimates are not predictions of selected
Blue, DAA, a successful draw, admission, or settlement. Never authorize work.
"""
from hashlib import sha256
import json
import re
from pathlib import Path

from devnet_verification import RUN_SECONDS, unique
from protected_claim_observation import hash64, unsigned, require
from testnet12_tb1_first_exec import active_at, same
from testnet12_tb1_isolated_rules import isolated_id
from .first_window import WINDOWS

# palw_heartbeat_v1::HEARTBEAT_RECOVERY_INTERVAL_MS, used by the ordinary
# clock cursor. The conversion is a scenario, not a wall-time invariant.
SLOT_MS = 120_000
PREP_SECONDS = 3000
SHORT_SECONDS = 7200


def estimate(native, *, proposal=None, successors=6, direct=None):
    if 'tb1DirectService' in native:
        from .direct_preflight import compare
        require(direct is not None and proposal is None and unsigned(successors) == 6,
                'direct service needs its own projection and no recovery proposal')
        return compare(native,direct)
    require(direct is None, 'direct projection for legacy rules')
    desc = native['tb1Generation']
    rules = desc['rules']
    require(active_at(native) == 142 and native['network'] == 'devnet-1'
            and native['deferredAwardProfile'] is False and unsigned(native['bondCount']) == 8
            and re.fullmatch('[a-f0-9]{40}',native['build']['sourceCommit'])
            and (unsigned(native['fullDaa']),unsigned(native['recoveryDaa'])) == (16,40)
            and unsigned(rules['activation_daa']) == 141
            and desc['id'] == isolated_id(rules) and rules['receipt_calendar'] is True
            and same(rules['daa_after_start'],[[156,162],[162,170],[284,316]])
            and unsigned(successors) >= 6, 'unexpected initial paid profile')
    if proposal is not None:
        require([unsigned(proposal[k]) for k in ('validFromDaa','serviceFromDaa',
                'serviceUntilExclusive','evidenceUntilExclusive')] == [141,157,457,601],
                'different original recovery terms')
        for name, (lo,hi), blue in zip(('EXEC','PANEL','ROLE'),WINDOWS,(551,568,846),strict=True):
            row = proposal['rounds'][name]
            require((unsigned(row['releaseFromDaa']),unsigned(row['deadlineExclusiveDaa']),
                     unsigned(row['vssAndFreezeBlue'][5])) == (lo,hi,blue), 'changed initial round')
    first_end = WINDOWS[2][1]
    exec_window,panel_window,role_window = rules['daa_after_start']
    # The first committee has its own shorter service. Subsequent services
    # start at the preceding exclusive end. No new dates are issued here.
    points = dict(recovery=native['recoveryDaa'], firstService=157, firstExec=WINDOWS[0][0],
                  firstPanel=WINDOWS[1][0], secondService=first_end,
                  secondExec=first_end+exec_window[0], secondPanel=first_end+panel_window[0],
                  seventhService=first_end+5*role_window[1])
    def screen(daa):
        ms = unsigned(daa)*SLOT_MS
        # Inclusive budget divided by the selected DAA distance. The
        # operation itself still needs time after the milestone.
        return dict(daa=daa, estimatedMs=ms,
                    setupMeanMsCeiling=PREP_SECONDS*1000//daa,
                    shortMeanMsCeiling=SHORT_SECONDS*1000//daa,
                    setupPlusLongMeanMsCeiling=(PREP_SECONDS+RUN_SECONDS)*1000//daa,
                    withinSetup=ms < PREP_SECONDS*1000,
                    withinShort=ms < SHORT_SECONDS*1000,
                    withinSetupPlusLong=ms < (PREP_SECONDS+RUN_SECONDS)*1000)
    return dict(genesis=hash64(native['genesis']), generation=hash64(desc['id']),
                commit=native['build']['sourceCommit'], assumption='oneDaaPerRecoverySlotFromGenesis',
                slotMs=SLOT_MS, preparationSeconds=PREP_SECONDS, shortTotalSeconds=SHORT_SECONDS,
                longOperationSeconds=RUN_SECONDS, milestones={k:screen(v) for k,v in points.items()},
                qualification=False,launchAuthorized=False,signingAuthorized=False)


def inspect(network):
    after = (network/'after.json').read_bytes()
    native = json.loads(after,object_pairs_hook=unique)
    if 'tb1DirectService' in native:
        raw = (network/'direct-service-plan.json').read_bytes()
        from .direct_preflight import compare
        from .direct_readback import readback
        from paid_direct_genesis import MANIFEST
        fixed = readback(native,(network/MANIFEST).read_bytes())
        report = compare(native,json.loads(raw,object_pairs_hook=unique),fixed=fixed)
        return dict(report,afterSha256=sha256(after).hexdigest(),directPlanSha256=sha256(raw).hexdigest())
    funded = (network/'funded-plan.json').read_bytes()
    generation = (network/'generation.json').read_bytes()
    plan = json.loads(funded,object_pairs_hook=unique)
    require(same(plan['installed'],native)
            and native['tb1Generation']['inputSha256'] == sha256(generation).hexdigest(),
            'different installed generation')
    report = estimate(native,proposal=plan['proposal'],successors=plan['successors'])
    return dict(report,afterSha256=sha256(after).hexdigest(),fundedPlanSha256=sha256(funded).hexdigest())


if __name__ == '__main__':
    import argparse
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument('network', type=Path)
    print(json.dumps(inspect(args.parse_args().network),indent=2))

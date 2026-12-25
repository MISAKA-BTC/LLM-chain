"""First paid observation on the original isolated recovery. No successor or payment authority."""
from testnet12_public_fence_preflight import require, digest64, uint
from testnet12_tb1_first_exec import active_at, observe, same, EXEC_PRICE

MODE = 'isolated-first-exec-v1'
WINDOWS = ((277,284),(285,293),(425,457))


def enabled(plan):
    if 'observation' not in plan:
        return False
    require(plan['observation'] == MODE, 'unknown paid observation')
    return True


def initial(native, committee, proposal, point):
    current = committee['currentGeneration']
    recovery = committee['initialRecovery']
    window = current['execWindow']
    require(active_at(native) is not None and native['deferredAwardProfile'] is False
            and native['tb1Generation']['rules']['activation_daa'] == 141
            and committee['network'] == 'devnet-1' and point['sink'] == committee['selectedTip']
            and point['daa'] == committee['nowDaa'] and point['blue'] == committee['selectedTipBlueScore']
            and all(uint(point[k]) for k in ('blue','daa','virtual'))
            and 157 <= point['daa'] <= point['virtual'] < 276 and point['blue'] < 551,
            'not a live initial observation')
    require(recovery['state'] == 'authorized' and current['generation'] == recovery['generation'] == 1
            and current['authority'] != current['assignment'] == recovery['assignment']
            and current['startBlock'] == recovery['authorizationBlock']
            and all(digest64(current[k]) for k in ('authority','assignment','startBlock','roleRound'))
            and current['keysRegistered'] == 4 and current['signingAuthorized'] is False
            and current['stage'] == 'AwaitingRoleFreeze' and current['roleDeadlineExclusiveDaa'] == 457
            and proposal['stableAnchor'] == recovery['stableAnchor'] and proposal['suite'] == recovery['suite']
            and (proposal['validFromDaa'],proposal['serviceFromDaa'],proposal['serviceUntilExclusive'],
                 proposal['evidenceUntilExclusive']) == (141,157,457,601),
            'changed initial authority or service')
    for name, clock, blue in zip(('EXEC','PANEL','ROLE'), WINDOWS, (551,568,846), strict=True):
        row = proposal['rounds'][name]
        require((row['releaseFromDaa'],row['deadlineExclusiveDaa']) == clock
                and row['vssAndFreezeBlue'][5] == blue, 'changed initial calendar')
    require(window['freezeBlue'] == 551 and window['releaseFromDaa'] == 277,
            'different initial EXEC')
    return window['jointReadyBlock']


def check_budget(native, point, replies, model):
    status = observe(native,point,replies,model=model)
    require(status['status'] == 'reserved' and status['budgetReady'] is True
            and status['funded'] == EXEC_PRICE and status['epoch'] == 0
            and point['virtual'] < 277, 'no selected initial EXEC budget')
    return status


def opening(rounds, point, history):
    from testnet12_tb1_continuous_audit import Selected
    from testnet12_tb1_trial_progress import document
    root = rounds.directory
    fleet = rounds.fleet
    chain = Selected(history)
    joint = initial(fleet.after, rounds.committee, rounds.proposal, point)
    receipt = document(root/'generation-1-joint.json')
    require(same(document(root.parent.parent/'funded-plan.json')['proposal'],rounds.proposal)
            and same(document(root/f"view-{point['blue']}.json"), dict(row=point,view=rounds.committee))
            and receipt['genesis'] == fleet.after['genesis'] and receipt['peers'] == list(fleet.ids)
            and same(receipt['importEpochs'],list(fleet.epochs)) and same(receipt['selected'],point)
            and rounds.joint_assignment == rounds.generation['assignment']
            and digest64(joint) and joint == rounds.joint_block == point['parent'] == receipt['joint']['block']
            and chain.accepted[receipt['jointTxid']] == point['sink'] == history['blocks'][-1]['header']['hash']
            and chain.transactions[receipt['jointTxid']][0] == joint
            and chain.cuts[point['blue']] == point['sink'] and chain.daa(point['sink']) == point['daa']
            and chain.blue(rounds.generation['startBlock']) < chain.blue(joint),
            'initial Joint Ready not selected on this history')

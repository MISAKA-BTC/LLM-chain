"""Read-only producer observations. A window hint never grants or proves a draw."""
from hashlib import sha256
import re

from testnet12_public_fence_preflight import require, uint
from testnet12_tb1_trial_progress import sample


def status_row(peer, after, identity):
    status = peer.call('getPalwNodeStatus', {})
    require(status['genesisHash'] == after['genesis']
            and all(status[k] == after[k] for k in ('consensusParamsId', 'consensusScheduleId')),
            'different producer profile')
    state, reason = status['producerState'], status['producerReason']
    require(state in ('off', 'disabled', 'syncing', 'holding', 'drawing', 'stopped')
            and isinstance(reason, str), 'unknown producer status')
    counters = {k: status[k] for k in ('producerSinceUnix', 'draws', 'networkLost', 'producedBlocks', 'receiptBlocks')}
    require(all(uint(v) for v in counters.values()), 'missing producer counters')
    cadence = reason.startswith('G14 BASE cadence:')
    waiting = reason == 'waiting for selected MOE3 source request'
    # Hold details may contain local paths. Retain categories and a digest only.
    row = dict(peer=identity, state=state, reasonSha256=sha256(reason.encode()).hexdigest(),
               cadence=cadence, sourceWait=waiting, **counters)
    if state == 'holding' and reason == 'MOE3 source profile not active':
        row['sourceProfileInactive'] = True
    if state == 'holding' and reason == 'retention storage budget paused':
        row['storageBudgetPaused'] = True
    if state == 'holding' and reason == 'local attempt retention unavailable':
        # The same status covers path, estimate and write failures.
        row['retentionUnavailable'] = True
    match = re.fullmatch(r'G14 BASE cadence: next attempt submission in ([0-9]{1,19}) ms',reason)
    if match and state=='holding':
        row['cadenceRemainingMs']=int(match[1])
    return row


def observe(fleet, point):
    """Bracket each status with the existing profile, epoch, peer and tip checks."""
    def read(i):
        peer = fleet.peers[i]
        def pin():
            return sample(peer, fleet.after, fleet.ids, i)
        before = pin()
        row = status_row(peer, fleet.after, fleet.ids[i])
        after = pin()
        stable = before == after == (fleet.epochs[i], True, point, True)
        return dict(row, stableAtFinal=stable, before=before[2]['sink'], after=after[2]['sink'])

    require(len(fleet.peers) == len(set(fleet.ids)) == len(fleet.ids) == len(fleet.epochs) == 8,
            'incomplete producer roster')
    fleet.check()
    rows = fleet._read_all(read, range(8))
    fleet.check()
    return dict(genesis=fleet.after['genesis'], acceptingBlock=point['sink'], producerPeer=fleet.ids[0],
                observers=rows, allStable=all(row['stableAtFinal'] for row in rows))

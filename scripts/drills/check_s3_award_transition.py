"""Verify the saved S3 settlement edge with the read-only Rust ledger reader."""
import argparse
import json
import os
from pathlib import Path
import subprocess


EVIDENCE = Path(__file__).resolve().parents[2] / 'docs/evidence/palw/tfo3-genesis-award-2026-11-24'


def check(binary, snapshots, scratch):
    saved = json.loads((EVIDENCE / 's3-settled-8703.json').read_bytes())
    receipt = json.loads((EVIDENCE / 's3-settlement-continuation.json').read_bytes())
    env = dict(os.environ, TMPDIR=str(scratch.resolve()))

    def audit(generation, peer, block, expected_error=None):
        data = snapshots / generation / 'data'
        salt = json.loads((data / 'run.json').read_bytes())['registration']['salt']
        db = data / f'run-1795508221092963000/peer-{peer}/misaka-testnet-12/datadir/consensus/consensus-001'

        def files():
            result = {}
            for path in db.iterdir():
                if path.is_file():
                    stat = path.stat()
                    result[path.name] = (stat.st_size, stat.st_mtime_ns)
            return result

        before = files()
        proc = subprocess.run([binary, '--cold-award-transition', db, data / 'bootstrap/protected-policy.json', salt, block],
                              capture_output=True, text=True, timeout=100, env=env)
        if before != files():
            raise ValueError(f'{generation} peer {peer}: source database files changed')
        if expected_error:
            if not proc.returncode or expected_error not in proc.stderr:
                raise ValueError(f'{generation} peer {peer}: expected {expected_error}, got {proc.stderr}')
            return
        if proc.returncode:
            raise ValueError(f'{generation} peer {peer}: {proc.stderr}')
        return json.loads(proc.stdout)

    rows = [audit(saved['settledGeneration'], peer, receipt['award']) for peer in range(3)]
    edge = rows[0]['transition']

    # Allocation belongs to the temporary database on each host.
    def ledger(row):
        return {k: v for k, v in row['transition'].items() if k != 'allocatedScratchSstBytes'}

    if any(ledger(row) != ledger(rows[0]) for row in rows):
        raise ValueError('peers disagree on the selected settlement transition')
    live = saved['liveSettlement']
    payout = live['payout']
    award = edge['award']
    if not (award['receipt'] == payout['block'] and award['child'] == payout['child']
            and award['acceptingBlock'] == payout['acceptingBlock'] and award['outpoint'] == payout['outpoint']
            and award['scriptPublicKey'] == payout['output']['scriptPublicKey']
            and award['valueSompi'] == payout['output']['amount'] and edge['acceptedDaa'] == payout['output']['blockDaaScore']):
        raise ValueError('cold award differs from the payout observed by the live peers')
    before, after = edge['before'], edge['after']
    if edge['sink'] != live['sink'] or after['block'] != live['sink'] or after['root'] != saved['cold']['award']['stateRoot']:
        raise ValueError('cold settlement edge differs from the recorded terminal block or state root')
    if not (edge['coldSettlementRollbackReapplied'] is True and edge['coldUtxoRowsCompared'] is True and edge['claim'] == receipt['claim'] and edge['quantum'] == 0
            and edge['coveringClaim'] == after['anchor']['claim'] == receipt['coveringClaim']
            and edge['award']['outpoint'] == receipt['workerOutpoint'] and edge['award']['valueSompi'] == receipt['payoutSompi']
            and edge['award']['unspent'] and edge['acceptedDaa'] == 7867
            and not before['settled'] and after['settled'] and before['frontierDaa'] == 7866 and after['frontierDaa'] == 8247
            and before['daa'] == after['daa'] == after['anchor']['certifiedDaa'] == 8703
            and before['block'] != after['block'] and before['root'] != after['root']
            and edge['stepsFromSink'] == 1 and edge['childCommitmentToParent'] == before['root']
            and before['coveringGateC'] == 'pending' and after['coveringGateC'] == 'certified'):
        raise ValueError('transition disagrees with the saved S3 award or covering claim')
    pending = [saved['originalGeneration'], saved['previousGeneration']]
    for generation in pending:
        for peer in range(3):
            audit(generation, peer, receipt['award'], 'receipt is not yet settled at the selected sink')
    audit(saved['settledGeneration'], 0, edge['award']['acceptingBlock'], 'expected a PFS3 receipt block')
    return dict(generation=saved['settledGeneration'], matchingPeers=list(range(3)),
                journalWalks=[r['journalWalk'] for r in rows], transition=ledger(rows[0]),
                allocatedScratchSstBytesByPeer=[r['transition']['allocatedScratchSstBytes'] for r in rows],
                pendingGenerationsCheckedOnAllPeers=pending, nonReceiptRejected=True, sourceDbFileSizesAndMtimesUnchanged=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('snapshots', type=Path)
    parser.add_argument('scratch', type=Path, help='existing temporary directory for the empty fixture database')
    args = parser.parse_args()
    print(json.dumps(check(args.binary.resolve(), args.snapshots.resolve(), args.scratch), indent=2))

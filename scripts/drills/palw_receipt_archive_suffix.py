"""Check a recorded native award and worker settlement without running a node or advancing DAA."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time

from protected_claim_observation import require
from protected_registration_workflow import write_new

EVIDENCE = Path(__file__).resolve().parents[2] / 'docs/evidence/palw/studio-winning-receipt-2026-11-20'


def verify(archive, validator):
    witness = json.loads((EVIDENCE / 'tn1-native-settlement.json').read_bytes())
    payment = json.loads((EVIDENCE / 'worker-utxo-acceptance.json').read_bytes())
    before, after = witness['before'], witness['after']
    require(archive.stat().st_size <= 64 << 20, 'archive exceeds the fixture bound')
    actual = hashlib.sha256(archive.read_bytes()).hexdigest()
    require(actual == witness['extendedArchiveSha256'], 'archive differs from the recorded winning history')
    points = dict(claim=after['claim'], receipt=after['receipt'], child=after['child'], accepting=after['workerAcceptingBlock'],
                  anchor=after['settlementAnchor']['block'], tip=after['tip'])
    began = time.monotonic()
    with tempfile.TemporaryFile() as suffix, subprocess.Popen(['zstd', '-dc', str(archive)], stdout=subprocess.PIPE) as source:
        meta = json.loads(source.stdout.readline())
        require(all(meta[k] == points[k] for k in ('claim', 'receipt', 'child', 'tip'))
                and meta['settlement_anchor'] == after['settlementAnchor']['claim'], 'archive names another award')
        suffix.write(json.dumps(points).encode() + b'\n')
        for line in source.stdout:
            if int(json.loads(line)['header']['daaScore']) >= after['receiptDaa'] - 1:
                suffix.write(line)
        require(source.wait() == 0, 'could not read complete archive')
        suffix.seek(0)
        native = subprocess.run([str(validator.resolve(strict=True))], stdin=suffix, capture_output=True, timeout=90)
        require(native.returncode == 0, f'native receipt suffix refused: {native.stderr[:500]!r}')
        decoded = json.loads(native.stdout)
    for key in ('claim', 'receipt', 'child', 'receiptDaa', 'childDaa', 'quantum', 'coinbaseTx', 'coinbaseAmount',
                'outputIndex', 'workerAcceptingBlock', 'workerAcceptedDaa'):
        require(decoded[key] == before[key] == after[key], f'{key} changed across native settlement')
    require(payment['isCoinbase'] and payment['coinbaseTx'] == decoded['coinbaseTx']
            and payment['outputIndex'] == decoded['outputIndex'] and payment['amount'] == decoded['coinbaseAmount']
            and payment['acceptingBlock'] == decoded['workerAcceptingBlock'] and payment['utxoAcceptingDaa'] == decoded['workerAcceptedDaa'],
            'persisted native UTXO and signed history disagree')
    early, final = before['workerSettlement'], after['workerSettlement']
    require(not early['settled'] and final['settled'] and final['depth'] > 0
            and decoded['anchorDaa'] == after['settlementAnchor']['acceptedDaa'] >= decoded['workerAcceptedDaa']
            and final['safeFrontierDaa'] >= decoded['workerAcceptedDaa'] and final['safeFrontierBlock'] == decoded['anchor']
            and final['sinkDaa'] == decoded['tipDaa'], 'recorded native anchor fails to cover the paid outpoint')
    return dict(mode='recorded T-N1 native fixture suffix', archiveSha256=actual, decoded=decoded, nativeExit=native.returncode,
                nativeWorkerUtxo=payment, recordedBefore=early, recordedAfter=final, gateCRequired=after['gateCRequired'],
                elapsedSeconds=round(time.monotonic()-began, 3))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--archive', type=Path, required=True)
    parser.add_argument('--validator', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    result = verify(args.archive, args.validator)
    write_new(args.output, result)
    print(result['decoded']['receipt'], result['decoded']['coinbaseAmount'], result['elapsedSeconds'])

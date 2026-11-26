"""Measure lossless archival of sealed S3 WAL files, without opening the node databases."""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile

from measure_s3_generation_growth import EVIDENCE
from palw_devnet_storage import category, private_extent_reader


def sha256(stream):
    digest = hashlib.sha256()
    for chunk in iter(lambda: stream.read(1 << 20), b''):
        digest.update(chunk)
    return digest.hexdigest()


def round_trip(source, frame, expected):
    # Store only one compressed frame at a time. Verify the decoder output against
    # the saved snapshot inventory before charging a frame to the archive.
    subprocess.run(['zstd', '-q', '-3', '-T1', '-o', frame, '--', source], check=True)
    with subprocess.Popen(['zstd', '-qdc', '--', frame], stdout=subprocess.PIPE) as decoder:
        recovered = sha256(decoder.stdout)
        if decoder.wait() or recovered != expected:
            raise ValueError(f'WAL round trip differs: {source}')
    size = frame.stat().st_size
    frame.unlink()
    return size


def measure(pool, scratch):
    cold = json.loads((EVIDENCE / 's3-cold-award-settlement.json').read_bytes())
    settled = json.loads((EVIDENCE / 's3-settled-8703.json').read_bytes())
    generations = [(g['generationDaa'], g['generation']) for g in cold['generations']]
    generations.append((settled['cold']['award']['sinkDaa'], settled['settledGeneration']))
    if [daa for daa, _ in generations] != [8602, 8667, 8703]:
        raise ValueError('unexpected saved S3 checkpoints')
    frames = {}
    rows = []
    private_bytes = private_extent_reader()
    with tempfile.TemporaryDirectory(dir=scratch) as tmp:
        for daa, generation in generations:
            image = pool / generation
            records = json.loads((image / 'manifest.json').read_bytes())['files']
            data = image / 'data'
            def fail(error):
                raise error
            names = {str((Path(root) / f).relative_to(data)) for root, _, files in os.walk(data, onerror=fail)
                     for f in files if category((Path(root) / f).relative_to(data)) == 'wal'}
            if names != {name for name in records if category(Path(name)) == 'wal'}:
                raise ValueError(f'WAL inventory differs from saved manifest at {daa}')
            totals = Counter()
            private = 0
            peers = set()
            for name in sorted(names):
                rel = Path(name)
                if rel.is_absolute() or '..' in rel.parts:
                    raise ValueError(f'invalid manifest path: {name}')
                path = image / 'data' / rel
                if path.resolve(strict=True) != path.absolute() or not stat.S_ISREG(path.lstat().st_mode):
                    raise ValueError(f'expected regular WAL: {name}')
                with path.open('rb') as source:
                    digest = sha256(source)
                if digest != records[name]['sha256']:
                    raise ValueError(f'saved WAL differs from manifest: {name}')
                info = path.stat()
                peers.update(part for part in rel.parts if part in ('peer-0', 'peer-1', 'peer-2'))
                if info.st_nlink != 1:
                    raise ValueError(f'WAL has multiple hard links, exclusive attribution requires link accounting: {name}')
                size = private_bytes(path)
                private = None if size is None or private is None else private + size
                totals.update(files=1, logicalBytes=info.st_size, allocatedBytes=info.st_blocks * 512)
                if digest not in frames:
                    if shutil.disk_usage(tmp).free < (12 << 30) + info.st_size * 2 + (1 << 20):
                        raise ValueError('insufficient scratch headroom for one sealed WAL')
                    frames[digest] = round_trip(path, Path(tmp) / 'wal.zst', digest)
                    totals.update(newPayloads=1, newLogicalBytes=info.st_size, newFrameBytes=frames[digest])
                totals.update(independentFrameBytes=frames[digest])
            if len(peers) != 3:
                raise ValueError(f'incomplete WAL peer inventory for DAA {daa}')
            rows.append(dict(daa=daa, generation=generation, filePrivateBytes=private, **totals))
    return dict(codec=subprocess.check_output(['zstd', '--version'], text=True).strip(), level=3,
                scope='Sealed numeric RocksDB WAL files in the saved generation manifests',
                generations=rows, uniqueFrames=len(frames), uniqueFrameBytes=sum(frames.values()))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('snapshot_pool', type=Path)
    parser.add_argument('scratch', type=Path)
    args = parser.parse_args()
    print(json.dumps(measure(args.snapshot_pool.resolve(), args.scratch), indent=2))

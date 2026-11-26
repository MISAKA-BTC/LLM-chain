"""Sample physical allocations of the archival and pruned TCP fixture on a chosen volume."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import time


TEST = 'registered_market_pruned_node_catches_up_over_tcp'


def sample(root):
    by_role = {'archive': 0, 'pruned': 0, 'other': 0}
    logical = dict.fromkeys(by_role, 0)
    breakdown = {role: {} for role in by_role}
    seen = set()
    pruned_generations = {}
    generation_inodes = set()
    unique_generation_bytes = 0
    def walk_error(error):
        if not isinstance(error, FileNotFoundError):
            raise error
    for folder, _, names in os.walk(root, onerror=walk_error):
        parts = Path(folder).relative_to(root).parts
        role_dir = parts[2] if len(parts) >= 3 and parts[0] == 'rusty-kaspa' else ''
        if role_dir in ('archive', 'archive-management', 'src-addresses'):
            role = 'archive'
        elif role_dir in ('pruned', 'pruned-management', 'dst-addresses'):
            role = 'pruned'
        else:
            role = 'other'
        generation = None
        if role_dir == 'pruned' and len(parts) >= 4:
            name = parts[3]
            if name.startswith('consensus-') and name.removeprefix('consensus-').isdigit():
                generation = pruned_generations.setdefault(name, {})
        for name in names:
            try:
                info = (Path(folder) / name).lstat()
            except FileNotFoundError:
                continue  # compaction or fixture teardown
            inode = info.st_dev, info.st_ino
            if not stat.S_ISREG(info.st_mode):
                continue
            if generation is not None:
                generation[inode] = info.st_blocks * 512
                if inode not in generation_inodes:
                    unique_generation_bytes += info.st_blocks * 512
                    generation_inodes.add(inode)
            if inode not in seen:
                allocated = info.st_blocks * 512
                by_role[role] += allocated
                logical[role] += info.st_size
                if name.endswith('.log') and name[:-4].isdigit():
                    kind = 'rocksdbWal'
                elif name.endswith(('.sst', '.ldb')):
                    kind = 'rocksdbTable'
                else:
                    kind = 'otherFiles'
                totals = breakdown[role].setdefault(kind, [0, 0])
                totals[0] += info.st_size
                totals[1] += allocated
                seen.add(inode)
    generations = {name: sum(files.values()) for name, files in pruned_generations.items()}
    return by_role, logical, breakdown, generations, unique_generation_bytes


def measure(binary, parent):
    with binary.open('rb') as stream:
        digest = hashlib.file_digest(stream, 'sha256').hexdigest()
    with tempfile.TemporaryDirectory(dir=parent) as temp:
        root = Path(temp)
        log = root / 'fixture.log'
        samples = []
        at_peak = {}
        overlap_peak = None
        with log.open('xb') as stream:
            start = time.monotonic()
            free = shutil.disk_usage(root).free
            worker = subprocess.Popen([binary, TEST, '--nocapture', '--test-threads=1'],
                                      stdout=stream, stderr=subprocess.STDOUT,
                                      env=dict(os.environ, TMPDIR=temp, RUST_MIN_STACK='67108864'))
            try:
                while worker.poll() is None:
                    elapsed = time.monotonic() - start
                    if elapsed > 90:
                        raise TimeoutError(TEST)
                    allocated, logical, breakdown, generations, unique_bytes = sample(root)
                    if sum(size > 0 for size in generations.values()) >= 2 and (
                        overlap_peak is None or unique_bytes > overlap_peak['uniqueAllocatedBytes']
                    ):
                        overlap_peak = dict(seconds=round(elapsed, 3), uniqueAllocatedBytes=unique_bytes,
                                            byDirectory=generations)
                    for role, size in allocated.items():
                        if role not in at_peak or size > at_peak[role]['allocatedBytes']:
                            at_peak[role] = dict(seconds=round(elapsed, 3), allocatedBytes=size,
                                                 logicalBytes=logical[role], files=breakdown[role])
                    samples.append(dict(seconds=round(elapsed, 3), **allocated))
                    time.sleep(0.05)
            finally:
                if worker.poll() is None:
                    worker.kill()
                worker.wait()
        output = log.read_text()
        comparisons = [line for line in output.splitlines() if line.startswith('market TCP tip=')]
        if worker.returncode or '1 passed; 0 failed' not in output or len(comparisons) < 5:
            raise RuntimeError(output[-4000:])
        peaks = {role: max(row[role] for row in samples) for role in ('archive', 'pruned', 'other')}
        if not peaks['archive'] or not peaks['pruned']:
            raise RuntimeError('missed node directories during sampling')
        return dict(test=TEST, binarySha256=digest, freeBytesAtStart=free,
                    sampledPeakAllocatedBytes=peaks,
                    sampledCombinedPeakBytes=max(sum(row[r] for r in peaks) for row in samples),
                    categoryByteOrder=['logical', 'allocated'], atRoleAllocationPeak=at_peak,
                    sampledPrunedGenerationOverlapPeak=overlap_peak,
                    comparisons=comparisons, samples=samples)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('scratch_parent', type=Path)
    args = parser.parse_args()
    print(json.dumps(measure(args.binary.resolve(strict=True), args.scratch_parent.resolve(strict=True)), indent=2))

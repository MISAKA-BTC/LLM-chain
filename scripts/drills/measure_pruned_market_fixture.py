"""Sample physical allocations of the archival and pruned TCP fixture on a chosen volume."""
import argparse
from contextlib import ExitStack
import json
import os
import re
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import time


from palw_devnet_storage import private_extent_reader
from palw_devnet_volume import volume_writer
from paid_profiles import PAID_FAST
from pruned_launch_handoff import check_late_opening, prepare_handoff
from rfc12_acceptance_observe import sha256_file

TEST = 'registered_market_pruned_node_catches_up_over_tcp'
RETIREMENT_TEST = 'common_model_registration_creates_one_market_without_measurement'
REQUIRED_ASSETS = {
    'legacyMarket', 'moe3Market', 'positionBalance', 'permanentLp', 'registrantLot', 'miningLot',
    'panelLot', 'gateCLot', 'modelRetirement', 'courtCollection', 'outstandingReceipt',
}


FAST_PAID_ASSETS = REQUIRED_ASSETS - {'legacyMarket', 'gateCLot', 'courtCollection'}


def required_assets(profile):
    return FAST_PAID_ASSETS if profile == PAID_FAST else REQUIRED_ASSETS


def sample(root, private_bytes):
    by_role = {'archive': 0, 'pruned': 0, 'other': 0}
    logical = dict.fromkeys(by_role, 0)
    breakdown = {role: {} for role in by_role}
    category_private = {role: {} for role in by_role}
    private = dict.fromkeys(by_role, 0)
    seen = set()
    combined_allocated = 0
    role_inodes = {role: set() for role in by_role}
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
        elif role_dir in ('pruned', 'pruned-2', 'pruned-management', 'dst-addresses'):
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
                seen.add(inode)
                combined_allocated += info.st_blocks * 512
            if inode not in role_inodes[role]:
                role_inodes[role].add(inode)
                exclusive = private_bytes(Path(folder) / name)
                if private[role] is not None:
                    private[role] = None if exclusive is None else private[role] + exclusive
                allocated = info.st_blocks * 512
                by_role[role] += allocated
                logical[role] += info.st_size
                if 'palw-retention' in parts or 'palw-panel' in parts:
                    kind = 'retainedMaterial'
                elif name.endswith('.blob'):
                    kind = 'rocksdbBlob'
                elif name in ('LOG', 'LOG.old') or name.startswith('LOG.old.') or name == 'fixture.log':
                    kind = 'logs'
                elif name.endswith('.log') and name[:-4].isdigit():
                    kind = 'rocksdbWal'
                elif name.endswith(('.sst', '.ldb')):
                    kind = 'rocksdbTable'
                else:
                    kind = 'otherFiles'
                previous = category_private[role].get(kind, 0)
                category_private[role][kind] = None if previous is None or exclusive is None else previous + exclusive
                totals = breakdown[role].setdefault(kind, [0, 0])
                totals[0] += info.st_size
                totals[1] += allocated
    generations = {name: sum(files.values()) for name, files in pruned_generations.items()}
    return by_role, logical, breakdown, generations, unique_generation_bytes, private, combined_allocated, category_private


def update_category_peaks(peaks, breakdown):
    for role, categories in breakdown.items():
        for kind, (logical, allocated) in categories.items():
            previous = peaks.setdefault(role, {}).setdefault(kind, [0, 0])
            previous[0] = max(previous[0], logical)
            previous[1] = max(previous[1], allocated)


def observe_material_reclaim(before, after, phase):
    def retained(edge):
        allocated = edge['files']['pruned'].get('retainedMaterial', [0, 0])[1]
        private = edge['categoryFilePrivateBytes']['pruned'].get('retainedMaterial', 0)
        return allocated, private

    allocated_before, private_before = retained(before)
    allocated_after, private_after = retained(after)
    released = allocated_before - allocated_after
    private_released = None if private_before is None or private_after is None else private_before - private_after
    phase.update(retainedMaterialAllocationReleasedBytes=released, retainedMaterialPrivateReleasedBytes=private_released)
    # APFS may drop the cloned file's allocation while another process frees
    # unrelated space. When exclusivity is known, require its loss as well.
    return released > 0 and phase['volumeFreeChangeBytes'] > 0 and (private_released is None or private_released > 0)


def paid_capture_paths(materials, growth):
    paths = [p.absolute() for p in materials]
    if len(paths) != 2 or paths[0].name == paths[1].name:
        raise ValueError('expected two distinct paid claim materials')
    total = 0
    for path in paths:
        if not re.fullmatch(r'[a-f0-9]{128}\.material', path.name) or not stat.S_ISREG(path.lstat().st_mode):
            raise ValueError(f'invalid paid material file: {path}')
        with path.open('rb') as stream:
            size = os.fstat(stream.fileno()).st_size
            if not 4 < size <= 64 << 20 or stream.read(4) != b'FPC1':
                raise ValueError(f'expected a retained FPC1 capture: {path}')
        total += size
    if total >= growth:
        raise ValueError('paid captures exceed the run growth budget')
    return paths


def measure(binary, parent, floor=12 << 30, growth=256 << 20, fixture='market', handoff=None, timeout=None, retire_model=None, materials=None):
    observed = dict(exitCode=None, minimumFreeBytes=floor, growthBudgetBytes=growth, boundaries={}, samples=[])
    volume = dict(freeBytesAtStart=None, minimumObservedFreeBytes=None, lastObservedFreeBytes=None, peakVolumeUsedIncreaseBytes=None)

    def read_free(path):
        current = shutil.disk_usage(path).free
        if volume['freeBytesAtStart'] is None:
            volume['freeBytesAtStart'] = volume['minimumObservedFreeBytes'] = current
        volume['lastObservedFreeBytes'] = current
        volume['minimumObservedFreeBytes'] = min(volume['minimumObservedFreeBytes'], current)
        volume['peakVolumeUsedIncreaseBytes'] = volume['freeBytesAtStart'] - volume['minimumObservedFreeBytes']
        return current

    try:
        result = _measure(binary, parent, floor, growth, fixture, handoff, timeout, retire_model, materials, observed, read_free)
    except (OSError, ValueError) as error:
        result = dict(observed, error=str(error))
    return dict(result, **volume, measurementExitCode=int('error' in result))


def _measure(binary, parent, floor, growth, fixture, handoff, timeout, retire_model, materials, observed, read_free):
    extension = fixture == 'clone-retirement'
    stopped = fixture in ('stopped', 'clone-retirement')
    economic = fixture == 'retirement' or stopped
    test = {'market': TEST, 'retirement': RETIREMENT_TEST, 'stopped': 'stopped_paid_launch_ledger_pruned_wire',
            'clone-retirement': 'stopped_paid_launch_ledger_pruned_wire'}[fixture]
    operations = ('ibd', 'compaction') if economic and not materials else ('ibd', 'gc', 'compaction')
    timeout = timeout or (3600 if stopped else 90)
    expected = tuple(f'{op}-{edge}' for op in operations for edge in ('start', 'end'))
    observed['test'] = test
    free = read_free(parent)
    digest = sha256_file(binary)
    with ExitStack() as resources:
        observed.update(binarySha256=digest, volumeDevice=parent.stat().st_dev)
        try:
            resources.enter_context(volume_writer(parent, floor, growth, read_free=read_free))
        except (OSError, ValueError) as error:
            return dict(observed, error=str(error))
        temp = resources.enter_context(tempfile.TemporaryDirectory(dir=parent))
        root = Path(temp)
        log = root / 'fixture.log'
        probe = root / 'probe'
        probe.mkdir()
        samples = observed['samples']
        boundaries = observed['boundaries']
        private_bytes = private_extent_reader()
        at_peak = {}
        category_peaks = {}
        phase_category_peaks = {op: {} for op in operations}
        overlap_peak = None
        with log.open('xb') as stream:
            start = time.monotonic()
            available = read_free(root)
            if available < floor + growth:
                return dict(observed, error=f'media run requires {floor + growth} free bytes, observed {available}')
            env = dict(os.environ, TMPDIR=temp, RUST_MIN_STACK='67108864', MISAKA_PRIVATE_MARKET_PROBE=str(probe))
            env.pop('MISAKA_PRIVATE_PAID_MATERIALS', None)
            if materials:
                if fixture != 'stopped':
                    raise ValueError('paid material inputs require the stopped fixture')
                paths = paid_capture_paths(materials, growth)
                manifest = root / 'paid-materials.json'
                manifest.write_text(json.dumps([str(p) for p in paths]))
                env['MISAKA_PRIVATE_PAID_MATERIALS'] = str(manifest)
            env.pop('MISAKA_PRIVATE_RETIRE_AUX_MODEL', None)
            if extension:
                env['MISAKA_PRIVATE_RETIRE_AUX_MODEL'] = retire_model
            if fixture == 'retirement':
                env['MISAKA_PRIVATE_LAUNCH_RETIREMENT_IBD'] = '1'
            elif fixture == 'market':
                env['MISAKA_PRIVATE_MARKET_STORAGE_CAP'] = '1'
            extra = []
            if stopped:
                if not handoff:
                    return dict(observed, error='a stopped paid archival handoff from Step 3 or Step 5 is required')
                try:
                    observed['handoff'] = prepare_handoff(handoff, root, resources, max(floor, free - growth), read_free=read_free)
                except (OSError, ValueError, TypeError) as error:
                    try:
                        read_free(root)  # A failed copy can consume space before scratch teardown.
                    except OSError as probe_error:
                        observed['finalVolumeReadError'] = str(probe_error)
                    return dict(observed, error=str(error))
                extra.append('--ignored')
            worker = subprocess.Popen([binary, test, *extra, '--nocapture', '--test-threads=1'],
                                      stdout=stream, stderr=subprocess.STDOUT,
                                      env=env)
            failure = None
            try:
                while worker.poll() is None:
                    elapsed = time.monotonic() - start
                    if elapsed > timeout:
                        raise TimeoutError(f'{test} exceeded {timeout} seconds')
                    # Check for a waiting fixture before scanning. A boundary published
                    # during the scan gets a fresh, stationary sample on the next pass.
                    index = len(boundaries)
                    pending = expected[index] if index < len(expected) else None
                    waiting = pending is not None and (probe / f'{pending}.ready').is_file()
                    allocated, logical, breakdown, generations, unique_bytes, private, combined_allocated, category_private = sample(root, private_bytes)
                    update_category_peaks(category_peaks, breakdown)
                    if pending and (pending.endswith('-end') or waiting):
                        update_category_peaks(phase_category_peaks[pending.split('-')[0]], breakdown)
                    volume_free = read_free(root)
                    if sum(size > 0 for size in generations.values()) >= 2 and (
                        overlap_peak is None or unique_bytes > overlap_peak['uniqueAllocatedBytes']
                    ):
                        overlap_peak = dict(seconds=round(elapsed, 3), uniqueAllocatedBytes=unique_bytes,
                                            byDirectory=generations)
                    for role, size in allocated.items():
                        if role not in at_peak or size > at_peak[role]['allocatedBytes']:
                            at_peak[role] = dict(seconds=round(elapsed, 3), allocatedBytes=size,
                                                 logicalBytes=logical[role], files=breakdown[role])
                    row = dict(seconds=round(elapsed, 3), volumeFreeBytes=volume_free, uniqueAllocatedBytes=combined_allocated, **allocated)
                    samples.append(row)
                    if volume_free < floor or free - volume_free >= growth:
                        observed['budgetStopFreeBytes'] = volume_free
                        raise RuntimeError(f'media run exceeded its disk budget at {volume_free} free bytes')
                    if waiting:
                        boundaries[pending] = dict(sampleIndex=len(samples) - 1, volumeFreeBytes=volume_free,
                                                   logicalBytes=logical, inodeAllocatedBytes=allocated,
                                                   filePrivateBytes=private, files=breakdown,
                                                   categoryFilePrivateBytes=category_private,
                                                   prunedGenerations=generations)
                        (probe / f'{pending}.sampled').touch(exist_ok=False)
                    time.sleep(0.05)
            except (OSError, ValueError, RuntimeError, TimeoutError) as error:
                failure = str(error)
            finally:
                if worker.poll() is None:
                    worker.kill()
                observed['exitCode'] = worker.wait()
                # The fixture can terminate between samples. Read again before deleting scratch.
                try:
                    final_free = read_free(root)
                    if not failure and (final_free < floor or free - final_free >= growth):
                        observed['budgetStopFreeBytes'] = final_free
                        failure = f'media run exceeded its disk budget at {final_free} free bytes'
                except OSError as error:
                    failure = failure or str(error)
        output = log.read_text(errors='replace')
        observed.update(exitCode=worker.returncode, durationSeconds=round(time.monotonic() - start, 3))
        prefix = 'launch economy ' if economic else 'market comparison '
        if failure or worker.returncode:
            # A later budget stop, timeout or assertion must not discard the
            # checkpoints already emitted. The last record can be torn by SIGKILL.
            partial = []
            for line in output.splitlines():
                if line.startswith(prefix):
                    try:
                        point = json.loads(line[len(prefix):])
                    except ValueError:
                        continue
                    if isinstance(point, dict):
                        partial.append(point)
            return dict(observed, error=failure or 'fixture failed', partialCheckpoints=partial, logTail=output[-4000:])
        comparisons = [line for line in output.splitlines() if line.startswith('market TCP tip=')]
        if '1 passed; 0 failed' not in output or (fixture == 'market' and len(comparisons) != 5):
            return dict(observed, error='fixture failed or expected comparisons missing', logTail=output[-4000:])
        try:
            checkpoints = [json.loads(line.removeprefix(prefix)) for line in output.splitlines() if line.startswith(prefix)]
        except ValueError as error:
            return dict(observed, error=f'malformed fixture evidence: {error}', logTail=output[-4000:])
        if not all(isinstance(point, dict) for point in checkpoints):
            return dict(observed, error='fixture returned a non-object checkpoint', checkpoints=checkpoints)
        if economic:
            if [point.get('stage') for point in checkpoints] != ['fresh-ibd', 'cold-reopen', 'rollback', 'reapply']:
                return dict(observed, error='missing accepted economic transition, cold reopen or fork checkpoints', checkpoints=checkpoints)
        else:
            stages = ('ibd', 'branch-a', 'branch-b', 'branch-a-reapplied', 'cold-reopen')
            if len(checkpoints) != len(stages):
                return dict(observed, error='missing or extra market checkpoint', checkpoints=checkpoints)
            for checkpoint, stage in zip(checkpoints, stages):
                checkpoint['stage'] = stage
        if not samples:
            return dict(observed, error='fixture finished without any volume sample', checkpoints=checkpoints)
        peaks = {role: max(row[role] for row in samples) for role in ('archive', 'pruned', 'other')}
        if not peaks['archive'] or not peaks['pruned']:
            return dict(observed, error='missed node directories during sampling', checkpoints=checkpoints)
        if tuple(boundaries) != expected:
            return dict(observed, error=f'missing media observation boundaries: {set(expected) - boundaries.keys()}', checkpoints=checkpoints)
        # The rollback can legitimately remove the tested record. All positive
        # classes must coexist on A, on cold reopen, and again after reapply.
        assets = required_assets(observed.get('handoff', {}).get('profile'))
        missing_assets = {}
        if economic:
            for point in checkpoints:
                stage = point['stage']
                if stage == 'rollback':
                    continue
                inventory = point.get('inventory')
                if not isinstance(inventory, dict):
                    return dict(observed, error=f'{stage} has no economic inventory', checkpoints=checkpoints)
                missing_assets[stage] = sorted(asset for asset in assets
                                              if type(inventory.get(asset)) is not int or inventory[asset] <= 0)
        if stopped and not extension:
            for point in checkpoints:
                obligations = point.get('retention') or {}
                if (type(obligations.get('heldClaims')) is not int or obligations['heldClaims'] < 0
                        or not re.fullmatch('[0-9a-f]{128}', str(obligations.get('decisionsSha3_512', '')))):
                    return dict(observed, error='missing authoritative retention decisions at ' + point['stage'])
                if point['stage'] != 'rollback' and not obligations['heldClaims']:
                    missing_assets[point['stage']].append('heldMaterialObligation')
        same_ledger = economic and not any(missing_assets.values())
        phases = {}
        for phase in operations:
            before, after = (boundaries[f'{phase}-{edge}'] for edge in ('start', 'end'))
            window = samples[before['sampleIndex']:after['sampleIndex'] + 1]
            phases[phase] = dict(
                categorySampledPeaks=phase_category_peaks[phase],
                categoryChange={role: {kind: [end - start for start, end in zip(
                    before['files'][role].get(kind, [0, 0]), after['files'][role].get(kind, [0, 0]))]
                    for kind in sorted(before['files'][role].keys() | after['files'][role].keys())}
                    for role in after['files']},
                volumeFreeChangeBytes=after['volumeFreeBytes'] - before['volumeFreeBytes'],
                peakVolumeUsedIncreaseBytes=before['volumeFreeBytes'] - min(row['volumeFreeBytes'] for row in window),
                sampledPrunedPeakAllocatedBytes=max(row['pruned'] for row in window),
                prunedAllocatedChangeBytes=after['inodeAllocatedBytes']['pruned'] - before['inodeAllocatedBytes']['pruned'])
        physical_reclaim = None
        if 'gc' in phases:
            physical_reclaim = observe_material_reclaim(boundaries['gc-start'], boundaries['gc-end'], phases['gc'])
        source_evidence = award_rollback = paid_gc = None
        if stopped:
            try:
                (source_evidence,) = [json.loads(line[len('launch source '):]) for line in output.splitlines()
                                      if line.startswith('launch source ')]
                source = observed['handoff']
                if (source_evidence['tip'] != source['sourceTip'] or source_evidence['stateRoot'] != source['sourceRoot']
                        or source_evidence['scratchRetiredModel'] != (retire_model if extension else None)):
                    raise ValueError('source identity differs from handoff')
                pattern = r'^settled award rollback/replay award=([a-f0-9]{128}) originalTip=([a-f0-9]{128}) transitions=([1-9][0-9]*)$'
                (rollback,) = re.findall(pattern, output, re.MULTILINE)
                if rollback[:2] != (source['awardBlock'], source['sourceTip']):
                    raise ValueError('award rollback and replay refer to a different cut')
                award_rollback = dict(award=rollback[0], originalTip=rollback[1], transitions=int(rollback[2]))
                if materials:
                    (paid_gc,) = [json.loads(line[len('paid retention '):]) for line in output.splitlines() if line.startswith('paid retention ')]
                    if (paid_gc['tip'] != source['sourceTip'] or paid_gc['janitorReportedBytes'] <= 0
                            or [x['claim'] for x in paid_gc['inputs']] != [p.stem for p in materials]
                            or [x['retentionOwed'] for x in paid_gc['inputs']] != [True, False]):
                        raise ValueError('retention or GC evidence differs from supplied cut and claims')
                    retained = [json.loads(line[len('paid held capture '):]) for line in output.splitlines() if line.startswith('paid held capture ')]
                    expected_retained = [dict(stage=point['stage'], tip=point['tip'], claim=paid_gc['inputs'][0]['claim'],
                                              sha3_512=paid_gc['inputs'][0]['sha3_512']) for point in checkpoints[1:]]
                    if retained != expected_retained:
                        raise ValueError('held capture did not survive production GC after reopen, rollback and reapplication')
                    paid_gc['heldAfterGc'] = retained
                    prefix = 'paid late evidence '
                    (opening,) = [json.loads(line[len(prefix):]) for line in output.splitlines() if line.startswith(prefix)]
                    check_late_opening(opening, paid_gc['inputs'][0], source['sourceTip'])
                    paid_gc['lateOpening'] = opening
                absent = sorted(key for key in assets if not (
                    type(source_evidence['inventory'].get(key)) is int and source_evidence['inventory'][key] > 0))
                if absent and not extension:
                    missing_assets['stopped-source'] = absent
                    same_ledger = False
            except (KeyError, ValueError, TypeError, AttributeError) as error:
                return dict(observed, error='invalid source ledger evidence: ' + str(error))
        return dict(physicalReclaimObserved=physical_reclaim, test=test, exitCode=worker.returncode, durationSeconds=observed['durationSeconds'], fullEconomicInventory=same_ledger and not extension,
                    requiredEconomicAssets=sorted(assets), stoppedSource=source_evidence, awardRollbackReplay=award_rollback, paidRetentionGc=paid_gc, scratchExtensionInventoryComplete=same_ledger if extension else None, scratchRetiredModel=retire_model if extension else None, missingEconomicAssets=missing_assets, boundaries=boundaries, phases=phases,
                    minimumFreeBytes=floor, growthBudgetBytes=growth, handoff=observed.get('handoff'),
                    allocationProbe=('1 MiB per material file' if fixture == 'market' else None),
                    accounting='physical allocations sampled by inode; volume free includes concurrent activity',
                    binarySha256=digest, freeBytesAtStart=free, volumeDevice=observed['volumeDevice'],
                    sampledPeakAllocatedBytes=peaks,
                    sampledCombinedPeakBytes=max(row['uniqueAllocatedBytes'] for row in samples),
                    categoryByteOrder=['logical', 'allocated'], categorySampledPeaks=category_peaks, atRoleAllocationPeak=at_peak,
                    sampledPrunedGenerationOverlapPeak=overlap_peak,
                    comparisons=comparisons, checkpoints=checkpoints, samples=samples)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    parser.add_argument('scratch_parent', type=Path)
    parser.add_argument('--fixture', choices=('market', 'retirement', 'stopped', 'clone-retirement', 'all'), default='market')
    parser.add_argument('--retire-model', help='disposable model id in the scratch-only v9 retirement fixture')
    parser.add_argument('--paid-materials', type=Path, nargs=2, metavar=('HELD_FPC1', 'EXPIRED_FPC1'),
                        help='measure authentic BASE0 captures from the original paid cut; preserve their real wall-clock ages')
    parser.add_argument('--handoff', type=Path, help='settled Step 3 or Step 5 archival input (see pruned_launch_handoff.py)')
    parser.add_argument('--growth-bytes', type=int, default=256 << 20, help='peak growth allowed on the scratch volume')
    parser.add_argument('--timeout-seconds', type=int, help='wall-clock limit per fixture including normal PoW')
    parser.add_argument('--require-all-assets', action='store_true',
                        help='require all launch asset classes on the same restored and reapplied ledger')
    parser.add_argument('--require-physical-reclaim', action='store_true',
                        help='require both released material allocation and an observed increase in volume free space during GC')
    parser.add_argument('--output', type=Path, help='write complete evidence to a new JSON file')
    args = parser.parse_args()
    if args.paid_materials and (not args.handoff or args.fixture not in ('all', 'stopped')):
        parser.error('--paid-materials requires a stopped archival handoff')
    if args.fixture == 'clone-retirement':
        import re
        if not args.retire_model or not re.fullmatch('[0-9a-f]{128}', args.retire_model) or args.require_all_assets:
            parser.error('clone-retirement requires one disposable model and reports only scratch evidence')
    elif args.retire_model:
        parser.error('--retire-model requires --fixture clone-retirement')
    if (args.fixture in ('stopped', 'clone-retirement') and not args.handoff) or (args.handoff and args.fixture not in ('stopped', 'clone-retirement', 'all')):
        parser.error('--handoff is required for stopped and clone-retirement, and is optional for all')
    if args.growth_bytes <= 0 or (args.timeout_seconds is not None and args.timeout_seconds <= 0):
        parser.error('growth and timeout must be positive')
    if args.require_all_assets and args.fixture == 'market':
        parser.error('--require-all-assets requires an economic transition fixture')
    if args.require_physical_reclaim and not args.paid_materials and args.fixture in ('retirement', 'stopped', 'clone-retirement'):
        parser.error('--require-physical-reclaim requires the market retention fixture')
    runs = {}
    economic_source = 'stopped' if args.handoff else 'retirement'
    for name in (('market', economic_source) if args.fixture == 'all' else (args.fixture,)):
        try:
            runs[name] = measure(args.binary.resolve(), args.scratch_parent.resolve(), growth=args.growth_bytes, fixture=name,
                                 handoff=args.handoff, timeout=args.timeout_seconds, retire_model=args.retire_model,
                                 materials=args.paid_materials if name == 'stopped' else None)
        except (OSError, ValueError) as error:
            runs[name] = dict(test=name, exitCode=None, error=str(error))
        if 'error' in runs[name]:
            break
    if not any('error' in run for run in runs.values()):
        if args.fixture != 'clone-retirement' and (args.require_all_assets or args.handoff) and not runs[economic_source].get('fullEconomicInventory'):
            runs[economic_source]['error'] = 'incomplete economic inventory; see missingEconomicAssets'
        if args.require_physical_reclaim:
            for name in (('market', 'stopped') if args.paid_materials and args.fixture == 'all' else ('stopped',) if args.paid_materials else ('market',)):
                if not runs[name].get('physicalReclaimObserved'):
                    runs[name]['error'] = 'physical space recovery was not observed in the GC window; see boundary measurements'
    for run in runs.values():
        run['measurementExitCode'] = int('error' in run)
    report = runs if args.fixture == 'all' else runs[args.fixture]
    encoded = json.dumps(report, indent=2)
    if args.output:
        with args.output.open('x') as stream:
            stream.write(encoded + '\n')
    else:
        print(encoded)
    for run in runs.values():
        if 'error' in run:
            raise SystemExit(run['error'])

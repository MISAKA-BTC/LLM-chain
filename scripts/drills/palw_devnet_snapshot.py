"""Cold snapshots for a devnet whose native paths are bound to its original home."""
from contextlib import contextmanager
import ctypes
import errno
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import stat
import sys
import uuid

from palw_devnet_run import latest, resume_options, verify_inputs
from protected_claim_observation import hash64, require
from rfc12_acceptance_observe import sha256_file


# Local operator limits on retained generations (including rollback homes).
DEFAULT_MAX_GENERATIONS = 5
DEFAULT_MAX_SNAPSHOT_BYTES = 120 << 30


def logical_bytes(path):
    info = path.lstat()
    if stat.S_ISDIR(info.st_mode):
        return sum(logical_bytes(child) for child in path.iterdir())
    return info.st_size


def generation_budget(store, retiring, max_generations, max_bytes, incoming):
    retained = [path for path in store.iterdir() if path not in retiring]
    count = len(retained) + 1
    if count > max_generations:
        raise ValueError(f'snapshot generation budget exceeded: {count} > {max_generations}')
    projected = sum(logical_bytes(path) for path in retained) + logical_bytes(incoming)
    if projected > max_bytes:
        raise ValueError(f'snapshot logical byte budget exceeded: {projected} > {max_bytes}')


@contextmanager
def lifecycle_lock(home):
    # Stable across replacement of the complete home directory.
    home.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (home.parent / ('.' + home.name + '.lifecycle.lock')).open('a+') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as exc:
            raise ValueError('devnet is running or being restored') from exc
        recover_restore(home)
        recover_snapshot_workspace(home.parent / ('.' + home.name + '.snapshots'))
        yield


def stopped(home, *, verify=True, replacing=False):
    # Older managers only own this inner lock. Check them before copying or moving a home.
    with (home / 'owner.lock').open('a+') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as exc:
            raise ValueError('stop the running devnet before snapshot or restore') from exc
    if (home / 'current').exists():
        outcome = json.loads((latest(home) / 'exit.json').read_bytes())
        # The failed working tree is archived intact by restore. Only the
        # already validated cold image will become the replacement ledger.
        failed_owner_exited = replacing and outcome.get('status') == 'local-failure' and outcome.get('exitCode') == 1
        if not failed_owner_exited and outcome['status'] not in ('stopped', 'receipt-settled', 'ticket-lost', 'receipt-deadline-passed-unspent'):
            raise ValueError('snapshot requires a clean stop')
    config = json.loads((home / 'run.json').read_bytes())
    if verify:
        verify_inputs(home, config)
        marker = latest(home) / 'node-build.json' if (home / 'current').exists() else None
        if marker and marker.exists():
            build = json.loads(marker.read_bytes())
            if sha256_file(build['path']) != build['sha256']:
                raise ValueError('snapshot native executable changed')
    env = json.loads((home / 'environment.json').read_bytes())
    native = json.loads(Path(config['registration']['bootstrap']).read_bytes())
    identity = dict(profile=env['profile'], genesis=native['profile']['genesis'],
                    consensusParamsId=native['profile']['consensusParamsId'], networkDomain=native['networkDomain'])
    if identity['profile'] != 'tfo3' or any(env[k] != v for k,v in identity.items()):
        raise ValueError('snapshot identity does not match native bootstrap')
    return identity


def inventory(tree, original):
    records = {}
    for path in tree.rglob('*'):
        key = str(path.relative_to(tree))
        if path.is_symlink():
            target = os.readlink(path)
            destination = Path(os.path.normpath(original / key / '..' / target))
            if not destination.is_relative_to(original):
                raise ValueError(f'external snapshot symlink: {key}')
            records[key] = dict(link=target)
        elif path.is_file():
            records[key] = dict(sha256=sha256_file(path))
        elif path.is_dir():
            records[key] = dict(directory=True)
        else:
            raise ValueError(f'unsupported snapshot entry: {key}')
    return records


def registration_marker(home, identity):
    run = latest(home)
    config = json.loads((home / 'run.json').read_bytes())
    require(resume_options(run, config) == {'resume_studio': run},
            'registered snapshot requires a completed registration before the first Studio request')
    result = json.loads((run / 'registration-result.json').read_bytes())
    registration = result['registration']
    row = registration['registration']
    peers = json.loads((run / 'tokenizer-registration-three-peer-readback.json').read_bytes())
    require(result['nativeTokenizerRegistered'] is True and row['status'] == 'complete'
            and all(result['chain'][k] == identity[k] for k in ('networkDomain', 'consensusParamsId'))
            and result['chain']['genesisHash'] == identity['genesis'], 'registered snapshot identity mismatch')
    require(len(peers) == len(config['peers']) == 3 and all(
        p['openId'] == registration['openId'] and p['registration'] == row
        and p['acceptedParent'] == peers[0]['acceptedParent']
        and p['acceptedParentRoot'] == peers[0]['acceptedParentRoot'] for p in peers),
        'registered snapshot lacks matching three-peer registration records')
    return dict(registrationId=hash64(row['registrationId']), terminalBlock=hash64(row['terminal']['block']),
                registrationParent=hash64(peers[0]['acceptedParent']['block']),
                registrationParentRoot=hash64(peers[0]['acceptedParentRoot']), peerCount=len(peers))


def check_copy_space(directory, floor, payload=0):
    free = shutil.disk_usage(directory).free
    if free < floor + payload:
        raise ValueError(f'snapshot volume has {free} free bytes; copy needs {payload} bytes above reserve {floor}')


_darwin_libc = ctypes.CDLL(None, use_errno=True) if sys.platform == 'darwin' else None


def darwin_copy_call(function, source, destination, *args):
    if getattr(_darwin_libc, function)(os.fsencode(source), os.fsencode(destination), *args) != 0:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code), destination)


def copy_metadata(source, destination):
    if sys.platform == 'darwin':
        # copyfile.h: ACL | STAT | XATTR | NOFOLLOW_SRC | NOFOLLOW_DST.
        darwin_copy_call('copyfile', source, destination, None, 7 | (1 << 18) | (1 << 19))
    else:
        shutil.copystat(source, destination, follow_symlinks=False)


def clone_regular_file(source, destination):
    if sys.platform == 'darwin':
        # clonefile.h: CLONE_NOFOLLOW | CLONE_ACL. No implicit full-copy fallback.
        darwin_copy_call('clonefile', source, destination, 5)
    elif sys.platform.startswith('linux'):
        with source.open('rb') as src, destination.open('xb') as dst:
            try:
                fcntl.ioctl(dst.fileno(), getattr(fcntl, 'FICLONE', 0x40049409), src.fileno())
            except OSError:
                destination.unlink()
                raise
    else:
        raise OSError(errno.ENOTSUP, 'file cloning unavailable')


def data_extents(src, size):
    offset = 0
    while offset < size:
        if not hasattr(os, 'SEEK_DATA') or not hasattr(os, 'SEEK_HOLE'):
            yield offset, size
            return
        try:
            try:
                start = os.lseek(src.fileno(), offset, os.SEEK_DATA)
            except OSError as exc:
                if exc.errno == errno.ENXIO:  # No data after this offset.
                    return
                raise
            end = os.lseek(src.fileno(), start, os.SEEK_HOLE)
        except OSError as exc:
            if exc.errno in (errno.EINVAL, errno.ENOTSUP, errno.EOPNOTSUPP, errno.ENOTTY, errno.ENOSYS):
                yield offset, size
                return
            raise
        if not offset <= start < end <= size:
            raise ValueError('snapshot source extents changed during copy')
        yield start, end
        offset = end


def copy_file_data(source, target, floor):
    with source.open('rb', buffering=0) as src:
        size = os.fstat(src.fileno()).st_size
        payload = sum(end - start for start, end in data_extents(src, size))
        check_copy_space(target.parent, floor, payload)
        with target.open('xb') as dst:
            dst.truncate(size)
            for start, end in data_extents(src, size):
                src.seek(start)
                dst.seek(start)
                remaining = end - start
                while remaining:
                    chunk = src.read(min(remaining, 1 << 20))
                    if not chunk:
                        raise ValueError('snapshot source shortened during copy')
                    check_copy_space(target.parent, floor, len(chunk))
                    dst.write(chunk)
                    remaining -= len(chunk)


def copy_regular_file(path, target, min_free_bytes):
    check_copy_space(target.parent, min_free_bytes)
    try:
        clone_regular_file(path, target)
    except OSError as error:
        if error.errno not in (errno.ENOTSUP, errno.EOPNOTSUPP, errno.ENOTTY, errno.EXDEV, errno.EINVAL, errno.ENOSYS):
            raise
        copy_file_data(path, target, min_free_bytes)
        copy_metadata(path, target)
    else:
        if sys.platform != 'darwin':
            copy_metadata(path, target)


def copy_stopped_tree(source, destination, *, min_free_bytes=0):
    # Reserve applies to the destination volume. Reflinks cost metadata now;
    # a filesystem without reflinks must be able to afford each full payload.
    _copy_stopped_tree(source, destination, min_free_bytes, {})


def _copy_stopped_tree(source, destination, min_free_bytes, copied_links):
    check_copy_space(destination.parent, min_free_bytes)
    destination.mkdir(mode=0o700)
    for path in source.iterdir():
        target = destination / path.name
        info = path.lstat()
        if stat.S_ISDIR(info.st_mode):
            _copy_stopped_tree(path, target, min_free_bytes, copied_links)
        elif stat.S_ISLNK(info.st_mode):
            target.symlink_to(os.readlink(path))
            copy_metadata(path, target)
        elif stat.S_ISREG(info.st_mode):
            inode = info.st_dev, info.st_ino
            prior = copied_links.get(inode) if info.st_nlink > 1 else None
            if prior is None:
                copy_regular_file(path, target, min_free_bytes)
                if info.st_nlink > 1:
                    copied_links[inode] = target
            else:
                # Link only inside this new destination. A restored writable DB
                # must never acquire a writable alias into a saved generation.
                try:
                    os.link(prior, target)
                except OSError as error:
                    if error.errno not in (errno.ENOTSUP, errno.EOPNOTSUPP, errno.ENOSYS, errno.EPERM, errno.EMLINK, errno.EXDEV):
                        raise
                    copy_regular_file(path, target, min_free_bytes)
        else:
            raise ValueError(f'unsupported snapshot entry: {path}')
        if stat.S_ISREG(info.st_mode):
            sync_path(target)
    copy_metadata(source, destination)
    sync_path(destination)
    check_copy_space(destination, min_free_bytes)


def sync_path(path):
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def rolling_generations(store, home, identity):
    generations = []
    for path in store.iterdir():
        if not re.fullmatch('[0-9a-f]{32}', path.name) or path.is_symlink():
            continue
        # Only generations created explicitly for rotation carry this marker.
        marker = path / 'rolling.json'
        try:
            mode = marker.lstat().st_mode
        except FileNotFoundError:
            continue
        if not stat.S_ISREG(mode):
            raise ValueError(f'invalid rolling marker: {marker}')
        record = json.loads(marker.read_bytes())
        if record['home'] == str(home) and record['identity'] == identity:
            number = record['generation']
            if type(number) is not int or number < 1:
                raise ValueError(f'invalid rolling generation: {marker}')
            generations.append((number, path))
    return sorted(generations)


def recover_snapshot_workspace(store):
    """Discard only an interrupted copy or a generation already detached for retirement."""
    if directory_id(store) is None:
        return
    scratch = store / '.snapshot-work-v1'
    if directory_id(scratch) is None:
        return
    entries = {p.name for p in scratch.iterdir()}
    owner = scratch / 'owner-v1'
    if entries and ('owner-v1' not in entries or not entries <= {'owner-v1', 'image', 'retired', 'rotate.tmp', 'rotate.json'}
                    or directory_id(owner) is None or any(owner.iterdir())):
        raise ValueError(f'unrecognized snapshot workspace: {scratch}')
    # Validate all top-level entries before removing anything. A partially
    # removed payload is still owned after a second interruption.
    payloads = [p for p in (scratch / 'image', scratch / 'retired') if directory_id(p) is not None]
    plan = scratch / 'rotate.json'
    expired = []
    if 'rotate.json' in entries:
        if not stat.S_ISREG(plan.lstat().st_mode):
            raise ValueError('invalid rolling snapshot publication record')
        record = json.loads(plan.read_bytes())
        if not re.fullmatch('[0-9a-f]{32}', record['id']):
            raise ValueError('invalid rolling snapshot identifier')
        published = store / record['id']
        generation_id = directory_id(published)
        if generation_id is not None:
            if generation_id != record['directory'] or 'image' in entries:
                raise ValueError('rolling snapshot publication changed')
            home = Path(record['home'])
            if store != home.parent / ('.' + home.name + '.snapshots'):
                raise ValueError('rolling snapshot home changed')
            generations = rolling_generations(store, home, record['identity'])
            if not generations or generations[-1][1] != published or len({n for n, _ in generations}) != len(generations):
                raise ValueError('ambiguous rolling snapshot order')
            expired = [path for _, path in generations[:-2]]
        elif 'retired' in entries:
            raise ValueError('replacement snapshot missing during retirement')
    elif 'retired' in entries:
        raise ValueError('missing rolling snapshot publication record')
    # Make the replacement and any completed detach durable before reclamation.
    sync_path(store)
    sync_path(scratch)
    for path in payloads:
        shutil.rmtree(path)
    for path in expired:
        retired = scratch / 'retired'
        path.rename(retired)
        sync_path(store)
        sync_path(scratch)
        shutil.rmtree(retired)
    sync_path(scratch)
    for name in ('rotate.tmp', 'rotate.json'):
        (scratch / name).unlink(missing_ok=True)
    sync_path(scratch)
    if 'owner-v1' in entries:
        owner.rmdir()
    scratch.rmdir()
    sync_path(store)


def snapshot(home, *, registered=False, rolling=False, pin_reason=None, min_free_bytes=0,
             max_generations=DEFAULT_MAX_GENERATIONS, max_bytes=DEFAULT_MAX_SNAPSHOT_BYTES):
    identity = stopped(home)
    marker = registration_marker(home, identity) if registered else None
    store = home.parent / ('.' + home.name + '.snapshots')
    store.mkdir(mode=0o700, exist_ok=True)
    directory_id(store)
    sync_path(home.parent)
    check_copy_space(store, min_free_bytes)
    previous = rolling_generations(store, home, identity) if rolling else []
    retiring = {path for _, path in previous[:-1]}
    generation_budget(store, retiring, max_generations, max_bytes, home)
    identifier = uuid.uuid4().hex
    scratch = store / '.snapshot-work-v1'
    scratch.mkdir(mode=0o700)
    try:
        (scratch / 'owner-v1').mkdir(mode=0o700)
        sync_path(scratch)
        sync_path(store)
        work = scratch / 'image'
        work.mkdir(mode=0o700)
        records = inventory(home, home)
        copy_stopped_tree(home, work / 'data', min_free_bytes=min_free_bytes)
        if inventory(work / 'data', home) != records:
            raise ValueError('snapshot copy changed')
        manifest = dict(version=1, home=str(home), identity=identity, files=records)
        if pin_reason:
            manifest['retentionReason'] = pin_reason
        if marker:
            manifest['registration'] = marker
        (work / 'manifest.json').write_text(json.dumps(manifest, sort_keys=True))
        sync_path(work / 'manifest.json')
        if rolling:
            generation = previous[-1][0] + 1 if previous else 1
            (work / 'rolling.json').write_text(json.dumps(dict(generation=generation, home=str(home), identity=identity)))
            sync_path(work / 'rolling.json')
        # Include manifests and rotation metadata in the committed size.
        generation_budget(store, retiring | {scratch}, max_generations, max_bytes, work)
        sync_path(work)
        check_copy_space(store, min_free_bytes)
        if rolling:
            pending = scratch / 'rotate.tmp'
            pending.write_text(json.dumps(dict(id=identifier, directory=directory_id(work), home=str(home), identity=identity)))
            sync_path(pending)
            pending.rename(scratch / 'rotate.json')
            sync_path(scratch)
        work.rename(store / identifier)
        sync_path(store)
        sync_path(scratch)
    finally:
        recover_snapshot_workspace(store)
    result = dict(snapshot=identifier, identity=identity, files=len(records))
    if marker:
        result['registration'] = marker
    return result


def restore_work(home):
    return home.parent / ('.' + home.name + '.restore-pending')


def directory_id(path):
    try:
        entry = path.lstat()
    except FileNotFoundError:
        return None
    if not stat.S_ISDIR(entry.st_mode):
        raise ValueError(f'restore path is not a directory: {path}')
    return [entry.st_dev, entry.st_ino]


def recover_restore(home):
    """Under the lifecycle lock, roll back any swap that did not finish validation."""
    work = restore_work(home)
    if directory_id(work) is None:
        return
    staged = work / 'candidate'
    prepared = work / 'prepared.json'
    owner = work / 'restore-v1'
    contents = {p.name for p in work.iterdir()}
    if contents and (directory_id(owner) is None or not contents <= {'restore-v1', 'candidate', 'preparing.json', 'prepared.json'}):
        raise ValueError(f'unrecognized restore workspace: {work}')
    if prepared.exists():
        record = json.loads(prepared.read_bytes())
        if record['home'] != str(home) or not re.fullmatch('before-restore-[0-9a-f]{32}', record['backup']):
            raise ValueError('invalid pending restore record')
        backup = home.parent / ('.' + home.name + '.snapshots') / record['backup']
        current, saved = directory_id(home), directory_id(backup)
        if saved is not None and saved != record['original']:
            raise ValueError('pending restore backup changed')
        if current == record['candidate']:
            if saved != record['original'] or directory_id(staged) is not None:
                raise ValueError('pending restore lacks the original ledger or staging slot')
            home.rename(staged)
            sync_path(work)
            sync_path(home.parent)
            current = None
        if current is None and saved is not None:
            backup.rename(home)
        elif current != record['original'] or saved is not None:
            raise ValueError('pending restore does not match the original home')
        # A previous recovery may have stopped immediately after its rename.
        sync_path(home.parent)
        sync_path(backup.parent)
        sync_path(work)
        prepared.unlink()
        sync_path(work)
    if directory_id(staged) is not None:
        shutil.rmtree(staged)
    (work / 'preparing.json').unlink(missing_ok=True)
    if owner.exists():
        owner.rmdir()
    work.rmdir()
    sync_path(home.parent)


def check_signing_history(home, files):
    # These native journals are local obligations and survive a ledger rollback.
    def fail(error):
        raise error

    for directory, _, names in os.walk(home, followlinks=False, onerror=fail):
        for name in names:
            if name not in ('validator-state.json', 'validator-state.precommits.json', 'palw-round-last-signed') and not name.endswith('.tb1-exposure'):
                continue
            path = Path(directory) / name
            key = str(path.relative_to(home))
            if not stat.S_ISREG(path.lstat().st_mode) or files.get(key) != dict(sha256=sha256_file(path)):
                raise ValueError(f'restore would replace local signing or exposure history: {key}')


def restore(home, identifier, *, min_free_bytes=0,
            max_generations=DEFAULT_MAX_GENERATIONS, max_bytes=DEFAULT_MAX_SNAPSHOT_BYTES):
    if not re.fullmatch('[0-9a-f]{32}', identifier):
        raise ValueError('invalid snapshot ID')
    store = home.parent / ('.' + home.name + '.snapshots')
    image = store / identifier
    manifest = json.loads((image / 'manifest.json').read_bytes())
    if manifest['version'] != 1 or manifest['home'] != str(home):
        raise ValueError('snapshot belongs to another environment path')
    if home.exists() and stopped(home, verify=False, replacing=True) != manifest['identity']:
        raise ValueError('existing environment has another identity')
    check_copy_space(home.parent, min_free_bytes)
    if home.exists():
        generation_budget(store, set(), max_generations, max_bytes, home)
        check_signing_history(home, manifest['files'])
    data = image / 'data'
    if inventory(data, home) != manifest['files']:
        raise ValueError('snapshot contents changed')
    work = restore_work(home)
    work.mkdir(mode=0o700)
    staged = work / 'candidate'
    original = directory_id(home)
    backup = store / ('before-restore-' + uuid.uuid4().hex)
    try:
        (work / 'restore-v1').mkdir()
        sync_path(work)
        copy_stopped_tree(data, staged, min_free_bytes=min_free_bytes)
        if inventory(staged, home) != manifest['files']:
            raise ValueError('restore copy changed')
        record = dict(home=str(home), original=original, candidate=directory_id(staged), backup=backup.name)
        preparing = work / 'preparing.json'
        preparing.write_text(json.dumps(record))
        sync_path(preparing)
        prepared = work / 'prepared.json'
        preparing.rename(prepared)
        sync_path(work)
        sync_path(home.parent)
        check_copy_space(home.parent, min_free_bytes)
        if original is not None:
            home.rename(backup)
            sync_path(store)
            sync_path(home.parent)
        staged.rename(home)
        sync_path(home.parent)
        sync_path(work)
        if stopped(home) != manifest['identity']:
            raise ValueError('restored native identity differs')
        if 'registration' in manifest and registration_marker(home, manifest['identity']) != manifest['registration']:
            raise ValueError('restored registration differs from the saved native records')
        # The live name, original backup and identity checks are now committed.
        prepared.unlink()
        sync_path(work)
    finally:
        recover_restore(home)
    return dict(snapshot=identifier, restored=str(home), previousHome=str(backup) if original is not None else None,
                identity=manifest['identity'])

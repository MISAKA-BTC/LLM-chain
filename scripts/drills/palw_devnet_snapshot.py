"""Cold snapshots for a devnet whose native paths are bound to its original home."""
from contextlib import contextmanager
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import tempfile
import uuid

from palw_devnet_run import latest, verify_inputs
from rfc12_acceptance_observe import sha256_file


@contextmanager
def lifecycle_lock(home):
    # Stable across replacement of the complete home directory.
    home.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (home.parent / ('.' + home.name + '.lifecycle.lock')).open('a+') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as exc:
            raise ValueError('devnet is running or being restored') from exc
        yield


def stopped(home, *, verify=True):
    # Older managers only own this inner lock. Check them before copying or moving a home.
    with (home / 'owner.lock').open('a+') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as exc:
            raise ValueError('stop the running devnet before snapshot or restore') from exc
    if (home / 'current').exists():
        outcome = json.loads((latest(home) / 'exit.json').read_bytes())
        if outcome['status'] not in ('stopped', 'receipt-settled', 'receipt-deadline-passed-unspent'):
            raise ValueError('snapshot requires a clean stop')
    config = json.loads((home / 'run.json').read_bytes())
    if verify:
        verify_inputs(home, config)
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


def snapshot(home):
    identity = stopped(home)
    store = home.parent / ('.' + home.name + '.snapshots')
    store.mkdir(mode=0o700, exist_ok=True)
    identifier = uuid.uuid4().hex
    with tempfile.TemporaryDirectory(dir=store) as scratch:
        work = Path(scratch) / 'image'
        work.mkdir(mode=0o700)
        records = inventory(home, home)
        shutil.copytree(home, work / 'data', symlinks=True)
        if inventory(work / 'data', home) != records:
            raise ValueError('snapshot copy changed')
        manifest = dict(version=1, home=str(home), identity=identity, files=records)
        (work / 'manifest.json').write_text(json.dumps(manifest, sort_keys=True))
        work.rename(store / identifier)
    return dict(snapshot=identifier, identity=identity, files=len(records))


def restore(home, identifier):
    if not re.fullmatch('[0-9a-f]{32}', identifier):
        raise ValueError('invalid snapshot ID')
    store = home.parent / ('.' + home.name + '.snapshots')
    image = store / identifier
    manifest = json.loads((image / 'manifest.json').read_bytes())
    if manifest['version'] != 1 or manifest['home'] != str(home):
        raise ValueError('snapshot belongs to another environment path')
    if home.exists() and stopped(home, verify=False) != manifest['identity']:
        raise ValueError('existing environment has another identity')
    data = image / 'data'
    if inventory(data, home) != manifest['files']:
        raise ValueError('snapshot contents changed')
    backup = None
    with tempfile.TemporaryDirectory(dir=home.parent) as scratch:
        staged = Path(scratch) / 'restored'
        shutil.copytree(data, staged, symlinks=True)
        if inventory(staged, home) != manifest['files']:
            raise ValueError('restore copy changed')
        if home.exists():
            backup = store / ('before-restore-' + uuid.uuid4().hex)
            home.rename(backup)
        try:
            staged.rename(home)
            if stopped(home) != manifest['identity']:
                raise ValueError('restored native identity differs')
        except BaseException:
            if home.exists():
                home.rename(Path(scratch) / 'failed')
            if backup:
                backup.rename(home)
            raise
    return dict(snapshot=identifier, restored=str(home), previousHome=str(backup) if backup else None,
                identity=manifest['identity'])

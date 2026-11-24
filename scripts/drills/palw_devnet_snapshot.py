"""Cold snapshots for a devnet whose native paths are bound to its original home."""
from contextlib import contextmanager
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import uuid

from palw_devnet_run import latest, resume_options, verify_inputs
from protected_claim_observation import hash64, require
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


def copy_stopped_tree(source, destination):
    # APFS can share the immutable table extents between a checkpoint and the
    # subsequently reopened DB. Both directories remain independently writable.
    if sys.platform == 'darwin':
        subprocess.run(['/bin/cp', '-cRpP', str(source), str(destination)], check=True)
    else:
        shutil.copytree(source, destination, symlinks=True)


def rolling_generations(store, home, identity):
    generations = []
    for path in store.iterdir():
        if not re.fullmatch('[0-9a-f]{32}', path.name) or path.is_symlink():
            continue
        # Only generations created explicitly for rotation carry this marker.
        marker = path / 'rolling.json'
        if not marker.is_file():
            continue
        record = json.loads(marker.read_bytes())
        if record['home'] == str(home) and record['identity'] == identity:
            generations.append((record['generation'], path))
    return sorted(generations)


def snapshot(home, *, registered=False, rolling=False):
    identity = stopped(home)
    marker = registration_marker(home, identity) if registered else None
    store = home.parent / ('.' + home.name + '.snapshots')
    store.mkdir(mode=0o700, exist_ok=True)
    previous = rolling_generations(store, home, identity) if rolling else []
    identifier = uuid.uuid4().hex
    with tempfile.TemporaryDirectory(dir=store) as scratch:
        work = Path(scratch) / 'image'
        work.mkdir(mode=0o700)
        records = inventory(home, home)
        copy_stopped_tree(home, work / 'data')
        if inventory(work / 'data', home) != records:
            raise ValueError('snapshot copy changed')
        manifest = dict(version=1, home=str(home), identity=identity, files=records)
        if marker:
            manifest['registration'] = marker
        (work / 'manifest.json').write_text(json.dumps(manifest, sort_keys=True))
        if rolling:
            generation = previous[-1][0] + 1 if previous else 1
            (work / 'rolling.json').write_text(json.dumps(dict(generation=generation, home=str(home), identity=identity)))
        work.rename(store / identifier)
    # The verified replacement is visible before retiring any generation.
    for _, expired in previous[:-1]:
        shutil.rmtree(expired)
    result = dict(snapshot=identifier, identity=identity, files=len(records))
    if marker:
        result['registration'] = marker
    return result


def restore(home, identifier):
    if not re.fullmatch('[0-9a-f]{32}', identifier):
        raise ValueError('invalid snapshot ID')
    store = home.parent / ('.' + home.name + '.snapshots')
    image = store / identifier
    manifest = json.loads((image / 'manifest.json').read_bytes())
    if manifest['version'] != 1 or manifest['home'] != str(home):
        raise ValueError('snapshot belongs to another environment path')
    if home.exists() and stopped(home, verify=False, replacing=True) != manifest['identity']:
        raise ValueError('existing environment has another identity')
    data = image / 'data'
    if inventory(data, home) != manifest['files']:
        raise ValueError('snapshot contents changed')
    backup = None
    with tempfile.TemporaryDirectory(dir=home.parent) as scratch:
        staged = Path(scratch) / 'restored'
        copy_stopped_tree(data, staged)
        if inventory(staged, home) != manifest['files']:
            raise ValueError('restore copy changed')
        if home.exists():
            backup = store / ('before-restore-' + uuid.uuid4().hex)
            home.rename(backup)
        try:
            staged.rename(home)
            if stopped(home) != manifest['identity']:
                raise ValueError('restored native identity differs')
            if 'registration' in manifest and registration_marker(home, manifest['identity']) != manifest['registration']:
                raise ValueError('restored registration differs from the saved native records')
        except BaseException:
            if home.exists():
                home.rename(Path(scratch) / 'failed')
            if backup:
                backup.rename(home)
            raise
    return dict(snapshot=identifier, restored=str(home), previousHome=str(backup) if backup else None,
                identity=manifest['identity'])

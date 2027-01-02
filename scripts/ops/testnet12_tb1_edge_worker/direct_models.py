"""Immutable local TIR references for the session’s paid classes.

The selected registration and the native TIR reader still have to match the
inventory root. This index neither copies the model nor authorizes a Job.
"""
from hashlib import blake2b, file_digest, sha256
import json
import os
from pathlib import Path
import re
import stat

from paid_model_admission_fleet import BASE, expected_ids
from protected_claim_observation import hash64, require
from testnet12_exec_carriers import network_domain
from testnet12_mad2_payments import canonical, private_directory, retained

MAX_BYTES = 65536
PREFIX = 'resident-models-v1-'


def _path(pin):
    require(type(pin) is dict and set(pin) == {'path', 'sha256'} and type(pin['path']) is str
            and type(pin['sha256']) is str and re.fullmatch('[0-9a-f]{64}', pin['sha256'])
            and pin['sha256'] != '0'*64, 'invalid resident file pin')
    path = Path(pin['path'])
    require(path.is_absolute() and str(path) == pin['path'] and path.resolve(strict=True) == path,
            'expected canonical absolute path without links')
    return path


def _file(pin, *, index=False, check_files=True):
    path = _path(pin)
    require(index == (path.name.startswith(PREFIX) and path.name.endswith('.json')),
            'a resident model index cannot be a TIR')
    before = path.lstat()
    require(stat.S_ISREG(before.st_mode) and before.st_nlink == 1 and before.st_size > 0,
            'missing, linked or empty resident file')
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), 'rb') as f:
        current = os.fstat(f.fileno())
        require(os.path.samestat(current, before) and current.st_ctime_ns == before.st_ctime_ns,
                'resident file changed during open')
        if index:
            require(current.st_size <= MAX_BYTES and current.st_uid == os.geteuid()
                    and not current.st_mode & 0o077, 'unsafe or oversized resident model index')
            raw = f.read(MAX_BYTES+1)
            require(len(raw) == current.st_size and sha256(raw).hexdigest() == pin['sha256'],
                    'different resident index digest')
        elif check_files:
            require(file_digest(f, 'sha256').hexdigest() == pin['sha256'], 'different TIR digest')
        after = path.lstat()
        require(os.path.samestat(current, after) and current.st_ctime_ns == after.st_ctime_ns
                and current.st_size == after.st_size and after.st_nlink == 1 and path.resolve(strict=True) == path,
                'resident file changed during verification')
    return raw if index else (after.st_dev, after.st_ino)


def _inventory(native, service, assets):
    pin = service['pin']
    genesis = hash64(native['genesis'])
    require(all(d.get('network', 'devnet-1') == 'devnet-1' and d.get('genesis', genesis) == genesis
                for d in (native, service, pin)), 'different resident network or Genesis')
    roots = pin['fleetRoots']
    require(type(roots) is dict and type(service['models']) is dict and type(assets) is dict,
            'expected one paid model inventory')
    paid = set(expected_ids(roots, initial=native.get("genesisModels"))) - {BASE}
    require(set(service['models']) == set(assets) == paid
            and len({hash64(root) for root in roots.values()}) == len(paid)+1, 'different paid classes or duplicate inventory')
    if "genesisModels" in native or "genesisModels" in pin:
        initial = native.get("genesisModels")
        require(isinstance(initial, list) and len(initial) == len(paid) and initial == pin.get("genesisModels")
                and {r["model"] for r in initial} == paid
                and len({hash64(r["acceptedModel"]) for r in initial}) == len(paid)
                and pin.get("modelDecisions") == {r["model"]:r["acceptedModel"] for r in initial}
                and all(roots[r["model"]] == r["artifact"]
                        and ("tirSha256" not in r or r["tirSha256"] == assets[r["model"]]["sha256"])
                        and service["models"][r["model"]]["decision"] == r["acceptedModel"] for r in initial),
                "resident classes, decisions or inventory differ from Genesis")
    rows = []
    for model in sorted(paid):
        asset = assets[model]
        require(type(asset) is dict and set(asset) == {'path', 'sha256'}, 'unexpected TIR fields')
        rows.append(dict(classId=model, inventoryRoot=roots[model], **asset))
    return dict(version=1, network=network_domain('devnet-1', genesis).hex(), models=rows)


def _check_assets(rows, check_files):
    require(type(check_files) is bool, 'explicit model check mode required')
    files, digests = set(), set()
    for row in rows:
        identity = _file(dict(path=row['path'], sha256=row['sha256']), check_files=check_files)
        require(identity not in files and row['sha256'] not in digests, 'repeated TIR file or contents')
        files.add(identity)
        digests.add(row['sha256'])


def _pin(root, raw):
    require(0 < len(raw) <= MAX_BYTES, 'oversized resident model index')
    path = root / f'{PREFIX}{blake2b(raw).hexdigest()}.json'
    return dict(path=str(path), sha256=sha256(raw).hexdigest())


def prepare(root, native, service, assets):
    """Hash the original TIR files once and retain only a canonical index."""
    private_directory(root)
    doc = _inventory(native, service, assets)
    raw = canonical(doc)
    pin = _pin(root, raw)
    _check_assets(doc['models'], True)
    retained(Path(pin['path']), raw)
    require(_file(pin, index=True) == raw, 'resident model index not retained')
    return pin


def verify(root, native, service, pin, *, check_files=True):
    """The quick path still checks the index, ownership, paths and file identities."""
    private_directory(root)
    require(_path(pin).parent == root, 'different resident model directory')
    raw = _file(pin, index=True)
    require(pin == _pin(root, raw), 'different resident index location or name')
    doc = json.loads(raw.decode('utf-8'))
    require(type(doc) is dict and type(doc.get('models')) is list and len(doc['models']) == (5 if 'genesisModels' in native else 6),
            'expected all resident models')
    assets = {}
    for row in doc['models']:
        require(type(row) is dict and set(row) == {'classId', 'inventoryRoot', 'path', 'sha256'},
                'unexpected resident model fields')
        assets[hash64(row['classId'])] = dict(path=row['path'], sha256=row['sha256'])
    expected = _inventory(native, service, assets)
    require(raw == canonical(expected), 'different session, inventory or noncanonical model index')
    _check_assets(expected['models'], check_files)
    return expected

"""Provision one testnet-12 seat on its custody host with the installed ML-DSA-87 CLI."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import stat
import subprocess
import tempfile


PURPOSES = ('EXEC', 'PANEL', 'ROLE')
FILES = ('common-signing-87.seed', *(f'common-channel-{p}-87.seed' for p in PURPOSES))
CLI_SHA256 = '4b18344335ce5756d78fe9ce082337ce39125f8ade983915bcbcbb107ace8215'
PUBLIC_VECTOR_SHA256 = '91dc389cfaa01470b7f66eee45a4ae9026d154817c754dfe22298b3fa241ffcd'


def public_key(cli, seed):
    result = subprocess.run([cli, '--network', 'testnet-12', '--output', 'json', 'key', 'pubkey', '--key-stdin'],
                            input=seed.hex().encode() + b'\n', capture_output=True, check=True)
    key = bytes.fromhex(json.loads(result.stdout)['public_key'])
    if len(key) != 2592:
        raise ValueError('unexpected ML-DSA-87 verification key length')
    return key


def commitment(key):
    return hashlib.sha3_512(b'MISAKA/TB1/common-role/channel-key/v2' + key).hexdigest()


def sync_dir(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def provision(cli, custody):
    # Publish the seed set and public manifest together under an exclusive lock.
    import fcntl
    with cli.open('rb') as stream:
        h = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1 << 20), b''):
            h.update(chunk)
    if h.hexdigest() != CLI_SHA256 or hashlib.sha256(public_key(cli, bytes(range(32)))).hexdigest() != PUBLIC_VECTOR_SHA256:
        raise ValueError('unexpected testnet CLI or public key derivation')
    custody.mkdir(mode=0o700, exist_ok=True)
    meta = custody.lstat()
    if not stat.S_ISDIR(meta.st_mode) or meta.st_uid != os.geteuid() or meta.st_mode & 0o077:
        raise ValueError('custody must be an owner-only directory on this host')
    lock = os.open(custody / '.prepare.lock', os.O_CREAT | os.O_NOFOLLOW | os.O_RDWR, 0o600)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX)
        keys = custody / 'common-87-keys'
        if os.path.lexists(keys):
            raise FileExistsError('custody already initialized; inspect the existing public manifest')
        with tempfile.TemporaryDirectory(dir=custody) as staging:
            fresh = Path(staging) / 'common-87-keys'
            fresh.mkdir(mode=0o700)
            seeds = [os.urandom(32) for _ in range(5)]
            if len(set(seeds)) != 5:
                raise ValueError('repeated seed')
            pubs = [public_key(cli, seed) for seed in seeds[:4]]
            if len(set(pubs)) != 4:
                raise ValueError('repeated role key')
            material = dict(algorithm='ML-DSA-87', signingKeyHex=pubs[0].hex(), endpointKey=commitment(pubs[0]),
                            channels=[dict(purpose=p, publicKeyHex=k.hex(), commitment=commitment(k))
                                      for p, k in zip(PURPOSES, pubs[1:])])
            for name, data in zip((*FILES, 'storage.key', 'public.json'),
                                  [*seeds, (json.dumps(material) + '\n').encode()]):
                with os.fdopen(os.open(fresh / name, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), 'wb') as stream:
                    stream.write(data)
                    stream.flush()
                    os.fsync(stream.fileno())
            sync_dir(fresh)
            fresh.rename(keys)
            sync_dir(custody)
        sync_dir(custody.parent)
        return material
    finally:
        os.close(lock)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', required=True, type=Path)
    parser.add_argument('--custody', required=True, type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    print(json.dumps(provision(args.cli, args.custody)))

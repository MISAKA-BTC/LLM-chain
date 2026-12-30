"""Read-only checks for the G5/G6 source handoff, before funding."""
from hashlib import sha256, file_digest
import os
from mmap import mmap, ACCESS_READ
from pathlib import Path
import re
import subprocess
import stat
from tempfile import TemporaryDirectory
from testnet12_tb1_edge_worker import paired_candidate

from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_source import SOURCE_ONLY
from testnet12_tb1_trial_progress import canonical, decode, read
import testnet12_tb1_trial_local as local


PAIR = {local.NODE, 'misaka'}
HELPERS = {'tb1-isolated-split', 'verify-paid-devnet'}


def identify(build, artifacts):
    """Bind the two roles and full build records together, independently of the install path."""
    meta = read(build/'build.json')
    outputs = read(build/'output.json')
    records = decode(outputs)
    names = set(records)
    commit = artifacts['commit']
    require(re.fullmatch('[a-f0-9]{40}',commit) and decode(meta)['pin'] == commit
            and artifacts['directory'] == str(build)
            and names in (PAIR, PAIR | HELPERS)
            and canonical({n: records[n] for n in PAIR}) == canonical(artifacts['outputs']),
            'inconsistent paired build records')
    for name in names - PAIR:
        path, record = build/'bin'/name, records[name]
        require(path.resolve(strict=True) == path and path.is_file() and os.access(path, os.X_OK)
                and path.stat().st_size == record['size'], 'unexpected preparation helper')
        with path.open('rb') as stream:
            require(file_digest(stream,'sha256').hexdigest() == record['sha256'], 'helper digest mismatch')
    return sha256(canonical(dict(commit=commit, build=sha256(meta).hexdigest(),
                                 outputs=sha256(outputs).hexdigest()))).hexdigest()


def verify_tools(build, artifacts, release):
    """Check the complete isolated bundle. This does not authorize a worker."""
    require(set(decode(read(build/'output.json'))) == PAIR | HELPERS
            and identify(build, artifacts) == release, 'unreviewed preparation bundle')


def check(build, artifacts, release):
    """artifacts comes from local.binaries. release is pinned in the independent parent."""
    require(identify(build,artifacts) == release, 'unreviewed node/CLI pair')
    commit = artifacts['commit'].encode()
    for name in ('misaka',local.NODE):
        with (build/'bin'/name).open('rb') as stream, mmap(stream.fileno(),0,access=ACCESS_READ) as data:
            require(data.find(commit) >= 0, 'missing embedded paired revision')
            if name == local.NODE:
                # Clap keeps the long name without "--". This is only an early
                # rejection. The real parser must also accept it on this genesis.
                require(data.find(SOURCE_ONLY[2:].encode()) >= 0, 'missing paired source option')


def _inventory(build):
    folder = build/'bin'
    require(folder.resolve(strict=True)==folder and {p.name for p in folder.iterdir()}==PAIR|HELPERS,
            'unexpected paired binary inventory')
    seen, stamps = set(), {}
    for name in sorted(PAIR|HELPERS):
        path = folder/name
        st = path.lstat()
        identity = (st.st_dev,st.st_ino)
        require(stat.S_ISREG(st.st_mode) and st.st_nlink==1 and identity not in seen
                and not st.st_mode & 0o022 and os.access(path,os.X_OK), 'aliased or writable paired executable')
        seen.add(identity)
        stamps[name] = (*identity,st.st_mode,st.st_size,st.st_mtime_ns,st.st_ctime_ns)
    return stamps


def verify_revisions(build, artifacts, release):
    """Before any genesis or authority, verify the independently reviewed release on disk."""
    return _verify_revisions(build, artifacts, release, paired_candidate)


def _verify_revisions(build, artifacts, release, source):
    before = _inventory(build)
    meta = decode(read(build/'build.json'))
    outputs = decode(read(build/'output.json'))
    require(artifacts['commit']==meta['pin']==source.COMMIT and meta.get('tree')==source.TREE
            and meta.get('lock')==source.LOCK and meta['flags']['RUSTY_KASPA_EXPECTED_COMMIT']==source.COMMIT
            and set(outputs)==PAIR|HELPERS and all(v['embedded'] is True for v in outputs.values()),
            'different paired source tree or incomplete embedded revisions')
    require(identify(build,artifacts)==release and local.binaries(build)==artifacts
            and _inventory(build)==before,'unreviewed paired programs')
    versions = {}
    with TemporaryDirectory() as home:
        root = Path(home).resolve(strict=True)
        for name in sorted(before):
            path = build/'bin'/name
            with path.open('rb') as f, mmap(f.fileno(),0,access=ACCESS_READ) as data:
                require(data.find(source.COMMIT.encode())>=0,'missing embedded revision in '+name)
            require(_inventory(build)==before, 'program changed before version check')
            args = [*(local.node_stack_prefix() if name==local.NODE else []),str(path),'--version']
            result = subprocess.run(args,cwd=root,env=local.environment(root),stdin=subprocess.DEVNULL,
                                    capture_output=True,timeout=45)
            expected = f'{name} {source.VERSION} {source.COMMIT}\n'.encode('ascii')
            require(result.returncode==0 and result.stdout==expected and not result.stderr
                    and not any(root.iterdir()), 'unexpected version or side effects from '+name)
            versions[name]=result.stdout.decode('ascii').rstrip()
    require(_inventory(build)==before and identify(build,artifacts)==release
            and local.binaries(build)==artifacts,'program changed during version check')
    return versions


def probe(root, cfg, native):
    """Exercise the paid parser. Omit --devnet so the native wrapper stops before creating a core."""
    build = Path(cfg['build']['directory'])
    profile = ['devnet-1',str(root/'paid-genesis-v2.borsh'),native['manifestSha256'],str(root/'economics.json')]
    extra = ['--tb1-generation-rules',str(root/'generation.json'),native['tb1Generation']['inputSha256']]
    require(root.is_absolute() and cfg['profile'] == profile and cfg['extra'] == extra
            and all(re.fullmatch('[a-f0-9]{64}',pin) for pin in (profile[2],extra[2])),
            'unexpected paired parser inputs')
    args = [*local.node_stack_prefix(), str(build/'bin'/local.NODE), '--paid-devnet-node',
            *profile, *extra, '--palw-produce', SOURCE_ONLY]
    result = subprocess.run(args, cwd=root, env=local.environment(root), stdin=subprocess.DEVNULL,
                            capture_output=True, timeout=45)
    require(result.returncode == 1 and not result.stdout
            and result.stderr == b'private RFC12 node: paid Devnet requires --devnet\n',
            'paired source parser did not reach paid network guard')

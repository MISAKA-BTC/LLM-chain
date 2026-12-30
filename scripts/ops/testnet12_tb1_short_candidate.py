"""Check the staged P0 binaries and SmolLM2 inputs before creating an isolated session.

No clock activation, genesis, key material, DB, worker or RPC. Uses the same
reviewed source and inspector as the isolated first and paired drivers.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

import testnet12_tb1_paired_build as build
import testnet12_tb1_paired_inputs as inputs
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_source import check_retention
from testnet12_tb1_edge_worker import paired_candidate as Candidate


def _reader(path, expected, stamp):
    st = path.lstat()
    require(st.st_nlink == 1 and not st.st_mode & 0o022 and os.access(path, os.X_OK)
            and inputs.stamp(path) == stamp, 'changed or aliased P0 reader')
    with TemporaryDirectory() as tmp:
        root = Path(tmp).resolve(strict=True)
        result = subprocess.run([path, '--version'], cwd=root, env=build.local.environment(root),
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=45)
        version = f'{expected} {Candidate.VERSION} {Candidate.COMMIT}'
        require(result.returncode == 0 and result.stdout == (version+'\n').encode() and not result.stderr
                and not any(root.iterdir()) and inputs.stamp(path) == stamp, 'unexpected P0 reader revision')
        return version


def verify(root, assets, data_dir):
    require(root.resolve(strict=True) == root and data_dir.resolve(strict=True) == data_dir and data_dir.is_dir(),
            'expected canonical staging and data directories')
    inspector, reader = root/'readers/inspect-paid-job', root/'readers/tb1-ready-fixture'
    require(assets.inspector == inspector and set(inspector.parent.iterdir()) == {inspector, reader},
            'unexpected P0 reader inventory')
    artifacts = build.local.binaries(root)
    versions = build.verify_revisions(root, artifacts, Candidate.RELEASE)
    pins = inputs.PINS
    records = inputs.verify(assets)
    before = inputs.stamp(reader)
    with reader.open('rb') as stream:
        require(build.file_digest(stream, 'sha256').hexdigest() == Candidate.READER, 'different P0 Final reader')
    versions[inspector.name] = _reader(inspector, 'inspect-paid-job native', records['inspector'])
    versions[reader.name] = _reader(reader, reader.name, before)
    require(all(inputs.stamp(getattr(assets, key)) == value for key, value in records.items())
            and build.identify(root, build.local.binaries(root)) == Candidate.RELEASE, 'P0 inputs changed')
    return dict(commit=Candidate.COMMIT, release=Candidate.RELEASE, versions=versions,
                sha256={**pins, 'reader': Candidate.READER}, capacity=check_retention(data_dir),
                sessionStarted=False, signingAuthorized=False)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('root', 'data_dir', 'artifact', 'tokenizer', 'base', 'frame'):
        parser.add_argument(key, type=Path)
    args = parser.parse_args()
    assets = inputs.Assets(args.artifact, args.tokenizer, args.root/'readers/inspect-paid-job', args.base, args.frame)
    print(json.dumps(verify(args.root, assets, args.data_dir), indent=2))

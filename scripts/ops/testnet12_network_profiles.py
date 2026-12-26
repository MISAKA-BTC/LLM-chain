"""RFC-0020. Compare three offline profiles of a pinned, trusted release candidate."""
import argparse
from hashlib import file_digest
import json
from pathlib import Path
import re
from subprocess import run, SubprocessError

from testnet12_mad2_first_preflight import document
from testnet12_public_fence_preflight import require
from testnet12_tb1_g1_adoption import PRIOR
import testnet12_tb1_g1_fence as fence
from testnet12_tb1_g1_fence import RC3_FENCES
from testnet12_tb1_rc3 import PROFILE

RC3 = Path(__file__).resolve().parents[2] / 'consensus/core/src/palw_tb1/common_rebootstrap/g1/rc3.json'
SELECTORS = {
    'misaka-devnet': ['--devnet'],
    'misaka-testnet-12': ['--testnet', '--netsuffix=12', f'--override-params-file={RC3}'],
    'misaka-mainnet': [],
}


def digest(path):
    with path.open('rb') as f:
        return file_digest(f, 'sha256').hexdigest()


def check(reports, commit):
    require(re.fullmatch('[0-9a-f]{40}', commit), 'expected a full source revision')
    require(set(reports) == set(SELECTORS), 'incomplete or unknown network')
    for name, row in reports.items():
        require(row['network'] == name and row['format'] == 'palw-network-v1'
                and row['diagnosticOnly'] is True and row['commit'] == commit
                and row['privateIntegration'] is False and row['privateClock'] is False,
                'wrong selector, binary or build features')
        for field, size in [('genesis', 128), ('params', 64), ('schedule', 64)]:
            value = row[field]
            require(len(value) == size and re.fullmatch('[0-9a-f]+', value) and int(value, 16),
                    'invalid network identity')
        cuts = row['fences']
        require(type(cuts) is list and all(type(x) is int and 0 < x < 2**64-1 for x in cuts)
                and cuts == sorted(set(cuts)), 'invalid fence schedule')
    require(len({r['genesis'] for r in reports.values()}) == 3, 'shared genesis')
    rc = reports['misaka-testnet-12']
    require(all(rc[k] == v for k, v in PRIOR.items()) and tuple(rc['fences']) == RC3_FENCES
            and rc['tb1Generation'] is None, 'different RC3 predecessor')


# This particular node-only release reports the shared library revision
# (null) in inspection mode. Keep the raw report and authenticate the node
# revision separately. No other binary may use this compatibility path.
NODE_ONLY = ('56773740f9cf72dafb69bfb097d681e88bfbaa4917cd326f2e0859efdbabd48f',
             'a8144cc6ac33ce8b4f04fd805e6e1dee8fe7077c')


def node_only_revision(binary, sha, commit, reports):
    require((sha, commit) == NODE_ONLY and all(row['commit'] is None for row in reports),
            'unexpected missing or mixed network revision')
    version = run([binary, '--version'], capture_output=True, timeout=30, check=True).stdout
    require(version.strip() == f'kaspad 1.1.0 {commit}'.encode() and digest(binary) == sha,
            'different node-only executable revision')
    return version.strip().decode()


def inspect(binary, sha, commit):
    binary = binary.resolve(strict=True)
    require(binary.is_file() and digest(binary) == sha and digest(RC3) == PROFILE, 'different binary or overlay')
    # Never invoke a candidate not declaring the offline option.
    help_text = run([binary, '--help'], capture_output=True, timeout=30, check=True).stdout
    require(b'--palw-inspect-network' in help_text, 'candidate lacks inspection mode')
    reports = {}
    for name, args in SELECTORS.items():
        proc = run([binary, '--palw-inspect-network', *args], capture_output=True, timeout=60, check=True)
        reports[name] = document(proc.stdout)
    require(digest(binary) == sha and digest(RC3) == PROFILE, 'inputs changed during inspection')
    evidence = {}
    if any(row['commit'] is None for row in reports.values()):
        evidence['nodeVersion'] = node_only_revision(binary, sha, commit, reports.values())
        check({name: dict(row, commit=commit) for name, row in reports.items()}, commit)
    else:
        check(reports, commit)
    return dict(diagnosticOnly=True, launchAuthorized=False, signingAuthorized=False,
                sha256=sha, commit=commit, profiles=reports, **evidence)



def check_g1(row, prior, commit, rule, release_identity=None):
    """Only one new generation cut is permitted. Never infer support from the version."""
    require(row['network'] == 'misaka-testnet-12' and row['commit'] == commit
            and row['format'] == 'palw-network-v1' and row['diagnosticOnly'] is True
            and row['privateClock'] is False and row['privateIntegration'] is False
            and row['genesis'] == PRIOR['genesis'] and row['tb1Generation'] == rule['successorRule']
            and row['tb1Capacity'] == prior['tb1Capacity'] == fence.g1.tb.ADOPTED_STAGE_POLICY_ID,
            'wrong native G1 profile or capacity')
    require(row['fences'] == [*RC3_FENCES, rule['activationDaa']]
            and all(type(n) is int for n in row['fences']), 'different native G1 activation')
    identity = {k:row[k] for k in PRIOR}
    for field in ('params','schedule'):
        value = row[field]
        require(isinstance(value,str) and re.fullmatch('[0-9a-f]{64}',value) and int(value,16)
                and value != PRIOR[field], 'missing new native identity')
    if release_identity is not None:
        require(identity == release_identity, 'release differs from executable')
    return identity


def rehearse(binary, sha, commit, capture, capture_sha256, *, release=None, release_sha256=None):
    """Inspect the candidate locally. No exported configuration or activation."""
    from hashlib import sha256
    from tempfile import TemporaryDirectory
    from testnet12_tb1_g1_native import release_inputs
    require(sha256(capture).hexdigest() == capture_sha256, 'different service capture')
    require((release is None) == (release_sha256 is None), 'incomplete release pin')
    base = RC3.read_bytes()
    rule = fence.review(document(capture), profile=base)
    merged = fence.canonical({**document(base), **rule['overrideDelta']})
    require(sha256(merged).hexdigest() == rule['canonicalMergedSha256'], 'changed G1 overlay')
    expected = None
    if release is not None:
        expected, _ = release_inputs(base, merged, release, release_sha256, rule['successorRule'])
    binary = binary.resolve(strict=True)
    result = inspect(binary, sha, commit)
    prior = result['profiles']['misaka-testnet-12']
    with TemporaryDirectory() as tmp:
        path = Path(tmp)/'candidate.json'
        path.write_bytes(merged)
        proc = run([binary, '--palw-inspect-network', '--testnet', '--netsuffix=12',
                    f'--override-params-file={path}'], capture_output=True, timeout=60, check=True)
        require(path.read_bytes() == merged and digest(binary) == sha and RC3.read_bytes() == base,
                'inputs changed during G1 inspection')
    row = document(proc.stdout)
    if 'nodeVersion' in result:
        require(node_only_revision(binary, sha, commit, [row]) == result['nodeVersion'],
                'different node-only G1 binary')
        result['rawG1Profile'] = row
        row = dict(row, commit=commit)
    identity = check_g1(row, prior, commit, rule, expected)
    result['tb1Rehearsal'] = dict(captureSha256=capture_sha256, selectedDaa=rule['selectedDaa'],
        diagnosticActivationDaa=rule['activationDaa'], ruleId=rule['successorRule'],
        overlaySha256=rule['canonicalMergedSha256'], identity=identity, releaseSha256=release_sha256,
        releaseIdentityMatched=expected is not None, liveAnchorVerified=False, deploymentAuthorized=False,
        activationConfirmed=False, reservationVerified=False)
    return result


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('binary', type=Path)
    cli.add_argument('--sha256', required=True)
    cli.add_argument('--commit', required=True)
    cli.add_argument('--g1-capture', type=Path)
    cli.add_argument('--capture-sha256')
    cli.add_argument('--g1-release', type=Path)
    cli.add_argument('--release-sha256')
    args = cli.parse_args()
    if ((args.g1_capture is None) != (args.capture_sha256 is None)
            or (args.g1_release is None) != (args.release_sha256 is None)
            or (args.g1_release is not None and args.g1_capture is None)):
        cli.error('G1 needs a pinned service capture and optionally a pinned candidate release')
    try:
        if args.g1_capture is None:
            result = inspect(args.binary, args.sha256, args.commit)
        else:
            result = rehearse(args.binary, args.sha256, args.commit,
                              args.g1_capture.read_bytes(), args.capture_sha256,
                              release=args.g1_release.read_bytes() if args.g1_release else None,
                              release_sha256=args.release_sha256)
        print(json.dumps(result, indent=2))
    except (ValueError, KeyError, TypeError, OSError, SubprocessError) as exc:
        cli.error(str(exc))

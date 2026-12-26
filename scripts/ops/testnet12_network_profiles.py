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
    check(reports, commit)
    return dict(diagnosticOnly=True, launchAuthorized=False, signingAuthorized=False,
                sha256=sha, commit=commit, profiles=reports)


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('binary', type=Path)
    cli.add_argument('--sha256', required=True)
    cli.add_argument('--commit', required=True)
    args = cli.parse_args()
    try:
        print(json.dumps(inspect(args.binary, args.sha256, args.commit), indent=2))
    except (ValueError, KeyError, TypeError, OSError, SubprocessError) as exc:
        cli.error(str(exc))

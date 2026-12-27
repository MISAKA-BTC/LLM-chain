"""Read Cargo's actual isolated test profile. No builds, launches or admission."""
import argparse
import gzip
import json
from pathlib import Path

CORE = 'kaspa_consensus_core'
FEATURES = ['default', 'evm', 'pq-only', 'private-integration-config', 'test-lattice-windows']


def profile_report(rows):
    core = None
    finished = False
    for row in rows:
        if finished:
            raise ValueError('data after build-finished')
        if row['reason'] == 'build-finished':
            if row['success'] is not True:
                raise ValueError('failed build')
            finished = True
        if row['reason'] != 'compiler-artifact' or row['target']['name'] != CORE:
            continue
        if core is not None or row['target']['kind'] != ['lib']:
            raise ValueError('ambiguous consensus library')
        core = row
    if not finished or not core:
        raise ValueError('incomplete Cargo log')
    p = core['profile']
    if (core['features'] != FEATURES or p['debug_assertions'] is not True
            or p['overflow_checks'] is not True or p['test'] is not False):
        raise ValueError('unexpected consensus features or checks')
    return dict(package=core['package_id'], profile=p, features=core['features'],
                measuredSetting=p['opt_level'] == '2' and p['debuginfo'] == 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('events', type=Path)
    path = parser.parse_args().events
    with (gzip.open if path.suffix == '.gz' else open)(path, 'rb') as data:
        result = profile_report(map(json.loads, data))
    print(json.dumps(result))
    return int(not result['measuredSetting'])


if __name__ == '__main__':
    raise SystemExit(main())

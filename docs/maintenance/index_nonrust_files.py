"""List every tracked non-Rust, non-Markdown path. File roles are discovery hints."""
import argparse
from collections import Counter
import csv
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
# Only these individual files received the linked review. Never infer review from a
# directory, filename match, extension or the fact that a runner imported a module.
REVIEW = {
    'fast-ci': (
        '.github/workflows/ci.yaml', 'scripts/ci-gates.sh',
        'scripts/ci/check-palw-mergeset-access.py', 'scripts/ci/test_check_palw_mergeset_access.py',
    ),
    'private-paid-profiles': (
        'scripts/drills/tb1_ready_peers.py', 'scripts/drills/paid_profiles.py',
        'scripts/drills/paid_qf1_bootstrap.py', 'scripts/drills/paid_mature_checkpoint.py',
        'scripts/drills/paid_ordinary_work.py', 'scripts/drills/tests/test_paid_ordinary_work.py',
        'scripts/drills/tests/test_paid_mature_checkpoint.py',
    ),
    'award-and-retention': (
        'scripts/drills/collect_paid_launch_evidence.py', 'scripts/drills/check_moe3_award.py',
        'scripts/drills/tests/test_paid_award_evidence.py', 'scripts/drills/tests/test_paid_live_material_cycles.py',
    ),
    'four-peer-pin-and-isolated-recovery': (
        'scripts/drills/palw_fleet_pin.py', 'scripts/drills/palw_checkpoint_candidate.sh',
        'scripts/drills/palw_isolated_peer_history.py', 'scripts/drills/tests/test_palw_fleet_pin.py',
        'scripts/drills/tests/test_palw_peer_history.py',
    ),
    'historical-fixture': (
        'scripts/drills/g14_tnode_slice.py', 'scripts/drills/misaka-studio-economy-e2e.sh',
        'scripts/drills/misaka-studio-economy-reorg.sh', 'scripts/drills/misaka-palw-model-market-devnet-e2e.sh',
        'scripts/drills/misaka-palw-model-registry-devnet-drill.sh',
        'scripts/drills/misaka-palw-model-registry-devnet-finals.sh',
        'scripts/drills/misaka-palw-model-registry-devnet-faults.sh',
        'scripts/sim/misaka-palw-rfc0017-eligibility-sim.py', 'tests/hf-onboarding/summarize.py',
        'scripts/drills/tests/test_protected_receipt_payout.py',
    ),
}


def discovery_area(path):
    parts = path.parts
    if parts[:2] == ('docs', 'evidence'):
        return 'evidence-tree'
    if parts[0] in ('vendor', 'testing') and 'vendor' in parts:
        return 'vendored'
    if parts[0] == '.github' or parts[:2] == ('scripts', 'ci') or path.name == 'ci-gates.sh':
        return 'ci'
    if parts[0] in ('test', 'tests', 'testing', 'consensus-vectors') or any(
        part in ('fixtures', 'vectors', 'tests', 'corpus', 'testdata', 'goldens') for part in parts[:-1]
    ) or path.name.startswith('test_'):
        return 'test-fixture-vector'
    if parts[0] in ('scripts', 'tools', 'experiments'):
        return 'tools-and-inputs'
    if path.suffix.lower() in ('.toml', '.json', '.yaml', '.yml', '.conf', '.service', '.timer', '.lock', '.example'):
        return 'config-or-data'
    return 'other-tracked'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--summary', action='store_true', help='aggregate by discovery area and review scope')
    args = parser.parse_args()
    raw = subprocess.check_output(['git', 'ls-files', '--cached', '-z'], cwd=ROOT)
    paths = sorted({name.decode('utf-8') for name in raw.split(b'\0') if name})
    reviews = {name: scope for scope, files in REVIEW.items() for name in files}
    missing = reviews.keys() - set(paths)
    if missing:
        parser.error('review references untracked files: ' + ', '.join(sorted(missing)))
    out = csv.writer(sys.stdout, delimiter='\t', lineterminator='\n')
    counts = Counter()
    if not args.summary:
        out.writerow(('path', 'discovery_area', 'review_scope'))
    for name in paths:
        path = Path(name)
        if path.suffix.lower() in ('.md', '.rs'):
            continue
        area = discovery_area(path)
        scope = reviews.get(name, 'index-only')
        counts[area, scope] += 1
        if not args.summary:
            out.writerow((name, area, scope))
    if args.summary:
        out.writerow(('discovery_area', 'review_scope', 'tracked_files'))
        out.writerows((area, scope, count) for (area, scope), count in sorted(counts.items()))


if __name__ == '__main__':
    main()

"""Compare two completed, supervised node builds. Never run Cargo or start a node."""
import argparse
from collections import Counter
import json
import math
from pathlib import Path
import re


SHARED = {'kaspa_utils', 'kaspa_consensus_core', 'kaspa_consensus'}


def inspect(row):
    context = row['context'].copy()
    tree, consensus = context.pop('tree'), context.pop('consensus_tree')
    binary = row['verified_node']
    if (row['exit_code'] != 0 or row['cargo_success'] is not True or row['invalid_lines']
            or not math.isfinite(row['elapsed_seconds']) or row['elapsed_seconds'] < 0
            or not all(re.fullmatch('[0-9a-f]{40}', value) for value in (row['commit'], tree, consensus))
            or not all(re.fullmatch('[0-9a-f]{64}', context[k]) for k in
                       ('host_sha256', 'probe_sha256', 'cargo_lock', 'flags_sha256'))
            or not all(context[k] for k in ('source', 'target', 'cargo', 'rustc'))
            or not binary['version'].startswith('kaspad ') or binary['version'].split()[-1] != row['commit']
            or not re.fullmatch('[0-9a-f]{64}', binary['sha256'])):
        raise ValueError('incomplete or unsuccessful pinned node report')
    artifacts = row['artifacts']
    if ([a['name'] for a in artifacts if 'bin' in a['kind']] != ['kaspad']
            or not SHARED.issubset(a['name'] for a in artifacts if 'lib' in a['kind'] or 'rlib' in a['kind'])
            or not all(isinstance(a['fresh'], bool) for a in artifacts)):
        raise ValueError('incomplete Cargo graph or unexpected binary')
    graph = Counter((a['package_id'], a['name'], tuple(a['kind'])) for a in artifacts)
    return context, graph


def compare(previous, current):
    if inspect(previous) != inspect(current) or not current['command'] or previous['command'] != current['command']:
        raise ValueError('different build conditions or dependencies')
    same_commit = current['commit'] == previous['commit']
    same_tree, same_consensus = (current['context'][k] == previous['context'][k] for k in ('tree', 'consensus_tree'))
    same_binary = current['verified_node']['sha256'] == previous['verified_node']['sha256']
    rebuilt = [a['name'] for a in current['artifacts'] if not a['fresh']]
    case = current['case']
    if case == 'same-source':
        if not (same_commit and same_tree and same_consensus and same_binary) or rebuilt:
            raise ValueError('expected identical source, binary and full reuse')
    elif case == 'commit-only':
        if same_commit or not same_tree or not same_consensus or same_binary or 'kaspad' not in rebuilt:
            raise ValueError('expected a new node revision with identical source')
        if SHARED.intersection(rebuilt):
            raise ValueError('unexpected shared rebuild on revision change')
    elif case == 'consensus-change':
        if (same_commit or same_tree or same_consensus or same_binary or 'kaspad' not in rebuilt
                or not {'kaspa_consensus_core', 'kaspa_consensus'}.intersection(rebuilt)):
            raise ValueError('expected a changed consensus tree, rebuilt consensus and node')
    else:
        raise ValueError('second report must identify the comparison case')
    return dict(case=case, previous_seconds=previous['elapsed_seconds'], current_seconds=current['elapsed_seconds'],
                rebuilt=rebuilt, shared_reused=sorted(SHARED.difference(rebuilt)))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('previous', type=Path)
    parser.add_argument('current', type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(compare(json.loads(args.previous.read_bytes()), json.loads(args.current.read_bytes()))))
    except (ValueError, TypeError, KeyError, OSError, AttributeError) as exc:
        parser.error(str(exc))

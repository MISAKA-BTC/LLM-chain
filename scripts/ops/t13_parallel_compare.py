"""Compare width 1 and configured maxima within one isolated T13 session.

Usage: python3 scripts/ops/t13_parallel_compare.py serial.json parallel.json
Use the fixed four-node matrix in mainnet_parallel_compare.md with schema
t13-parallel-v1. Both documents pin session (Devnet ledger name), genesis
(Hash64), commit (full Git ID) and binary_sha256. Every run repeats session.
Each node records genesis, commit, binary_sha256 and profile_sha256 from the
observation. Include verification_units, utxo/accounting/deadlines roots
and the DB archival_ibd checkpoint in addition to the original fields.

This checks recorded measurements only. Validate raw evidence and the session
plan separately. A passing width comparison alone cannot certify a Devnet run.
"""
import argparse
import json

if __package__:
    from . import mainnet_parallel_compare as matrix
else:
    import mainnet_parallel_compare as matrix

SCHEMA = 't13-parallel-v1'


def pins(doc):
    matrix.require(doc['schema'] == SCHEMA, 'expected T13 measurement schema')
    session = doc['session']
    matrix.require(type(session) is str and session.strip(), 'missing Devnet session')
    setup = matrix.validate_setup(doc['setup'])
    matrix.require(all(width > 1 for width in setup['parallelism'].values()),
                   'every parallel target requires a width above one')
    identity = dict(genesis=matrix.digest(doc['genesis'], 128),
                    commit=matrix.digest(doc['commit'], 40),
                    binary_sha256=matrix.digest(doc['binary_sha256']),
                    profile_sha256=setup['profile_sha256'])
    matrix.require(identity['commit'] not in (matrix.BASE, matrix.T12_BASE), 'legacy baseline is not a T13 candidate')
    matrix.require(type(doc['runs']) is list, 'runs')
    for i, row in enumerate(doc['runs']):
        matrix.require(row['session'] == session, f'run {i} changed session')
        for name in setup['nodes']:
            node = row['nodes'][name]
            for field, expected in identity.items():
                matrix.require(node[field] == expected, f'run {i} node {name} changed {field}')
    return dict(session=session, **identity)


def evaluate(serial, parallel):
    identity = pins(serial)
    matrix.require(pins(parallel) == identity, 'session, genesis, executable or profile changed between widths')
    matrix.require(serial['setup'] == parallel['setup'], 'measurement setup differs between widths')
    result = matrix.compare_runs(serial, parallel, serial=True, extended=True)
    return dict(result, comparison='t13-width', **identity)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('serial')
    parser.add_argument('parallel')
    args = parser.parse_args()
    try:
        result = evaluate(matrix.load(args.serial), matrix.load(args.parallel))
    except (KeyError, ValueError, TypeError, OSError, RecursionError) as exc:
        result = {'status': 'FAIL', 'invalid_evidence': str(exc)}
    print(json.dumps(result, ensure_ascii=False, allow_nan=False))
    return {'PASS': 0, 'FAIL': 1, 'HOLD': 2}[result['status']]


if __name__ == '__main__':
    raise SystemExit(main())

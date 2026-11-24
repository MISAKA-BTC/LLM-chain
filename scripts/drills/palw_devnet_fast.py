"""Run the native receipt admission and rollback fixtures and retain their output."""
import json
import os
from pathlib import Path
import re
import subprocess
import time

from rfc12_acceptance_observe import sha256_file


def run_fast(root, home, scenario, binary):
    filters = {'award':'palw_fp_admission_v3::tests::', 'reorg':'r6_receipt_pause_row_follows_a_reorg',
               'double-spend':'item_2_quantum_range_and_double_spend'}
    if scenario not in filters:
        raise ValueError(f'unsupported fast scenario: {scenario}')
    prefix = [str(binary.resolve())] if binary else ['cargo','test','-p','kaspa-consensus-core','--lib']
    suffix = [] if binary else ['--']
    argv = [*prefix, filters[scenario], *suffix, '--test-threads=1']
    directory = home.resolve() / 'fast' / f'{scenario}-{time.time_ns()}'
    directory.mkdir(mode=0o700, parents=True)
    log = directory / 'tests.log'
    with log.open('xb') as stream:
        proc = subprocess.run(argv, cwd=root, stdout=stream, stderr=subprocess.STDOUT,
                              env=dict(os.environ, CARGO_TERM_COLOR='never'))
    summary = re.findall(r'^test result: ok\. (\d+) passed; 0 failed;', log.read_text(errors='replace'), re.M)
    code = proc.returncode or (0 if len(summary) == 1 and int(summary[0]) > 0 else 1)
    report = dict(mode='fast', source='native unit fixtures', scenario=scenario, command=argv, passed=summary,
                  processExitCode=proc.returncode, exitCode=code, log=str(log))
    if binary:
        report['binarySha256'] = sha256_file(binary)
    (directory / 'result.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report))
    return code

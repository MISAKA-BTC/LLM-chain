"""Run the native receipt admission and rollback fixtures and retain their output."""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from rfc12_acceptance_observe import sha256_file


def run_fast(root, home, scenario, binary):
    filters = {
        'award': ['palw_fp_admission_v3::tests::'],
        'reject': ['rfc18_a_receipts_wait_for_security_certification_and_count_from_it'],
        'double-spend': ['item_2_quantum_range_and_double_spend'],
        'restart': ['receipt_spend_survives_carriage_reload_and_reverts_on_reorg'],
        'reorg': ['receipt_spend_survives_carriage_reload_and_reverts_on_reorg', 'r6_receipt_pause_row_follows_a_reorg'],
    }
    if scenario not in filters:
        raise ValueError(f'unsupported fast scenario: {scenario}')
    prefix = [str(binary.resolve())] if binary else ['cargo','test','-p','kaspa-consensus-core','--lib']
    suffix = [] if binary else ['--']
    argv = [*prefix, *suffix, *filters[scenario], '--test-threads=1']
    directory = home.resolve() / 'fast' / f'{scenario}-{time.time_ns()}'
    directory.mkdir(mode=0o700, parents=True)
    log = directory / 'tests.log'
    with log.open('xb') as stream:
        proc = subprocess.run(argv, cwd=root, stdout=stream, stderr=subprocess.STDOUT,
                              env=dict(os.environ, CARGO_TERM_COLOR='never'))
    summary = re.findall(r'^test result: ok\. (\d+) passed; 0 failed;', log.read_text(errors='replace'), re.M)
    code = proc.returncode or (0 if len(summary) == 1 and int(summary[0]) >= len(filters[scenario]) else 1)
    report = dict(mode='fast', source='native unit fixtures', scenario=scenario, command=argv, passed=summary,
                  processExitCode=proc.returncode, exitCode=code, log=str(log))
    if binary:
        report['binarySha256'] = sha256_file(binary)
    (directory / 'result.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report))
    return code


def run_saved_draw(root, home, bin_dir):
    evidence = root / 'docs/evidence/palw/studio-main-claim-2026-11-20'
    reader = bin_dir.resolve() / 'examples/protected_studio_draw'
    cmd = [str(reader)] if reader.is_file() else [
        'cargo', 'run', '--locked', '-p', 'kaspa-consensus-core', '--example', 'protected_studio_draw', '--']
    directory = home.resolve() / 'fast' / f'draw-{time.time_ns()}'
    directory.mkdir(mode=0o700, parents=True)
    capture = evidence / 'draw-capture.json'
    output = directory / 'draw.json'
    with tempfile.TemporaryDirectory(dir=directory) as temporary, (directory / 'tests.log').open('xb') as log:
        state = Path(temporary) / 'state.borsh'
        with state.open('xb') as stream:
            code = subprocess.run(['zstd', '-dc', evidence / 'draw-state.borsh.zst'], stdout=stream, stderr=log).returncode
        if code == 0:
            with output.open('xb') as stream:
                code = subprocess.run([*cmd, '--draw', capture, state], cwd=root, stdout=stream, stderr=log).returncode
    expected = json.loads((evidence / 'draw.json').read_bytes())
    matches = code == 0 and json.loads(output.read_bytes()) == expected
    report = dict(mode='fast', scenario='draw', source='saved Studio P200 claim', capture=str(capture),
                  reader=cmd, identicalDraw=matches, processExitCode=code, exitCode=code or int(not matches),
                  draw=str(output))
    (directory / 'result.json').write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps(report))
    return report['exitCode']

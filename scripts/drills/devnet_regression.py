"""Check one pinned regression report for multiple subchecks of the same run."""
from hashlib import sha256
import json
import re

from devnet_verification import evidence_digest, require, text, unique

KIND = 'devnet-regression-v1'


def passed_tests(raw, runner):
    """Recognize complete verbose unittest or Rust libtest logs, skipping no selected test."""
    lines = raw.decode('utf-8').strip().splitlines()
    require(bool(lines), 'empty regression output')
    if runner == 'unittest':
        pattern = r'\S+ \(([^()]+)\) \.\.\. (.*)'
        summaries = [m for line in lines if (m := re.fullmatch(r'Ran (\d+) tests? in .+s',line))]
        require(len(summaries) == 1 and lines[-1] == 'OK', 'incomplete or nonpassing unittest run')
    elif runner == 'libtest':
        pattern = r'test (\S+) \.\.\. (.*)'
        summaries = [m for line in lines if (m := re.fullmatch(
            r'test result: ok\. (\d+) passed; 0 failed; \d+ ignored; \d+ measured; \d+ filtered out; finished in .+s',line))]
        require(len(summaries) == 1 and lines[-1] == summaries[0][0], 'incomplete or nonpassing Rust test run')
    else:
        raise ValueError('unknown regression log format')
    names, pending = [], None
    for line in lines:
        match = re.fullmatch(pattern,line)
        if match:
            require(pending is None, 'overlapping test output')
            name, result = match.groups()
            if result == 'ok':
                names.append(name)
            elif runner != 'libtest' or not (result == 'ignored' or result.startswith('ignored,')):
                # Verbose unittest and serial libtest --nocapture may
                # interleave application output before the runner's ok.
                pending = name
        elif line == 'ok':
            require(pending is not None, 'unattributed test result')
            names.append(pending)
            pending = None
    require(pending is None, 'missing test result')
    require(0 < len(set(names)) == len(names) == int(summaries[0][1]), 'ambiguous test names or count')
    return set(names)


def verify(root, data, doc, key, sample):
    """The report and unmodified test output must both be in this row's source inventory."""
    pins = {s['path']:s['sha256'] for s in doc['sources']}

    def read(name):
        require(name in pins and evidence_digest(root,name) == pins[name], 'unbound regression evidence')
        raw = (root/name).read_bytes()
        require(sha256(raw).hexdigest() == pins[name], 'changed regression evidence')
        return raw

    name = sample['source']
    report = json.loads(read(name),object_pairs_hook=unique)
    require(report['kind'] == KIND and all(report[k] == data[k] for k in
            ('session','profile','commit','binarySha256')) and report['ledgerSha256'] == data['sourceLedgerSha256']
            and type(report['exitCode']) is int and report['exitCode'] == 0, 'different or failed regression run')
    log = report['log']
    require(log != name and all(event['source'] not in (name,log) for event in doc['signals'].values()
            if event['mode'] == 'live'), 'regression reused for live evidence')
    raw = read(log)
    require(report['logSha256'] == pins[log], 'different test output')
    selected = report['tests'][doc['case']][key]
    require(type(selected) is list and selected and all(text(t) for t in selected)
            and len(set(selected)) == len(selected) and set(selected) <= passed_tests(raw,report['runner']),
            'missing passing regression subcheck')

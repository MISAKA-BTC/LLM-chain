"""Source-only adapters for a new isolated controller. Never edit a consumed session."""
import ast
from pathlib import Path

from testnet12_runtime_imports import REWARD_MODULES

REVIEW = ('paid_autonomous_four', 'testnet12_lifecycle_preflight', 'paid_inference_timing',
          *REWARD_MODULES, 'testnet12_dag_parallel', 'testnet12_dag_miner', 'paid_fleet_slots',
          'testnet12_session_verdict')

GENERATORS = ('testnet12_role_observer', 'testnet12_runtime_imports', 'testnet12_supplier_authority',
              'testnet12_control_profile')
# Offline readers used by the pinned test suite must travel with the control
# scripts even when the native checkout predates those readers.
OFFLINE = ('testnet12_session_capacity.py', 'testnet12_stopped_rewards.py')
DRILLS = tuple(m + '.py' for m in REVIEW + GENERATORS) + OFFLINE + tuple(
    'tests/test_' + m + '.py' for m in (*REVIEW, 'testnet12_funding', 'testnet12_control_profile',
                                       'testnet12_runtime_imports', 'testnet12_session_capacity') if m != 'paid_session_rewards')


def bind_review(policy, workspace):
    """Check ledger before import, then reject cached modules from a different checkout."""
    import importlib
    import sys
    ledger = policy.check_drills()
    root = policy.FIXED_DRILLS
    for name in REVIEW:
        path = root / (name + '.py')
        key = 'scripts/drills/' + path.name
        if (path.resolve(strict=True) != path or key not in ledger['files']
                or policy.digest(path) != ledger['files'][key]):
            raise ValueError('missing or changed review source: ' + name)
        if name in sys.modules and getattr(sys.modules[name], '__file__', None) != str(path):
            raise ValueError('foreign cached review module: ' + name)
    # Unchanged dependencies come from the fixed native checkout.
    for path in (workspace / 'scripts/drills', root):
        sys.path[:] = [str(path)] + [entry for entry in sys.path if entry != str(path)]
    for name in REVIEW:
        module = importlib.import_module(name)
        if module.__file__ != str(root / (name + '.py')):
            raise ValueError('unexpected review import: ' + name)
    from paid_model_settlement import record_award
    if not callable(record_award):
        raise ValueError('missing settlement receipt reader')


def require_mac_stack():
    """The eight-node runner needs this soft limit inherited before Python starts."""
    import resource
    import sys
    if sys.platform == 'darwin' and resource.getrlimit(resource.RLIMIT_STACK)[0] < 65520 * 1024:
        raise ValueError('set ulimit -S -s 65520 in the launching shell before starting the controller')


def check_openssl(workspace):
    """Run the exact checkout helper with the non-secret fixture, before reservation."""
    import hashlib
    import json
    import subprocess
    import sys
    helper = workspace / 'scripts/drills/mac_paid_devnet_genesis.py'
    result = json.loads(subprocess.check_output([sys.executable, '-B', str(helper), '--check-openssl'],
                        stdin=subprocess.DEVNULL, timeout=40))
    openssl = Path(result['executable'])
    if (openssl.resolve(strict=True) != openssl or hashlib.sha256(openssl.read_bytes()).hexdigest() != result['sha256']
            or result['operation'] != 'ML-DSA-87 seed-only DER public key'):
        raise ValueError('unexpected ML-DSA-87 provider')
    return str(openssl)


# Round 31 stopped while deriving the first public key. It has no ledger IDs.
# Keep its entire path retired, including when checking the preparation inputs.
ABORTED_SESSION = 'fresh-eight-cycle-gc-role-round31-55e29f0c2'
ABORTED_RECEIPTS = {
    'control/one-genesis-reservation.json': '7c04b40b2ac6ff8d8449221d8c77357d545036462f892bec5d5fcfe5f8fd778f',
    'control/bootstrap-evidence.json': '29e167a90bfd926e4b61b4a67aa0c2474fc3d24eb3e0b55a893cf4c7e97827d6',
    'execution.log': '83acedf168ba5f377192ebe3069e4269736d8915fe4004eff2f8100daebf034d',
}


def _check_aborted_session(base):
    import hashlib
    import os

    root = base / ABORTED_SESSION
    plan = base / 'plan31'
    for rel, expected in ABORTED_RECEIPTS.items():
        path = plan / rel
        if (path.resolve(strict=True) != path or not path.is_file()
                or hashlib.sha256(path.read_bytes()).hexdigest() != expected):
            raise ValueError('missing or changed pre-genesis failure evidence')
    end = plan / 'execution.exit'
    if end.resolve(strict=True) != end or end.read_bytes() != b'1\n':
        raise ValueError('unconfirmed pre-genesis failure')
    if any(os.path.lexists(plan / 'control' / name) for name in
           ('launch.json', 'launch-evidence.json', 'exit.json', 'staged-code')):
        raise ValueError('unexpected launch evidence for failed preparation')
    nodes = {f'node-{i}' for i in range(1, 9)}
    expected = nodes | {'functional-clock-settings.json', 'genesis-salt', 'genesis-tool',
                        'prepare.py', 'private-entropy', 'review', 'role-schedule.borsh', 'role-terms.borsh'}
    for directory, allowed in [(root, expected), (root / 'review', {'address-tools.json', 'bootstrap-clock-policy.json'}),
                               *((root / node, {'keys'}) for node in nodes)]:
        if (directory.resolve(strict=True) != directory or not directory.is_dir()
                or {p.name for p in directory.iterdir()} - {'.DS_Store'} != allowed
                or any(p.is_symlink() for p in directory.iterdir())):
            raise ValueError('unexpected state in retired pre-genesis session')


def retired_identities(base, retired):
    """Fail closed before reservation and again when comparing the new ledger."""
    import json
    import re

    if not retired or len(set(retired)) != len(retired):
        raise ValueError('missing or duplicate retired session')
    fields = {'genesis': 128, 'premineTxid': 128, 'manifestSha256': 64}
    identities = {field: set() for field in fields}
    for name in retired:
        if not name.startswith('fresh-eight-') or Path(name).name != name:
            raise ValueError('unexpected retired session name')
        if name == ABORTED_SESSION:
            _check_aborted_session(base)
            continue
        path = base / name / 'manifest-summary.json'
        if path.resolve(strict=True) != path or not path.is_file() or path.stat().st_size > 1 << 20:
            raise ValueError('invalid retired session metadata')
        row = json.loads(path.read_bytes())
        for field, width in fields.items():
            value = row.get(field)
            if not isinstance(value, str) or not re.fullmatch('[0-9a-f]{%d}' % width, value) or int(value, 16) == 0:
                raise ValueError('invalid retired ' + field)
            identities[field].add(value)
    return identities


def check_source_pair(repository, native, drill, files):
    """Require fixed Git objects and permit only documentation or drill changes."""
    import hashlib
    import re
    import subprocess
    if not all(re.fullmatch('[0-9a-f]{40}', rev) for rev in (native, drill)):
        raise ValueError('expected full commit identifiers')

    def git(*args):
        return subprocess.check_output(['git', '--no-replace-objects', '-C', str(repository), *args], timeout=30)

    for rev in (native, drill):
        if git('cat-file', '-t', rev).strip() != b'commit':
            raise ValueError('expected commit object')
    for path in git('diff', '--no-renames', '--name-only', '-z', native, drill).split(b'\0'):
        if path and path not in (b'GOALS.md', b'PLANS.md') and not path.startswith((b'scripts/', b'docs/')):
            raise ValueError('candidate changed outside scripts and documentation')
    required = {'scripts/drills/' + m + '.py' for m in REVIEW}
    if not required <= files.keys():
        raise ValueError('incomplete review ledger')
    for name, digest in files.items():
        if (not re.fullmatch(r'scripts/drills/(?:tests/)?[a-zA-Z0-9_]+\.py', name)
                or hashlib.sha256(git('show', drill + ':' + name)).hexdigest() != digest):
            raise ValueError('drill source differs: ' + name)


def stage_control(name, source, *, repository=None):
    """Generate new source only. Caller owns source pins, approvals and all launch conditions."""
    def change(anchor, replacement):
        nonlocal source
        if source.count(anchor) != 1:
            raise ValueError('missing or duplicate control anchor in ' + name)
        source = source.replace(anchor, replacement)
    if name == 'prepare_run.py':
        anchor = '''DRILL_FILES = ("paid_autonomous_four.py", "testnet12_lifecycle_preflight.py",
               "tests/test_paid_autonomous_four.py", "tests/test_testnet12_lifecycle_preflight.py",
               "paid_inference_timing.py", "tests/test_paid_inference_timing.py")'''
        change(anchor, 'DRILL_FILES = ' + repr(DRILLS))
        change('twoClaims=7_153_322_890_026, external=0)',
               'twoClaims=7_153_322_890_026, external=0, dedicatedGenesisFees=5_554_025)')
        change('plan["money"] == old["money"]', 'plan["liability"] == old["liability"] and plan["money"] == old["money"]')
        change('    return ledger', f'''    for module in {GENERATORS!r}:
        path = CONTROL / (module + '.py')
        need(path.resolve(strict=True) == path and digest(path) == ledger["files"]["scripts/drills/" + path.name],
             'control generator changed: ' + module)
    return ledger''')
        change('if filename in ("worker-attach/attach.py", "run_eight_release.py"):',
               'if filename in ("miner-worker-preparation/prepare.py", "worker-attach/attach.py", "run_eight_release.py"):')
    elif name in ('postrun_role.py', 'observe_role.py'):
        change('sys.path.insert(0, str(WORKTREE / "scripts/drills"))',
               'import prepare_run as _profile\nfrom testnet12_control_profile import bind_review\nbind_review(_profile, WORKTREE)')
        if name == 'postrun_role.py':
            anchor = '    launch = read(CONTROL / "launch.json")'
            change('def closure():', 'REQUIRED_SETTLEMENT_POLICY = "two-job-v1"\nREQUIRED_WORKER_WINDOW = "paired-clocks-v1"\n\ndef closure():')
            change(anchor, anchor + '\n    need(launch.get("settlementPolicy") == REQUIRED_SETTLEMENT_POLICY, "launch policy changed")')
            anchor = '    return available, missing'
            change(anchor, '''    if not missing:
        from testnet12_session_verdict import verify_role_history
        verify_role_history(available, SESSION, read, profile)
''' + anchor)
    elif name == 'execute_approved.py':
        change('        execute("complete_capacity_bounds.py")',
               '        from testnet12_control_profile import require_mac_stack\n'
               '        require_mac_stack()\n        execute("complete_capacity_bounds.py")')
        change('roleObserverSha256=observer_sha, reviewPins=review_pins)',
               'roleObserverSha256=observer_sha, reviewPins=review_pins, settlementPolicy="two-job-v1")')
        anchor = '("testnet12_session_verdict.py", "postrun_role.py", "observe_role.py", "prepare_run.py")'
        change(anchor, '(' + anchor + ' + ' + repr(tuple(m + '.py' for m in GENERATORS)) + ')')
        for text in ('        execute("complete_capacity_bounds.py")', '                import testnet12_session_verdict'):
            indent = text[:len(text)-len(text.lstrip())]
            change(text, indent + 'import prepare_run as _profile\n' + indent +
                   'from testnet12_control_profile import bind_review\n' + indent + 'bind_review(_profile, WORKTREE)\n' + text)
        # The dry run can take time. Recheck the sealed packet and both capacity
        # floors before creating the one-shot marker or starting the controller.
        anchor = '        output = SESSION / "review" / "one-shot-output.log"'
        change(anchor, '        execute("launch_check.py", launch, seal)\n' + anchor)
    elif name == 'collect_evidence.py':
        if repository is None or Path(repository).resolve(strict=True) != Path(repository):
            raise ValueError('expected canonical repository for fixed drill objects')
        change('    for rel, sha in ledger["files"].items():\n'
               '        policy.need(policy.digest(WORKTREE / rel) == sha, "candidate drill differs: " + rel)',
               '    from testnet12_control_profile import check_source_pair, stage_control\n'
               f'    check_source_pair(Path({str(repository)!r}), policy.COMMIT, policy.DRILL_SOURCE, ledger["files"])')
        change('"testnet12_supplier_authority.py", "testnet12_session_verdict.py"):',
               '"testnet12_supplier_authority.py", "testnet12_session_verdict.py", "testnet12_control_profile.py"):')
        change('policy.digest(WORKTREE / "scripts/drills" / name)', 'ledger["files"]["scripts/drills/" + name]')
        change('testnet12_role_observer.stage_observer(original.read_text())',
               'stage_control("observe_role.py", testnet12_role_observer.stage_observer(original.read_text()))')
        # Both evidence phases and launch_check.inspect call capacity_report.
        # Always sample again. A previous successful report cannot authorize a start.
        anchor = '    result = capacity_check.report(bounds)'
        change(anchor, anchor + '''
    policy.check_drills()
    current = subprocess.run(
        [sys.executable, "-B", policy.FIXED_DRILLS / "testnet12_session_capacity.py",
         policy.BASE, policy.VERIFICATION / "smol-capacity-01.log"],
        check=True, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, timeout=45)
    historical = json.loads(current.stdout)
    policy.need(historical["candidate"] == policy.COMMIT and historical["bounds"]["belowMinimum"] is False,
                "additional session capacity floor failed or candidate differs")
    result["historicalCapacity"] = historical''')
    elif name == 'prepare_unsigned.py':
        change('    return {read(V / old / "manifest-summary.json")[field] for old in RETIRED}',
               """    import sys
    sys.path.insert(0, str(VERIFICATION / 'control'))
    try:
        from testnet12_control_profile import retired_identities
        return retired_identities(V, RETIRED)[field]
    finally:
        sys.path.pop(0)""")
    elif name == 'bootstrap.py':
        pin = 'record(CONTROL / "prepare_run.py"), record(CONTROL / "connect_role.py"),'
        change(pin, pin + '\n                         ' +
               ', '.join(f'record(CONTROL / "{m}.py")' for m in GENERATORS) + ',')
        anchor = '    approval, packet, tree = prerequisites(args.packet, args.sha256)'
        change(anchor, anchor + """
    import prepare_run as _profile
    from testnet12_control_profile import bind_review, check_openssl
    bind_review(_profile, WORKTREE)
    from testnet12_lifecycle_preflight import two_job_budget
    need(two_job_budget(read(PREVIOUS / PLAN)) == EXPOSURE, "isolated budget differs")
    import runpy
    from testnet12_control_profile import retired_identities
    unsigned = runpy.run_path(str(PROFILE_CONTROL / "prepare_unsigned.py"))
    identities = retired_identities(BASE, unsigned["RETIRED"])
    for field, values in identities.items():
        need(unsigned["retired_values"](field) == values, "retired identity check differs")
    os.environ["OPENSSL"] = check_openssl(WORKTREE)
    # Additional floor only. Retain the existing candidate and live volume gates.
    subprocess.run([sys.executable, "-B", FIXED_DRILLS / "testnet12_session_capacity.py",
                    BASE, VERIFICATION / "smol-capacity-01.log"],
                   check=True, stdout=sys.stderr, stdin=subprocess.DEVNULL, timeout=45)""")
    else:
        raise ValueError('unrecognized control template')
    ast.parse(source, filename=name)
    return source

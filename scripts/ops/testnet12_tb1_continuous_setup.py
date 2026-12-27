"""Prepare or verify one private eight-Holder fleet without reading keys or signing.

Run PHASE --cli /absolute/misaka --plan /absolute/plan.json --out /private/staging.
Phases: prepare-duty, verify-duty, prepare-operation, prepare-continuation, verify.
verify-duty checks all eight signed key mandates before binding change exists.
It neither authorizes a payment nor completes the fleet verification. Each
preparation produces unsigned native requests under staging/<bond>/ and
never writes to an operational Holder. Owner-approved documents must be in
each root before the next phase. Install the settings alongside duty keys
and common-fees alongside the operation policy. Verify all eight before use.

Plan JSON fields:
  manifest, economics: absolute input paths for --paid-devnet-profile
  before, installed, predecessor, proposal: pinned inspection/proposal objects
  roleTermsHex: public initial-role-terms.borsh, successors: default 6
  archive: {total, live, payload}, payer: {fee_cap, actions, bytes_per_action}
  limits: {pending_actions, pending_input, protected_input, fleet_actions, fleet_input}
  candidates: eight {bond, root, material, port, source, split} objects where
    root is the absolute private Holder directory and material is public.
    source and split (including the four acceptance reads) are only needed
    from prepare-operation onwards. virtualDaa, if supplied at plan level,
    is an observed setup clock, never an override of the admission clock.
"""
import argparse
import errno
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import os
from pathlib import Path
import stat
import subprocess
import tempfile

import testnet12_tb1_isolated_holders as holders
from testnet12_mad2_payments import canonical, private_directory, retained

require = holders.require
VERIFY_DUTY = 'verify-duty'
PHASES = ('prepare-duty', 'prepare-operation', 'prepare-continuation', 'verify')
DUTY = 'duty-keys'
POLICY = 'operation-policy'
CONTINUE = 'tb1-continuation'
FILES = {DUTY: 'resident-duty-key-policy-v1.json', POLICY: 'autonomous-operation-policy-v1.json',
         CONTINUE: 'tb1-continuation-v1.json', 'common-fees': 'common-fees.json',
         'managed-archives': 'managed-court-archives-v1.json'}
ROUTES = 'successor-peers.json'
ROLE = 'initial-role-terms.borsh'
PIN = 'tb1-continuation-pinned-v1'
STOPS = ('tb1-continuation-stop-v1', 'tb1-continuation-revoked-v1')


def decode(data):
    def unique(pairs):
        values = dict(pairs)
        require(len(pairs) == len(values), 'duplicate JSON field')
        return values
    return json.loads(data, object_pairs_hook=unique)


def read(path, *, private=False):
    require(path.is_absolute() and path.anchor == '/' and '..' not in path.parts
            and path.suffix not in ('.seed', '.key'),
            'expected an absolute document path without aliases')
    # Darwin can reject symlinks in every component during the open. Keep
    # resolving each time on other systems. No path or contents survive a call.
    nofollow = getattr(os, 'O_NOFOLLOW_ANY', None)
    if nofollow is None:
        require(path.resolve(strict=True) == path, 'expected an absolute document path without aliases')
        nofollow = os.O_NOFOLLOW
    try:
        fd = os.open(path, nofollow | os.O_RDONLY | os.O_NONBLOCK)
    except OSError as error:
        if error.errno == errno.ELOOP:
            raise ValueError('expected an absolute document path without aliases') from error
        raise
    with os.fdopen(fd, 'rb') as stream:
        meta = os.fstat(stream.fileno())
        require(stat.S_ISREG(meta.st_mode) and (not private or (
            meta.st_nlink == 1 and meta.st_uid == os.geteuid() and not meta.st_mode & 0o077)),
            'expected a regular document with safe custody permissions')
        require(0 < meta.st_size <= 16 << 20, 'empty or oversize document')
        data = stream.read(meta.st_size + 1)
        def identity(st):
            return (st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns,
                    st.st_mode, st.st_nlink, st.st_uid)
        require(len(data) == meta.st_size and identity(meta) == identity(os.fstat(fd)) == identity(path.lstat()),
                'document changed during read')
        return data


class Authority:
    """Only two native public-document commands are available here."""
    def __init__(self, cli, plan, scratch):
        installed = plan['installed']
        generation = installed['tb1Generation']
        from testnet12_tb1_isolated_rules import generation_bytes
        rules = generation_bytes(generation)
        require(sha256(rules).hexdigest() == generation['inputSha256'], 'wrong generation rule pin')
        rules_file = scratch / 'rules.json'
        retained(rules_file, rules)
        self.scratch = scratch
        self.prefix = [cli, '--network', 'devnet-1', '--rpc', '127.0.0.1:37970',
                       '--paid-devnet-profile', plan['manifest'], installed['manifestSha256'], plan['economics'],
                       '--tb1-generation-rules', rules_file, generation['inputSha256'], 'palw', 'resident-authority']

    def call(self, action, kind, terms, data=None):
        require(kind in FILES and action in ('inspect', 'prepare'), 'unexpected authority command')
        signed = kind in (DUTY, POLICY, CONTINUE) and action == 'inspect'
        with tempfile.TemporaryDirectory(dir=self.scratch) as work:
            src, dst = Path(work) / 'source.json', Path(work) / 'prepared.json'
            if action == 'inspect':
                retained(src, data)
                args = ['--input', src]
            else:
                retained(src, canonical(terms))
                args = ['--terms', src, '--out', dst]
            cmd = [*self.prefix, action, '--kind', kind, *args, '--json']
            result = decode(subprocess.check_output(cmd, timeout=60, stdin=subprocess.DEVNULL))
            require(result['version'] == 1 and result['kind'] == kind
                    and result['path'] == str(src if action == 'inspect' else dst)
                    and result['signaturesVerified'] is signed and result['nativeAdmissionConfirmed'] is False
                    and result['runtimeConfigurationInstalled'] is False
                    and any(holders.tb.digest(result['authorityId'], 64))
                    and canonical(result['terms']) == canonical(terms), f'native {kind} inspection differs from plan')
            if action == 'prepare':
                data = read(dst)
                request = decode(data)
                require(request['version'] == 1 and request['kind'] == kind
                        and request['authority_id'] == result['authorityId'] and request['source_offer_hex'] is None
                        and canonical(request['terms']) == canonical(terms) and bytes.fromhex(request['canonical_body_hex']),
                        'native signing request differs from review')
            return result, data


def review(phase, plan, manifest, authority):
    if phase == VERIFY_DUTY:
        _, report = _review(phase, plan, manifest, authority)
        return {i: {} for i in range(8)}, report
    return _review(phase, plan, manifest, authority)


def trial_capacity(plan, rows, roots, duties, *, split_ready):
    """316 DAA exercise only. Forecasts never raise the Mac disk stop threshold."""
    tb = holders.tb
    first = plan['proposal']
    origin = tb.uint(first['validFromDaa'])
    if first['serviceUntilExclusive'] != origin + 316:
        return None
    require(first['serviceFromDaa'] == origin + 16 == first['deadlineExclusiveDaa']
            and first['evidenceUntilExclusive'] == origin + 460
            and first['rounds']['ROLE']['deadlineExclusiveDaa'] == origin + 316,
            'different 316 trial authority horizon')
    successors = plan.get('successors', 6)
    actions = holders.trial_316_actions(successors)
    for duty in duties.values():
        holders.check_316_horizon(origin, successors, duty)
    budget = holders.trial_booking_budget(plan['installed'], successors)
    require(tb.uint(first['maxCandidates']) == budget['maxCandidates'],
            'different 316 ROLE booking allocation')
    payer, limits = plan['payer'], plan['limits']
    maximum = sum(actions.values())
    # Transaction Borsh, including one signed input, one 69-byte change
    # script, the KEY02 payload, storage mass and the cached transaction ID.
    binding_bytes = (2+4+68+4+7226+8+1) + (4+8+2+4+69) + (8+20+8+4+33964+8+64)
    require(maximum <= tb.uint(payer['actions']) <= 131072
            and tb.uint(payer['bytes_per_action']) >= binding_bytes and tb.uint(payer['fee_cap']) > 0,
            'insufficient full-load actions or key carrier bytes')
    volumes = {}
    def allocate(path, size):
        private_directory(path)
        fs = os.statvfs(path)
        free = fs.f_bavail*fs.f_frsize
        require(free >= 12*(1 << 30), 'Holder filesystem below 12 GiB stop threshold')
        dev = path.stat().st_dev
        volume = volumes.setdefault(dev, dict(device=dev, freeBytes=free, projectedBytes=0))
        volume['freeBytes'] = min(free, volume['freeBytes'])
        volume['projectedBytes'] = tb.uint(volume['projectedBytes'] + size)

    for i, row in rows.items():
        root = roots[i]
        require(not os.path.lexists(root / 'initial-successor-schedule.borsh'),
                'fixed predecessor opening conflicts with generation rules')
        allocate(root, duties[i]['maximum_retained_bytes'] + payer['bytes_per_action']*payer['actions'])
        for name in ('archive', 'backup'):
            path = root / name
            if not os.path.lexists(path) and not split_ready:
                path = root
            allocate(path, plan['archive']['live'] * plan['archive']['payload'])
        if not split_ready:
            continue
        outputs = row['split']['transaction']['outputs']
        if 'edgeSponsorKeys' in row['split']:
            from testnet12_tb1_edge_float import RESIDENT
            outputs = outputs[:RESIDENT]
        n = len(outputs)
        require(3 <= n <= 64, 'missing independent Holder fee lanes')
        cut = n - max(1, n//8)
        for lane, coins in zip(actions, (outputs[:n//2], outputs[n//2:cut], outputs[cut:]), strict=True):
            values = [tb.uint(o['value']) for o in coins]
            protected = tb.uint(limits['protected_input'])
            pending = tb.uint(limits['pending_input'])
            room = pending if lane == 'successor' else pending - protected
            require(min(values) <= (protected if lane == 'successor' else room),
                    f'bond {i}: independent {lane} input cannot fit protected budget')
            # A larger root cannot be spent even with zero pending payments.
            # Its hypothetical change cannot contribute to this lane either.
            capacity = sum(max(0, (value-1)//payer['fee_cap']) for value in values if value <= room)
            require(capacity >= actions[lane], f'bond {i}: insufficient {lane} fee float at cap')
    for volume in volumes.values():
        volume['projectedAboveFloorBytes'] = volume['freeBytes'] - volume['projectedBytes'] - 12*(1 << 30)
    return dict(**budget, fullLoadActionsPerHolder=actions,
                fullLoadFeesAtCapSompi=tb.uint(maximum*payer['fee_cap']), splitChecked=split_ready,
                volumes=list(volumes.values()), liveQuoteConfirmed=False, signingAuthorized=False)


def _review_seats(work):
    """Independent, read-only native checks and unsigned drafts only.

    Each subprocess has its own temporary directory. A phase cannot publish
    results, sign or start the next phase until all eight checks succeed.
    """
    with ThreadPoolExecutor(max_workers=min(4, os.cpu_count() or 1)) as pool:
        checks = [pool.submit(work, i) for i in range(8)]
        try:
            for result in checks:
                result.result()
        finally:
            for result in checks:
                result.cancel()


def _review(phase, plan, manifest, authority):
    duty_only = phase == VERIFY_DUTY
    require(duty_only or phase in PHASES, 'unknown phase')
    stage = 0 if duty_only else PHASES.index(phase)
    installed = plan['installed']
    successors = holders.tb.uint(plan.get('successors', 6), 16)
    rows = {c['bond']: c for c in plan['candidates']}
    require(6 <= successors < 256 and len(plan['candidates']) == 8 and set(rows) == set(range(8))
            and all(type(i) is int for i in rows), 'need all eight distinct bonds and at least six successors')
    roots = {i: Path(c['root']) for i, c in rows.items()}
    for root in roots.values():
        private_directory(root)
        require(all(root not in other.parents for other in roots.values()), 'nested Holder roots')
    require(len(set(roots.values())) == 8, 'reused Holder directory')
    materials = {i: c['material'] for i, c in rows.items()}
    role = holders.tb.digest(plan['roleTermsHex'], 164)
    duties = holders.candidate_requests(manifest, plan['before'], installed, plan['predecessor'], materials,
                                        plan['proposal'], role, successors=successors)
    settings = holders.local_settings(manifest, installed, materials, {i: c['port'] for i, c in rows.items()},
                                      **plan['archive'])
    if stage >= 1 and any('edgeSponsorKeys' in row['split'] for row in rows.values()):
        from testnet12_tb1_edge_float import session_inventory
        session_inventory(rows, installed, plan['payer'], successors)
    capacity = trial_capacity(plan, rows, roots, duties, split_ready=stage >= 1)
    seen = [{} for _ in range(8)]
    records = {}
    outputs = {i: {} for i in range(8)}
    identities = {i: {} for i in range(8)}

    def existing(i, name):
        path = roots[i] / name
        seen[i][path] = read(path, private=True)
        return seen[i][path]

    def inspect(i, kind, terms):
        raw = existing(i, FILES[kind])
        supplied = decode(raw)
        if kind in (DUTY, POLICY, CONTINUE):
            owner = holders.BOND_START + 2 * holders.KEY_WIDTH * i
            expected = manifest[owner:owner+holders.KEY_WIDTH]
            if kind == DUTY:
                require(bytes.fromhex(supplied['owner_key_hex']) == expected
                        and bytes.fromhex(supplied['worker_key_hex']) == bytes.fromhex(materials[i]['signingKeyHex']),
                        'different public owner or worker key')
            else:
                require(bytes.fromhex(supplied['verification_key_hex']) == expected, 'different public payer key')
            supplied = supplied['terms']
        require(canonical(supplied) == canonical(terms), f'bond {i}: installed {kind} differs from plan')
        result, _ = authority.call('inspect', kind, terms, raw)
        identities[i][kind] = result['authorityId']
        return result

    def prepare(i, kind, terms):
        result, request = authority.call('prepare', kind, terms)
        outputs[i][kind + '.prepared.json'] = request
        identities[i][kind] = result['authorityId']

    def review_seat(i):
        row, duty = rows[i], duties[i]
        if 'virtualDaa' in plan:
            require(holders.tb.uint(plan['virtualDaa']) < duty['expires_daa'], 'setup reached original expiry')
        archive = settings[i][FILES['managed-archives']]
        if stage == 0 and not duty_only:
            # Pin the native identity before signing, so verify-duty can
            # reconcile both documents without dropping the archive check.
            checked, _ = authority.call('inspect', 'managed-archives', archive, canonical(archive))
            identities[i]['managed-archives'] = checked['authorityId']
            outputs[i].update({name: canonical(value) for name, value in settings[i].items()})
            outputs[i][ROLE] = role
            prepare(i, DUTY, duty)
            return
        for directory in ('archive', 'backup'):
            private_directory(roots[i] / directory)
        require(existing(i, ROLE) == role and canonical(decode(existing(i, ROUTES))) == canonical(settings[i][ROUTES]),
                f'bond {i}: different ROLE commitment or peer directory')
        inspect(i, 'managed-archives', archive)
        inspected = inspect(i, DUTY, duty)
        if duty_only:
            records[i] = inspected
            return
        split = row['split']
        require(isinstance(split, dict) and len(split['transaction']['outputs']) >= 3
                and holders.tb.uint(split['virtualDaa']) < duty['expires_daa']
                and ('virtualDaa' not in plan or split['virtualDaa'] <= plan['virtualDaa']),
                'missing or expired split observations')
        fees, policy = holders.payer_request(manifest, installed, i, inspected, row['source'], split=split, **plan['payer'])
        if stage == 1:
            raw = canonical(fees)
            checked, _ = authority.call('inspect', 'common-fees', fees, raw)
            require(checked['authorityId'] == policy['fee_plan'], 'different native fee plan')
            outputs[i][FILES['common-fees']] = raw
            prepare(i, POLICY, policy)
        else:
            records[i] = {DUTY: inspected, 'common-fees': inspect(i, 'common-fees', fees),
                          POLICY: inspect(i, POLICY, policy)}
    _review_seats(review_seat)
    records = dict(sorted(records.items()))
    if stage >= 2:
        drafts = holders.continuation_requests(installed, records, successors=successors, **plan['limits'])
        require(set(drafts) == set(range(8)), 'incomplete continuation drafts')

        def review_continuation(i):
            terms = drafts[i]
            root = roots[i]
            require(not any(os.path.lexists(root / stop) for stop in STOPS), 'continuation stopped or revoked')
            pinned = os.path.lexists(root / PIN)
            reservation = root / f"autonomous-reservation-{terms['operation_policy']}-0"
            require(pinned or not os.path.lexists(reservation), 'cannot add a continuation after the first reservation')
            if stage == 2:
                require(not pinned and not os.path.lexists(root / FILES[CONTINUE]), 'continuation already installed')
                prepare(i, CONTINUE, terms)
            else:
                inspect(i, CONTINUE, terms)
                if pinned:
                    require(existing(i, PIN) == seen[i][root / FILES[CONTINUE]], 'different pinned continuation')
        _review_seats(review_continuation)
    for kind in (DUTY, POLICY, CONTINUE)[:min(stage + 1, 3)]:
        require(len({ids[kind] for ids in identities.values()}) == 8, 'reused authority identity')
    if stage >= 2:
        require(not any(os.path.lexists(root / stop) for root in roots.values() for stop in STOPS),
                'continuation stopped during review')
    for snapshots in seen:
        for path, snapshot in snapshots.items():
            require(read(path, private=True) == snapshot, 'installed document changed during fleet inspection')
    return (records if duty_only else outputs), dict(phase=phase, network=installed['network'], genesis=installed['genesis'],
                         successors=successors, authorities=identities, allSignaturesVerified=stage == 3,
                         **({'isolated316': capacity} if capacity else {}),
                         nativeAdmissionConfirmed=False, runtimeConfigurationInstalled=False)


def review_initial(peers, plan, manifest, authority, addresses, pay_address, *, split_history):
    """Preview only. Require all eight signed duties before using the four initial seats."""
    require(split_history is not None, 'missing selected split history')
    duties, report = _review(VERIFY_DUTY, plan, manifest, authority)
    initial = {seat['index'] for seat in plan['proposal']['seats']}
    materials = {c['bond']: c['material'] for c in plan['candidates'] if c['bond'] in initial}
    return holders.review_initial(peers, manifest, plan['before'], plan['installed'], plan['predecessor'],
                                  materials, plan['proposal'], holders.tb.digest(plan['roleTermsHex'], 164),
                                  {i: duties[i] for i in initial}, addresses, pay_address,
                                  successors=report['successors'], split_history=split_history)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('phase', choices=(*PHASES, VERIFY_DUTY))
    parser.add_argument('--plan', required=True, type=Path)
    parser.add_argument('--cli', required=True, type=Path)
    parser.add_argument('--out', required=True, type=Path)
    args = parser.parse_args()
    plan = decode(read(args.plan))
    manifest = read(Path(plan['manifest']))
    require(args.out.is_absolute() and args.out.resolve() == args.out, 'unsafe staging directory')
    for candidate in plan['candidates']:
        root = Path(candidate['root'])
        require(not args.out.is_relative_to(root) and not root.is_relative_to(args.out), 'staging overlaps custody')
    args.out.mkdir(mode=0o700, exist_ok=True)
    private_directory(args.out)
    with tempfile.TemporaryDirectory(dir=args.out) as scratch:
        authority = Authority(args.cli, plan, Path(scratch))
        outputs, report = review(args.phase, plan, manifest, authority)
    for i, docs in outputs.items():
        if docs:
            target = args.out / str(i)
            target.mkdir(mode=0o700, exist_ok=True)
            private_directory(target)
            for name, data in docs.items():
                retained(target / name, data)
    retained(args.out / (args.phase + '.json'), canonical(report))
    print(canonical(report).decode())


if __name__ == '__main__':
    main()

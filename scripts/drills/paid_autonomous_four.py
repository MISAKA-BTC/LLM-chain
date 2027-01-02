"""Check or start isolated paid nodes and review four pinned observers (see docs/devnet/palw-autonomous-four.md)."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from dataclasses import dataclass
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import tempfile
import time

from misaka_wrpc_json import WsRpc
from paid_rpc_delay import BuilderRpcDelay
from paid_inference_timing import NonConsecutiveAwards, PaidInferenceTiming
from protected_claim_observation import hash64, require, unsigned
from rfc12_acceptance_observe import sha256_file
from testnet12_role_recovery import node_stack_prefix


def read(path):
    return json.loads(Path(path).read_bytes())


def checked_file(entry):
    path = Path(entry['path']).resolve(strict=True)
    require(sha256_file(path) == entry['sha256'], f'file digest differs: {path}')
    return path



ROLE_RELEASE_FLAG = '--common-role-release-v2'
GENERATION_FLAG = '--tb1-generation-rules'
FALCON_FLAG = '--paid-falcon'


def falcon_pin(record, genesis):
    if record is None:
        return [], None
    require(isinstance(record, dict) and set(record) == {'path', 'sha256'}
            and isinstance(record['path'], str), 'expected one Falcon descriptor and digest')
    path = Path(record['path'])
    require(path.is_absolute() and path == path.resolve(strict=True) and path.is_file()
            and 0 < path.stat().st_size <= 16384, 'expected a bounded absolute Falcon descriptor')
    with path.open('rb') as stream:
        raw = stream.read(16385)
    pin = hashlib.sha256(raw).hexdigest()
    require(len(raw) <= 16384 and pin == record['sha256'], 'Falcon descriptor digest differs')
    data = json.loads(raw)
    # The native parser independently checks every value, the key set and the prior IDs.
    fields = {'activation_daa':'activationDaa', 'register_from':'registerFrom', 'spend_from':'spendFrom',
              'prior_params_id':'priorParamsId', 'prior_schedule_id':'priorScheduleId',
              'generation':'generation', 'suite':'suite', 'slh_verify_gas':'slhVerifyGas',
              'recovery_generation':'recoveryGeneration'}
    require(set(data) == set(fields) | {'version', 'genesis', 'recovery_roster'}
            and data['version'] == 1 and data['genesis'] == genesis
            and isinstance(data['recovery_roster'], list), 'Falcon descriptor scope differs')
    metadata = {target:data[key] for key,target in fields.items()}
    metadata.update(inputSha256=pin, genesis=genesis, recoverySeats=len(data['recovery_roster']), publicDeployment=False)
    return [FALCON_FLAG, str(path), pin], metadata


def check_falcon_argv(argv, args):
    offsets = [i for i, arg in enumerate(argv) if arg.split('=', 1)[0] == FALCON_FLAG]
    require((not args and not offsets)
            or (args and len(offsets) == 1 and offsets[0] >= 5 and argv[offsets[0]:offsets[0]+3] == args),
            'node argv omits or changes the Falcon profile')
    if args:
        check_profile_selectors(argv)



def role_release_pin(record, genesis=None):
    if record is None:
        return [], None
    require(isinstance(record, dict) and set(record) == {'path', 'sha256'}, 'expected one ROLE release path and digest')
    require(isinstance(record['sha256'], str) and re.fullmatch(r'[0-9a-f]{64}', record['sha256']),
            'invalid ROLE release digest')
    require(isinstance(record['path'], str), 'invalid ROLE release descriptor path')
    path = Path(record['path'])
    require(path.is_absolute() and path == path.resolve(strict=True), 'ROLE release pin requires a canonical absolute path')
    require(path.is_file() and 0 < path.stat().st_size <= 4096, 'expected a bounded ROLE release descriptor')
    raw = path.read_bytes()
    require(0 < len(raw) <= 4096 and hashlib.sha256(raw).hexdigest() == record['sha256'],
            'ROLE release descriptor digest differs')
    descriptor = json.loads(raw)
    require(isinstance(descriptor, dict) and set(descriptor) == {
        'genesis', 'prior_params_id', 'prior_schedule_id', 'activation_daa',
    }, 'invalid ROLE release descriptor')
    require(hash64(descriptor['genesis']) == descriptor['genesis']
            and (genesis is None or descriptor['genesis'] == genesis)
            and all(isinstance(descriptor[k], str) and re.fullmatch(r'[0-9a-f]{64}', descriptor[k])
                    and int(descriptor[k], 16) != 0 for k in ('prior_params_id', 'prior_schedule_id'))
            and type(descriptor['activation_daa']) is int and 0 < descriptor['activation_daa'] < (1 << 64) - 1,
            'invalid ROLE release scope or activation DAA')
    return [ROLE_RELEASE_FLAG, str(path), record['sha256']], dict(descriptor=descriptor, inputSha256=record['sha256'])


def generation_pin(record, genesis=None):
    if record is None:
        return [], None
    from devnet_verification import unique
    from tb1_common_recovery_request import isolated_generation_bytes, isolated_generation_rule_id
    require(isinstance(record, dict) and set(record) == {'path', 'sha256'}
            and isinstance(record['path'], str), 'expected one TB1 generation path and digest')
    path = Path(record['path'])
    require(path.is_absolute() and path == path.resolve(strict=True) and path.is_file()
            and 0 < path.stat().st_size <= 4096, 'expected a bounded absolute TB1 generation file')
    raw = path.read_bytes()
    require(0 < len(raw) <= 4096 and hashlib.sha256(raw).hexdigest() == record['sha256'],
            'TB1 generation descriptor digest differs')
    rules = json.loads(raw, object_pairs_hook=unique)
    require(isinstance(rules, dict), 'expected a TB1 generation object')
    extra = {}
    if 'tb1' in rules or 'first_exec_v4_daa' in rules:
        require(set(rules) == {'tb1', 'first_exec_v4_daa'} and isinstance(rules['tb1'], dict),
                'invalid isolated first EXEC descriptor')
        extra['firstExecV4Daa'] = rules['first_exec_v4_daa']
        rules = rules['tb1']
        require(isolated_generation_bytes(dict(rules=rules, **extra)) == raw,
                'noncanonical isolated first EXEC descriptor')
    rule_id = isolated_generation_rule_id(rules)
    require((genesis is None or rules['genesis'] == genesis) and 0 < rules['activation_daa'] < (1 << 64) - 1,
            'different TB1 generation genesis or activation')
    return [GENERATION_FLAG, str(path), record['sha256']], dict(rules=rules, id=rule_id, inputSha256=record['sha256'], **extra)


def check_generation_argv(argv, expected, *, direct=None):
    offsets = [i for i, arg in enumerate(argv) if arg.split('=', 1)[0] == GENERATION_FLAG]
    require((not expected and not offsets)
            or (expected and len(offsets) == 1 and offsets[0] >= 5 and argv[offsets[0]:offsets[0]+3] == expected),
            'node argv omits or changes the TB1 generation rules')
    if direct is not None:
        require(expected and offsets == [5 + len(direct.node)], 'missing or misplaced W10 generation rules')
    if expected:
        check_profile_selectors(argv, direct=direct)


def direct_cli_args(manifest):
    """Global worker flags for a pinned W10 fleet, without kaspad's DB inventory."""
    from paid_direct_profile import direct_profile
    from t12_paid_profiles import pinned_json
    from tb1_common_recovery_request import check_role_release_order
    topology = pinned_json(manifest['topology'])
    direct = direct_profile(manifest, topology)
    require(direct is not None, 'expected a W10 direct service launch')
    flags, metadata = generation_pin(manifest['tb1Generation'], manifest['genesis'])
    check_role_release_order(metadata['rules'], None)
    for node in topology['node']:
        check_falcon_argv(node['argv'], [])
        check_role_release_argv(node['argv'], [])
        check_generation_argv(node['argv'], flags, direct=direct)
    return ['--paid-devnet-profile', *direct.profile[1:], *direct.reader, *flags]


def check_generation_metadata(native, expected):
    require(native.get('tb1Generation') == expected, 'native TB1 generation metadata differs')
    if expected is not None:
        from tb1_common_recovery_request import check_role_release_order
        check_role_release_order(expected['rules'], native.get('commonRoleReleaseV2'))


def check_profile_selectors(argv, *, direct=None):
    conflicting = {'--paid-devnet-node', '--print-paid-devnet-genesis', '--gc2-isolated-profile',
                   '--gc2-capacity', '--minimal-gc2-activation', '--gc2-bootstrap-sources'}
    offset = 5
    if direct is not None:
        offset += len(direct.node)
        require(argv[:offset] == ['--paid-devnet-node', *direct.profile, *direct.node],
                'node argv omits or changes the W10 profile pins')
        conflicting.update(('--paid-native-pq', '--initial-p2-terms', '--stage-paid-p2-prefix', '--paid-devnet-profile'))
    require(not any(arg.split('=', 1)[0] in conflicting for arg in argv[offset:]),
            'node argv contains an additional profile selector')


def check_role_release_argv(argv, role_args):
    offsets = [i for i, arg in enumerate(argv) if arg.split('=', 1)[0] == ROLE_RELEASE_FLAG]
    require((not role_args and not offsets)
            or (bool(role_args) and len(offsets) == 1 and argv[offsets[0]:offsets[0] + 3] == role_args),
            'node argv omits or changes the exact ROLE release pin')
    if role_args:
        check_profile_selectors(argv)


def check_role_release_metadata(native, expected):
    require(native.get('commonRoleReleaseV2') == expected, 'native metadata differs from pinned ROLE release')

def source_fee_pin(topology, argv):
    candidates = topology.get('producerFeeCandidates', [])
    if not candidates:
        return None
    require(len(candidates) == 1, 'select one producer fee before launch')
    entry = candidates[0]
    point = entry['outpoint']
    index = point['index']
    require(type(index) is int and 0 <= index <= 0xffffffff and entry['utxoEntry']['amount'] > 0,
            'invalid producer fee candidate')
    arg = f"--palw-fee-outpoint={hash64(point['transactionId'])}:{index}"
    require('--palw-producer-pay-address=' + entry['address'] in argv, 'producer fee address differs from source producer')
    require(all(a == arg for a in argv if a.split('=')[0] == '--palw-fee-outpoint'),
            'source producer names another fee input')
    if arg not in argv:
        argv.append(arg)
    return hash64(topology['producerPinnedTip']), entry


def verify_source_fee(observers, tip, entry):
    for node in observers:
        require(rpc(node, 'getBlockDagInfo')['sink'] == tip, 'producer fee checkpoint differs before UTXO lookup')
        result = rpc(node, 'getUtxosByAddresses', {'addresses': [entry['address']]})
        matches = [row for row in result.get('entries', []) if row['outpoint'] == entry['outpoint']]
        require(matches == [entry], 'source producer fee missing or changed on observer')
    require(all(rpc(node, 'getBlockDagInfo')['sink'] == tip for node in observers),
            'producer fee checkpoint changed during inspection')


def eligible_after(value):
    """Return the authorized origin, YES block and finite handover limit."""
    if isinstance(value, dict):
        require(set(value) == {'eligible_after', 'accepted', 'max_hops'}, 'invalid eligible assignment')
        origin, accepted, hops = value['eligible_after'], value['accepted'], value['max_hops']
    else:
        require(isinstance(value, str) and re.fullmatch(
            r'eligible-after:[0-9a-f]{128}:[0-9a-f]{128}:[1-9][0-9]?', value), 'invalid eligible selector')
        _, origin, accepted, raw = value.split(':')
        hops = int(raw)
    require(1 <= unsigned(hops) <= 64, 'expected a bounded handover count')
    return hash64(origin), hash64(accepted), hops


def job_directory(selector):
    if selector.startswith('eligible-after:'):
        origin, _, hops = eligible_after(selector)
        return f'eligible-after-{origin}-{hops}'
    return selector.replace(':', '-')


def job_selector(value):
    """Normalize the follower CLI and its inspected JSON representation."""
    if ((isinstance(value, dict) and 'eligible_after' in value)
            or (isinstance(value, str) and value.startswith('eligible-after:'))):
        origin, accepted, hops = eligible_after(value)
        return f'eligible-after:{origin}:{accepted}:{hops}'
    if isinstance(value, dict) and set(value) == {'successor_of_job'}:
        return 'successor-of-job:' + str(unsigned(value['successor_of_job']))
    if isinstance(value, str) and re.fullmatch(r'successor-of-job:(0|[1-9][0-9]?)', value):
        return value
    if isinstance(value, dict):
        require(set(value) == {'successor_of'}, 'expected one explicit predecessor authority')
        return 'successor-of:' + hash64(value['successor_of'])
    if isinstance(value, str) and value.startswith('successor-of:'):
        return 'successor-of:' + hash64(value.split(':', 1)[1])
    return hash64(value)


def retained_record(path, limit):
    require(path.is_file() and not path.is_symlink() and path.stat().st_size <= limit,
            f'missing or invalid retained series record: {path.name}')
    record = read(path)
    require(isinstance(record, dict), 'invalid retained series record')
    return record


def journal_digest(data):
    # signing_journal::digest serializes Vec<u8> as a compact JSON integer array.
    payload = json.dumps(list(data), separators=(',', ':')).encode()
    return hashlib.blake2b(b'MISAKA/local-signing-journal/v1' + len(payload).to_bytes(8, 'big') + payload).hexdigest()


def check_retained_target(series, jobs, path):
    binding = retained_record(path, 16 << 10)
    require(binding.get('manifestSha256') == sha256_file(series) and binding.get('genesis') == jobs['genesis'],
            'retained follow-on belongs to another series or genesis')
    goal = jobs['follow_on']
    target = dict(genesis=jobs['genesis'], claim=hash64(goal['claim']), untilDaa=unsigned(goal['until_daa']),
                  requireExecCredit=goal.get('require_exec_credit', False),
                  originalSha256=sha256_file(series.parent / goal['original']))
    require(binding.get('target') == target and binding.get('workingDirectory') == str(Path.cwd()),
            'retained follow-on target or working directory differs')


def check_retained_jobs(series, jobs, path):
    entries = jobs['assignments']
    # The series manifest contains paths, not the registration or miner bytes.
    journal = retained_record(path, 1 << 20)
    require(journal.get('version') == 1 and journal.get('genesis') == jobs['genesis'] and journal.get('cwd') == str(Path.cwd())
            and journal.get('manifest') == journal_digest(series.read_bytes())
            and isinstance(journal.get('jobs'), list) and len(journal['jobs']) == len(entries),
            'retained miner authority differs from series')
    for entry, saved in zip(entries, journal['jobs']):
        require(isinstance(saved, dict) and json.dumps(saved.get('assignment'), sort_keys=True)
                == json.dumps(entry['assignment'], sort_keys=True),
                'retained miner assignment differs')
        for field, name in [('request', 'registration'), ('mine_request', 'miner')]:
            path = series.parent / entry[field]
            require(path.is_file() and path.stat().st_size <= 64 << 10
                    and saved.get(name) == journal_digest(path.read_bytes()), 'retained miner job inputs differ')


def series_selectors(series, jobs, outbox):
    """Keep references relative until the CLI observes the selected predecessor."""
    entries = jobs['assignments']
    require(isinstance(entries, list) and entries, 'expected a nonempty miner series')
    goal = jobs.get('follow_on')
    if isinstance(goal, dict) and goal.get('pipeline_version') is not None:
        require(type(goal['pipeline_version']) is int and goal['pipeline_version'] == 1
                and goal.get('funding_limits_sompi') is not None,
                'independent job pipeline requires version 1 and explicit funding limits per job')
    if isinstance(goal, dict) and goal.get('funding_limits_sompi') is not None:
        limits = goal['funding_limits_sompi']
        require(isinstance(limits, list) and len(limits) == len(entries)
                and all(unsigned(v) > 0 for v in limits) and sum(limits) < 2**64,
                'expected one positive follow-on funding limit per job and a bounded total')
    selectors, directories, references = [], [], set()
    for index, entry in enumerate(entries):
        require(isinstance(entry, dict) and 'assignment' in entry, 'missing miner assignment')
        raw = entry['assignment']
        if isinstance(raw, dict) and 'successor_of_job' in raw:
            prior = raw['successor_of_job']
            require(set(raw) == {'successor_of_job'} and type(prior) is int and 0 <= prior < index,
                    'successor_of_job must name a strictly earlier job in this series')
            require(isinstance(jobs.get('follow_on'), dict) and not entry.get('shared_exec', False),
                    'relative successor requires an Individual follow-on goal')
            require(prior not in references, 'duplicate relative successor assignment')
            references.add(prior)
            selectors.append(job_selector(raw))
            directories.append(f'successor-of-job-{prior}')
        else:
            selector = hash64(raw) if isinstance(raw, str) else job_selector(raw)
            if selector.startswith('eligible-after:'):
                require(index == 1 and len(entries) == 2 and goal is None
                        and all(item.get('shared_exec', False) is False for item in entries),
                        'eligible assignment requires two individual Jobs')
                hash64(selectors[0])
            selectors.append(selector)
            directories.append(job_directory(selector))
    if references:
        require(len(entries) <= 64 and series.stat().st_size <= 4 << 20
                and all(entry.get('shared_exec', False) is False for entry in entries),
                'relative successor requires a bounded Individual series')
        require(all(isinstance(j.get('role_inputs'), dict) for j in entries), 'missing follow-on role inputs')
        binding = outbox / '.follow-on-series.json'
        journal = outbox / 'miner-series-authority.json'
        # Native startup writes these in order. An empty or interrupted outbox
        # may lack both, or have only the target. Never synthesize a pin.
        if os.path.lexists(binding):
            check_retained_target(series, jobs, binding)
        if os.path.lexists(journal):
            require(binding.exists(), 'missing retained follow-on target')
            check_retained_jobs(series, jobs, journal)
        concrete = selectors.copy()
        resolved = set()
        for index, selector in enumerate(selectors):
            if not selector.startswith('successor-of-job:'):
                continue
            prior = entries[index]['assignment']['successor_of_job']
            directory = outbox / directories[prior]
            require(not directory.is_symlink(), 'predecessor directory escapes miner series')
            path = directory / '.follow-on-assignment.json'
            if not os.path.lexists(path):
                continue
            require(journal.exists(), 'retained assignment lacks miner series authority')
            pin = retained_record(path, 2048)
            require(set(pin) == {'genesis', 'assignment', 'authority'} and pin['genesis'] == jobs['genesis'],
                    'invalid retained predecessor scope')
            assignment, authority = hash64(pin['assignment']), hash64(pin['authority'])
            require(assignment not in resolved, 'duplicate retained assignment')
            resolved.add(assignment)
            previous = concrete[prior]
            if previous.startswith('successor-of:'):
                # assignment.rs pins the selected successor beside registration.json.
                suffix = hashlib.blake2b(b'registration.json').hexdigest()
                saved = retained_record(directory / f'.palw-successor-{suffix}.json', 1024)
                require(saved == dict(pin, predecessor=previous.split(':', 1)[1]),
                        'retained predecessor differs from selected successor')
            else:
                require(assignment == previous, 'retained predecessor differs from exact assignment')
            concrete[index] = 'successor-of:' + authority
        require(len(set(concrete)) == len(concrete), 'duplicate resolved miner assignment')
    require(len(set(selectors)) == len(selectors), 'duplicate miner assignment')
    return selectors


def independent_worker_funding(grants, reserved):
    return len(grants) >= 2 and _disjoint_funding(grants, reserved)


def _disjoint_funding(grants, reserved):
    # All workers start together. Any authorized worker can spend before the
    # other jobs win, including a miner whose ticket eventually misses.
    used = set(reserved)
    for roles in grants.values():
        replay = roles['replay']
        if not replay or not all(replay.values()):
            return False
        replay_grants = [points for choices in replay.values() for points in choices]
        for choices in (roles['mine'], replay_grants, roles['final'], roles['award']):
            if not choices:
                return False
            # Only one selected result is needed per role. Its fee choices can
            # overlap each other, but none may consume another role's input.
            points = set().union(*choices)
            if not points.isdisjoint(used):
                return False
            used.update(points)
    return bool(grants)


def observation_indices(manifest, count):
    require(count in (4, 8), 'expected four or eight isolated nodes')
    indices = manifest.get('observation_nodes', list(range(4)))
    require(isinstance(indices, list) and len(indices) == 4
            and all(type(index) is int and 0 <= index < count for index in indices)
            and len(set(indices)) == 4, 'expected four distinct observation node indices')
    return indices


def _remaining(deadline):
    if deadline is None:
        return math.inf
    left = deadline - time.monotonic()
    if left <= 0:
        raise TimeoutError('paid preflight preparation deadline reached')
    return left


def _preflight_output(command, limit, deadline, **options):
    if deadline is None:
        return subprocess.check_output(command, timeout=limit, **options)
    # check_output kills and reaps the child on timeout. Do not expose the
    # authority paths, the command line or native output on failure.
    timeout = min(limit, _remaining(deadline))
    try:
        result = subprocess.check_output(command, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                         timeout=timeout, **options)
    except subprocess.TimeoutExpired:
        raise TimeoutError('paid preflight inspection timed out') from None
    except (OSError, subprocess.CalledProcessError):
        raise ValueError('paid preflight inspection failed') from None
    _remaining(deadline)
    return result


def _authority_reports(commands, deadline, width):
    def inspect(command):
        return json.loads(_preflight_output([*command, '--inspect-authority'], 60, deadline))

    if width == 1:
        yield from map(inspect, commands)
        return
    # Only native read-only inspections overlap. Join each bounded batch
    # before validation, including on failure, and preserve manifest order.
    for index in range(0, len(commands), width):
        with ThreadPoolExecutor(max_workers=width) as pool:
            batch = list(pool.map(inspect, commands[index:index + width]))
        yield from batch


def prepare(manifest, *, authority_inspections=None, preparation_deadline=None, inspection_workers=1):
    """Optionally share the caller's original absolute monotonic setup deadline."""
    return _prepare(manifest, authority_inspections, preparation_deadline, inspection_workers, single=False)


def inspect_first_job(manifest, *, preparation_deadline):
    """Inspect just one isolated Job. Never return runnable commands, specs or authority."""
    require(preparation_deadline is not None and 'fleetRegistry' not in manifest
            and manifest['clock']['mode'] == 'accelerated', 'expected bounded private Job inspection')
    reports = []
    return _prepare(manifest, reports, preparation_deadline, 2, single=True)


def prepare_isolated_job(manifest, plan, *, authority_inspections, preparation_deadline, inspection_workers):
    """Compile the single Job for the private parent. This does not issue a launch grant."""
    from testnet12_tb1_edge_worker.scope import layout, ONE
    require(layout(plan) == ONE and plan['genesis'] == manifest['genesis']
            and 'fleetRegistry' not in manifest and manifest['clock']['mode'] == 'accelerated'
            and preparation_deadline is not None and type(authority_inspections) is list,
            'wrong single Job handoff')
    prepared = _prepare(manifest, authority_inspections, preparation_deadline, inspection_workers,
                        single=True, parent=True)
    pin = prepared[0]
    require(pin['build']['privateIntegrationClock'] is True
            and pin['modelJobCounts'] == {plan['model']['classId']: 1}
            and pin['awardSource']['node'] == 0, 'unexpected isolated model or source')
    return prepared


def _resident_imports():
    # Running this script directly only places scripts/drills on sys.path.
    # Resolve the adjacent operations package from the same checkout.
    import sys
    ops = Path(__file__).resolve().parents[1] / 'ops'
    if str(ops) not in sys.path:
        sys.path.insert(0, str(ops))
    import testnet12_tb1_edge_worker as package
    require(Path(package.__file__).resolve().parent == ops / 'testnet12_tb1_edge_worker',
            'resident worker package is outside the pinned checkout')


def _resident_startup(root, manifest, pin):
    # Until the selected Lease and Ready exist this is only the unsigned
    # preparation screen, including the second read after CLI inspection.
    from paid_direct_genesis import RESERVED_VERSION
    from testnet12_tb1_edge_worker import direct_resident
    return direct_resident.verify_inputs(root, manifest['directService']['residentSha256'],
                                         preparing=pin.get('tb1CarriageVersion') == RESERVED_VERSION)


def resident_pair_inventory(manifest, service, resident):
    """Short W10 only. The pinned native workers own both Jobs and their single award lane."""
    from testnet12_tb1_edge_worker.job_plan import SMOL
    model = hash64(resident['model'])
    decision = hash64(resident['decision'])
    inventory = service['pin']
    require(manifest['workers'] == [] and manifest['clock'] == {'mode':'wall'}
            and manifest['sourceProducer'] == 0 and manifest['firstPaidFinal']['selectedSeries'] is True
            and not {'longRunLimits','fleetRegistry'}.intersection(manifest)
            and 'continuationSha256' not in resident, 'W10 short run needs only resident workers')
    require(model == SMOL == service['firstModel'] and set(service['models']) == {model}
            and decision == service['models'][model]['decision']
            and inventory['modelJobCounts'] == {model:2} and inventory['modelDecisions'] == {model:decision},
            'different resident paid pair')
    source = inventory['awardSource']
    purposes = resident['publication']['publisher']['purposes']
    awards = [v['award'] for v in purposes if isinstance(v,dict)]
    limit = unsigned(source['sessionMaxRequests'])
    require(unsigned(source['node']) == 0 and (source['peer'] is None or
            (type(source['peer']) is str and bool(source['peer'].strip())))
            and 0 < limit <= 3 and len(awards) == 1 and unsigned(awards[0]['session_max_requests']) == limit
            and len(source['maxRequests']) == 2 and all(0 < unsigned(awards[0]['max_requests']) <= unsigned(n) <= limit
                                                        for n in source['maxRequests']),
            'resident award publication differs from the two approved requests')
    return dict(modelJobCounts={model:2}, modelDecisions={model:decision}, awardSource=source)


def _combine_resident(pin, service, resident):
    # The ordered series belongs to the native Holder. It is absent from
    # the independent CLI pipelines and must never be counted twice.
    from testnet12_tb1_edge_worker.job_plan import SMOL
    expected = service['pin']
    model = hash64(resident['model'])
    decision = hash64(resident['decision'])
    funding = service['models'][model]
    job = resident['job']
    count = len(job['original_fee_inputs'])
    require(model == SMOL == service['firstModel'] and model not in pin['modelDecisions']
            and decision == funding['decision'] and decision not in pin['modelDecisions'].values()
            and hash64(resident['fundingAuthority']) == funding['authority']
            and re.fullmatch('[a-f0-9]{64}', resident.get('continuationSha256',''))
            and 3 <= count == len(job['review_fee_inputs'])
            and {**pin['modelJobCounts'],model:count} == expected['modelJobCounts']
            and {**pin['modelDecisions'],model:decision} == expected['modelDecisions'],
            'missing, duplicate or different resident continuation')
    source = pin['awardSource']
    approved = expected['awardSource']
    awards = [v['award'] for v in resident['publication']['publisher']['purposes'] if isinstance(v,dict)]
    require(len(awards) == 1 and source['node'] == 0 and source['peer']
            and all(source[k] == approved[k] for k in ('node','peer','sessionMaxRequests'))
            and unsigned(awards[0]['session_max_requests']) == source['sessionMaxRequests'],
            'resident and external award authorities disagree')
    caps = source['maxRequests'] + [unsigned(awards[0]['max_requests'])]*count
    require(len(caps) == len(approved['maxRequests'])
            and all(0 < n <= unsigned(cap) for n,cap in zip(caps,approved['maxRequests'])),
            'different combined award limits')
    source['maxRequests'] = caps
    pin['modelDecisions'][model] = decision
    pin['modelJobCounts'][model] = count


def _resident_points(service, resident, holders):
    from testnet12_tb1_edge_worker.direct_preflight import _point
    candidate = service['candidates'][resident['candidateIndex']]
    points = [_point(p) for p in service['models'][resident['model']]['inputs']]
    points.extend(_point(s[k]) for s in candidate['registrations'] for k in ('bond','join','registration'))
    points.extend(_point(s['fee']) for s in resident['operators'])
    points.extend(_point(p) for s in holders for p in s['inputs'])
    require(len(set(points)) == len(points), 'overlapping resident inputs')
    return set(points)


def _prepare(manifest, authority_inspections, preparation_deadline, inspection_workers, *, single, parent=False):
    require(type(inspection_workers) is int and inspection_workers in (1, 2)
            and (inspection_workers == 1 or preparation_deadline is not None),
            'parallel inspection requires a deadline and at most two workers')
    long_run = 'longRunLimits' in manifest
    ordered = manifest.get('firstPaidFinal', {}).get('selectedSeries') is True
    if ordered:
        from tb1_selected_series import targets
        targets(manifest, fresh=True)
        reader = checked_file(manifest['firstPaidFinal']['reader'])
        version = _preflight_output([reader, '--version'], 30, preparation_deadline, text=True).split()
        require(len(version) == 3 and version[0] == 'tb1-ready-fixture' and version[-1] == manifest['sourceCommit'],
                'Final reader build commit differs')
    if long_run:
        from tb1_paid_limits import durations, authority_digest
        require(not single and 'firstPaidFinal' in manifest and 'fleetRegistry' in manifest,
                'long run requires a paid fleet and first Final observer')
        durations(manifest)
        require(authority_digest(manifest) == manifest['longRunLimits']['authoritySha256'], 'changed worker grant')
    if preparation_deadline is not None:
        require(type(preparation_deadline) in (float, int) and math.isfinite(preparation_deadline),
                'invalid monotonic preparation deadline')
        _remaining(preparation_deadline)
    # Output only: never accept cached authority or skip native validation.
    if authority_inspections is not None:
        require(type(authority_inspections) is list and not authority_inspections,
                'authority inspection output must be an empty list')
    inspected_authorities = []
    exe = checked_file(manifest['nodeBinary'])
    topology = read(checked_file(manifest['topology']))
    profile = topology['profile']
    network, wire, digest, economics = profile
    require(network == 'devnet-1' and sha256_file(wire) == digest == manifest['manifestSha256'], 'paid genesis pin differs')
    require(sha256_file(economics) == manifest['releaseProfileSha256'], 'release profile digest differs')
    require(topology.get('roleReleaseV2') == manifest.get('roleReleaseV2'), 'launch and topology ROLE release pins differ')
    require(topology.get('tb1Generation') == manifest.get('tb1Generation'), 'launch and topology TB1 generation pins differ')
    require(topology.get('paidFalcon') == manifest.get('paidFalcon'), 'launch and topology Falcon pins differ')
    from paid_direct_profile import direct_profile
    direct = direct_profile(manifest, topology)
    gc2_node = direct.node if direct else ()
    gc2_client = direct.reader if direct else ()
    falcon_args, falcon_metadata = falcon_pin(manifest.get('paidFalcon'), manifest['genesis'])
    generation_args, generation_metadata = generation_pin(manifest.get('tb1Generation'), manifest['genesis'])
    role_args, role_metadata = role_release_pin(manifest.get('roleReleaseV2'), manifest['genesis'])
    if generation_metadata is not None:
        from tb1_common_recovery_request import check_role_release_order
        check_role_release_order(generation_metadata['rules'], role_metadata)
    for node in topology['node']:
        check_falcon_argv(node['argv'], falcon_args)
        check_role_release_argv(node['argv'], role_args)
        check_generation_argv(node['argv'], generation_args, direct=direct)
    pin = json.loads(_preflight_output(
        [exe, '--print-paid-devnet-genesis', *profile, *gc2_node, *falcon_args, *role_args, *generation_args],
        60, preparation_deadline))
    require(pin.get('falconTrial') == falcon_metadata, 'native Falcon metadata differs')
    check_role_release_metadata(pin, role_metadata)
    check_generation_metadata(pin, generation_metadata)
    publisher_env = {}
    if direct is not None:
        direct.check_native(pin)
        _resident_imports()
        from testnet12_tb1_edge_worker import direct_holder
        direct_holder.validate(Path(wire).parent, manifest, topology, pin)
        if 'directRegistration' in pin:
            from testnet12_tb1_edge_worker.direct_preflight import require_supply
            from paid_direct_genesis import RESERVED_VERSION
            if pin.get('tb1CarriageVersion') == RESERVED_VERSION:
                # Setup only. Every initial payment has a native position
                # check, and no Job template is installed at this stage.
                _resident_startup(Path(wire).parent,manifest,pin)
            else:
                require_supply(pin,direct.service)
            from testnet12_tb1_edge_worker import direct_launch, direct_publication
            root = Path(wire).parent
            resident = direct_launch._json(root,dict(path=str(root/'direct-resident-plan.json'),
                sha256=manifest['directService']['residentSha256']),32<<20)
            publisher_env = direct_publication.environment(root,resident)
    for key in ('network', 'manifestSha256', 'genesis', 'consensusParamsId', 'consensusScheduleId'):
        expected = network if key == 'network' else manifest[key]
        require(pin[key] == expected, f'node inspection differs for {key}')
    build = pin['build']
    require(re.fullmatch(r'[0-9a-f]{40}', manifest['sourceCommit']) and build['sourceCommit'] == manifest['sourceCommit']
            and build['privateIntegrationConfig'] is True, 'unexpected node build')
    clock = manifest['clock']
    env = os.environ.copy()
    for key in ('MISAKA_HEARTBEAT_PALW_PACKET', 'MISAKA_PRIVATE_SOURCE_ONLY', 'MISAKA_MOE3_SOURCE_REQUEST', 'MISAKA_T12_MOE3_SOURCE_REQUEST', 'MISAKA_PAID_DEVNET_CLOCK',
                'MISAKA_PAID_DEVNET_CLOCK_FROM_MS', 'KASPA_TEST_CLOCK_ISOLATED', 'MISAKA_PRIVATE_HEARTBEAT_PERMIT',
                'MISAKA_PRIVATE_HEARTBEAT_NONCE_DIR', 'MISAKA_HEARTBEAT_MAD2_PACKET', 'MISAKA_T12_HEARTBEAT_MAD2_PACKET',
                'MISAKA_PRIVATE_MOE3_SOURCE_REQUEST', 'MISAKA_PRIVATE_MOE3_LAUNCH_DIR', 'MISAKA_PRIVATE_MOE3_SIGNED_AWARD',
                'MISAKA_PRIVATE_FLOOR_PARENT'):
        env.pop(key, None)
    if clock['mode'] == 'accelerated':
        require(build['privateIntegrationClock'] is True, 'node lacks the isolated clock feature')
        command = Path(clock['command']).resolve(strict=True)
        require(read(command)['genesis'] == pin['genesis'], 'clock names another genesis')
        require(type(clock['originMs']) is int and clock['originMs'] > 0, 'invalid clock origin')
        env.update(KASPA_TEST_CLOCK_ISOLATED='1', MISAKA_PAID_DEVNET_CLOCK=str(command),
                   MISAKA_PAID_DEVNET_CLOCK_FROM_MS=str(clock['originMs']))
        if 'heartbeatPermit' in clock:
            require(Path(clock['heartbeatNonceDirectory']).is_absolute(), 'nonce directory must be absolute')
            env.update(MISAKA_PRIVATE_HEARTBEAT_PERMIT=clock['heartbeatPermit'],
                       MISAKA_PRIVATE_HEARTBEAT_NONCE_DIR=clock['heartbeatNonceDirectory'])
    else:
        require(clock == {'mode': 'wall'}, 'unknown clock configuration')

    directory = Path(manifest['sourceDirectory']).resolve(strict=True)
    require(directory.is_dir(), 'builder source directory is missing')
    nodes = topology['node']
    producer = manifest['sourceProducer']
    observers = observation_indices(manifest, len(nodes))
    require(type(producer) is int and 0 <= producer < len(nodes), 'source producer is outside the topology')
    ports, stores = set(), set()
    specs = []
    for index, node in enumerate(nodes):
        argv = node['argv']
        require(argv[:5] == ['--paid-devnet-node', *profile], 'node does not select pinned paid genesis')
        for flag, field in [('listen', 'p2p'), ('rpclisten-json', 'json'), ('rpclisten-borsh', 'borsh'), ('rpclisten', 'grpc'), ('evm-rpc-listen', 'evm')]:
            port = node['ports'][field]
            require(type(port) is int and 0 < port <= 65535 and port not in ports
                    and [arg for arg in argv if arg.startswith(f'--{flag}=')] == [f'--{flag}=127.0.0.1:{port}'],
                    'node ports differ from loopback topology')
            ports.add(port)
        apps = [Path(arg.split('=', 1)[1]) for arg in argv if arg.startswith('--appdir=')]
        require(len(apps) == 1 and apps[0].is_absolute(), 'expected one absolute node store')
        store = apps[0].resolve()
        require(store not in stores, 'two nodes share one store')
        stores.add(store)
        local_env = env.copy()
        if index == producer:
            require('--palw-produce' in argv, 'source node has no enabled PALW producer')
            fee = source_fee_pin(topology, argv)
            if fee is not None:
                pin['producerFeeInspection'] = dict(producer=index, tip=fee[0], entry=fee[1])
            local_env['MISAKA_MOE3_SOURCE_REQUEST'] = str(directory)
            local_env.update(publisher_env)
        specs.append(([exe, *argv], local_env, store))
    cli = checked_file(manifest['workerBinary'])
    version = _preflight_output([cli, '--version'], 30, preparation_deadline, text=True).split()
    require(manifest['sourceCommit'] in version, 'worker build commit differs')
    help_text = _preflight_output([cli, '--help'], 30, preparation_deadline, text=True)
    require('--paid-devnet-profile' in help_text and (not role_args or ROLE_RELEASE_FLAG in help_text)
            and all(flag in help_text for flag in gc2_client[::3])
            and (not falcon_args or FALCON_FLAG in help_text) and (not generation_args or GENERATION_FLAG in help_text),
            'worker lacks the pinned paid-devnet profile options')
    review = [cli, '--network', network, '--rpc', f"127.0.0.1:{nodes[observers[0]]['ports']['borsh']}",
              '--paid-devnet-profile', *profile[1:], *gc2_client, *falcon_args, *role_args, *generation_args, 'mining', 'review-continuous-awards', '--peers',
              *(f"127.0.0.1:{nodes[index]['ports']['borsh']}" for index in observers[1:])]
    if direct is not None and 'directRegistration' in pin and not long_run:
        require(not single and ordered and len(nodes) == 8 and pin['directRegistration']['version'] == 2
                and authority_inspections is None, 'expected the W10 resident two-Job supervisor')
        inventory = resident_pair_inventory(manifest, direct.service, resident)
        _resident_startup(root,manifest,pin)
        pin.update(inventory, observationNodes=observers, chainClockMode=clock['mode'], residentPair=True)
        _remaining(preparation_deadline)
        return pin, nodes, specs, [], set(), review
    resident_long = (long_run and direct is not None and pin.get('splitGenesis') is True
                     and 'directRegistration' in pin)
    workers = []
    award_jobs = {}
    award_sources = []
    miner_jobs = set()
    worker_jobs = []
    stages = {}
    outputs = set()
    models = {}
    decisions = {}
    relative = {}
    # Followers may precede the miner in the process list. Resolve their
    # manifest scope first without changing startup order.
    series_workers = {}
    for i, worker in enumerate(manifest['workers']):
        if worker['command'] != 'mine-paid-series':
            continue
        series = checked_file(worker['manifest'])
        digest = worker['manifest']['sha256']
        jobs = read(series)
        require(jobs['genesis'] == pin['genesis'], 'miner series belongs to another genesis')
        output = Path(worker['outbox']).resolve(strict=True)
        require(output.is_dir(), 'missing miner outbox')
        if single:
            require(not series_workers and len(jobs['assignments']) == 1 and 'follow_on' not in jobs
                    and 'modelIds' in worker and len(worker['modelIds']) == 1
                    and len(nodes) == 8 and pin['network'] == 'devnet-1',
                    'expected one independently identified paid Job')
        selectors = series_selectors(series, jobs, output)
        require((ordered and not resident_long) or not any(s.startswith('eligible-after:') for s in selectors),
                'eligible assignment needs a selected Final observer')
        expected = []
        model_ids = worker.get('modelIds')
        if 'modelIds' in worker or any(s.startswith('successor-of-job:') for s in selectors):
            require(isinstance(model_ids, list) and len(model_ids) == len(selectors),
                    'modelIds must identify each authorized job')
            model_ids = [hash64(model) for model in model_ids]
        for index, (entry, selector) in enumerate(zip(jobs['assignments'], selectors)):
            mine = read(series.parent / entry['mine_request'])
            require(mine['operation']['stage'] == 'mine', 'expected initial miner authorization')
            slot = unsigned(mine['slot'])
            if single:
                require(slot == 0 and not selector.startswith('successor-of-job:'),
                        'single inspection requires the original slot')
            scope = None
            if selector.startswith(('successor-of-job:', 'eligible-after:')):
                scope = digest
                relative.setdefault((selector, slot), []).append((digest, series, output))
            job = (selector, slot, scope)
            require(job not in miner_jobs, 'duplicate miner assignment and slot')
            miner_jobs.add(job)
            models[job] = model_ids[index] if model_ids else None
            if model_ids:
                from paid_model_admission_fleet import BASE
                model = models[job]
                require(model != BASE, 'BASE is recovery only')
                accepted = hash64(read(series.parent / entry['request'])['accepted'])
                require(decisions.setdefault(model, accepted) == accepted and
                        len(set(decisions.values())) == len(decisions), 'model and accepted decision disagree')
            expected.append((entry['assignment'], job))
        series_workers[i] = series, output, expected
    for i, worker in enumerate(manifest['workers']):
        seat = worker['node']
        require(type(seat) is int and 0 <= seat < len(nodes), 'worker needs a local node index')
        command = [cli, '--network', network, '--rpc', f"127.0.0.1:{nodes[seat]['ports']['borsh']}",
                   '--paid-devnet-profile', *profile[1:], *gc2_client, *falcon_args, *role_args, *generation_args, 'mining']
        if worker['command'] == 'mine-paid-series':
            series, output, expected = series_workers[i]
            worker_jobs.append(expected)
            command += ['mine-paid-series', '--manifest', series, '--outbox', output]
            if long_run or ordered:
                command += ['--manifest-sha256', worker['manifest']['sha256']]
            if ordered and not resident_long:
                command += ['--after-selected-final']
        else:
            require(worker['command'] == 'follow-paid-claim', 'expected a normal paid worker')
            request = checked_file(worker['request'])
            grant = read(request)
            operation = grant['operation']
            require(isinstance(worker['assignment'], str), 'follower requires a CLI assignment')
            selector, slot = job_selector(worker['assignment']), unsigned(grant['slot'])
            if single:
                require(slot == 0 and not selector.startswith('successor-of-job:'),
                        'single inspection requires the original slot')
            scope = None
            if selector.startswith(('successor-of-job:', 'eligible-after:')):
                candidates = relative.get((selector, slot), [])
                if 'seriesManifestSha256' in worker:
                    candidates = [c for c in candidates if c[0] == worker['seriesManifestSha256']]
                require(len(candidates) == 1, 'relative follower needs one matching miner series')
                scope, series, outbox = candidates[0]
            else:
                require('seriesManifestSha256' not in worker, 'unexpected series scope for concrete follower')
            job = (selector, slot, scope)
            worker_jobs.append([(None, job)])
            stages.setdefault(job, set()).add(operation['stage'])
            if operation['stage'] == 'award':
                award_jobs[len(workers)] = job
                authority = operation['source_authority']
                peer = authority.get('expected_producer_peer')
                if 'expected_producer_peer' in authority:
                    require(isinstance(peer, str) and peer.strip() and seat == producer,
                            'pinned award request must use the source producer RPC')
                total = authority.get('session_max_requests')
                if 'session_max_requests' in authority:
                    require(type(total) is int and 0 < total <= 65535, 'invalid shared source request limit')
                award_sources.append((peer, total, authority['max_requests']))
                path = Path(authority['directory'])
                require(path.is_absolute() and path.resolve(strict=True) == directory
                        and type(authority['max_requests']) is int and 0 < authority['max_requests'] <= 65535,
                        'award grant differs from producer source directory')
            output = Path(worker['outputPacket']).resolve()
            require(output.parent.is_dir(), 'missing signed packet directory')
            command += ['follow-paid-claim', '--assignment', worker['assignment'], '--request', request,
                        '--output-packet', output, '--watch-until-daa', str(worker['watchUntilDaa'])]
            if scope is not None:
                command += ['--series-manifest', series, '--series-sha256', scope, '--series-outbox', outbox]
        require(output not in outputs, 'workers share a signed packet output')
        outputs.add(output)
        workers.append(command)
    expected_count = len(stages) == 1 if single else len(stages) >= 2
    require(miner_jobs == stages.keys() and expected_count and all(roles == {'replay', 'final', 'award'} for roles in stages.values()),
            'each continuous drill job needs replay, Final and award authorizations')
    # Legacy manifests omit both fields. Never let one follower bypass the
    # producer check or spend outside another follower's directory-wide cap.
    require(len({(peer, total) for peer, total, _ in award_sources}) == 1,
            'award followers disagree on producer peer or shared source request limit')
    peer, total, _ = award_sources[0]
    if peer is not None or total is not None:
        pin['awardSource'] = dict(node=producer, peer=peer, sessionMaxRequests=total,
                                  maxRequests=[cap for _, _, cap in award_sources])
    grants = {job: {stage: [] for stage in ('mine', 'replay', 'final', 'award')} for job in miner_jobs}
    eligible = {}
    openings = {}
    reports = _authority_reports(workers, preparation_deadline, inspection_workers)
    for worker, inspected, expected in zip(manifest['workers'], reports, worker_jobs, strict=True):
        inspected_authorities.append(inspected)
        if worker['command'] == 'mine-paid-series':
            require(inspected['genesis'] == pin['genesis'], 'inspected miner genesis differs')
            stage, records = 'mine', inspected['jobs']
        else:
            stage, records = inspected['stage'], [inspected]
        require(len(records) == len(expected), 'inspected worker job count differs')
        for record, (raw, job) in zip(records, expected):
            if raw is not None:
                # JSON comparison keeps false, 0 and 0.0 distinct across CLI inspection.
                require(json.dumps(record['assignment'], sort_keys=True) == json.dumps(raw, sort_keys=True),
                        'inspected miner series assignment differs')
            elif job[2] is not None:
                require(isinstance(record['assignment'], dict) and job_selector(record['assignment']) == job[0]
                        and record.get('seriesManifestSha256') == job[2], 'inspected relative follower scope differs')
            else:
                require(job_selector(record['assignment']) == job[0], 'inspected follower assignment differs')
            require(unsigned(record['slot']) == job[1], 'inspected worker slot differs')
            require(job in grants, 'inspected worker differs from authorized assignment or slot')
            points = {(p['transactionId'], p['index']) for p in record['fundingInputs']}
            require(points, 'worker has no carrier funding inputs')
            opening = record['jobOpening']
            openings.setdefault(job, []).append((stage, opening))
            if stage == 'mine':
                eligible[job] = {hash64(actor) for actor in record['eligibleReplayActors']}
                require(eligible[job], 'no independent G14 actor for this job')
                if long_run:
                    require(len(eligible[job]) == len(record['eligibleReplayActors'])
                            and eligible[job].isdisjoint([record['producerActor'], record['executorActor']]),
                            'ineligible paid reviewer')
                if single or ordered:
                    require(len(eligible[job]) == len(record['eligibleReplayActors']) == 3
                            and eligible[job].isdisjoint([record['producerActor'],record['executorActor']]),
                            'ineligible first Job reviewer')
            if stage == 'replay':
                grants[job][stage].append((hash64(record['actor']), points))
            else:
                grants[job][stage].append(points)
    for job, stages_for_job in grants.items():
        registered = next(o for stage, o in openings[job] if stage == 'mine')
        for stage, opening in openings[job]:
            token_only = stage in ('final', 'award') and opening['source'] is None and opening['tokenizer'] is None
            require(opening['tokenRoot'] == registered['tokenRoot'] and (token_only or opening == registered),
                    'worker job opening differs from registered job')
        by_actor = {actor: [] for actor in eligible[job]}
        for actor, points in stages_for_job['replay']:
            if long_run or ordered:
                require(actor in by_actor, 'unexpected paid replay authority')
            if actor in by_actor:
                by_actor[actor].append(points)
        require(all(by_actor.values()), 'missing replay authority for an eligible G14 actor')
        if single or ordered:
            require(len(stages_for_job['replay']) == len(by_actor)
                    and all(len(choices) == 1 for choices in by_actor.values()), 'unexpected first Job replay authority')
        stages_for_job['replay'] = by_actor
    reserved = set()
    for arg in nodes[producer]['argv']:
        if arg.startswith('--palw-fee-outpoint='):
            tx, index = arg.split('=', 1)[1].split(':')
            reserved.add((hash64(tx), int(index)))
    if resident_long:
        own = _resident_points(direct.service, resident, direct_holder._allocation(root,pin))
        require(reserved.isdisjoint(own), 'producer fee overlaps a resident reservation')
        reserved.update(own)
    if single:
        require(peer and total == 3 and award_sources[0][2] == 3,
                'wrong private producer or shared request limit')
        require(len(grants) == 1 and len(award_jobs) == 1 and len(decisions) == 1
                and len(workers) == 6 and _disjoint_funding(grants, reserved),
                'incomplete or conflicting first Job authorities')
        _remaining(preparation_deadline)
        if not parent:
            return dict(scope='isolated_single_job_inspection', genesis=pin['genesis'],
                        jobCount=1, inspected=len(inspected_authorities), model=next(iter(decisions)),
                        signingAuthorized=False, launchAuthorized=False, qualification=False)
    else:
        require(independent_worker_funding(grants, reserved), 'authorized workers have conflicting carrier funding inputs')
    pin['awardJobs'] = {str(i): dict(slot=job[1], model=models[job]) for i, job in award_jobs.items()}
    if decisions:
        require(all(models.values()), 'cannot mix identified and unidentified award jobs')
        pin['modelDecisions'] = decisions
        pin['modelJobCounts'] = {m: list(models.values()).count(m) for m in decisions}
    if resident_long:
        require(ordered and decisions and 'awardSource' in pin, 'missing independent paid workers')
        _resident_startup(root,manifest,pin)
        _combine_resident(pin,direct.service,resident)
    if 'fleetRegistry' in manifest:
        from paid_model_admission_fleet import BASE, expected_ids
        registry = read(checked_file(manifest['fleetRegistry']))['classes']
        registered = expected_ids([r['classId'] for r in registry], initial=pin.get('genesisModels'))
        require(set(decisions) == set(registered) - {BASE}, 'fleet requires exactly the five registered paid models'
                if 'genesisModels' in pin else 'fleet requires exactly the six registered paid models')
        pin['fleetRoots'] = {r['classId']: hash64(r['artifactRoot']) for r in registry}
        pin['minerIndices'] = sorted(series_workers)
        pin['workerModels'] = [sorted({models[job] for _, job in group}) for group in worker_jobs]
        required_pairs(pin)
    pin['observationNodes'] = observers
    pin['chainClockMode'] = clock['mode']
    if long_run:
        from tb1_paid_limits import inventory
        if resident_long:
            require(pin['fleetRoots'] == direct.service['pin']['fleetRoots'], 'different paid fleet roots')
            inventory(manifest, pin, len(nodes), inspected_authorities, reserved, direct_models=direct.service['models'])
        else:
            inventory(manifest, pin, len(nodes), inspected_authorities, reserved)
    _remaining(preparation_deadline)
    if authority_inspections is not None:
        authority_inspections.extend(inspected_authorities)
    return pin, nodes, specs, workers, set(award_jobs), review


def rpc(node, method, args=None):
    with closing(WsRpc(port=node['ports']['json'], timeout=3)) as peer:
        return peer.call(method, args or {})


class BranchChanges:
    """Observe transitions on one live node and confirm the common fork on every peer."""
    def __init__(self, index, nodes):
        require(0 <= index < len(nodes), 'reorg observer index is outside the topology')
        self.index = index
        self.node = nodes[index]
        self.previous = None
        self.events = []

    @staticmethod
    def path(node, start):
        return rpc(node, 'getVirtualChainFromBlock', dict(startHash=start, includeAcceptedTransactionIds=False))

    @staticmethod
    def header(node, block):
        result = rpc(node, 'getBlock', dict(hash=block, includeTransactions=False))['block']
        require(result['header']['hash'] == result['verboseData']['hash'] == block, 'reorg observation header differs')
        return result['header'], result['verboseData']

    def sample(self):
        current = hash64(rpc(self.node, 'getBlockDagInfo')['sink'])
        old = self.previous
        if old is None or old == current:
            self.previous = current
            return
        path = self.path(self.node, old)
        removed, added = path['removedChainBlockHashes'], path['addedChainBlockHashes']
        if removed and added:
            require(removed[0] == old, 'reorg removal does not start at the observed sink')
            old_header, _ = self.header(self.node, old)
            _, last_removed = self.header(self.node, hash64(removed[-1]))
            replacement = hash64(added[0])
            new_header, new_data = self.header(self.node, replacement)
            fork = hash64(last_removed['selectedParentHash'])
            require(new_data['selectedParentHash'] == fork, 'reorg suffixes do not share a fork block')
            fork_header, _ = self.header(self.node, fork)
            event = dict(oldSink=old, oldParentRoot=old_header['palwStateRoot'], removed=list(removed),
                         fork=fork, forkBlue=int(fork_header['blueScore']),
                         replacement=replacement, replacementBlue=int(new_header['blueScore']), forkStateRoot=new_header['palwStateRoot'])
            if event not in self.events:
                self.events.append(event)
        self.previous = current

    def between(self, first, second):
        for event in reversed(self.events):
            if first.award_blue <= event['forkBlue'] < event['replacementBlue'] <= second.award_blue:
                _, data = self.header(self.node, event['replacement'])
                if data['isChainBlock']:
                    return event
        return None

    def verify(self, nodes, pair, review):
        evidence = review['evidence']
        expected_ids = [peer['node'] for peer in review['peers']]
        require(len(nodes) == len(set(expected_ids)) == len(expected_ids) == 4, 'expected four independent reorg observers')
        for event in reversed(self.events):
            if not pair[0].award_blue <= event['forkBlue'] < event['replacementBlue'] <= pair[1].award_blue:
                continue
            for node, expected_id in zip(nodes, expected_ids):
                require(rpc(node, 'getInfo')['p2pId'] == expected_id, 'reorg observer differs from the award reviewer')
                path = self.path(node, event['oldSink'])
                if path['removedChainBlockHashes'] != event['removed'] or path['addedChainBlockHashes'][:1] != [event['replacement']]:
                    break
                old, old_data = self.header(node, event['oldSink'])
                replacement, new_data = self.header(node, event['replacement'])
                if (old_data['isChainBlock'] or old['palwStateRoot'] != event['oldParentRoot']
                        or not new_data['isChainBlock'] or new_data['selectedParentHash'] != event['fork']
                        or replacement['palwStateRoot'] != event['forkStateRoot']):
                    break
                tip, data = self.header(node, evidence['tip'])
                if not data['isChainBlock'] or tip['palwStateRoot'] != evidence['tipRoot']:
                    break
            else:
                return dict(event, observerNode=self.index, peerIds=expected_ids, reviewedTip=evidence['tip'])
        raise ValueError('four nodes did not confirm a branch replacement between the two verified awards')


@dataclass(frozen=True)
class ObservedAward:
    claim: str
    block: str
    original: str
    close: str
    slot: int
    award_blue: int
    award_daa: int
    original_blue: int
    close_blue: int
    liability_until: int
    source: str
    work: str
    reservation: str
    final_marker: str
    model: str | None = None

    def matches(self, evidence):
        if self.model is not None and evidence.get('model') != self.model:
            return False
        return (self.claim, self.block, self.original, self.close, self.slot, self.award_blue, self.award_daa,
                self.close_blue, self.liability_until, self.source, self.work, self.reservation, self.final_marker) == (
            evidence['claim'], evidence['award'], evidence['original'], evidence['execClose'], evidence['slot'],
            evidence['awardBlue'], evidence['awardDaa'], evidence['registrationBlue'], evidence['liabilityUntil'],
            evidence['source'], evidence['work'], evidence['reservation'], evidence['finalMarker'])


def same_reviewed_model(pair, evidence):
    first, second = evidence['first'], evidence['second']
    require(pair[0].matches(first) and pair[1].matches(second),
            'review output does not match both observed awards')
    return hash64(first['model']) == hash64(second['model'])


def award_pair(node, records, restart_binding=None, builder_claim=None, reorg=None, baseline=None, excluded=()):
    # Builder observations nominate pairs. The Rust reviewer reconstructs the
    # chosen pair independently at the historical state on all four peers.
    headers = {}
    def selected(block):
        block = hash64(block)
        if block not in headers:
            body = rpc(node, 'getBlock', {'hash': block, 'includeTransactions': False})['block']
            header, data = body['header'], body['verboseData']
            require(header['hash'] == data['hash'] == block, 'builder observation header hash differs')
            headers[block] = header if data['isChainBlock'] else None
        return headers[block]

    floor = None
    if baseline is not None:
        header = selected(baseline)
        require(header is not None, 'worker-start checkpoint left the selected chain')
        floor = int(header['blueScore'])
    confirmed = {}
    for record in records:
        claim = hash64(record['claim'])
        award = selected(record['awardBlock'])
        if award is None:
            continue
        close = selected(record['execClose'])
        original = selected(record['originalBlock'])
        require(close is not None and original is not None, 'selected award lacks selected Original or EXEC close')
        if floor is not None and min(int(h['blueScore']) for h in (close, original, award)) <= floor:
            continue
        until = record['liabilityUntil']
        require(type(until) is int and until >= 0, 'award lacks its Ticket liability deadline')
        row = ObservedAward(claim, record['awardBlock'], record['originalBlock'], record['execClose'], record['slot'],
                            int(award['blueScore']), int(award['daaScore']), int(original['blueScore']),
                            int(close['blueScore']), until, record['sourceBlock'], record['work'],
                            record['reservation'], record['finalMarker'], record.get('expectedModel'))
        require(confirmed.setdefault(claim, row) == row, 'builders observed different awards for one claim')
    ordered = sorted(confirmed, key=lambda claim: confirmed[claim].award_blue)
    for later, second in enumerate(ordered):
        b = confirmed[second]
        for earlier in range(later - 1, -1, -1):
            first = ordered[earlier]
            a = confirmed[first]
            if (a, b) in excluded or (a.model is not None and b.model is not None and a.model != b.model):
                continue
            if reorg is not None and reorg.between(a, b) is None:
                continue
            if builder_claim is not None and builder_claim not in (first, second):
                continue
            if restart_binding and (restart_binding['close'], restart_binding['slot']) not in ((a.close, a.slot), (b.close, b.slot)):
                continue
            if a.award_blue < b.award_blue and a.original_blue < b.close_blue and b.award_daa <= min(a.liability_until, b.liability_until):
                return a, b
    return None


def publish_review(path, record):
    with tempfile.NamedTemporaryFile(dir=path.parent, mode='w') as staged:
        json.dump(record, staged)
        staged.write('\n')
        staged.flush()
        os.fsync(staged.fileno())
        os.link(staged.name, path)
    fd = os.open(path.parent, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def restart_input(path, limit):
    require(path.is_file() and not path.is_symlink() and path.stat().st_size <= limit,
            'missing or invalid miner restart input')
    raw = path.read_bytes()
    row = json.loads(raw)
    require(isinstance(row, dict), 'invalid miner restart input')
    return row, hashlib.sha256(raw).hexdigest()


def slot_attempt_id(key):
    return hashlib.blake2b(b'MISAKA/miner/certified-registration-key/v1' + bytes.fromhex(hash64(key))).hexdigest()


def attempt_name(genesis, identity, slot):
    raw = bytes.fromhex(hash64(genesis) + hash64(identity)) + unsigned(slot).to_bytes(8, 'big')
    return '.palw-attempt-' + hashlib.blake2b(b'MISAKA/miner/certified-attempt/v1' + raw).hexdigest() + '.json'


class MinerRestart:
    """Crash one owned miner after its certified attempt is durable, before it publishes a result."""

    def __init__(self, index, workers, genesis):
        require(0 <= index < len(workers), 'restart worker index is outside the manifest')
        command = workers[index]
        require('mine-paid-series' in command, 'restart worker must be a mine-paid-series process')
        manifest = Path(command[command.index('--manifest') + 1])
        job = read(manifest)['assignments'][0]
        self.slot = unsigned(read(manifest.parent / job['mine_request'])['slot'])
        selector = job['assignment']
        name = hash64(selector) if isinstance(selector, str) else 'successor-of-' + hash64(selector['successor_of'])
        self.directory = Path(command[command.index('--outbox') + 1]) / name
        self.registration = self.directory / 'registration.json'
        self.original = self.directory / 'original.json'
        self.miss = self.directory / 'original.json.miss.json'
        require(not self.registration.exists() and not self.original.exists() and not self.miss.exists()
                and not any(self.directory.glob('.palw-attempt-*.json')), 'restart drill needs a fresh first assignment')
        self.index = index
        self.genesis = genesis
        self.record = None

    def inject_if_ready(self, workers, roles, timing=None):
        if self.record is not None:
            return
        process = roles[self.index]
        require(process.poll() is None and not self.original.exists() and not self.miss.exists(),
                'miner completed or published before the requested crash boundary')
        # registration_resume writes the slot guard first, then the signed
        # transaction guard. Neither directory order nor mtime identifies them.
        attempts = {p.name for p in self.directory.glob('.palw-attempt-*.json')}
        if len(attempts) < 2:
            return
        require(len(attempts) == 2, 'ambiguous certified miner attempt')
        stage, signed = restart_input(self.registration, 16 << 20)
        require(stage['genesis'] == self.genesis, 'miner restart inputs belong to another genesis')
        candidates = {}
        common = None
        for name in sorted(attempts):
            path = self.directory / name
            row, digest = restart_input(path, 4096)
            identity = hash64(row['registration_tx'])
            require(unsigned(row['slot']) == self.slot and row['genesis'] == self.genesis
                    and name == attempt_name(self.genesis, identity, self.slot), 'wrong certified miner attempt file')
            scope = dict(genesis=self.genesis, slot=self.slot, close=hash64(row['close']),
                         certificate=hash64(row['certificate']))
            require(row == dict(scope, registration_tx=identity) and common in (None, scope),
                    'certified miner bindings disagree')
            common = scope
            candidates[identity] = dict(name=name, sha256=digest)
        # The two journals have the same schema. Only the four-node review
        # distinguishes the signed carrier from the registration-key guard.
        snapshot = dict(binding=common, registrationSha256=signed, candidates=candidates)
        require(not self.original.exists() and not self.miss.exists(), 'miner published before crash injection')
        process.kill()
        require(process.wait() == -signal.SIGKILL, 'miner did not stop at the injected crash')
        require(not self.original.exists() and not self.miss.exists(), 'miner published while crash was being injected')
        self.check_snapshot(snapshot)
        replacement = (timing.start(self.index, workers[self.index], subprocess.Popen) if timing
                       else subprocess.Popen(workers[self.index]))
        roles[self.index] = replacement
        self.record = dict(worker=self.index, stoppedPid=process.pid, resumedPid=replacement.pid, **snapshot)

    def check_snapshot(self, record):
        paths = {self.directory / item['name']: item['sha256'] for item in record['candidates'].values()}
        require(set(self.directory.glob('.palw-attempt-*.json')) == set(paths),
                'certified attempt files changed across restart')
        paths[self.registration] = record['registrationSha256']
        require(all(p.is_file() and not p.is_symlink() and sha256_file(p) == digest for p, digest in paths.items()),
                'registration or certified attempt changed across restart')

    def verify(self, evidence):
        require(self.record is not None, 'two awards observed before requested restart')
        record = self.record
        self.check_snapshot(record)
        binding = record['binding']
        matches = [job for job in (evidence['first'], evidence['second']) if
                   (job['execClose'], unsigned(job['slot'])) == (binding['close'], binding['slot'])]
        require(evidence['genesis'] == self.genesis and len(matches) == 1
                and matches[0]['execCertificate'] == binding['certificate']
                and self.original.is_file() and not self.original.is_symlink() and not self.miss.exists(),
                'verified awards do not include the interrupted miner attempt')
        job = matches[0]
        # A rewrapped shared EXEC cannot establish that the selected
        # carrier is the interrupted miner's original signed transaction.
        tx, key = hash64(job['registrationTx']), hash64(job.get('registrationKey'))
        slot_id = slot_attempt_id(key)
        require({tx, slot_id} == set(record['candidates']), 'verified awards do not include the interrupted miner attempt')
        carrier, guard = record['candidates'][tx], record['candidates'][slot_id]
        digest = sha256_file(self.original)
        require(job.get('recoveredOriginalSha256') == digest, 'four-node review did not authenticate the recovered Original file')
        return dict(record, claim=job['claim'], originalSha256=digest, registrationKey=key,
                    binding=dict(binding, registration_tx=tx), attemptSha256=carrier['sha256'], attemptFile=carrier['name'],
                    slotBinding=dict(binding, registration_tx=slot_id), slotAttemptSha256=guard['sha256'], slotAttemptFile=guard['name'])


def required_pairs(pin):
    """Count distinct authorized miner jobs, not duplicate builder grants."""
    decisions = pin.get('modelDecisions', {})
    if not decisions:
        return set()
    counts = pin['modelJobCounts']
    require(set(counts) == set(decisions) and all(unsigned(n) >= 2 for n in counts.values()),
            'need at least two distinct authorized jobs per award model')
    return set(decisions)


def confirm_decisions(peers, baseline, pin):
    """Verify the selected Genesis opening or the accepted decision block."""
    from paid_model_admission_fleet import bind_initial, selected_reference
    from paid_model_admission_fleet import TipMoved, pin as check_pin, read_admission, read_classes, registration, selected_economics, verdict
    before = check_pin(peers, baseline, pin)
    daa = before['checkpoint']['daa']
    virtual = before['nodes'][0]['virtualDaa']
    point = dict(block=baseline, daa=daa, virtualDaa=virtual, nowDaa=max(virtual, min(daa + 1, 2**64 - 1)))
    expected = {}
    roots = pin.get('fleetRoots', {})
    for peer in peers:
        table = read_classes(peer, point)
        committee = read_admission(peer, '', point)
        for model, accepted in pin['modelDecisions'].items():
            reg = registration(table, model, point)
            result = read_admission(peer, model, point)
            if (table['status'] == 'clock_mismatch' or committee['status'] == 'point_mismatch'
                    or result['status'] == 'point_mismatch'):
                raise TipMoved('admission point moved')
            if result["status"] == "observed":
                bind_initial(pin, model, result["model"])
            require(verdict(reg, result, committee) == 'authorized' and reg['classStatus'] == 'Active',
                    'model not active and authorized at worker start')
            row = result['model']
            require(selected_reference(row) == accepted and row['containerBinding'] is not None
                    and row['registeredTirInventoryRoot'] == reg['artifactRoot']
                    and (not roots or roots[model] == reg['artifactRoot']), 'wrong model decision, binding or root')
            if roots or pin.get('requireSelectedEconomics'):
                economic_status = selected_economics(row, point)
                require(economic_status == 'observed', f'fleet model {model} at worker start: {economic_status}')
            require(expected.setdefault(model, (reg, result)) == (reg, result), 'different model views at worker start')
    after = check_pin(peers, baseline, pin)
    require(before['checkpoint'] == after['checkpoint'] and before['nodes'] == after['nodes'],
            'checkpoint or peer changed before worker start')
    return dict(point=dict(point, blue=unsigned(before['checkpoint']['blue'])), models=expected, nodes=before['nodes'])


def failure_path(report, index):
    return report.with_name(f'{report.name}.worker-{index}.failure.json')


def observe_worker_exits(pin, roles, failures, report=None, *, aborting=False):
    """Only an isolated, model-specific exit may leave other workers running.

    Keep the failure in the final verdict even if other actors finish that
    model's duties. Never retry a signer or terminate its other obligations.
    """
    fatal = None
    new_events = []
    for index, role in enumerate(roles):
        status = role.poll()
        if status in (None, 0) or index in failures:
            continue
        # Expiry after a signed packet can surface as 38. Never infer an
        # unsigned refusal from a generic or model exit code. Only observe
        # termination of a dedicated miner. Its responders keep their duties.
        models = pin['workerModels'][index] if 'fleetRoots' in pin else []
        isolated = (len(models) == 1 and status == -signal.SIGTERM and index in pin['minerIndices']
                    and models[0] in pin['modelDecisions'])
        record = dict(worker=index, model=models[0] if len(models) == 1 else None, models=models,
                      pid=role.pid, exitCode=status, reason='stopped' if isolated else 'fatal_exit',
                      observedMonotonicNs=time.clock_gettime_ns(time.CLOCK_MONOTONIC))
        failures[index] = record
        new_events.append(dict(outcome='paid_worker_failed', qualification=False, **record))
        if not isolated and fatal is None:
            fatal = f'paid worker {role.pid} exited with {status}'
    for event in new_events:
        if report is not None:
            publish_review(failure_path(report, event['worker']), event)
        print(json.dumps(event), flush=True)
    # Poll the whole batch before refusing it. No further workers are
    # launched or retried after a fatal exit has been observed.
    if fatal is not None and not aborting:
        raise ValueError(fatal)


def incomplete_pairs(report, required, reviewed, failures, **details):
    publish_review(report, dict(outcome='incomplete_model_award_pairs', qualification=False,
                                reviews=reviewed, missingModels=sorted(required - reviewed.keys()),
                                workerFailures=list(failures.values()), **details))


def pending_receipts(receipts, reviewed):
    return [r for r in receipts if r.get('expectedModel') not in reviewed]


def current_reviews(observers, reviewed):
    # Distinct reviews can be at different tips. Recheck selection of every
    # reviewed tip on all four observers. Do not claim common-tip settlement.
    from palw_fleet_pin import identity, selected
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=n['ports']['json'], timeout=10))) for n in observers]
        identities = [identity(p) for p in peers]
        require(len({n['peer'] for n in identities}) == 4, 'award observers not distinct')
        for review in reviewed.values():
            evidence = review['evidence']
            require({p['node'] for p in review['peers']} == {n['peer'] for n in identities}
                    and all(n['genesis'] == evidence['genesis'] for n in identities),
                    'award reviewer identity changed')
            headers = [selected(p, evidence['tip']) for p in peers]
            require(all(h == headers[0] and h['palwCommitment'] == evidence['tipRoot'] for h in headers),
                    'earlier award review no longer selected')
        require([identity(p) for p in peers] == identities, 'import changed after award reviews')
    return dict(outcome='four_node_model_award_pairs', reviews=reviewed, qualification=False,
                settlement='NOT_CHECKED', successor='NOT_CHECKED', cadence='NOT_CHECKED')


def spawn_node(argv, env, *, stdout=None):
    # Preserve the inspected node arguments, including paths with spaces. Only
    # the Mac child needs a larger main stack, even with RUST_MIN_STACK set.
    prefix = node_stack_prefix()
    if prefix:
        env = {k: v for k, v in env.items() if k not in ('BASH_ENV', 'ENV')}
    if stdout is not None:
        return subprocess.Popen([*prefix, *argv], env=env, stdout=stdout)
    return subprocess.Popen([*prefix, *argv], env=env)


def supervise(pin, nodes, specs, workers, award_workers, review, report, restart=None, delay=None, reorg=None, fresh=False, timing=None, *, first_final=None):
    direct = None
    if 'tb1DirectService' in pin:
        from testnet12_tb1_edge_worker.direct_fleet import Fleet
        require(first_final is not None, 'W10 requires a bound session')
        direct = Fleet(first_final, pin, nodes, rpc)
    clock = getattr(first_final, 'clock', None)
    long_clock = clock if clock and clock.long else None
    require(not long_clock or report is None, 'long runs cannot stop after a pair of awards')
    observer_indices = observation_indices({'observation_nodes': pin.get('observationNodes', list(range(4)))}, len(nodes))
    observers = [nodes[index] for index in observer_indices]
    children = []
    final_process = None
    roles = []
    observed = {}
    receipts = []
    mixed_pairs = set()
    reviewed = {}
    failures = {}
    required = required_pairs(pin) if report is not None else set()
    multiple = len(required) > 1
    if multiple:
        require(restart is None and delay is None and reorg is None,
                'single-pair fault drills require a dedicated report')
        fresh = True
    admission = None
    delayed_claim = None
    resources = ExitStack()
    reward_watch = None
    trace = None
    last_review_tip = None
    retry_after = 0
    verifier = None
    review_output = None
    pair = None
    if report is not None:
        require(report.parent.is_dir() and not os.path.lexists(report), 'award report needs a new output path')
        if multiple:
            require(all(not os.path.lexists(report.with_name(report.name + '.' + m + '.json')) for m in required),
                    'per-model award reports need new output paths')
            require(all(not os.path.lexists(failure_path(report, i)) for i in range(len(workers))),
                    'worker failure reports need new output paths')

    def healthy():
        if first_final is not None:
            first_final.tick()
        for child in children:
            require(child.poll() is None, f'node process {child.pid} stopped')
        for _, _, store in specs:
            volume = store
            while not volume.exists():
                volume = volume.parent
            room = shutil.disk_usage(volume)
            require(room.free > (12 << 30) + (300 << 20), 'node volume approaching 12 GiB reserve')
            if getattr(first_final, 'series', None) and not roles:
                require(room.free >= max(8 << 30, (room.total // 1000) * 50) + 9_770_922,
                        'insufficient paid source retention space')

    def interrupt(*_):
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, interrupt)
    try:
        ids = set()
        def start(index):
            argv, env, _ = specs[index]
            healthy()
            if 'MISAKA_PRIVATE_HEARTBEAT_NONCE_DIR' in env:
                Path(env['MISAKA_PRIVATE_HEARTBEAT_NONCE_DIR']).mkdir(mode=0o700, exist_ok=True)
            if direct is not None and long_clock:
                # Keep the normal console output separate per node. No pipe
                # or second logger can delay a holder while the observer reads.
                from devnet_court_traffic import capture
                with capture(first_final, index) as stream:
                    children.append(spawn_node(argv, env, stdout=stream))
            else:
                children.append(spawn_node(argv, env))

        def await_identity(index):
            node = nodes[index]
            deadline = time.monotonic() + 300
            while True:
                healthy()
                try:
                    status = rpc(node, 'getPalwNodeStatus')
                    peer_id = rpc(node, 'getInfo')['p2pId']
                except (RuntimeError, OSError):
                    require(time.monotonic() < deadline, 'node startup timeout')
                    time.sleep(.5)
                    continue
                require(status['genesisHash'] == pin['genesis'] and all(status[k] == pin[k] for k in
                        ('consensusParamsId', 'consensusScheduleId')), 'running node differs from inspected profile')
                require(peer_id and peer_id not in ids, 'duplicate node identity')
                source = pin.get('awardSource')
                if source and source['node'] == index and source['peer'] is not None:
                    require(source['peer'] == peer_id, 'running source producer differs from award grants')
                ids.add(peer_id)
                break
        fee = pin.get('producerFeeInspection')
        initial = [i for i in range(len(nodes)) if fee is None or i != fee['producer']]
        for index in initial:
            start(index)
        for index in initial:
            await_identity(index)
        if fee is not None:
            verify_source_fee([nodes[i] for i in initial], fee['tip'], fee['entry'])
            start(fee['producer'])
            await_identity(fee['producer'])
        for index, node in enumerate(nodes):
            for peer in nodes[index + 1:]:
                rpc(node, 'addPeer', {'peerAddress': {'ip': '127.0.0.1', 'port': peer['ports']['p2p']}, 'isPermanent': True})
        deadline = time.monotonic() + 300
        while not all(rpc(node, 'getServerInfo')['isSynced'] for node in nodes):
            healthy()
            require(time.monotonic() < deadline, 'nodes did not synchronize before worker startup')
            time.sleep(.5)
        if direct is not None:
            if pin.get('splitGenesis') is True:
                from devnet_shared_trace import Trace
                first_final.live_peers = sorted(ids)
                direct.begin_market(pin,workers,healthy)
                trace = Trace(first_final,pin,nodes)
                def observe_setup():
                    healthy()
                    trace.tick()
                observe_setup()
                direct.prepare(observe_setup)
            else:
                direct.prepare(healthy)
        baseline = None
        if fresh or pin.get('modelDecisions'):
            from paid_model_admission_fleet import TipMoved
            deadline = time.monotonic() + 300

            def check_window():
                require(time.monotonic() < deadline, 'no common worker-start checkpoint')

            while True:
                healthy()
                check_window()
                tips = {hash64(rpc(node, 'getBlockDagInfo')['sink']) for node in observers}
                if len(tips) == 1:
                    tip = tips.pop()
                    if pin.get('modelDecisions'):
                        with ExitStack() as stack:
                            peers = [stack.enter_context(closing(WsRpc(port=n['ports']['json'], timeout=10)))
                                     for n in observers]
                            try:
                                admission = confirm_decisions(peers, tip, pin)
                            except TipMoved:
                                check_window()
                                current = {hash64(rpc(n, 'getBlockDagInfo')['sink']) for n in observers}
                                if current != {tip}:
                                    continue
                                raise
                    check_window()
                    if fresh:
                        baseline = tip
                    break
                check_window()
                time.sleep(.5)
        if timing and report is None and 'fleetRoots' not in pin:
            from paid_session_rewards import RewardWatch
            reward_watch = RewardWatch(timing.directory.parent, timing.fleet, pin, nodes, workers, review, admission)
        if delay is not None:
            resources.enter_context(delay)
        if first_final is not None:
            selected_series = getattr(first_final, 'series', None)
            first_final.live_peers = sorted(ids)
            final_process = first_final.start(workers, admission['point']) if long_clock or selected_series else first_final.start()
            if (long_clock or selected_series) and trace is None:
                from devnet_shared_trace import Trace
                trace = Trace(first_final, pin, nodes)
                if long_clock:
                    # Sample the selected opening concurrently with worker
                    # startup. Never borrow the earlier preparation snapshot.
                    trace.tick()
        for index, command in enumerate(workers):
            if long_clock:
                first_final.tick()
            if multiple:
                observe_worker_exits(pin, roles, failures, report)
            if delay is not None and index == delay.index:
                command = command.copy()
                command[command.index('--rpc') + 1] = delay.endpoint
            capture = None
            if report is not None and index in award_workers:
                capture = resources.enter_context(tempfile.TemporaryFile())
                observed[index] = capture
            if timing and index in timing.configs:
                roles.append(timing.start(index, command, subprocess.Popen))
            else:
                roles.append(subprocess.Popen(command, stdout=capture))
        while True:
            if long_clock:
                if long_clock.sample(children, roles, first_final.checked):
                    require(first_final.checked and not failures and all(p.poll() is None for p in children)
                            and all(p.poll() in (0, None) for p in roles), 'paid run ended with incomplete observations')
                    # Duration alone is never the session verdict.
                    return
            healthy()
            if trace is not None:
                trace.tick()
            if timing and (report is None or 'fleetRoots' in pin):
                timing.check_capture()
            if reward_watch is not None:
                reward_watch.tick()
            if reorg is not None:
                reorg.sample()
            if restart is not None:
                restart.inject_if_ready(workers, roles, timing)
            observe_worker_exits(pin, roles, failures, report if multiple else None)
            # A selected pair completes the short diagnostic only. The resident
            # workers live inside the nodes. Even if every separate process
            # finished, continue measuring the same long session until its cap.
            if (long_clock is None and first_final is not None and getattr(first_final, 'series', None)
                    and first_final.checked and report is None and not failures
                    and all(role.poll() == 0 for role in roles)):
                return
            for index in failures:
                observed.pop(index, None)
            if failures and report is None and all(role.poll() is not None for role in roles):
                raise ValueError('paid fleet workers ended with model-specific failures')
            for index in tuple(observed):
                if roles[index].poll() == 0:
                    stream = observed.pop(index)
                    # This worker emits one terminal JSON line. Keep any preceding
                    # submission diagnostics out of the evidence record.
                    end = stream.seek(0, os.SEEK_END)
                    stream.seek(max(0, end - 16384))
                    lines = stream.read().splitlines()
                    require(lines, 'award worker exited without an outcome')
                    outcome = json.loads(lines[-1])
                    print(json.dumps(outcome), flush=True)
                    if outcome['outcome'] == 'unawarded_reservation_released':
                        # selected_replay returns success for this grant only.
                        # Even a delayed builder can expire without a packet.
                        require(unsigned(outcome['slot']) == pin['awardJobs'][str(index)]['slot']
                                and unsigned(outcome['expiresAt']) <= unsigned(outcome['stateDaa']),
                                'unawarded release differs from slot or selected parent DAA')
                        unsigned(outcome['released'])
                        hash64(outcome['claim'])
                        hash64(outcome['reservation'])
                        continue
                    if delay is not None and index == delay.index:
                        require(outcome['outcome'] == 'palw_awarded' and delay.delivery.done(),
                                'target builder did not report an award after a delivered binary frame delay')
                        delayed_claim = hash64(outcome['claim'])
                    if outcome['outcome'] == 'palw_awarded':
                        job = pin['awardJobs'][str(index)]
                        require(unsigned(outcome['slot']) == job['slot'], 'award worker reported another slot')
                        receipts.append(dict(outcome, expectedModel=job['model']))
            if report is not None and not observed and verifier is None:
                require(delay is None or delayed_claim is not None,
                        'delayed builder ended without an award')
                # Once every builder has exited, a new common tip cannot
                # supply a missing nomination. Still review any complete
                # independent models before recording the remaining failures.
                claims = {}
                for receipt in pending_receipts(receipts, reviewed):
                    claims.setdefault(receipt['expectedModel'], set()).add(receipt['claim'])
                require(any(len(ids) >= 2 for ids in claims.values()),
                        'authorized jobs ended with fewer than two distinct awards for any remaining model')
            if verifier is not None and verifier.poll() is not None:
                if verifier.returncode == 0:
                    review_output.seek(0)
                    result = json.load(review_output)
                    evidence = result['evidence']
                    require(result['outcome'] == 'four_node_award_overlap' and evidence['genesis'] == pin['genesis'],
                            'unexpected four-node award outcome or genesis')
                    # Legacy manifests may omit modelIds. In that case only the
                    # four-node review can distinguish mixed-model nominations.
                    if not same_reviewed_model(pair, evidence):
                        mixed_pairs.add(pair)
                        verifier = None
                        last_review_tip = None
                        continue
                    if restart is not None:
                        result['minerRestart'] = restart.verify(evidence)
                    if delay is not None:
                        record = delay.delivery.result()
                        confirmed = next(job for job in (evidence['first'], evidence['second']) if job['claim'] == delayed_claim)
                        require(confirmed['builderPacketSha256'] == record['packetSha256'] == sha256_file(delay.packet)
                                and record['heldNs'] >= delay.milliseconds * 1000000,
                                'four-node award did not confirm the packet retained during the requested delay')
                        result['builderRpcDelay'] = dict(record, claim=delayed_claim, worker=delay.index, pid=roles[delay.index].pid)
                    if reorg is not None:
                        result['selectedBranchRecovery'] = reorg.verify(observers, pair, result)
                    result['observationNodes'] = observer_indices
                    result['topologyNodeCount'] = len(nodes)
                    if fresh:
                        for node in observers:
                            selected = rpc(node, 'getBlock', {'hash': baseline, 'includeTransactions': False})['block']
                            require(selected['header']['hash'] == baseline and selected['verboseData']['isChainBlock']
                                    and int(selected['header']['blueScore']) < min(pair[0].close_blue, pair[1].close_blue),
                                    'fresh awards lost the common worker-start checkpoint')
                        result['workerStartBlock'] = baseline
                    if timing:
                        try:
                            result['paidInferenceTiming'] = timing.report(evidence, pin['chainClockMode'])
                        except NonConsecutiveAwards:
                            if not multiple or 'fleetRoots' not in pin:
                                raise
                            # Keep both verified awards, but a miss or another
                            # Job between them disqualifies this interval.
                            key = hashlib.sha256(b''.join(bytes.fromhex(a.claim + a.block) for a in pair)).hexdigest()
                            publish_review(report.with_name(report.name + '.nonconsecutive-' + key + '.json'),
                                           dict(outcome='nonconsecutive_awards', qualification=False, review=result))
                            mixed_pairs.add(pair)
                            verifier = None
                            last_review_tip = None
                            continue
                        if 'fleetRoots' in pin:
                            result.update(clockMode=pin['chainClockMode'], timingSourceCommit=pin['build']['sourceCommit'])
                    if admission is not None:
                        result['workerStartAdmission'] = admission
                    if multiple:
                        model = evidence['first']['model']
                        require(model in required and model not in reviewed, 'unexpected or repeated award model')
                        reviewed[model] = result
                        publish_review(report.with_name(report.name + '.' + model + '.json'), result)
                        if set(reviewed) != required:
                            verifier = None
                            last_review_tip = None
                            continue
                        result = current_reviews(observers, reviewed)
                    observe_worker_exits(pin, roles, failures, report if multiple else None)
                    if failures:
                        result.update(outcome='paid_fleet_worker_failure', qualification=False,
                                      workerFailures=list(failures.values()))
                    publish_review(report, result)
                    if first_final is not None and getattr(first_final, 'series', None):
                        while not first_final.checked:
                            healthy()
                            observe_worker_exits(pin, roles, failures, report)
                            time.sleep(.5)
                    require(not failures, 'paid fleet worker failure despite completed award pairs')
                    return
                require(verifier.returncode == 7, f'four-node award review failed with exit {verifier.returncode}')
                verifier = None
                retry_after = time.monotonic() + 10
            if report is not None and verifier is None and (delay is None or delayed_claim is not None) and len({r['claim'] for r in receipts}) >= 2:
                tips = {rpc(node, 'getBlockDagInfo')['sink'] for node in observers}
                if len(tips) == 1 and (tips != last_review_tip or time.monotonic() >= retry_after):
                    if restart is not None and restart.record is None:
                        require(observed, 'all award workers ended before the requested miner restart')
                        time.sleep(.05)
                        continue
                    try:
                        pair = award_pair(observers[0], pending_receipts(receipts, reviewed), restart.record['binding'] if restart else None, delayed_claim, reorg, baseline, mixed_pairs)
                    except (ValueError, RuntimeError):
                        if {rpc(node, 'getBlockDagInfo')['sink'] for node in observers} != tips:
                            continue
                        raise
                    last_review_tip = tips
                    retry_after = time.monotonic() + 10
                    if pair is None:
                        if not observed and {rpc(node, 'getBlockDagInfo')['sink'] for node in observers} == tips:
                            if reorg is not None:
                                raise ValueError('no verified award pair spans an observed selected branch replacement')
                            raise ValueError('authorized builders ended without a same-model selected pair within the first liability window')
                        time.sleep(.5)
                        continue
                    if review_output is None:
                        review_output = resources.enter_context(tempfile.TemporaryFile())
                    review_output.seek(0)
                    review_output.truncate()
                    command = [*review, '--first-claim', pair[0].claim, '--second-claim', pair[1].claim]
                    if restart is not None:
                        require(restart.record is not None and restart.original.is_file(), 'missing recovered Original for four-node review')
                        command += ['--recovered-original', restart.original]
                    if delay is not None:
                        command += ['--observed-award', delay.packet]
                    verifier = subprocess.Popen(command, stdout=review_output)
            delay_seconds = .05 if restart is not None and restart.record is None else 1
            if long_clock:
                delay_seconds = min(delay_seconds, max(0, long_clock.until - time.monotonic()))
                if trace is not None:
                    delay_seconds = trace.delay(delay_seconds)
            time.sleep(delay_seconds)
    except BaseException as exc:
        # Snapshot before sending termination signals. A cleanup SIGTERM
        # must never be counted as an observed model outage. Keep already
        # published reviews intact and omit exception text (may include argv).
        if multiple and not os.path.lexists(report):
            try:
                try:
                    observe_worker_exits(pin, roles, failures, report, aborting=True)
                finally:
                    incomplete_pairs(report, required, reviewed, failures,
                                     failureType=type(exc).__name__, startedWorkers=len(roles),
                                     verifierExitCode=verifier.poll() if verifier is not None else None)
            except Exception as save_error:
                raise exc from save_error
        raise
    finally:
        try:
            if reward_watch is not None:
                reward_watch.close()
        finally:
            if first_final is not None:
                first_final.stopped_ns = time.monotonic_ns()
            processes = ([verifier] if verifier is not None else []) + roles + children
            if final_process is not None:
                processes.append(final_process)
            for child in processes:
                if child.poll() is None:
                    child.terminate()
            for child in processes:
                child.wait()
            if first_final is not None:
                first_final.node_exits = [child.returncode for child in children]
                first_final.worker_exits = [role.returncode for role in roles]
            resources.close()
            if trace is not None:
                first_final.shared_trace = trace.close()


def start_timing(directory, manifest, pin, workers, report):
    """Keep the normal workers alive after an award when no early-stop report was requested."""
    capture = 'fleetRoots' in pin or report is None
    if report is None and 'fleetRoots' not in pin:
        from paid_model_admission_fleet import BASE
        models = required_pairs(pin)
        require(len(models) == 1 and BASE not in models,
                'full-run timing needs exactly one named paid model or a complete fleetRegistry')
        model, = models
        miners = [w for w in manifest['workers'] if w['command'] == 'mine-paid-series']
        require(pin['modelJobCounts'][model] == 2 and len(miners) == 1
                and miners[0].get('modelIds') == [model, model],
                'single-model timing requires exactly two jobs in one miner series')
    if report is None:
        pin['requireSelectedEconomics'] = True
    return PaidInferenceTiming(directory, workers, fleet=manifest if capture else None, report=report)


def close_integrated(observer, completed, long_run):
    """Always audit independent rows, including when the pair reader cannot close."""
    from devnet_suites import collect
    pair_checked = False
    saved = False
    try:
        if observer.series:
            from devnet_short_observer import close_series
            pair_checked = close_series(observer, completed)
        saved = True
    finally:
        output = observer.ledger.with_name(f"integrated-{time.time_ns()}.json")
        report = collect(observer.ledger, output, interrupted=not (completed and saved), trace=observer.shared_trace)
        print(json.dumps(dict(ledger=str(output), suites=report["suites"], passed=report["allReportedPass"],
                              marketClockObservation=report.get("marketClockObservation")),
                         ensure_ascii=False), flush=True)
    if long_run and completed:
        require(report["allReportedPass"], "incomplete integrated Devnet verification")
    elif completed:
        require(pair_checked and 'A05' in report['groups']['PARTIAL'],
                'incomplete two-Job Devnet observation')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=('inspect', 'inspect-first-job', 'run'))
    parser.add_argument('manifest', type=Path)
    parser.add_argument('--session-ledger', type=Path, help='fixed 46-case and TB1 plan for this run')
    parser.add_argument('--award-report', type=Path, help='save four-node evidence after one verified pair per named model (one pair for legacy manifests)')
    parser.add_argument('--inference-timing', type=Path, metavar='NEW_DIR',
                        help='measure fresh jobs on the local monotonic clock. For full-run capture use DIR/timing without --award-report and specify one model via modelIds or a complete fleetRegistry')
    parser.add_argument('--fresh-awards', action='store_true',
                        help='require both EXEC registrations and Originals after the common worker-start block')
    parser.add_argument('--restart-miner', type=int, metavar='WORKER_INDEX',
                        help='interrupt this miner after its first certified attempt and verify the recovered award')
    parser.add_argument('--delay-builder', nargs=2, type=int, metavar=('WORKER_INDEX', 'MILLISECONDS'),
                        help='delay one downstream binary WebSocket frame after this builder saves its award packet')
    parser.add_argument('--require-reorg', type=int, metavar='NODE_INDEX',
                        help='require this node to observe a selected-branch replacement between the two awards')
    args = parser.parse_args()
    if args.award_report and args.mode != 'run':
        parser.error('--award-report requires run')
    if args.inference_timing and args.mode != 'run':
        parser.error('--inference-timing requires run')
    if args.fresh_awards and not args.award_report:
        parser.error('--fresh-awards requires --award-report')
    if args.restart_miner is not None and not args.award_report:
        parser.error('--restart-miner requires --award-report')
    if args.require_reorg is not None and not args.award_report:
        parser.error('--require-reorg requires --award-report')
    if args.delay_builder and not args.award_report:
        parser.error('--delay-builder requires --award-report')
    started = time.monotonic()
    manifest_bytes = args.manifest.read_bytes()
    manifest = json.loads(manifest_bytes)
    first_final = None
    if args.mode == 'run':
        if not args.session_ledger:
            parser.error('run requires a fresh --session-ledger')
        from tb1_session import ready_for_launch, unique
        manifest = json.loads(manifest_bytes, object_pairs_hook=unique)
        launch_digest = hashlib.sha256(manifest_bytes).hexdigest()
        ready_for_launch(args.session_ledger, manifest, launch_digest=launch_digest)
        require('firstPaidFinal' in manifest, 'run needs fixed isolated session limits and a Final observer')
        if manifest['firstPaidFinal'].get('selectedSeries') is True and (
                args.restart_miner is not None or args.delay_builder or args.require_reorg is not None):
            parser.error('fault injection is separate from uninterrupted paid series')
        if 'longRunLimits' in manifest and args.award_report:
            parser.error('long run cannot use early-stop --award-report')
        from tb1_paid_watch import FirstFinal
        first_final = FirstFinal(args.manifest, args.session_ledger, manifest, started)
        if 'longRunLimits' not in manifest:
            first_final.bind_short_launch(started)
    if args.mode == 'inspect-first-job':
        # Bounded diagnostic only. No session deadline or grant is issued.
        print(json.dumps(inspect_first_job(manifest, preparation_deadline=time.monotonic()+180), indent=2))
        raise SystemExit(0)
    if args.inference_timing:
        args.fresh_awards = bool(args.award_report)
    pin, nodes, specs, workers, award_workers, review = prepare(
        manifest, preparation_deadline=first_final.prepare_until if first_final else None)
    if pin.get('residentPair') and (args.inference_timing or args.award_report):
        parser.error('resident pairs use selected observations, not external worker reports')
    if args.mode == 'inspect':
        print(json.dumps(pin, indent=2))
    else:
        require(sha256_file(args.manifest) == launch_digest, 'manifest changed during preflight')
        ready_for_launch(args.session_ledger, manifest, launch_digest=launch_digest)
        if first_final is not None:
            first_final.check_scope(pin, len(nodes))
        restart = MinerRestart(args.restart_miner, workers, pin['genesis']) if args.restart_miner is not None else None
        if args.delay_builder and args.delay_builder[0] not in award_workers:
            parser.error('--delay-builder must name an award worker')
        delay = BuilderRpcDelay(*args.delay_builder, workers) if args.delay_builder else None
        reorg = BranchChanges(args.require_reorg, nodes) if args.require_reorg is not None else None
        timing = None
        if args.inference_timing:
            timing = start_timing(args.inference_timing, manifest, pin, workers, args.award_report)
        # The same fleet runs all workers. Close the five observers after
        # shutdown, including incomplete sessions, without reusing a result.
        long_run = "longRunLimits" in manifest
        completed = False
        try:
            try:
                supervise(pin, nodes, specs, workers, award_workers, review, args.award_report, restart, delay, reorg,
                          args.fresh_awards, timing, first_final=first_final)
            finally:
                if timing:
                    timing.check_capture(stopped=True)
            if first_final is not None:
                require(first_final.child.returncode == 0, 'first Final not observed before supervisor exit')
                if not first_final.clock.long:
                    first_final.tick()
            completed = True
        finally:
            if long_run or first_final.series:
                close_integrated(first_final, completed, long_run)

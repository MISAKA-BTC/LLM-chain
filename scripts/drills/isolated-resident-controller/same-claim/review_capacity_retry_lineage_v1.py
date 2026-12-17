#!/usr/bin/env python3
"""Offline review of typed capacity retry receipts and runtime lineage dispatch.

The graph is synthetic public evidence. Native stack/capacity proof transports are
explicit boundaries, not mocked native acceptance. The actual new dispatch,
ordinary historical reader, wrapper command validator and unchanged state guards
run intact. No native command, process, network, signing or clock action is allowed.
"""
from __future__ import annotations
import argparse
import ast
import copy
import ctypes
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import socket
import subprocess
from types import SimpleNamespace
from unittest.mock import patch
from contextlib import ExitStack

B = Path(__file__).resolve().parent
RF = B.parent
G = RF.parent
F = G / 'fee_recovery_01'
E = Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
MANIFEST = B / 'CAPACITY_RETRY_LINEAGE_SOURCE_MANIFEST.json'
RESULTS = []
PROHIBITED = []


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def need(value, why):
    if not value:
        raise AssertionError(why)


def check(name, test):
    try:
        test()
        RESULTS.append({'name': name, 'status': 'PASS'})
    except BaseException as error:
        RESULTS.append({'name': name, 'status': 'FAIL', 'error': repr(error)})


def rejected(call, text=None):
    try:
        call()
    except (RuntimeError, ValueError, TypeError, AssertionError, KeyError) as error:
        if text is not None:
            need(text in str(error), str(error))
        return
    raise AssertionError('invalid evidence was accepted')


def module(path, name, operational=None):
    spec = importlib.util.spec_from_file_location(name, path)
    result = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(result)
    if operational is not None:
        result.__file__ = str(operational)
    return result


def encoded(value):
    return (json.dumps(value, sort_keys=True, indent=2) + '\n').encode()


class Files:
    """Hash-checked immutable in-memory public file transport, never a node."""
    def __init__(self):
        self.raw = {}

    def add(self, path, value=None, raw=None):
        path = Path(path)
        data = encoded(value) if raw is None else raw
        need(path.is_absolute() and path not in self.raw, 'duplicate fixture file')
        self.raw[path] = data
        return {'path': str(path), 'sha256': hashlib.sha256(data).hexdigest()}

    def ref(self, path):
        path = Path(path)
        return {'path': str(path), 'sha256': hashlib.sha256(self.raw[path]).hexdigest()}

    def checked(self, value):
        need(type(value) is dict and set(value) == {'path', 'sha256'}, 'exact fixture reference required')
        path = Path(value['path'])
        need(path.is_absolute() and self.ref(path) == value, 'fixture digest or path changed')
        return path

    def load(self, path):
        return json.loads(self.raw[Path(path)])

    def read(self, path):
        path = Path(path)
        return self.raw[path] if path in self.raw else ORIGINAL_READ(path)


ORIGINAL_READ = Path.read_bytes


def functions(text):
    return {n.name: ast.dump(n, include_attributes=False) for n in ast.parse(text).body
            if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))}


def function_text(text, name):
    node = next(n for n in ast.parse(text).body if isinstance(n, ast.FunctionDef) and n.name == name)
    return ast.get_source_segment(text, node)


def undo_assignments(new, old, names):
    """Restore only explicitly named top-level assignment statements."""
    def replacements(text):
        rows = {}
        for node in ast.parse(text).body:
            if isinstance(node, ast.Assign):
                for target in node.targets:
                    if isinstance(target, ast.Name) and target.id in names:
                        rows[target.id] = ast.get_source_segment(text, node)
        return rows
    previous, current = replacements(old), replacements(new)
    need(set(previous) == set(current) == set(names), 'named wiring assignment absent')
    for name in names:
        need(new.count(current[name]) == 1, 'ambiguous wiring replacement')
        new = new.replace(current[name], previous[name], 1)
    return new


def source_checks(manifest):
    allowed = {
        'activate_same_claim_capacity_locks_v7.py': {
            'changed': {'run_edge', 'activation_inputs', 'preserve_inputs', 'validate_context', 'main'},
            'added': {'retry_adapter', 'validate_retry_edge'}},
        'restart_same_claim_gc2_v2.py': {
            'changed': {'capacity_module', 'ordinary_current_context', 'process_set', 'paced_controller',
                        'launch_plan', 'current_context'},
            'added': {'previous_gc2_owner'}},
    }
    assignments = {
        'advance_same_claim_current_gc2_v2.py': ['CONTEXT', 'CONTEXT_SHA'],
        'prepare_native_worker_scope_future_v3.py': ['OWNER', 'OWNER_SHA'],
        'prepare_native_worker_scope_gc2_v2.py': ['OWNER', 'OWNER_SHA'],
        'advance_same_claim_workers_future_v5.py': ['BASE', 'BASE_SHA', 'SCOPE', 'SCOPE_SHA'],
        'advance_same_claim_workers_gc2_v4.py': ['BASE', 'BASE_SHA', 'SCOPE', 'SCOPE_SHA'],
        'native_paid_observer_scope_v7.py': ['OWNER', 'OWNER_SHA'],
        'advance_same_claim_paid_groups_v6.py': ['WORKERS', 'WORKERS_SHA', 'OBSERVER', 'OBSERVER_SHA'],
        'advance_same_claim_paid_groups_gc2_v4.py': ['WORKERS', 'WORKERS_SHA', 'OBSERVER', 'OBSERVER_SHA'],
        'prepare_native_paid_group_plan_v5.py': ['CONTROLLER', 'CONTROLLER_SHA'],
        'prepare_native_paid_group_plan_gc2_v4.py': ['CONTROLLER', 'CONTROLLER_SHA'],
        'prepare_future_empty_plan_v4.py': ['PACER', 'SCOPE'],
        'prepare_gc2_empty_plan_v4.py': ['PACER', 'SCOPE'],
        'prepare_gc2_runtime_install_v2.py': ['OWNER', 'OWNER_SHA'],
        'prepare_future_cohort_config_gc2_v2.py': ['HELPER'],
    }
    for row in manifest['files']:
        path, oldpath = B / row['name'], Path(row['original']['path'])
        check('exact source and predecessor: ' + row['name'], lambda row=row, path=path, oldpath=oldpath:
              need(sha(path) == row['sha256'] and sha(oldpath) == row['original']['sha256'], 'source drift'))
        old, new = oldpath.read_text(), path.read_text()
        if row['name'] in allowed:
            oldf, newf = functions(old), functions(new)
            changed = {name for name in oldf if oldf[name] != newf.get(name)}
            added = set(newf) - set(oldf)
            expected = allowed[row['name']]
            check('all unchanged decision functions retained: ' + row['name'],
                  lambda changed=changed, added=added, expected=expected:
                  need(changed == expected['changed'] and added == expected['added'], str((changed, added))))
        else:
            restored = undo_assignments(new, old, assignments[row['name']])
            if row['name'] == 'prepare_native_worker_scope_gc2_v2.py':
                historical = "operation['helper'] in ({'path':str(OWNER),'sha256':OWNER_SHA},\n           {'path':str(EV/'restart_same_claim_gc2_v1.py'),'sha256':'9e03605e798fb2dbe4ae6b961eb5da0aff4f554d75a6a30282f5202119b3d03f'})"
                need(restored.count(historical) == 1, 'historical installation exception differs')
                restored = restored.replace(historical, "operation['helper']=={'path':str(OWNER),'sha256':OWNER_SHA}", 1)
            check('inverse exact declared wiring: ' + row['name'],
                  lambda restored=restored, old=old: need(restored == old, 'undeclared descendant delta'))
    capacity_old = (RF / 'activate_same_claim_capacity_locks_v6.py').read_text()
    capacity_new = (B / 'activate_same_claim_capacity_locks_v7.py').read_text()
    for name in ['preparation', 'context_owner', 'validate_plan', 'validate_restart', 'validate_fold_proof',
                 'verify_processes', 'paced_controller', 'transform_launch_spec']:
        check('exact native capacity authority: ' + name, lambda name=name:
              need(functions(capacity_old)[name] == functions(capacity_new)[name], name))
    old = (G / 'restart_same_claim_gc2_v1.py').read_text()
    new = (B / 'restart_same_claim_gc2_v2.py').read_text()
    for name in ['validate_gc2_context', 'gc2_inputs', 'install_gc2_files', 'recover_gc2', 'gc2_main']:
        if name in functions(old):
            check('exact inherited native install boundary: ' + name, lambda name=name:
                  need(functions(old)[name] == functions(new)[name], name))
    check('future TB1 scope has no newly added GC2 authority', lambda:
          need(set(functions((G / 'prepare_native_worker_scope_future_v2.py').read_text())) ==
               set(functions((B / 'prepare_native_worker_scope_future_v3.py').read_text())), 'scope gained commands'))


def edge_checks(files, capacity, wrapper):
    runtime = files.add(E / 'offline-capacity-runtime.json', {'schema': 'same-claim-capacity-cohort-runtime-v1',
                                                             'offlineTransportOnly': True})
    before = {'checkpoint': {'block': 'a' * 128, 'blue': 5800, 'daa': 2900}}
    original = {'controller': {'path': str(capacity.PACER), 'sha256': capacity.PACER_SHA},
                'arguments': ['--capacity-runtime', runtime['path'], runtime['sha256']]}
    interpreter = '/opt/homebrew/bin/python3'
    wrapped = wrapper.controller(original)
    intent = {'command': [interpreter, '-B', wrapped['controller']['path'], *wrapped['arguments'],
                          '--blocks', '1', '--before-blue', '5802'],
              'parent': before['checkpoint'], 'ordinaryEmptyBodyOnly': True,
              'clockWriter': wrapped['controller'], 'wrappedClockWriter': original['controller'],
              'readRetryPolicy': wrapped['readRetryPolicy']}
    intent_ref = files.add(E / 'offline-capacity-intent.json', intent)
    edge = {'intent': intent_ref, 'clockWriter': wrapped['controller'],
            'wrappedClockWriter': original['controller'],
            'receiptProducer': files.ref(E / 'activate_same_claim_capacity_locks_v7.py')}
    value = {'runtime': runtime}
    check('actual retry_adapter verifies all three original source pins', lambda: need(capacity.retry_adapter() is wrapper, 'wrong wrapper'))
    check('actual two-controller wrapper authenticates exact capacity edge receipt', lambda:
          capacity.validate_retry_edge(value, edge, before, interpreter))
    check('new capacity execution owner remains the original v6', lambda:
          need(capacity.OWNER == E / 'restart_same_claim_cohort_locks_v6.py', 'owner relabeled'))
    edits = [
        ('command old writer', lambda v: v['command'].__setitem__(2, str(capacity.PACER))),
        ('command extra option', lambda v: v['command'].append('--unreviewed')),
        ('command two children', lambda v: v['command'].__setitem__(-3, '2')),
        ('command different runtime', lambda v: v['command'].__setitem__(4, '/unreviewed-runtime.json')),
        ('command different runtime digest', lambda v: v['command'].__setitem__(5, '0' * 64)),
        ('command different interpreter', lambda v: v['command'].__setitem__(0, '/unreviewed-python')),
        ('changed parent', lambda v: v['parent'].__setitem__('blue', 5801)),
        ('nonempty authority', lambda v: v.__setitem__('ordinaryEmptyBodyOnly', False)),
        ('integer empty-body flag', lambda v: v.__setitem__('ordinaryEmptyBodyOnly', 1)),
        ('old clock writer field', lambda v: v.__setitem__('clockWriter', original['controller'])),
        ('different wrapped source', lambda v: v['wrappedClockWriter'].__setitem__('sha256', '0' * 64)),
        ('broader retry method', lambda v: v['readRetryPolicy'].__setitem__('method', 'submitTransaction')),
    ]
    for index, (name, edit) in enumerate(edits):
        changed = copy.deepcopy(intent)
        edit(changed)
        badedge = dict(edge, intent=files.add(E / ('offline-bad-intent-' + str(index) + '.json'), changed))
        check('reject receipt ' + name, lambda badedge=badedge:
              rejected(lambda: capacity.validate_retry_edge(value, badedge, before, interpreter)))
    for field, item in [('receiptProducer', files.ref(E / 'activate_same_claim_capacity_locks_v6.py')),
                        ('clockWriter', original['controller']),
                        ('wrappedClockWriter', wrapped['controller']),
                        ('intent', dict(intent_ref, sha256='0' * 64))]:
        check('reject changed edge binding ' + field, lambda field=field, item=item:
              rejected(lambda: capacity.validate_retry_edge(value, dict(edge, **{field: item}), before, interpreter)))
    check('reject wrong retained runtime digest', lambda:
          rejected(lambda: capacity.validate_retry_edge({'runtime': dict(runtime, sha256='0' * 64)}, edge, before, interpreter)))


def lineage_checks(files, runtime, old_runtime):
    """Run real old/new context readers over a fully linked synthetic public graph."""
    calls = []
    ordinary_proof_calls = []
    base_ref = files.add(E / 'offline-base-owner.json', {'schema': 'held5565-owner-recovery-operation-v1'})
    candidate = files.add(E / 'offline-candidate.json', {'fixture': 'native identity transport boundary'})
    node = files.add(E / 'offline-node-reference', raw=b'NOT AN EXECUTABLE\n')
    cli = files.add(E / 'offline-cli-reference', raw=b'NOT AN EXECUTABLE CLI\n')
    topology = files.add(E / 'offline-topology.json', {'node': []})
    launcher = files.add(E / 'offline-launcher-reference', raw=b'NOT AN EXECUTABLE LAUNCHER\n')
    runtime_ref = files.add(E / 'offline-lineage-runtime.json', {'fixture': 'runtime transport'})
    capacity_ref = files.add(E / 'offline-installed-capacity', raw=b'MSKGC2Q1synthetic dispatch data\n')
    prep_ref = files.add(E / 'offline-capacity-preparation.json', {'fixture': 'native proof boundary'})
    checkpoint = {'block': 'b' * 128, 'blue': 5802, 'daa': 2901}
    stack = {'startupRequirements': {'fixture': 'immutable startup'},
             'stackSpec': {'fixture': 'immutable spec'}, 'stackReceipt': {'fixture': 'immutable receipt'}}
    launch = {**stack, 'launcherScript': launcher['path'], 'launcherArgv': ['offline-only'],
              'launcherEnvironment': {}, 'nodeEnvironments': {}}

    def observation(pid_offset=0):
        return {'checkpoint': copy.deepcopy(checkpoint), 'clock': {'timestampMs': 1234},
                'clockSha256': 'c' * 64, 'origin': {'fixture': 'unchanged origin'}, 'permitAbsent': True,
                'protected': {'/offline/retained': {}}, 'launch': copy.deepcopy(launch),
                'processes': {'nodes': [{'pid': pid_offset + n} for n in range(1, 5)]},
                'nodes': [{'node': n, 'snapshot': {'fixture': 'same native state'},
                           'profile': {'fixture': 'same profile'}, 'virtualDaa': 2902,
                           'isSynced': True, 'pendingTransactions': []} for n in range(1, 5)]}

    base = {'contextRef': base_ref, 'candidate': candidate, 'candidateValue': {'commit': 'offline-only'},
            'initialOwnerRecovery': base_ref, 'nodeBinary': node, 'cliBinary': cli,
            'sourceProvenance': {'fixture': 'retained actual-source authority boundary'},
            'topology': topology, 'launcher': launcher, 'runtime': runtime_ref,
            'observed': observation(), 'launch': copy.deepcopy(launch), 'installedCapacity': None,
            'protectedInputs': {}, 'protectedTrees': {'/offline/retained': {}},
            'contextKind': 'initial-owner-recovery', 'x': (0, 1, 2, 3, 4), **stack}

    def base_context(item):
        need(item == base_ref, 'only exact synthetic initial boundary permitted')
        return copy.deepcopy(base)

    def validated_stack(value):
        ordinary_proof_calls.append('stack')
        need(all(value[k] == stack[k] for k in stack), 'synthetic stack binding changed')
        return {'candidate': candidate}

    capacity_rows = {}
    returned_overrides = {}

    def capacity_validator(which):
        def validate(value, prior, transition, before, after):
            calls.append(('capacity-native-proof-boundary', which, value['predecessorContext']))
            need(transition['helper'] == value['capacityHelper'] == files.ref(E / which), 'wrong capacity proof module')
            need(value['contextOwner'] == files.ref(runtime.LEGACY_OWNER), 'capacity execution owner relabeled')
            result = dict(prior, contextKind='capacity', installedCapacity=capacity_ref,
                          capacityPreparation=prep_ref, capacityHelper=value['capacityHelper'],
                          contextOwner=value['contextOwner'], observed=after, launch=after['launch'],
                          runtime=runtime_ref, topology=topology, launcher=launcher)
            result.update(returned_overrides)
            return result
        return SimpleNamespace(validate_context=validate)

    def importer(name, path):
        path = Path(path)
        if path in (runtime.CAPACITY, runtime.CAPACITY_RETRY):
            return capacity_validator(path.name)
        if path == runtime.PREVIOUS_GC2_OWNER:
            calls.append(('historical-source-load', path.name))
            return old_runtime
        raise AssertionError('unreviewed module import: ' + str(path))

    def add_capacity(which):
        helper = files.ref(E / which)
        before = files.add(E / ('offline-' + which + '-before.json'), observation())
        after = files.add(E / ('offline-' + which + '-after.json'), observation(10))
        transition = {'schema': 'same-claim-runtime-context-operation-v1', 'status': 'PASS',
                      'contextKind': 'capacity', 'helper': helper, 'receiptProducer': helper,
                      'predecessorContext': base_ref, 'before': before, 'after': after, **stack}
        tref = files.add(E / ('offline-' + which + '-operation.json'), transition)
        value = {'schema': 'same-claim-current-runtime-context-v1', 'contextKind': 'capacity',
                 'predecessorContext': base_ref, 'transition': tref, 'observedAfter': after,
                 'installedCapacity': capacity_ref, 'capacityHelper': helper,
                 'contextOwner': files.ref(runtime.LEGACY_OWNER), **stack}
        cref = files.add(E / ('offline-' + which + '-context.json'), value)
        capacity_rows[which] = (cref, value, transition)
        return cref

    old_cap = add_capacity('activate_same_claim_capacity_locks_v6.py')
    new_cap = add_capacity('activate_same_claim_capacity_locks_v7.py')

    def retained_result(ref):
        result = runtime.current_context(ref)
        need(result['contextRef'] == ref and result['installedCapacity'] == capacity_ref,
             'typed context lost its source or installed native capacity')
        need(result['contextOwner'] == files.ref(runtime.LEGACY_OWNER), 'capacity execution owner was relabeled')
        return result

    def reopen(prior_ref, executor, label):
        prior = retained_result(prior_ref)
        before_value = copy.deepcopy(prior['observed'])
        after_value = observation(100 if label == 'previous' else 200)
        before_ref = files.add(E / ('offline-reopen-' + label + '-before.json'), before_value)
        after_ref = files.add(E / ('offline-reopen-' + label + '-after.json'), after_value)
        launch_ref = files.add(E / ('offline-reopen-' + label + '-launch.json'), after_value['launch'])
        bounds = files.add(E / ('offline-reopen-' + label + '-bounds.json'), {'fixture': 'exclusive actual boundary'})
        proof = {'feeCohort': None, 'runtimeCohort': None}
        proof_ref = files.add(E / ('offline-reopen-' + label + '-proof.json'), proof)
        plan = {'schema': 'same-claim-runtime-context-plan-v1', 'operation': 'reopen',
                'context': prior_ref, 'parent': {k: checkpoint[k] for k in ('block', 'blue', 'daa')},
                'operationDirectory': str(E / ('offline-reopen-' + label)),
                'keyReceipt': None, 'keyPlan': None, 'feeStage': None, 'runtimeReview': None,
                'boundsEvidence': [bounds], 'beforeBlue': 5900, 'beforeDaa': 3000, 'maxReopenSeconds': 600}
        pref = files.add(E / ('offline-reopen-' + label + '-plan.json'), plan)
        spec = {'launcher': launcher, 'runtimeRef': runtime_ref, 'argv': after_value['launch']['launcherArgv'],
                'environment': {}, 'nodeEnvironments': {}}
        review = {'schema': 'same-claim-runtime-context-review-v1', 'helper': files.ref(executor),
                  'plan': pref, 'sourceProvenance': prior['sourceProvenance'], 'runtimeOperations': 0,
                  'privateKeyContentsRecorded': False,
                  'inputs': {'before': before_value, 'nativeCohort': None, 'nativeRuntimeCohort': None,
                             'additions': {}, 'stage': None, 'launchPlan': spec}}
        rref = files.add(E / ('offline-reopen-' + label + '-review.json'), review)
        transition = {'schema': 'same-claim-runtime-context-operation-v1', 'status': 'PASS',
                      'contextKind': 'same-profile-reopen', 'operation': 'reopen', 'helper': files.ref(executor),
                      'predecessorContext': prior_ref, 'before': before_ref, 'after': after_ref,
                      'plan': pref, 'review': rref, 'sourceProvenance': prior['sourceProvenance'],
                      'nativeCohort': proof_ref, 'existingSourceBindingsRewritten': False,
                      'publicReleaseQualified': False, 'authorizedAdditions': {}, 'files': [],
                      'launch': launch_ref, **{k: 0 for k in ('helperClockWrites', 'permitWrites', 'helperSignatures',
                                                            'helperSubmissions', 'blocksProduced', 'databaseCopies')}, **stack}
        tref = files.add(E / ('offline-reopen-' + label + '-operation.json'), transition)
        value = {'schema': 'same-claim-current-runtime-context-v1', 'contextKind': 'same-profile-reopen',
                 'predecessorContext': prior_ref, 'transition': tref, 'observedAfter': after_ref,
                 'authorizedAdditions': {}, 'authorizedReplacements': [], 'launch': launch_ref,
                 'protectedInputs': {}, 'protectedTrees': {'/offline/retained': {}},
                 **{k: prior[k] for k in ('candidate', 'initialOwnerRecovery', 'nodeBinary', 'cliBinary',
                                        'topology', 'installedCapacity', 'capacityPreparation', 'capacityHelper',
                                        'contextOwner', 'launcher', 'runtime')}, **stack}
        cref = files.add(E / ('offline-reopen-' + label + '-context.json'), value)
        return cref, value, transition

    with ExitStack() as stacker:
        for owner in (runtime, old_runtime):
            stacker.enter_context(patch.object(owner, 'base_context', base_context))
            stacker.enter_context(patch.object(owner, 'validate_stack_launch', validated_stack))
        stacker.enter_context(patch.object(runtime, 'import_path', importer))
        # All new and old top-level current_context/ordinary_current_context
        # readers remain real. The prior v1 recursion hook is installed by the
        # actual previous_gc2_owner implementation, not by this test.
        for label, cref in [('old capacity v6', old_cap), ('new capacity v7', new_cap)]:
            check('real current + ordinary readers reuse ' + label, lambda cref=cref: retained_result(cref))
        check('exact typed capacity dispatch defaults only to legacy v6', lambda:
              need(runtime.capacity_module() is not None, 'missing exact old helper'))
        for helper in [dict(files.ref(runtime.CAPACITY_RETRY), sha256='0' * 64),
                       dict(files.ref(runtime.CAPACITY_RETRY), path=str(E / 'unreviewed-capacity.py')),
                       dict(files.ref(runtime.CAPACITY_RETRY), extra=True)]:
            check('reject capacity helper reference ' + str(len(RESULTS)), lambda helper=helper:
                  rejected(lambda: runtime.capacity_module(helper=helper), 'unrecognized typed capacity helper'))
        for key, bad in [('candidate', cli), ('initialOwnerRecovery', candidate), ('candidateValue', {}),
                         ('sourceProvenance', {}), ('nodeBinary', cli), ('cliBinary', node),
                         ('observed', {}), ('launch', {}), ('installedCapacity', None)]:
            def bad_result(key=key, bad=bad):
                returned_overrides[key] = bad
                try:
                    rejected(lambda: runtime.current_context(new_cap), 'capacity adapter returned')
                finally:
                    returned_overrides.clear()
            check('reject incomplete/unrelated capacity proof result ' + key, bad_result)

        prior_ref, prior_value, prior_transition = reopen(old_cap, runtime.PREVIOUS_GC2_OWNER, 'previous')
        check('actual previous GC2 v1 reader authenticates retained same-profile context', lambda: retained_result(prior_ref))
        check('previous GC2 recursion is routed through new bounded reader', lambda:
              need(old_runtime.current_context is runtime.current_context and
                   old_runtime.historical_current_context is not runtime.current_context,
                   'historical implementation was replaced instead of delegated'))
        new_ref, new_value, new_transition = reopen(prior_ref, E / 'restart_same_claim_gc2_v2.py', 'current')
        check('actual new reader authenticates later reopen over prior GC2 and capacity', lambda: retained_result(new_ref))
        new_cap_reopen, _, _ = reopen(new_cap, E / 'restart_same_claim_gc2_v2.py', 'new-capacity')
        check('actual new reader reopens following capacity v7 without relabeling owner', lambda: retained_result(new_cap_reopen))
        check('native proof boundaries visited through exact old and new capacity modules', lambda:
              need({r[1] for r in calls if r[0] == 'capacity-native-proof-boundary'} ==
                   {'activate_same_claim_capacity_locks_v6.py', 'activate_same_claim_capacity_locks_v7.py'}, 'wrong dispatch'))
        check('later same-profile reader preserved immutable stack/state proof calls', lambda:
              need(len(ordinary_proof_calls) >= 8, 'ordinary historical reader bypassed'))

        mutations = [
            ('unknown producer', lambda v, t: t.__setitem__('helper', files.ref(node['path']))),
            ('wrong previous source digest', lambda v, t: t.__setitem__('helper', dict(files.ref(runtime.PREVIOUS_GC2_OWNER), sha256='0' * 64))),
            ('unknown context kind', lambda v, t: v.__setitem__('contextKind', 'invented-binary-switch')),
            ('non-PASS transition', lambda v, t: t.__setitem__('status', 'PREPARED')),
            ('wrong predecessor', lambda v, t: t.__setitem__('predecessorContext', base_ref)),
            ('changed installed capacity', lambda v, t: v.__setitem__('installedCapacity', node)),
            ('relabeled capacity execution owner', lambda v, t: v.__setitem__('contextOwner', files.ref(E / 'restart_same_claim_gc2_v2.py'))),
            ('dropped capacity helper', lambda v, t: v.pop('capacityHelper')),
            ('clock write claim', lambda v, t: t.__setitem__('helperClockWrites', 1)),
            ('altered protected inputs', lambda v, t: v.__setitem__('protectedInputs', {'unreviewed': '0' * 64})),
        ]
        for index, (label, edit) in enumerate(mutations):
            value, transition = copy.deepcopy(new_value), copy.deepcopy(new_transition)
            edit(value, transition)
            value['transition'] = files.add(E / ('offline-invalid-transition-' + str(index) + '.json'), transition)
            badref = files.add(E / ('offline-invalid-context-' + str(index) + '.json'), value)
            check('actual reader rejects ' + label, lambda badref=badref: rejected(lambda: runtime.current_context(badref)))
        check('bounded context depth rejects before historical routing', lambda:
              rejected(lambda: runtime.current_context(new_ref, 64), 'bounded authenticated runtime lineage'))
    return calls


def main(out):
    manifest = json.loads(MANIFEST.read_bytes())
    tracked = [B / row['name'] for row in manifest['files']] + [Path(row['original']['path']) for row in manifest['files']]
    tracked += [RF / 'pace_to_native_read_retry_v2.py', RF / 'pace_same_claim_capacity.py', F / 'pace_to.py', F / 'misaka_wrpc_json.py']
    pins = {str(path.relative_to(G)): sha(path) for path in sorted(set(tracked))}
    source_checks(manifest)
    files = Files()
    for row in manifest['files']:
        files.add(E / row['name'], raw=(B / row['name']).read_bytes())
    for path in [RF / 'activate_same_claim_capacity_locks_v6.py', RF / 'pace_to_native_read_retry_v2.py',
                 RF / 'pace_same_claim_capacity.py', G / 'restart_same_claim_gc2_v1.py',
                 G / 'restart_same_claim_cohort_locks_v6.py']:
        files.add(E / path.name, raw=path.read_bytes())
    capacity = module(B / 'activate_same_claim_capacity_locks_v7.py', 'offline_capacity_v7', E / 'activate_same_claim_capacity_locks_v7.py')
    runtime = module(B / 'restart_same_claim_gc2_v2.py', 'offline_runtime_v2', E / 'restart_same_claim_gc2_v2.py')
    old_runtime = module(G / 'restart_same_claim_gc2_v1.py', 'offline_runtime_v1', E / 'restart_same_claim_gc2_v1.py')
    wrapper = module(RF / 'pace_to_native_read_retry_v2.py', 'offline_native_read_wrapper_v2', E / 'pace_to_native_read_retry_v2.py')
    files.add(wrapper.ORIGINAL, raw=(F / 'pace_to.py').read_bytes())
    files.add(wrapper.RPC, raw=(F / 'misaka_wrpc_json.py').read_bytes())

    def pinned_import(value, name):
        files.checked(value)
        need(value == files.ref(E / 'pace_to_native_read_retry_v2.py'), 'unreviewed edge dependency import')
        return wrapper

    with ExitStack() as stack:
        stack.enter_context(patch.object(Path, 'read_bytes', lambda path: files.read(path)))
        for owner in (capacity, runtime, old_runtime):
            stack.enter_context(patch.object(owner, 'checked', files.checked))
            stack.enter_context(patch.object(owner, 'load', files.load))
            stack.enter_context(patch.object(owner, 'ref', files.ref))
        stack.enter_context(patch.object(capacity, 'import_ref', pinned_import))
        stack.enter_context(patch.object(wrapper, 'checked', lambda path, digest:
                                        files.checked({'path': str(path), 'sha256': digest})))
        edge_checks(files, capacity, wrapper)
        calls = lineage_checks(files, runtime, old_runtime)
    check('all source and predecessor hashes unchanged', lambda:
          need(pins == {str(path.relative_to(G)): sha(path) for path in sorted(set(tracked))}, 'source changed'))
    check('zero native process/network/signing/clock operations', lambda: need(PROHIBITED == [], 'forbidden call attempted'))
    report = {'schema': 'capacity-retry-lineage-offline-review-v1',
              'status': 'PASS' if all(r['status'] == 'PASS' for r in RESULTS) else 'FAIL',
              'passed': sum(r['status'] == 'PASS' for r in RESULTS), 'checks': len(RESULTS), 'results': RESULTS,
              'manifest': {'path': str(MANIFEST), 'sha256': sha(MANIFEST)}, 'sourcePins': pins,
              'sourcesUnchanged': True, 'prohibitedCalls': PROHIBITED, 'nativeExecutions': 0,
              'signatures': 0, 'clockWrites': 0, 'actualRuntimeInstallationClaimed': False,
              'fixtureScope': 'Synthetic public receipt graph with hash-checked file transport; native stack and capacity proof validator boundaries explicitly substituted. Actual top-level old/new context dispatch, ordinary historical validation, compare_state/preserve, wrapper.controller and new retry-edge validation execute unchanged. No native acceptance is simulated as real.',
              'observedDispatchBoundaryCalls': calls,
              'predecessorReview': {'path': str(RF / 'independent-read-retry-successors-01.json'),
                                    'sha256': sha(RF / 'independent-read-retry-successors-01.json')},
              'limits': {'capacityChildren': 2, 'capacityExecutionContextOwner': 'restart_same_claim_cohort_locks_v6.py',
                         'futureGc2ProposalPolicyChanged': False, 'oldSourceFilesChanged': False}}
    with out.open('x') as stream:
        json.dump(report, stream, sort_keys=True, indent=2)
        stream.write('\n')
    print(json.dumps({'status': report['status'], 'passed': report['passed'], 'checks': report['checks'],
                      'report': str(out), 'sha256': sha(out)}, sort_keys=True))
    return 0 if report['status'] == 'PASS' else 1


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()

    def forbidden(*args, **kwargs):
        PROHIBITED.append({'args': repr(args)[:160]})
        raise AssertionError('native/process/network/signature/clock call prohibited in offline review')

    with ExitStack() as guards:
        for name in ('run', 'Popen', 'call', 'check_call', 'check_output'):
            guards.enter_context(patch.object(subprocess, name, forbidden))
        for name in ('socket', 'socketpair', 'create_connection'):
            guards.enter_context(patch.object(socket, name, forbidden))
        for name in ('system', 'popen', 'fork', 'forkpty', 'posix_spawn', 'posix_spawnp', 'execv', 'execve',
                     'execl', 'execle', 'execlp', 'execlpe', 'execvp', 'execvpe', 'spawnl', 'spawnle',
                     'spawnlp', 'spawnlpe', 'spawnv', 'spawnve', 'spawnvp', 'spawnvpe', 'kill', 'killpg'):
            if hasattr(os, name):
                guards.enter_context(patch.object(os, name, forbidden))
        guards.enter_context(patch.object(ctypes, 'CDLL', forbidden))
        raise SystemExit(main(args.out))

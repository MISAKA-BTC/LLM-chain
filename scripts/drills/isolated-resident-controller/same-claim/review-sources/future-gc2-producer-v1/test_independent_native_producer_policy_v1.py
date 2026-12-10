#!/usr/bin/env python3
"""Independent offline review of the full native producer policy.

Actual saved native source/profile/ordinary pool bytes are replayed. Synthetic
worker and paid-group cases verify this policy's transport and exclusion
boundaries only; they never claim native signature or consensus admission.
The real policy decisions, wire codec, public UTXO checker and pinned NUL
environment parser execute. Only read-only filesystem, kernel read, RPC and
time transports are substituted. All native/process/network APIs are denied.
"""
from __future__ import annotations

import argparse
import contextlib
import copy
import ctypes
import hashlib
import importlib.util
import json
import os
import socket
import subprocess
import sys
import tempfile
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

B = Path(__file__).resolve().parent
G = B.parent
OLD = G / 'producer_template_01'
FIX = B / 'independent-policy-fixtures'
PROFILE = G / 'future_eligibility_audit_01/profile_binding_sources_01/isolated-p2-blue3710.borsh'
PROFILE_CAPTURE = G / 'fee_recovery_01/checkpoint_shape_v2/after.json'
SOURCE = B / 'native_worker_producer_policy_v1.py'


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def jraw(value):
    return (json.dumps(value, sort_keys=True, indent=2) + '\n').encode()


def imported(path, name):
    spec = importlib.util.spec_from_file_location(name, path)
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


def check(ok, why):
    if not ok:
        raise AssertionError(why)


def raw_environment(argv, environment):
    return (len(argv).to_bytes(4, sys.byteorder, signed=True) + os.fsencode(argv[0]) + b'\0\0'
            + b'\0'.join(map(os.fsencode, argv)) + b'\0'
            + b'\0'.join(os.fsencode(k + '=' + v) for k, v in environment.items()) + b'\0')


class Replay:
    """Explicit transport boundary; all policy validators remain the real code."""

    def __init__(self, policy, wire, base, env_parser, tmp):
        self.p, self.w, self.base, self.env_parser = policy, wire, base, env_parser
        self.tmp = tmp
        self.counter = 0
        self.saved = []
        self.calls = []
        self.elapsed = 0.0
        self.env_buffers = {}
        self.active_processes = None
        self.last_scene = None
        self.actual = json.loads((OLD / 'approved-v8-before-projection.json').read_bytes())
        self.actual_profiles = [row['profile'] for row in json.loads(PROFILE_CAPTURE.read_bytes())['nodes']]
        self.review = json.loads((OLD / 'approved-v8-review.json').read_bytes())
        self.candidate = json.loads((FIX / 'candidate.json').read_bytes())
        self.topology_path = '/Users/wata/Downloads/palw-testnet-work/mac-devnet-short-court-rolling-three/local-nodes.json'
        self.fs = {
            str(policy.PROFILE): PROFILE.read_bytes(),
            self.candidate['manifest']['path']: (FIX / 'candidate-source-manifest.json').read_bytes(),
            self.topology_path: (OLD / 'local-nodes.json').read_bytes(),
            self.actual['origin']['path']: (FIX / 'origin.json').read_bytes(),
            str(policy.V / 'clock.json'): jraw(self.actual['clock']),
        }
        self.source_fs = copy.deepcopy(self.fs)
        keys = set().union(*(set(row['environment']) for row in self.actual['processes']['nodes']))
        self.driver = SimpleNamespace(
            PROTOCOL_ENV=keys - {'PATH', 'PYTHONPATH', 'PYTHONDONTWRITEBYTECODE', 'RUST_MIN_STACK'},
            BASE_ENV={'PATH', 'PYTHONPATH', 'PYTHONDONTWRITEBYTECODE'},
            PROTOCOL_PREFIXES=('MISAKA_', 'PALW_', 'KASPA_', 'DYLD_', 'LD_'),
            FLEET=Path('/Users/wata/Downloads/palw-testnet-work/mac-devnet-short-court-rolling-three'))
        self.c = {
            'nativePermitRule': copy.deepcopy(self.review['nativePermitRule']),
            'candidateValue': copy.deepcopy(self.candidate),
            'topology': {'path': self.topology_path, 'sha256': sha(OLD / 'local-nodes.json')},
            'driver': self.driver,
            'runtimeOwner': SimpleNamespace(process_set=lambda c: copy.deepcopy(self.active_processes)),
        }
        outer = self

        class Peer:
            def __init__(self, port, timeout):
                check(port == 38120 and timeout == 90, 'only original Node1 read transport permitted')
            def close(self):
                pass

        self.c['audit'] = SimpleNamespace(WsRpc=Peer, request=outer.request)

    def install(self, stack):
        original_read = Path.read_bytes
        original_text = Path.read_text
        original_is_file = Path.is_file
        original_is_symlink = Path.is_symlink
        original_resolve = Path.resolve

        def read(path):
            return self.fs[str(path)] if str(path) in self.fs else original_read(path)

        def text(path, *args, **kwargs):
            return read(path).decode(kwargs.get('encoding') or 'utf-8') if str(path) in self.fs else original_text(path, *args, **kwargs)

        def is_file(path):
            return True if str(path) in self.fs else original_is_file(path)

        def is_symlink(path):
            return False if str(path) in self.fs else original_is_symlink(path)

        def resolve(path, *args, **kwargs):
            return path if str(path) in self.fs else original_resolve(path, *args, **kwargs)

        for name, method in [('read_bytes', read), ('read_text', text), ('is_file', is_file),
                             ('is_symlink', is_symlink), ('resolve', resolve)]:
            stack.enter_context(patch.object(Path, name, method))

        def kernel_reader(path, expected):
            check(path == self.p.STACK and expected == sha(OLD / 'native_stack_runtime_v2.py'),
                  'unexpected environment reader source')
            return SimpleNamespace(process_environment=lambda pid, driver:
                                   self.env_parser.public_environment(self.env_buffers[pid], driver))

        stack.enter_context(patch.object(self.p, 'module', kernel_reader))

    def reset(self):
        self.fs = copy.deepcopy(self.source_fs)
        self.saved = []
        self.calls = []
        self.elapsed = 0.0

    def make(self, kinds=None, proposals=None):
        """Default: exact saved four ordinary carriers; other kinds synthetic."""
        self.reset()
        o = copy.deepcopy(self.actual)
        self.active_processes = copy.deepcopy(o['processes'])
        self.env_buffers = {row['pid']: raw_environment(row['argv'], row['environment'])
                            for row in o['processes']['nodes']}
        o['clockSha256'] = hashlib.sha256(self.fs[str(self.p.V / 'clock.json')]).hexdigest()
        for index, row in enumerate(o['nodes']):
            row['profile'] = copy.deepcopy(self.actual_profiles[index])
        originals = list(o['nodes'][0]['pool'].items())
        labels = {}
        if kinds is not None:
            pool, fees, backing, public = {}, {}, [], []
            original_backing = {row['outpoint']: row for row in o['nodes'][0]['backing']['outpoints']}
            original_public = {self.p.token(row['outpoint']): row for row in o['nodes'][0]['publicUtxos']}
            for index, (label, kind) in enumerate(kinds):
                old_id, old_tx = originals[index % len(originals)]
                tx = copy.deepcopy(old_tx)
                old_point = self.p.token(tx['inputs'][0]['previousOutpoint'])
                tx['inputs'][0]['previousOutpoint']['transactionId'] = hashlib.sha3_512(('synthetic-policy-input-' + label).encode()).hexdigest()
                if kind != 'ordinary':
                    tx['subnetworkId'] = self.w.LIFECYCLE
                    tx['payload'] = (('GC2ONLY0' if kind == 'gc2' else 'ROLEONLY' if kind == 'role'
                                      else 'PAIDONLY' if kind == 'paid' else 'FUTURE00').encode() + label.encode()).hex()
                tx['id'] = '00' * 64
                tx['id'] = self.w.transaction_id(tx)
                tx = self.w.core(tx)
                txid = tx.pop('id')
                labels[label] = txid
                pool[txid] = tx
                fees[txid] = 250000
                read = copy.deepcopy(original_backing[old_point])
                read['outpoint'] = self.p.token(tx['inputs'][0]['previousOutpoint'])
                u = copy.deepcopy(original_public[old_point])
                u['outpoint'] = copy.deepcopy(tx['inputs'][0]['previousOutpoint'])
                backing.append(read)
                public.append(u)
            for row in o['nodes']:
                row['pool'] = copy.deepcopy(pool)
                row['backing'] = {'outpoints': copy.deepcopy(backing)}
                row['publicUtxos'] = copy.deepcopy(public)
            o['poolFees'] = fees
        else:
            labels = {'ordinary' + str(i + 1): txid for i, (txid, _) in enumerate(originals)}
        pool = o['nodes'][0]['pool']
        if proposals is None:
            if kinds is None:
                templates = [json.loads((OLD / f'node-{i}-native-proposal.json').read_bytes()) for i in range(1, 5)]
                for row, template in zip(o['nodes'], templates, strict=True):
                    row['template'] = template
                sequence = [copy.deepcopy(templates[0])]
            else:
                proposals = [list(labels)]
        if proposals is not None:
            sequence = [self.template(o, [labels.get(k, k) for k in order]) for order in proposals]
            for row in o['nodes']:
                row['template'] = copy.deepcopy(sequence[0])
        o['nativeProducer'] = self.p.producer_binding(self.c, o)
        o['bodySelectionPolicy'] = copy.deepcopy(self.p.POLICY)
        o['boundaryReview'] = {}
        native = {'sink': o['checkpoint']['block'], 'virtualDaa': o['templateClocks'][0]['daa'],
                  'pool': {key: {'transaction': dict(tx, id=key), 'fee': o['poolFees'][key]} for key, tx in pool.items()}}
        scene = SimpleNamespace(o=o, labels=labels, templates=sequence, native=native,
                                native_reply=copy.deepcopy(native), next_template=1, dag_drift=False)
        self.last_scene = scene
        return scene

    def template(self, observed, ids):
        template = copy.deepcopy(json.loads((OLD / 'node-1-native-proposal.json').read_bytes()))
        template['block']['transactions'] = [template['block']['transactions'][0]] + [
            dict(copy.deepcopy(observed['nodes'][0]['pool'][txid]), id=txid) for txid in ids]
        return template

    def request(self, peer, method, arguments=None):
        self.calls.append((method, copy.deepcopy(arguments)))
        s = self.last_scene
        if method == 'getBlockDagInfo':
            return {'sink': ('00' * 64 if s.dag_drift else s.o['checkpoint']['block']),
                    'virtualDaaScore': s.o['templateClocks'][0]['daa']}
        if method == 'getBlockTemplate':
            check(arguments == {'payAddress': s.o['nativeProducer']['payAddress'], 'extraData': []},
                  'native producer request parameters changed')
            result = copy.deepcopy(s.templates[min(s.next_template, len(s.templates) - 1)])
            s.next_template += 1
            return result
        raise AssertionError('undeclared RPC method: ' + method)

    def record(self, row):
        self.counter += 1
        path = self.tmp / ('proposal-' + str(self.counter) + '.json')
        with path.open('xb') as handle:
            handle.write(jraw(row))
        value = {'path': str(path), 'sha256': sha(path)}
        self.saved.append(value)
        return value

    def collect(self, scene, primary=(), gc2=(), role=None, groups=None, paid_anchor=None):
        self.last_scene = scene
        def pool_reader(c, wire):
            check(c is self.c and wire is self.w, 'pool reader context changed')
            return copy.deepcopy(scene.native_reply)
        def sleep(seconds):
            check(seconds == 1.05, 'bounded collector interval changed')
            self.elapsed += seconds
        result = self.p.collect(self.c, scene.o, set(primary), scene.native, self.w, pool_reader,
                                gc2_ids=set(gc2), required_lifecycle=role, paid_groups=groups,
                                required_primary=paid_anchor, record=self.record,
                                monotonic=lambda: self.elapsed, sleep=sleep)
        scene.o['nativeProducerAdmission'] = result
        chosen = result['proposals'][result['selection']['proposalIndex']]
        scene.o['selectedTransactions'] = copy.deepcopy(chosen['transactions'])
        scene.o['selectedTransactionOrder'] = list(chosen['transactionOrder'])
        return result

    def group(self, ids, kind='original'):
        self.counter += 1
        path = self.tmp / ('synthetic-group-' + str(self.counter) + '.json')
        path.write_bytes(jraw({'synthetic': True, 'policyTransportOnly': True, 'ids': ids}))
        return {'stage': {'path': str(path), 'sha256': sha(path)}, 'kind': kind, 'ids': list(ids)}

    def authorize(self, scene, kind_by_id, groups=()):
        o = scene.o
        proofs = {}
        for txid, tx in o['nodes'][0]['pool'].items():
            kind = kind_by_id[txid]
            fee = o['poolFees'][txid]
            if kind == 'ordinary':
                proofs[txid] = {'kind': 'reviewed-ordinary', 'intent': {'txid': txid, 'feeSompi': fee}}
            elif kind == 'paid':
                group = next(g for g in groups if txid in g['ids'])
                proofs[txid] = {'kind': 'reviewed-paid-primary', 'intent': {'txid': txid, 'feeSompi': fee},
                                'group': group, 'nativeProducerAdmission': self.p.group_evidence(o, group, self.w)}
            else:
                packet = {'stage': 'role-close' if kind == 'role' else 'synthetic-policy-only-stage', 'id': txid}
                authority = {'kind': 'native-gc2-worker' if kind == 'gc2' else 'native-worker',
                             'journal': {'feeSompi': fee}, 'packet': packet}
                if txid in o['nativeProducerAdmission']['selection']['excludedGc2Ids']:
                    authority.update(currentTurnNativeEligibility=None, nativeInclusionAuthorizedThisEdge=False,
                                     currentNativeSourceEligibility={
                                         'conditionalServiceRecognizedAtCandidate': True, 'nativePayloadAdmission': False,
                                         'point': o['checkpoint']['block'], 'candidateClock': self.p.actual_clock(o),
                                         'packet': packet, 'journal': authority['journal'],
                                         'nativeLoadedProfile': o['nativeProducer']['isolatedProfile']},
                                     nativeExclusion=self.p.gc2_exclusion(o, txid, self.w))
                else:
                    authority['currentTurnNativeEligibility'] = {'nativeProducerAdmission':
                        self.p.evidence(o, dict(tx, id=txid), self.w)}
                proofs[txid] = authority
        o['edgeAuthorizations'] = proofs
        o['paidGroupReviews'] = [dict(group, nativeReview={'nativeProducerAdmission':
                                    self.p.group_evidence(o, group, self.w)}) for group in groups]
        return self.p.allowed_body(o, self.base, self.w, {})

    def actual_body(self, scene, allowed, order):
        cb = copy.deepcopy(self.actual['nodes'][0]['body']['transactions'][0])
        body = {'parent': scene.o['checkpoint']['block'], 'header': {'synthetic': True},
                'transactions': [cb] + [{'id': txid, 'transaction': copy.deepcopy(allowed[txid]['transaction'])}
                                         for txid in order]}
        return {'nodes': [{'body': copy.deepcopy(body)} for _ in range(4)]}


def main(output):
    cases, prohibited = [], []
    def case(name, call, error=None):
        caught = None
        try:
            call()
            passed = error is None
        except BaseException as exc:
            caught = str(exc)
            passed = error is not None and error in caught
        row = {'name': name, 'passed': passed, 'expectedError': error, 'error': caught}
        cases.append(row)
        print(json.dumps(row), flush=True)

    def denied(*args, **kwargs):
        prohibited.append({'argumentTypes': [type(arg).__name__ for arg in args]})
        raise AssertionError('native/process/network/OS mutation prohibited')

    paths = [SOURCE, Path(__file__).resolve(), G / 'native_worker_wire.py', G / 'advance_same_claim_current_locks_v6.py',
             OLD / 'native_stack_runtime_v2.py', PROFILE, PROFILE_CAPTURE,
             *sorted(FIX.glob('*.json')), OLD / 'approved-v8-before-projection.json',
             OLD / 'approved-v8-review.json', OLD / 'local-nodes.json',
             *[OLD / f'node-{n}-native-proposal.json' for n in range(1, 5)]]
    input_pins = {str(path): sha(path) for path in paths}
    with tempfile.TemporaryDirectory(prefix='independent-native-producer-') as tmp, contextlib.ExitStack() as stack:
        for name in ('run', 'Popen', 'call', 'check_call', 'check_output'):
            stack.enter_context(patch.object(subprocess, name, denied))
        for name in ('socket', 'socketpair', 'create_connection'):
            stack.enter_context(patch.object(socket, name, denied))
        for name in ('system', 'popen', 'kill', 'fork', 'forkpty', 'posix_spawn', 'posix_spawnp', 'execv', 'execve', 'execvp', 'execvpe'):
            if hasattr(os, name):
                stack.enter_context(patch.object(os, name, denied))
        stack.enter_context(patch.object(ctypes, 'CDLL', denied))
        p = imported(SOURCE, 'independent_policy_source')
        w = imported(G / 'native_worker_wire.py', 'independent_policy_wire')
        base = imported(G / 'advance_same_claim_current_locks_v6.py', 'independent_policy_base')
        env = imported(OLD / 'native_stack_runtime_v2.py', 'independent_policy_actual_parser')
        h = Replay(p, w, base, env, Path(tmp).resolve())
        h.install(stack)

        def actual_pins():
            check(sha(PROFILE) == '3b3ded5ee085809bd2a4c78d6748ee70f84440de6526458e154ec3c9b820edf5', 'actual native profile bytes changed')
            check(sha(PROFILE_CAPTURE) == 'ab18833b92deb959b2d406bc98230e634c46f35b6c80282a1d86f7d483584101', 'actual profile capture changed')
            for row in json.loads((FIX / 'ACTUAL_SOURCE_REFERENCES.json').read_bytes()):
                check(sha(row['savedPath']) == row['sha256'], 'actual candidate/source/origin fixture changed')
            for row in json.loads((OLD / 'root-fixture-manifest.json').read_bytes()):
                check(sha(OLD / row['name']) == row['savedSha256'], 'actual native pool/proposal source changed')
        case('exact actual candidate/profile/native source/proposal fixture pins', actual_pins)
        s = h.make()
        driver_before = copy.deepcopy(vars(h.driver))
        case('actual native RPC view1 and actual980-byte manifest2 are distinct valid types', lambda:
             check(s.o['nativeProducer']['isolatedProfile']['manifestVersion'] == 2
                   and s.o['nativeProducer']['isolatedProfile']['nativeView']['version'] == 1,
                   'profile view schema was reinterpreted as manifest version'))
        case('actual NUL parser and four saved process identities bind sole Node1 producer', lambda:
             check(p.producer_binding(h.c, s.o) == s.o['nativeProducer'], 'producer changed'))
        case('named environment review leaves original protocol allowlist unchanged', lambda:
             check(vars(h.driver) == driver_before, 'shared allowlist mutated'))
        for node in range(4):
            original = h.env_buffers[s.o['processes']['nodes'][node]['pid']]
            row = s.o['processes']['nodes'][node]
            changed_env = dict(row['environment'], **{p.MINER_ENV: 'misakadev:synthetic-only-override'})
            h.env_buffers[row['pid']] = raw_environment(row['argv'], changed_env)
            case(f'Node{node + 1} hidden heartbeat override rejected by actual parser', lambda: p.producer_binding(h.c, s.o), 'environment override')
            h.env_buffers[row['pid']] = original
        for label, raw, error in [('truncated', b'x', 'truncated'), ('argc zero', bytes(8), 'invalid process argc')]:
            case('actual process parser rejects ' + label, lambda raw=raw: env.public_environment(raw, h.driver), error)
        for node in range(4):
            x = copy.deepcopy(s.o)
            x['nodes'][node]['profile']['profileId'] = '00' * 64
            case(f'Node{node + 1} profile identity drift rejected', lambda x=x: p.producer_binding(h.c, x), 'profile identity')
            x = copy.deepcopy(s.o)
            x['templateClocks'][node]['daa'] += 1
            case(f'Node{node + 1} actual candidate clock drift rejected', lambda x=x: p.actual_clock(x), 'clocks differ')
        for label, field, value in [('view2', 'version', 2), ('boolean view', 'version', True),
                                    ('future activation', 'activationDaa', s.o['checkpoint']['daa'] + 1),
                                    ('negative activation', 'activationDaa', -1)]:
            x = copy.deepcopy(s.o)
            for row in x['nodes']:
                row['profile'][field] = value
            case('native profile rejects ' + label, lambda x=x: p.producer_binding(h.c, x), 'profile identity')
        x = copy.deepcopy(s.o)
        x['processes']['nodes'][1]['argv'].append('--palw-heartbeat-miner-address=misakadev:synthetic')
        case('second heartbeat CLI producer rejected', lambda: p.producer_binding(h.c, x), 'only authenticated Node1')
        x = copy.deepcopy(s.o)
        x['processes']['nodes'][0]['argv'] = [arg for arg in x['processes']['nodes'][0]['argv'] if not arg.startswith('--palw-heartbeat-miner-address=')]
        case('absent Node1 heartbeat producer rejected', lambda: p.producer_binding(h.c, x), 'only authenticated Node1')
        x = copy.deepcopy(s.o)
        x['processes']['nodes'][2]['argv'].append('--gc2-isolated-profile=unreviewed')
        case('alternate profile argv syntax rejected', lambda: p.producer_binding(h.c, x), 'exact original native P2 profile')
        original_profile = h.fs[str(p.PROFILE)]
        h.fs[str(p.PROFILE)] = original_profile[:8] + b'\x01\0' + original_profile[10:]
        case('changed manifest header fails exact actual source digest', lambda: p.producer_binding(h.c, s.o), 'source changed')
        h.fs[str(p.PROFILE)] = original_profile
        changed_manifest = dict(json.loads(h.fs[h.candidate['manifest']['path']]))
        changed_manifest['consensus/core/src/palw_state_v2/gc2_dealer_publication/owner.rs'] = '0' * 64
        changed_path = h.tmp / 'synthetic-changed-source-manifest.json'
        changed_path.write_bytes(jraw(changed_manifest))
        changed_c = dict(h.c, candidateValue=copy.deepcopy(h.candidate))
        changed_c['candidateValue']['manifest'] = {'path': str(changed_path), 'sha256': sha(changed_path)}
        case('different authenticated native exclusion source fails before collection', lambda:
             p.producer_binding(changed_c, s.o), 'exclusion source differs')
        h.active_processes['nodes'][0]['started'] = 'synthetic changed process'
        case('process identity drift after environment reads rejected', lambda: p.producer_binding(h.c, s.o), 'process identity changed')

        s = h.make()
        primary = set(s.o['nodes'][0]['pool'])
        admission = h.collect(s, primary)
        case('full collector accepts exact saved ordinary proposal and retains raw evidence', lambda:
             check(len(admission['proposals']) == len(h.saved) == 1 and not h.calls
                   and p.validate_admission(s.o, w)[0] == admission, 'ordinary collection was synthesized or made extra RPC'))
        ordinary_kind = {key: 'ordinary' for key in primary}
        allowed, required = h.authorize(s, ordinary_kind)
        case('actual signed ordinary inputs and public UTXOs authorize every allowed fee', lambda:
             check(set(allowed) == primary and all(row['feeSompi'] == 250000 for row in allowed.values()), 'actual funding lost'))
        alternate = [required, next(key for key in primary if key not in s.o['selectedTransactions'])]
        actual_map, actual_order = p.actual_body(h.actual_body(s, allowed, alternate), allowed, required, w, {})
        case('actual native body can include an authorized ordinary omitted from old proposal', lambda:
             check(actual_order == alternate and set(actual_map) == set(alternate), 'old proposal used as actual body'))
        for label, mutate, error in [
                ('four peer body mismatch', lambda x: x['nodes'][3]['body']['header'].update(changed=True), 'bodies differ'),
                ('duplicate actual carrier', lambda x: [row['body']['transactions'].append(copy.deepcopy(row['body']['transactions'][1])) for row in x['nodes']], 'unknown, repeated'),
                ('changed actual signature', lambda x: [row['body']['transactions'][1]['transaction']['inputs'][0].update(signatureScript='00') for row in x['nodes']], 'authorized pre-edge bytes'),
                ('second coinbase', lambda x: [row['body']['transactions'].append(copy.deepcopy(row['body']['transactions'][0])) for row in x['nodes']], 'one first coinbase'),
                ('anchor omitted', lambda x: [row['body']['transactions'].__delitem__(1) for row in x['nodes']], 'permit anchor')]:
            x = h.actual_body(s, allowed, alternate)
            mutate(x)
            case('actual body rejects ' + label, lambda x=x: p.actual_body(x, allowed, required, w, {}), error)
        case('actual body rejects previously included carrier', lambda:
             p.actual_body(h.actual_body(s, allowed, alternate), allowed, required, w, {alternate[-1]: 1}), 'previously included')
        for label, mutate, error in [
                ('fee bool', lambda x: x['poolFees'].__setitem__(required, True), 'pool/fee binding differs'),
                ('authority missing', lambda x: x['edgeAuthorizations'].pop(required), 'full-pool fee/authority'),
                ('ordinary source intent changed', lambda x: x['edgeAuthorizations'][required]['intent'].update(txid='0' * 128), 'ordinary source authority'),
                ('native input absent', lambda x: x['nodes'][0]['backing']['outpoints'][0].update(present=False), 'input absent'),
                ('native/public UTXO mismatch', lambda x: x['nodes'][0]['publicUtxos'][0]['utxoEntry'].update(amount=1), 'UTXO rows differ')]:
            x = copy.deepcopy(s.o)
            mutate(x)
            case('allowed body rejects ' + label, lambda x=x: p.allowed_body(x, base, w, {}), error)
        case('allowed body rejects previously included transaction in current pool', lambda:
             p.allowed_body(s.o, base, w, {required: 1}), 'previously included')
        x = copy.deepcopy(s.o)
        x['nativeProducerAdmission']['proposals'][0]['templateSha256'] = '0' * 64
        case('raw proposal digest mutation rejected', lambda: p.validate_admission(x, w), 'raw witness changed')
        x = copy.deepcopy(s.o)
        x['nativeProducerAdmission']['proposals'][0]['transactionOrder'].reverse()
        case('proposal order cannot be normalized or forged', lambda: p.validate_admission(x, w), 'retained actual producer witness differs')
        x = copy.deepcopy(s.o)
        x['nativeProducerAdmission']['nativeAcceptanceClaimed'] = True
        case('witness cannot claim native selected acceptance', lambda: p.validate_admission(x, w), 'witness scope differs')

        s = h.make([('w1', 'worker'), ('w2', 'worker')], [['w1'], ['w2']])
        admission = h.collect(s)
        case('two genuine Node1 observations cover different current native workers', lambda:
             check(len(admission['proposals']) == 2 and len(h.saved) == 2
                   and admission['coveredWorkerIds'] == sorted(s.labels.values()), 'worker witnesses collapsed'))
        for txid in s.labels.values():
            case('exact worker membership binds native wire ' + txid[:8], lambda txid=txid:
                 check(p.evidence(s.o, dict(s.o['nodes'][0]['pool'][txid], id=txid), w)['nativeAcceptanceClaimed'] is False,
                       'membership falsely claims acceptance'))
        h.authorize(s, {key: 'worker' for key in s.labels.values()})
        case('collector waits between reads without clearing template cache', lambda:
             check(h.elapsed == 1.05 and [name for name, _ in h.calls] == ['getBlockDagInfo', 'getBlockTemplate', 'getBlockDagInfo'],
                   'unexpected read timing or cache operation'))
        for label, mutate, error in [
                ('clock bytes', lambda sc: h.fs.__setitem__(str(p.V / 'clock.json'), b'changed'), 'clock changed'),
                ('four pool state', lambda sc: sc.native_reply.update(virtualDaa=0), 'state or pool changed'),
                ('selected DAG sink', lambda sc: setattr(sc, 'dag_drift', True), 'source moved')]:
            z = h.make([('w1', 'worker'), ('w2', 'worker')], [['w1']])
            mutate(z)
            case('collection rejects changing ' + label, lambda z=z: h.collect(z), error)
        z = h.make([('w1', 'worker'), ('w2', 'worker')], [['w1']])
        case('eight observations without second worker HOLD before any native edge', lambda: h.collect(z), 'no actual producer witness')
        case('incomplete coverage retains all eight exact raw observations and no ninth call', lambda:
             check(len(h.saved) == 8 and sum(method == 'getBlockTemplate' for method, _ in h.calls) == 7
                   and all(Path(row['path']).is_file() for row in h.saved)
                   and abs(h.elapsed - 7 * 1.05) < 1e-9,
                   'HOLD lost evidence or exceeded finite collector'))

        s = h.make([('g1', 'gc2'), ('g2', 'gc2')], [['g1']])
        gc2 = set(s.labels.values())
        admission = h.collect(s, gc2=gc2)
        g1, g2 = s.labels['g1'], s.labels['g2']
        case('one genuine GC2 anchor excludes other known current GC2 from this edge', lambda:
             check(admission['selection']['mode'] == 'required-gc2-excludes-other-gc2'
                   and admission['selection']['requiredTransactionId'] == g1
                   and admission['selection']['excludedGc2Ids'] == [g2]
                   and admission['selection']['payloadAdmissionGrantedToExcluded'] is False,
                   'GC2 absence was promoted to admission'))
        allowed, required = h.authorize(s, {key: 'gc2' for key in gc2})
        case('excluded GC2 is absent from actual allowed map after full current source/fee checks', lambda:
             check(set(allowed) == {g1} and p.gc2_exclusion(s.o, g2, w)['mayAppearInActualBody'] is False,
                   'excluded GC2 received authority'))
        case('excluded GC2 cannot obtain a payload membership witness', lambda:
             p.evidence(s.o, dict(s.o['nodes'][0]['pool'][g2], id=g2), w), 'exact witnessed nonprimary')
        actual = h.actual_body(s, allowed, [g1])
        case('actual body with authenticated required GC2 anchor is accepted by policy only', lambda:
             check(list(p.actual_body(actual, allowed, required, w, {})[0]) == [g1], 'actual anchor lost'))
        unauthorized = dict(allowed, **{g2: {'transaction': s.o['nodes'][0]['pool'][g2], 'feeSompi': 250000,
                                            'authorization': {'kind': 'native-gc2-worker'}}})
        case('actual body containing excluded GC2 is rejected', lambda:
             p.actual_body(h.actual_body(s, unauthorized, [g1, g2]), allowed, required, w, {}), 'unknown, repeated')
        case('independent actual-body max1 guard rejects two GC2 markers even in a forged allowed map', lambda:
             p.actual_body(h.actual_body(s, unauthorized, [g1, g2]), unauthorized, required, w, {}), 'single GC2 service marker')
        for label, mutate in [
                ('conditional status false', lambda a: a['currentNativeSourceEligibility'].update(conditionalServiceRecognizedAtCandidate=False)),
                ('false payload admission', lambda a: a['currentNativeSourceEligibility'].update(nativePayloadAdmission=True)),
                ('inclusion promoted', lambda a: a.update(nativeInclusionAuthorizedThisEdge=True)),
                ('stale source point', lambda a: a['currentNativeSourceEligibility'].update(point='0' * 128)),
                ('fake current eligibility', lambda a: a.update(currentTurnNativeEligibility={})),
                ('exclusion anchor changed', lambda a: a['nativeExclusion'].update(requiredTransactionId=g2))]:
            x = copy.deepcopy(s.o)
            mutate(x['edgeAuthorizations'][g2])
            case('deferred GC2 rejects ' + label, lambda x=x: p.allowed_body(x, base, w, {}), 'current original source/fee')
        contract = {'round': {'genesis': s.o['checkpoint']['genesis']},
                    'protocolProfile': s.o['nodes'][0]['profile']['profileId'], 'booking': {'version': 6}, 'plan': {'version': 6}}
        case('actual view1/profile2 plus exact PLAN6 contract binds native conditional status', lambda:
             check(p.current_gc2_profile(s.o, contract) == s.o['nativeProducer']['isolatedProfile'], 'profile not bound'))
        for name, mutate in [
                ('plan version4', lambda c: c['plan'].update(version=4)),
                ('booking version4', lambda c: c['booking'].update(version=4)),
                ('other profile', lambda c: c.update(protocolProfile='0' * 128)),
                ('other genesis', lambda c: c['round'].update(genesis='0' * 128))]:
            c = copy.deepcopy(contract)
            mutate(c)
            case('native conditional profile rejects ' + name, lambda c=c: p.current_gc2_profile(s.o, c), 'version2 PLAN6 profile')

        s = h.make([('role', 'role'), ('g1', 'gc2'), ('g2', 'gc2')], [['role']])
        gc2 = {s.labels['g1'], s.labels['g2']}
        admission = h.collect(s, gc2=gc2, role=s.labels['role'])
        s.o['boundaryReview']['requiredTransactionId'] = s.labels['role']
        allowed, required = h.authorize(s, {txid: 'role' if name == 'role' else 'gc2' for name, txid in s.labels.items()})
        case('exact ROLE close witness is required anchor and excludes all recognized GC2', lambda:
             check(required == s.labels['role'] and set(allowed) == {required}
                   and admission['selection']['mode'] == 'required-lifecycle-excludes-gc2',
                   'ROLE was replaced by an arbitrary GC2 anchor'))
        z = h.make([('role', 'role'), ('g1', 'gc2')], [['g1']])
        case('missing exact ROLE close witness HOLDs even when GC2 is witnessed', lambda:
             h.collect(z, gc2={z.labels['g1']}, role=z.labels['role']), 'no actual producer witness')
        z = h.make([('g1', 'gc2')], [[]])
        case('conditional status without any native GC2 payload witness HOLDs', lambda:
             h.collect(z, gc2={z.labels['g1']}), 'no actual producer witness')
        z = h.make([('g1', 'gc2')], [['g1']])
        case('GC2 cannot be relabeled as ordinary primary', lambda:
             h.collect(z, primary={z.labels['g1']}, gc2={z.labels['g1']}), 'overlaps primary')

        s = h.make([('p1', 'paid'), ('p2', 'paid'), ('p3', 'paid'), ('p4', 'paid')], [['p1', 'p2', 'p3', 'p4']])
        ids = list(s.labels.values())
        group = h.group(ids)
        admission = h.collect(s, primary=set(ids), groups=[group])
        allowed, required = h.authorize(s, {key: 'paid' for key in ids}, [group])
        case('complete paid primary group has one genuine same-parent proposal witness', lambda:
             check(p.group_evidence(s.o, group, w)['group'] == group and len(admission['selection']['paidGroupWitnesses']) == 1,
                   'paid group authority assembled across different proposals'))
        case('complete paid actual body passes only with exact group and required anchor', lambda:
             check(set(p.actual_body(h.actual_body(s, allowed, ids), allowed, required, w, {}, [group])[0]) == set(ids),
                   'complete actual group rejected'))
        case('partial paid group in actual body is rejected', lambda:
             p.actual_body(h.actual_body(s, allowed, [required]), allowed, required, w, {}, [group]), 'only part of a paid group')
        x = copy.deepcopy(s.o)
        x['paidGroupReviews'] = []
        case('paid primary full witness without semantic review is insufficient', lambda:
             p.allowed_body(x, base, w, {}), 'complete semantic review')
        x = copy.deepcopy(s.o)
        x['edgeAuthorizations'][ids[0]]['kind'] = 'reviewed-ordinary'
        case('opaque paid primary cannot use plain ordinary fee exemption', lambda:
             p.allowed_body(x, base, w, {}), 'not an ordinary transfer')
        x = copy.deepcopy(s.o)
        x['edgeAuthorizations'][ids[0]]['nativeProducerAdmission']['templateSha256'] = '0' * 64
        case('paid authority must bind current complete witness', lambda:
             p.allowed_body(x, base, w, {}), 'exact complete native witness')
        z = h.make([('p1', 'paid'), ('p2', 'paid')], [['p1'], ['p2']])
        group2 = h.group(list(z.labels.values()))
        case('paid group split across separate proposals remains pre-edge HOLD', lambda:
             h.collect(z, primary=set(z.labels.values()), groups=[group2]), 'no actual producer witness')
        case('paid incomplete witness preserves all finite observations', lambda:
             check(len(h.saved) == 8, 'paid HOLD omitted raw evidence'))
        z = h.make([('p1', 'paid')], [['p1']])
        group3 = h.group([z.labels['p1'], '01' * 64])
        case('partly pending paid group cannot advance', lambda:
             h.collect(z, primary={z.labels['p1'], '01' * 64}, groups=[group3]), 'only partly present')
        z = h.make([('p1', 'paid'), ('p2', 'paid'), ('role', 'role')], [['p1', 'p2', 'role']])
        group4 = h.group([z.labels['p1'], z.labels['p2']])
        case('simultaneous paid-close and ROLE anchor conflict HOLDs', lambda:
             h.collect(z, primary=set(group4['ids']), groups=[group4], paid_anchor=z.labels['p1'], role=z.labels['role']),
             'simultaneous paid close and ROLE anchors')

    unchanged = {path: sha(path) for path in input_pins} == input_pins
    check(unchanged, 'source or actual fixture changed while independent suite ran')
    passed = sum(row['passed'] for row in cases)
    report = {'schema': 'independent-native-producer-policy-offline-review-v1',
              'status': 'PASS' if passed == len(cases) and not prohibited else 'FAIL',
              'passed': passed, 'total': len(cases), 'failed': len(cases) - passed,
              'inputPins': input_pins, 'inputPinsUnchanged': unchanged,
              'forbiddenAttempts': prohibited, 'nativeCalls': 0, 'networkCalls': 0,
              'newClockWrites': 0, 'signatures': 0, 'submissions': 0,
              'evidenceScope': {
                  'actual': 'saved candidate source manifest, original980-byte profile, native profile view1, four ordinary signed transactions/UTXOs/proposals and public process records',
                  'derived': 'before projection plus earlier actual public profile rows; clock serialization used only to test byte-stability; kernel NUL buffers reconstructed from retained argv/public env',
                  'synthetic': 'worker/GC2/ROLE/paid payloads and source authority transport objects test only policy boundaries; no synthetic admission or selected acceptance claimed',
                  'realFunctions': ['checked', 'producer_binding', 'proposal', 'actual_clock', 'held', 'pending_paid_groups',
                                    'selection', 'collect', 'validate_admission', 'evidence', 'group_evidence',
                                    'current_gc2_profile', 'gc2_exclusion', 'allowed_body', 'actual_body',
                                    'native wire codec and transaction_id', 'public_coin', 'pinned public_environment'],
                  'substitutedTransports': ['read-only filesystem mapping for exact retained Mac paths',
                                           'kernel process_environment read to real public_environment parser',
                                           'read-only RPC fixtures', 'runtimeOwner.process_set snapshot transport',
                                           'monotonic clock/sleep']}, 'cases': cases}
    output = Path(output).resolve()
    with output.open('xb') as handle:
        handle.write(jraw(report))
    print(json.dumps({'report': str(output), 'sha256': sha(output), 'status': report['status'],
                      'passed': passed, 'total': len(cases), 'forbiddenAttempts': len(prohibited)}), flush=True)
    return 0 if report['status'] == 'PASS' else 1


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--out', required=True)
    raise SystemExit(main(parser.parse_args().out))

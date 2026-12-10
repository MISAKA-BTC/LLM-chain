#!/usr/bin/env python3
"""Independent offline GC2 current-source -> exclusion function-graph review.

The actual pinned profile/process/source records are retained. Two Ready packets,
their funded reservation, public journals, and RPC responses are explicitly
synthetic. The real wire, public root/aux decoder, current-source verifier,
journal verifier, worker authorization, exclusion policy and actual-body checker
run. Only filesystem/kernel observations and RPC transports are substituted.
No cryptographic signature verification or actual native admission is claimed.
"""
from __future__ import annotations

import argparse
import ast
import contextlib
import copy
import ctypes
import hashlib
import importlib.machinery
import importlib.util
import json
import os
import socket
import struct
import subprocess
import sys
import tempfile
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

B = Path(__file__).resolve().parent
G = B.parent
FIX = B / 'saved_scope_fixture_01'
E = Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
POLICY = B / 'native_worker_producer_policy_v1.py'
WORKER = B / 'advance_same_claim_workers_gc2_v5.py'
PARSER = B / 'native_gc2_worker_packets_v2.py'
SCOPE = B / 'prepare_native_worker_scope_future_v4.py'
READER = FIX / '09-same_claim_orchestrator.py'
RESULTS = []
FORBIDDEN = []


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def check(value, message):
    if not value:
        raise AssertionError(message)


def imported(path, name):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def denied(*args, **kwargs):
    FORBIDDEN.append({'argumentTypes': [type(value).__name__ for value in args]})
    raise AssertionError('native/process/network/OS mutation prohibited')


def case(name, call, expected=None):
    error = None
    try:
        call()
        passed = expected is None
    except BaseException as exc:
        error = str(exc)
        passed = expected is not None and expected in error
    row = {'name': name, 'passed': passed, 'expectedError': expected, 'error': error}
    RESULTS.append(row)
    print(json.dumps(row), flush=True)


def synthetic_rows(gc2, wire, profile):
    """Reuse only the retained explicit public fixture, never its test main."""
    source = (G / 'review_native_gc2_worker_v2.py').read_text()
    nodes = [node for node in ast.parse(source).body
             if isinstance(node, ast.FunctionDef) and node.name in ('hid', 'fixture')]
    check(len(nodes) == 2, 'retained fixture functions changed')
    text = '\n\n'.join(ast.get_source_segment(source, node) for node in nodes)
    replacements = {
        'hid(2)': "bytes.fromhex(profile['genesis'])",
        'hid(15)': "bytes.fromhex(profile['profileId'])",
        'q(1000)+q(900)+q(950)': 'q(100000)+q(90000)+q(95000)',
        'q(1950)': 'q(96000)',
        '800 if i<5 else 949': '80000 if i<5 else 94999',
    }
    for before, after in replacements.items():
        check(before in text, 'explicit fixture transformation missing: ' + before)
        text = text.replace(before, after)
    ns = {'m': gc2, 'w': wire, 'struct': struct, 'hashlib': hashlib,
          'q': lambda value: struct.pack('<Q', value), 'profile': profile}
    exec(compile(text, '<explicit synthetic GC2 public rows>', 'exec'), ns)
    return ns['fixture']()


def synthetic_proof(original, additions):
    """A synthetic root using the actual retained native framing and decoder."""
    proof = copy.deepcopy(original)
    # Keep this small isolated test collection; its synthetic root is explicit.
    values = {bytes([212]) + len(key).to_bytes(4, 'little') + key: value
              for key, value in additions.items()}
    keys = sorted(values, key=lambda key: (key[0], key[5:]))
    aux = hashlib.blake2b(key=b'misaka-palw/kernel-route/aux-root/v1')
    aux.update(len(keys).to_bytes(8, 'little'))
    for key in keys:
        aux.update(key)
        aux.update(len(values[key]).to_bytes(4, 'little'))
        aux.update(values[key])
    preimage = bytearray(proof['statePreimage'])
    tag = b'kernel-route/v1'
    check(preimage.count(tag) == 1, 'saved native root framing differs')
    at = preimage.index(tag) + len(tag) + 64
    preimage[at:at + 64] = aux.digest()
    proof['statePreimage'] = list(preimage)
    proof['rows'] = [{'key': list(key), 'value': list(values[key])} for key in keys]
    proof['header']['palwStateRoot'] = hashlib.blake2b(
        preimage, key=b'misaka-palw/state-v2/state-root/v1').hexdigest()
    return proof


class Graph:
    def __init__(self, tmp, stack):
        self.tmp = tmp
        self.serial = 0
        self.calls = []
        self.policy = imported(POLICY, 'independent_gc2_policy')
        self.wire = imported(G / 'native_worker_wire.py', 'independent_gc2_wire')
        self.base = imported(G / 'advance_same_claim_current_locks_v6.py', 'independent_gc2_base')
        self.gc2 = imported(PARSER, 'independent_gc2_parser')
        self.worker = imported(WORKER, 'independent_gc2_worker')
        self.scope = imported(SCOPE, 'independent_gc2_scope')
        stack.enter_context(patch.dict(sys.modules, {
            'misaka_wrpc_json': SimpleNamespace(WsRpc=denied),
            'palw_fleet_pin': SimpleNamespace(observe=denied),
        }))
        self.reader = imported(READER, 'independent_gc2_public_rows')
        check(sha(READER) == self.scope.READER_SHA, 'native row-reader pin differs')
        replay = imported(B / 'test_independent_native_producer_policy_v1.py', 'independent_gc2_transports')
        env = imported(G / 'producer_template_01/native_stack_runtime_v2.py', 'independent_gc2_kernel_parser')
        self.h = replay.Replay(self.policy, self.wire, self.base, env, tmp)
        self.h.fs[str(self.gc2.PRODUCER)] = POLICY.read_bytes()
        self.h.source_fs = copy.deepcopy(self.h.fs)
        self.h.install(stack)
        original_loader = importlib.machinery.SourceFileLoader.get_data
        stack.enter_context(patch.object(importlib.machinery.SourceFileLoader, 'get_data',
            lambda owner, path: self.h.fs[path] if path in self.h.fs else original_loader(owner, path)))
        self.original_proof = json.loads((FIX / '02-native-source-proof.json').read_bytes())
        self.rows, self.contract, self.points, self.key = synthetic_rows(
            self.gc2, self.wire, self.h.actual_profiles[0])
        self.proof = synthetic_proof(self.original_proof, self.rows)
        self.c = self.h.c
        graph = self

        class Peer:
            def __init__(self, port, timeout):
                check(38120 <= port <= 38123 and timeout == 90, 'undeclared native transport')
                self.node = port - 38119
            def close(self):
                pass

        self.c['audit'] = SimpleNamespace(WsRpc=Peer, request=graph.request)

    def request(self, peer, method, args=None):
        self.calls.append((peer.node, method, copy.deepcopy(args)))
        s = self.scene
        if method == 'getBlockDagInfo':
            return {'sink': s.o['checkpoint']['block'], 'virtualDaaScore': s.o['templateClocks'][0]['daa']}
        if method == 'getPalwStateProof':
            check(args == {'blockHash': s.o['checkpoint']['block'], 'collection': 'kernel-aux-v32'},
                  'unexpected native source proof parameters')
            return copy.deepcopy(s.proof_by_node[peer.node - 1])
        if method == 'getPalwFenceSchedule':
            clock = self.policy.actual_clock(s.o)
            check(args == {'view': 'gc2-conditional-status-v6', 'key': '/'.join((
                s.o['checkpoint']['block'], s.contract['reservation'], str(clock['blue']), str(clock['daa'])))},
                  'native current reservation/clock request changed')
            return copy.deepcopy(s.status_by_node[peer.node - 1])
        if method == 'getUtxosByAddresses':
            check(args == {'addresses': [s.group['payerAddress']]}, 'native sponsor request changed')
            return {'entries': copy.deepcopy(s.coins_by_node[peer.node - 1])}
        if method == 'getBlockTemplate':
            check(args == {'payAddress': s.o['nativeProducer']['payAddress'], 'extraData': []},
                  'native producer request changed')
            return copy.deepcopy(s.templates[0])
        raise AssertionError('undeclared native method: ' + method)

    def fresh(self):
        self.serial += 1
        self.calls = []
        scene = self.h.make(kinds=[], proposals=[[]])
        self.scene = scene
        o = scene.o
        o['checkpoint']['palwCommitment'] = self.proof['header']['palwStateRoot']
        contract = copy.deepcopy(self.contract)
        scope = {'gc2Contracts': {contract['slot']: contract},
                 'maximumGc2WorkerTransactions': 165, 'maximumAllGc2FeeSompi': 165 * 700000}
        folder = self.tmp / ('case-' + str(self.serial))
        folder.mkdir()
        journal = folder / 'journal'
        journal.mkdir()
        evidence = folder / 'source-proof'
        evidence.mkdir()
        payer = '000076c440' + contract['booking']['sponsor'] + '88a6'
        group = {'node': 2, 'journal': str(journal), 'payerScriptPublicKey': payer,
                 'payerAddress': 'explicit-synthetic-native-sponsor-address',
                 'contract': contract, 'entries': [],
                 'installation': {'fixture': 'synthetic scoped reservation; not live installation'}}
        o['protected'] = {str(journal): {}}
        self.c.update(gc2Module=self.gc2, gc2Groups={contract['slot']: group}, workerScope=scope,
                      workerEntries={}, producerPolicy=self.policy, actualIncluded={},
                      futureScopeModule=self.scope, futureReader=self.reader, evidenceOut=evidence)
        self.c.pop('futureRowsCache', None)
        self.c['nativeSourceProofs'] = []
        coins = [{'address': group['payerAddress'], 'outpoint': copy.deepcopy(point),
                  'utxoEntry': {'amount': 1000000, 'scriptPublicKey': payer,
                                'blockDaaScore': 10, 'isCoinbase': False}} for point in self.points]
        script = b'\x4d' + struct.pack('<H', 4628) + bytes(4627) + b'\x01\x4d' + struct.pack('<H', 2592) + self.key
        transactions, entries, packets = [], [], []

        def keep(name, raw):
            with (journal / name).open('xb') as handle:
                handle.write(raw)
            o['protected'][str(journal)][name] = {'bytes': len(raw), 'sha256': hashlib.sha256(raw).hexdigest()}

        for sender, coin in enumerate(coins):
            name = f'gc2-ready-0-{sender}.packet'
            raw = (b'TB1RDY01' + struct.pack('>I', 64) + bytes.fromhex(contract['roundRef'])
                   + struct.pack('>II', 0, sender) + bytes([20]) * 64 + bytes([21]) * 64 + bytes(4627))
            tx = {'version': 0, 'inputs': [{'previousOutpoint': coin['outpoint'],
                  'signatureScript': script.hex(), 'sequence': (1 << 64) - 1, 'sigOpCount': 1}],
                  'outputs': [{'value': 999900, 'scriptPublicKey': payer}], 'lockTime': 0,
                  'subnetworkId': self.wire.LIFECYCLE, 'gas': 0, 'payload': raw.hex(), 'mass': 0, 'id': '00' * 64}
            tx['id'] = self.wire.transaction_id(tx)
            entry = {'assignment': contract['slot'], 'packet': name,
                     'outpoint': 'gc2-reservation', 'maximumFeeSompi': 700000}
            packet = self.gc2.inspect(tx, entry, scope, o['templateClocks'][0])
            body = self.wire.encode(tx)
            action = self.wire.action_id(o['checkpoint']['genesis'], contract['slot'], name)
            keep('funded-action-' + action + '.signed', self.wire.digest(body) + body)
            keep('funded-action-' + action + '.intent', self.wire.digest(self.gc2.authority_binding(
                tx, o['checkpoint'], entry, [coin], 700000, self.wire)))
            prefix = 'gc2-fee-' + contract['slot'] + '-' + name
            keep(prefix + '.signed', body)
            keep(prefix + '.inputs', self.wire.u32(1) + self.wire.point(coin['outpoint']))
            keep('common-fee-' + self.policy.token(coin['outpoint']).replace(':', '-'), self.wire.digest(raw))
            keep('gc2-' + contract['slot'] + '-' + name, raw)
            transactions.append(tx)
            entries.append(entry)
            packets.append(packet)
        group['entries'] = entries
        pool = {tx['id']: {key: value for key, value in tx.items() if key != 'id'} for tx in transactions}
        backing = [{'outpoint': self.policy.token(coin['outpoint']), 'present': True,
                    'amount': coin['utxoEntry']['amount'], 'scriptVersion': 0,
                    'scriptHex': payer[4:], 'blockDaaScore': 10, 'isCoinbase': False} for coin in coins]
        for row in o['nodes']:
            row.update(pool=copy.deepcopy(pool), transactions={tx['id']: copy.deepcopy(tx) for tx in transactions},
                       backing={'outpoints': copy.deepcopy(backing)}, publicUtxos=copy.deepcopy(coins))
        o['poolFees'] = {tx['id']: 100 for tx in transactions}
        anchor, excluded = [tx['id'] for tx in transactions]
        scene.templates = [self.h.template(o, [anchor])]
        for row in o['nodes']:
            row['template'] = copy.deepcopy(scene.templates[0])
        scene.native = {'sink': o['checkpoint']['block'], 'virtualDaa': o['templateClocks'][0]['daa'],
                        'pool': {txid: {'transaction': dict(tx, id=txid), 'fee': 100} for txid, tx in pool.items()}}
        scene.native_reply = copy.deepcopy(scene.native)
        clock = self.policy.actual_clock(o)
        status = {'statusViewVersion': 6, 'version': 6, 'point': o['checkpoint']['block'],
                  'stateDaa': o['checkpoint']['daa'], 'stateBlue': o['checkpoint']['blue'],
                  'candidateBlue': clock['blue'], 'candidateDaa': clock['daa'],
                  'reservation': contract['reservation'], 'slot': contract['slot'],
                  'profile': contract['protocolProfile'], 'acceptedPlan': contract['plan']['transaction'],
                  'planAcceptedAt': contract['plan']['acceptedBlock'], 'authorityAnchor': contract['authorityAnchor'],
                  'holderKeyHashes': contract['holderKeyHashes'], 'funded': True, 'activated': True,
                  'nextEligibleStage': 3, 'sharedCapacityAtCandidate': True,
                  'status': 'candidateEligibleSubjectToCarrierChecks', 'stages': copy.deepcopy(contract['booking']['stages'])}
        response = {'available': True, 'found': True, 'nowDaa': o['checkpoint']['daa'], 'viewJson': json.dumps(status)}
        scene.__dict__.update(contract=contract, group=group, entries=entries, packets=packets,
                              txs=transactions, anchor=anchor, excluded=excluded, status=status,
                              status_by_node=[copy.deepcopy(response) for _ in range(4)],
                              coins_by_node=[copy.deepcopy(coins) for _ in range(4)],
                              proof_by_node=[copy.deepcopy(self.proof) for _ in range(4)])
        self.h.collect(scene, gc2={anchor, excluded})
        return scene

    def status_change(self, scene, **updates):
        scene.status.update(updates)
        for row in scene.status_by_node:
            row['viewJson'] = json.dumps(scene.status)

    def source(self, scene, which=1, packet=None):
        return self.gc2.verify_source(self.c, scene.o, scene.txs[which], scene.entries[which], scene.group,
            scene.packets[which] if packet is None else packet, self.wire,
            {'native_four': self.worker.native_four, 'public_rows': self.worker.public_rows})

    def authorize(self, scene):
        proofs = self.worker.authorize(self.c, {'transactions': []}, self.base, self.wire, None,
                                       scene.o, {}, {}, {})
        scene.o['edgeAuthorizations'] = proofs
        scene.o['paidGroupReviews'] = []
        allowed, required = self.policy.allowed_body(scene.o, self.base, self.wire, {})
        return proofs, allowed, required


def main(output):
    manifest_path = B / 'FUTURE_GC2_PRODUCER_SOURCE_MANIFEST.json'
    manifest = json.loads(manifest_path.read_bytes())
    paths = [Path(__file__).resolve(), manifest_path, G / 'review_native_gc2_worker_v2.py',
             B / 'test_independent_native_producer_policy_v1.py', G / 'native_worker_wire.py',
             G / 'advance_same_claim_current_locks_v6.py', READER, FIX / '02-native-source-proof.json',
             *[B / row['name'] for row in manifest['files']]]
    pins = {str(path): sha(path) for path in paths}
    for row in manifest['files']:
        check(pins[str(B / row['name'])] == row['sha256'], 'operational source differs from frozen manifest')
    with tempfile.TemporaryDirectory(prefix='gc2-source-exclusion-') as directory, contextlib.ExitStack() as stack:
        for name in ('run', 'Popen', 'call', 'check_call', 'check_output'):
            stack.enter_context(patch.object(subprocess, name, denied))
        for name in ('socket', 'socketpair', 'create_connection'):
            stack.enter_context(patch.object(socket, name, denied))
        for name in ('system', 'popen', 'kill', 'fork', 'forkpty', 'posix_spawn', 'posix_spawnp', 'execv', 'execve', 'execvp', 'execvpe'):
            if hasattr(os, name):
                stack.enter_context(patch.object(os, name, denied))
        stack.enter_context(patch.object(ctypes, 'CDLL', denied))
        g = Graph(Path(directory).resolve(), stack)

        def positive():
            scene = g.fresh()
            proofs, allowed, required = g.authorize(scene)
            proof = proofs[scene.excluded]
            check(set(allowed) == {scene.anchor} and required == scene.anchor, 'excluded Ready leaked into allowed body')
            check(proof['currentTurnNativeEligibility'] is None and proof['nativeInclusionAuthorizedThisEdge'] is False,
                  'excluded Ready was mislabeled admitted')
            source = proof['currentNativeSourceEligibility']
            check(source['conditionalServiceRecognizedAtCandidate'] is True and source['nativePayloadAdmission'] is False
                  and source['conditionalStatusAloneIsAdmission'] is False and source['requiresLaterPaidEventReceipt'] is True,
                  'source eligibility overclaims payload admission')
            check(len(source['journal']['journal']) == 5 and len(source['sourceRecords']) == 1,
                  'full funded/legacy/input-lock/raw-packet journals did not run')
            check({node for node, method, args in g.calls if method == 'getPalwFenceSchedule'} == {1, 2, 3, 4},
                  'native current stage was not read through all four actual functions')
            after = g.h.actual_body(scene, allowed, [scene.anchor])
            actual, order = g.policy.actual_body(after, allowed, required, g.wire, {})
            check(set(actual) == {scene.anchor} and order == [scene.anchor],
                  'actual body inclusion did not retain only native anchor')

        case('real_worker_route_source_journal_exclusion_and_actual_body', positive)
        case('real_source_verifier_returns_no_payload_admission', lambda: check(
            g.source(g.fresh())['nativePayloadAdmission'] is False, 'source verifier grants admission'))

        def change_status(**changes):
            scene = g.fresh()
            g.status_change(scene, **changes)
            g.authorize(scene)

        for field, value in (
            ('reservation', 'f0' * 64), ('slot', 'f1' * 64), ('profile', 'f2' * 64),
            ('acceptedPlan', 'f3' * 64), ('planAcceptedAt', 'f4' * 64), ('authorityAnchor', 'f5' * 64),
            ('holderKeyHashes', ['f6' * 64] * 4), ('funded', False), ('activated', False),
            ('nextEligibleStage', 4), ('sharedCapacityAtCandidate', False),
            ('status', 'currentlyIneligible'), ('candidateBlue', 0), ('candidateDaa', 0),
            ('stateBlue', 0), ('stateDaa', 0), ('point', 'f7' * 64), ('version', 5)):
            case('reject_current_native_' + field, lambda field=field, value=value: change_status(**{field: value}),
                 'GC2 native actual stage or authority differs')

        def mutate(call):
            scene = g.fresh()
            call(scene)
            return g.authorize(scene)

        case('reject_four_status_disagreement', lambda: mutate(lambda s: s.status_by_node[3].update(found=False)),
             'four native replies differ')
        case('reject_native_status_unavailable', lambda: mutate(lambda s: [r.update(found=False) for r in s.status_by_node]),
             'GC2 actual native status unavailable')
        case('reject_status_parent_daa_changed', lambda: mutate(lambda s: [r.update(nowDaa=0) for r in s.status_by_node]),
             'GC2 actual native status unavailable')
        case('reject_parsed_packet_round_changed', lambda: g.source((s := g.fresh()), packet=dict(s.packets[1], round='ff' * 64)),
             'GC2 parsed packet changed')
        case('reject_parsed_packet_reservation_changed', lambda: g.source((s := g.fresh()), packet=dict(s.packets[1], reservation='ff' * 64)),
             'GC2 parsed packet changed')

        def raw_round():
            s = g.fresh()
            tx = copy.deepcopy(s.txs[1])
            raw = bytearray.fromhex(tx['payload'])
            raw[12] ^= 1
            tx['payload'] = bytes(raw).hex()
            g.gc2.inspect(tx, s.entries[1], g.c['workerScope'], s.o['templateClocks'][0])
        case('reject_ready_raw_round_changed', raw_round, 'GC2 Ready framing/round differs')

        def window():
            s = g.fresh()
            s.status['stages'][3]['deadlineDaa'] -= 1
            g.status_change(s)
            g.authorize(s)
        case('reject_signed_native_stage_window_change', window, 'GC2 native status changes original window')

        case('reject_four_candidate_clock_disagreement', lambda: mutate(
            lambda s: s.o['templateClocks'][3].update(daa=s.o['templateClocks'][3]['daa'] + 1)),
             'four actual native candidate clocks differ')
        case('reject_absent_current_sponsor_input', lambda: mutate(lambda s: [r.pop() for r in s.coins_by_node]),
             'current original GC2 input is unavailable')
        case('reject_four_sponsor_utxo_disagreement', lambda: mutate(lambda s: s.coins_by_node[3].pop()),
             'four native replies differ')

        def coin_amount(s):
            for coins in s.coins_by_node:
                coins[1]['utxoEntry']['amount'] += 1
        case('reject_changed_original_coin_amount_intent', lambda: mutate(coin_amount), 'native GC2 retained bytes differ')
        def fee_mismatch():
            s = g.fresh()
            s.o['poolFees'][s.excluded] = 101
            g.source(s)
        case('reject_pool_fee_mismatch', fee_mismatch, 'GC2 native mempool fee differs')

        def journal_change(s):
            file = next(Path(s.group['journal']).glob('*gc2-ready-0-1.packet.signed'))
            raw = bytearray(file.read_bytes())
            raw[-1] ^= 1
            file.write_bytes(raw)
        case('reject_changed_exact_legacy_signed_journal', lambda: mutate(journal_change), 'native GC2 retained bytes differ')
        case('reject_missing_protected_public_inventory', lambda: mutate(
            lambda s: s.o['protected'][s.group['journal']].clear()), 'native GC2 record absent')
        def contract_round():
            s = g.fresh()
            s.contract['roundRef'] = 'ee' * 64
            g.source(s)
        case('reject_changed_original_slot_contract', contract_round, 'GC2 Ready framing/round differs')

        def proof_change(s):
            for row in s.proof_by_node:
                row['statePreimage'][0] ^= 1
        case('reject_unrooted_native_source_preimage', lambda: mutate(proof_change), 'native state proof root mismatch')
        case('reject_four_source_proof_disagreement', lambda: mutate(
            lambda s: s.proof_by_node[3].update(available=False)), 'four native replies differ')

        def excluded_body():
            s = g.fresh()
            proofs, allowed, required = g.authorize(s)
            supplied = dict(allowed)
            supplied[s.excluded] = {'transaction': s.o['nodes'][0]['pool'][s.excluded]}
            after = g.h.actual_body(s, supplied, [s.anchor, s.excluded])
            g.policy.actual_body(after, allowed, required, g.wire, {})
        case('reject_excluded_carrier_in_actual_child', excluded_body,
             'actual body includes an unknown, repeated or previously included carrier')

        def omitted_anchor():
            s = g.fresh()
            proofs, allowed, required = g.authorize(s)
            g.policy.actual_body(g.h.actual_body(s, allowed, []), allowed, required, g.wire, {})
        case('reject_actual_child_without_required_anchor', omitted_anchor,
             'actual native body omitted the exact required permit anchor')

        def status_as_admission():
            s = g.fresh()
            proofs, allowed, required = g.authorize(s)
            proofs[s.excluded]['currentNativeSourceEligibility']['nativePayloadAdmission'] = True
            g.policy.allowed_body(s.o, g.base, g.wire, {})
        case('reject_conditional_status_relabelled_as_admission', status_as_admission,
             'deferred GC2 lacks current original source/fee or pinned native exclusion')

    after = {str(path): sha(path) for path in paths}
    check(after == pins, 'reviewed source bytes changed during independent test')
    check(not FORBIDDEN, 'forbidden external API was attempted')
    report = {'schema': 'independent-native-gc2-source-exclusion-offline-review-v1',
              'status': 'PASS' if all(row['passed'] for row in RESULTS) else 'FAIL',
              'count': len(RESULTS), 'passed': sum(row['passed'] for row in RESULTS),
              'failed': sum(not row['passed'] for row in RESULTS), 'forbiddenAttempts': FORBIDDEN,
              'sourcePins': pins, 'sourcePinsUnchanged': after == pins, 'cases': RESULTS,
              'fixtureScope': 'Actual pinned source/profile/process framing; explicitly synthetic GC2 contract, Ready bodies, public signature shapes, journals, recomputed native proof root and RPC observations.',
              'realFunctions': ['worker.gc2_route', 'worker.authorize', 'worker.gc2_authorize',
                  'worker.native_four', 'worker.public_rows', 'scope.authenticated_rows', 'reader.read_rows',
                  'gc2.source_contract', 'gc2.inspect', 'gc2.verify_source', 'gc2.verify', 'gc2.verify_journal',
                  'gc2.payer_coins', 'policy.collect', 'policy.current_gc2_profile', 'policy.gc2_exclusion',
                  'policy.allowed_body', 'policy.actual_body'],
              'liveNativeActions': 0, 'privateKeyReads': 0, 'signaturesCreated': 0,
              'nativeAdmissionClaimed': False, 'crossCohortInstallationClaimed': False}
    with output.open('x') as handle:
        json.dump(report, handle, indent=2, sort_keys=True)
        handle.write('\n')
    print(json.dumps({'status': report['status'], 'passed': report['passed'], 'count': report['count'],
                      'output': str(output), 'sha256': sha(output)}), flush=True)
    return 0 if report['status'] == 'PASS' else 1


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--out', required=True, type=Path)
    raise SystemExit(main(parser.parse_args().out.resolve()))

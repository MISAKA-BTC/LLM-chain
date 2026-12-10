#!/opt/homebrew/bin/python3
"""Reconcile exactly one already selected ordinary edge, then finish its tail.

The original failed execution and signed transaction remain immutable. Review
authenticates the real child and current held state. Execute advances only new
children within the original total budget, using the normal native worker path.
No native transaction signing/submission, replay, rollback or header override.
"""
from __future__ import annotations
import argparse
import copy
import fcntl
import hashlib
import importlib.util
import json
import os
import re
import subprocess
import sys
import time
from contextlib import ExitStack, closing
from pathlib import Path

E = Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
F = E.parent / 'mac-devnet-short-court-rolling-three'
V = F / 'variable-clock'
ORIGINAL = E / 'advance_same_claim_workers_locks_v7.py'
ORIGINAL_SHA = '6284b4cf11b4c17918c8d64039dd98837eb58bf320e6bbf918651c559e913c21'
MIXED = E / 'advance_same_claim_workers_locks_v8.py'
MIXED_SHA = '65bde0df18c474acb08f3591eefe4ae9f3c4c61e32dbfc7ec868a6e06762320b'
RETRY = E / 'pace_to_native_read_retry_v1.py'
RETRY_SHA = 'dd4fe8c13c4e90b3c5b532e13bbfa8edf67996f7d49a1edaf448485c8f538826'
REVIEW_SCHEMA = 'same-claim-one-edge-observation-recovery-review-v1'
OP_SCHEMA = 'same-claim-one-edge-observation-recovery-operation-v1'
RECOVERY_SCHEMA = 'same-claim-one-edge-observation-recovery-v1'
MAX_RECOVERY_WALL_SECONDS = 600

def need(ok, why):
    if not ok:
        raise RuntimeError(why)

def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()

def ref(path):
    return {'path': str(path), 'sha256': sha(path)}

def checked(value):
    need(type(value) is dict and set(value) == {'path', 'sha256'}, 'exact immutable reference required')
    path = Path(value['path'])
    need(path.is_absolute() and path.is_file() and not path.is_symlink()
         and path.resolve(strict=True) == path and sha(path) == value['sha256'], 'reference changed/noncanonical')
    return path

def load(path):
    return json.loads(Path(path).read_bytes())

def save(path, value):
    with Path(path).open('x') as stream:
        json.dump(value, stream, indent=2, sort_keys=True)
        stream.write('\n')
        stream.flush()
        os.fsync(stream.fileno())
    return ref(path)

def module(path, digest, name):
    checked({'path': str(path), 'sha256': digest})
    spec = importlib.util.spec_from_file_location(name, path)
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value

def boot():
    checked({'path': str(ORIGINAL), 'sha256': ORIGINAL_SHA})
    retry = module(RETRY, RETRY_SHA, 'recovery_native_read_retry')
    mixed = module(MIXED, MIXED_SHA, 'recovery_native_mixed_v8')
    base, wire, packets = mixed.boot()
    return mixed, base, wire, packets, retry

def no_completed_receipt(directory):
    need(not (directory / 'operation.json').exists()
         and not (directory / 'edge-0001/result.json').exists()
         and not (directory / 'edge-0001/after.json').exists(),
         'a completed or different partial edge requires another recovery type')
    edges = sorted(p.name for p in directory.glob('edge-*'))
    need(edges == ['edge-0001'], 'exactly one unreceipted edge attempt required')

def failed_run(failure_ref, m, b, w, retry):
    failure_path = checked(failure_ref)
    directory = failure_path.parent
    need(failure_path.name == 'held-incomplete.json' and directory.parent == E,
         'original direct evidence child required')
    no_completed_receipt(directory)
    references = {'failure': failure_ref}
    def read(name):
        path = directory / name
        item = ref(path)
        references[name] = item
        return load(checked(item))
    failed = load(failure_path)
    need(failed['status'] == 'HELD_INCOMPLETE' and failed['completedEdges'] == []
         and failed['includedTransactions'] == {} and failed['automaticRetry'] is False
         and failed['resignOnIncomplete'] is False and failed['helperSignatures'] == 0
         and failed['helperSubmissions'] == 0
         and failed['failure'] == {'error': 'normal one-edge pacer failed; held, no automatic retry',
                                  'errorType': 'RuntimeError', 'phase': 'pacing-native-edge-1'}
         and failed['proofError'] == 'native selected history differs from paced edges'
         and failed['proofErrorType'] == 'RuntimeError', 'unsupported incomplete execution')
    intent = read('intent.json')
    plan_ref = intent['plan']
    p = m.validate_plan(load(checked(plan_ref)), b)
    original_review = load(checked(intent['review']))
    need(original_review['schema'] == 'same-claim-native-worker-advance-review-v1'
         and original_review['helper'] == {'path': str(ORIGINAL), 'sha256': ORIGINAL_SHA}
         and original_review['plan'] == plan_ref and original_review['runtimeContext'] == p['runtimeContext']
         and original_review['workerScope'] == intent['workerScope'] == p['workerScope']
         and original_review['minimumChildren'] == intent['minimumChildren'] == p['minimumChildren']
         and original_review['maximumChildren'] == intent['maximumChildren'] == p['children']
         and intent['helperSignatures'] == intent['helperSubmissions'] == 0,
         'original review/intent/plan binding differs')
    before = read('before.json')
    edge_before = read('edge-0001/before.json')
    prior = load(checked(original_review['before']))
    need(before == edge_before and all(prior[k] == before[k] for k in ('checkpoint', 'clock', 'processes')),
         'original reviewed source/process/clock differs')
    need({k: before['checkpoint'][k] for k in ('block', 'blue', 'daa')} == p['parent'],
         'original parent differs')
    need(before['permitAbsent'] is True and len(before['nodes']) == 4
         and [v['node'] for v in before['nodes']] == [1, 2, 3, 4], 'original four-node held source required')
    b.body_matches(before, {})
    b.validate_funding(p, before)
    primary = {v['txid']: v for v in p['transactions']}
    expected = before['selectedTransactions']
    need(set(expected) == set(primary) and set(before['selectedTransactionOrder']) == set(expected)
         and len(before['selectedTransactionOrder']) == len(expected)
         and before['edgeAuthorizations'] == {txid: {'kind': 'reviewed-ordinary', 'intent': value}
                                              for txid, value in primary.items()},
         'only the exact original ordinary intents may be reconciled')
    for row in before['nodes']:
        need(row['checkpoint'] == before['checkpoint'] and row['pool'] == expected
             and row['transactions'] == expected, 'original four-peer ordinary bodies differ')
        b.template_matches(row['template']['block'], expected)
    for txid, tx in expected.items():
        full = dict(tx, id=txid)
        w.encode(full)
        need(w.transaction_id(full) == txid, 'original signed transaction identity differs')
    edge_intent = read('edge-0001/intent.json')
    wanted = {'sink': before['checkpoint']['block'], 'daa': before['nodes'][0]['virtualDaa'],
              'transactionId': sorted(expected)[0]}
    bounds = b.bound(p, before['checkpoint'], before['templateClocks'])
    need(edge_intent['parent'] == before['checkpoint'] and edge_intent['nativeNext'] == before['templateClocks']
         and edge_intent['bounds'] == bounds and edge_intent['expectedBodyIds'] == before['selectedTransactionOrder']
         and edge_intent['clockWriter'] == {'path': str(retry.ORIGINAL), 'sha256': retry.ORIGINAL_SHA},
         'original edge authority or native clock writer differs')
    command = edge_intent['command']
    need(len(command) == 9 and command[1:] == ['-B', str(retry.ORIGINAL), '--blocks', '1',
         '--before-blue', str(bounds['beforeBlue']), '--require-transaction', sorted(expected)[0]],
         'original finite edge command differs')
    checked(edge_intent['clockWriter'])
    pacer = read('edge-0001/pacer-result.json')
    permit = read('edge-0001/paced-permit.json')
    need(type(pacer['pid']) is int and pacer['pid'] > 0 and type(pacer['returncode']) is int
         and pacer['returncode'] == 1 and permit == wanted and pacer['permit']['value'] == wanted
         and pacer['permit']['archive'] == references['edge-0001/paced-permit.json'],
         'failed pacer or exact restricted permit differs')
    log = directory / 'edge-0001/pacer.log'
    references['edge-0001/pacer.log'] = ref(log)
    lines = checked(references['edge-0001/pacer.log']).read_text().splitlines()
    error = RuntimeError(lines[-1].removeprefix('RuntimeError: '))
    need(lines[-1].startswith('RuntimeError: ') and retry.retryable('getBlock',
         {'hash': p['parent']['block'], 'includeTransactions': False}, error),
         'only the exact proven native read contention is recoverable')
    clock = read('edge-0001/clock-before.json')
    nonce = read('edge-0001/nonce-before.json')
    need(clock == before['clock'] and references['edge-0001/clock-before.json']['sha256'] == before['clockSha256']
         and type(nonce) is dict and nonce, 'original clock/nonce evidence differs')
    miner_intent = read('miner-intent.json')
    miner_start = read('miner-started.json')
    miner_result = read('miner-result.json')
    need(miner_intent['command'] == miner_start['command'] == [command[0], '-Bu', str(V / 'metal_devnet.py')]
         and miner_intent['staticInputs'] == original_review['staticInputs']
         and miner_intent['nativePermitRule'] == original_review['nativePermitRule']
         and type(miner_start['pid']) is int and miner_start['pid'] > 0
         and miner_start['pid'] == miner_result['pid'] and miner_result['cleanup'] == failed['cleanup']
         and failed['cleanup'] == [{'parkedPermit': None}, {'minerExit': -15}],
         'original owned miner cleanup/provenance differs')
    checked(miner_result['log'])
    return {'directory': str(directory), 'references': references, 'planRef': plan_ref, 'plan': p,
            'reviewRef': intent['review'], 'review': original_review, 'before': before,
            'permit': pacer['permit'], 'pacer': pacer, 'nonce': nonce,
            'issued': expected, 'included': {txid: 0 for txid in expected},
            'authorizations': before['edgeAuthorizations']}

def validate_backing(backing, expected, child, virtual_daa, b):
    need(backing['available'] is True and backing['sink'] == child
         and backing['virtualDaa'] == virtual_daa, 'executed child backing source differs')
    points = backing['outpoints']
    reads = {row['outpoint']: row for row in points}
    need(len(reads) == len(points) and set(reads) == set(b.points_for(expected)),
         'executed child backing point set differs')
    for txid, tx in expected.items():
        for item in tx['inputs']:
            need(reads[b.token(item['previousOutpoint'])]['present'] is False,
                 'executed child original input remains unspent')
        for index, output in enumerate(tx['outputs']):
            row = reads[txid + ':' + str(index)]
            need(row['present'] is True and row['isCoinbase'] is False
                 and row['amount'] == output['value']
                 and f"{row['scriptVersion']:04x}" + row['scriptHex'] == output['scriptPublicKey'],
                 'executed child output differs')

def validate_child_rows(rows, p, before, b, w):
    need(type(rows) is list and len(rows) == 4 and [v['node'] for v in rows] == [1, 2, 3, 4],
         'ordered four native child records required')
    child = rows[0]['before']['sink']
    expected = before['selectedTransactions']
    histories = []
    for row in rows:
        need(row['before'] == row['after'] and row['before']['sink'] == child,
             'native history source drift or four-peer disagreement')
        history = row['history']
        need(history['removedChainBlockHashes'] == [] and history['addedChainBlockHashes'] == [child]
             and len(row['blocks']) == 1, 'recovery requires exactly one direct selected child')
        block = row['blocks'][0]
        header, verbose = block['header'], block['verboseData']
        need(header['hash'] == child and verbose['isChainBlock'] is True and verbose['isHeaderOnly'] is False
             and verbose['selectedParentHash'] == p['parent']['block']
             and header['blueScore'] == p['parent']['blue'] + 1
             and header['daaScore'] == before['templateClocks'][0]['daa']
             and header['blueScore'] < p['beforeBlue'] and header['daaScore'] < p['beforeDaa']
             and sum(tx['subnetworkId'] == b.COINBASE for tx in block['transactions']) == 1
             and b.txmap(block['transactions']) == expected, 'native child header/body differs from original intent')
        order = []
        for tx in block['transactions']:
            if tx['subnetworkId'] == b.COINBASE:
                continue
            txid = tx['verboseData']['transactionId']
            need(w.transaction_id(tx) == txid, 'actual native child transaction ID differs from signed wire bytes')
            order.append(txid)
        need(order == before['selectedTransactionOrder'], 'actual child transaction order differs')
        for txid in expected:
            need(not any(txid in item['acceptedTransactionIds'] for item in history['acceptedTransactionIds']),
                 'target already has a different acceptance history; use another recovery type')
        histories.append(history)
    need(all(value == histories[0] for value in histories), 'four recovered native histories differ')
    return {'block': child, 'blue': p['parent']['blue'] + 1, 'daa': before['templateClocks'][0]['daa']}

def recorded_readback(item, retained, b, w):
    value = load(checked(item))
    p, before = retained['plan'], retained['before']
    need(value['schema'] == 'fee-round-held-partial-readonly-v1'
         and all(type(value[k]) is int and value[k] == 0 for k in ('writesToNode', 'clockWrites', 'signatures', 'submissions'))
         and {k: value['source'][k] for k in ('block', 'blue', 'daa')} == p['parent']
         and all(value['submitted'] in tx['publicEvidence'] for tx in p['transactions'])
         and len(value['nodes']) == 4, 'saved readback is not the exact read-only original fee round')
    checked(value['submitted'])
    rows = [load(checked(row['record'])) for row in value['nodes']]
    head = validate_child_rows(rows, p, before, b, w)
    for summary, row in zip(value['nodes'], rows, strict=True):
        need(summary['node'] == row['node'] and summary['sink'] == row['before']['sink']
             and summary['virtualDaa'] == row['before']['virtualDaaScore']
             and summary['removed'] == row['history']['removedChainBlockHashes']
             and summary['added'] == row['history']['addedChainBlockHashes']
             and summary['pendingIds'] == [] and row['pool']['mempoolEntries'] == [],
             'saved readback summary/raw binding differs')
        need(summary['backing'] == row['backing'], 'saved backing summary/raw binding differs')
        validate_backing(row['backing'], retained['issued'], head['block'], row['before']['virtualDaaScore'], b)
    return {'reference': item, 'head': head, 'rawReferences': [row['record'] for row in value['nodes']]}

def fresh_history(c, retained, first, b, w):
    rows = []
    p = retained['plan']
    child = first['checkpoint']['block']
    for seat in range(1, 5):
        with closing(c['audit'].WsRpc(port=38119 + seat, timeout=90)) as peer:
            before = c['audit'].request(peer, 'getBlockDagInfo')
            need(before['sink'] == child, 'fresh recovery source drift')
            history = c['audit'].request(peer, 'getVirtualChainFromBlock',
                {'startHash': p['parent']['block'], 'includeAcceptedTransactionIds': True})
            block = c['audit'].request(peer, 'getBlock', {'hash': child, 'includeTransactions': True})['block']
            after = c['audit'].request(peer, 'getBlockDagInfo')
            rows.append({'node': seat, 'before': before, 'after': after, 'history': history, 'blocks': [block]})
    validate_child_rows(rows, p, retained['before'], b, w)
    return rows

def reconcile(c, retained, recorded, first, m, b, w):
    before, p = retained['before'], retained['plan']
    need(retained['review']['candidate'] == c['candidate'], 'original candidate differs')
    need({k: first['checkpoint'][k] for k in ('block', 'blue', 'daa')} == recorded['head']
         and first['checkpoint']['parent'] == p['parent']['block']
         and first['processes'] == before['processes'] and first['origin'] == before['origin'],
         'actual child/process/clock origin differs')
    need(set(first['clock']) == set(before['clock']) == {'version', 'genesis', 'timestampMs'}
         and first['clock']['version'] == before['clock']['version']
         and first['clock']['genesis'] == before['clock']['genesis']
         and type(first['clock']['timestampMs']) is int
         and first['clock']['timestampMs'] >= before['clock']['timestampMs'], 'clock moved backwards or changed identity')
    c['runtimeOwner'].preserve(before['protected'], first['protected'])
    need(first['permitAbsent'] is True and all(row['pool'] == {} for row in first['nodes']),
         'recovery source must be held with empty mempools')
    b.body_matches(first, retained['issued'])
    for row in first['nodes']:
        validate_backing(row['backing'], retained['issued'], first['checkpoint']['block'], row['virtualDaa'], b)
        for txid, tx in retained['issued'].items():
            reads = {value['outpoint']: value for value in row['backing']['outpoints']}
            for index in range(len(tx['outputs'])):
                b.public_coin(reads[txid + ':' + str(index)], row['publicUtxos'])
    history = fresh_history(c, retained, first, b, w)
    return {'schema': RECOVERY_SCHEMA, 'status': 'OBSERVED_EXECUTED_CHILD_NOT_YET_ACCEPTED',
            'receiptProducer': ref(Path(__file__).resolve()),
            'originalExecutor': {'path': str(ORIGINAL), 'sha256': ORIGINAL_SHA},
            'originalPlan': retained['planRef'], 'originalReview': retained['reviewRef'],
            'originalEvidence': retained['references'], 'recordedReadback': recorded,
            'originalPacerExit': retained['pacer']['returncode'], 'selectedChild': recorded['head'],
            'fourNodeHistory': history, 'historicalChildren': 1,
            'maximumRemainingChildren': p['children'] - 1,
            'minimumAdditionalProofChildren': max(2, p['minimumChildren'] - 1),
            'maximumNewRunWallSeconds': min(MAX_RECOVERY_WALL_SECONDS, p['maxWallSeconds']),
            'executionReplayed': False, 'originalEvidenceRewritten': False,
            'clockWrites': 0, 'signatures': 0, 'submissions': 0, 'acceptanceInferred': False}

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=('review', 'execute'))
    parser.add_argument('--failure', type=Path, required=True)
    parser.add_argument('--failure-sha256', required=True)
    parser.add_argument('--readback', type=Path, required=True)
    parser.add_argument('--readback-sha256', required=True)
    parser.add_argument('--review', type=Path)
    parser.add_argument('--review-sha256')
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    need(__debug__ and sys.platform == 'darwin' and sys.version_info >= (3, 11), 'authorized Mac Python3.11+ required')
    m, b, w, k, retry = boot()
    retained = failed_run({'path': str(args.failure), 'sha256': args.failure_sha256}, m, b, w, retry)
    recorded = recorded_readback({'path': str(args.readback), 'sha256': args.readback_sha256}, retained, b, w)
    p = retained['plan']
    c = b.context(m.normal_plan(p, b), b.module())
    p = m.scope_context(c, p, b, w, k)
    issued = copy.deepcopy(retained['issued'])
    included = dict(retained['included'])
    authorized = copy.deepcopy(retained['authorizations'])
    primary = {v['txid']: v for v in p['transactions']}
    miner = None
    with ExitStack() as stack:
        for path in (b.REPO / 'target/.palw-native-validation.lock', b.LIVE / 'r13-operations/fleet.lock'):
            stream = stack.enter_context(path.open('r'))
            fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        c['driver'].disk_guard(b.FLOOR)
        c['driver'].scan_operators(c['recovery'])
        static = c['m'].static_inputs()
        rule = b.native_permit_rule(c)
        need(static == retained['review']['staticInputs'] and rule == retained['review']['nativePermitRule'],
             'original native helper/permit rule changed')
        controller = retry.controller(c['runtimeOwner'].paced_controller(c))
        first = m.observe(c, p, b, w, issued)
        recovery = reconcile(c, retained, recorded, first, m, b, w)
        first['edgeAuthorizations'] = m.authorize(c, p, b, w, k, first, primary, authorized, included)
        b.bound(p, first['checkpoint'], first['templateClocks'])
        if args.mode == 'review':
            b.newdir(args.out)
            item = save(args.out / 'review.json', {'schema': REVIEW_SCHEMA,
                'helper': ref(Path(__file__).resolve()), 'plan': retained['planRef'],
                'failure': retained['references']['failure'], 'readback': recorded['reference'],
                'candidate': c['candidate'], 'runtimeContext': p['runtimeContext'], 'workerScope': p['workerScope'],
                'before': save(args.out / 'before.json', first),
                'recovery': save(args.out / 'recovery.json', recovery), 'staticInputs': static,
                'nativePermitRule': rule, 'clockController': controller, 'runtimeOperations': 0})
            print(json.dumps({'review': item, 'runtimeOperations': 0}), flush=True)
            return
        need(args.review and args.review_sha256, 'exact new recovery review required')
        review_ref = {'path': str(args.review), 'sha256': args.review_sha256}
        reviewed = load(checked(review_ref))
        need(reviewed['schema'] == REVIEW_SCHEMA and reviewed['helper'] == ref(Path(__file__).resolve())
             and reviewed['plan'] == retained['planRef'] and reviewed['failure'] == retained['references']['failure']
             and reviewed['readback'] == recorded['reference'] and reviewed['candidate'] == c['candidate']
             and reviewed['runtimeContext'] == p['runtimeContext'] and reviewed['workerScope'] == p['workerScope']
             and reviewed['staticInputs'] == static and reviewed['nativePermitRule'] == rule
             and reviewed['clockController'] == controller and load(checked(reviewed['recovery'])) == recovery,
             'recovery review binding differs')
        old = load(checked(reviewed['before']))
        need(all(old[key] == first[key] for key in ('checkpoint', 'clock', 'processes', 'origin')),
             'recovery source changed after review')
        c['runtimeOwner'].preserve(old['protected'], first['protected'])
        no_completed_receipt(Path(retained['directory']))
        b.newdir(args.out)
        resume_ref = save(args.out / 'resume-before.json', first)
        recovery_ref = save(args.out / 'recovery.json', recovery)
        save(args.out / 'nonce-resume.json', c['common'].inventory(V / 'nonce'))
        recovered_edge = save(args.out / 'recovered-edge.json', {'status': 'PASS',
            'before': retained['references']['edge-0001/before.json'], 'after': resume_ref,
            'permit': retained['permit'], 'actualTransactionIds': retained['before']['selectedTransactionOrder'],
            'pacerLog': retained['references']['edge-0001/pacer.log'], 'helperClockWrites': 0,
            'headerOrDaaOverrides': 0, 'nativeOrdinaryPermitOnly': True,
            'receiptProducer': ref(Path(__file__).resolve()), 'observationRecovery': recovery_ref,
            'originalPacerExit': 1, 'executionReplayed': False})
        edges = [recovered_edge]
        save(args.out / 'intent.json', {'plan': retained['planRef'], 'review': review_ref,
            'recovery': recovery_ref, 'historicalChildren': 1, 'maximumTotalChildren': p['children'],
            'maximumNewChildren': p['children'] - 1, 'minimumNewChildren': max(2, p['minimumChildren'] - 1),
            'newRunMaxWallSeconds': min(MAX_RECOVERY_WALL_SECONDS, p['maxWallSeconds']),
            'signatures': 0, 'submissions': 0})
        after = first
        reason, failure, phase = 'maximum_children_held', None, 'prepared'
        started = time.monotonic()
        try:
            c['common'].install_interrupt_cleanup()
            env = c['runtimeOwner'].runtime_env(c)
            command = [sys.executable, '-Bu', str(V / 'metal_devnet.py')]
            save(args.out / 'miner-intent.json', {'command': command, 'environment': env,
                'cwd': str(b.REPO), 'staticInputs': static, 'nativePermitRule': rule})
            with (args.out / 'miner.log').open('xb') as log:
                miner = subprocess.Popen(command, cwd=b.REPO, env=env, stdin=subprocess.DEVNULL,
                    stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
            save(args.out / 'miner-started.json', {'pid': miner.pid, 'command': command})
            for index in range(2, p['children'] + 1):
                phase = 'reviewing-new-edge-' + str(index)
                need(miner.poll() is None, 'owned recovery tail miner exited')
                if time.monotonic() - started >= min(MAX_RECOVERY_WALL_SECONDS, p['maxWallSeconds']):
                    reason = 'wall_budget_held'
                    break
                before = first if index == 2 else m.observe(c, p, b, w, issued)
                for item in [p['workerScope'], *c['workerScope']['dependencies']]:
                    checked(item)
                for group in c['workerScope']['fees']:
                    checked(group['plan'])
                c['runtimeOwner'].preserve(after['protected'], before['protected'])
                b.bound(p, before['checkpoint'], before['templateClocks'])
                before['edgeAuthorizations'] = m.authorize(c, p, b, w, k, before, primary, authorized, included)
                issued.update(before['selectedTransactions'])
                c['driver'].disk_guard(b.FLOOR)
                phase = 'pacing-new-edge-' + str(index)
                edge, after = m.advance_edge(c, p, b, w, before, index, args.out, env, issued)
                edges.append(edge)
                for txid in before['selectedTransactions']:
                    included[txid] = len(edges) - 1
                save(args.out / ('inclusion-%04d.json' % index), {'edge': edge, 'included': included})
                print(json.dumps({'newEdge': index - 1, 'totalChildren': len(edges), 'receipt': edge,
                                  'checkpoint': after['checkpoint']}), flush=True)
                if (len(edges) >= p['minimumChildren'] and set(primary) <= set(included)
                        and all(i + 2 < len(edges) for i in included.values()) and after['nodes'][0]['pool'] == {}):
                    reason = 'proof_tail_reached'
                    break
        except BaseException as error:
            failure = {'phase': phase, 'errorType': type(error).__name__, 'error': str(error)}
            reason = 'held_for_native_review'
        finally:
            cleanup = []
            try:
                cleanup.append({'parkedPermit': c['m'].park_permit(args.out, 'final')})
            except BaseException as error:
                cleanup.append({'permitCleanupError': str(error)})
            try:
                cleanup.append({'minerExit': c['m'].stop_owned(miner, 'owned recovery tail miner')})
            except BaseException as error:
                cleanup.append({'minerStopError': str(error)})
            save(args.out / 'miner-result.json', {'pid': None if miner is None else miner.pid, 'cleanup': cleanup})
        try:
            c['driver'].scan_operators(c['recovery'])
            c['m'].absent(V / 'heartbeat-permit.json')
            c['m'].absent(V / 'floor-parent')
            final = m.observe(c, p, b, w, issued, templates=False)
            c['runtimeOwner'].preserve(after['protected'], final['protected'])
            proof, complete = m.acceptance_proof(c, p, b, retained['before'], final,
                edges, issued, included, authorized, args.out)
            good = (failure is None and reason == 'proof_tail_reached'
                and p['minimumChildren'] <= len(edges) <= p['children']
                and set(primary) <= set(complete) and all(complete.values()) and final['nodes'][0]['pool'] == {})
            closing_view = m.observe(c, p, b, w, issued, templates=False, queries=p['queriesAfter'] if good else ())
            need(all(closing_view[key] == final[key] for key in ('checkpoint', 'clock', 'processes')),
                 'source/process/clock drift during recovery proof')
            c['runtimeOwner'].preserve(final['protected'], closing_view['protected'])
            final = closing_view
            if final['nodes'][0]['pool']:
                good, reason = False, 'new_native_pending_after_proof'
            need(final['checkpoint'] == after['checkpoint'], 'unrecorded child after recovery hold')
            additions = c['runtimeOwner'].preserve(retained['before']['protected'], final['protected'])
            item = save(args.out / 'operation.json', {'schema': OP_SCHEMA, 'status': 'PASS' if good else 'HELD_INCOMPLETE',
                'helper': ref(Path(__file__).resolve()), 'review': review_ref, 'plan': retained['planRef'],
                'workerScope': p['workerScope'], 'candidate': c['candidate'], 'runtimeContext': p['runtimeContext'],
                'before': retained['references']['before.json'], 'resumeBefore': resume_ref,
                'after': save(args.out / 'after.json', final), 'recovery': recovery_ref,
                'selectedChildren': len(edges), 'historicalChildren': 1, 'newSelectedChildren': len(edges) - 1,
                'minimumChildren': p['minimumChildren'], 'maximumChildren': p['children'], 'edges': edges,
                'includedTransactions': included, 'transactionProof': proof,
                'completedRequestedTarget': good, 'proofTailComplete': good,
                'stopReason': reason, 'failure': failure, 'pendingNeedsSeparateReview': sorted(final['nodes'][0]['pool']),
                'newJournalRecords': additions, 'permitAbsent': True, 'floorParentAbsent': True,
                'nativePermitRule': rule, 'clockController': controller,
                'helperClockWrites': 0, 'headerOrDaaOverrides': 0, 'helperSignatures': 0,
                'helperTransactionSubmissions': 0, 'profileChanges': 0, 'automaticRetry': False,
                'automaticRollback': False, 'resignOnIncomplete': False, 'executionReplayed': False,
                'actualSettlement': 'NOT_INFERRED'})
            print(json.dumps({'operation': item, 'status': 'PASS' if good else 'HELD_INCOMPLETE',
                'checkpoint': final['checkpoint'], 'completedRequestedTarget': good, 'proofTailComplete': good}), flush=True)
        except BaseException as error:
            save(args.out / 'held-incomplete.json', {'status': 'HELD_INCOMPLETE', 'recovery': recovery_ref,
                'failure': failure, 'proofErrorType': type(error).__name__, 'proofError': str(error),
                'completedEdges': edges, 'includedTransactions': included, 'cleanup': cleanup,
                'automaticRetry': False, 'resignOnIncomplete': False, 'helperSignatures': 0, 'helperSubmissions': 0})
            raise

if __name__ == '__main__':
    main()

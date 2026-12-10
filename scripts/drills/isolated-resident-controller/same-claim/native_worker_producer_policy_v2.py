#!/opt/homebrew/bin/python3
"""Read-only native producer proposal witnesses and actual selected-body proof.

This policy does not build/clear a template, sign, submit or advance a clock.
Every potentially included native worker needs real Node1 proposal membership
at the same parent/actual next clock and its separate semantic authority.
Other recognized GC2 carriers can only be excluded by a pinned native rule and
an actual required lifecycle/GC2 anchor. Exclusion never grants payload admission.
"""
from __future__ import annotations
import copy
import hashlib
import importlib.util
import json
import re
import time
from contextlib import closing
from pathlib import Path
from types import SimpleNamespace

EV = Path('/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210')
V = EV.parent / 'mac-devnet-short-court-rolling-three/variable-clock'
STACK = EV / 'native_stack_runtime_v2.py'
STACK_SHA = '0fe7478d47aaad9909fe9f6aa3caa09ddcfece75203cb1bd57748d32e7832a5c'
KEY06 = EV / 'native_key06_primary_authority_v2.py'
KEY06_SHA = 'e95a9c3ad59e84dafa1769cbff444c1d66eaa662b770cedea2da8187783502fd'
MINER_SOURCE_SHA = 'a9bdc69add7d91dfc1413f7ece0b09ff2d1e4e2b82b649e29466c2eb19ecfd1a'
MINER_ENV = 'KASPAD_PALW_HEARTBEAT_MINER_ADDRESS'
PROFILE = EV.parent / 't12-candidate-88501446/rdc-p2-intake-blue3710/isolated-p2-blue3710.borsh'
PROFILE_SHA = '3b3ded5ee085809bd2a4c78d6748ee70f84440de6526458e154ec3c9b820edf5'
COINBASE = '01' + '00' * 19
MAX_PROPOSALS = 8
MAX_SECONDS = 10.0
PROPOSAL_INTERVAL = 1.05
EXCLUSION_SOURCES = {
    'consensus/core/src/palw_gc2/profile.rs':
        'fd450ce1d5eef8e75a27ccf8a44766cb4d856900d9f65d235cd8f8f8c6d2142d',
    'rpc/service/src/service.rs':
        'cbb20f0846f018cd757b85d3a88424da45061b8f0037d1238a601e45b05448c1',
    'consensus/core/src/palw_state_v2/gc2_dealer_publication/owner.rs':
        '07d4a1b24a2c7ab6e728c1be33a75c0afed2b5bf2a15096c6243e6e12c3ff1ca',
    'consensus/core/src/palw_state_v2/gc2_dealer_lifecycle/selected_slots/physical.rs':
        '92cec9eb14bf1d473fde953de93f59337b80b14629a5398143e930f2e28ca7dd',
    'consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs':
        '7a7374888194240a834bdf9538a96beae6cc44d41f4de43b080acec041529328',
    'consensus/src/pipeline/virtual_processor/processor/template.rs':
        'efc29cbb17275fbfa06c19b0b1f4c40398072f46112ba68d530ea35c0c3d7384',
}
POLICY = {
    'schema': 'native-worker-producer-proposal-policy-v1',
    'producerNode': 1,
    'allFourSameParentClockPoolAndNativeIdentityRequired': True,
    'allFourProposalEqualityRequired': False,
    'everyPotentiallyIncludedNativeWorkerRequiresActualProducerMembership': True,
    'eachPendingPaidPrimaryGroupRequiresOneCompleteProducerWitness': True,
    'otherGc2RequiresCurrentSourceAndPinnedAnchorExclusion': True,
    'conditionalStatusAloneIsPayloadAdmission': False,
    'maximumProducerObservations': MAX_PROPOSALS,
    'maximumReadStartSeconds': MAX_SECONDS,
    'additionalObservationIntervalSeconds': PROPOSAL_INTERVAL,
    'cacheClears': 0,
    'maximumActualGc2ServiceMarkersPerBlock': 1,
    'actualSelectionMustBeAuthorizedSubsetWithPermitAnchor': True,
    'nativeInvocationReplayed': False,
    'nativeAcceptanceAndPaidEffectsStillRequired': True,
}


def need(ok, why):
    if not ok:
        raise RuntimeError(why)


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(',', ':')).encode()).hexdigest()


def checked(value):
    need(type(value) is dict and set(value) == {'path', 'sha256'}, 'exact producer-policy source reference required')
    path = Path(value['path'])
    need(path.is_absolute() and path.is_file() and not path.is_symlink()
         and path.resolve(strict=True) == path and sha(path) == value['sha256'], 'producer-policy source changed')
    return path


def module(path, expected):
    checked({'path': str(path), 'sha256': expected})
    spec = importlib.util.spec_from_file_location('native_producer_public_environment', path)
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


def producer_binding(c, observed):
    """Verify the exact native miner and absence of its optional address override."""
    rule = c['nativePermitRule']
    need(rule['source']['sha256'] == MINER_SOURCE_SHA
         and rule['source']['path'] == 'kaspad/src/palw_heartbeat_miner.rs'
         and rule['source']['commit'] == c['candidateValue']['commit']
         and rule['ordinaryHistoricalPermitAllowsLocalPaidPacket'] is False
         and rule['transactionHistoricalPermitAllowsLocalPaidPacket'] is False
         and rule['helperUsesRequireLocalPaidPacket'] is False,
         'native producer source/ordinary permit contract differs')
    manifest_ref = c['candidateValue']['manifest']
    manifest = json.loads(checked(manifest_ref).read_bytes())
    need(all(manifest.get(path) == expected for path, expected in EXCLUSION_SOURCES.items()),
         'native GC2 exclusion source differs from authenticated candidate')
    topology = json.loads(checked(c['topology']).read_bytes())
    rows = observed['processes']['nodes']
    need(len(topology['node']) == len(rows) == 4 and [r['node'] for r in rows] == [1, 2, 3, 4],
         'four authenticated native producer/process rows required')
    reader = module(STACK, STACK_SHA)
    driver = c['driver']
    view = SimpleNamespace(PROTOCOL_ENV=set(driver.PROTOCOL_ENV) | {MINER_ENV},
                           BASE_ENV=set(driver.BASE_ENV), PROTOCOL_PREFIXES=driver.PROTOCOL_PREFIXES,
                           FLEET=driver.FLEET)
    pay = None
    identities = []
    profile_raw = checked({'path': str(PROFILE), 'sha256': PROFILE_SHA}).read_bytes()
    need(len(profile_raw) == 980 and profile_raw[:10] == b'MSKGC202\x02\x00',
         'fixed native isolated manifest is not the original version2 profile')
    profiles = [row['profile'] for row in observed['nodes']]
    need(len(profiles) == 4 and all(profile == profiles[0] for profile in profiles)
         and set(profiles[0]) == {'activationDaa', 'bootstrap', 'genesis', 'maturityFromDaa', 'maturityRulesId', 'profileId', 'version'}
         and type(profiles[0]['version']) is int and profiles[0]['version'] == 1
         and type(profiles[0]['activationDaa']) is int
         and 0 <= profiles[0]['activationDaa'] <= observed['checkpoint']['daa']
         and profiles[0]['genesis'] == observed['checkpoint']['genesis'],
         'native loaded profile identity/activation differs; RPC view version is not manifest version')
    for node, row in enumerate(rows, 1):
        actual = [arg for arg in row['argv'] if arg.startswith('--palw-heartbeat-miner-address')]
        declared = [arg for arg in topology['node'][node - 1]['argv']
                    if arg.startswith('--palw-heartbeat-miner-address')]
        need(actual == declared and (len(actual) == 1 if node == 1 else not actual),
             'only authenticated Node1 may be the native heartbeat producer')
        if node == 1:
            need(actual[0].startswith('--palw-heartbeat-miner-address=misakadev:'),
                 'exact native producer payout argument required')
            pay = actual[0].split('=', 1)[1]
        declared_profile = [index for index, arg in enumerate(row['argv']) if arg == '--gc2-isolated-profile']
        need(len(declared_profile) == 1 and row['argv'][declared_profile[0] + 1:declared_profile[0] + 3]
             == [str(PROFILE), PROFILE_SHA]
             and not any(arg.startswith('--gc2-isolated-profile=') for arg in row['argv']),
             'all four authenticated nodes must retain the exact original native P2 profile')
        environment = reader.process_environment(row['pid'], view)
        need(MINER_ENV not in environment, 'unreviewed native heartbeat address environment override')
        need(environment == row['environment'], 'native producer public environment changed')
        identities.append({key: row[key] for key in ('node', 'port', 'pid', 'ppid', 'pgid', 'started', 'binarySha256')})
    need(c['runtimeOwner'].process_set(c) == observed['processes'], 'native producer process identity changed')
    return {'schema': 'native-worker-heartbeat-producer-binding-v1', 'node': 1, 'payAddress': pay,
            'topology': c['topology'], 'nativeSource': rule['source'], 'processes': identities,
            'environmentReader': {'path': str(STACK), 'sha256': STACK_SHA},
            'namedEnvironmentOverrideAbsent': MINER_ENV, 'environmentValuesAddedToReceipt': False,
            'nativeExclusionSources': {'candidateManifest': manifest_ref, 'files': EXCLUSION_SOURCES},
            'isolatedProfile': {'file': {'path': str(PROFILE), 'sha256': PROFILE_SHA}, 'manifestVersion': 2,
                                'nativeView': profiles[0], 'viewVersionIsNotManifestVersion': True}}


def proposal(template, head, clock, pool, wire):
    header = template['block']['header']
    need(template['isSynced'] is True and header['parentsByLevel'][0] == [head['block']]
         and type(header['blueScore']) is int and type(header['daaScore']) is int
         and header['blueScore'] == clock['blue'] == head['blue'] + 1
         and header['daaScore'] == clock['daa'] >= head['daa'], 'native producer proposal parent/clock differs')
    values = template['block']['transactions']
    need(values and values[0]['subnetworkId'] == COINBASE
         and sum(v['subnetworkId'] == COINBASE for v in values) == 1,
         'native producer proposal needs exactly one first coinbase')
    body = {}
    order = []
    for raw in values[1:]:
        value = copy.deepcopy(raw)
        value.setdefault('id', (value.get('verboseData') or {}).get('transactionId', '00' * 64))
        value['id'] = wire.transaction_id(value)
        tx = wire.core(value)
        txid = tx['id']
        need(txid in pool and txid not in body
             and wire.encode(tx) == wire.encode(dict(pool[txid], id=txid)),
             'native producer proposal has unknown, repeated or changed transaction')
        body[txid] = {name: tx[name] for name in wire.CORE_KEYS - {'id'}}
        order.append(txid)
    return {'body': body, 'order': order}


def actual_clock(observed):
    clocks = observed['templateClocks']
    need(len(clocks) == 4 and all(v == clocks[0] for v in clocks)
         and set(clocks[0]) == {'blue', 'daa'}
         and all(type(clocks[0][k]) is int for k in ('blue', 'daa')),
         'four actual native candidate clocks differ')
    clock = clocks[0]
    head = observed['checkpoint']
    need(clock['blue'] == head['blue'] + 1 and clock['daa'] >= head['daa'],
         'actual native candidate is not the direct parent child')
    return clock


def held(c, observed, native, wire, pool_reader):
    need(sha(V / 'clock.json') == observed['clockSha256'], 'clock changed during native proposal coverage')
    checked(observed['origin'])
    need(pool_reader(c, wire) == native, 'four-node state or pool changed during native proposal coverage')


def pending_paid_groups(groups, primary, pool):
    need(type(groups) is list and len(groups) <= 8, 'finite exact paid group witness descriptors required')
    result = []
    known = set()
    for group in groups:
        need(type(group) is dict and set(group) == {'stage', 'kind', 'ids'}
             and type(group['kind']) is str and group['kind']
             and type(group['ids']) is list and 1 <= len(group['ids']) <= 64
             and len(set(group['ids'])) == len(group['ids']), 'malformed paid group witness descriptor')
        checked(group['stage'])
        ids = set(group['ids'])
        need(ids <= primary and not ids & known, 'paid group witness changes or repeats primary authority')
        known |= ids
        present = ids & set(pool)
        need(not present or present == ids, 'paid group is only partly present before producer coverage')
        if present:
            result.append(group)
    return result


def selection(pool, primary, gc2_ids, required_lifecycle, records, wire, paid_groups=(), required_primary=None):
    """Select a genuine anchor and a typed exclusion, never a synthetic proposal."""
    need(type(primary) is set and type(gc2_ids) is set and primary <= set(pool)
         and gc2_ids <= set(pool) and not primary & gc2_ids
         and all(pool[txid]['subnetworkId'] == wire.LIFECYCLE for txid in gc2_ids),
         'native GC2 cannot be relabeled as primary or a non-lifecycle carrier')
    witnesses = {}
    for index, row in enumerate(records):
        for txid in row['transactions']:
            witnesses.setdefault(txid, index)
    paid_witnesses = []
    for group in paid_groups:
        ids = set(group['ids'])
        matches = [index for index, row in enumerate(records) if ids <= set(row['transactions'])]
        if not matches:
            return None
        paid_witnesses.append(dict(group, proposalIndex=matches[0]))
    future = set(pool) - primary - gc2_ids
    need(required_primary is None or required_primary in primary, 'mandatory paid anchor is not an exact primary')
    need(required_primary is None or required_lifecycle is None, 'simultaneous paid close and ROLE anchors need a separate native review')
    if required_primary is not None:
        if required_primary not in witnesses:
            return None
        anchor = required_primary
        need(not gc2_ids or pool[anchor]['subnetworkId'] == wire.LIFECYCLE,
             'mandatory non-lifecycle paid anchor has no proved native GC2 exclusion')
        mode = 'required-lifecycle-excludes-gc2' if gc2_ids else 'no-gc2-exclusion'
    elif required_lifecycle is not None:
        need(required_lifecycle in future and pool[required_lifecycle]['subnetworkId'] == wire.LIFECYCLE,
             'mandatory native ROLE anchor is not a known non-GC2 worker')
        if required_lifecycle not in witnesses:
            return None
        anchor = required_lifecycle
        mode = 'required-lifecycle-excludes-gc2' if gc2_ids else 'no-gc2-exclusion'
    elif gc2_ids:
        lifecycle = sorted(txid for txid in witnesses if txid not in gc2_ids
                           and pool[txid]['subnetworkId'] == wire.LIFECYCLE)
        if lifecycle:
            anchor = lifecycle[0]
            mode = 'required-lifecycle-excludes-gc2'
        else:
            candidates = sorted(set(witnesses) & gc2_ids)
            if not candidates:
                return None
            anchor = candidates[0]
            mode = 'required-gc2-excludes-other-gc2'
    else:
        proposed = records[-1]['transactions']
        anchor = sorted(proposed)[0] if proposed else None
        mode = 'no-gc2-exclusion'
    included_gc2 = {anchor} if anchor in gc2_ids else set()
    required_workers = future | included_gc2
    if not required_workers <= set(witnesses):
        return None
    index = witnesses[anchor] if anchor is not None else len(records) - 1
    allowed = set(pool) - (gc2_ids - included_gc2)
    # The anchor's genuine proposal itself cannot contain an excluded carrier.
    # Missing membership never authorizes an unreviewed actual payload.
    need(set(records[index]['transactions']) <= allowed, 'native anchor proposal contradicts its pinned GC2 exclusion')
    return {'mode': mode, 'requiredTransactionId': anchor, 'proposalIndex': index,
            'requiredWorkerIds': sorted(required_workers), 'excludedGc2Ids': sorted(gc2_ids - included_gc2),
            'allowedPoolIds': sorted(allowed), 'paidGroupWitnesses': paid_witnesses,
            'payloadAdmissionGrantedToExcluded': False}


def collect(c, observed, primary, native, wire, pool_reader, *, gc2_ids=None, required_lifecycle=None, paid_groups=None, required_primary=None, record=None,
            monotonic=time.monotonic, sleep=time.sleep):
    """Retain a bounded union of genuine Node1 proposals; never clear its cache."""
    clock = actual_clock(observed)
    head = observed['checkpoint']
    pool = observed['nodes'][0]['pool']
    need(type(primary) is set and set(pool) == set(observed['poolFees']),
         'exact retained primary/pending pool fee set required for producer coverage')
    pending_primary = primary & set(pool)
    paid_groups = pending_paid_groups([] if paid_groups is None else paid_groups, primary, pool)
    gc2_ids = set() if gc2_ids is None else gc2_ids
    need(type(gc2_ids) is set and gc2_ids <= set(pool) and not gc2_ids & primary,
         'GC2 pending classification overlaps primary or unknown inputs')
    producer = observed['nativeProducer']
    need(producer == producer_binding(c, observed), 'native producer changed before proposal coverage')
    records = []
    started = monotonic()

    def retain(template):
        parsed = proposal(template, head, clock, pool, wire)
        row = {'node': 1, 'index': len(records), 'template': template, 'templateSha256': digest(template),
               'transactions': parsed['body'], 'transactionOrder': parsed['order'],
               'producer': producer, 'checkpoint': head, 'candidateClock': clock,
               'fourPeerPoolSha256': digest(native), 'pendingTransactionIds': sorted(pool)}
        if record is not None:
            row['evidenceReference'] = record(copy.deepcopy(row))
        records.append(row)

    held(c, observed, native, wire, pool_reader)
    retain(observed['nodes'][0]['template'])
    selected = selection(pool, pending_primary, gc2_ids, required_lifecycle, records, wire, paid_groups, required_primary)
    while selected is None and len(records) < MAX_PROPOSALS:
        need(monotonic() - started + PROPOSAL_INTERVAL < MAX_SECONDS,
             'native proposal coverage read-start deadline exhausted; no edge authorized')
        sleep(PROPOSAL_INTERVAL)
        need(monotonic() - started < MAX_SECONDS,
             'native proposal coverage read-start deadline exhausted; no edge authorized')
        held(c, observed, native, wire, pool_reader)
        with closing(c['audit'].WsRpc(port=38120, timeout=90)) as peer:
            dag = c['audit'].request(peer, 'getBlockDagInfo')
            need(dag['sink'] == head['block'] and dag['virtualDaaScore'] == clock['daa'],
                 'native proposal coverage source moved')
            template = c['audit'].request(peer, 'getBlockTemplate', {'payAddress': producer['payAddress'], 'extraData': []})
            need(c['audit'].request(peer, 'getBlockDagInfo') == dag, 'native proposal coverage source drift')
        retain(template)
        selected = selection(pool, pending_primary, gc2_ids, required_lifecycle, records, wire, paid_groups, required_primary)
    held(c, observed, native, wire, pool_reader)
    need(producer_binding(c, observed) == producer, 'native producer changed during proposal coverage')
    need(selected is not None, 'some potentially included native worker has no actual producer witness; no edge authorized')
    return {'schema': 'native-worker-producer-admission-witnesses-v1', 'policy': POLICY,
            'producer': producer, 'checkpoint': head, 'candidateClock': clock,
            'primaryOrdinaryIds': sorted(pending_primary), 'knownGc2Ids': sorted(gc2_ids),
            'requiredPaidGroups': paid_groups,
            'requiredLifecycleAnchor': required_lifecycle, 'requiredPrimaryAnchor': required_primary, 'selection': selected,
            'requiredWorkerIds': selected['requiredWorkerIds'], 'coveredWorkerIds': selected['requiredWorkerIds'], 'proposals': records,
            'allRequiredWorkersObserved': True, 'clockWrites': 0, 'cacheClears': 0,
            'independentPayloadPreview': False, 'nativeAcceptanceClaimed': False}


def validate_admission(observed, wire):
    """Verify all retained producer bytes, including an ordinary-only witness."""
    value = observed['nativeProducerAdmission']
    head = observed['checkpoint']
    clock = actual_clock(observed)
    pool = observed['nodes'][0]['pool']
    need(value['schema'] == 'native-worker-producer-admission-witnesses-v1' and value['policy'] == POLICY
         and value['producer'] == observed['nativeProducer'] and value['producer']['node'] == 1
         and value['checkpoint'] == head and value['candidateClock'] == clock
         and value['allRequiredWorkersObserved'] is True
         and value['clockWrites'] == value['cacheClears'] == 0
         and value['independentPayloadPreview'] is False and value['nativeAcceptanceClaimed'] is False,
         'native producer admission witness scope differs')
    gc2_ids = set(value['knownGc2Ids'])
    expected_primary = set(value['primaryOrdinaryIds'])
    need(len(value['primaryOrdinaryIds']) == len(set(value['primaryOrdinaryIds']))
         and len(value['knownGc2Ids']) == len(gc2_ids) and expected_primary <= set(pool)
         and gc2_ids <= set(pool) and not gc2_ids & expected_primary,
         'native witness has unknown or relabeled primary/GC2 members')
    proposals = value['proposals']
    need(1 <= len(proposals) <= MAX_PROPOSALS, 'native producer witness count is unbounded')
    for index, row in enumerate(proposals):
        need(row['node'] == 1 and type(row['index']) is int and row['index'] == index
             and row['templateSha256'] == digest(row['template'])
             and row['producer'] == value['producer'] and row['checkpoint'] == head
             and row['candidateClock'] == clock and row['pendingTransactionIds'] == sorted(pool),
             'native producer raw witness changed')
        native = {'sink': head['block'], 'virtualDaa': clock['daa'],
                  'pool': {txid: {'transaction': dict(tx, id=txid), 'fee': observed['poolFees'][txid]}
                           for txid, tx in pool.items()}}
        need(row['fourPeerPoolSha256'] == digest(native), 'native witness full pool/fee binding differs')
        if 'evidenceReference' in row:
            retained = json.loads(checked(row['evidenceReference']).read_bytes())
            need(retained == {k: v for k, v in row.items() if k != 'evidenceReference'},
                 'retained actual producer witness differs')
        parsed = proposal(row['template'], head, clock, pool, wire)
        need(row['transactions'] == parsed['body'] and row['transactionOrder'] == parsed['order'],
             'native producer witness body/order differs from actual bytes')
    paid_groups = pending_paid_groups(value['requiredPaidGroups'], expected_primary, pool)
    need(paid_groups == value['requiredPaidGroups'], 'retained paid witness group is not pending')
    selected = selection(pool, expected_primary, gc2_ids, value['requiredLifecycleAnchor'], proposals, wire,
                         paid_groups, value['requiredPrimaryAnchor'])
    need(selected is not None and value['selection'] == selected
         and value['requiredWorkerIds'] == value['coveredWorkerIds'] == selected['requiredWorkerIds'],
         'native admission witness or exact anchor exclusion differs')
    rules = value['producer']['nativeExclusionSources']
    manifest = json.loads(checked(rules['candidateManifest']).read_bytes())
    need(rules['files'] == EXCLUSION_SOURCES and all(manifest.get(k) == v for k, v in EXCLUSION_SOURCES.items()),
         'native exclusion rule source binding differs')
    return value, clock


def evidence(observed, tx, wire):
    """Verify real retained producer membership for one exact nonprimary packet."""
    value, clock = validate_admission(observed, wire)
    txid = wire.transaction_id(tx)
    body = wire.encode(tx)
    need(txid in value['requiredWorkerIds']
         and wire.encode(dict(observed['nodes'][0]['pool'][txid], id=txid)) == body,
         'native carrier is not the exact witnessed nonprimary pool member')
    matches = []
    for index, row in enumerate(value['proposals']):
        if txid in row['transactions']:
            need(wire.encode(dict(row['transactions'][txid], id=txid)) == body, 'native witnessed carrier changed')
            matches.append({'producerNode': 1, 'proposalIndex': index, 'txid': txid,
                            'templateSha256': row['templateSha256'], 'nativeBorshSha256': hashlib.sha256(body).hexdigest()})
    need(matches, 'native carrier has no actual producer membership')
    return {'kind': 'native-producer-membership-evidence-v1', 'policy': POLICY,
            'point': observed['checkpoint']['block'], 'candidateClock': clock, 'memberships': matches,
            'independentPayloadPreview': False, 'nativeAcceptanceClaimed': False}


def group_evidence(observed, group, wire):
    """A complete paid primary group in one genuine same-parent Node1 proposal."""
    value, clock = validate_admission(observed, wire)
    matches = [row for row in value['selection']['paidGroupWitnesses']
               if {k: row[k] for k in ('stage', 'kind', 'ids')} == group]
    need(len(matches) == 1, 'paid primary group lacks its exact complete native producer witness')
    witness = matches[0]
    proposal_row = value['proposals'][witness['proposalIndex']]
    need(set(group['ids']) <= set(proposal_row['transactions']), 'native paid witness is incomplete')
    return {'kind': 'native-complete-paid-group-producer-witness-v1', 'policy': POLICY,
            'point': observed['checkpoint']['block'], 'candidateClock': clock, 'group': group,
            'producerNode': 1, 'proposalIndex': witness['proposalIndex'],
            'templateSha256': proposal_row['templateSha256'],
            'nativeBorshSha256ByTransaction': {
                txid: hashlib.sha256(wire.encode(dict(proposal_row['transactions'][txid], id=txid))).hexdigest()
                for txid in group['ids']},
            'independentPayloadPreview': False, 'nativeAcceptanceClaimed': False}


def token(point):
    return point['transactionId'] + ':' + str(point['index'])


def current_gc2_profile(observed, contract):
    value = observed['nativeProducer']['isolatedProfile']
    profile = value['nativeView']
    need(value['file'] == {'path': str(PROFILE), 'sha256': PROFILE_SHA}
         and value['manifestVersion'] == 2 and value['viewVersionIsNotManifestVersion'] is True
         and profile == observed['nodes'][0]['profile']
         and all(row['profile'] == profile for row in observed['nodes'])
         and profile['genesis'] == contract['round']['genesis'] == observed['checkpoint']['genesis']
         and profile['profileId'] == contract['protocolProfile']
         and type(profile['activationDaa']) is int and profile['activationDaa'] <= actual_clock(observed)['daa']
         and contract['booking']['version'] == contract['plan']['version'] == 6,
         'GC2 conditional service is not in the actual loaded native version2 PLAN6 profile')
    raw = checked(value['file']).read_bytes()
    need(len(raw) == 980 and raw[:10] == b'MSKGC202\x02\x00', 'original native version2 profile changed')
    return value


def gc2_exclusion(observed, txid, wire):
    value, clock = validate_admission(observed, wire)
    chosen = value['selection']
    need(txid in chosen['excludedGc2Ids'] and txid in value['knownGc2Ids'],
         'carrier is not excluded by the exact native GC2 anchor rule')
    anchor = chosen['requiredTransactionId']
    need(anchor is not None and observed['nodes'][0]['pool'][anchor]['subnetworkId'] == wire.LIFECYCLE,
         'native GC2 exclusion lacks its actual lifecycle anchor')
    return {'kind': 'native-gc2-required-anchor-exclusion-v1', 'mode': chosen['mode'],
            'point': observed['checkpoint']['block'], 'candidateClock': clock, 'excludedTransactionId': txid,
            'requiredTransactionId': anchor, 'anchorTemplateSha256': value['proposals'][chosen['proposalIndex']]['templateSha256'],
            'nativeExclusionSources': value['producer']['nativeExclusionSources'],
            'requiresRecognizedCurrentConditionalService': True,
            'payloadAdmitted': False, 'mayAppearInActualBody': False}


def allowed_body(before, base, wire, included):
    pool = before['nodes'][0]['pool']
    proofs = before['edgeAuthorizations']
    admission, _ = validate_admission(before, wire)
    need(before['bodySelectionPolicy'] == POLICY, 'native producer body selection policy differs')
    need(set(pool) == set(before['poolFees']) == set(proofs), 'exact full-pool fee/authority proof required')
    need(not set(pool) & set(included), 'previously included native transaction returned to pool')
    groups = admission['requiredPaidGroups']
    reviews = before.get('paidGroupReviews', [])
    need(len(reviews) == len(groups), 'every pending paid primary group needs its complete semantic review')
    for group in groups:
        matching = [row for row in reviews
                    if row['stage'] == group['stage'] and row['kind'] == group['kind'] and row['ids'] == group['ids']]
        need(len(matching) == 1 and matching[0]['nativeReview']['nativeProducerAdmission'] == group_evidence(before, group, wire),
             'paid primary authority lacks its complete native producer review')
    reads = {row['outpoint']: row for row in before['nodes'][0]['backing']['outpoints']} if pool else {}
    allowed = {}
    for txid, native in pool.items():
        tx = dict(native, id=txid)
        wire.encode(tx)
        need(wire.transaction_id(tx) == txid, 'authorized native wire ID differs')
        authority = proofs[txid]
        fee = before['poolFees'][txid]
        need(type(fee) is int and fee >= 0, 'authorized native fee must be a nonnegative integer')
        total = 0
        for item in tx['inputs']:
            row = reads[token(item['previousOutpoint'])]
            need(row['present'], 'authorized native input absent at current parent')
            base.public_coin(row, before['nodes'][0]['publicUtxos'])
            total += row['amount']
        need(total - sum(row['value'] for row in tx['outputs']) == fee, 'authorized wire/native fee binding differs')
        if authority['kind'] in ('reviewed-ordinary', 'reviewed-paid-primary', 'reviewed-key06-primary'):
            need(authority['intent']['txid'] == txid and authority['intent']['feeSompi'] == fee, 'ordinary source authority differs')
            if authority['kind'] == 'reviewed-ordinary':
                need(tx['subnetworkId'] == '00' * 20 and tx['payload'] == '',
                     'opaque primary payload is not an ordinary transfer')
            elif authority['kind'] == 'reviewed-paid-primary':
                need(txid in authority['group']['ids']
                     and authority['group'] in groups
                     and authority['nativeProducerAdmission'] == group_evidence(before, authority['group'], wire),
                     'paid primary lacks its exact complete native witness')
            else:
                native = authority['nativeKey06Authority']
                need(tx['subnetworkId'] == wire.LIFECYCLE and wire.hexbytes(tx['payload'])[:8] == b'TB1KEY06'
                     and authority['intent']['kind'] == 'successor-key06'
                     and native['schema'] == 'same-claim-native-key06-primary-authority-v1'
                     and native['verifier'] == {'path': str(KEY06), 'sha256': KEY06_SHA}
                     and native['transactionId'] == txid and native['currentSource'] == before['checkpoint']
                     and native['candidateClock'] == actual_clock(before)
                     and native['selectedAcceptanceVerified'] is False
                     and native['localSignatureVerification'] is False
                     and native['signaturesCreated'] == native['transactionsSubmitted'] == native['clockWrites'] == 0,
                     'KEY06 primary lacks its exact current typed native preview authority')
        else:
            need(authority['kind'] in ('native-worker', 'native-gc2-worker') and authority['journal']['feeSompi'] == fee,
                 'worker lacks exact native family or fee authority')
            if txid in admission['selection']['excludedGc2Ids']:
                source = authority['currentNativeSourceEligibility']
                need(authority['kind'] == 'native-gc2-worker' and authority['currentTurnNativeEligibility'] is None
                     and authority['nativeInclusionAuthorizedThisEdge'] is False
                     and source['conditionalServiceRecognizedAtCandidate'] is True
                     and source['nativePayloadAdmission'] is False
                     and source['point'] == before['checkpoint']['block']
                     and source['candidateClock'] == actual_clock(before)
                     and source['packet'] == authority['packet'] and source['journal'] == authority['journal']
                     and source['nativeLoadedProfile'] == before['nativeProducer']['isolatedProfile']
                     and authority['nativeExclusion'] == gc2_exclusion(before, txid, wire),
                     'deferred GC2 lacks current original source/fee or pinned native exclusion')
                continue
            need(authority['currentTurnNativeEligibility'] is not None, 'worker lacks current native payload authority')
            witness = evidence(before, tx, wire)
            need(authority['currentTurnNativeEligibility']['nativeProducerAdmission'] == witness,
                 'worker eligibility did not verify exact producer admission evidence')
        allowed[txid] = {'transaction': native, 'feeSompi': fee, 'authorization': authority}
    proposed = before['selectedTransactions']
    chosen = admission['selection']
    original_proposal = admission['proposals'][chosen['proposalIndex']]
    need(sorted(allowed) == chosen['allowedPoolIds']
         and proposed == original_proposal['transactions'] and before['selectedTransactionOrder'] == original_proposal['transactionOrder']
         and all(proposed[txid] == allowed[txid]['transaction'] for txid in proposed)
         and set(proposed) <= set(allowed) and (not allowed or proposed),
         'authorized pool lacks exact latest native proposal anchor')
    boundary = before['boundaryReview']
    required = chosen['requiredTransactionId']
    if boundary.get('requiredTransactionId') is not None:
        need(boundary['requiredTransactionId'] == required, 'actual native ROLE anchor conflicts with selected exclusion')
        need(required in allowed and allowed[required]['authorization']['kind'] == 'native-worker'
             and allowed[required]['authorization']['packet']['stage'] == 'role-close',
             'exact ROLE boundary anchor lacks native authority')
        evidence(before, dict(allowed[required]['transaction'], id=required), wire)
    return allowed, required


def actual_body(after, allowed, required, wire, included, paid_groups=()):
    rows = after['nodes']
    need(len(rows) == 4 and all(row['body'] == rows[0]['body'] for row in rows), 'four actual native selected bodies differ')
    values = rows[0]['body']['transactions']
    need(values and values[0]['transaction']['subnetworkId'] == COINBASE
         and sum(row['transaction']['subnetworkId'] == COINBASE for row in values) == 1,
         'actual selected block requires one first coinbase')
    actual = {}
    order = []
    for row in values[1:]:
        txid = row['id']
        native = row['transaction']
        tx = dict(native, id=txid)
        wire.encode(tx)
        need(wire.transaction_id(tx) == txid, 'actual selected ID differs from native bytes')
        need(txid in allowed and txid not in actual and txid not in included,
             'actual body includes an unknown, repeated or previously included carrier')
        need(native == allowed[txid]['transaction'], 'actual selected wire differs from authorized pre-edge bytes')
        actual[txid] = native
        order.append(txid)
    need((required is None and not allowed and not actual) or (required in allowed and required in actual),
         'actual native body omitted the exact required permit anchor')
    need(sum(allowed[txid]['authorization']['kind'] == 'native-gc2-worker' for txid in actual) <= 1,
         'actual body exceeds native single GC2 service marker')
    included_groups = []
    for group in paid_groups:
        ids = set(group['ids'])
        chosen = ids & set(actual)
        need(not chosen or chosen == ids, 'actual native selected body contains only part of a paid group')
        if chosen:
            included_groups.append(group)
    need(len(included_groups) <= 1, 'actual native child contains multiple paid marker groups')
    return actual, order

"""Build and reserve the four public SmolLM2 admission carriers. Never broadcasts.

Run against the operator's loopback JSON RPC and the same persistent --db as
the container binding. --history maps prior change transaction IDs to their
source block hashes. A confirmed fee output authenticates its ancestry; each
parent transaction is read from the node and matched to its fee reservation.
Use --request for the existing Rust builder's funding, proposal or vote JSON.
The proposal's two carriers are returned together for the heartbeat miner.
"""
import argparse
from contextlib import closing
import hashlib
import json
from pathlib import Path
import sqlite3
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory

from smol_fee_budget import LIMITS, TOTAL, TXID, check_funded_enrollment, check_unreserved, fee_writer, lookup, lookup_packet

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'drills'))
from misaka_wrpc_json import WsRpc
from tb1_recovery_request import GENESIS as TESTNET12_GENESIS

CLASS = 'f7e457115a244e9f0cfa795817197e6c03198d823824c4e37b6d90253d1f35386d71854af75523c6fa97660a999f8996451eb9bedc07de93e0467e7a27b74370'
INVENTORY = 'd1d5fad69a2b91fab49cbd95539a5a5e93134fc277e70dd6eefb7c7a6b67c685d0f9a51ec36cdaa19f39f8c455a268d69a7e6c060197490b1150b3fd8ad3ca81'
CONTAINER = '2a8a0644ee4501c379637c06b335ea558a0e092b78d267f0c1af1d2c5e338405aecc3bf5d589a0ea484c4568ac7e2ab3329f73aa1588c14e367693b0bb30e7be'
ROLLOUT_MANIFEST = 'dc13a3c372ca5553f83ea5f891589bc0fa0b9a34eac0bcc92da92926c6b11405'
# Linux 7ad4e4638 checks the candidate DAA and committee collateral
# before fee signing. Older CLI reports cannot attest to that ordering.
ENROLLMENT_CLI_SHA256 = '707846491a3f810677ac715f2ce7f5fcd239fabfc41fc42ec2fde0634f2900c9'
SERVICE_MANIFEST = 'd87b7d09654c1cce7e19abb7eafbd4a84a64edbc8129c83cb22c65f5c028b434'
MANIFEST_DIGESTS = (ROLLOUT_MANIFEST, SERVICE_MANIFEST, '9c52ed50f8e91a00900770a48008693c7d85ff4b4e3b4845888ebe9d1d43ee87')
CANDIDATE = '651696893bd17042a94bfb61902b1c0a621cf3de18749203f588b10b51bb631a'
ADDRESS = 'misakatest:qf86yr8pd2tddtmxcgv2ka669jl4892th6eze9nswk734ucdmhm7klmfjr2g2xjccdys40zslud2erdzfmyngfxsw2f2k3upc5f2my0hnll0wcyk'
REGISTRANT_BOND = '5e0d5f1b37a71288cc0eb24acc10d2f4973dd3475569f274f03cc64a2233d035099d386e24c91d48427c30a895664dea979abedc90a7788fad170379e55e2669:1'
SCRIPT = '000076c4404fa20ce16a96d6af66c218ab775a2cbf53954bbeb22c967075bd1af30dddf7eb7f6990d4851a58c3490abc50ff1aac8da24ec93424d07292ab4781c512ad91f788a6'
ROOTS = {
    '0004533d5d92d418be4c7b6a6af3f67d3be4f5953db704204793b3026f1c2aefb6aaa2a5b1bd0d2c86c53768f31ee3084433c6b9d1e6ee4fa88aae36fd798fc2:2': 6081608351,
    '0002221002a2a41872867f86648d35e38bf3081a6e57b74081b4430b9f9c8d087fb9a025c8f2e79d0d0e774d4a9af94275dfccf46f6a23fc28d488222bcd1d55:1': 243264334061,
}
# Original, independent grants for the accepted binding and the first enrollment.
BINDING_INPUT, ENROLLMENT_INPUT = sorted(ROOTS, key=ROOTS.get)
CONSENT_FEE_INPUT = '001f1b7c467795292bcd846d5bfd48ca60fe4b4a2ac66ffa9185783866963915871771427de8985539804bdc144c9f56f0f99ab15a3997c2d9a990e715e8d705:1'
CONSENT_INPUT_SOMPI = 6_081_608_351
CONSENT_FEE_CAP = 721_562

# Native lifecycle version (u16 LE), object discriminant 175, binding version (u16 LE), class and root.
BINDING_PREFIX = bytes.fromhex('0100af0100' + CLASS + CONTAINER)
BINDING_SHA256 = '7c340b64da102b5bf72c6068d093049b1aa519fe41bea83a0f8e086e3770961d'


def matches_binding(payload):
    # The selected ledger checks the signature. Match its entire signed binding
    # to the reviewed PALWART3 opening, including all inventory sections.
    body_end = 3 + 14740
    return (len(payload) == body_end + 4 + 4627 and payload.startswith(BINDING_PREFIX)
            and payload[body_end:body_end + 4] == struct.pack('<I', 4627)
            and hashlib.sha256(payload[3:body_end]).hexdigest() == BINDING_SHA256)


TAGS = {'binding': BINDING_PREFIX, 'enrollment': b'MAD2AU01', 'proposal': b'MAD2PR02', 'disclosure': b'MAD2HX01', 'vote': b'MAD2QC03'}
COMMANDS = {'enrollment': '--t12-enroll-mad2', 'proposal': '--t12-propose-hex64', 'vote': '--t12-vote-hex64'}


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def point(row):
    txid, index = row['transactionId'], row['index']
    require(TXID.fullmatch(txid) and type(index) is int and 0 <= index < 2**32, 'invalid fee outpoint')
    return f'{txid}:{index}'


def block(rpc, digest, body=False):
    require(TXID.fullmatch(digest), 'invalid block hash')
    return rpc.call('getBlock', {'hash': digest, 'includeTransactions': body})['block']


def payment(tx):
    require(len(tx['inputs']) == len(tx['outputs']) == 1, 'expected one fee input and one change')
    output = tx['outputs'][0]
    require(tx['subnetworkId'] == '4b' + '00'*19 and output['scriptPublicKey'] == SCRIPT,
            'expected lifecycle carrier with change to the approved registrant')
    require(type(output['value']) is int and output['value'] > 0, 'invalid registrant change')
    return point(tx['inputs'][0]['previousOutpoint']), output['value']


def authorized_value(outpoint, rpc, history, db, depth=0):
    if outpoint in ROOTS:
        return ROOTS[outpoint]
    txid, index = outpoint.split(':')
    require(index == '0' and depth < len(LIMITS) and txid in history, 'missing approved change ancestry')
    # A missing journal must never silently create an alternative spending history.
    with closing(sqlite3.connect(db.resolve().as_uri() + '?mode=ro', uri=True)) as connection:
        row = connection.execute('SELECT stage, outpoint, fee FROM reservations WHERE txid=?', (txid,)).fetchone()
        # Early reservations (and object binding) may only have the native ID.
        has_carriers = connection.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='signed_carriers'").fetchone()
        saved = has_carriers and connection.execute('SELECT transaction_json FROM signed_carriers WHERE txid=?', (txid,)).fetchone()
    require(row is not None, 'ancestor absent from the authorized fee journal')
    stage, expected_source, fee = row
    body = block(rpc, history[txid], True)
    require(body['header']['hash'] == history[txid], 'change source block differs from requested history')
    matches = [tx for tx in body['transactions'] if tx['verboseData']['transactionId'] == txid]
    require(len(matches) == 1, 'missing unique change transaction in named source block')
    tx = matches[0]
    if saved:
        require(signed_fields(tx) == signed_fields(json.loads(saved[0])),
                'change ancestor differs from its reserved signed transaction')
    payload = bytes.fromhex(tx['payload'])
    require(stage in TAGS and (matches_binding(payload) if stage == 'binding' else payload.startswith(TAGS[stage])),
            'change ancestor payload differs from its authorized stage')
    source, change = payment(tx)
    require(source == expected_source and 0 < fee <= LIMITS[stage], 'ancestor differs from reserved source or fee')
    require(authorized_value(source, rpc, history, db, depth+1) == change + fee, 'incorrect change ancestry value')
    return change


def synced_dag_info(rpc):
    require(rpc.call('getServerInfo').get('isSynced') is True, 'SmolLM2 admission requires a synchronized node')
    return rpc.call('getBlockDagInfo')


def snapshot(rpc, parent, header, *, include_sink=False, include_fee_clock=False):
    info = synced_dag_info(rpc)
    require(info['network'] == 'testnet-12', 'expected testnet-12')
    sink = info['sink']
    child = block(rpc, sink)
    require(child['header']['hash'] == sink and child['verboseData']['selectedParentHash'] == parent,
            'sink does not select the reviewed carriage parent')
    require(child['header']['palwStateRoot'] == header and header != '00' * 64, 'header commitment differs')
    parent_header = block(rpc, parent)['header']
    require(parent_header['hash'] == parent, 'fee maturity parent differs')
    if include_fee_clock:
        # The class-specific lock view uses virtual DAA, not either block header's DAA.
        virtual = info.get('virtualDaaScore')
        require(type(virtual) is int and 0 <= virtual < 2**64, 'missing or invalid virtual DAA')
        return parent_header['daaScore'], sink, virtual
    return (parent_header['daaScore'], sink) if include_sink else parent_header['daaScore']


class FeeIndexPeer:
    """Optional controller adapter. fetch uses the authenticated VPS project handler."""

    def __init__(self, rpc, fetch):
        self.call = rpc.call
        self.fetch = fetch


def spendable(rpc, fees, additional_outpoints=(), *, expected_sink, expected_virtual_daa):
    require(isinstance(expected_sink, str) and TXID.fullmatch(expected_sink) and int(expected_sink, 16)
            and type(expected_virtual_daa) is int and 0 <= expected_virtual_daa < 2**64,
            'invalid expected PALW lock observation')
    expected = {point(f['point']) for f in fees}
    require(len(expected) == len(fees) and expected.isdisjoint(additional_outpoints), 'duplicate carrier fee input')
    expected.update(additional_outpoints)
    if isinstance(rpc, FeeIndexPeer):
        from testnet12_mad2_index import read
        coins = read(rpc, expected, expected_sink, expected_virtual_daa)
    else:
        coins = rpc.call('getUtxosByAddresses', {'addresses':[ADDRESS]})['entries']
    pending = rpc.call('getMempoolEntriesByAddresses', {
        'addresses':[ADDRESS], 'includeOrphanPool':True, 'filterTransactionPool':False})['entries']
    for group in pending:
        for entry in group['sending'] + group['receiving']:
            require(all(point(i['previousOutpoint']) not in expected for i in entry['transaction']['inputs']),
                    'approved fee input already pending')
    bond_txid, index = REGISTRANT_BOND.split(':')
    facts = rpc.call('getPalwProducerFacts', dict(classId=CLASS, bondTransactionId=bond_txid,
                                                  bondIndex=int(index), withBond=True))
    locks = facts.get('lockedBondOutpoints')
    require(facts.get('available') is True and facts.get('bondKnown') is True and facts.get('classId') == CLASS
            and isinstance(locks, list) and REGISTRANT_BOND in locks, 'registrant PALW lock view unavailable')
    require(facts.get('chainPoint') == expected_sink and type(facts.get('daaScore')) is int
            and facts['daaScore'] == expected_virtual_daa, 'PALW lock observation differs from selected sink or virtual DAA')
    require(expected.isdisjoint(locks), 'approved fee input locked or reserved by PALW')
    for outpoint in sorted(expected):
        stake = rpc.call('getStakeBond', {'bondOutpoint': outpoint})
        require(stake.get('available') is False, 'approved fee input is a stake bond or its status is unknown')
    found = {}
    for row in coins:
        key = point(row['outpoint'])
        if key in expected:
            require(key not in found, 'duplicate fee UTXO in address index')
            found[key] = row['utxoEntry']
    return found


def freeze_file(path, digests, destination):
    data = path.read_bytes()
    require(hashlib.sha256(data).hexdigest() in digests, f'unexpected approved file: {path}')
    destination.write_bytes(data)


def check_migration(review, parent, stage='binding', proposal_authority=None):
    cut = review['migrationActivationDaa']
    daa = review['daa']
    rows = review['genesisMarkets']
    require(review['selectedParent'] == parent and type(daa) is int and daa >= 0,
            'market review differs from the selected parent or its DAA')
    require(cut is not None, 'deployed profile has no market migration activation DAA')
    require(type(cut) is int and cut >= 0, 'invalid market migration activation DAA')
    for field in ('initialRecoveryActivationDaa', 'commonRolesActivationDaa'):
        boundary = review.get(field)
        require(type(boundary) is int and boundary == cut,
                f'{field} differs from the adopted shared market activation DAA')
    require(daa >= cut, f'market migration activates at DAA {cut}; selected parent DAA is {daa}')
    require(isinstance(rows, list) and rows, 'missing genesis market review')
    enrolled = review['authorityEnrolled']
    require(type(enrolled) is bool and stage in ('binding', 'enrollment', 'proposal', 'vote'),
            'invalid admission stage or authority status')
    if enrolled:
        require(stage != 'enrollment', 'committee already enrolled')
        if stage == 'vote' and proposal_authority is not None:
            # verify_proposal authenticated this proposal's roster on the same tip.
            # review contains the independently decoded, pinned enrollment manifest.
            fields = ('rosterMarker', 'policy', 'version')
            require(all(k in proposal_authority and k in review and proposal_authority[k] == review[k] for k in fields),
                    'proposal committee differs from approved manifest')
        else:
            require(review['enrolledAuthorityMatchesManifest'] is True, 'selected committee differs from approved manifest')
        for row in rows:
            pending = row['migrationPending'] is True and row['migrationCompleted'] is False and row['moe3Exists'] is False
            complete = row['migrationCompleted'] is True and row['moe3Exists'] is True and row['migrationPending'] is False
            require(pending or complete, 'missing or inconsistent selected genesis market migration')
    else:
        require(stage in ('binding', 'enrollment'), 'committee enrollment required')
        require(all(row['marketEligibleUnderMigrationRules'] is True and row['enrollmentMarketError'] is None
                    and row.get('migrationPending') is False and row.get('migrationCompleted') is False
                    and row.get('moe3Exists') is False for row in rows), 'genesis market cannot start migration')


def check_binding(review, stage):
    row = review['bindingReview']
    require(row['class'] == CLASS and row['inventory'] == INVENTORY, 'different registered SmolLM2 identity')
    root = row['container']
    require(root is None or root == CONTAINER, 'conflicting immutable container binding')
    if stage == 'binding':
        require(root is None, 'binding already accepted; skip the binding transaction')
        require(row.get('activeRegistrant') == dict(outpoint=REGISTRANT_BOND, address=ADDRESS),
                'binding requires the selected active SmolLM2 registrant bond and address')
    else:
        require(root == CONTAINER, 'approved container binding is not yet accepted')


def check_coin_maturity(entry, daa, maturity):
    accepted = entry['blockDaaScore']
    require(type(daa) is int and type(accepted) is int and 0 <= accepted < daa
            and type(maturity) is int and maturity >= 0 and type(entry['isCoinbase']) is bool,
            'invalid fee input confirmation or maturity parameters')
    if entry['isCoinbase']:
        require(daa - accepted >= maturity, 'authorized coinbase is not mature at the selected parent')


def native_context(args):
    return [str(args.config), 'testnet-12', str(args.carriage), args.parent, args.state_root, args.header]


def check_live_profile(review, rpc):
    require(review.get('genesisHash') == TESTNET12_GENESIS, 'reviewed genesisHash differs from public testnet-12')
    status = rpc.call('getPalwNodeStatus')
    for field, size in [('genesisHash', 128), ('consensusParamsId', 64), ('consensusScheduleId', 64)]:
        value = review.get(field)
        require(isinstance(value, str) and len(value) == size and all(c in '0123456789abcdef' for c in value)
                and int(value, 16) != 0 and status.get(field) == value,
                f'reviewed {field} differs from the running node')


def read_admission(args, manifest, rpc, parent_daa):
    command = [str(args.builder.resolve()), '--t12-review-mad2-enrollment', *native_context(args), str(manifest), CLASS]
    review = json.loads(subprocess.check_output(command))
    require(review.get('daa') == parent_daa, 'reviewed DAA differs from selected parent header')
    check_live_profile(review, rpc)
    require(review['selectedParent'] == args.parent, 'reviewed parent differs')
    return review


def review_admission(args, manifest, stage, rpc, parent_daa, proposal_authority=None):
    review = read_admission(args, manifest, rpc, parent_daa)
    return validate_admission(review, args, stage, proposal_authority)


def validate_admission(review, args, stage, proposal_authority=None):
    check_migration(review, args.parent, stage, proposal_authority)
    check_binding(review, stage)
    row = review['bindingReview']
    require(row.get('registeredHex64MarketEligible') is True,
            f"SmolLM2 paid vote market is ineligible or unverified: {row.get('registeredHex64MarketError')}")
    return review


def binding_at_header(args, rpc, header, expected_parent, manifest, directory):
    from copy import copy
    from palw_devnet_spent import pinned_carriage
    context = copy(args)
    context.carriage = directory / header['hash']
    with context.carriage.open('xb') as stream:
        page = pinned_carriage(rpc, header['hash'], stream)
    require(page['parent'] == expected_parent, 'binding carriage differs from selected parent')
    context.parent, context.state_root, context.header = page['parent'], page['root'], header['palwStateRoot']
    parent_header = block(rpc, context.parent)['header']
    require(parent_header['hash'] == context.parent, 'historical binding parent differs')
    return read_admission(context, manifest, rpc, parent_header['daaScore'])['bindingReview']


def binding_state_roots(rpc, header):
    """Open the V22 classes commitment and locate the staged-court root in that same state."""
    from paid_devnet_resume import wire_bytes
    proof = rpc.call('getPalwStateProof', dict(blockHash=header['hash'], collection='classes'))
    require(proof['available'] is True and proof['collection'] == 'classes'
            and proof['blockHash'] == proof['header']['hash'] == header['hash'], 'missing historical class opening')
    pre = wire_bytes(proof['statePreimage'])
    require(pre[:2] == b'\x16\0' and hashlib.blake2b(pre, key=b'misaka-palw/state-v2/state-root/v1').hexdigest()
            == proof['header']['palwStateRoot'] == header['palwStateRoot'], 'wrong binding parent commitment')
    # See palw_state_v2::palw_collection_root_of_entries_v1 and PalwClassStateV2.
    rows = proof['rows']
    h = hashlib.blake2b(key=b'misaka-palw/state-v2/collection/v1')
    h.update(struct.pack('<Q7sQ', 7, b'classes', len(rows)))
    seen = set()
    for row in rows:
        key, value = wire_bytes(row['key']), wire_bytes(row['value'])
        require(len(key) == 64 and key not in seen, 'invalid binding class opening')
        seen.add(key)
        for raw in (key, value):
            h.update(struct.pack('<Q', len(raw)))
            h.update(raw)
        if key.hex() == CLASS:
            require(value[:64].hex() == INVENTORY, 'historical binding inventory differs')
    require(bytes.fromhex(CLASS) in seen and h.digest() == pre[130:194], 'wrong binding classes commitment')
    tag = b'staged_public_courts/v1'
    require(pre.count(tag) <= 1, 'ambiguous staged court commitment')
    staged = pre.partition(tag)[2][:64] if tag in pre else None
    require(staged is None or len(staged) == 64, 'truncated staged court commitment')
    return dict(classes=h.hexdigest(), stagedCourts=staged.hex() if staged else None)


def binding_transition(args, rpc, tip, review_daa, accepted, child, ids, body, transaction):
    """The ordinary CLI refuses past sinks. Use selected acceptance and its two adjacent commitments.

    TirClassContainerBoundV1 writes once, with the accepting DAA. A duplicate
    is a no-op. Require a unique lifecycle origin and either an isolated score
    or the exact insertion in two authenticated historical tables.
    """
    from testnet12_dag_sources import source_groups
    v = accepted['verboseData']
    parent = v['selectedParentHash']
    prior = block(rpc, parent)['header']
    at = accepted['header']['daaScore']
    scores = (prior['daaScore'], at, child['header']['daaScore'])
    repeated = at in (scores[0], scores[2])
    blues = [h.get('blueScore') for h in (prior, accepted['header'], child['header'])]
    require(prior['hash'] == parent and child['verboseData']['isChainBlock'] is True
            and all(type(n) is int and 0 <= n < 2**64 for n in scores)
            and scores[0] <= at <= scores[2] <= review_daa
            and (not repeated or (all(type(n) is int and 0 <= n < 2**64 for n in blues)
                                   and blues[0] < blues[1] < blues[2])), 'ambiguous binding acceptance DAA')
    page = rpc.call('getVirtualChainFromBlockV2', dict(startHash=parent, dataVerbosityLevel='Low', minConfirmationCount=0))
    require(page['removedChainBlockHashes'] == [] and page['addedChainBlockHashes'][:1] == [args.accepting_block]
            and page['chainBlockAcceptedTransactions'], 'missing binding acceptance origins')
    origins = page['chainBlockAcceptedTransactions'][0]
    lifecycle = []
    readiness = []
    accepted_ids = set(ids)

    def read(digest):
        src = body if digest == args.carrier_block else block(rpc, digest, True)
        require(src['header']['hash'] == digest, 'binding source moved')
        for tx in src['transactions']:
            txid = tx['verboseData']['transactionId']
            if txid in accepted_ids and tx['subnetworkId'] == '4b' + '00'*19:
                # Native V1 tag 50 is SeatReadinessProvedV2. It cannot
                # bind a container. Require both actual staged tables below
                # when it is accepted alongside the single binding.
                if tx.get('payload', '').startswith('010032') and len(tx['payload']) > 6:
                    readiness.append((digest, txid))
                else:
                    lifecycle.append((digest, txid))
        return src

    # The blue/red lists alone are not execution order. Use the accepted
    # source order and check every source against the actual mergeset.
    sources = list(dict.fromkeys(tx['verboseData']['blockHash'] for tx in origins['acceptedTransactions']))
    require(sources[:1] == [parent] and set(sources[1:]) <= set(v['mergeSetBluesHashes'] + v['mergeSetRedsHashes']),
            'binding acceptance outside mergeset')
    step = dict(block=args.accepting_block, securityParent=parent, merged=sources[1:])
    _, owners = source_groups(read, step, ids, origins)
    txid = transaction['verboseData']['transactionId']
    require(all(owners[t][0] == source for source, t in readiness)
            and lifecycle == [(args.carrier_block, txid)]
            and owners[txid] == (args.carrier_block, transaction['verboseData']['hash']),
            'ambiguous binding lifecycle origin')
    before = binding_state_roots(rpc, accepted['header'])
    after = binding_state_roots(rpc, child['header'])
    require(after['stagedCourts'] and before['stagedCourts'] != after['stagedCourts'],
            'missing binding court transition')
    direct = repeated or bool(readiness)
    if direct:
        from testnet12_smol_binding_rows import verify
        verify(rpc, accepted, child, before, after, bytes.fromhex(transaction['payload']))
    response = rpc.call('getPalwFenceSchedule', dict(view='mad2-admission', key=CLASS))
    require(response['available'] is True and response['found'] is True, 'missing selected binding')
    status = json.loads(response['viewJson'])
    model = status['model']
    binding = model.get('containerBinding')
    require(status['kind'] == 'palwMad2Admission' and status['selectedBlock'] == tip
            and type(status['selectedDaa']) is int and status['selectedDaa'] == review_daa
            and model['model'] == CLASS and model['registeredTirInventoryRoot'] == INVENTORY
            and isinstance(binding, dict) and binding.get('containerRoot') == CONTAINER
            and type(binding.get('boundDaa')) is int and binding['boundDaa'] == at,
            'selected immutable container or original binding DAA differs')
    return dict(before=before, after=after, boundDaa=at, acceptedTransactionHash=owners[txid][1],
                uniqueLifecycleOrigin=not readiness, historicalBindingRowsRead=direct,
                **(dict(uniqueBindingOrigin=True, concurrentReadiness=len(readiness)) if readiness else {}))


def override_audit(args, rpc, *, budget):
    with TemporaryDirectory() as temp:
        cli = EnrollmentCli(args, Path(temp))
        manifest = Path(temp) / 'manifest.json'
        freeze_file(args.manifest, MANIFEST_DIGESTS, manifest)
        fields = ('genesisHash', 'consensusParamsId', 'consensusScheduleId')
        start = rpc.call('getPalwNodeStatus')
        status = {k: start[k] for k in fields}
        point = snapshot(rpc, args.parent, args.header, include_sink=True)

        def guard():
            for path in (cli.profile, args.override_params_file):
                require(hashlib.sha256(path.read_bytes()).digest() == cli.digest, 'binding audit profile changed')
            check_live_profile(status, rpc)
            require(snapshot(rpc, args.parent, args.header, include_sink=True) == point,
                    'selected tip changed during profile audit')

        guard()
        parent_daa, tip = point
        # This audit opens the flat V22 state (see binding_state_roots).
        # A wrapped commitment needs its own opening and cannot be inferred.
        require(args.state_root == args.header, 'flat binding audit state root differs from selected header')
        review = cli.review_parent(args, tip, manifest, rpc, parent_daa, stage='verify-binding')
        require(all(review[k] == status[k] for k in fields), 'binding CLI differs from pinned profile')
        guard()
        binding = _verify_binding(args, rpc, review, point)
        guard()
        result = _verify_budget(args, rpc, binding, guard, review_daa=review['reviewDaa']) if budget else binding
        if budget:
            guard()
        result['profileReview'] = dict(sha256=cli.digest.hex(), consensusParamsId=status['consensusParamsId'],
                                       consensusScheduleId=status['consensusScheduleId'], reviewDaa=review['reviewDaa'],
                                       transition=binding.pop('bindingTransition'))
        return result


def verify_binding(args, rpc):
    if getattr(args, 'override_params_file', None) is not None:
        return override_audit(args, rpc, budget=False)
    return _verify_binding(args, rpc)


def _verify_binding(args, rpc, reviewed=None, point=None):
    reservation = lookup(args.db, 'binding')
    parent_daa, tip = point or snapshot(rpc, args.parent, args.header, include_sink=True)
    review = reviewed
    if review is None:
        require(getattr(args, 'override_params_file', None) is None, 'missing override review')
        with TemporaryDirectory() as temp:
            manifest = Path(temp) / 'manifest.json'
            freeze_file(args.manifest, MANIFEST_DIGESTS, manifest)
            review = read_admission(args, manifest, rpc, parent_daa)
    check_binding(review, 'verify-binding')
    accepted, child, ids, body, match, change = binding_acceptance(
        rpc, args.carrier_block, args.accepting_block, tip, reservation)
    parent = accepted['verboseData']['selectedParentHash']
    txid, source = reservation['txid'], reservation['outpoint']
    extra = {}
    if reviewed is not None:
        extra['bindingTransition'] = binding_transition(args, rpc, tip, review['reviewDaa'], accepted, child,
                                                        ids, body, match)
    else:
        with TemporaryDirectory() as temp:
            directory = Path(temp)
            manifest = directory / 'manifest.json'
            freeze_file(args.manifest, MANIFEST_DIGESTS, manifest)
            before = binding_at_header(args, rpc, accepted['header'], parent, manifest, directory)
            after = (review['bindingReview'] if args.parent == args.accepting_block and tip == child['header']['hash']
                     else binding_at_header(args, rpc, child['header'], args.accepting_block, manifest, directory))
        require(before['class'] == CLASS and before['inventory'] == INVENTORY and before['container'] is None,
                'class already bound or differs before the reserved transaction')
        require(after['class'] == CLASS and after['inventory'] == INVENTORY and after['container'] == CONTAINER,
                'binding did not take effect at the accepting block')
    require(snapshot(rpc, args.parent, args.header, include_sink=True) == (parent_daa, tip),
            'selected tip changed during binding audit')
    return dict(selectedTip=tip, selectedParent=args.parent, stateCommitment=args.header, model=CLASS,
                container=CONTAINER, transactionId=txid, carrierBlock=args.carrier_block, acceptingBlock=args.accepting_block,
                beforeCommitment=accepted['header']['palwStateRoot'], afterCommitment=child['header']['palwStateRoot'],
                postStateHeader=child['header']['hash'], acceptingDaa=accepted['header']['daaScore'], feeInput=source, feeSompi=reservation['fee'],
                changeOutpoint=txid + ':0', changeSompi=change, **extra)


def binding_acceptance(rpc, carrier, accepting, tip, reservation):
    """The carrier may be a merge block. Its acceptance must be selected and committed."""
    accepted = block(rpc, accepting)
    verbose = accepted['verboseData']
    require(accepted['header']['hash'] == accepting and verbose['isChainBlock'] is True
            and accepting != tip, 'binding acceptance must be in the reviewed parent history')
    parent = verbose['selectedParentHash']
    require(carrier in [parent, *verbose['mergeSetBluesHashes'], *verbose['mergeSetRedsHashes']],
            'binding carrier is outside the accepting mergeset')
    chain = rpc.call('getVirtualChainFromBlock', dict(startHash=parent, includeAcceptedTransactionIds=True,
                                                      minConfirmationCount=None))
    require(not chain['removedChainBlockHashes'] and chain['addedChainBlockHashes'][:1] == [accepting],
            'binding acceptance left the selected chain')
    ids = [txid for row in chain['acceptedTransactionIds'] if row['acceptingBlockHash'] == accepting
           for txid in row['acceptedTransactionIds']]
    txid = reservation['txid']
    require(ids.count(txid) == 1, 'reserved binding transaction was not accepted exactly once')
    body = block(rpc, carrier, True)
    matches = [tx for tx in body['transactions'] if tx['verboseData']['transactionId'] == txid]
    require(body['header']['hash'] == carrier and len(matches) == 1
            and matches_binding(bytes.fromhex(matches[0]['payload'])), 'reserved binding carrier differs')
    source, change = payment(matches[0])
    require(source == reservation['outpoint'] and source in ROOTS and
            0 < ROOTS[source] - change == reservation['fee'] <= LIMITS['binding'], 'binding source or actual fee differs')
    added = chain['addedChainBlockHashes']
    require(len(added) >= 2, 'missing child commitment for the binding post-state')
    child = block(rpc, added[1])
    require(child['header']['hash'] == added[1] and child['verboseData']['selectedParentHash'] == accepting,
            'wrong child for binding post-state')
    return accepted, child, ids, body, matches[0], change


def binding_preflight(args, rpc):
    """Review the first approved coin and the original committee before signing a binding."""
    source = args.fee_outpoint
    require(source in ROOTS, 'binding requires an approved registrant coin')
    txid, index = source.split(':')
    daa, tip, virtual = snapshot(rpc, args.parent, args.header, include_fee_clock=True)
    with TemporaryDirectory() as temp:
        manifest = Path(temp) / 'manifest.json'
        freeze_file(args.manifest, MANIFEST_DIGESTS, manifest)
        if getattr(args, 'override_params_file', None) is not None:
            cli = EnrollmentCli(args, Path(temp))
            review = cli.review_parent(args, tip, manifest, rpc, daa, stage='binding')
        else:
            review = review_admission(args, manifest, 'binding', rpc, daa)
    fees = [dict(point=dict(transactionId=txid, index=int(index)))]
    entry = spendable(rpc, fees, expected_sink=tip, expected_virtual_daa=virtual).get(source)
    require(entry is not None and entry['scriptPublicKey'] == SCRIPT and entry['amount'] == ROOTS[source],
            'binding funding differs from approved registrant coin')
    check_coin_maturity(entry, review['daa'], review['coinbaseSpendMaturityDaa'])
    require(snapshot(rpc, args.parent, args.header, include_fee_clock=True) == (daa, tip, virtual),
            'selected tip changed during binding review')
    return dict(selectedTip=tip, selectedParent=args.parent, registrantBond=REGISTRANT_BOND, feeOutpoint=source,
                containerCandidate=CONTAINER, feeCapSompi=LIMITS['binding'],
                bindingReview=review['bindingReview'], parentDaa=daa, reviewDaa=review.get('reviewDaa'),
                reviewClockSource='selectedTip' if getattr(args, 'override_params_file', None) is not None else 'parent',
                serviceUntilExclusive=review.get('serviceUntilExclusive'),
                enrollmentEligibilityError=review.get('enrollmentEligibilityError'),
                enrollmentEligibilityProven=False)


def check_review_clock(review, daa):
    require(type(daa) is int and 0 <= daa < 2**64 and type(review.get('daa')) is int
            and 0 <= review['daa'] <= daa and type(review.get('reviewDaa')) is int
            and review['reviewDaa'] == daa, 'MAD2 review clock differs')


def check_enrollment_window(review, daa):
    check_review_clock(review, daa)
    require(review.get('enrollmentEligibilityError') is None and review.get('fundedGovernanceActive') is True
            and review.get('authorityEnrolled') is False and review.get('commonAdmissionActive') is True
            and review.get('marketMigrationActive') is True, 'MAD2 enrollment ineligible')
    end = review.get('serviceUntilExclusive')
    require(type(end) is int and daa < end < 2**64, 'MAD2 service window expired or unknown')
    # The legacy builder predates eligibility diagnostics and only knows the original term.
    if 'enrollmentEligibilityError' not in review:
        cut = review.get('migrationActivationDaa')
        require(type(cut) is int and cut <= daa and end == cut + 4096, 'unknown MAD2 enrollment contract')


def check_enrollment_cli(path):
    with path.open('rb') as stream:
        require(hashlib.file_digest(stream, 'sha256').hexdigest() == ENROLLMENT_CLI_SHA256,
                'MAD2 fee signing requires the reviewed Linux 7ad4e4638 CLI')


class EnrollmentCli:
    """Pin the ordinary CLI and its node profile across review and fee preparation."""

    def __init__(self, args, directory):
        require(args.cli and type(args.borsh_port) is int and 0 < args.borsh_port < 65536,
                'MAD2 review requires --cli and --borsh-port')
        self.binary = args.cli.resolve(strict=True)
        self.prefix = [str(self.binary), '--network', 'testnet-12', '--rpc', f'127.0.0.1:{args.borsh_port}']
        self.profile = None
        self.first = None
        self.release = None
        source = getattr(args, 'override_params_file', None)
        if source is not None:
            self.profile = directory / 'node-profile.json'
            data = source.read_bytes()
            self.digest = hashlib.sha256(data).digest()
            release = getattr(args, 'mad2_release', None)
            if release is not None or getattr(args, 'stage', None) in ('enrollment', 'proposal', 'vote'):
                from testnet12_mad2_first_preflight import document, STAGE
                if STAGE in document(data):
                    from testnet12_mad2_payments import check_profile
                    require(release is not None, 'first enrollment and model carriers require the journal-capable release pins')
                    self.first = check_profile(data)
                    self.release = document(release.read_bytes())
                else:
                    require(release is None, 'journal release requires FirstEnrollmentV1')
            with self.profile.open('xb') as stream:
                stream.write(data)
            self.prefix.extend(['--override-params-file', str(self.profile)])

    def pinned_command(self, action, tip):
        if self.release is not None:
            from testnet12_mad2_payments import check_cli
            check_cli(self.binary, self.release)
        else:
            check_enrollment_cli(self.binary)
        if self.profile is not None:
            require(hashlib.sha256(self.profile.read_bytes()).digest() == self.digest, 'MAD2 frozen profile changed')
        return self.prefix + ['mining', action, '--pinned-block', tip]

    def command(self, action, tip, manifest):
        return self.pinned_command(action, tip) + ['--manifest', str(manifest), '--class', CLASS]

    def _observe(self, tip, manifest, rpc):
        head = block(rpc, tip)['header']
        require(head['hash'] == tip, 'MAD2 review header differs')
        command = self.command('review-mad2-enrollment', tip, manifest)
        current = json.loads(subprocess.check_output(command))
        check_live_profile(current, rpc)
        return current, head['daaScore']

    def review(self, tip, manifest, rpc):
        current, daa = self._observe(tip, manifest, rpc)
        check_enrollment_window(current, daa)
        return current

    def review_parent(self, args, tip, manifest, rpc, parent_daa, *, stage='enrollment', proposal_authority=None):
        # The testnet fixture always uses shipped params. For an override the CLI
        # opens the committed parent itself. Also bind the supplied local bytes.
        from palw_devnet_spent import pinned_carriage
        page = pinned_carriage(rpc, tip)
        with args.carriage.open('rb') as stream:
            require(page['parent'] == args.parent and page['root'] == args.state_root
                    and page['sha256'] == hashlib.file_digest(stream, 'sha256').hexdigest(),
                    'MAD2 selected carriage differs')
        if stage == 'enrollment':
            review = self.review(tip, manifest, rpc)
        else:
            require(stage in ('binding', 'verify-binding', 'proposal', 'vote'), 'unexpected MAD2 review stage')
            review, daa = self._observe(tip, manifest, rpc)
            check_review_clock(review, daa)
            if stage not in ('binding', 'verify-binding'):
                # The one-time enrollment window can already be closed. The
                # enrolled committee and a pending ballot have their own terms.
                require(review.get('commonAdmissionActive') is True and review.get('marketMigrationActive') is True,
                        'MAD2 model admission inactive')
                require(stage != 'vote' or proposal_authority is not None, 'missing selected proposal authority')
        require(review['daa'] == parent_daa and review['selectedParent'] == args.parent
                and review.get('committeeConsentTransactionPresent') is False
                and 'enrollmentEligibilityError' in review, 'MAD2 initial review differs')
        # A historical binding audit does not authorize a new operation or
        # depend on current enrollment eligibility or committee membership.
        if stage == 'verify-binding':
            check_binding(review, stage)
            return review
        return validate_admission(review, args, stage, proposal_authority)


def funded_enrollment(args, rpc, tip, manifest, funding, reviewed, directory, cli, *, expected_virtual_daa):
    require(args.bond_consent_transaction, 'funded enrollment requires a signed committee companion')
    base = json.loads(manifest.read_bytes())  # freeze_file already verified the complete approved bytes.
    require('bondConsentTransaction' not in base, 'approved base manifest unexpectedly includes a consent carrier')
    support = json.loads(args.bond_consent_transaction.read_bytes())
    require(len(support['inputs']) == len(support['outputs']) == 1
            and support['subnetworkId'] == '4b' + '00' * 19
            and bytes.fromhex(support['payload']).startswith(b'MAD2BD01')
            and support['inputs'][0]['signatureScript'], 'expected signed committee service carrier')
    source = point(support['inputs'][0]['previousOutpoint'])
    require(source == CONSENT_FEE_INPUT, 'committee consent requires its approved fee input')
    require(source not in ROOTS and source != point(json.loads(funding.read_bytes())['point']),
            'committee carrier consumes a SmolLM2 input')
    reply = rpc.call('getPalwAcceptanceReads', dict(reserveBlocks=[], outpoints=[source]))
    require(reply.get('available') is True and reply.get('sink') == tip
            and type(reply.get('virtualDaa')) is int and reply['virtualDaa'] == expected_virtual_daa
            and len(reply['outpoints']) == 1,
            'separate committee fee input unavailable at the reviewed tip')
    coin = reply['outpoints'][0]
    change = support['outputs'][0]
    require(coin['outpoint'] == source and coin['present'] is True and type(coin['amount']) is int
            and type(change['value']) is int and 0 < change['value'] < coin['amount']
            and change['scriptPublicKey'] == format(coin['scriptVersion'], '04x') + coin['scriptHex'],
            'separate committee carrier has invalid funding or change')
    require(coin['amount'] == CONSENT_INPUT_SOMPI and change['scriptPublicKey'] == SCRIPT
            and coin['amount'] - change['value'] <= CONSENT_FEE_CAP, 'committee consent exceeds approved funding terms')
    combined = directory / 'funded-committee.json'
    combined.write_text(json.dumps({**base, 'bondConsentTransaction': support}))
    output = directory / 'enrollment-packet.json'
    current = cli.review(tip, combined, rpc)
    require('enrollmentEligibilityError' in current
            and current.get('committeeConsentTransactionPresent') is True
            and current.get('marketAndAuthorityPreflightPassed') is True
            and current.get('selectedParent') == args.parent
            and all(k in current and type(current[k]) is type(reviewed[k]) and current[k] == reviewed[k]
                    for k in ('daa', 'genesisHash', 'consensusParamsId', 'consensusScheduleId',
                              'plan', 'policy', 'version', 'rosterMarker', 'serviceUntilExclusive')),
            'MAD2 selected enrollment review differs or is not ready')
    check_binding(current, 'enrollment')
    require(current['bindingReview'].get('registeredHex64MarketEligible') is True
            and current['bindingReview'].get('activeRegistrant') == dict(outpoint=REGISTRANT_BOND, address=ADDRESS),
            'MAD2 enrollment requires the approved active SmolLM2 registrant')
    cmd = cli.command('fund-mad2-enrollment', tip, combined) + [
        '--expected-container-root', CONTAINER]
    if cli.first is not None:
        from testnet12_mad2_payments import fund
        receipt = fund('enrollment', json.loads(funding.read_bytes()), cmd, output, '--output-packet',
                       rpc=rpc, tip=tip, clock=expected_virtual_daa, parents=args.enrollment_parents)
        require(receipt['committeeConsentTransactionId'] == args.consent_id, 'native consent transaction changed')
    else:
        cmd.extend(['--funding', str(funding), '--output-packet', str(output)])
        receipt = json.loads(subprocess.run(cmd, stdout=subprocess.PIPE, check=True).stdout)
    envelope = json.loads(output.read_bytes())
    signed = envelope['transactions']
    require(receipt['pinnedBlock'] == envelope['pinned_block'] == tip
            and envelope['source_parent'] == args.parent and envelope['genesis'] == TESTNET12_GENESIS
            and len(signed) == 2 and signed_fields(signed[1]) == signed_fields(support)
            and signed[0]['payload'] == base['mad2EnrollmentPayloadHex'],
            'funded enrollment differs from pinned manifest, separate consent or selected branch')
    txid, companion = receipt['transactionId'], receipt['committeeConsentTransactionId']
    require(TXID.fullmatch(txid) and TXID.fullmatch(companion) and txid != companion,
            'native enrollment and consent IDs missing or duplicated')
    return dict(selectedParent=args.parent, transactionId=txid, transaction=signed[0], signedStage=envelope,
                rosterMarker=reviewed['rosterMarker'], policy=reviewed['policy'], version=reviewed['version'],
                committeeConsent=dict(transactionId=companion, feeInput=source, inputSompi=coin['amount'],
                                      feeSompi=coin['amount'] - change['value']))


def funded_model_packet(cli, stage, tip, manifest, candidate, checked, reviewed, request, opening, *, journal=None):
    # Only package an already signed ballot. The CLI never opens a member
    # key in prepare-mad2-model-quorum. Both commands sign registrant fees.
    proposal = stage == 'proposal'
    require(proposal or stage == 'vote', 'unexpected model carrier stage')
    end = request['deadlineExclusive'] if proposal else opening['deadlineExclusive']
    require(type(end) is int and reviewed['reviewDaa'] < end < 2**64, 'MAD2 model deadline is not open')
    expected_wire_pair = None
    if not proposal and getattr(cli, 'first', None) is not None:
        from testnet12_mad2_ballots import expected_wire
        expected_wire_pair = expected_wire(manifest.read_bytes(), request)
    output = checked.with_name('signed-model.json')
    if proposal:
        cmd = cli.pinned_command('prepare-mad2-model-proposal', tip) + ['--candidate', str(candidate)]
    else:
        cmd = cli.pinned_command('prepare-mad2-model-quorum', tip) + ['--manifest', str(manifest)]
    cmd += ['--request', str(checked), '--output-packet', str(output)]
    if journal is not None:
        result = journal(stage, cmd, request, tip, reviewed, output)
    else:
        require(getattr(cli, 'release', None) is None, 'first model payments require the original issuer journal')
        result = json.loads(subprocess.run(cmd, stdout=subprocess.PIPE, check=True).stdout)
    envelope = json.loads(output.read_bytes())
    txs = result.get('transactions')
    count = 2 if proposal else 1
    require(type(result.get('reviewDaa')) is int and result['reviewDaa'] == reviewed['reviewDaa']
            and type(result.get('deadlineExclusive')) is int and result['deadlineExclusive'] == end
            and result.get('point') == result.get('selectedParent') == reviewed['selectedParent'],
            'MAD2 model packet differs from reviewed parent or clock')
    require(isinstance(txs, list) and len(txs) == count
            and envelope == dict(genesis=TESTNET12_GENESIS, pinned_block=tip, source_parent=reviewed['selectedParent'],
                                 transactions=txs)
            and all(len(tx['inputs']) == 1 and tx['inputs'][0].get('signatureScript') for tx in txs),
            'MAD2 signed packet differs from reviewed transactions or branch')
    ids = result.get('transactionIds') if proposal else [result.get('transactionId')]
    require(isinstance(ids, list) and len(ids) == count
            and all(isinstance(i, str) and TXID.fullmatch(i) and int(i, 16) for i in ids) and len(set(ids)) == count,
            'missing or duplicate MAD2 model transaction IDs')
    if proposal:
        approved = pinned_candidate(candidate)
        require(result.get('proposalId') == request['proposalId'] and result.get('descriptor') == approved['descriptor']
                and type(result.get('generation')) is int and 0 <= result['generation'] < 2**64
                and bytes.fromhex(txs[1]['payload']) == TAGS['disclosure'] + bytes.fromhex(approved['programDisclosureHex']),
                'signed proposal differs from approved SmolLM2 disclosure')
    else:
        # Restore the existing single-transaction journal schema. The CLI
        # serializes a list for paid_submission::save even for a single vote.
        require('transaction' not in result and 'transactionIds' not in result, 'ambiguous MAD2 vote packet')
        result['transaction'], = result.pop('transactions')
    if expected_wire_pair is not None:
        require((result.get('decisionMarker'), txs[0]['payload']) == expected_wire_pair,
                'funded carrier differs from the three verified votes')
    marker = result.get('commitment' if proposal else 'decisionMarker')
    require(isinstance(marker, str) and TXID.fullmatch(marker) and int(marker, 16), 'missing MAD2 model marker')
    return result


def prepare(args, rpc):
    request = json.loads(args.request.read_text())
    history = json.loads(args.history.read_text()) if args.history else {}
    if args.stage == 'enrollment':
        stages, fees = ['enrollment'], [request]
    elif args.stage == 'proposal':
        require(request.get('measurementRef') is None, 'extra measurement outside approved proposal')
        # RC1 adds another signed disclosure fee for canonical work. This
        # journal only authorizes the proposal and the registered HEX64 opening.
        require(request.get('canonicalWork') is None, 'extra disclosure fee outside approved proposal')
        stages, fees = ['proposal','disclosure'], request['fees']
    else:
        op = request['operation']
        require(type(request['yes']) is bool and op['action'] == 'assemble' and len(op['votes']) == 3,
                'expected an explicit decision and three committee signatures')
        stages, fees = ['vote'], [op['funding']]
    require(len(stages) == len(fees), 'wrong number of fee sources')
    with fee_writer(args.db, preparing=True) as write:
        sources = {point(fund['point']) for fund in fees}
        if args.stage == 'enrollment':
            sources.add(CONSENT_FEE_INPUT)
        check_unreserved(args.db, stages, sources)
        return prepare_unreserved(args, rpc, request, history, stages, fees, write)


def prepare_unreserved(args, rpc, request, history, stages, fees, write, *, first_request=None):
    daa, template_parent, virtual = snapshot(rpc, args.parent, args.header, include_fee_clock=True)
    opening = proposal_authority = None
    if args.stage == 'vote':
        opening = verify_proposal(args, rpc)
        require(opening['selectedTip'] == template_parent and opening['proposalBlock'] == request['anchor']
                and opening['commitment'] == request['expectedCommitment'],
                'vote request differs from the selected funded proposal')
        proposal_authority = opening['authority']
    companions = (CONSENT_FEE_INPUT,) if args.stage == 'enrollment' else ()
    lock_clock = dict(expected_sink=template_parent, expected_virtual_daa=virtual)
    coins = spendable(rpc, fees, companions, **lock_clock)
    if companions:
        consent = coins.get(CONSENT_FEE_INPUT)
        require(consent is not None and consent['scriptPublicKey'] == SCRIPT
                and consent['amount'] == CONSENT_INPUT_SOMPI and consent['blockDaaScore'] < daa,
                'committee consent fee input is no longer a confirmed registrant coin')
    for stage, fund in zip(stages, fees):
        key = point(fund['point'])
        require(key in coins, 'fee input not confirmed in registrant UTXOs')
        entry = coins[key]
        require(entry['scriptPublicKey'] == SCRIPT and entry['amount'] == authorized_value(key, rpc, history, args.db)
                and entry['blockDaaScore'] < daa, 'fee input is not an authorized confirmed coin or change')
        cap = fund.get('fee_cap', LIMITS[stage])
        require(type(cap) is int and cap > 0, 'invalid requested fee limit')
        fund.update(output={'value':entry['amount'], 'scriptPublicKey':SCRIPT},
                    accepting_daa=entry['blockDaaScore'], fee_cap=min(cap, LIMITS[stage]))
    with TemporaryDirectory() as temp:
        directory = Path(temp).resolve(strict=True)
        manifest, candidate, checked = (directory/name for name in ('manifest.json','candidate.json','request.json'))
        freeze_file(args.manifest, MANIFEST_DIGESTS, manifest)
        freeze_file(args.candidate, (CANDIDATE,), candidate)
        if args.stage == 'vote':
            request['candidate'] = str(candidate)
        checked.write_text(json.dumps(request))
        override = getattr(args, 'override_params_file', None) is not None
        cli = EnrollmentCli(args, directory) if args.stage == 'enrollment' or override else None
        if override:
            reviewed = cli.review_parent(args, template_parent, manifest, rpc, daa, stage=args.stage,
                                         proposal_authority=proposal_authority)
        else:
            reviewed = review_admission(args, manifest, args.stage, rpc, daa, proposal_authority)
            if cli is not None:
                check_enrollment_window(reviewed, daa)
        for entry in coins.values():
            check_coin_maturity(entry, reviewed['daa'], reviewed['coinbaseSpendMaturityDaa'])
        if args.stage == 'enrollment':
            if first_request is not None:
                require(cli.first == first_request['stage'] and template_parent == first_request['tip']
                        and virtual == first_request['virtual'] and args.parent == first_request['parent']
                        and args.header == first_request['commitment'], 'issuer differs from four-peer review')
            if cli.first is not None:
                from copy import copy
                from testnet12_mad2_payments import PAYER, consent as sign_consent
                require(first_request is not None and not args.bond_consent_transaction
                        and request.get('payer_seed') == PAYER and request['fee_cap'] == LIMITS['enrollment']
                        and set(request) == {'point', 'output', 'accepting_daa', 'payer_seed', 'fee_cap'},
                        'first enrollment requires owner consents and the approved registrant fee grant')
                args = copy(args)
                args.bond_consent_transaction, args.consent_id = sign_consent(
                    cli, template_parent, manifest, first_request['owners'], coins[CONSENT_FEE_INPUT], reviewed, virtual, directory, rpc=rpc,
                    parents=args.enrollment_parents)
            result = funded_enrollment(args, rpc, template_parent, manifest, checked, reviewed, directory, cli,
                                       expected_virtual_daa=virtual)
        elif override:
            result = funded_model_packet(cli, args.stage, template_parent, manifest, candidate, checked, reviewed, request, opening)
        else:
            cmd = [str(args.builder.resolve()), COMMANDS[args.stage], *native_context(args),
                   str(candidate if args.stage == 'proposal' else manifest), str(checked)]
            result = json.loads(subprocess.run(cmd, stdout=subprocess.PIPE, check=True).stdout)
    require(result['selectedParent'] == args.parent, 'builder used another parent')
    if args.stage == 'vote':
        require(result.get('yes') is request['yes'] and result['anchor'] == request['anchor']
                and result['commitment'] == request['expectedCommitment'], 'aggregate differs from requested decision')
    if args.stage == 'proposal':
        ids, txs = result['transactionIds'], result['transactions']
    else:
        ids, txs = [result['transactionId']], [result['transaction']]
    require(len(stages) == len(txs) == len(ids), 'builder returned an unexpected transaction count')
    reservations = []
    for stage, fund, txid, tx in zip(stages, fees, ids, txs):
        source, change = payment(tx)
        require(source == point(fund['point']) and bytes.fromhex(tx['payload']).startswith(TAGS[stage]),
                'signed carrier differs from reviewed input or stage')
        actual = coins[source]['amount'] - change
        require(0 < actual <= fund['fee_cap'], 'signed carrier exceeds approved fee')
        reservations.append((stage,txid,source,actual))
    require(spendable(rpc, fees, companions, **lock_clock) == coins, 'funding changed during signing')
    latest_daa, latest, latest_virtual = snapshot(rpc, args.parent, args.header, include_fee_clock=True)
    require((latest_daa, latest) == (daa, template_parent), 'reviewed carriage child changed during signing')
    require(latest_virtual == virtual, 'virtual DAA changed during signing')
    result['templateParent'] = template_parent
    write(reservations, signed_transactions=dict(zip(ids, txs)), packet=result)
    return result


def signed_fields(value):
    """Ignore only RPC annotations when comparing the mined and reserved transactions."""
    if isinstance(value, dict):
        return {k: signed_fields(v) for k, v in value.items() if k != 'verboseData'}
    if isinstance(value, list):
        return [signed_fields(v) for v in value]
    return value


def verify_inclusion(rpc, digest, packet, ids, transactions, *, allow_later_parent=False):
    body = block(rpc, digest, True)
    require(body['header']['hash'] == digest and body['verboseData']['isChainBlock'] is True,
            'admission block is not on the selected branch')
    reviewed = packet['templateParent']
    parent = body['verboseData']['selectedParentHash']
    if parent != reviewed:
        require(allow_later_parent, 'enrollment block differs from the reviewed selected parent')
        # Proposal and vote submission recheck the signed terms at the current tip.
        # Establish that the actual inclusion extended the reviewed branch.
        branch = rpc.call('getVirtualChainFromBlock', dict(startHash=reviewed, includeAcceptedTransactionIds=False,
                                                           minConfirmationCount=None))
        added = branch['addedChainBlockHashes']
        require(not branch['removedChainBlockHashes'] and any(a == parent and b == digest for a, b in zip(added, added[1:])),
                'admission block does not descend from the reviewed selected parent')
    require(len(ids) == len(transactions) and len(set(ids)) == len(ids), 'invalid reserved carrier group')
    for txid, saved in zip(ids, transactions):
        matches = [tx for tx in body['transactions'] if tx['verboseData']['transactionId'] == txid]
        require(len(matches) == 1 and signed_fields(matches[0]) == signed_fields(saved),
                'mined carrier differs from reserved signed transaction')
    chain = rpc.call('getVirtualChainFromBlock', dict(startHash=digest, includeAcceptedTransactionIds=True,
                                                      minConfirmationCount=None))
    children = chain['addedChainBlockHashes']
    require(not chain['removedChainBlockHashes'] and children, 'admission carrier has no selected acceptance child')
    child = children[0]
    rows = [row for row in chain['acceptedTransactionIds'] if row['acceptingBlockHash'] == child]
    require(len(rows) == 1 and all(rows[0]['acceptedTransactionIds'].count(txid) == 1 for txid in ids),
            'reserved admission transactions were not accepted exactly once by the selected child')
    return body['header']['daaScore'], child


def _selected_admission_view(rpc):
    """Read the selected model. Current enrollment and frozen decision authority are distinct."""
    info = synced_dag_info(rpc)
    tip = info['sink']
    require(info['network'] == 'testnet-12' and rpc.call('getPalwNodeStatus')['genesisHash'] == TESTNET12_GENESIS,
            'expected public testnet-12')
    response = rpc.call('getPalwFenceSchedule', {'view':'mad2-admission', 'key':CLASS})
    require(response['available'] and response['found'], 'model admission view unavailable')
    report = json.loads(response['viewJson'])
    require(report.get('selectedBlock') == tip, 'admission differs from the selected tip')
    enrolled = report.get('authorityEnrolled')
    require((enrolled is True and isinstance(report.get('authority'), dict))
            or (enrolled is False and 'authority' in report and report['authority'] is None),
            'inconsistent current admission authority')
    return tip, report


def selected_admission(rpc):
    tip, report = _selected_admission_view(rpc)
    require(report['authorityEnrolled'] is True, 'committee not enrolled at the selected tip')
    return tip, report


def verify_enrollment(args, rpc, *, decision_yes=None):
    packet = lookup_packet(args.db, 'enrollment')
    require(decision_yes is None or type(decision_yes) is bool, 'invalid decision audit')
    tip, report = selected_admission(rpc) if decision_yes is None else _selected_admission_view(rpc)
    authority = report['authority']
    model = report.get('model') or {}
    if decision_yes is True:
        authority = model.get('effectiveAdmissionAuthority')
    elif decision_yes is False:
        authority = (model.get('latestDecision') or {}).get('authority')
    require(isinstance(authority, dict), 'missing frozen decision authority')
    require(authority.get('rosterMarker') == packet['rosterMarker'] and authority['policy'] == packet['policy']
            and authority['version'] == packet['version'],
            'selected admission authority differs from reviewed enrollment')
    digest = authority['block']
    ids, transactions = [packet['transactionId']], [packet['transaction']]
    support = packet.get('committeeConsent')
    if getattr(args, 'override_params_file', None) is not None:
        # The deployed profile requires two carriers. Legacy audits without
        # an override still support historical single-carrier enrollments.
        envelope = check_funded_enrollment(packet)
        companion = envelope['transactions'][1]
        source, change = payment(companion)
        require(source == CONSENT_FEE_INPUT and source not in ROOTS
                and companion['inputs'][0].get('signatureScript')
                and support['inputSompi'] == CONSENT_INPUT_SOMPI
                and 0 < CONSENT_INPUT_SOMPI - change == support['feeSompi'] <= CONSENT_FEE_CAP,
                'committee consent funding or change exceeds approved terms')
    if support is not None:
        envelope = packet['signedStage']
        ids.append(support['transactionId'])
        transactions = envelope['transactions']
        require(envelope['pinned_block'] == packet['templateParent'] and envelope['source_parent'] == packet['selectedParent']
                and envelope['genesis'] == TESTNET12_GENESIS and len(transactions) == 2
                and transactions[0] == packet['transaction']
                and bytes.fromhex(transactions[1]['payload']).startswith(b'MAD2BD01')
                and support['feeInput'] == point(transactions[1]['inputs'][0]['previousOutpoint'])
                and 0 < support['feeSompi'] == support['inputSompi'] - transactions[1]['outputs'][0]['value'],
                'separate committee carrier differs from the reserved enrollment')
    daa, accepting = verify_inclusion(rpc, digest, packet, ids, transactions)
    require(rpc.call('getBlockDagInfo')['sink'] == tip, 'selected tip changed during enrollment audit')
    return dict(selectedTip=tip, selectedDaa=report['selectedDaa'], enrollmentBlock=digest,
                enrollmentDaa=daa, enrollmentAcceptingBlock=accepting, transactionId=packet['transactionId'], policy=authority['policy'],
                version=authority['version'], rosterMarker=authority['rosterMarker'], separateCommitteeConsent=support)


def pinned_candidate(path):
    candidate_bytes = path.read_bytes()
    require(hashlib.sha256(candidate_bytes).hexdigest() == CANDIDATE, 'different approved SmolLM2 candidate')
    return json.loads(candidate_bytes)


def verify_candidate_opening(args, proposal, authority, opening):
    candidate = pinned_candidate(args.candidate)
    require(isinstance(opening, dict) and candidate['descriptor'] == opening.get('descriptor') == proposal['descriptor']
            and opening.get('artifactRoot') == INVENTORY and opening.get('generation') == proposal['generation'],
            'selected opening differs from the pinned SmolLM2 candidate')
    disclosure = bytes.fromhex(candidate['programDisclosureHex'])
    registration_ref = hashlib.sha3_512(
        b'MISAKA/MAD2/registered-hex64/v1' + bytes.fromhex(CLASS + INVENTORY + CONTAINER) + disclosure
    ).hexdigest()
    require(opening.get('registrationRef') == registration_ref
            and len(proposal['transactions']) == 2
            and bytes.fromhex(proposal['transactions'][1]['payload']) == TAGS['disclosure'] + disclosure,
            'selected registration or signed disclosure differs from approved SmolLM2 program')
    kernel = opening.get('kernelContract')
    require(isinstance(kernel, str) and TXID.fullmatch(kernel) and int(kernel, 16),
            'missing selected HEX64 kernel contract')
    # AdmissionProposal (MAD2PR02). Registered HEX64 fixes the Readout manifest,
    # final_norm and all 37 scales. This authorization excludes a measurement ref.
    readout = bytes.fromhex(CONTAINER) + b'\xff\xff' + bytes(37 * 64)
    terms = (bytes.fromhex(proposal['proposalId'] + CLASS + INVENTORY + registration_ref)
             + readout + bytes.fromhex(candidate['descriptor'] + kernel) + b'\x00'
             + bytes.fromhex(authority['policy'])
             + struct.pack('<QQQ', authority['version'], proposal['generation'], proposal['deadlineExclusive']))
    commitment = hashlib.sha3_512(b'MISAKA/private/MAD2/MODEL_ADMISSION/proposal/v2'
                                  + bytes.fromhex(authority['block'] + authority['rosterMarker']) + terms).hexdigest()
    require(bytes.fromhex(proposal['transactions'][0]['payload']) == TAGS['proposal'] + terms
            and commitment == proposal['commitment'], 'signed MAD2 opening differs from the selected kernel, roster or proposal commitment')
    return registration_ref, kernel


def verify_proposal(args, rpc):
    packet = lookup_packet(args.db, 'proposal')
    enrollment = lookup_packet(args.db, 'enrollment')
    return verify_proposal_packets(args, rpc, packet, enrollment)


def verify_proposal_packets(args, rpc, packet, enrollment):
    # The controller reads its original database. The remote issuer uses
    # its own retained signed output and the authenticated first authority.
    tip, report = selected_admission(rpc)
    authority = report['model'].get('pendingAdmissionAuthority')
    require(isinstance(authority, dict), 'missing frozen proposal authority')
    require(all(authority.get(field) == enrollment[field] for field in ('rosterMarker', 'policy', 'version')),
            'proposal committee differs from the funded enrollment')
    model = report['model']
    latest = model.get('latestProposal') or {}
    require(model['model'] == CLASS and model.get('stopped') is False and latest.get('state') == 'VOTING'
            and latest['generation'] == packet['generation']
            and max(report['selectedDaa'], report['nowDaa']) < latest['deadlineExclusive'] == packet['deadlineExclusive'],
            'funded SmolLM2 proposal is not open for voting')
    ids, transactions = packet['transactionIds'], packet['transactions']
    require(len(ids) == len(transactions) == 2 and all(
        bytes.fromhex(tx['payload']).startswith(TAGS[stage])
        for tx, stage in zip(transactions, ('proposal', 'disclosure'))), 'expected the signed proposal and disclosure')
    registration, kernel = verify_candidate_opening(args, packet, authority, model.get('pendingAdmissionOpening'))
    commitment = packet['commitment']
    anchor = latest['anchor']
    daa, child = verify_inclusion(rpc, anchor, packet, ids, transactions, allow_later_parent=True)
    require(rpc.call('getBlockDagInfo')['sink'] == tip, 'selected tip changed during proposal audit')
    return dict(selectedTip=tip, selectedDaa=report['selectedDaa'], proposalBlock=anchor, proposalDaa=daa,
                nowDaa=report['nowDaa'], authorityBlock=authority['block'],
                proposalAcceptingBlock=child, proposalTransactionIds=ids, commitment=commitment,
                descriptor=packet['descriptor'], registrationRef=registration, kernelContract=kernel,
                authority={k: authority[k] for k in ('rosterMarker', 'policy', 'version')},
                generation=latest['generation'], deadlineExclusive=latest['deadlineExclusive'],
                evidenceUntilExclusive=model.get('latestEvidenceUntilExclusive'))


def verify_vote(args, rpc):
    proposal, vote = (lookup_packet(args.db, stage) for stage in ('proposal', 'vote'))
    # Retrospective only. verify_vote_packets authenticates the frozen opening,
    # the selected decision and both original carriers even after a rotation.
    tip, report = _selected_admission_view(rpc)
    return verify_vote_packets(args, rpc, proposal, vote, tip, report)


def verify_vote_packets(args, rpc, proposal, vote, tip, report):
    model = report['model']
    require(model['model'] == CLASS and type(vote['yes']) is bool, 'invalid reserved SmolLM2 decision')
    anchor = vote['anchor']
    if vote['yes']:
        require(model.get('effectiveAdmissionYes') is True, 'no effective SmolLM2 YES at the selected tip')
        require(anchor == model['effectiveAdmissionAnchor'] and vote['decisionMarker'] == model.get('effectiveAdmissionMarker'),
                'effective admission differs from reserved proposal or vote')
        opening, decision = model['effectiveAdmissionOpening'], model['effectiveAdmissionBlock']
        authority = model.get('effectiveAdmissionAuthority')
        require(isinstance(authority, dict), 'missing frozen decision authority')
    else:
        latest = model.get('latestDecision') or {}
        status = model.get('latestProposal') or {}
        require(status.get('state') == 'REJECTED_BY_VOTE' and status.get('anchor') == anchor == latest.get('anchor')
                and latest.get('yes') is False and status.get('decisionBlock') == latest.get('block')
                and vote['decisionMarker'] == latest.get('marker') and isinstance(latest.get('authority'), dict),
                'selected negative decision differs from reserved vote')
        opening, decision, authority = latest['opening'], latest['block'], latest['authority']
    require(vote['commitment'] == proposal['commitment'], 'vote differs from the reserved proposal commitment')
    registration_ref, kernel = verify_candidate_opening(args, proposal, authority, opening)
    opening_daa, proposal_child = verify_inclusion(rpc, anchor, proposal, proposal['transactionIds'], proposal['transactions'], allow_later_parent=True)
    binding = model.get('containerBinding')
    require(model.get('registeredTirInventoryRoot') == INVENTORY and isinstance(binding, dict)
            and binding.get('containerRoot') == CONTAINER and type(binding.get('boundDaa')) is int
            and 0 <= binding['boundDaa'] <= opening_daa,
            'selected SmolLM2 inventory or container binding differs from the approved opening')
    decision_daa, vote_child = verify_inclusion(rpc, decision, vote, [vote['transactionId']], [vote['transaction']], allow_later_parent=True)
    require(opening_daa <= decision_daa < proposal['deadlineExclusive'] == vote['deadlineExclusive'],
            'accepted admission differs from the original deadline')
    require(rpc.call('getBlockDagInfo')['sink'] == tip, 'selected tip changed during admission audit')
    return dict(selectedTip=tip, selectedDaa=report['selectedDaa'], model=CLASS, descriptor=opening['descriptor'], registrationRef=registration_ref, kernelContract=kernel,
                registeredInventoryRoot=INVENTORY, containerBinding=binding,
                proposalBlock=anchor, proposalDaa=opening_daa, proposalAcceptingBlock=proposal_child, proposalTransactionIds=proposal['transactionIds'],
                decisionBlock=decision, decisionDaa=decision_daa, decisionAcceptingBlock=vote_child, voteTransactionId=vote['transactionId'],
                decisionMarker=vote['decisionMarker'], yes=vote['yes'], miningAuthorized=model['miningAuthorized'],
                burnPaused=model.get('burnPaused'), marketExists=model.get('marketExists'), marketMigrationPending=model.get('marketMigrationPending'),
                marketMigrationWaitingClaim=model.get('marketMigrationWaitingClaim'),
                allocation=model['selectedEpochAllocation'], selectedAllocationEpoch=model.get('selectedAllocationEpoch'),
                nextAllocationBoundaryDaa=model.get('nextAllocationBoundaryDaa'))


def verify_assignment(args, rpc):
    """Join the first registrant assignment and actual model allocation to the audited YES."""
    decision = verify_vote(args, rpc)
    require(decision['yes'] is True, 'a rejected proposal has no first assignment')
    tip = decision['selectedTip']
    response = rpc.call('getPalwFenceSchedule', dict(view='capital-assignment', key=REGISTRANT_BOND))
    require(response.get('available') is True and response.get('found') is True, 'capital assignment view unavailable')
    row = json.loads(response['viewJson'])
    require(row['tipBlock'] == tip and row['bond'] == REGISTRANT_BOND and row['bondActive'] is True
            and row['fence']['status'] == 'active', 'assignment differs from selected active bond or policy')
    amount = args.assignment_sompi
    require(type(amount) is int and 0 < amount < 2**64, 'expected positive assignment in sompi')
    expected = [dict(model=CLASS, amountSompi=amount)]
    require(row['assigned'] is True and type(row['sequence']) is int and row['sequence'] == 1,
            'first registrant assignment missing or superseded')
    if row['pending'] is None:
        require(row['effective'] == expected, 'different effective model assignment')
        phase = 'effective'
    else:
        require(row['pending'] == expected and row['effective'] == [], 'different pending model assignment')
        phase = 'pending'
    allocation = decision['allocation']
    require(allocation is None or (type(decision['selectedAllocationEpoch']) is int
            and allocation['epoch'] == decision['selectedAllocationEpoch']), 'allocation differs from selected epoch')
    require(rpc.call('getBlockDagInfo')['sink'] == tip, 'selected tip changed during assignment audit')
    return dict(**decision, registrantBond=REGISTRANT_BOND, assignmentSompi=amount, assignmentPhase=phase,
                pendingPromotionEpoch=row.get('pendingPromotionEpoch'), pendingPromotionDaa=row.get('pendingPromotionDaa'))


def verify_budget(args, rpc):
    """Reconcile all five accepted fees and the permitted change ancestry at one selected tip."""
    if getattr(args, 'override_params_file', None) is not None:
        return override_audit(args, rpc, budget=True)
    return _verify_budget(args, rpc, verify_binding(args, rpc))


def _verify_budget(args, rpc, binding, guard=None, *, review_daa=None):
    vote = verify_vote(args, rpc)
    if guard:
        guard()
    enrollment = verify_enrollment(args, rpc, decision_yes=vote['yes'])
    if guard:
        guard()
    tip = binding['selectedTip']
    require(tip == enrollment['selectedTip'] == vote['selectedTip'], 'different selected tips in fee audit')
    if guard is not None:
        require(type(review_daa) is int and all(type(row.get('selectedDaa')) is int
                and row['selectedDaa'] == review_daa for row in (vote, enrollment)),
                'different selected DAA in profile fee audit')
        bound = vote['containerBinding']['boundDaa']
        require(type(bound) is int and bound == binding['acceptingDaa'],
                'different binding acceptance in profile fee audit')
    ids = [binding['transactionId'], enrollment['transactionId'], *vote['proposalTransactionIds'], vote['voteTransactionId']]
    if guard is not None:
        require(enrollment['separateCommitteeConsent']['transactionId'] not in ids,
                'committee consent overlaps model fees')
    stages = ('binding', 'enrollment', 'proposal', 'disclosure', 'vote')
    require(len(ids) == len(stages) == len(set(ids)), 'expected five distinct accepted transactions')
    # The component audits matched these transactions against their mined bodies.
    # Reconstruct change from the two approved root coins in execution order.
    mined = {}
    for digest in dict.fromkeys((enrollment['enrollmentBlock'], vote['proposalBlock'], vote['decisionBlock'])):
        body = block(rpc, digest, True)
        require(body['header']['hash'] == digest, 'different block returned during fee audit')
        for tx in body['transactions']:
            txid = tx['verboseData']['transactionId']
            if txid in ids[1:]:
                require(txid not in mined, 'duplicate admission carrier in fee audit')
                mined[txid] = tx
    available = dict(ROOTS)
    rows = []
    for stage, txid in zip(stages, ids):
        saved = lookup(args.db, stage)
        if stage == 'binding':
            source, change = binding['feeInput'], binding['changeSompi']
        else:
            require(txid in mined, 'accepted admission carrier missing from fee audit')
            source, change = payment(mined[txid])
        require(saved['txid'] == txid and saved['outpoint'] == source and source in available,
                'accepted fee input differs from authorized unspent ancestry')
        fee = available.pop(source) - change
        require(0 < fee == saved['fee'] <= LIMITS[stage], 'accepted fee differs from its reservation or exceeds cap')
        available[txid + ':0'] = change
        rows.append(dict(stage=stage, transactionId=txid, feeInput=source, changeSompi=change, feeSompi=fee))
    total = sum(row['feeSompi'] for row in rows)
    require(total == sum(ROOTS.values()) - sum(available.values()) and total <= TOTAL, 'combined admission fee mismatch')
    require(rpc.call('getBlockDagInfo')['sink'] == tip, 'selected tip changed during combined fee audit')
    return dict(selectedTip=tip, transactions=rows, totalFeeSompi=total, authorizedCapSompi=TOTAL,
                remainingBudgetSompi=TOTAL-total, separateCommitteeConsent=enrollment.get('separateCommitteeConsent'))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('stage', choices=['verify-assignment', 'verify-budget', 'verify-binding', 'verify-enrollment', 'verify-proposal', 'verify-vote', 'review-binding', *COMMANDS])
    for flag in ('builder','config','carriage','manifest'):
        parser.add_argument('--'+flag, type=Path)
    parser.add_argument('--request', type=Path)
    parser.add_argument('--cli', type=Path, help='reviewed Linux misaka CLI for public MAD2 carriers')
    parser.add_argument('--override-params-file', type=Path, help='same JSON override as the running node for binding review, fee audit or MAD2 preparation')
    parser.add_argument('--borsh-port', type=int, help='loopback wRPC Borsh port for the same node')
    parser.add_argument('--bond-consent-transaction', type=Path, help='separately authorized, already signed committee carrier')
    parser.add_argument('--mad2-release', type=Path, help='independently verified JSON SHA256 pins for the integrated Testnet12 executables')
    parser.add_argument('--db', type=Path)
    parser.add_argument('--assignment-sompi', type=int)
    parser.add_argument('--fee-outpoint')
    parser.add_argument('--accepting-block')
    parser.add_argument('--carrier-block')
    parser.add_argument('--candidate', type=Path, default=Path(__file__).resolve().parents[2] /
                        'docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json')
    parser.add_argument('--history', type=Path)
    for flag in ('parent','state-root','header'):
        parser.add_argument('--'+flag)
    parser.add_argument('--rpc-port', type=int, default=26314)
    args = parser.parse_args()
    if args.override_params_file is not None and args.stage not in ('review-binding', 'verify-binding', 'verify-budget', *COMMANDS):
        parser.error('--override-params-file is only supported for binding review, fee audit and MAD2 preparation')
    if args.stage in ('verify-enrollment', 'verify-proposal', 'verify-vote', 'verify-assignment'):
        if args.stage == 'verify-assignment' and not args.assignment_sompi:
            parser.error('verify-assignment requires the expected --assignment-sompi')
        if not args.db:
            parser.error(f'{args.stage} requires the fee reservation database')
        rpc = WsRpc(port=args.rpc_port)
        try:
            audit = {'verify-enrollment': verify_enrollment, 'verify-proposal': verify_proposal, 'verify-vote': verify_vote,
                     'verify-assignment': verify_assignment}[args.stage]
            print(json.dumps(audit(args, rpc)))
        finally:
            rpc.close()
        return
    if not all((args.carriage, args.manifest, args.parent, args.state_root, args.header)):
        parser.error('preparation requires carriage, manifest, parent, state-root and header')
    if args.mad2_release and not args.override_params_file:
        parser.error('--mad2-release requires a reviewed FirstEnrollmentV1 profile')
    if args.override_params_file is None and not (args.builder and args.config):
        parser.error('fixture review requires builder and config')
    if args.stage == 'review-binding':
        if not args.fee_outpoint or args.request or args.db:
            parser.error('review-binding takes --fee-outpoint and reads no request or fee database')
    elif args.stage in ('verify-binding', 'verify-budget'):
        if not all((args.db, args.accepting_block, args.carrier_block)):
            parser.error(f'{args.stage} requires --db, --accepting-block and --carrier-block')
        if args.override_params_file is not None and not (args.cli and args.borsh_port):
            parser.error('override audit requires --cli and --borsh-port')
    elif not args.request or not args.db or args.fee_outpoint:
        parser.error('carrier preparation requires --request and --db')
    rpc = WsRpc(port=args.rpc_port)
    try:
        action = {'review-binding': binding_preflight, 'verify-binding': verify_binding, 'verify-budget': verify_budget}.get(args.stage, prepare)
        print(json.dumps(action(args, rpc)))
    finally:
        rpc.close()


if __name__ == '__main__':
    main()

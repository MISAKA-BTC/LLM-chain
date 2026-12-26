"""Read-only RFC-0006 §9.4 isolated evidence review. Never grants public acceptance."""
import argparse
from hashlib import sha256, blake2b, sha3_512
import json
from pathlib import Path
import re
import struct

from testnet12_public_fence_preflight import require, unique_object
import testnet12_tb1_isolated_publication as pub
import testnet12_tb1_isolated_rules as isolated_rules
from testnet12_tb1_isolated_holders import (roster, inspect_reserved_float, continuation_requests,
                                            check_316_horizon, trial_316_actions, trial_booking_budget, PLAN_START, PLAN_LEN, KEY_WIDTH, BOND_START)

tb = pub.tb
u = tb.uint
LIFECYCLE = '4b' + '00'*19


class Missing(Exception):
    pass


def need(ok, message):
    if not ok:
        raise Missing(message)


def digest(value, length=128):
    require(isinstance(value, str) and re.fullmatch('[0-9a-f]{%d}' % length, value)
            and value.strip('0'), 'invalid digest')
    return value


def json_bytes(raw):
    def reject(_):
        raise ValueError('noninteger value')
    return json.loads(raw, object_pairs_hook=unique_object, parse_float=reject, parse_constant=reject)


def pinned(root, ref):
    tb.fields(ref, 'file sha256')
    name = Path(ref['file'])
    require(not name.is_absolute() and '..' not in name.parts, 'invalid evidence path')
    path = (root/name).resolve()
    require(path.is_relative_to(root), 'escaped evidence directory')
    if not path.exists():
        raise Missing('missing evidence file')
    require(path.is_file() and path.suffix not in ('.key', '.seed'), 'expected public evidence file')
    raw = path.read_bytes()
    require(sha256(raw).hexdigest() == digest(ref['sha256'], 64), 'file digest mismatch')
    return raw


def evidence(root, ref):
    row = json_bytes(pinned(root, ref))
    require(type(row) is dict and not any(row.get(k) for k in ('synthetic', 'fixture', 'manual', 'simulated')),
            'not a native capture')
    return row


def point(out):
    return digest(out['transactionId']), u(out['index'], 32)


class Selected:
    """Index a contiguous getBlock history and the separate selected acceptance stream."""
    def __init__(self, view):
        self.blocks, self.cuts, self.transactions, self.accepted, self.spent = {}, {}, {}, {}, {}
        previous = None
        for block in view['blocks']:
            hdr, meta = block['header'], block['verboseData']
            key = digest(hdr['hash'])
            blue, daa = u(hdr['blueScore']), u(hdr['daaScore'])
            require(meta['isChainBlock'] is True and meta['hash'] == key and key not in self.blocks,
                    'duplicate or nonselected block')
            if previous:
                require(meta['selectedParentHash'] == previous['hash'] and blue > previous['blueScore']
                        and daa >= previous['daaScore'], 'selected chain gap or clock reversal')
            self.blocks[key] = block
            self.cuts[blue] = key
            previous = hdr
            for tid, tx in zip(meta['transactionIds'][1:], block['transactions'][1:], strict=True):
                require(digest(tid) == tx['verboseData']['transactionId'] and tid not in self.transactions,
                        'duplicate or mismatched body')
                self.transactions[tid] = (key, tx)
        need(previous, 'no selected history')
        seen = set()
        for group in view['acceptedTransactionIds']:
            accepting = digest(group['acceptingBlockHash'])
            require(accepting in self.blocks and accepting not in seen, 'acceptance off branch or repeated')
            seen.add(accepting)
            for tid in group['acceptedTransactionIds']:
                require(digest(tid) not in self.accepted, 'duplicate accepted transaction')
                self.accepted[tid] = accepting
                if tid not in self.transactions:
                    continue  # coinbase or merged transaction, never evidence for a selected carrier
                owner, tx = self.transactions[tid]
                require(self.blocks[accepting]['verboseData']['selectedParentHash'] == owner,
                        'carrier not accepted by its direct selected child')
                for entry in tx['inputs']:
                    key = point(entry['previousOutpoint'])
                    require(key not in self.spent, 'accepted double spend')
                    self.spent[key] = tid
        need(set(self.blocks) - {next(iter(self.blocks))} <= seen, 'incomplete acceptance scan')

    def header(self, key):
        need(key in self.blocks, 'missing selected block')
        return self.blocks[key]['header']

    def blue(self, key):
        return self.header(key)['blueScore']

    def transaction_count(self, block):
        return len(self.blocks[block]['transactions'])

    def daa(self, key):
        return self.header(key)['daaScore']

    def carrier(self, tid, block=None, *, through=None):
        need(tid in self.accepted and tid in self.transactions, 'missing selected body or acceptance')
        if through is not None:
            need(self.blue(self.accepted[tid]) <= self.blue(through), 'acceptance after observation')
        key, tx = self.transactions[tid]
        require(tx['subnetworkId'] == LIFECYCLE and (block is None or block == key), 'wrong lifecycle carrier')
        return key, bytes.fromhex(tx['payload'])


def check_selected_ledger(view):
    """Recheck the recorded RPC bodies and acceptance pages without relying on the capture process."""
    import testnet12_selected_carrier as carrier
    blocks, groups = view['blocks'], view['acceptedTransactionIds']
    need(len(blocks) == len(groups)+1, 'incomplete selected acceptance history')
    for i, block in enumerate(blocks):
        header, meta, txs = block['header'], block['verboseData'], block['transactions']
        require(txs and txs[0]['subnetworkId'] == '01'+'00'*19
                and meta['transactionIds'] == [t['verboseData']['transactionId'] for t in txs]
                and carrier.verify_body(block, header['hash'], meta['transactionIds'][0], txs[0]['verboseData']['hash']),
                'different selected body')
        if i:
            group = groups[i-1]
            require(group['acceptingBlockHash'] == header['hash']
                    and carrier.chained(blocks[i-1]['header']['acceptedIdMerkleRoot'], group['acceptedTransactionIds'])
                    == header['acceptedIdMerkleRoot'], 'different selected acceptance commitment')


def check_votes(raw):
    require(len(raw) == 408+3*4628 and raw[:8] == b'TB1HCR01', 'invalid predecessor certificate')
    votes = [raw[i:i+4628] for i in range(408, len(raw), 4628)]
    seats = [v[0] for v in votes]
    require(seats == sorted(set(seats)) and max(seats) < 4 and all(any(v[1:]) for v in votes),
            'missing or duplicate predecessor vote')


def check_batch(raw, round_ref):
    require(raw[:8] == b'TB1REL03', 'unexpected release suite')
    n, = struct.unpack_from('>I', raw, 8)
    require(3 <= n <= 4, 'release quorum')
    offset, holders = 12, set()
    for _ in range(n):
        size, = struct.unpack_from('>I', raw, offset)
        offset += 4
        message = raw[offset:offset+size]
        require(message[:4] == struct.pack('>I', 64) and message[4:68].hex() == round_ref, 'different release round')
        seat, shares = struct.unpack_from('>II', message, 196)
        require(seat < 4 and seat not in holders and 3 <= shares <= 4 and size == 204+70*shares,
                'duplicate holder or different release geometry')
        slots = [struct.unpack_from('>I', message, 204+70*i)[0] for i in range(shares)]
        require(slots == sorted(set(slots)) and max(slots) < 4, 'duplicate release share')
        if holders:
            require(context == message[68:196], 'different release context')
        else:
            context = message[68:196]
        holders.add(seat)
        offset += size
        require(any(raw[offset:offset+4627]), 'missing release signature')
        offset += 4627
    require(offset == len(raw), 'truncated release or trailing bytes')


def ready_payments(chain, proposal, ready, through, paid):
    """Match the reported seats across all selected carriers, independent of block grouping."""
    purpose = ready['purpose']
    window = proposal['rounds'][purpose]
    lower, upper = window['vssAndFreezeBlue'][3:5]
    limit = window['releaseFromDaa']
    if purpose != 'ROLE':
        limit = min(limit, proposal['rounds']['EXEC']['releaseFromDaa'])
    expected = {(dealer['dealer'], seat): dealer['vssEnd']
                for dealer in ready['dealers'] for seat in dealer['readyHolders']}
    prefix = (b'TB1RDY03' + struct.pack('>I', 64)).hex() + ready['roundRef']
    seen = {}
    for tid, (block, tx) in chain.transactions.items():
        if tx['subnetworkId'] != LIFECYCLE or not tx['payload'].startswith(prefix) or tid not in chain.accepted:
            continue
        _, raw = chain.carrier(tid, through=through)
        require(len(raw) == 212+4627 and any(raw[212:]) and lower < chain.blue(block) <= upper
                and chain.daa(block) < limit, 'invalid Ready packet or original window')
        pair = struct.unpack_from('>II', raw, 76)
        require(pair in expected and pair not in seen and tid not in paid, 'unexpected or duplicate Ready payment')
        end = expected[pair]
        require(raw[84:148].hex() == end['transcriptRoot'] and raw[148:212].hex() == end['anchor'],
                'different selected Ready transcript or anchor')
        seen[pair] = tid
    need(seen.keys() == expected.keys(), 'missing selected Ready payment')
    paid.update(seen.values())
    return {tid: proposal['seats'][seat]['index'] for (_, seat), tid in seen.items()}


def role_freeze(chain, close, ready_cut, terms, release, through, paid):
    candidates = [tid for tid in chain.blocks[close]['verboseData']['transactionIds'][1:]
                  if chain.transactions[tid][1]['payload'].startswith(b'TB1CRF01'.hex())]
    need(candidates, 'missing ROLE freeze')
    require(len(candidates) == 1 and candidates[0] not in paid, 'ambiguous ROLE freeze')
    tid = candidates[0]
    _, raw = chain.carrier(tid, close, through=through)
    require(raw == b'TB1CRF01'+bytes.fromhex(ready_cut)+terms and chain.daa(close) < release,
            'wrong ROLE freeze cut, terms or deadline')
    paid.add(tid)
    return tid


def sponsor(generation, seats, stage):
    """Mirror joint_payer::continued. Blue and retries never rotate the sponsor."""
    number = u(generation['generation'])
    require(number > 0 and len(seats) == 4 and 0 <= stage < 4, 'invalid continuation sponsorship')
    return seats[(number-1+stage) % 4]


def publication(chain, proposal, observations, purpose, paid, role_terms):
    ready = [row['ready'][purpose] for row in observations]
    first = observations[0]
    generation = first['committee']['currentGeneration']
    selected = ready[0]['selectedTip']
    checked = pub._check_ready(ready[:4], generation, proposal, purpose, selected, chain.cuts)
    require(checked['dealerQuorumMet'] and chain.blue(generation['startBlock']) <= chain.blue(ready[0]['readyCut']) <= chain.blue(selected)
            <= chain.blue(first['committee']['selectedTip']),
            'no selected Ready quorum')
    tip = first['committee']['selectedTip']
    # The selected child accepting each payment must already be visible
    # in that purpose's Ready snapshot, even if the committee is read later.
    payers = ready_payments(chain, proposal, ready[0], selected, paid)
    seats = [s['index'] for s in proposal['seats']]
    if purpose != 'ROLE':
        pub.check_retained_round(first['joint'][purpose.lower()], ready[0])
    txid, batch_id = (digest(first['publications'][purpose][k]) for k in ('reference', 'batch'))
    require(not {txid, batch_id} & paid and txid != batch_id, 'carrier reused')
    ref_block, wire = chain.carrier(txid, through=tip)
    batch_block, batch = chain.carrier(batch_id, through=tip)
    check_batch(batch, ready[0]['roundRef'])
    tag = {'EXEC': b'TB1CRT01', 'PANEL': b'TB1PCF01', 'ROLE': b'TB1CRA01'}[purpose]
    window = proposal['rounds'][purpose]
    close = chain.cuts[window['vssAndFreezeBlue'][5]]
    source = ready[0]['readyCut'] if purpose == 'ROLE' else close
    require(wire == tag + bytes.fromhex(source+batch_block) and chain.blue(close) < chain.blue(batch_block)
            < chain.blue(ref_block) <= chain.blue(first['committee']['selectedTip'])
            and window['releaseFromDaa'] <= chain.daa(batch_block)
            and chain.daa(ref_block) < window['deadlineExclusiveDaa'], 'wrong release reference or original deadline')
    if purpose == 'ROLE':
        freeze = role_freeze(chain, close, source, role_terms, window['releaseFromDaa'], batch_block, paid)
        payers[freeze] = sponsor(generation, seats, 0)
        require(generation['successor']['resultBlock'] == ref_block, 'different ROLE result')
    payers[batch_id] = sponsor(generation, seats, 2)
    payers[txid] = sponsor(generation, seats, 3)
    paid.update((txid, batch_id))
    return payers


def ordered_generation(chain, row):
    records = row['records']
    need(len(records) >= 6, 'missing successor keys, certificate or start')
    require(len(records) == 6, 'ambiguous successor records')
    # Seat order and inclusion order can differ. Only sort the four key
    # records, by their actual selected positions, never the two controls.
    return dict(row, records=sorted(records[:4], key=lambda r: chain.blue(r['selectedBlock'])) + records[4:])


def successor(chain, manifest, installed, current, previous, records, paid, previous_tip, tip, *, accepted_at=None):
    for i, record in enumerate(records):
        tid = digest(record['txid'])
        through = previous_tip if i < 5 else tip
        if i == 4 and record['selectedBlock'] == previous_tip:
            # WaitingForService can end at the very child that accepts the
            # certificate. Selected requires that exact parent/child edge.
            through = current['startBlock']
        block, payload = chain.carrier(tid, record['selectedBlock'], through=through)
        if i == 4 and accepted_at is not None:
            child = chain.accepted[tid]
            require(accepted_at['sink'] == child and accepted_at['parent'] == block
                    and u(accepted_at['blue']) == chain.blue(child) and u(accepted_at['daa']) == chain.daa(child)
                    and u(accepted_at['transactions']) == chain.transaction_count(child),
                    'different certificate acceptance point')
        require(tid not in paid and payload.hex() == record['payload'] and record['blue'] == chain.blue(block)
                and record['daa'] == chain.daa(block), 'changed handover or duplicate payment')
        paid.add(tid)
    proposal = pub.successor_proposal(manifest, installed, current, dict(predecessor=previous, records=records))
    info = previous['successor']
    require(info['authority'] == current['authority'] and info['certificateBlock'] == records[-2]['selectedBlock']
            and chain.blue(info['resultBlock']) < records[0]['blue'] and records[-2]['daa'] < info['serviceFromDaa']
            and info['serviceUntilExclusive'] <= u(info['evidenceUntilExclusive']), 'wrong predecessor authority or service')
    cert = bytes.fromhex(records[-2]['payload'])
    check_votes(cert)
    require(struct.unpack_from('<QQ', cert, 392) == (0, info['serviceUntilExclusive']-info['serviceFromDaa'])
            and cert[328:392] == bytes(64), 'wrong rolling stride or future ROLE policy')
    rules = installed['tb1Generation']['rules']
    start = info['serviceFromDaa']
    shift = None
    for i, name in enumerate(pub.PURPOSES):
        row = proposal['rounds'][name]
        for blue, delta in zip(row['vssAndFreezeBlue'], rules['blue_after_result'][i], strict=True):
            offset = blue-chain.blue(info['resultBlock'])-delta
            if shift is None:
                shift = offset
            require(shift == offset and 0 <= shift <= rules['max_shift'], 'unauthorized Blue shift')
        require([row['releaseFromDaa'], row['deadlineExclusiveDaa']] ==
                [start+n for n in rules['daa_after_start'][i]], 'changed generation DAA')
    return proposal


def same_observation(a, b):
    """Compare JSON types as well as values without serializing an entire ledger."""
    if a is b:
        return True
    if type(a) is not type(b):
        return False  # False is not seat 0, nor True seat 1.
    if isinstance(a, dict):
        return a.keys() == b.keys() and all(same_observation(v, b[k]) for k, v in a.items())
    if isinstance(a, list):
        return len(a) == len(b) and all(same_observation(x, y) for x, y in zip(a, b))
    return a == b


def generations(manifest, installed, initial, observers):
    need(len(observers) == 8, 'need eight observers')
    view = observers[0]['ledger']
    chain = Selected(view)
    peers = set()
    for observer in observers:
        pin = observer['status']
        peer = observer['info']['p2pId']
        require(isinstance(peer, str) and peer and peer not in peers and observer['info']['isSynced'] is True
                and pin['genesisHash'] == installed['genesis'] and pin['importSessionAvailable'] is True
                and pin['pruningImportStable'] is True and observer['dag']['sink'] == next(reversed(chain.blocks))
                and pin['consensusParamsId'] == installed['consensusParamsId']
                and pin['consensusScheduleId'] == installed['consensusScheduleId'], 'different or unstable observer')
        peers.add(peer)
        require(same_observation(observer['ledger'], view), 'different selected ledger on observer')
        need(len(observer['generations']) >= 6, 'missing generations 1 through 6')
    check_selected_ledger(view)
    plan = manifest[PLAN_START:PLAN_START+PLAN_LEN]
    old_release, = struct.unpack_from('<Q', plan, 64+4*KEY_WIDTH+48)
    require(tb.hash_bytes('MISAKA/private/TB1/isolated-bootstrap/v1', plan).hex() == installed['predecessorPlan'],
            'wrong initial plan')
    body = tb.body_for(initial, old_release, genesis=installed['genesis'], predecessor=installed['predecessorPlan'])
    origin = tb.hash_bytes(tb.COMMON_RECOVERY_CONTEXT, body).hex()
    rules = installed['tb1Generation']
    require(isolated_rules.isolated_id(rules['rules']) == rules['id'] and rules['rules']['genesis'] == installed['genesis']
            and rules['rules']['activation_daa'] <= initial['validFromDaa'], 'wrong generation policy')
    previous, assignments, authorities, paid, trace = None, set(), set(), set(), []
    for index in range(6):
        rows = [o['generations'][index] for o in observers]
        if index:
            rows = [ordered_generation(chain, entry) for entry in rows]
        row = rows[0]
        require(all(same_observation(r, row) for r in rows[1:]), 'different generation records')
        committee = row['committee']
        current = committee['currentGeneration']
        assignment = digest(current['assignment'])
        tip = committee['selectedTip']
        require(committee['network'] == 'devnet-1' and committee['timingInput'] == 'verified_plan'
                and committee['tb1BootstrapPlanId'] == installed['predecessorPlan']
                and u(committee['selectedTipBlueScore']) == chain.blue(tip) and u(committee['nowDaa']) == chain.daa(tip)
                and u(current['generation']) == index+1 and u(current['keysRegistered']) == 4
                and assignment not in assignments and digest(current['authority']) not in authorities
                and chain.blue(current['startBlock']) <= chain.blue(tip), 'different generation or repeated start')
        if previous:
            last = previous['successor']
            nxt = current.get('successor')
            need(nxt, 'successor selection not yet observed')
            span = last['serviceUntilExclusive']-last['serviceFromDaa']
            require(span > 0 and nxt['serviceFromDaa'] == last['serviceUntilExclusive']
                    and nxt['serviceUntilExclusive'] == last['serviceUntilExclusive']+span
                    and nxt['evidenceUntilExclusive'] == last['evidenceUntilExclusive']+span,
                    'original service or evidence horizon changed')
        else:
            nxt = current.get('successor')
            need(nxt, 'first successor selection not observed')
        role = bytes.fromhex(initial['suite']+rules['id']) + struct.pack(
            '<4QI', nxt['serviceFromDaa'], nxt['serviceUntilExclusive'], nxt['evidenceUntilExclusive'],
            initial['exposureSompi'], initial['maxCandidates'])
        if previous is None:
            require(initial['serviceUntilExclusive'] == nxt['serviceFromDaa']
                    and initial['rounds']['ROLE']['freezePolicy'] == tb.hash_bytes(
                        'MISAKA/TB1/common-role/terms/v1', role).hex(), 'wrong initial ROLE commitment')
        assignments.add(assignment)
        authorities.add(current['authority'])
        if previous is None:
            require(assignment == origin, 'different initial assignment')
            proposal = initial
        else:
            proposal = successor(chain, manifest, installed, current, previous, row['records'], paid, trace[-1]['tip'], tip,
                                 accepted_at=trace[-1]['acceptedAt'])
        require(current['roleDeadlineExclusiveDaa'] == proposal['rounds']['ROLE']['deadlineExclusiveDaa'],
                'changed ROLE deadline')
        if index == 5:
            require(current['stage'] in ('AwaitingSuccessorKeys', 'AwaitingCertificate', 'WaitingForService')
                    and chain.daa(tip) < current['roleDeadlineExclusiveDaa'], 'seventh generation blocked')
        seats = [s['index'] for s in proposal['seats']]
        expected, _ = roster(manifest, installed, dict.fromkeys(seats))
        require(sorted(proposal['seats'], key=lambda s:s['operator']) == expected, 'foreign seat')
        joint = row['joint']
        jid = digest(row['jointTxid'])
        chain.carrier(jid, joint['block'], through=tip)
        require(jid not in paid, 'joint payment reused')
        pub.check_joint_body(chain.blocks[joint['block']], joint, current, proposal, jid)
        paid.add(jid)
        payers = {jid: sponsor(current, seats, 0)}
        for purpose in pub.PURPOSES:
            payers.update(publication(chain, proposal, rows, purpose, paid, role))
        if previous:
            # Both controls spend against the predecessor assignment. The
            # activation is funded by an incoming seat, unlike the certificate.
            parent = trace[-1]
            cert, start = row['records'][-2:]
            parent['payers'][cert['txid']] = sponsor(previous, parent['seats'], 2)
            parent['payers'][start['txid']] = sponsor(previous, seats, 1)
            require(chain.blue(trace[-1]['tip']) < chain.blue(current['startBlock']), 'overlapping generations')
        keys = {} if not previous else {
            seats[bytes.fromhex(r['payload'])[268]]: r['txid'] for r in row['records'][:4]}
        result = previous['successor']['resultBlock'] if previous else current['startBlock']
        trace.append(dict(assignment=assignment, seats=seats, start=current['startBlock'], tip=tip,
                          result=result, keys=keys, joint=jid, payers=payers, acceptedAt=row.get('acceptedAt')))
        if index == 5:
            # Preparation is visible only after a selected ROLE result and at least one actual key.
            next_duty = current.get('successor')
            need(next_duty and u(next_duty['keysRegistered']) > 0, 'no seventh generation preparation')
            require(1 <= next_duty['keysRegistered'] <= 4 and digest(next_duty['assignment']) not in assignments, 'reused seventh assignment')
            require((current['stage'] == 'AwaitingSuccessorKeys') == (next_duty['keysRegistered'] < 4)
                    and (current['stage'] == 'WaitingForService') == ('authority' in next_duty)
                    and ('authority' in next_duty) == ('certificateBlock' in next_duty)
                    and 'refusal' not in next_duty, 'inconsistent seventh generation stage')
            key = digest(row['nextKeyTxid'])
            at, raw = chain.carrier(key)
            require(chain.daa(at) < min(current['roleDeadlineExclusiveDaa'], next_duty['serviceFromDaa'])
                    and chain.blue(chain.accepted[key]) <= chain.blue(tip), 'late or unobserved seventh key')
            require(key not in paid and len(raw) == 33964 and raw.startswith(b'TB1KEY02')
                    and raw[72:136].hex() == next_duty['assignment'] and raw[268] < 4
                    and raw[200:264].hex() == installed['premineTxid']
                    and chain.blue(next_duty['resultBlock']) < chain.blue(at) <= chain.blue(tip),
                    'wrong seventh key')
            bond = struct.unpack_from('<I', raw, 264)[0]
            require(bond < 8, 'out-of-roster seventh key')
            offset = BOND_START+(bond*2+1)*KEY_WIDTH
            operator = manifest[offset:offset+KEY_WIDTH]
            require(blake2b(struct.pack('<Q', KEY_WIDTH)+operator, key=b'misaka-palw/state-v2/operator-id/v1').digest()
                    == raw[136:200], 'seventh operator not enrolled')
            trace[-1]['nextKey'] = (key, bond,
                                     next_duty['assignment'], next_duty['resultBlock'])
            paid.add(key)
        previous = current
    need(any(set(r['seats'])-set(trace[0]['seats']) for r in trace[1:]), 'no reserve candidate selected yet')
    return chain, trace, paid


def mandate(holder, genesis):
    signed = holder['continuation']
    terms, parent = signed['terms'], holder['parent']['terms']
    for obj in (signed, holder['parent']):
        digest(obj['signature_hex'], 9254)
        digest(obj['verification_key_hex'], 5184)
    require(signed['verification_key_hex'] == holder['parent']['verification_key_hex']
            and parent['genesis'] == terms['genesis'] == genesis and parent['payer'] == terms['payer']
            and u(terms['version']) == 1 and u(parent['not_before_daa']) <= u(terms['not_before_daa'])
            < u(terms['expires_daa']) <= u(parent['expires_daa']) < 2**64-1
            and 2 <= u(terms['maximum_pending_actions'], 32) <= u(parent['maximum_actions'])
            and 0 < u(terms['protected_input_sompi']) < u(terms['maximum_pending_input_sompi'])
            <= u(parent['maximum_reserved_input_sompi']), 'mandate exceeds parent')
    ids = ''.join(digest(terms[k]) for k in ('genesis', 'payer', 'operation_policy', 'duty_policy'))
    body = b'\x01\x00'+bytes.fromhex(ids)+struct.pack(
        '<QQIQQ', terms['not_before_daa'], terms['expires_daa'], terms['maximum_pending_actions'],
        terms['maximum_pending_input_sompi'], terms['protected_input_sompi'])
    scope = blake2b(b'MISAKA/TB1/isolated/continuation/v1'+body).hexdigest()
    return terms, parent, scope+terms['operation_policy']+terms['duty_policy']


def authority_ids(duty, parent):
    """Reproduce only the two Borsh layouts used by the private setup."""
    def hashes(obj, fields):
        return b''.join(bytes.fromhex(digest(obj[k], 64 if k.startswith('consensus_') else 128))
                        for k in fields.split())

    def packed(obj, fmt, fields):
        return struct.pack('<'+fmt, *(u(obj[k]) for k in fields.split()))

    require(len(duty['channels']) == 3 and parent['gc2_profile'] is None
            and parent['fast_final_profile'] is None and parent['service_income'] is None,
            'different private authority profile')
    base = 'genesis consensus_params consensus_schedule'
    dates = 'not_before_daa expires_daa drain_until_daa'
    duty_bytes = (packed(duty, 'H', 'version')
                  + hashes(duty, base+' profile initial_assignment initial_authority owner worker')
                  + b''.join(bytes.fromhex(digest(c)) for c in duty['channels'])
                  + packed(duty, 'HQQQHQQQQQ', 'maximum_successor_generations '+dates+
                           ' maximum_bindings maximum_signed_bytes maximum_retained_bytes'
                           ' maximum_role_exposure_sompi maximum_service_until_daa maximum_evidence_until_daa'))
    roots = parent['authorized_sources']
    operation = (packed(parent, 'H', 'version')+hashes(parent, 'network '+base)+b'\0\0'
                 + hashes(parent, 'payer change_recipient fee_plan')
                 + packed(parent, 'QQQIQQQQQ', dates+' maximum_actions maximum_fee_per_action_sompi'
                          ' maximum_total_fees_sompi maximum_reserved_input_sompi maximum_signed_bytes maximum_retry_bytes')
                 + struct.pack('<I', len(roots))
                 + b''.join(bytes.fromhex(txid)+struct.pack('<I', index) for txid, index in map(point, roots))
                 + b'\0\1'+packed(parent['confirmed_change'], 'IIQ', 'maximum_depth maximum_outputs maximum_total_sompi'))
    return {'duty-keys': blake2b(b'MISAKA/resident-duty-key-policy/v1'+duty_bytes).hexdigest(),
            'operation-policy': blake2b(b'MISAKA/autonomous-operation-policy/v1'+operation).hexdigest()}


def check_authority(holder, manifest, setup, initial, last):
    bond = holder['bond']
    inspected = holder['inspected']
    duty = inspected['duty-keys']['terms']
    grant, parent, scope = mandate(holder, setup['genesis'])
    offset = BOND_START+bond*2*KEY_WIDTH
    owner = manifest[offset:offset+KEY_WIDTH]
    authority = setup['authorities'][str(bond)]
    require(owner.hex() == holder['parent']['verification_key_hex']
            and blake2b(owner).hexdigest() == duty['owner']
            and blake2b(owner, key=b'kaspa-pq-v2/address/mldsa87').hexdigest() == grant['payer']
            and duty['initial_assignment'] == initial['assignment'] and duty['initial_authority'] == initial['authority']
            and duty['maximum_service_until_daa'] >= last['serviceUntilExclusive']
            and duty['maximum_evidence_until_daa'] >= last['evidenceUntilExclusive']
            and same_observation(parent, inspected['operation-policy']['terms'])
            and all(v['authorityId'] == authority[k] for k, v in inspected.items())
            and all(authority[k] == v for k, v in authority_ids(duty, parent).items())
            and scope == authority['tb1-continuation']+authority['operation-policy']+authority['duty-keys'],
            'authority changed since setup or horizon too short')
    return grant, parent


def reservation(row, prefix):
    raw = bytes.fromhex(row['rawHex'])
    need(len(raw) == 305 and raw[128:132] == b'\x01\0\0\0' and raw[200] == 0,
         'requires single native reservation')
    action = digest(raw[:64].hex())
    digest(raw[64:128].hex())
    assignment = digest(row['assignment'])
    require(row['childHex'] == prefix+assignment+action, 'different child scope')
    source = digest(raw[132:196].hex()), struct.unpack_from('<I', raw, 196)[0]
    fee, amount, size = struct.unpack_from('<QQQ', raw, 201)
    require(0 < fee < amount and size > 0, 'invalid reservation value')
    need('sourcePinHex' in row, 'missing original TB1 source pin')
    # Borsh (action, TransactionOutpoint, input_sompi) before the owner signature.
    require(row['sourcePinHex'] == (raw[:64] + raw[132:200] + raw[209:217]).hex(),
            'different TB1 source pin')
    return dict(binding=raw[64:128].hex(), action=action, assignment=assignment, source=source, fee=fee, amount=amount, size=size,
                tip=digest(raw[225:289].hex()), epoch=struct.unpack_from('<Q', raw, 289)[0],
                daa=struct.unpack_from('<Q', raw, 297)[0], txid=digest(row['txid']))


def exposure(records, chain, cut, cap):
    pending = [r for r in records if r['txid'] not in chain.accepted
               or chain.blue(chain.accepted[r['txid']]) > cut]
    fees = sum(r['fee'] for r in records)
    return dict(pendingActions=len(pending), pendingInputSompi=sum(r['amount'] for r in pending),
                oldestPendingDaa=min((r['daa'] for r in pending), default=None),
                confirmedFeesSompi=fees-sum(r['fee'] for r in pending), remainingLifetimeFeesSompi=cap-fees)


def check_lane(raw, lane, width):
    """Mirror reservation_limits::lane, using the original split index through change."""
    require(3 <= width <= 64 and 0 <= lane < width and len(raw) >= 8, 'invalid TB1 split index')
    if raw[:8] in (b'TB1KEY02', b'TB1CHO01'):
        expected = 'successor'
    elif raw[:8] in (b'TB1RDY03', b'TB1VSP03'):
        expected = 'seat'
    else:
        require(raw[:8] in (b'TB1CRF01', b'TB1HCR01', b'TB1JRD02', b'TB1SFR01', b'TB1REL03',
                            b'TB1CRA01', b'TB1CRT01', b'TB1PCF01'), 'unknown continuation packet')
        expected = 'shared'
    actual = 'seat' if lane < width//2 else 'successor' if lane >= width-max(1, width//8) else 'shared'
    require(actual == expected, 'wrong TB1 payment lane')


def check_delivery(event, original):
    """Check the non-rollback outbox prefix in a separate fault replay."""
    previous = []
    for phase in ('before', 'during', 'after'):
        step = event[phase]
        history = step['sendJournal']
        need('signedBorshHex' in step, 'missing retained signed transaction')
        body = bytes.fromhex(step['signedBorshHex'])
        require(body == original and 0 < len(body) <= (16 << 20)-64 and sha256(body).hexdigest() == step['signedSha256']
                and blake2b(body).hexdigest() == step['sendId'], 'changed original transaction')
        require(isinstance(history, list) and len(history) <= 5 and history[:len(previous)] == previous
                and len(history) >= len(previous)+len(step['sentTxids']), 'send journal rollback or uncharged retry')
        times = []
        for index, record in enumerate(history):
            require(record['index'] == index and record['id'] == step['sendId'], 'different retry input or index')
            at, = struct.unpack('<Q', bytes.fromhex(record['leHex']))
            require(not times or at-times[-1] >= 1000 << (index-1), 'retry backoff violated')
            times.append(at)
        if phase != 'before' and event['kind'] == 'expired':
            require(history == previous, 'expired transaction advanced the retry journal')
        previous = history


def check_successor_key(raw, genesis, assignment, bond, duty):
    """Cross-check the selected CommonDutyKeyBinding against the inspected Holder grant."""
    network = blake2b(struct.pack('<Q', 8)+b'devnet-1'+tb.digest(genesis, 64),
                      key=b'misaka-palw/attempt-v2/network-domain/v1').digest()
    end = 269+KEY_WIDTH
    rows = end+3*64+2*4627
    stride = KEY_WIDTH+4627
    require(len(raw) == rows+3*stride and raw[:8] == b'TB1KEY02' and raw[8:72] == network
            and raw[72:136].hex() == assignment and struct.unpack_from('<I', raw, 264)[0] == bond
            and raw[268] < 4 and blake2b(raw[269:end]).hexdigest() == duty['worker'],
            'different successor key domain, assignment or Holder')
    channels = [sha3_512(b'MISAKA/TB1/common-role/channel-key/v2'+raw[pos:pos+KEY_WIDTH]).digest()
                for pos in range(rows, len(raw), stride)]
    require(b''.join(channels) == raw[end:end+3*64] and [c.hex() for c in channels] == duty['channels'],
            'different authorized successor channels')


def payments(chain, trace, holder, genesis, actions, sources, payments_by_id):
    bond = u(holder['bond'])
    terms, parent, prefix = mandate(holder, genesis)
    roots = [point(p) for p in parent['authorized_sources']]
    require(3 <= len(roots) <= 64 and len(set(roots)) == len(roots) and sources.isdisjoint(roots),
            'reused or insufficient independent inputs')
    sources.update(roots)
    coins = {}
    for coin in holder['initialCoins']:
        p, entry = point(coin['outpoint']), coin['utxoEntry']
        require(p in roots and p not in coins, 'unauthorized top-up or duplicate input')
        coins[p] = (u(entry['amount']), entry['scriptPublicKey'], roots.index(p), 0, -1)
    need(len(coins) == len(roots), 'missing initial balance')
    allowed = {t['assignment']: t['result'] for t in trace}
    next_key, next_bond, next_assignment, result = trace[-1]['nextKey']
    allowed[next_assignment] = result
    key_actions = {t['keys'][bond]: t['assignment'] for t in trace if bond in t['keys']}
    duties = {tid: t['assignment'] for t in trace for tid, payer in t['payers'].items() if payer == bond}
    if bond == next_bond:
        key_actions[next_key] = next_assignment
    records, used = [], set()
    cap = u(parent['maximum_total_fees_sompi'])
    # payer_request derives both limits from the same setup fee_cap.
    per_action = u(holder['inspected']['common-fees']['terms']['maximum_fee_sompi'])
    require(per_action == u(parent['maximum_fee_per_action_sompi']), 'different inspected fee limit')
    changes = change_sum = reused = 0
    for row in holder['reservations']:
        r = reservation(row, prefix)
        tid, source = r['txid'], r['source']
        cut = chain.blue(r['tip'])
        require(r['action'] not in actions and tid not in payments_by_id and source in coins and source not in used
                and r['assignment'] in allowed and cut >= chain.blue(allowed[r['assignment']])
                and (not records or (cut >= chain.blue(records[-1]['tip']) and r['daa'] >= records[-1]['daa']))
                and terms['not_before_daa'] <= r['daa'] < terms['expires_daa']
                and r['daa'] >= chain.daa(r['tip']), 'duplicate, precreated or expired payment')
        amount, script, lane, depth, confirmed = coins[source]
        require(confirmed <= cut and amount == r['amount'] and r['fee'] <= per_action,
                'unconfirmed change or invalid input amount')
        before = exposure(records, chain, cut, cap)
        if 'before' in row:
            snap = row['before']
            require(snap['action'] == r['action'] and snap['policy'] == terms['operation_policy']
                    and snap['selectedTip'] == r['tip'] and snap['importEpoch'] == r['epoch']
                    and same_observation(snap['exposure'], before), 'different native exposure')
        ordinary = lane < len(roots)-max(1, len(roots)//8)
        require(before['pendingActions']+1 <= terms['maximum_pending_actions']-int(ordinary)
                and before['pendingInputSompi']+amount <= terms['maximum_pending_input_sompi']
                - (terms['protected_input_sompi'] if ordinary else 0), 'protected capacity consumed')
        if tid in key_actions:
            require(key_actions.pop(tid) == r['assignment'], 'key paid by different assignment')
        if tid in duties:
            require(duties.pop(tid) == r['assignment'], 'duty paid by different assignment')
        if tid in chain.accepted:
            block, payload = chain.carrier(tid)
            check_lane(payload, lane, len(roots))
            if payload.startswith(b'TB1JRD02'):
                require(any(t['joint'] == tid and t['assignment'] == r['assignment']
                            and t['payers'][tid] == bond for t in trace), 'duplicate or misassigned joint payment')
            if payload.startswith(b'TB1KEY02'):
                check_successor_key(payload, genesis, r['assignment'], bond, holder['inspected']['duty-keys']['terms'])
            tx = chain.transactions[tid][1]
            need(len(tx['outputs']) == 1, 'unsupported change layout')
            output = tx['outputs'][0]
            require(chain.blue(block) > cut and [point(i['previousOutpoint']) for i in tx['inputs']] == [source]
                    and output['scriptPublicKey'] == script and u(output['value']) == amount-r['fee']
                    and (tid, 0) not in sources, 'different selected payment')
            change = parent['confirmed_change']
            changes += 1
            change_sum += output['value']
            require(changes <= u(change['maximum_outputs']) and change_sum <= u(change['maximum_total_sompi'])
                    and depth+1 <= u(change['maximum_depth']), 'confirmed change exceeds mandate')
            coins[tid, 0] = output['value'], script, lane, depth+1, chain.blue(chain.accepted[tid])
            sources.add((tid, 0))
        else:
            need(False, 'no independent non-acceptance and reuse proof for unresolved payment')
        reused += int(depth > 0)
        actions.add(r['action'])
        used.add(source)
        records.append(r)
        payments_by_id[tid] = r
    need(not key_actions, 'missing automatic role key payment')
    need(not duties, 'missing duty payment by the selected Holder')
    require(all(point(row['outpoint']) not in used for row in holder['selectedUtxos']),
            'selected balance still includes a consumed input')
    require(all(p not in chain.spent or p in used for p in coins), 'untracked spend')
    require(len(records) <= parent['maximum_actions'] and sum(r['fee'] for r in records) <= cap
            and sum(r['amount'] for r in records) <= parent['maximum_reserved_input_sompi']
            and sum(r['size'] for r in records) <= u(parent['maximum_signed_bytes']), 'lifetime budget exceeded')
    need(len(holder['cycles']) == len(trace), 'incomplete holder cycles')
    config = digest(holder['configSha256'], 64)
    for cycle, t in zip(holder['cycles'], trace):
        seat = t['seats'].index(bond) if bond in t['seats'] else None
        cut = chain.blue(t['tip'])
        live = [r for r in records if chain.blue(r['tip']) <= cut]
        taken = {r['source'] for r in live}
        totals = exposure(live, chain, cut, cap)
        available = [sum(v[0] for p, v in coins.items() if p not in taken and v[4] <= cut and bool(v[3]) == change)
                     for change in (False, True)]
        require(cycle['seat'] is None or type(cycle['seat']) is int, 'invalid seat')
        require(cycle['configSha256'] == config and cycle['assignment'] == t['assignment']
                and cycle['selectedTip'] == t['tip'] and cycle['seat'] == seat
                and cycle['interventions'] == [] and u(cycle['starts']) == int(seat is not None)
                and same_observation(cycle['exposure'], totals) and u(cycle['unreservedNativeSompi']) == available[0]
                and u(cycle['unreservedChangeSompi']) == available[1]
                and u(cycle['retainedBytes']) <= u(holder['storageLimitBytes'])
                and (seat is None or cycle['retainedBytes'] > 0), 'holder activity or accounting differs')
    return reused


FAULTS = ('unaccepted', 'paymentOnlyReorg', 'disconnect', 'restart', 'ibd', 'expired')


def incident(kind, event, chain, trace, accounts, paid):
    tid = digest(event['txid'])
    require(tid in paid, 'incident unrelated to session')
    record = paid[tid]
    account = accounts[event['p2pId']]
    terms, _, prefix = mandate(account, event['genesis'])
    require(any(r['txid'] == tid for r in account['reservations']), 'incident concerns another payer')
    if kind == 'paymentOnlyReorg':
        require(any(t['joint'] == tid for t in trace), 'reorg unrelated to joint')
        rows = event['observations']
        require(len({r['p2pId'] for r in rows} & set(accounts)) == 4, 'reused reorg observer')
        result = pub.review_removed_joint(event['selected'], u(event['virtualDaa']),
                                          chain.transactions[tid][0], tid, event['source'], rows)
        require(point(event['source']) == record['source'] and result['acceptedCount'] == 1
                and result['phase'] == 'PaymentWithoutJointReceipt', 'payment-only reorg absent')
    before, during, after = (event[k] for k in ('before', 'during', 'after'))
    for step in (before, during, after):
        require(step['sentTxids'] in ([], [tid]), 'foreign retry or duplicate send')
        require(reservation(step['reservation'], prefix) == record and step['newSignatures'] == []
                and step['releasedInputs'] == [] and step['configSha256'] == account['configSha256']
                and digest(step['signedSha256'], 64) == before['signedSha256'], 'lost or changed signed input')
        digest(step['selectedTip'])
        digest(step['stateRoot'])
        u(step['importEpoch'])
        u(step['daa'])
    require((kind == 'paymentOnlyReorg' or before['daa'] <= during['daa'] <= after['daa'])
            and before['bootId'] and after['bootId']
            and before['isSynced'] is True and after['isSynced'] is True, 'unstable recovery')
    if kind in ('restart', 'ibd'):
        require(after['selectedTip'] == before['selectedTip'] and after['stateRoot'] == before['stateRoot']
                and during['isSynced'] is False and not during['sentTxids'], 'different recovery state')
        if kind == 'restart':
            require(before['bootId'] != after['bootId'], 'no process restart')
        else:
            require(before['importEpoch'] != after['importEpoch'], 'no import')
    elif kind == 'disconnect':
        require(before['peers'] and during['peers'] == [] and after['peers']
                and during['sentTxids'] == [] and after['sentTxids'] == [tid], 'no same-original retry')
    elif kind == 'expired':
        require(before['daa'] < terms['expires_daa'] <= during['daa']
                and during['sentTxids'] == after['sentTxids'] == []
                and during['error'] == 'PolicyExpired' and after['error'] == 'PolicyExpired',
                'no delegation expiry stop')
    elif kind == 'unaccepted':
        require(during['sourcePresent'] is True and during['mempoolTxids'] == []
                and chain.blue(record['tip']) <= chain.blue(during['selectedTip']) < chain.blue(chain.accepted[tid])
                <= chain.blue(after['selectedTip']) and after['sourcePresent'] is False, 'no unresolved interval')


def repetitions(rows, trace, limits):
    lengths = set()
    expected = [entry['assignment'] for entry in trace] + [trace[-1]['nextKey'][2]]
    for replay in rows:
        need(len(replay) >= 6, 'replay too short')
        seen = set()
        for i, snapshot in enumerate(replay):
            assignment = digest(snapshot['assignment'])
            require(assignment not in seen and u(snapshot['generation']) == i+1
                    and (i >= len(expected) or assignment == expected[i])
                    and u(snapshot['releasableCount']) == 0, 'repeated or leaking replay')
            seen.add(assignment)
            need(len(snapshot['pendingByBond']) == 8, 'incomplete exposure replay')
            for bond, pending in enumerate(snapshot['pendingByBond']):
                require(u(pending['actions']) <= limits[bond]['maximum_pending_actions']
                        and u(pending['sompi']) <= limits[bond]['maximum_pending_input_sompi'],
                        'unresolved reservation exceeds cap')
        lengths.add(len(seen))
    need(len(lengths) >= 2 and max(lengths) > 6, 'missing different-length replays')


def check_trial_316(setup, initial, duty, parent):
    """The six observed generations can be a prefix of a longer finite grant."""
    successors = setup['successors']
    actions = trial_316_actions(successors)
    check_316_horizon(initial['validFromDaa'], successors, duty)
    total = sum(actions.values())
    info = setup['isolated316']
    fees = total*u(parent['maximum_fee_per_action_sompi'])
    require(info['fullLoadActionsPerHolder'] == actions and u(parent['maximum_actions']) >= total
            and 0 < fees == u(info['fullLoadFeesAtCapSompi']) <= u(parent['maximum_total_fees_sompi']),
            'different 316 Holder action or fee horizon')


def review(root, index):
    require(type(index) is dict, 'invalid index')
    require(index.get('unattended') is not False and not any(index.get(k) for k in
            ('manual', 'synthetic', 'simulated', 'fixture', 'interventions')), 'manual or synthetic session')
    need(index.get('schema') == 'tb1-continuous-audit-v1' and index.get('unattended') is True,
         'no unattended native evidence index')
    need(index.get('interventions') == [], 'missing intervention log')
    manifest = pinned(root, index['manifest'])
    installed, initial = (evidence(root, index[k]) for k in ('installed', 'initial'))
    setup = evidence(root, index['setup'])
    require(setup['phase'] == 'verify' and setup['allSignaturesVerified'] is True
            and setup['genesis'] == installed['genesis'] and setup['network'] == installed['network']
            and 6 <= u(setup['successors']) < 256, 'missing initial setup binding')
    trial = initial['serviceUntilExclusive'] == u(initial['validFromDaa']) + 316
    if trial:
        info = setup['isolated316']
        budget = trial_booking_budget(installed, setup['successors'])
        require(u(initial['maxCandidates']) == budget['maxCandidates']
                and info['rolesIndexedFreeBytes'] == budget['rolesIndexedFreeBytes']
                and info.get('bookingStorage') == budget.get('bookingStorage')
                and info['splitChecked'] is True
                and info['volumes'] and all(u(v['freeBytes']) >= 12*(1 << 30) for v in info['volumes']),
                'missing 316 Holder preflight')
    need(len(index['observers']) == 8, 'need eight observers')
    observers = []
    for ref in index['observers']:
        observer = evidence(root, ref)
        if observers:
            require(same_observation(observer['ledger'], observers[0]['ledger']), 'different observer ledger')
            observer['ledger'] = observers[0]['ledger']
        observers.append(observer)
    chain, trace, required = generations(manifest, installed, initial, observers)
    accounts, limits, paid, actions, sources = {}, {}, {}, set(), set()
    reused = 0
    need(len(index['holders']) == 8, 'missing standby holders')
    peers = {o['info']['p2pId'] for o in observers}
    for ref in index['holders']:
        holder = evidence(root, ref)
        bond, peer = u(holder['bond']), holder['p2pId']
        require(bond < 8 and bond not in limits and peer in peers and peer not in accounts,
                'unknown or duplicate holder')
        selected = observers[0]['generations']
        terms, parent = check_authority(holder, manifest, setup, selected[0]['committee']['currentGeneration'],
                                       selected[5]['committee']['currentGeneration']['successor'])
        if trial:
            check_trial_316(setup, initial, holder['inspected']['duty-keys']['terms'], parent)
        require(installed['tb1Generation']['rules']['activation_daa'] <= terms['not_before_daa']
                and terms['not_before_daa'] <= chain.daa(trace[0]['start'])
                and chain.daa(trace[-1]['tip']) < terms['expires_daa'], 'inactive grant during service')
        split = holder['split']
        for coin in holder['initialCoins']:
            output = split['transaction']['outputs'][point(coin['outpoint'])[1]]
            require(output['value'] == coin['utxoEntry']['amount']
                    and output['scriptPublicKey'] == coin['utxoEntry']['scriptPublicKey'], 'split balance mismatch')
        entries = holder['reservations']
        changes = [bytes.fromhex(e['changeHex']) for e in entries]
        for entry, change in zip(entries, changes):
            require(change[:64].hex() == entry['txid'] and change[76:140] == bytes.fromhex(entry['rawHex'])[:64],
                    'change journal not bound to transaction')
        ledger = inspect_reserved_float(installed, parent, [bytes.fromhex(e['rawHex']) for e in entries],
                                        changes, holder['selectedUtxos'], holder['virtualDaa'], split=split)
        require(ledger['bond'] == bond and holder['virtualDaa'] >= chain.daa(trace[-1]['tip']),
                'different operating float or stale balances')
        accounts[peer] = holder
        limits[bond] = holder['continuation']['terms']
        reused += payments(chain, trace, holder, installed['genesis'], actions, sources, paid)
    expected = continuation_requests(installed, {h['bond']: h['inspected'] for h in accounts.values()},
                                     successors=setup['successors'], **index['limits'])
    require(same_observation(expected, limits), 'different continuation windows or budget')
    need(required <= paid.keys(), 'missing selected duty payments')
    need(reused > 0, 'missing confirmed change replenishment')
    for kind in FAULTS:
        event = evidence(root, index['faults'][kind])
        require(event['genesis'] == installed['genesis'] and event['kind'] == kind, 'wrong incident')
        incident(kind, event, chain, trace, accounts, paid)
        if trial:
            from testnet12_tb1_ledger_capture import signed_record
            tid = event['txid']
            chain.carrier(tid)
            original = signed_record(chain.transactions[tid][1])[64:]
            require(len(original) == paid[tid]['size'], 'different reserved transaction size')
            check_delivery(event, original)
    repetitions([evidence(root, ref)['generations'] for ref in index['replays']], trace, limits)
    return dict(generations=len(trace), holders=len(accounts), reservations=len(actions),
                selectedTip=next(reversed(chain.blocks)), confirmedChangeUses=reused)


def audit(path, pin):
    result = dict(publicAccepted=False, signingAuthorized=False, activated=False)
    try:
        path = Path(path).resolve()
        raw = pinned(path.parent, dict(file=path.name, sha256=pin))
        result.update(review(path.parent, json_bytes(raw)), status='ISOLATED_CONSISTENCY_ONLY')
    except (Missing, FileNotFoundError, KeyError) as exc:
        result.update(status='INCOMPLETE', reason=str(exc))
    except (OSError, ValueError, TypeError, IndexError, AttributeError, OverflowError,
            struct.error, RuntimeError) as exc:
        result.update(status='REJECTED', reason=str(exc))
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('index', type=Path)
    parser.add_argument('--sha256', required=True)
    args = parser.parse_args()
    report = audit(args.index, args.sha256)
    print(json.dumps(report, sort_keys=True))
    raise SystemExit({'ISOLATED_CONSISTENCY_ONLY': 0, 'INCOMPLETE': 2, 'REJECTED': 1}[report['status']])

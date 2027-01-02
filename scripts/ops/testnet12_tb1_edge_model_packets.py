"""Immutable handoff for seven already reviewed isolated CLI transactions. No signer or transport."""
from copy import deepcopy
from hashlib import blake2b, sha256, sha3_512
import json
import os
from pathlib import Path
import stat
import struct

import testnet12_tb1_edge_paid_inputs as funding
import testnet12_tb1_edge_model_gate as gate
from testnet12_tb1_edge_worker.paid_provider import COMMIT
from testnet12_public_fence_preflight import unique_object
from testnet12_selected_carrier import transaction_hash, verify_body
from testnet12_tb1_trial_local import dev_address

check, same, digest, number = gate.check, gate.same, gate.digest, gate.number
CAPS = dict(modelBinding=5_000_000, committeeBondConsent=721562, committeeEnrollment=489762,
            proposalCarrier1=400000, proposalCarrier2=400000, quorumCarrier=550000,
            capitalAssignmentCarrier=287337)
LIFECYCLE = '4b'+'00'*19
JOURNAL = ('scope.json', 'palw-object-batch.intent.json', 'palw-object-batch.completed.json')
MAX = 2**64 - 1
LIMIT = 8 << 20
check(gate.PIN == COMMIT and all(funding.treasury.BOOT[k] == v for k, v in CAPS.items()
      if k != 'modelBinding') and funding.treasury.BINDING_CAP == CAPS['modelBinding'], 'different fee profile')


def hash_bytes(b):
    return sha256(b).hexdigest()


def decode(data):
    check(type(data) is bytes and 0 < len(data) <= LIMIT, 'missing or oversized original')
    return json.loads(data.decode('utf-8'), object_pairs_hook=unique_object)


def raw(text):
    data = bytes.fromhex(text)
    check(data.hex() == text, 'noncanonical hexadecimal')
    return data


def pack_tx(tx):
    """Rebuild the exact Borsh Transaction, including its cached ID, for a singleton fee input."""
    entry, = tx['inputs']
    out, = tx['outputs']
    point = entry['previousOutpoint']
    script = raw(out['scriptPublicKey'])
    def vec(data):
        return struct.pack('<I',len(data))+data
    return (struct.pack('<HI',tx['version'],1)+raw(point['transactionId'])+struct.pack('<I',point['index'])
            +vec(raw(entry['signatureScript']))+struct.pack('<QBIQ',entry['sequence'],entry['sigOpCount'],1,out['value'])
            +script[:2][::-1]+vec(script[2:])+struct.pack('<Q',tx['lockTime'])+raw(tx['subnetworkId'])
            +struct.pack('<Q',tx['gas'])+vec(raw(tx['payload']))+struct.pack('<Q',tx['mass'])
            +raw(transaction_hash(tx,identifier=True)))


def binding(native, source, point, journal, receipt):
    """palw_fp/object_journal.rs. Retain intent and completed native packet together."""
    check(set(journal) == set(JOURNAL), 'incomplete binding journal')
    scope, intent, completed = [decode(journal[k]) for k in JOURNAL]
    payload = completed['payload']
    check(set(payload) == {'nativeTransactionHex','transactionId','fundingAmount','feeSompi','computeMass','virtualDaaScore'},
          'unknown binding packet')
    body = raw(payload['nativeTransactionHex'])
    # The fixed input prefix ends after 2+4+68+4 bytes. Only the witness is opaque.
    witness = body[78:78+7226]
    op = dict(transactionId=source['transactionId'], index=0)
    script = funding.script(source['address'])
    fee = number(payload['feeSompi'],1)
    check(number(payload['fundingAmount']) == source['amountSompi'] > fee
          and number(payload['virtualDaaScore']) == point['virtual'], 'wrong binding quote or clock')
    tx = dict(version=0, inputs=[dict(previousOutpoint=op, signatureScript=witness.hex(), sequence=MAX,
                                     sigOpCount=1, verboseData=None)],
              outputs=[dict(value=source['amountSompi']-fee, scriptPublicKey=script, verboseData=None)],
              lockTime=0, subnetworkId=LIFECYCLE, gas=0, mass=0, verboseData=None)
    # Reconstruct the variable payload offset from the canonical signed skeleton.
    tx['payload'] = ''
    prefix_len = len(pack_tx(tx))-72
    wire = body[prefix_len:-72]
    check(len(wire) == 3+14740+4 and wire.startswith(gate.GROUPS['binding']['modelBinding'])
          and wire[-4:] == bytes(4), 'expected genesis registration without a registrant signature')
    tx['payload'] = wire.hex()
    tid = transaction_hash(tx, identifier=True)
    check(pack_tx(tx) == body and tid == payload['transactionId'] and funding.mass(tx)[0] == payload['computeMass'],
          'changed binding bytes, ID or mass')
    # Struct fields in Rust serialization order. The inner intent request is a sorted serde_json::Value.
    req = dict(version=1, purpose='ordinary-palw-lifecycle-carrier', genesis=native['genesis'],
               consensusParamsId=native['consensusParamsId'], consensusScheduleId=native['consensusScheduleId'],
               objectDigest=funding.jd(list(wire[2:])), payerScriptPublicKey=script, feeOutpoint=op,
               maximumTotalFeeSompi=number(receipt['maximum_total_fee_sompi'],1),
               reviewedTip=point['sink'], allowDuplicate=False)
    seal = funding.jd(req,False)
    expected = dict(version=1,binding=seal,request=decode(funding.encoded(req)))
    check(same(scope,dict(version=1,binding=seal)) and same(intent,expected)
          and same(completed,dict(version=1,binding=seal,request=funding.jd(expected,False),
                                  payload=payload,payload_digest=funding.jd(payload))),
          'different native binding scope, request or payload')
    row, = receipt['carriers']
    check(receipt['ok'] is receipt['dry_run'] is receipt['signed'] is True
          and receipt['submitted'] is receipt['already_in_mempool'] is False
          and receipt['funding'] == op['transactionId']+':0' and row['txid'] == tid
          and row['payload_bytes'] == len(wire) and row['compute_mass'] == payload['computeMass']
          and receipt['total_fee_sompi'] == row['fee_sompi'] == fee
          and fee <= req['maximumTotalFeeSompi'] <= CAPS['modelBinding'], 'wrong binding carrier receipt')
    return [tx]


def marker(genesis, table):
    check(len(table) == 12+4*2592 and table[8:12] == struct.pack('>I',1)
          and len({table[i:i+2592] for i in range(12,len(table),2592)}) == 4, 'wrong committee table')
    net = blake2b(struct.pack('<Q',8)+b'devnet-1'+raw(genesis),key=b'misaka-palw/attempt-v2/network-domain/v1').digest()
    return sha3_512(b'MISAKA/private/MAD2/MODEL_ADMISSION/authority/v1'+net+table).hexdigest()


def proposal_wire(opening, authority, terms, disclosure):
    wire = disclosure[8:]
    ref = sha3_512(b'MISAKA/MAD2/registered-hex64/v1'+raw(gate.SMOL+gate.INVENTORY+gate.CONTAINER)+wire).hexdigest()
    check(wire and ref == opening['registrationRef'], 'wrong HEX64 disclosure')
    # Registered HEX64 path. No canonical-work companion and no measurement reference.
    body = (raw(digest(terms['proposalId'])+gate.SMOL+gate.INVENTORY+ref+gate.CONTAINER)
            +bytes([255,255])+bytes(37*64)+raw(opening['descriptor']+opening['kernelContract'])+bytes(1)
            +raw(authority['policy'])+struct.pack('<QQQ',authority['version'],opening['generation'],terms['deadlineExclusive']))
    commitment = sha3_512(b'MISAKA/private/MAD2/MODEL_ADMISSION/proposal/v2'
                          +raw(authority['block']+authority['rosterMarker'])+body).hexdigest()
    return b'MAD2PR02'+body, commitment


def check_terms(session, stage, terms, receipt, payloads, ids, fees, point, commitment):
    prior = session.records.get('proposal',{}).get('block')
    gate.check_packet(stage, payloads, session.premine, session.amount, prior,
                      terms.get('deadlineExclusive',session.deadline), native=session.native)
    if stage in ('enroll','capital'):
        check(receipt['pinnedBlock'] == point['sink'] and receipt['transactionId'] == ids[0]
              and receipt['feeSompi'] == fees[0], 'different fee receipt')
    if stage in ('proposal','vote'):
        check(receipt['point'] == receipt['selectedParent'] == point['parent']
              and number(receipt['reviewDaa']) == point['daa']
              and number(receipt['deadlineExclusive']) == terms['deadlineExclusive'] > gate.candidate(point),
              'changed source parent, review clock or deadline')
    if stage == 'binding':
        check(terms == {}, 'unexpected binding terms')
    elif stage == 'enroll':
        check(set(terms) == {'rosterMarker','version','policy'}, 'unexpected enrollment terms')
        enrollment = payloads['committeeEnrollment']
        roster = enrollment[-(12+4*2592):]
        expected = raw(digest(terms['policy']))+struct.pack('>Q',number(terms['version']))+roster
        check(len(enrollment)>8+len(expected) and enrollment.endswith(expected)
              and marker(session.native['genesis'],roster) == terms['rosterMarker']
              and receipt['committeeConsentTransactionId'] == ids[1] and receipt['class'] == gate.SMOL
              and receipt['containerRoot'] == gate.CONTAINER, 'wrong enrollment or committee consent')
    elif stage == 'proposal':
        check(set(terms) == {'proposalId','deadlineExclusive'} and terms['deadlineExclusive'] <= getattr(session,'service_until',4136),
              'proposal scope outside reviewed term')
        expected, original = proposal_wire(session.opening,session.authority,terms,payloads['proposalCarrier2'])
        check(payloads['proposalCarrier1'] == expected and receipt['transactionIds'] == ids
              and receipt['proposalId'] == terms['proposalId'] and receipt['generation'] == session.opening['generation']
              and receipt['descriptor'] == session.opening['descriptor'] and receipt['commitment'] == original,
              'different proposal, frozen policy or disclosure')
    elif stage == 'vote':
        check(set(terms) == {'anchor','decisionMarker','yes','deadlineExclusive'} and receipt['transactionId'] == ids[0]
              and terms['anchor'] == prior == receipt['anchor'] and terms['yes'] is receipt['yes'] is True
              and terms['deadlineExclusive'] == session.deadline and digest(commitment) == receipt['commitment'],
              'different opening or decision')
        payload = payloads['quorumCarrier']
        end = 8+12+4*2592
        check(marker(session.native['genesis'],payload[8:end]) == session.authority['rosterMarker'], 'changed frozen roster')
        ballot = sha3_512(b'MISAKA/private/MAD2/MODEL_ADMISSION/ballot/v2'+raw(commitment+prior)+bytes([1])).digest()
        observed = sha3_512(b'MISAKA/private/MAD2/MODEL_ADMISSION/quorum/v2'+ballot+payload[end+65:]).hexdigest()
        check(terms['decisionMarker'] == receipt['decisionMarker'] == observed, 'different quorum marker')
    else:
        check(terms == {} and receipt['model'] == gate.SMOL and receipt['descriptor'] == session.opening['descriptor']
              and number(receipt['sequence']) == number(receipt['seasoningEpochs']) == 1
              and number(receipt['assignedSompi']) == session.amount, 'different first assignment')


def quorum_fee(count):
    """Four-seat private MAD2QC03, one lifecycle input and one P2PKH change."""
    check(type(count) is int and count in (3,4), 'invalid four-seat quorum')
    size = 8 + 12 + 4*2592 + 65 + count*(4+4627)
    shape = dict(inputs=[dict(signatureScript='00'*7226,sigOpCount=1)],mass=0,
                 outputs=[dict(scriptPublicKey='00'*71)],payload='00'*size)
    minimum = 10 * funding.mass(shape)[0]
    return max(250000, minimum + minimum//4)


def private_vote_slots():
    """Fix the existing strict two-thirds quorum before any ballot is signed."""
    slots = [0,1,2]
    check(quorum_fee(len(slots)) <= CAPS['quorumCarrier'], 'quorum exceeds carrier fee cap')
    return slots


def admitted_packet(tx, source):
    """Mirror virtual_processor::utxo_validation for the checked 1-in/1-out profile.

    Both scripts are the same 69-byte devnet script (95+69 bytes, plurality
    two). calc_storage_mass uses the harmonic branch for this exact shape.
    Keep the CLI journal intact. Never infer the mass from a returned witness.
    """
    before = number(source['amountSompi'],1)
    out, = tx['outputs']
    after = number(out['value'],1)
    script = funding.script(source['address'])
    check(len(tx['inputs']) == 1 and out['scriptPublicKey'] == script and len(raw(script)) == 71
          and before > after, 'wrong contextual mass profile')
    scale = 1_000_000_000_000 * 2 * 2
    mass = scale // after - scale // before
    check(number(tx['mass']) in (0,mass) and mass <= 480000, 'wrong contextual storage mass')
    return dict(tx,mass=mass)


def validate_tx(tx, source, role):
    check(set(tx) == {'version','inputs','outputs','lockTime','subnetworkId','gas','payload','mass','verboseData'}
          and tx['verboseData'] is None and number(tx['version']) == number(tx['lockTime']) == number(tx['gas']) == 0
          and tx['subnetworkId'] == LIFECYCLE and len(tx['inputs']) == len(tx['outputs']) == 1,
          'expected a single-input native lifecycle packet')
    entry, out = tx['inputs'][0], tx['outputs'][0]
    check(set(entry) == {'previousOutpoint','signatureScript','sequence','sigOpCount','verboseData'}
          and entry['verboseData'] is out['verboseData'] is None and number(entry['sequence']) == MAX
          and number(entry['sigOpCount']) == 1 and set(out) == {'value','scriptPublicKey','verboseData'}
          and same(entry['previousOutpoint'],dict(transactionId=source['transactionId'],index=0)),
          'changed fee point or input structure')
    witness = raw(entry['signatureScript'])
    check(len(witness) == 7226 and witness[:3] == bytes.fromhex('4d1412') and any(witness[3:4630])
          and witness[4630:4634] == bytes.fromhex('014d200a')
          and dev_address(witness[4634:]) == source['address']
          and out['scriptPublicKey'] == funding.script(source['address']), 'wrong witness structure, payer or change')
    fee = number(source['amountSompi'],1) - number(out['value'],1)
    check(0 < fee <= CAPS[role] and number(tx['mass']) <= 480000 and max(funding.mass(tx)) <= 480000,
          'fee outside approved ceiling or excessive transaction Mass')
    return dict(transactionId=transaction_hash(tx, identifier=True), signedHash=transaction_hash(admitted_packet(tx,source)),
                feeSompi=fee, payloadSha256=hash_bytes(raw(tx['payload'])))


def scope_digest(parts):
    return {name:hash_bytes(value) for name,value in parts.items()}


def _directory(path):
    check(path.is_absolute() and path.resolve(strict=True) == path, 'redirected archive')
    fd = os.open(path,os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    meta = os.fstat(fd)
    if meta.st_uid != os.geteuid() or meta.st_mode & 0o077:
        os.close(fd)
        raise ValueError('expected owner-only archive')
    return fd


def _read(fd, name):
    with os.fdopen(os.open(name,os.O_RDONLY|os.O_NONBLOCK|os.O_NOFOLLOW,dir_fd=fd),'rb') as src:
        meta = os.fstat(src.fileno())
        check(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
              and not meta.st_mode & 0o077 and 0 < meta.st_size <= 8*LIMIT, 'unsafe original archive')
        data = src.read(meta.st_size+1)
        check(len(data) == meta.st_size and os.fstat(src.fileno()).st_mtime_ns == meta.st_mtime_ns
              and os.path.samestat(meta, os.stat(name,dir_fd=fd,follow_symlinks=False)), 'changed archive')
        return data


class Batches:
    def __init__(self, session, *, report, report_pin, directory):
        check(isinstance(session,gate.EarlyModel) and session.native['network'] == 'devnet-1'
              and session.native['build']['sourceCommit'] == gate.PIN
              and session.native['build']['privateIntegrationClock'] is True
              and session.native['build']['privateIntegrationConfig'] is True
              and session.funded_at == report['confirmed']['block']
              and same(session.sources,gate.funded_sources(report,report_pin,session.native['genesis'],session.peers)),
              'wrong private parent or funding checkpoint')
        self.session, self.directory, self.report_pin = session, Path(directory), report_pin
        self.pins = {}
        self.coins = {}
        for output, record in zip(report['confirmed']['outputs'], report['receipts'], strict=True):
            role = output['purpose']
            if role in CAPS:
                check(number(output['amountSompi']) == (10000000 if role == 'modelBinding' else 416625000),
                      'incorrect bootstrap source amount')
                self.coins[role] = dict(output, accepted=number(record['acceptingDaa']),
                                        acceptingBlock=digest(record['acceptingBlock']))
        check(self.coins.keys() == CAPS.keys(), 'missing purpose')
        others = {v['address'] for k,v in self.coins.items() if k not in ('committeeEnrollment','modelBinding')}
        check(len(others) == 1 and self.coins['committeeEnrollment']['address'] not in others,
              'wrong enrollment and model payer split')
        os.close(_directory(self.directory))

    def _live(self, point, stage, views):
        session = self.session
        history, peers = views['history'],views['peers']
        chain = gate.selected(history,point)
        session._ancestry(chain)
        profile = {k:session.native[k] for k in ('network','genesis','consensusParamsId','consensusScheduleId')}
        profile['sourceCommit'] = gate.PIN
        pairing = dict(identity=profile, peers=session.peers)
        check(funding.observe(pairing,history,chain,peers) == (point['sink'],point['virtual'])
              and all(v['epochBefore']=='0' for v in peers) and chain.transaction_count(point['sink']) == 1
              and point['transactions'] == 1, 'wrong setup clock, parent or observers')
        required = []
        for role in gate.GROUPS[stage]:
            src = self.coins[role]
            tid = src['transactionId']
            check(chain.accepted[tid] == src['acceptingBlock'] and chain.daa(src['acceptingBlock']) == src['accepted']
                  and chain.blue(src['acceptingBlock']) <= chain.blue(session.funded_at)
                  and chain.transactions[tid][1]['outputs'][0]['value'] == src['amountSompi']
                  and chain.transactions[tid][1]['outputs'][0]['scriptPublicKey'] == funding.script(src['address']),
                  'different confirmed model allocation')
            required.append(funding.coin(tid,0,src['amountSompi'],src['address'],src['accepted']))
        funding.reconcile(peers,chain,required,set())
        if stage == 'vote':
            prior = session.records['proposal']
            tid = prior['originals']['proposalCarrier1']['transactionId']
            _, op = chain.carrier(tid, prior['block'], through=point['sink'])
            a = session.authority
            return sha3_512(b'MISAKA/private/MAD2/MODEL_ADMISSION/proposal/v2'
                            +raw(a['block']+a['rosterMarker'])+op[8:]).hexdigest()
        return None

    def prepare(self, point, *, stage, packet, receipt, review, review_pin, views):
        s = self.session
        check(stage in gate.GROUPS and stage == s.next_stage and not s.failed and s.active is None
              and stage not in self.pins and number(point['blue']) >= self.session.funded_blue and gate.FROM <= number(point['virtual']) < gate.CLOSE
              and gate.candidate(point) < 732 and digest(point['sink']) != digest(point['parent']),
              'wrong stage, clock or repeated request')
        return self._checked(point,stage,packet,receipt,review,review_pin,self._live(point,stage,views))

    def _checked(self, point, stage, packet, receipt, review, review_pin, commitment):
        s = self.session
        check(stage not in self.pins and funding.pin(review) == review_pin, 'repeated or changed independent review')
        if stage == 'binding':
            check(isinstance(packet,dict) and set(packet) == set(JOURNAL), 'need complete native journal')
            parts = dict(packet)
        else:
            parts = {'signed-stage.json':packet}
        parts['receipt.json'] = receipt
        check(all(type(x) is bytes and 0 < len(x) <= LIMIT for x in parts.values()), 'unbounded original')
        expected = dict(version=1, sourceCommit=s.native['build']['sourceCommit'], genesis=s.native['genesis'], reportPin=self.report_pin,
                        stage=stage, point=point, files=scope_digest(parts), terms=review['terms'], rows=review['rows'])
        check(same(review,expected), 'different session, grant or original bytes')
        reply = decode(receipt)
        roles = list(gate.GROUPS[stage])
        if stage == 'binding':
            txs = binding(s.native,self.coins['modelBinding'],point,packet,reply)
        else:
            envelope = decode(packet)
            txs = envelope['transactions']
            check(same(envelope,dict(genesis=s.native['genesis'],pinned_block=point['sink'],
                       source_parent=point['parent'],transactions=txs)), 'wrong SignedStage session or point')
            if stage in ('proposal','vote'):
                check(same(txs,reply['transactions']), 'different native output and signed stage')
        check(type(txs) is list and len(txs) == len(roles), 'split or extra packet')
        rows = {k:validate_tx(t,self.coins[k],k) for k,t in zip(roles,txs,strict=True)}
        ids = [x['transactionId'] for x in rows.values()]
        check(len(set(ids)) == len(rows) and same(rows,review['rows']), 'original or exact reviewed fee changed')
        txs = [admitted_packet(t,self.coins[k]) for k,t in zip(roles,txs,strict=True)]
        fees = [r['feeSompi'] for r in rows.values()]
        axes = [sum(axis) for axis in zip(*(funding.mass(tx) for tx in txs),strict=True)]
        check(max(axes) <= 500000, 'bundle over block Mass')
        if stage == 'enroll':
            check(reply['payer'] == self.coins['committeeEnrollment']['address'], 'different enrollment payer')
        payloads = {role:raw(tx['payload']) for role,tx in zip(roles,txs,strict=True)}
        check_terms(s,stage,review['terms'],reply,payloads,ids,fees,point,commitment)
        # All bytes are existing CLI outputs, never key material or signer inputs.
        data = funding.encoded(dict(review=review, originals={k:v.hex() for k,v in parts.items()}))
        name = stage+'.original.json'
        fd = _directory(self.directory)
        try:
            with os.fdopen(os.open(name,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600,dir_fd=fd),'wb') as file:
                file.write(data)
                file.flush()
                os.fsync(file.fileno())
            os.fsync(fd)
            check(_read(fd,name) == data, 'incomplete original record')
        finally:
            os.close(fd)
        self.pins[stage] = review_pin
        return dict(kind='model',stage=stage,packets=deepcopy(txs))

    def retained(self, stage, review_pin):
        """Reopen existing evidence for reconciliation only. Does not arm or issue a packet."""
        check(stage in gate.GROUPS, 'unknown archive stage')
        fd = _directory(self.directory)
        try:
            data = _read(fd,stage+'.original.json')
        finally:
            os.close(fd)
        obj = json.loads(data,object_pairs_hook=unique_object)
        review = obj['review']
        check(data == funding.encoded(obj) and set(obj) == {'review','originals'}
              and funding.pin(review) == review_pin and review['reportPin'] == self.report_pin
              and review['stage'] == stage and review['genesis'] == self.session.native['genesis']
              and review['files'] == scope_digest({k:raw(v) for k,v in obj['originals'].items()}),
              'archived evidence differs from independent review')
        return review

    def originals(self, stage):
        rows = self.retained(stage,self.pins[stage])['rows']
        return {k:dict(transactionId=v['transactionId'],signedHash=v['signedHash']) for k,v in rows.items()}

    def check_body(self, stage, block):
        """Selected source only. The parent and EarlyModel must still check its accepting child."""
        review = self.retained(stage,self.pins[stage])
        point = review['point']
        meta, header, txs = block['verboseData'],block['header'],block['transactions']
        source, parent = digest(header['hash']),point['sink']
        ids = meta['transactionIds']
        check(meta['isChainBlock'] is True and meta['hash'] == source and meta['selectedParentHash'] == parent
              and header['parentsByLevel'][0] == [parent] and header['blueScore'] == point['blue']+1
              and header['daaScore'] == point['virtual'] and header['powAlgoId'] == 8
              and txs[0]['subnetworkId'] == '01'+'00'*19 and not txs[0]['inputs']
              and len(txs) == 1+len(review['rows']) and ids == [tx['verboseData']['transactionId'] for tx in txs]
              and len(set(ids)) == len(ids) and set(ids[1:]) == {r['transactionId'] for r in review['rows'].values()},
              'different selected source, split or extra transaction')
        for row in review['rows'].values():
            check(verify_body(block,source,row['transactionId'],row['signedHash']), 'different selected original')
        return source

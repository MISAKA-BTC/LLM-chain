"""Fabricated transaction bytes only. No active network, CLI, wallet, signer or existing session."""
from copy import deepcopy
from hashlib import sha3_512
from pathlib import Path
import struct
import sys
import tempfile
import unittest

import testnet12_tb1_edge_model_packets as m
import test_testnet12_tb1_edge_model_gate as t
from testnet12_selected_carrier import BODY, chained, root

f, g, h = m.funding, m.gate, t.h
DUMMY = b'isolated-fake-disclosure'
OPENING = dict(t.OPEN, registrationRef=sha3_512(b'MISAKA/MAD2/registered-hex64/v1'
                                                +bytes.fromhex(g.SMOL+g.INVENTORY+g.CONTAINER)+DUMMY).hexdigest())
TABLE = struct.pack('>QI',5,1)+b''.join(bytes([i])*2592 for i in range(1,5))
AUTH = dict(t.AUTH, rosterMarker=m.marker(t.GEN,TABLE))


def payer(role):
    return bytes([{'modelBinding':7,'committeeEnrollment':8}.get(role,9)])*2592


def transaction(role, source, value, payload, native=False):
    fake = bytes.fromhex('4d1412')+bytes([4])*4627+bytes.fromhex('014d200a')+payer(role)
    return dict(version=0, mass=0, lockTime=0, gas=0, verboseData=None, payload=payload.hex(),
                subnetworkId='00'*20 if native else m.LIFECYCLE,
                inputs=[dict(previousOutpoint=dict(transactionId=source,index=0),
                             signatureScript=fake.hex(),sequence=m.MAX,sigOpCount=1,verboseData=None)],
                outputs=[dict(value=value,scriptPublicKey=f.script(m.dev_address(payer(role))),verboseData=None)])


def append(history, blue, transactions=()):
    cb = dict(version=0, lockTime=0, mass=0, gas=0, inputs=[],outputs=[],subnetworkId='01'+'00'*19,
              payload=struct.pack('<Q',blue).hex())
    txs = [cb]+deepcopy(list(transactions))
    for tx in txs:
        tx['verboseData'] = dict(transactionId=m.transaction_hash(tx,identifier=True),
                                 hash=m.transaction_hash(tx),blockHash=h(blue))
    prev = history['blocks'][-1] if history['blocks'] else None
    accepted = h('initial')
    if prev:
        ids = prev['verboseData']['transactionIds']
        accepted = chained(prev['header']['acceptedIdMerkleRoot'],ids)
        history['acceptedTransactionIds'].append(dict(acceptingBlockHash=h(blue),acceptedTransactionIds=ids))
    hdr = dict(hash=h(blue),blueScore=blue,daaScore=blue//2,parentsByLevel=[[h(blue-1)]],powAlgoId=8,
               hashMerkleRoot=root([bytes.fromhex(tx['verboseData']['hash']) for tx in txs],BODY).hex(),
               acceptedIdMerkleRoot=accepted)
    meta = dict(hash=h(blue),selectedParentHash=h(blue-1),isChainBlock=True,
                transactionIds=[tx['verboseData']['transactionId'] for tx in txs])
    result = dict(header=hdr,verboseData=meta,transactions=txs)
    history['blocks'].append(result)
    return result


def setup(directory):
    report,_ = t.fixture_report()
    fees = []
    for data,record in zip(report['confirmed']['outputs'],report['receipts'],strict=True):
        role = data['purpose']
        addr = m.dev_address(payer(role))
        amount = 10000000 if role == 'modelBinding' else 416625000
        tx = transaction(role,h('input-'+role),amount,b'',True)
        fees.append(tx)
        tid = m.transaction_hash(tx,identifier=True)
        data.update(address=addr,amountSompi=amount,transactionId=tid)
        record.update(transactionId=tid,acceptingDaa=154,acceptingBlock=h(308))
    history = dict(blocks=[],acceptedTransactionIds=[])
    append(history,307,fees)
    append(history,308)
    native = deepcopy(t.PROFILE)
    native['build']['privateIntegrationConfig'] = True
    session = g.EarlyModel(funded_point=t.point(308),native=native,plan=t.PLAN,peers=t.PEERS,opening=OPENING,
                          minimum=dict(weight=2,availableSompi=20,availableBlockUnits=4),
                          report=report,report_pin=f.pin(report))
    return m.Batches(session,report=report,report_pin=f.pin(report),directory=directory), history


def binding_fixture(batches, tx, point, tid):
    src = batches.coins['modelBinding']
    op = tx['inputs'][0]['previousOutpoint']
    req = dict(version=1,purpose='ordinary-palw-lifecycle-carrier',genesis=t.GEN,
               consensusParamsId=t.PROFILE['consensusParamsId'],consensusScheduleId=t.PROFILE['consensusScheduleId'],
               objectDigest=f.jd(list(bytes.fromhex(tx['payload'])[2:])),payerScriptPublicKey=f.script(src['address']),
               feeOutpoint=op,maximumTotalFeeSompi=5000000,reviewedTip=point['sink'],allowDuplicate=False)
    mass = f.mass(tx)[0]
    scope = dict(version=1,binding=f.jd(req,False))
    intent = dict(scope,request=m.decode(f.encoded(req)))
    payload = dict(nativeTransactionHex=m.pack_tx(tx).hex(),transactionId=tid,fundingAmount=src['amountSompi'],
                   feeSompi=100,computeMass=mass,virtualDaaScore=point['virtual'])
    done = dict(scope,request=f.jd(intent,False),payload=payload,payload_digest=f.jd(payload))
    files = dict(zip(m.JOURNAL,map(f.encoded,(scope,intent,done)),strict=True))
    receipt = dict(ok=True,dry_run=True,signed=True,submitted=False,already_in_mempool=False,
                   funding=op['transactionId']+':0',maximum_total_fee_sompi=5000000,total_fee_sompi=100,
                   carriers=[dict(txid=tid,payload_bytes=len(bytes.fromhex(tx['payload'])),compute_mass=mass,fee_sompi=100)])
    return files,receipt


def view(b, history, p):
    identity = {k:b.session.native[k] for k in ('network','genesis','consensusParamsId','consensusScheduleId')}
    identity['sourceCommit'] = g.PIN
    entries = [f.coin(x['transactionId'],0,x['amountSompi'],x['address'],154) for x in b.coins.values()]
    peers = [dict(peer=name,identity=identity,synced=True,stable=True,sink=p['sink'],virtual=p['virtual'],
                  epochBefore='0',epochAfter='0',prefixSha256=f.pin(history),pendingInputs=[],locked=[],reserved=[],
                  entries=deepcopy(entries)) for name in t.PEERS]
    return dict(history=history,peers=peers)


class Bundles(unittest.TestCase):
    def setUp(self):
        archive = tempfile.TemporaryDirectory()
        self.addCleanup(archive.cleanup)
        self.b, self.history = setup(Path(archive.name).resolve())
        self.marker = None

    def prepare_inputs(self, stage):
        position = list(g.GROUPS).index(stage)
        p = dict(t.point(308+2*position),transactions=1)
        payloads = t.packets(stage)
        terms = {}
        if stage == 'binding':
            payloads['modelBinding'] = payloads['modelBinding'].ljust(3+14740+4,b'\x00')
        elif stage == 'enroll':
            terms = deepcopy(AUTH)
            payloads['committeeEnrollment'] += (b'plan'+bytes.fromhex(AUTH['policy'])
                                                +struct.pack('>Q',AUTH['version'])+TABLE)
        elif stage == 'proposal':
            terms = dict(deadlineExclusive=300,proposalId=h('proposal'))
            payloads['proposalCarrier2'] += DUMMY
            payloads['proposalCarrier1'], self.commitment = m.proposal_wire(
                OPENING, self.b.session.authority, terms, payloads['proposalCarrier2'])
        elif stage == 'vote':
            rows = b''.join(struct.pack('>I',k)+bytes(4627) for k in range(3))
            ballot = sha3_512(b'MISAKA/private/MAD2/MODEL_ADMISSION/ballot/v2'
                              +bytes.fromhex(self.commitment+h(313))+bytes([1])).digest()
            self.marker = sha3_512(b'MISAKA/private/MAD2/MODEL_ADMISSION/quorum/v2'+ballot+rows).hexdigest()
            terms = dict(anchor=h(313),decisionMarker=self.marker,yes=True,deadlineExclusive=300)
            payloads['quorumCarrier'] = b'MAD2QC03'+TABLE+bytes.fromhex(h(313))+bytes([1])+rows
        txs, rows = [], {}
        for role, payload in payloads.items():
            src = self.b.coins[role]
            tx = transaction(role,src['transactionId'],src['amountSompi']-100,payload)
            txs.append(tx)
            rows[role]=dict(transactionId=m.transaction_hash(tx,identifier=True),signedHash=m.transaction_hash(dict(tx,mass=4 if role=='modelBinding' else 0)),
                            feeSompi=100,payloadSha256=m.hash_bytes(payload))
        ids = [x['transactionId'] for x in rows.values()]
        packet = f.encoded(dict(genesis=t.GEN,pinned_block=p['sink'],source_parent=p['parent'],transactions=txs))
        if stage == 'binding':
            packet, receipt = binding_fixture(self.b,txs[0],p,ids[0])
        elif stage == 'enroll':
            receipt = dict(pinnedBlock=p['sink'],transactionId=ids[0],committeeConsentTransactionId=ids[1],
                           feeSompi=100,containerRoot=g.CONTAINER,**{'class':g.SMOL},payer=self.b.coins['committeeEnrollment']['address'])
        elif stage in ('proposal','vote'):
            receipt = dict(point=p['parent'],selectedParent=p['parent'],reviewDaa=p['daa'],transactions=txs,
                           commitment=self.commitment,**terms)
            if stage == 'proposal':
                receipt.update(descriptor=OPENING['descriptor'],transactionIds=ids,generation=1)
            else:
                receipt.update(transactionId=ids[0])
        else:
            receipt = dict(pinnedBlock=p['sink'],transactionId=ids[0],feeSompi=100,model=g.SMOL,descriptor=OPENING['descriptor'],
                           sequence=1,seasoningEpochs=1,assignedSompi=t.AMOUNT)
        receipt = f.encoded(receipt)
        parts = dict(packet) if stage == 'binding' else {'signed-stage.json':packet}
        parts['receipt.json'] = receipt
        review = dict(version=1,sourceCommit=g.PIN,genesis=t.GEN,reportPin=self.b.report_pin,stage=stage,point=p,
                      files=m.scope_digest(parts),terms=terms,rows=rows)
        return dict(point=p,stage=stage,packet=packet,receipt=receipt,review=review,review_pin=f.pin(review),
                    views=view(self.b,self.history,p))

    def docs(self, p, index):
        views = t.views(p,index)
        for v in views.values():
            adm = v['model']
            if index >= 2:
                adm['authority'] = dict(AUTH,block=h(311))
            if index == 3:
                adm['model'].update(pendingAdmissionOpening=OPENING,pendingAdmissionAuthority=adm['authority'])
            if index >= 4:
                adm['model'].update(effectiveAdmissionOpening=OPENING,effectiveAdmissionAuthority=adm['authority'],
                                    effectiveAdmissionMarker=self.marker)
        return views

    def advance(self, stage):
        args = self.prepare_inputs(stage)
        result = self.b.prepare(**args)
        self.assertEqual(set(result),{'kind','stage','packets'})
        self.assertEqual((result['kind'],result['stage']),('model',stage))
        i = list(g.GROUPS).index(stage)
        p = args['point']
        self.b.session.pin(p,self.docs(p,i),stage=stage,originals=self.b.originals(stage),terms=args['review']['terms'])
        block = append(self.history,p['blue']+1,result['packets'])
        self.b.check_body(stage,block)
        child = dict(t.point(p['blue']+2),transactions=1)
        append(self.history,p['blue']+2)
        self.b.session.accepted(child,self.history,self.docs(child,i+1))
        return block

    def test_preflight_vote_fee(self):
        self.assertEqual(m.quorum_fee(3),531837)
        self.assertEqual(m.quorum_fee(4),589725)
        self.assertLessEqual(m.quorum_fee(3),m.CAPS['quorumCarrier'])
        self.assertGreater(m.quorum_fee(4),m.CAPS['quorumCarrier'])
        self.assertEqual(m.private_vote_slots(),[0,1,2])
        with self.assertRaises(ValueError):
            m.quorum_fee(2)

    def test_contextual_binding_mass(self):
        src = dict(transactionId=h(37),address=m.dev_address(payer('modelBinding')),amountSompi=10000000)
        tx = transaction('modelBinding',src['transactionId'],9588150,b'x')
        packet = m.admitted_packet(tx,src)
        self.assertEqual((tx['mass'],packet['mass']),(0,17181))
        self.assertEqual(m.admitted_packet(packet,src),packet)
        self.assertEqual(m.transaction_hash(tx,identifier=True),m.transaction_hash(packet,identifier=True))
        self.assertNotEqual(m.transaction_hash(tx),m.transaction_hash(packet))
        self.assertEqual(m.validate_tx(tx,src,'modelBinding')['signedHash'],m.transaction_hash(packet))
        with self.assertRaises(ValueError):
            m.admitted_packet(dict(tx,mass=17182),src)

    def test_five_stages_seven_originals(self):
        for stage in g.GROUPS:
            self.advance(stage)
        self.assertIsNone(self.b.session.next_stage)
        self.assertEqual(sum(len(self.b.originals(stage)) for stage in g.GROUPS),7)

    def test_split_or_changed_companion(self):
        self.advance('binding')
        for stage in ('enroll','proposal'):
            block = self.advance(stage)
            bad = deepcopy(block)
            bad['transactions'].pop()
            with self.assertRaises(ValueError):
                self.b.check_body(stage,bad)
            bad = deepcopy(block)
            bad['transactions'][2]['inputs'][0]['signatureScript'] = '00'
            with self.assertRaises(ValueError):
                self.b.check_body(stage,bad)

    def test_archive_is_one_shot_and_rechecked(self):
        args = self.prepare_inputs('binding')
        self.b.prepare(**args)
        with self.assertRaises(ValueError):
            self.b.prepare(**args)
        saved = self.b.directory/'binding.original.json'
        saved.write_bytes(saved.read_bytes()+b' ')
        with self.assertRaises(ValueError):
            self.b.originals('binding')

    def test_preflight_stop(self):
        for name in ('witness','mempool','lock','changed grant','wrong review','off branch','lost intent','mixed import'):
            with self.subTest(name=name):
                args = self.prepare_inputs('binding')
                peer = args['views']['peers'][-1]
                if name == 'witness':
                    args['packet'][m.JOURNAL[-1]] += b' '
                elif name in ('mempool','lock'):
                    peer['pendingInputs' if name == 'mempool' else 'locked'] = [self.b.session.sources['modelBinding']]
                elif name == 'changed grant':
                    peer['entries'][0]['utxoEntry']['amount'] -= 1
                elif name == 'wrong review':
                    args['review']['rows']['modelBinding']['feeSompi'] += 1
                elif name == 'off branch':
                    peer['sink'] = h(11)
                elif name == 'lost intent':
                    del args['packet'][m.JOURNAL[1]]
                else:
                    peer['epochAfter'] = '1'
                with self.assertRaises(ValueError):
                    self.b.prepare(**args)
                self.assertEqual(list(self.b.directory.iterdir()),[])

    def test_resealed_redirected_or_overspent_fee(self):
        self.advance('binding')
        for name in ('recipient','excess','outpoint','witness','split','source'):
            with self.subTest(name=name):
                args = self.prepare_inputs('enroll')
                envelope = m.decode(args['packet'])
                tx = envelope['transactions'][0]
                if name == 'recipient':
                    tx['outputs'][0]['scriptPublicKey'] = '0000'
                elif name == 'excess':
                    tx['outputs'][0]['value'] = 1
                elif name == 'outpoint':
                    tx['inputs'][0]['previousOutpoint']['index'] = 1
                elif name == 'witness':
                    tx['inputs'][0]['signatureScript'] = '00'*7226
                elif name == 'split':
                    envelope['transactions'].pop()
                else:
                    envelope['source_parent'] = h('wrong parent')
                args['packet'] = f.encoded(envelope)
                args['review']['files']['signed-stage.json'] = m.hash_bytes(args['packet'])
                args['review_pin'] = f.pin(args['review'])
                with self.assertRaises(ValueError):
                    self.b.prepare(**args)


if __name__ == '__main__':
    unittest.main()

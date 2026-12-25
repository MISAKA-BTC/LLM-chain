"""Fake native journal and carrier bytes. No network, keys or signing."""
from hashlib import blake2b
from pathlib import Path
from struct import pack
from tempfile import TemporaryDirectory
from unittest import TestCase

import testnet12_tb1_edge_audit as audit
from testnet12_mad2_payments import retained, canonical
from testnet12_tb1_trial_fleet import _transaction, carrier
from test_testnet12_tb1_trial_fleet import transaction
from test_testnet12_tb1_edge_float import digest


def group_bytes(policy,records):
    body = bytes(4)+b'TB1FEE02'+bytes([len(records)])+b''.join(records)
    return policy + blake2b(policy+bytes(8)+body).digest()+body


class Sponsor(TestCase):
    def setUp(self):
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.owner = digest(7)
        self.dir = root/('edge-sponsor-'+self.owner)
        self.dir.mkdir(mode=0o700)
        inventory = {n:dict(authorized_sources=[dict(transactionId=digest(n),index=i+16)
                        for i in range(13 if n in (5,6) else 5)]) for n in range(2,8)}
        self.audit = audit.SponsorAudit(inventory,root)
        self.epoch = 3
        self.point = dict(sink=digest(8),virtual=29)
        self.child = dict(sink=digest(11),daa=30)
        self.phase = dict(point=digest(11),generation=2,assignment=self.owner,role=dict(round=digest(12)),paid=None)
        sources = inventory[2]['authorized_sources']
        names = ['edge-booking-'+digest(13)+'.packet']+[audit.booking.consistency(2,d,0)[0] for d in range(4)]
        self.entries = [dict(outpoint=audit.booking.point(src),assignment=self.owner,packet=name)
                        for src,name in zip(sources,names,strict=True)]
        public = bytes(2592)
        payer = blake2b(public,key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
        self.terms = dict(genesis=digest(10),fee_plan=digest(9),payer=payer,authorized_sources=sources,
                          maximum_actions=5,confirmed_change=None,maximum_fee_per_action_sompi=audit.CAP,
                          maximum_total_fees_sompi=5*audit.CAP,maximum_signed_bytes=5<<20,
                          maximum_reserved_input_sompi=5*audit.FLOAT,not_before_daa=22,expires_daa=40)
        self.policy = bytes([31])*64
        report = dict(assignment=self.owner,feePlan=digest(9),authority=self.policy.hex(),outputs=5)
        signed = canonical(dict(terms=self.terms))
        fees = dict(entries=self.entries)
        retained(self.dir/audit.setup.FILES[audit.setup.POLICY],signed)
        retained(self.dir/audit.setup.FILES['common-fees'],canonical(fees))
        self.audit.attach(2,root,self.owner,report,self.terms,fees,signed,self.point,self.epoch)
        booking = (b'TB1EBK01'+bytes([8])*64+bytes(96)+bytes([7])*64+pack('<H',4)
                   +b''.join(bytes([2])*64+pack('<I',17+i) for i in range(4))+pack('<H',1)+bytes(88)
                   +pack('<BQ',4,4*audit.CAP)+b''.join(bytes([2,i,0])+bytes.fromhex(payer)
                   +pack('<QQQQ',100,audit.FLOAT-100,25,audit.CAP) for i in range(4))
                   +pack('<H',1)+public+bytes(4627))
        self.records,self.txs = [],[]
        for i,entry in enumerate(self.entries):
            tx = transaction(i,witness='42'*7226)
            wire = booking if i==0 else b'TB1VSP03'+bytes([12])*64+bytes([9])*64+pack('>IIB',i-1,0,2)+bytes(4627)
            tx['payload'] = wire.hex()
            tx['inputs'][0]['previousOutpoint'] = sources[i]
            tx['outputs'] = [dict(value=audit.FLOAT-100,scriptPublicKey='000076c440'+payer+'88a6')]
            tx['verboseData'] = dict(transactionId=carrier.transaction_hash(tx,identifier=True),hash=carrier.transaction_hash(tx))
            action = audit.action_id(self.terms['genesis'],entry)
            original = audit.signed_record(tx)
            binding = bytes([100+i])*64
            retained(self.dir/f'funded-action-{action}.intent',binding)
            retained(self.dir/f'funded-action-{action}.signed',original)
            self.records.append(bytes.fromhex(action)+binding+pack('<I',1)+bytes([2])*64+
                pack('<IBQQQ',16+i,5 if i else 0,100,audit.FLOAT,len(original)-64)+bytes([8])*64+pack('<QQ',3,29))
            self.txs.append(tx)
        self.path = self.dir/f'autonomous-reservation-{self.policy.hex()}-0'
        retained(self.path,group_bytes(self.policy,self.records))

    def book(self):
        tx = self.txs[0]
        self.audit.settle(tx,_transaction(tx),self.child,self.phase)

    def test_sponsor_progress_cannot_grant_or_redirect(self):
        expected = dict(parent=self.point['sink'], assignment=self.owner, authority=self.policy.hex(),
                        inputs=[e['outpoint'] for e in self.entries])
        phase = self.audit.booking_phase
        self.assertEqual(phase(expected, self.point), 0)
        with self.assertRaisesRegex(ValueError, 'changed pending'):
            phase(dict(expected, authority=digest(12)), self.point)
        action = audit.action_id(self.terms['genesis'], self.entries[0])
        stem = 'edge-consent-'+action
        retained(self.dir/(stem+'.intent'), bytes(64))
        self.assertEqual(phase(expected, self.point), 1)
        retained(self.dir/(stem+'.signed'), bytes(4627))
        self.assertEqual(phase(expected, self.point), 5)
        self.assertEqual(self.audit.accepted, {})
        (self.dir/(stem+'.signed')).unlink()
        (self.dir/(stem+'.signed')).symlink_to(self.path)
        with self.assertRaisesRegex(ValueError,'unsafe sponsor'):
            phase(expected, self.point)

    def test_expense_only_after_receipt(self):
        tx = self.txs[0]
        self.audit.inspect(tx,_transaction(tx))
        self.assertEqual(self.audit.summary()['paidSompi'],0)
        self.book()
        self.assertEqual(self.audit.summary()['unspentReservedSompi'],400)
        for tx in self.txs[1:]:
            self.audit.settle(tx,_transaction(tx),dict(sink=digest(21),daa=35))
        self.assertEqual(self.audit.summary(),dict(booked=[2],accepted=5,paidSompi=500,unspentReservedSompi=0))
        with self.assertRaisesRegex(ValueError,'reused sponsor'):
            self.book()

    def test_premature_consistency(self):
        with self.assertRaisesRegex(ValueError,'unbooked'):
            self.audit.inspect(self.txs[1],_transaction(self.txs[1]))

    def test_group_mutations(self):
        for offset in (0,128,132,196,200,201,209,225,289,297):
            records = list(self.records)
            item = bytearray(records[3])
            item[offset] ^= 1
            records[3] = bytes(item)
            self.audit.groups[2]['pin'] = None
            self.path.write_bytes(group_bytes(self.policy,records))
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                self.book()

    def test_paid_thirteen(self):
        records = list(self.records)
        entries = list(self.entries)
        terms = dict(self.terms,maximum_actions=13,maximum_total_fees_sompi=13*audit.CAP,
                     maximum_signed_bytes=13<<20,maximum_reserved_input_sompi=13*audit.FLOAT,
                     authorized_sources=list(self.terms['authorized_sources']))
        for i in range(8):
            src = dict(transactionId=digest(2),index=21+i)
            terms['authorized_sources'].append(src)
            entry = dict(assignment=digest(29),packet=audit.booking.consistency(i//4,i%4,0)[0],
                         outpoint=audit.booking.point(src))
            entries.append(entry)
            record = bytearray(records[1])
            record[:64] = bytes.fromhex(audit.action_id(terms['genesis'],entry))
            record[196:200] = pack('<I',21+i)
            records.append(bytes(record))
        def decode(data):
            return audit.decode_group(data,self.policy.hex(),terms,entries,self.point,self.epoch)
        group = group_bytes(self.policy,records)
        self.assertEqual(len(decode(group)),13)
        for bad in (group[:-1],group_bytes(self.policy,records[:-1]),group_bytes(self.policy,records[::-1])):
            with self.assertRaises(ValueError):
                decode(bad)

    def test_changed_intent_and_reuse_of_change(self):
        self.book()
        tx = self.txs[1]
        action = audit.action_id(self.terms['genesis'],self.entries[1])
        (self.dir/f'funded-action-{action}.intent').write_bytes(bytes(64))
        with self.assertRaisesRegex(ValueError,'original'):
            self.audit.inspect(tx,_transaction(tx))
        change = self.txs[0]['verboseData']['transactionId']+':0'
        with self.assertRaisesRegex(ValueError,'change'):
            self.audit.inspect(tx,dict(_transaction(tx),inputs=[change]))

    def test_mutated_witness(self):
        tx = self.txs[0]
        tx['inputs'][0]['signatureScript']='44'*7226
        tx['verboseData']['hash']=carrier.transaction_hash(tx)
        with self.assertRaisesRegex(ValueError,'signed original'):
            self.book()

    def test_wrong_round(self):
        self.phase['role']['round']=digest(24)
        self.book()
        with self.assertRaisesRegex(ValueError,'different sponsor duty'):
            self.audit.inspect(self.txs[1],_transaction(self.txs[1]))

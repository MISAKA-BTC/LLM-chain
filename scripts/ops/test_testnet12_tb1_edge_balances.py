"""Real transaction hashes, private fake journals and in-memory peers."""
from pathlib import Path
from struct import pack
from testnet12_tb1_edge_balances import Journal
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase

import test_testnet12_tb1_edge_standby as standby
from test_testnet12_tb1_edge_float import wire, digest, session_inventory
from testnet12_tb1_trial_fleet import _transaction
from testnet12_tb1_edge_balances import Balances, CAP, ACTIONS, signed_record, retained
from testnet12_tb1_edge_audit import SponsorAudit


class FeeLedger(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.fx = f = standby.Standby()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.policies = {}
        for i,r in f.rows.items():
            (self.root/f'holder-{i}').mkdir(mode=0o700)
            tx = r['split']['transaction']
            tid = tx['verboseData']['transactionId']
            self.policies[i] = dict(payer=tx['outputs'][0]['scriptPublicKey'][10:-4],
                maximum_actions=ACTIONS,maximum_fee_per_action_sompi=CAP,maximum_total_fees_sompi=ACTIONS*CAP,
                maximum_signed_bytes=ACTIONS*(1<<20),
                authorized_sources=[dict(transactionId=tid,index=j) for j in range(16)])
        self.audit = SponsorAudit(session_inventory(f.rows,f.installed,f.payer,6),self.root)
        self.journals = {i:Journal(self.root/f'holder-{i}',dict(operation_policy=digest(77),
            not_before_daa=0,expires_daa=200),self.policies[i],digest(70)*3) for i in range(8)}
        self.ledger = Balances(self.root,f.rows,self.policies,self.audit,self.root,self.journals)
        self.child = dict(f.row,transactions=1)
        self.fleet = SimpleNamespace(ids=tuple(range(8)),epochs=[0]*8,fleet=f.ctrl.fleet,
                     _all=lambda read: [read(p) for p in f.ctrl.peers]*2)
        f.ctrl.fleet.return_value = self.child

    def test_request_reserve_survives_reconcile_and_is_not_spendable(self):
        f = self.fx
        f.rows[4] = standby.fixture(4,bytes([71])*2592)
        split = f.rows[4]['split']
        tid = split['transaction']['verboseData']['transactionId']
        for coin in split['reads'][0]['outpoints'][1:]:
            f.coins[coin['outpoint']] = coin
        self.policies[4]['authorized_sources'] = [dict(transactionId=tid,index=i) for i in range(16)]
        sponsor = SponsorAudit(session_inventory(f.rows,f.installed,f.payer,6),self.root)
        ledger = Balances(self.root,f.rows,self.policies,sponsor,self.root,self.journals)
        reserve = tid+':26'
        self.assertEqual(len(ledger.unspent),175)
        self.assertNotIn(reserve,ledger.owners)
        self.assertNotIn(reserve,sponsor.origins)
        from testnet12_tb1_edge_drive import check_index
        index = {k:dict(utxoEntry=dict(amount=v,scriptPublicKey=s,isCoinbase=False))
                 for k,(v,s) in ledger.unspent.items() if k in ledger.owners or k==reserve}
        check_index(index,{},ledger)
        with self.assertRaisesRegex(ValueError,'source reused'):
            check_index(index,{reserve:index[reserve]},ledger)
        with self.assertRaisesRegex(ValueError,'unexpected indexed coins'):
            check_index({k:v for k,v in index.items() if k!=reserve},{},ledger)
        ledger.reconcile(self.fleet,self.child)
        for tag in ('TB1VSP03','WALLET01','MODEL001'):
            with self.assertRaises(ValueError):
                ledger.inspect({},dict(inputs=[reserve],tag=tag))
        f.coins[reserve]['present'] = False
        with self.assertRaisesRegex(ValueError,'missing or different duty change'):
            ledger.reconcile(self.fleet,self.child)

    def packet(self,i,source,fee):
        tid,j = source.split(':')
        value,script = self.ledger.unspent[source]
        tx = wire(dict(transactionId=tid,index=int(j)),[dict(value=value-fee,scriptPublicKey=script)],
                  b'TB1VSP03'.hex()+'01')['transaction']
        stem = self.root/f'holder-{i}'/('funded-action-'+tx['verboseData']['transactionId'])
        retained(stem.with_suffix('.intent'),bytes([1])*64)
        body = signed_record(tx)
        retained(stem.with_suffix('.signed'),body)
        holder = stem.parent
        suffix = digest(77)+'-'+str(len(list(holder.glob('autonomous-reservation-*'))))
        action = bytes.fromhex(tx['verboseData']['transactionId'])
        key = bytes.fromhex(tid)+pack('<I',int(j))
        raw = (action+bytes([1])*64+pack('<I',1)+key+bytes(1)+pack('<QQQ',fee,value,len(body)-64)
               +bytes([99])*64+pack('<QQ',0,70))
        retained(holder/('autonomous-reservation-'+suffix),raw)
        retained(holder/('tb1-source-v1-'+suffix),action+key+pack('<Q',value))
        retained(holder/('tb1-child-'+action.hex()),bytes.fromhex(digest(70)*3+digest(16))+action)
        return tx

    def test_child_confirmation_and_change(self):
        ledger = self.ledger
        owners = ledger.owners
        source = next(iter(owners))
        tx = self.packet(0,source,300)
        change = tx['verboseData']['transactionId']+':0'
        prepared = ledger.prepare([tx],_transaction)
        self.assertIn(source,owners)
        self.assertNotIn(change,owners)
        ledger.commit(prepared,self.child)
        self.assertIs(owners,ledger.owners)
        self.assertNotIn(source,owners)
        self.assertEqual(owners[change],0)
        self.fx.coins[change] = dict(outpoint=change,present=False)
        with self.assertRaises(ValueError):
            ledger.prepare([tx],_transaction)
        with self.assertRaises(ValueError):
            ledger.reconcile(self.fleet,self.child)
        coin = self.fx.coins.pop(source)
        self.fx.coins[change] = dict(coin,outpoint=change,amount=coin['amount']-300)
        ledger.reconcile(self.fleet,self.child)
        again = self.packet(0,change,400)
        ledger.commit(ledger.prepare([again],_transaction),dict(self.child,sink=digest(72)))
        self.assertEqual(ledger.fees[0],700)
        self.assertEqual(len(ledger.unspent),174)

    def test_reservation_and_intent_are_rechecked(self):
        tx = self.packet(0,next(iter(self.ledger.owners)),300)
        self.ledger.prepare([tx],_transaction)
        for pat in ('*.intent','autonomous-reservation-*','tb1-source-v1-*','tb1-child-*'):
            file, = (self.root/'holder-0').glob(pat)
            raw = file.read_bytes()
            file.write_bytes(raw[:-1]+bytes([raw[-1]^1]))
            with self.assertRaises(ValueError):
                self.ledger.prepare([tx],_transaction)
            file.write_bytes(raw)
        self.assertFalse(self.ledger.spent)

    def test_over_budget_batch_and_duplicate_do_not_change_inventory(self):
        first,second = list(self.ledger.owners)[:2]
        tx = self.packet(0,first,10)
        self.ledger.counts[0] = ACTIONS-1
        for other in (tx,self.packet(0,second,10),self.packet(0,second,CAP+1)):
            with self.assertRaises(ValueError):
                self.ledger.prepare([tx,other],_transaction)
            self.assertFalse(self.ledger.spent)
            self.assertIn(first,self.ledger.owners)

    def test_refuse_foreign_spends(self):
        source = next(iter(self.ledger.owners))
        with self.assertRaises(ValueError):
            self.ledger.inspect(None,dict(inputs=[source],tag='FOW1FN01'))
        with self.assertRaises(ValueError):
            self.ledger.inspect(None,dict(inputs=[next(iter(self.audit.origins))],tag='TB1VSP03'))

    def test_missing_sponsor_and_partial_read(self):
        self.ledger.reconcile(self.fleet,self.child)
        key = next(iter(self.audit.origins))
        self.fx.coins[key]['amount'] += 1
        with self.assertRaises(ValueError):
            self.ledger.reconcile(self.fleet,self.child)
        self.fx.coins[key]['amount'] -= 1
        self.fleet._all = lambda read: [read(p) for p in self.fx.ctrl.peers]
        with self.assertRaises(ValueError):
            self.ledger.reconcile(self.fleet,self.child)

"""Synthetic RPCs, dummy witness bytes and fake CLI file writes. No keys or subprocesses."""
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import testnet12_tb1_edge_payments as pay
from test_testnet12_tb1_edge_capture import Recorded
from test_testnet12_tb1_edge_confirmed import Trial

f = pay.f


class PaymentsTest(unittest.TestCase):
    def setUp(self):
        self.home = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.root = self.home / 'funds'
        self.events = []
        self.registered = []
        self.case = ''
        self.t = t = Trial()
        for name in ('paid-genesis-v2.borsh', 'economics.json', 'generation.json'):
            pay.exclusive(self.home / name, name.encode())
        def digest(name):
            return sha256(name.encode()).hexdigest()
        self.enterContext(patch.object(pay, 'ECONOMICS', digest('economics.json')))
        self.cfg = dict(profile=['devnet-1', str(self.home/'paid-genesis-v2.borsh'),
                         digest('paid-genesis-v2.borsh'), str(self.home/'economics.json')],
                        extra=['--tb1-generation-rules', str(self.home/'generation.json'), digest('generation.json')],
                        build=dict(commit=pay.gate.COMMIT), ports=[[1111, 2222, 3333]], heartbeatAddress=t.p['payer'])
        t.p['manifestSha256'] = self.cfg['profile'][2]
        t.pin = f.pin(t.p)
        native = t.setup['plan']['installed']
        native.update(t.p['identity'], shortCourtProfile=False, manifestSha256=t.p['manifestSha256'],
                      tb1Generation=dict(inputSha256=self.cfg['extra'][2]))
        self.peers = [Recorded() for _ in range(8)]
        self.fleet = pay.audit.Fleet(self.peers, native, t.p['peers'], [object() for _ in range(8)], 1, lambda:None)
        self.fleet.epochs = [0]*8
        self.enterContext(patch.object(f, 'prepare', return_value=t.p))
        self.reader = self.capture()
        self.payments = self.create()
        self.refresh()

    def capture(self):
        return pay.audit.Capture(self.fleet, self.t.setup, [], [], [1,2], self.t.pin)

    def create(self):
        return pay.Payments(self.reader, self.root, cfg=self.cfg, plan_pin=self.t.pin,
                            invoke=self.fake, state=self.state, reserve=self.reserve, guard=lambda:None)

    def refresh(self):
        d = self.t.inputs()
        for peer, capture in zip(self.peers, d['captures'], strict=True):
            peer.data = capture
        block = self.t.history['blocks'][-1]
        header = block['header']
        self.point = dict(blue=header['blueScore'], daa=header['daaScore'], sink=header['hash'],
                          virtual=d['captures'][0]['before']['dag']['virtualDaaScore'],
                          parent=block['verboseData']['selectedParentHash'], transactions=len(block['transactions']))
        self.fleet.fleet = lambda *,synced:self.point

    def state(self, point):
        self.assertEqual(point, self.point)
        book = dict(planSha256=self.t.pin, block=point['sink'], inventory=self.registered,
                    protected=self.t.protected, reserved=[])
        if self.case == 'collision' and self.registered:
            book['reserved'].append(self.t.utxos[-1]['outpoint'])
        return dict(holder_originals=self.t.originals, reservations=book, reservation_pin=f.pin(book))

    def reserve(self, r):
        self.assertEqual(r['journal'], {})
        self.assertNotIn(r['journalId'], self.registered)
        self.registered.append(r['journalId'])

    def fake(self, argv, *, cwd, stage, signing):
        self.assertEqual(cwd, self.root)
        self.assertEqual(stage, self.t.p['chain']['purposes'][len(self.t.records)])
        prefix = ['--network', 'devnet-1', '--rpc', '127.0.0.1:2222', '--paid-devnet-profile',
                  *self.cfg['profile'][1:], *self.cfg['extra'], '--output', 'json']
        self.assertEqual(argv[:len(prefix)], prefix)
        args = argv[len(prefix):]
        self.events.append((stage, signing))
        q = self.t.quote()
        amount = str(q['amountSompi']//10**8)+'.'+str(q['amountSompi']%10**8).zfill(8)
        outpoint = pay.gate._token(q['exactOutpoint'])
        tag = q['genesis']+'/'+outpoint.replace(':', '-')
        path = tag+'/quote.json'
        if not signing:
            self.assertEqual(args, ['wallet','quote-send','--from',q['from'],'--to',q['to'],'--amount',amount,
                                    '--outpoint',outpoint,'--maximum-fee-sompi','500000','--out',path])
            if self.case == 'over':
                q['feeSompi'] = 500001
            pay._save(cwd/path, q)
            return dict(ok=True, unsigned=True, withinLimits=True, quote=q, out=path,
                        privateKeysRead=0, signaturesCreated=0, transactionsSubmitted=0)
        self.assertEqual(args, ['wallet','send','--key-stdin','--to',q['to'],'--amount',amount,
                                '--outpoint',outpoint,'--quote',path,'--signing-journal',tag+'/native','--yes'])
        registered = self.registered if self.payments.reserve == self.reserve else self.payments.inventory
        self.assertEqual(registered[-1], tag)
        self.assertTrue((cwd/tag/'dispatch.json').is_file())
        self.t.add()
        native = cwd/tag/'native'
        pay._mkdir(native)
        for k,v in self.t.records[-1]['journal'].items():
            if k == 'wallet-send.completed.json' and self.case == 'intent':
                raise TimeoutError()
            pay._save(native/k, v)
        if self.case == 'lost':
            raise TimeoutError()
        reply = {k:q[k] for k in ('from','to','amountSompi','feeSompi','changeSompi')}
        return dict(reply, ok=True, dryRun=False, inputs=1, txid=self.t.sealed[-1]['transactionId'],
                    alreadyInMempool=self.case == 'prior')

    def recover(self):
        return pay.reconcile(self.capture(), self.root, self.point, plan_pin=self.t.pin,
                             state=self.state, guard=lambda:None)

    def test_49_payments_with_duty(self):
        for i in range(49):
            if i == 1:
                self.t.role()
                self.refresh()
            bundle = self.payments.issue(self.point)
            got = deepcopy(self.t.history['blocks'][-2]['transactions'][1])
            got.pop('verboseData')
            self.assertEqual(bundle, dict(kind='wallet', stage=self.t.records[-1]['label'], packets=[got]))
            with self.assertRaises(ValueError):
                self.payments.issue(self.point)
            self.refresh()
            self.assertEqual(self.payments.accept(self.point), self.t.sealed[-1])
        report = self.payments.finish(self.point)
        self.assertEqual(report['status'], 'CONFIRMED')
        self.assertEqual(report['feeSompi'], 49*250000)
        self.assertEqual(self.registered, self.t.inventory)
        self.assertEqual(len(self.events), 98)
        self.assertEqual(self.recover()['observed'], 'CONFIRMED')
        with self.assertRaises(ValueError):
            self.payments.issue(self.point)

    def test_independent_dispatch_inventory(self):
        ledger = pay.DispatchLog(self.home / 'dispatch', self.t.p, self.t.pin)
        def reserve(record):
            ledger.reserve(record)
            self.registered = ledger.inventory()
        self.payments.reserve = reserve
        self.payments.issue(self.point)
        self.refresh()
        self.payments.accept(self.point)
        self.payments.issue(self.point)
        self.assertEqual(ledger.inventory(), self.t.inventory)
        with self.assertRaises(ValueError):
            ledger.reserve(pay._read(ledger.root/'01.json'))
        (ledger.root/'01.json').unlink()
        with self.assertRaises(ValueError):
            ledger.inventory()

    def holder_book(self):
        from types import SimpleNamespace
        t = self.t
        genesis = t.p['identity']['genesis']
        expected = {i:(dict(genesis=genesis), dict(genesis=genesis,
                       authorized_sources=[p for p in t.protected if p['index'] < 16][i*16:(i+1)*16]), None) for i in range(8)}
        originals = SimpleNamespace(expected=expected, check=lambda:t.originals)
        return pay.ReservationBook(self.home/'book', self.reader, t.pin, originals, competing=lambda point:[])

    def test_original_mandates_and_role_change(self):
        book = self.holder_book()
        self.payments.state, self.payments.reserve = book.state, book.reserve
        self.t.role()
        self.refresh()
        snapshot = book.state(self.point)
        self.assertIn(self.t.roles[0]['outpoint'], snapshot['reservations']['reserved'])
        self.payments.issue(self.point)
        self.refresh()
        self.payments.accept(self.point)
        self.assertEqual(book.log.inventory(), self.t.inventory)
        book.originals.expected[0][1]['authorized_sources'][0] = self.t.protected[17]
        with self.assertRaises(ValueError):
            self.payments.issue(self.point)
        self.assertEqual(len(self.events), 2)

    def test_other_ledger_claims_payment(self):
        book = self.holder_book()
        self.payments.state, self.payments.reserve = book.state, book.reserve
        book.competing = lambda point:[self.t.utxos[0]['outpoint']]
        with self.assertRaises(ValueError):
            self.payments.issue(self.point)
        self.assertEqual(self.events, [])

    def test_lost_response_is_read_only(self):
        self.case = 'lost'
        with self.assertRaises(TimeoutError):
            self.payments.issue(self.point)
        self.refresh()
        with self.assertRaises(ValueError):
            self.payments.issue(self.point)
        with self.assertRaises(FileExistsError):
            self.create()
        self.assertEqual(self.recover()['observed'], 'SEAL_RECEIPT')
        self.assertFalse((self.root/self.registered[0]/'receipt.json').exists())
        self.assertEqual(len(self.events), 2)

    def test_intent_only(self):
        self.case = 'intent'
        with self.assertRaises(TimeoutError):
            self.payments.issue(self.point)
        self.refresh()
        with self.assertRaises(ValueError):
            self.recover()
        self.assertEqual(len(self.events), 2)

    def test_conflict_before_send(self):
        self.case = 'collision'
        with self.assertRaises(ValueError):
            self.payments.issue(self.point)
        self.assertEqual(len(self.events), 1)

    def test_bad_quote_before_reservation(self):
        self.case = 'over'
        with self.assertRaises(ValueError):
            self.payments.issue(self.point)
        self.assertEqual(self.registered, [])
        self.assertEqual(len(self.events), 1)

    def test_existing_send_rejected(self):
        self.case = 'prior'
        with self.assertRaises(ValueError):
            self.payments.issue(self.point)
        with self.assertRaises(ValueError):
            self.payments.issue(self.point)
        self.assertEqual(len(self.events), 2)

    def test_missing_native_after_seal(self):
        self.payments.issue(self.point)
        self.refresh()
        self.payments.accept(self.point)
        path = self.root/self.registered[0]/'native'/'wallet-send.completed.json'
        path.unlink()
        with self.assertRaises(ValueError):
            self.payments.issue(self.point)
        self.assertEqual(len(self.events), 2)

    def test_changed_import_generation(self):
        self.peers[-1].data['before']['status']['importSessionEpoch'] += 1
        with self.assertRaises(ValueError):
            self.payments.issue(self.point)
        self.assertEqual(self.events, [])

    def test_wrong_receiving_cut(self):
        self.payments.issue(self.point)
        self.t.block()
        self.refresh()
        with self.assertRaises(ValueError):
            self.payments.accept(self.point)
        self.assertEqual(len(self.events), 2)


if __name__ == '__main__':
    unittest.main()

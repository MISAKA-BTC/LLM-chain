"""Offline test cases for the first-generation observer readback."""
import unittest

from t13_initial_readback import accepted_transaction, selected_splits


def acceptance():
    return dict(
        accepted=dict(state='Accepted', matchingSyncedPeers=4, resendAuthorized=False,
                      privateClock=True, publicMeasurement=False, transactionId='tx',
                      signedHash='signed', includedBlock='parent',
                      selected=dict(sink='child', parent='parent', daa=143),
                      receipt=dict(transactionId='tx', signedHash='signed', parent='parent',
                                   acceptingBlock='child', acceptingDaa=143)),
        child=dict(verboseData=dict(hash='child')),
        receipt=dict(transactionId='tx', inclusionBlock='parent', acceptingDaa=143),
    )


def splits():
    coins = [dict(outpoint=str(i), amount=23, present=True, isCoinbase=False,
                  blockDaaScore=141, scriptVersion=0, scriptHex='aa') for i in range(175)]
    return dict(row=dict(virtual=151), splits=coins), {str(i): (23, '0000aa') for i in range(175)}


class InitialReadback(unittest.TestCase):
    def test_selected_receipt_requires_same_child_and_signed_transaction(self):
        self.assertEqual(accepted_transaction(acceptance()), 'tx')
        for section, key in [('child', 'verboseData'), ('accepted', 'receipt'),
                             ('accepted', 'selected'), ('receipt', None)]:
            item = acceptance()
            target = item[section] if key is None else item[section][key]
            for field, old in target.items():
                with self.subTest(section=section, key=key, field=field), self.assertRaises(ValueError):
                    target[field] = 'different'
                    accepted_transaction(item)
                target[field] = old

    def test_only_private_confirmed_four_peer_readback(self):
        for name, wrong in (('matchingSyncedPeers', 3), ('resendAuthorized', True), ('state', 'Pending'),
                            ('privateClock', False), ('publicMeasurement', True)):
            record = acceptance()
            record['accepted'][name] = wrong
            with self.subTest(field=name), self.assertRaises(ValueError):
                accepted_transaction(record)

    def test_all_outpoints_unique_even_if_identical_amount_and_script(self):
        report, expected = splits()
        report['splits'].reverse()
        selected_splits(report, expected)
        report['splits'][0] = report['splits'][1]
        with self.assertRaises(ValueError):
            selected_splits(report, expected)

    def test_changed_owner_value_or_eligibility(self):
        for name, wrong in (('scriptVersion', 1), ('scriptHex', 'bb'), ('amount', 24),
                            ('present', False), ('isCoinbase', True), ('blockDaaScore', 152)):
            report, expected = splits()
            report['splits'][-1][name] = wrong
            with self.subTest(field=name), self.assertRaises(ValueError):
                selected_splits(report, expected)


class FirstJobFunding(unittest.TestCase):
    @staticmethod
    def fixture():
        from t13_initial_job_readback import fee_inputs
        groups = dict(award=3, final=3, original=3, panelPayeeDirections=3, registrationAndProgram=2,
                      selectedReplayAndResponsibility=3, supplierPublication=1, supplierResponse=2)
        from copy import deepcopy
        wallet = dict(status='CONFIRMED', block='tip', receipts=[],
                      confirmed=dict(block='tip', nodes=list('abcd'), outputs=[]))
        grants, terms, rows = {}, [], []
        for name, size in {**groups, 'other': 29}.items():
            for i in range(size):
                tx = str(len(rows))
                daa = len(rows) + 180
                label = f'owner6.{name}.{i}'
                point = dict(transactionId=tx, index=0)
                wallet['receipts'].append(dict(transactionId=tx, acceptingDaa=daa, label=label))
                wallet['confirmed']['outputs'].append(dict(**point, label=label, sourceLabel=label,
                                                          purpose=name, address='dest', amountSompi=25))
                terms.append(dict(label=label, stage=name, address='dest', allocationTargetSompi=25, feeCapSompi=2))
                row = dict(address='dest', outpoint=point, utxoEntry=dict(
                    blockDaaScore=daa, isCoinbase=False, amount=25, scriptPublicKey='aa'))
                rows.append(row)
                if name != 'other':
                    fee = dict(point=point, accepting_daa=daa, fee_cap=2, output=dict(value=25, scriptPublicKey='aa'))
                    grants.setdefault(name, []).append(deepcopy(row if name == 'supplierResponse' else fee))
        wallet['views'] = [deepcopy(rows) for _ in range(4)]
        return grants, wallet, lambda g, w: fee_inputs(g, w, 6, terms)

    def test_four_views_and_purposes_are_bound_to_original_terms(self):
        for name in ('swap', 'peer', 'type', 'amount', 'supplier', 'daa', 'duplicate'):
            grants, wallet, check = self.fixture()
            if name == 'swap':
                grants['award'], grants['final'] = grants['final'], grants['award']
            elif name == 'peer':
                wallet['views'][3][0]['utxoEntry']['scriptPublicKey'] = 'bb'
            elif name == 'type':
                grants['award'][0]['point']['index'] = False
            elif name == 'amount':
                wallet['confirmed']['outputs'][0]['amountSompi'] = 25.0
            elif name == 'supplier':
                grants['supplierResponse'][1]['utxoEntry']['amount'] += 1
            elif name == 'daa':
                wallet['receipts'][0]['acceptingDaa'] = wallet['receipts'][1]['acceptingDaa']
            else:
                wallet['confirmed']['nodes'][-1] = 'a'
            with self.subTest(name=name), self.assertRaises(ValueError):
                check(grants, wallet)

    def test_g1_contract_and_supplier_responses_share_unique_inputs(self):
        grants, wallet, check = self.fixture()
        self.assertEqual(check(grants, wallet), 20)
        grants['supplierResponse'][0]['outpoint'] = grants['registrationAndProgram'][0]['point']
        with self.assertRaises(ValueError):
            check(grants, wallet)

    def test_reject_unconfirmed_wallet_or_different_acceptance(self):
        for name in ('status', 'receipt', 'daa', 'index', 'group'):
            grants, wallet, check = self.fixture()
            if name == 'status':
                wallet['status'] = 'PENDING'
            elif name == 'receipt':
                wallet['receipts'][-1] = wallet['receipts'][0]
            elif name == 'daa':
                grants['original'][0]['accepting_daa'] += 1
            elif name == 'index':
                grants['final'][0]['point']['index'] = 1
            else:
                grants['supplierResponse'].pop()
            with self.subTest(name=name), self.assertRaises(ValueError):
                check(grants, wallet)

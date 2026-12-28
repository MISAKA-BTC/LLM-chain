from hashlib import sha3_512
import struct
from unittest import TestCase
from unittest.mock import patch

from testnet12_tb1_isolated_publication import inspect_publication


class PublicationTest(TestCase):
    def setUp(self):
        self.installed = dict(network='devnet-1', genesis='11'*64, build=dict(privateIntegrationConfig=True),
                              shortCourtProfile=False, premineTxid='22'*64, tb1Generation=dict(rules=dict(genesis='11'*64)))
        self.generation = dict(assignment='33'*64, authority='44'*64, keysRegistered=4, generation=1,
                               stage='AwaitingRoleFreeze')
        self.proposal = dict(seats=[dict(index=i, transactionId='22'*64) for i in (3, 2, 1, 0)],
                             rounds=dict(PANEL=dict(vssAndFreezeBlue=[330,394,418,442,466,662], releaseFromDaa=329),
                                         EXEC=dict(releaseFromDaa=321)))
        self.cut = bytes([5])*64
        self.cuts = {418: self.cut.hex(), 442: self.cut.hex()}
        self.ref = sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+bytes([51])*64+struct.pack('<Q', 1)).digest()
        self.src = dict(outpoint=dict(transactionId='22'*64, index=43),
                        utxoEntry=dict(scriptPublicKey='01', blockDaaScore=0, amount=10000, isCoinbase=False))
        self.tx = dict(subnetworkId='4b'+'00'*19, inputs=[dict(previousOutpoint=self.src['outpoint'])],
                       outputs=[dict(value=9900, scriptPublicKey='01')])
        self.raw = b'TB1VSP03'+self.ref+self.cut+struct.pack('>IIB', 3, 1, 2)+bytes(4627)
        self.tx['payload'] = self.raw.hex()

    def check(self, blue=419, daa=210):
        return inspect_publication(self.installed, self.generation, self.proposal, self.tx, {2: self.src},
                                   self.cuts, blue, daa, 100)

    def test_ready_and_consistency_are_distinct_windows(self):
        self.assertEqual(self.check()['seat'], 1)
        self.assertEqual(self.check(442)['phase'], 2)
        self.tx['payload'] = (b'TB1RDY03'+struct.pack('>I',64)+self.ref+struct.pack('>II',3,1)
                              +bytes(64)+self.cut+bytes(4627)).hex()
        self.assertEqual(self.check(443)['phase'], 3)
        for blue, daa in ((442, 210), (467, 219), (446, 321)):
            with self.assertRaises(ValueError):
                self.check(blue, daa)

    def test_reject_moved_cut_wrong_payment_or_other_profile(self):
        for obj, changes in [(self.installed, dict(network='testnet-12')), (self.generation, dict(keysRegistered=3)),
                             (self.generation, dict(assignment='45'*64)), (self.tx, dict(payload=self.raw.hex()[:-2])),
                             (self.src['outpoint'], dict(index=40)), (self.src['utxoEntry'], dict(isCoinbase=True)),
                             (self.tx['outputs'][0], dict(value=9899)), (self.tx['outputs'][0], dict(scriptPublicKey='02')),
                             (self.cuts, {418:'01'*64})]:
            with patch.dict(obj, changes), self.assertRaises(ValueError):
                self.check()

    def split_fixture(self):
        from smol_admission_carriers import point
        txid, payer = '71'*64, '72'*64
        script = '000076c440'+payer+'88a6'
        amount = 2_499_999_975
        roots = [dict(transactionId=txid, index=i) for i in range(4)]
        original = self.src['outpoint']
        self.installed.update(consensusParamsId='81'*64, consensusScheduleId='82'*64)
        policy = dict(genesis=self.installed['genesis'], consensus_params='81'*64, consensus_schedule='82'*64,
                      version=1, service_income=None, payer=payer, change_recipient=payer, authorized_sources=roots,
                      not_before_daa=120, expires_daa=300, maximum_fee_per_action_sompi=100)
        outputs = [dict(value=amount, scriptPublicKey=script) for _ in roots]
        tx = dict(subnetworkId='00'*20, payload='', verboseData=dict(transactionId=txid),
                  inputs=[dict(previousOutpoint=original)], outputs=outputs)
        coins = [dict(outpoint=point(original), present=False)]
        coins += [dict(outpoint=point(o), present=True, amount=amount, blockDaaScore=140,
                       isCoinbase=False, scriptVersion=0, scriptHex=script[4:]) for o in roots]
        row = dict(available=True, sink='83'*64, virtualDaa=141, outpoints=coins)
        split = dict(selected=row['sink'], virtualDaa=141, transaction=tx, reads=[row]*4)
        entry = dict(scriptPublicKey=script, amount=amount, blockDaaScore=140, isCoinbase=False)
        coin = dict(outpoint=roots[3], utxoEntry=entry)
        self.tx['inputs'][0]['previousOutpoint'] = roots[3]
        self.tx['outputs'][0].update(scriptPublicKey=script, value=amount-100)

        return policy, split, coin

    def test_split_root_requires_the_signed_set_and_four_matching_reads(self):
        from testnet12_tb1_isolated_publication import inspect_split_publication
        policy, split, coin = self.split_fixture()
        roots, row = policy['authorized_sources'], split['reads'][0]
        entry = coin['utxoEntry']
        amount = entry['amount']

        def check(index):
            return inspect_split_publication(self.installed, self.generation, self.proposal, self.tx, {2: coin},
                                             self.cuts, 419, 210, policy, split, index)

        self.assertEqual(check([coin])['feeSompi'], 100)
        for index in ([], [coin, coin], [coin, self.src]):
            with self.assertRaises(ValueError):
                check(index)
        for target, fields in [(policy, dict(authorized_sources=roots[:3])), (policy, dict(expires_daa=210)),
                               (policy, dict(consensus_params='91'*64)), (split, dict(reads=[row]*3)),
                               (entry, dict(amount=amount-1)), (entry, dict(blockDaaScore=141)),
                               (coin, dict(outpoint=roots[2])), (self.tx['outputs'][0], dict(value=amount-101))]:
            with patch.dict(target, fields), self.assertRaises(ValueError):
                check([coin])
        with self.assertRaises(ValueError):
            inspect_publication(self.installed, self.generation, self.proposal, self.tx, {2: coin},
                                self.cuts, 419, 210, 100)

    def role_change_fixture(self, *, service='PANEL', seat=1, fee=90, slot=0, recipient=None, parent_vss=False):
        from testnet12_selected_carrier import transaction_hash
        policy, split, coin = self.split_fixture()
        policy['confirmed_change'] = dict(maximum_depth=1, maximum_outputs=1, maximum_total_sompi=coin['utxoEntry']['amount'])
        self.proposal['rounds']['EXEC'].update(vssAndFreezeBlue=[340,404,428,452,476,672])
        self.proposal['rounds']['ROLE'] = dict(vssAndFreezeBlue=[410,474,498,522,546,742], releaseFromDaa=371)

        def ready(index, dealer, holder, cut, source, value, script, block):
            ref = sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+bytes([51])*64+struct.pack('<Q', index)).digest()
            packet = b'TB1RDY03'+struct.pack('>I',64)+ref+struct.pack('>II',dealer,holder)+bytes(64)+cut+bytes(4627)
            tx = dict(version=0, subnetworkId=self.tx['subnetworkId'], lockTime=0, gas=0, mass=1,
                      inputs=[dict(previousOutpoint=source, signatureScript='0102', sigOpCount=1, sequence=1)],
                      outputs=[dict(value=value, scriptPublicKey=script)], payload=packet.hex())
            if parent_vss and index == 1:
                tx['payload'] = self.raw.hex()
            tx['verboseData'] = dict(transactionId=transaction_hash(tx, identifier=True),
                                     hash=transaction_hash(tx), blockHash=block)
            return tx

        script = coin['utxoEntry']['scriptPublicKey']
        amount = coin['utxoEntry']['amount']-100
        parent = ready(('EXEC','PANEL').index(service), 3, 1, self.cut, coin['outpoint'], amount, script, 'a1'*64)
        tid, signed = parent['verboseData']['transactionId'], parent['verboseData']['hash']
        receipt = dict(parent='a1'*64, sources=['a1'*64], acceptingDaa=226, acceptingBlock='a2'*64,
                       acceptedCount=3, acceptedRoot='a3'*64, transactionId=tid, signedHash=signed)
        row = dict(transactionId=tid, signedHash=signed, state='Accepted', receipt=receipt)
        change = dict(transactionId=tid, index=slot)
        child = ready(2, 2, seat, bytes([6])*64, change, amount-fee, recipient or script, 'a4'*64)
        parent_cut = 418 if parent_vss else self.proposal['rounds'][service]['vssAndFreezeBlue'][3]
        return dict(installed=self.installed, generation=self.generation, proposal=self.proposal, transaction=child,
                    cuts={522:'06'*64}, blue=523, daa=260, policy=policy, split=split, selected_utxos=[coin],
                    parent_transaction=parent, parent_cuts={parent_cut:self.cut.hex()}, parent_blue=parent_cut+1,
                    parent_daa=225, parent_receipt=row)

    def test_role_ready_spends_selected_parent_change(self):
        from testnet12_tb1_isolated_publication import inspect_role_change_publication
        for service in ('PANEL', 'EXEC'):
            args = self.role_change_fixture(service=service)
            result = inspect_role_change_publication(**args)
            self.assertEqual(result, dict(purpose='ROLE', phase=3, dealer=2, seat=1, bond=2, cut='06'*64,
                                          feeSompi=90, changeSompi=2_499_999_785, parentPurpose=service,
                                          parentTransactionId=args['parent_receipt']['transactionId'], parentFeeSompi=100))

    def test_role_requires_exact_parent_body_and_selected_acceptance(self):
        from testnet12_selected_carrier import transaction_hash
        from testnet12_tb1_isolated_publication import inspect_role_change_publication
        args = self.role_change_fixture()
        row, parent = args['parent_receipt'], args['parent_transaction']
        receipt = row['receipt']
        other = 'ff'*64
        for target, fields in [(row, dict(state='IncludedAcceptanceUnconfirmed')), (row, dict(receipt=None)),
                               (row, dict(signedHash=other)), (row, dict(transactionId=other)),
                               (receipt, dict(transactionId=other)), (receipt, dict(signedHash=other)),
                               (receipt, dict(acceptingDaa=224)), (receipt, dict(acceptingDaa=261)),
                               (receipt, dict(parent=other, sources=[other])), (receipt, dict(sources=[other])),
                               (receipt, dict(acceptedCount=0)), (receipt, dict(acceptingBlock=receipt['parent'])),
                               (args, dict(parent_cuts={442:other})), (args, dict(cuts={522:other})),
                               (args, dict(selected_utxos=[])), (args, dict(daa=300)),
                               (args, dict(split=None)), (args, dict(parent_receipt=None)),
                               (args['policy'], dict(confirmed_change=None)),
                               (args['policy']['confirmed_change'], dict(maximum_depth=0)),
                               (args['policy']['confirmed_change'], dict(maximum_total_sompi=1)),
                               (args['transaction']['inputs'][0], dict(signatureScript='abcd'))]:
            with self.subTest(fields=fields), patch.dict(target, fields), self.assertRaises(ValueError):
                inspect_role_change_publication(**args)
        # Same transaction ID and internally consistent body, different original witness.
        parent['inputs'][0]['signatureScript'] = '0103'
        parent['verboseData']['hash'] = transaction_hash(parent)
        self.assertEqual(transaction_hash(parent, identifier=True), row['transactionId'])
        with self.assertRaisesRegex(ValueError, 'selected acceptance'):
            inspect_role_change_publication(**args)

    def test_role_rejects_other_holder_wrong_input_amount_or_parent_phase(self):
        from testnet12_tb1_isolated_publication import inspect_role_change_publication
        for fields in [dict(seat=0), dict(slot=1), dict(fee=0), dict(fee=101), dict(recipient='0001'),
                       dict(parent_vss=True)]:
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                inspect_role_change_publication(**self.role_change_fixture(**fields))

    def test_first_split_joint_uses_only_scheduled_shared_roots(self):
        from testnet12_tb1_isolated_publication import inspect_first_split_joint
        self.installed.update(consensusParamsId='12'*32, consensusScheduleId='23'*32)
        self.proposal['rounds']['EXEC']['vssAndFreezeBlue'] = [490, 554, 578, 602, 626, 642]
        plans, rows = {}, []
        for i in range(4):
            payer = f'{50+i:02x}'*64
            roots = [dict(transactionId=f'{90+i:02x}'*64, index=k) for k in range(3)]
            plan = dict(entries=[dict(packet='isolated-role-split-v4.packet', outpoint='ordinary-policy')],
                        genesis='11'*64, maximum_fee_sompi=100)
            terms = dict(genesis='11'*64, consensus_params='12'*32, consensus_schedule='23'*32, version=1,
                         payer=payer, change_recipient=payer, service_income=None, not_before_daa=140,
                         expires_daa=400, authorized_sources=roots, maximum_fee_per_action_sompi=100)
            plans[i] = plan, terms
            for root in roots:
                rows.append(dict(outpoint=root, utxoEntry=dict(amount=10000, blockDaaScore=42, isCoinbase=False,
                                                               scriptPublicKey='000076c440'+payer+'88a6')))
        tx = self.tx
        tx['payload'] = b'TB1JRD02'.hex()+self.generation['assignment']
        tx['inputs'][0]['previousOutpoint'] = rows[-1]['outpoint']
        tx['outputs'][0]['scriptPublicKey'] = rows[-1]['utxoEntry']['scriptPublicKey']

        def check(blue=626, daa=313):
            return inspect_first_split_joint(self.installed, self.generation, self.proposal, tx, plans, rows, blue, daa)

        self.assertEqual(check()['bond'], 3)
        self.assertEqual(check(630)['feeSompi'], 100)
        for blue, daa in [(625, 313), (627, 313), (626, 321), (642, 319)]:
            with self.assertRaises(ValueError):
                check(blue, daa)
        for obj, args in [(tx['inputs'][0], dict(previousOutpoint=rows[-3]['outpoint'])),
                          (plans[3][1], dict(expires_daa=313)), (tx['outputs'][0], dict(value=9899)),
                          (tx, dict(payload='00')), (rows[-1]['utxoEntry'], dict(isCoinbase=True))]:
            with patch.dict(obj, args), self.assertRaises(ValueError):
                check()
        # A verified continuation fixes generation one's sponsor even
        # when the legacy schedule would rotate to another seat.
        grant = dict(genesis='11'*64, payer=plans[3][1]['payer'], not_before_daa=140, expires_daa=400)
        def continued():
            return inspect_first_split_joint(self.installed, self.generation, self.proposal,
                                             tx, plans, rows, 627, 313, continuations={3: grant})
        for wrong in (rows[-1], rows[-3]):
            tx['inputs'][0]['previousOutpoint'] = wrong['outpoint']
            with self.assertRaises(ValueError):
                continued()
        tx['inputs'][0]['previousOutpoint'] = rows[-2]['outpoint']
        self.assertEqual(continued()['bond'], 3)
        for change in (dict(expires_daa=313), dict(payer='ff'*64), dict(genesis='aa'*64)):
            with patch.dict(grant, change), self.assertRaises(ValueError):
                continued()
        tx['inputs'][0]['previousOutpoint'] = rows[-1]['outpoint']
        rows.append(rows[-1])
        with self.assertRaises(ValueError):
            check()

    def test_recount_per_dealer_before_counting_the_quorum(self):
        from testnet12_tb1_isolated_publication import check_ready_cut
        from copy import deepcopy
        end = dict(anchor=self.cut.hex(), transcriptRoot='67'*64)
        dealers = [dict(dealer=i, readyHolders=list(range(n)), vssEnd=end) for i, n in enumerate((4,3,3,2))]
        view = dict(selectedTip='08'*64, readyCut='07'*64, purpose='PANEL', roundRef=self.ref.hex(),
                    qualifiedDealers=[0,1,2], dealerQuorumMet=True, dealers=dealers)
        cuts = {442:self.cut.hex(), 466:'07'*64}

        def check(last=None):
            return check_ready_cut([deepcopy(view) for _ in range(3)]+[last or view], self.generation, self.proposal,
                                   'PANEL', '08'*64, cuts)
        self.assertFalse(check()['jointPreparationConfirmed'])
        with self.assertRaises(ValueError):
            check(dict(view, selectedTip='09'*64))
        for obj, changes in [(view, dict(qualifiedDealers=[0,1,2,3])), (end, dict(anchor='08'*64)),
                             (dealers[1], dict(readyHolders=[0,0,1])), (dealers[2], dict(vssEnd=None)),
                             (dealers[2], dict(readyHolders=[0,1])), (dealers[3], dict(dealer=True))]:
            with patch.dict(obj, changes), self.assertRaises(ValueError):
                check()
        dealers[2]['readyHolders'] = [0,1]
        view.update(qualifiedDealers=[0,1], dealerQuorumMet=False)
        self.assertFalse(check()['dealerQuorumMet'])

    def test_live_ready_scan_tracks_import_epoch_and_both_selected_cuts(self):
        from hashlib import sha256
        import json
        from testnet12_tb1_isolated_holders import PLAN_LEN, PLAN_START, tb
        from testnet12_tb1_isolated_publication import observe_ready
        wire = b'MSKPDV02'+bytes(PLAN_START-8+PLAN_LEN)
        profile = dict(self.installed, consensusParamsId='A', consensusScheduleId='B',
                       manifestSha256=sha256(wire).hexdigest(),
                       predecessorPlan=tb.hash_bytes('MISAKA/private/TB1/isolated-bootstrap/v1', wire[PLAN_START:]).hex())
        self.generation['assignment'] = tb.hash_bytes(tb.COMMON_RECOVERY_CONTEXT, b'fixture').hex()
        self.ref = sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+bytes.fromhex(self.generation['assignment'])
                            +struct.pack('<Q', 1)).digest()
        state = dict(network='devnet-1', timingInput='verified_plan', selectedTip='08'*64, nowDaa=240,
                     selectedTipBlueScore=480, tb1BootstrapPlanId=profile['predecessorPlan'], currentGeneration=self.generation)
        end = dict(anchor=self.cut.hex(), transcriptRoot='67'*64)
        view = dict(selectedTip='08'*64, readyCut='07'*64, purpose='PANEL', roundRef=self.ref.hex(),
                    qualifiedDealers=list(range(4)), dealerQuorumMet=True,
                    dealers=[dict(dealer=i, readyHolders=[0,1,2], vssEnd=end) for i in range(4)])

        class Peer:
            def __init__(self, i):
                self.i, self.n = i, 0

            def call(self, method, args):
                if method == 'getPalwNodeStatus':
                    self.n += 1
                    return dict(genesisHash=profile['genesis'], consensusParamsId='A', consensusScheduleId='B',
                                importSessionAvailable=True, pruningImportStable=True,
                                importSessionEpoch=int(self.n == 3 and fault == 'import'))
                if method == 'getInfo':
                    return dict(isSynced=True, p2pId='alias' if fault == 'duplicate' else str(self.i))
                if method == 'getBlockDagInfo':
                    return dict(sink=state['selectedTip'], virtualParentHashes=[state['selectedTip']], virtualDaaScore=240)
                if method == 'getPalwFenceSchedule':
                    row = state if args['view'] == 'tb1-committee' else view
                    return dict(available=True, found=True, viewJson=json.dumps(row))
                if method == 'getBlock':
                    blue = 466 if args['hash'] == view['readyCut'] else 442
                    return dict(block=dict(header=dict(hash=args['hash'], blueScore=blue+int(fault == 'score')),
                                           verboseData=dict(hash=args['hash'], isChainBlock=fault != 'orphan')))
                raise AssertionError(method)

        def scan():
            with patch.object(tb, 'body_for', return_value=b'other' if fault == 'schedule' else b'fixture'):
                return observe_ready([Peer(i) for i in range(4)], wire, profile, self.generation, self.proposal, 'PANEL')
        fault = None
        self.assertEqual(scan()['matchingPeers'], 4)
        for fault in ('import', 'duplicate', 'score', 'orphan', 'schedule'):
            with self.assertRaises(ValueError):
                scan()

    def test_joint_must_use_the_reviewed_transaction_and_original_cuts(self):
        from testnet12_tb1_isolated_publication import check_joint_body
        self.proposal['rounds']['EXEC']['vssAndFreezeBlue'] = [490,554,578,602,626,642]
        joint = dict(plan=self.generation['assignment'], block='12'*64, parent='13'*64)
        txid = '99'*64
        header = dict(hash=joint['block'], blueScore=627, daaScore=313)
        meta = dict(isChainBlock=True, hash=joint['block'], selectedParentHash=joint['parent'], transactionIds=[txid])
        control = dict(subnetworkId='4b'+'00'*19, payload=b'TB1JRD02'.hex()+joint['plan'])
        block = dict(header=header, verboseData=meta, transactions=[control])

        def check():
            check_joint_body(block, joint, self.generation, self.proposal, txid)
        check()
        for obj, bad in [(header, dict(blueScore=626)), (header, dict(blueScore=642)), (header, dict(daaScore=321)),
                         (meta, dict(transactionIds=['09'*64])), (meta, dict(isChainBlock=False)),
                         (control, dict(payload=control['payload']+'00')), (joint, dict(parent='09'*64))]:
            with patch.dict(obj, bad), self.assertRaises(ValueError):
                check()

    def test_compare_retained_masks_even_for_unqualified_dealers(self):
        from testnet12_tb1_isolated_publication import check_retained_round
        end = dict(transcriptRoot='12'*64, anchor='34'*64)
        report = dict(roundRef='44'*64, readyCut='55'*64,
                      dealers=[dict(readyHolders=list(range(n)), vssEnd=end) for n in (4,3,3,1)])
        expected = dict(round=report['roundRef'], cut=report['readyCut'], holderMasks=[15,7,7,1],
                        ends=[[end['transcriptRoot'], end['anchor']]]*4)
        check_retained_round(expected, report)
        for changes in [dict(holderMasks=[15,7,7,0]), dict(cut='56'*64), dict(ends=[None]*4)]:
            with self.assertRaises(ValueError):
                check_retained_round(dict(expected, **changes), report)


class JointTemplateTest(TestCase):
    def setUp(self):
        self.receipt = dict(jointPreparationConfirmed=True, matchingPeers=4, selected='01'*64, blue=627, daa=313)
        self.generation = dict(assignment='02'*64)
        self.receipt['rounds'] = {p: dict(roundRef=sha3_512(
            b'MISAKA/TB1/testnet12/common-duty-round/v2'+bytes([2])*64+struct.pack('<Q', i)).hexdigest())
            for i, p in enumerate(('EXEC', 'PANEL'))}
        self.header = dict(parentsByLevel=[['01'*64]], blueScore=628, daaScore=313)
        self.rows = [dict(subnetworkId='01'+'00'*19)]
        self.tpl = dict(isSynced=True, block=dict(header=self.header, transactions=self.rows))

    def scan(self):
        from testnet12_tb1_isolated_publication import check_joint_templates
        check_joint_templates(self.receipt, self.generation, [self.tpl]*4)

    def test_different_fee_input_or_txid_cannot_hide_repeat(self):
        self.scan()
        self.rows.append(dict(subnetworkId='4b'+'00'*19, payload=b'TB1JRD02'.hex()+'03'*64))
        self.scan()
        for suffix in ['', '02'*64, '02'*65]:
            with patch.dict(self.rows[-1], dict(payload=(b'TB1JRD02'.hex()+suffix).upper())), self.assertRaises(ValueError):
                self.scan()

    def test_skip_blue_or_flat_daa_requires_same_verified_parent(self):
        with patch.dict(self.generation, dict(assignment='03'*64)), self.assertRaises(ValueError):
            self.scan()
        with patch.dict(self.header, dict(blueScore=633)):
            self.scan()
        for delta in [dict(blueScore=627), dict(daaScore=312), dict(parentsByLevel=[['02'*64]]),
                      dict(parentsByLevel=[['01'*64, '02'*64]])]:
            with patch.dict(self.header, delta), self.assertRaises(ValueError):
                self.scan()


class RemovedJointTest(TestCase):
    def test_virtual_change_and_accepted_payment_both_inhibit_retry(self):
        import json
        from testnet12_tb1_isolated_publication import review_removed_joint
        tip, old, txid, payer = [f'{x:02x}'*64 for x in range(1, 5)]
        added = dict(acceptingBlockHash=tip, acceptedTransactionIds=[])
        coins = [dict(outpoint=payer+':0', present=False), dict(outpoint=txid+':0', present=True)]
        observation = dict(parents=[tip, old], nextParents=[old, tip],
                           receipt=dict(available=True, found=False, viewJson=json.dumps(dict(point=tip, jointReady=None))),
                           changes=dict(removedChainBlockHashes=[old], addedChainBlockHashes=[tip], acceptedTransactionIds=[added]),
                           assets=dict(available=True, sink=tip, virtualDaa=314, outpoints=coins))

        def review(last):
            return review_removed_joint(tip, 314, old, txid, dict(transactionId=payer, index=0), [observation]*3+[last])

        for received in [[], [txid]]:
            added['acceptedTransactionIds'] = received
            result = review(observation)
            self.assertFalse(result['resendAuthorized'])
            self.assertEqual(result['phase'], 'PaymentWithoutJointReceipt')
        with self.assertRaises(ValueError):
            review(dict(observation, nextParents=[tip]))
        changes = observation['changes']
        other = '05'*64
        for delta in [dict(acceptedTransactionIds=[]),
                      dict(acceptedTransactionIds=[dict(added, acceptingBlockHash=other)]),
                      dict(addedChainBlockHashes=[tip, other]),
                      dict(removedChainBlockHashes=[other, old]),
                      dict(removedChainBlockHashes=[old, tip]),
                      dict(removedChainBlockHashes=[old, other])]:
            with self.subTest(delta=delta), self.assertRaises(ValueError):
                review(dict(observation, changes=dict(changes, **delta)))
        coins[0]['present'], coins[1]['present'] = True, False
        with self.assertRaises(ValueError):
            review(observation)
        added['acceptedTransactionIds'] = []
        coins[1]['present'] = True
        with self.assertRaises(ValueError):
            review(observation)
        coins[1]['present'] = False
        self.assertFalse(review(observation)['resendAuthorized'])


class SuccessorTest(TestCase):
    def setUp(self):
        from hashlib import blake2b, sha256
        import testnet12_tb1_isolated_holders as h
        self.manifest = b'MSKPDV02' + bytes(h.BOND_START-8) + b''.join(bytes([i+1])*h.KEY_WIDTH for i in range(16))
        self.installed = dict(network='devnet-1', genesis='11'*64, manifestSha256=sha256(self.manifest).hexdigest(),
                              build=dict(privateIntegrationConfig=True), shortCourtProfile=False, bondCount=8,
                              premineTxid='22'*64, capacityPolicy=h.tb.ADOPTED_STAGE_POLICY_ID,
                              tb1Generation=dict(rules=dict(genesis='11'*64)))
        network = blake2b(struct.pack('<Q', 8)+b'devnet-1'+bytes.fromhex(self.installed['genesis']),
                          key=b'misaka-palw/attempt-v2/network-domain/v1').digest()
        old, new = bytes([51])*64, bytes([68])*64
        selected = (7, 6, 0, 2)
        seats, _ = h.roster(self.manifest, self.installed, dict.fromkeys(selected))
        operators = {r['index']: bytes.fromhex(r['operator']) for r in seats}
        packets = [(b'TB1KEY02'+network+new+operators[i]+bytes.fromhex(self.installed['premineTxid'])
                    +struct.pack('<IB', i, j)).ljust(33964, b'\0') for j, i in enumerate(selected)]
        opening = b''.join(struct.pack('<8Q', a, a+64, a+88, a+112, a+136, a+160, b, b+8)+bytes([2])*64
                           for a, b in ((1231, 701), (1071, 709), (1483, 821))) + struct.pack('<2Q', 0, 368)

        def role(a):
            return sha3_512(b'MISAKA/TB1/testnet12/common-duty-round/v2'+a+struct.pack('<Q', 2)).digest()

        packets.extend([b'TB1HCR01'+opening+bytes(4628*3), b'TB1CHO01'+role(old)+opening])
        records = [dict(payload=p.hex(), selectedBlock=f'{i+10:0128x}', txid=f'{i+20:0128x}', blue=b, daa=b//2)
                   for i, (p, b) in enumerate(zip(packets, (911, 912, 921, 922, 923, 1019)))]
        nxt = dict(assignment=new.hex(), keysRegistered=4, serviceFromDaa=509, serviceUntilExclusive=877,
                   derivedSchedule=sha3_512(b'MISAKA/TB1/common-role/rolling-schedule/v1'+opening).hexdigest())
        prior = dict(generation=1, assignment=old.hex(), roleRound=role(old).hex(), roleDeadlineExclusiveDaa=485,
                     exchangeUntilExclusiveDaa=509, stage='WaitingForService', successor=nxt)
        self.generation = dict(generation=2, assignment=new.hex(), authority='77'*64, keysRegistered=4,
                               startBlock=records[-1]['selectedBlock'], roleRound=role(new).hex(),
                               roleDeadlineExclusiveDaa=829, stage='AwaitingRoleFreeze')
        self.history = dict(predecessor=prior, records=records)

    def proposal(self):
        from testnet12_tb1_isolated_publication import successor_proposal
        return successor_proposal(self.manifest, self.installed, self.generation, self.history)

    def test_selected_order_and_schedule(self):
        plan = self.proposal()
        self.assertEqual([r['index'] for r in plan['seats']], [7, 6, 0, 2])
        self.assertEqual(plan['rounds']['PANEL']['vssAndFreezeBlue'][4], 1207)
        with self.assertRaises(ValueError):
            inspect_publication(self.installed, self.generation, plan, {}, {}, {}, 1184, 592, 1000000)

    def test_cannot_substitute_binding_opening_or_predecessor(self):
        records = self.history['records']
        for i, byte in [(0, 8), (1, 72), (2, 136), (3, 264), (2, 268), (4, 8), (5, 8), (5, 72)]:
            wire = bytearray.fromhex(records[i]['payload'])
            wire[byte] ^= 1
            with self.subTest(i=i, byte=byte), patch.dict(records[i], payload=wire.hex()), self.assertRaises(ValueError):
                self.proposal()

    def test_activation_deadline_and_reorg(self):
        records = self.history['records']
        for row, changes in [(records[-2], dict(daa=485)), (records[-1], dict(daa=508)),
                             (records[-1], dict(selectedBlock='55'*64)), (self.generation, dict(generation=3)),
                             (self.history['predecessor']['successor'], dict(derivedSchedule='ab'*64))]:
            with patch.dict(row, changes), self.assertRaises(ValueError):
                self.proposal()

    def test_successor_joint_pins_payer_window_and_unspent_shared_input(self):
        from testnet12_tb1_isolated_publication import inspect_first_split_joint, inspect_successor_split_joint
        self.installed.update(consensusParamsId='12'*32, consensusScheduleId='23'*32)
        roots = [dict(transactionId='90'*64, index=i) for i in range(3)]
        payer = '71'*64
        script = '000076c440'+payer+'88a6'
        plan = dict(entries=[dict(packet='isolated-role-split-v4.packet', outpoint='ordinary-policy')],
                    genesis=self.installed['genesis'], maximum_fee_sompi=100)
        terms = dict(genesis=plan['genesis'], consensus_params='12'*32, consensus_schedule='23'*32, version=1,
                     payer=payer, change_recipient=payer, service_income=None, not_before_daa=140,
                     expires_daa=900, authorized_sources=roots, maximum_fee_per_action_sompi=100)
        plans = {7: (plan, terms), 6: (plan, dict(terms, authorized_sources=[
            dict(transactionId='91'*64, index=i) for i in range(3)]))}
        rows = [dict(outpoint=p, utxoEntry=dict(amount=10000, blockDaaScore=42, isCoinbase=False,
                                                scriptPublicKey=script)) for p in roots]
        tx = dict(subnetworkId='4b'+'00'*19, inputs=[dict(previousOutpoint=roots[2])],
                  payload=b'TB1JRD02'.hex()+self.generation['assignment'],
                  outputs=[dict(value=9900, scriptPublicKey=script)])

        def check(blue=1367, daa=683, coins=rows):
            return inspect_successor_split_joint(self.manifest, self.installed, self.generation, self.history,
                                                 tx, plans, coins, blue, daa)

        self.assertEqual(check(), dict(bond=7, seat=0, source=roots[2], feeSompi=100, changeSompi=9900))
        with self.assertRaises(ValueError):
            inspect_first_split_joint(self.installed, self.generation, self.proposal(), tx, plans, rows, 1367, 683)
        for kw in [dict(blue=1366), dict(blue=1368), dict(blue=1390), dict(daa=701),
                   dict(coins=rows[:2]), dict(coins=rows*2)]:
            with self.subTest(kw=kw), self.assertRaises(ValueError):
                check(**kw)
        for obj, changes in [(tx['inputs'][0], dict(previousOutpoint=roots[0])), (tx['outputs'][0], dict(value=9899)),
                             (terms, dict(expires_daa=683)), (self.history['records'][-1], dict(daa=508))]:
            with patch.dict(obj, changes), self.assertRaises(ValueError):
                check()


    def test_successor_schedule_is_independent_of_absolute_generation(self):
        original = self.proposal()
        for previous in (4, 5, 6, 256, 10000):
            with patch.dict(self.history['predecessor'], generation=previous), patch.dict(self.generation, generation=previous+1):
                self.assertEqual(self.proposal(), original)
        with patch.dict(self.history['predecessor'], generation=2**64-1), patch.dict(self.generation, generation=2**64):
            self.assertRaises(ValueError, self.proposal)

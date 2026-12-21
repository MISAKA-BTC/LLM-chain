import hashlib
import json
import struct
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from smol_admission_carriers import CONSENT_FEE_INPUT, TESTNET12_GENESIS, ADDRESS, REGISTRANT_BOND, CLASS, CONTAINER, INVENTORY, ROOTS, SCRIPT, binding_preflight, check_binding, check_live_profile, check_coin_maturity, check_migration, authorized_value, payment, spendable, snapshot, verify_assignment, verify_budget, verify_binding, verify_enrollment, verify_proposal, verify_vote
from smol_admission_carriers import CONSENT_INPUT_SOMPI, CONSENT_FEE_CAP, prepare
from smol_fee_budget import heartbeat_packet, lookup, lookup_packet, reserve


class FundingTests(unittest.TestCase):
    LOCK_CLOCK = dict(expected_sink='a1'*64, expected_virtual_daa=102)

    def test_assignment_and_model_room_are_observed_independently_at_one_tip(self):
        tip = 'ab'*64
        args = SimpleNamespace(assignment_sompi=123)
        expected = [dict(model=CLASS, amountSompi=123)]
        decision = dict(selectedTip=tip, yes=True, allocation=None, selectedAllocationEpoch=9)
        row = dict(tipBlock=tip, bond=REGISTRANT_BOND, bondActive=True, fence=dict(status='active'),
                   assigned=True, sequence=1, pending=expected, effective=[])
        dag = dict(sink=tip)
        def call(method, params=None):
            if method == 'getBlockDagInfo':
                return dag
            self.assertEqual((method, params), ('getPalwFenceSchedule', dict(view='capital-assignment', key=REGISTRANT_BOND)))
            return dict(available=True, found=True, viewJson=json.dumps(row))
        rpc = Mock(call=call)
        with patch('smol_admission_carriers.verify_vote', return_value=decision):
            self.assertEqual(verify_assignment(args, rpc)['assignmentPhase'], 'pending')
            row.update(pending=None, effective=expected)
            self.assertIsNone(verify_assignment(args, rpc)['allocation'])
            decision['allocation'] = dict(epoch=9, availableSompi=0, availableBlockUnits=0)
            self.assertEqual(verify_assignment(args, rpc)['assignmentPhase'], 'effective')
            for changes in (dict(sequence=2), dict(effective=[]), dict(tipBlock='other')):
                with patch.dict(row, changes), self.assertRaises(ValueError):
                    verify_assignment(args, rpc)
            with patch.dict(decision['allocation'], epoch=8), self.assertRaisesRegex(ValueError, 'epoch'):
                verify_assignment(args, rpc)
            with patch.dict(dag, sink='other'), self.assertRaisesRegex(ValueError, 'tip changed'):
                verify_assignment(args, rpc)

    def binding_payload(self):
        body = (Path(__file__).resolve().parents[2] / 'docs/evidence/palw/testnet12-smollm2-initial-binding.borsh').read_bytes()
        return (bytes.fromhex('0100af') + body + (4627).to_bytes(4, 'little') + bytes(4627)).hex()

    def test_combined_fees_follow_both_roots_and_mined_change(self):
        ids = [f'{i:0128x}' for i in range(5)]
        tip = 'f'*128
        roots = list(ROOTS)
        sources = [roots[0], ids[0]+':0', ids[1]+':0', roots[1], ids[3]+':0']
        amounts = [ROOTS[roots[0]]-i for i in (1,2,3)] + [ROOTS[roots[1]]-i for i in (1,2)]
        stages = ('binding','enrollment','proposal','disclosure','vote')
        transactions = []
        for txid, source, change in zip(ids, sources, amounts):
            parent, index = source.split(':')
            transactions.append(dict(verboseData={'transactionId':txid}, subnetworkId='4b'+'00'*19,
                                     inputs=[dict(previousOutpoint=dict(transactionId=parent,index=int(index)))],
                                     outputs=[dict(value=change,scriptPublicKey=SCRIPT)]))
        blocks = dict(e=[transactions[1]], p=transactions[2:4], v=[transactions[4]])
        with tempfile.TemporaryDirectory() as directory:
            db = Path(directory)/'fees.sqlite'
            entries = list(zip(stages, ids, sources, [1]*5))
            for group in (entries[:1], entries[1:2], entries[2:4], entries[4:]):
                reserve(db,group)
            with patch.multiple('smol_admission_carriers',
                    verify_binding=Mock(return_value=dict(selectedTip=tip,transactionId=ids[0],feeInput=sources[0],changeSompi=amounts[0])),
                    verify_enrollment=Mock(return_value=dict(selectedTip=tip,transactionId=ids[1],enrollmentBlock='e')),
                    verify_vote=Mock(return_value=dict(yes=True,selectedTip=tip,proposalTransactionIds=ids[2:4],voteTransactionId=ids[4],
                                                       proposalBlock='p',decisionBlock='v')),
                    block=Mock(side_effect=lambda rpc,digest,body:dict(header={'hash':digest},transactions=blocks[digest]))):
                args, rpc = SimpleNamespace(db=db), Mock(call=Mock(return_value={'sink':tip}))
                self.assertEqual(verify_budget(args,rpc)['totalFeeSompi'],5)
                transactions[4]['outputs'][0]['value'] -= 1
                with self.assertRaisesRegex(ValueError,'accepted fee differs'):
                    verify_budget(args,rpc)

    def test_binding_audit_requires_native_acceptance_and_reserved_fee(self):
        tip, parent, carrier, accepting, txid = [f'{i:0128x}' for i in range(1, 6)]
        source, value = next(iter(ROOTS.items()))
        prev, index = source.split(':')
        tx = dict(verboseData=dict(transactionId=txid), payload=self.binding_payload(),
                  inputs=[dict(previousOutpoint=dict(transactionId=prev, index=int(index)))],
                  outputs=[dict(value=value-10, scriptPublicKey=SCRIPT)], subnetworkId='4b'+'00'*19)
        accepted = dict(header=dict(hash=accepting, daaScore=15, palwStateRoot="before"), verboseData=dict(isChainBlock=True,
                        selectedParentHash=parent, mergeSetBluesHashes=[carrier], mergeSetRedsHashes=[]))
        ids = [txid]
        chain = dict(removedChainBlockHashes=[], addedChainBlockHashes=[accepting, tip],
                     acceptedTransactionIds=[dict(acceptingBlockHash=accepting, acceptedTransactionIds=ids)])
        with tempfile.TemporaryDirectory() as tmp:
            db = Path(tmp)/'budget'
            reserve(db, [('binding', txid, source, 10)])
            args = SimpleNamespace(db=db, parent=accepting, header='root', accepting_block=accepting,
                                   carrier_block=carrier, manifest=None)
            rows = dict(bindingReview=dict(container=CONTAINER, inventory=INVENTORY, **{'class': CLASS}))
            before = dict(rows["bindingReview"], container=None)
            def body(rpc, h, full=False):
                if h == tip:
                    return dict(header=dict(hash=tip, palwStateRoot="root"), verboseData=dict(selectedParentHash=accepting))
                return dict(header=dict(hash=carrier), transactions=[tx]) if full and h == carrier else accepted
            with patch('smol_admission_carriers.snapshot', return_value=(15, tip)), patch('smol_admission_carriers.freeze_file'), \
                    patch('smol_admission_carriers.read_admission', return_value=rows), patch('smol_admission_carriers.block', side_effect=body), \
                    patch('smol_admission_carriers.binding_at_header', return_value=before):
                rpc = Mock()
                rpc.call.return_value = chain
                self.assertEqual(verify_binding(args, rpc)['changeSompi'], value-10)
                before['container'] = CONTAINER
                with self.assertRaisesRegex(ValueError, 'already bound'):
                    verify_binding(args, rpc)
                before['container'] = None
                tx['outputs'][0]['value'] -= 1
                with self.assertRaisesRegex(ValueError, 'actual fee'):
                    verify_binding(args, rpc)
                ids.clear()
                with self.assertRaisesRegex(ValueError, 'accepted exactly once'):
                    verify_binding(args, rpc)

    def test_selected_enrollment_is_the_reserved_transaction(self):
        tip, block, parent, txid, policy, marker = [f'{i:0128x}' for i in range(1, 7)]
        tx = dict(payload='abcd', inputs=[dict(signatureScript='1234')])
        packet = dict(templateParent=parent, transactionId=txid, transaction=tx,
                      policy=policy, version=1, rosterMarker=marker)
        report = dict(selectedBlock=tip, selectedDaa=31, authorityEnrolled=True,
                      authority=dict(policy=policy, version=1, block=block, rosterMarker=marker))
        mined = dict(header=dict(hash=block, daaScore=30),
                     verboseData=dict(isChainBlock=True, selectedParentHash=parent),
                     transactions=[dict(tx, verboseData=dict(transactionId=txid))])
        def call(method, params=None):
            if method == 'getServerInfo': return dict(isSynced=True)
            if method == 'getBlockDagInfo': return dict(network='testnet-12', sink=tip)
            if method == 'getPalwNodeStatus': return dict(genesisHash=TESTNET12_GENESIS)
            if method == 'getPalwFenceSchedule': return dict(available=True, found=True, viewJson=json.dumps(report))
            if method == 'getVirtualChainFromBlock':
                self.assertEqual(params['startHash'], block)
                return dict(removedChainBlockHashes=[], addedChainBlockHashes=[tip],
                            acceptedTransactionIds=[dict(acceptingBlockHash=tip, acceptedTransactionIds=[txid])])
            return dict(block=mined)
        with patch('smol_admission_carriers.lookup_packet', return_value=packet):
            def audit(**options):
                return verify_enrollment(SimpleNamespace(db='unused'), Mock(call=call), **options)
            self.assertEqual(audit()['enrollmentDaa'], 30)
            report['model'] = dict(effectiveAdmissionAuthority=dict(report['authority']))
            with patch.dict(report, authorityEnrolled=False, authority=None):
                self.assertEqual(audit(decision_yes=True)['enrollmentBlock'], block)
                with self.assertRaisesRegex(ValueError, 'committee not enrolled'):
                    audit()
                with self.assertRaisesRegex(ValueError, 'invalid decision audit'):
                    audit(decision_yes=1)
            report['authority']['version'] = 2
            self.assertEqual(audit(decision_yes=True)['enrollmentBlock'], block)
            with self.assertRaisesRegex(ValueError, 'authority differs'):
                audit()
            report['authority']['version'] = 1
            mined['verboseData']['isChainBlock'] = False
            with self.assertRaisesRegex(ValueError, 'selected branch'):
                audit()

    def test_effective_vote_requires_its_original_signed_carriers(self):
        candidate = Path(__file__).resolve().parents[2] / 'docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json'
        definition = json.loads(candidate.read_bytes())
        descriptor = definition['descriptor']
        registration_ref = '53c24ec680fdab6511c729a93a8f8dccbf91ae066935f7e60bb1e6cfb7122b6338ee9141ee11e7f3fc366f0799e668015bad6bc8a078c7549d88b5f76bf77a1d'
        tip, parent, anchor, decision, marker, commitment, a, b, c = [f'{i:0128x}' for i in range(1, 10)]
        txs = [dict(payload=str(i), inputs=[dict(signatureScript=str(i))]) for i in range(3)]
        txs[1]['payload'] = b'MAD2HX01'.hex() + definition['programDisclosureHex']
        kernel, proposal_id, policy = ('ab'*64, 'cd'*64, 'ef'*64)
        terms = bytes.fromhex(proposal_id + CLASS + INVENTORY + registration_ref + CONTAINER + 'ffff'
                              + '00' * (37 * 64) + descriptor + kernel + '00' + policy)
        terms += b''.join(n.to_bytes(8, 'little') for n in (1, 1, 32))
        txs[0]['payload'] = (b'MAD2PR02' + terms).hex()
        authority = dict(block=parent, rosterMarker=marker, policy=policy, version=1)
        commitment = hashlib.sha3_512(b'MISAKA/private/MAD2/MODEL_ADMISSION/proposal/v2'
                                      + bytes.fromhex(parent + marker) + terms).hexdigest()
        prop = dict(proposalId=proposal_id, templateParent=parent, descriptor=descriptor, generation=1, deadlineExclusive=32,
                    transactionIds=[a, b], transactions=txs[:2], commitment=commitment)
        vote = dict(templateParent=anchor, yes=True, anchor=anchor, deadlineExclusive=32,
                    decisionMarker=marker, commitment=commitment, transactionId=c, transaction=txs[2])
        model = dict(model=CLASS, effectiveAdmissionYes=True, effectiveAdmissionAnchor=anchor,
                     effectiveAdmissionBlock=decision, effectiveAdmissionMarker=marker, effectiveAdmissionAuthority=authority,
                     effectiveAdmissionOpening=dict(descriptor=descriptor, artifactRoot=INVENTORY, registrationRef=registration_ref, kernelContract=kernel, generation=1),
                     registeredTirInventoryRoot=INVENTORY, containerBinding=dict(containerRoot=CONTAINER, boundDaa=27),
                     miningAuthorized=False, selectedEpochAllocation=None)
        report = dict(selectedBlock=tip, selectedDaa=31, authorityEnrolled=True, authority=authority, model=model)
        def body(h, prev, daa, ids, group):
            return dict(header=dict(hash=h, daaScore=daa), verboseData=dict(isChainBlock=True, selectedParentHash=prev),
                        transactions=[dict(tx, verboseData=dict(transactionId=i)) for i,tx in zip(ids,group)])
        blocks = {anchor:body(anchor,parent,28,[a,b],txs[:2]), decision:body(decision,anchor,30,[c],txs[2:])}
        def call(method, params=None):
            if method == 'getServerInfo': return dict(isSynced=True)
            if method == 'getBlockDagInfo': return dict(network='testnet-12', sink=tip)
            if method == 'getPalwNodeStatus': return dict(genesisHash=TESTNET12_GENESIS)
            if method == 'getPalwFenceSchedule': return dict(available=True,found=True,viewJson=json.dumps(report))
            if method == 'getVirtualChainFromBlock':
                child, ids = (decision, accepted_proposal) if params['startHash'] == anchor else (tip, [c])
                return dict(removedChainBlockHashes=[], addedChainBlockHashes=[child],
                            acceptedTransactionIds=[dict(acceptingBlockHash=child, acceptedTransactionIds=ids)])
            return dict(block=blocks[params['hash']])
        accepted_proposal = [a,b]
        args = SimpleNamespace(db='unused', candidate=candidate)
        latest = dict(anchor=anchor, state='VOTING', generation=1, deadlineExclusive=32)
        with patch.dict(model, stopped=False, latestProposal=latest, pendingAdmissionAuthority=authority, pendingAdmissionOpening=model['effectiveAdmissionOpening']), patch.dict(report, nowDaa=31), patch(
                'smol_admission_carriers.lookup_packet', side_effect=lambda db, stage: prop if stage == 'proposal' else authority):
            rpc = Mock(call=call)
            with patch.dict(model, pendingAdmissionAuthority=None), self.assertRaisesRegex(ValueError, 'frozen proposal authority'):
                verify_proposal(args, rpc)
            with patch.dict(report, authorityEnrolled=False, authority=None), self.assertRaisesRegex(ValueError, 'committee not enrolled'):
                verify_proposal(args, rpc)
            opening = verify_proposal(args, rpc)
            self.assertEqual((opening['commitment'], opening['proposalAcceptingBlock']), (commitment, decision))
            with patch.dict(model, pendingAdmissionAuthority=authority), patch.dict(report, authority=dict(authority, rosterMarker=anchor)):
                self.assertEqual(verify_proposal(args, rpc)['commitment'], commitment)
            with patch.dict(model['pendingAdmissionOpening'], descriptor=kernel), self.assertRaisesRegex(ValueError, 'pinned SmolLM2'):
                verify_proposal(args, rpc)
            with patch.dict(txs[1], payload=b'MAD2HX01'.hex()), self.assertRaisesRegex(ValueError, 'signed disclosure'):
                verify_proposal(args, rpc)
            with patch.dict(report, nowDaa=32), self.assertRaisesRegex(ValueError, 'not open'):
                verify_proposal(args, rpc)
            with patch.dict(prop, commitment='ee'*64), self.assertRaisesRegex(ValueError, 'commitment'):
                verify_proposal(args, rpc)
            accepted_proposal = [a]
            with self.assertRaisesRegex(ValueError, 'accepted exactly once'):
                verify_proposal(args, rpc)
            accepted_proposal = [a,b]
        with patch('smol_admission_carriers.lookup_packet', side_effect=lambda db, stage: prop if stage == 'proposal' else vote):
            rpc = Mock(call=call)
            with patch.dict(model, effectiveAdmissionAuthority=None), self.assertRaisesRegex(ValueError, 'frozen decision authority'):
                verify_vote(args, rpc)
            result = verify_vote(args, rpc)
            with patch.dict(report, authorityEnrolled=False), self.assertRaisesRegex(ValueError, 'inconsistent current'):
                verify_vote(args, rpc)
            with patch.dict(report, authorityEnrolled=False, authority=None):
                self.assertEqual(verify_vote(args, rpc), result)
                with patch.dict(model, effectiveAdmissionAuthority=None), self.assertRaisesRegex(ValueError, 'frozen decision'):
                    verify_vote(args, rpc)
                with patch.dict(model, effectiveAdmissionYes=False), self.assertRaisesRegex(ValueError, 'no effective'):
                    verify_vote(args, rpc)
                with patch.dict(model, miningAuthorized=True):
                    assignment = dict(tipBlock=tip, bond=REGISTRANT_BOND, bondActive=True, fence=dict(status='active'),
                                      assigned=True, sequence=1, pending=None, effective=[dict(model=CLASS, amountSompi=123)])
                    def read(method, params=None):
                        if method == 'getPalwFenceSchedule' and params['view'] == 'capital-assignment':
                            return dict(available=True, found=True, viewJson=json.dumps(assignment))
                        return call(method, params)
                    args.assignment_sompi = 123
                    audit = verify_assignment(args, Mock(call=read))
                    self.assertTrue(audit['miningAuthorized'])
                    self.assertEqual(audit['assignmentPhase'], 'effective')
                    with patch.dict(blocks[decision]['transactions'][0], inputs=[dict(signatureScript='other')]):
                        with self.assertRaisesRegex(ValueError, 'signed transaction'):
                            verify_assignment(args, Mock(call=read))
            rejected = dict(block=decision, anchor=anchor, yes=False, marker=marker,
                            opening=model['effectiveAdmissionOpening'], authority=authority)
            status = dict(anchor=anchor, state='REJECTED_BY_VOTE', decisionBlock=decision)
            with patch.dict(vote, yes=False), patch.dict(model, effectiveAdmissionYes=None, latestProposal=status, latestDecision=rejected):
                self.assertFalse(verify_vote(args, rpc)['yes'])
                with self.assertRaisesRegex(ValueError, 'no first assignment'):
                    verify_assignment(args, rpc)
                with patch.dict(status, state='CONFLICT_HELD'), self.assertRaisesRegex(ValueError, 'negative decision'):
                    verify_vote(args, rpc)
            with patch.dict(model, effectiveAdmissionAuthority=authority), patch.dict(report, authority=dict(authority, rosterMarker=anchor)):
                self.assertEqual(verify_vote(args, rpc)['decisionMarker'], marker)
            with patch.dict(model, effectiveAdmissionAuthority=dict(authority, rosterMarker=anchor)), self.assertRaisesRegex(ValueError, 'signed MAD2 opening'):
                verify_vote(args, rpc)
            self.assertEqual(result['containerBinding'], dict(containerRoot=CONTAINER, boundDaa=27))
            for altered in [dict(registeredTirInventoryRoot=descriptor), dict(containerBinding=None),
                            dict(containerBinding=dict(containerRoot=descriptor, boundDaa=27)),
                            dict(containerBinding=dict(containerRoot=CONTAINER, boundDaa=29))]:
                with patch.dict(model, altered), self.assertRaisesRegex(ValueError, 'selected SmolLM2 inventory'):
                    verify_vote(args, rpc)
            self.assertEqual(result['registrationRef'], registration_ref)
            self.assertEqual(result['kernelContract'], kernel)
            with patch.dict(model['effectiveAdmissionOpening'], kernelContract=descriptor):
                with self.assertRaisesRegex(ValueError, 'signed MAD2 opening'):
                    verify_vote(args, rpc)
            with patch.dict(authority, rosterMarker=anchor):
                with self.assertRaisesRegex(ValueError, 'signed MAD2 opening'):
                    verify_vote(args, rpc)
            with patch.dict(model['effectiveAdmissionOpening'], registrationRef=commitment):
                with self.assertRaisesRegex(ValueError, 'selected registration'):
                    verify_vote(args, rpc)
            with patch.dict(txs[1], payload=b'MAD2HX01'.hex()):
                with self.assertRaisesRegex(ValueError, 'signed disclosure'):
                    verify_vote(args, rpc)
            self.assertIs(result['miningAuthorized'], False)
            self.assertIsNone(result['marketMigrationPending'])
            with patch.dict(model, marketExists=False, marketMigrationPending=True, marketMigrationWaitingClaim=anchor):
                pending = verify_vote(args, rpc)
                self.assertEqual((pending['marketExists'], pending['marketMigrationPending'], pending['marketMigrationWaitingClaim']),
                                 (False, True, anchor))
            self.assertIsNone(result['nextAllocationBoundaryDaa'])  # older nodes
            model.update(selectedAllocationEpoch=2, nextAllocationBoundaryDaa=40)
            boundary = verify_vote(args, rpc)
            self.assertEqual((boundary['allocation'], boundary['selectedAllocationEpoch'], boundary['nextAllocationBoundaryDaa']),
                             (None, 2, 40))
            self.assertEqual((result['proposalAcceptingBlock'], result['decisionAcceptingBlock']), (decision, tip))
            for incomplete in ([a], [a, b, b]):
                accepted_proposal = incomplete
                with self.assertRaisesRegex(ValueError, 'accepted exactly once'):
                    verify_vote(args, rpc)
            accepted_proposal = [a, b]
            blocks[decision]['transactions'][0]['inputs'] = [dict(signatureScript='other')]
            with self.assertRaisesRegex(ValueError, 'signed transaction'):
                verify_vote(args, rpc)
            model['effectiveAdmissionMarker'] = commitment
            with self.assertRaisesRegex(ValueError, 'effective admission differs'):
                verify_vote(args, rpc)

    def test_later_proposal_parent_must_extend_reviewed_branch(self):
        from smol_admission_carriers import verify_inclusion
        reviewed, parent, digest, child, txid = (f"{i:0128x}" for i in range(1, 6))
        tx = dict(payload="00")
        header = dict(header=dict(hash=digest, daaScore=27), verboseData=dict(isChainBlock=True, selectedParentHash=parent),
                      transactions=[dict(tx, verboseData=dict(transactionId=txid))])
        ancestry = dict(removedChainBlockHashes=[], addedChainBlockHashes=[parent, digest, child])
        receipt = dict(removedChainBlockHashes=[], addedChainBlockHashes=[child],
                       acceptedTransactionIds=[dict(acceptingBlockHash=child, acceptedTransactionIds=[txid])])
        rpc = Mock()
        def call(method, args):
            if method == 'getBlock': return dict(block=header)
            return ancestry if args['startHash'] == reviewed else receipt
        rpc.call.side_effect = call
        args = rpc, digest, dict(templateParent=reviewed), [txid], [tx]
        self.assertEqual(verify_inclusion(*args, allow_later_parent=True), (27, child))
        with self.assertRaisesRegex(ValueError, 'enrollment block'):
            verify_inclusion(*args)
        for change in (dict(removedChainBlockHashes=[reviewed]), dict(addedChainBlockHashes=[digest, child])):
            with patch.dict(ancestry, change), self.assertRaisesRegex(ValueError, 'does not descend'):
                verify_inclusion(*args, allow_later_parent=True)

    def test_unsynchronized_rpc_cannot_authorize_funding_or_confirm_admission(self):
        from smol_admission_carriers import selected_admission
        for response in ({'isSynced': False}, {}, {'isSynced': 'true'}):
            for read in (lambda rpc: snapshot(rpc, 'parent', 'root'), selected_admission):
                with self.subTest(response=response, read=read):
                    rpc = Mock()
                    rpc.call.return_value = response
                    with self.assertRaisesRegex(ValueError, 'synchronized node'):
                        read(rpc)
                    rpc.call.assert_called_once_with('getServerInfo')

    def test_sink_header_commits_its_selected_parents_post_state(self):
        sink, parent, root, older = (b * 64 for b in ('11', '22', '33', '44'))
        rpc = Mock()
        child = dict(header=dict(hash=sink, palwStateRoot=root), verboseData=dict(selectedParentHash=parent))
        info = dict(network='testnet-12', sink=sink, virtualDaaScore=102)
        ancestry = dict(header=dict(hash=parent, palwStateRoot=older, daaScore=100))
        rpc.call.side_effect = [dict(isSynced=True), info, dict(block=child), dict(block=ancestry)]
        self.assertEqual(snapshot(rpc, parent, root), 100)
        rpc.call.side_effect = [dict(isSynced=True), info, dict(block=child), dict(block=ancestry)]
        self.assertEqual(snapshot(rpc, parent, root, include_sink=True), (100, sink))
        rpc.call.side_effect = [dict(isSynced=True), info, dict(block=child), dict(block=ancestry)]
        self.assertEqual(snapshot(rpc, parent, root, include_fee_clock=True), (100, sink, 102))
        for clock in (None, True, -1, 2**64, 102.0):
            invalid = dict(network='testnet-12', sink=sink)
            if clock is not None:
                invalid['virtualDaaScore'] = clock
            rpc.call.side_effect = [dict(isSynced=True), invalid, dict(block=child), dict(block=ancestry)]
            with self.subTest(clock=clock), self.assertRaisesRegex(ValueError, 'invalid virtual DAA'):
                snapshot(rpc, parent, root, include_fee_clock=True)
        rpc.call.side_effect = [dict(isSynced=True), info, dict(block=child)]
        with self.assertRaisesRegex(ValueError, 'commitment differs'):
            snapshot(rpc, parent, older)
        rpc.call.side_effect = [dict(isSynced=True), info, dict(block=child)]
        with self.assertRaisesRegex(ValueError, 'does not select'):
            snapshot(rpc, sink, root)

    def test_change_requires_confirmed_coin_and_matching_ancestor_fee(self):
        source, amount = next(iter(ROOTS.items()))
        txid, block = 'ab' * 64, 'cd' * 64
        root, index = source.split(':')
        parent = {'transactionId': root, 'index': int(index)}
        tx = {'verboseData': {'transactionId':txid}, 'inputs':[{'previousOutpoint': parent}],
              'payload':self.binding_payload(),
              'outputs':[{'value':amount - 469687, 'scriptPublicKey':SCRIPT}], 'subnetworkId':'4b' + '00'*19}
        rpc = Mock()
        rpc.call.return_value = {'block':{'header':{'hash':block}, 'transactions':[tx]}}
        with tempfile.TemporaryDirectory() as directory:
            db = Path(directory)/'admission.sqlite'
            reserve(db, [('binding',txid,source,469687)])
            self.assertEqual(authorized_value(txid+':0',rpc,{txid:block},db), amount-469687)
            with self.assertRaisesRegex(ValueError, 'source block'):
                authorized_value(txid+':0',rpc,{txid:'ef'*64},db)
            binding = tx['payload']
            changed = bytearray.fromhex(binding)
            changed[500] ^= 1
            for wrong in ['4d41443241553031', '0100af0100' + CLASS + '00' * 64,
                          changed.hex(), binding[:-2], binding + '00']:
                tx['payload'] = wrong
                with self.assertRaisesRegex(ValueError, 'authorized stage'):
                    authorized_value(txid+':0', rpc, {txid:block}, db)
            tx['payload'] = binding
            tx['outputs'][0]['value'] -= 1
            with self.assertRaisesRegex(ValueError,'ancestry value'):
                authorized_value(txid+':0',rpc,{txid:block},db)
            tx['outputs'][0]['scriptPublicKey'] = '0000'
            with self.assertRaisesRegex(ValueError,'approved registrant'):
                payment(tx)

    def test_change_checks_durable_signed_carrier_before_using_its_output(self):
        source, amount = next(iter(ROOTS.items()))
        root, index = source.split(':')
        txid, block = 'ab'*64, 'cd'*64
        fee = 489762
        tx = dict(inputs=[dict(previousOutpoint=dict(transactionId=root, index=int(index)), signatureScript='01')],
                  outputs=[dict(value=amount-fee, scriptPublicKey=SCRIPT)], subnetworkId='4b'+'00'*19,
                  payload=b'MAD2AU01'.hex())
        mined = dict(tx, verboseData=dict(transactionId=txid))
        rpc = Mock()
        rpc.call.return_value = dict(block=dict(header=dict(hash=block), transactions=[mined]))
        with tempfile.TemporaryDirectory() as directory:
            db = Path(directory)/'fees.sqlite'
            reserve(db, [('enrollment', txid, source, fee)], signed_transactions={txid:tx})
            self.assertEqual(authorized_value(txid+':0',rpc,{txid:block},db), amount-fee)
            mined['inputs'] = [dict(tx['inputs'][0], signatureScript='02')]
            with self.assertRaisesRegex(ValueError, 'reserved signed transaction'):
                authorized_value(txid+':0',rpc,{txid:block},db)

    def test_repository_manifest_serves_enrollment_and_vote(self):
        from smol_admission_carriers import MANIFEST_DIGESTS, freeze_file
        evidence = Path(__file__).resolve().parents[2] / 'docs/evidence/palw'
        with tempfile.TemporaryDirectory() as directory:
            frozen = Path(directory) / 'committee.json'
            freeze_file(evidence / 'testnet12-mad2-enrollment-public.json', MANIFEST_DIGESTS, frozen)
            committee = json.loads(frozen.read_bytes())
        predecessor = json.loads((evidence / 'testnet12-tb1-predecessor-public.json').read_bytes())
        self.assertEqual(committee['network'], 'testnet-12')
        self.assertEqual(committee['planId'], predecessor['planId'])
        self.assertEqual(committee['mad2EnrollmentPayloadHex'],
                         b'MAD2AU01'.hex() + predecessor['planBorshHex'] + committee['mad2TermsHex'])

    def test_binding_preflight_pins_manifest_before_native_review(self):
        source, amount = next(iter(ROOTS.items()))
        with tempfile.TemporaryDirectory() as directory:
            manifest = Path(directory) / 'original.json'
            manifest.write_bytes(b'original committee')
            args = SimpleNamespace(fee_outpoint=source, parent='parent', header='header', state_root='root',
                                   carriage='carriage', config='config', builder=Path('builder'), manifest=manifest)
            review = dict(selectedParent='parent', daa=20, migrationActivationDaa=12, commonRolesActivationDaa=12, initialRecoveryActivationDaa=12, authorityEnrolled=False,
                          genesisMarkets=[dict(marketEligibleUnderMigrationRules=True, enrollmentMarketError=None,
                                              migrationPending=False, migrationCompleted=False, moe3Exists=False)],
                          coinbaseSpendMaturityDaa=10, bindingReview=dict(inventory=INVENTORY, registeredHex64MarketEligible=True,
                          container=None, activeRegistrant=dict(outpoint=REGISTRANT_BOND, address=ADDRESS)))
            profile = dict(genesisHash=TESTNET12_GENESIS, consensusParamsId='bc'*32, consensusScheduleId='cd'*32)
            review.update(profile)
            rpc = Mock()
            rpc.call.return_value = profile
            review['bindingReview']['class'] = CLASS
            def native(command):
                frozen = Path(command[-2])
                self.assertNotEqual(frozen, manifest)
                self.assertEqual(frozen.read_bytes(), b'original committee')
                return json.dumps(review)
            entry = dict(amount=amount, scriptPublicKey=SCRIPT, blockDaaScore=10, isCoinbase=True)
            with (patch('smol_admission_carriers.MANIFEST_DIGESTS', (hashlib.sha256(manifest.read_bytes()).hexdigest(),)),
                  patch('smol_admission_carriers.snapshot', return_value=(20, 'tip', 22)) as snapshot,
                  patch('smol_admission_carriers.spendable', return_value={source:entry}) as funding,
                  patch('smol_admission_carriers.subprocess.check_output', side_effect=native) as builder):
                binding = binding_preflight(args, rpc)
                self.assertEqual(funding.call_args.kwargs, dict(expected_sink='tip', expected_virtual_daa=22))
                self.assertEqual(binding['feeOutpoint'], source)
                self.assertEqual(binding['reviewClockSource'], 'parent')
                self.assertFalse(binding['enrollmentEligibilityProven'])
                self.assertEqual(snapshot.call_count, 2)
                review['bindingReview']['registeredHex64MarketEligible'] = False
                with self.assertRaisesRegex(ValueError, 'paid vote market'):
                    binding_preflight(args, rpc)
                review['bindingReview']['registeredHex64MarketEligible'] = True
                self.assertEqual(snapshot.call_count, 3)
                snapshot.return_value = (19, 'tip', 22)
                with self.assertRaisesRegex(ValueError, 'reviewed DAA'):
                    binding_preflight(args, rpc)
                snapshot.return_value = (20, 'tip', 22)
                snapshot.side_effect = [(20, 'tip', 22), (20, 'sibling', 22)]
                with self.assertRaisesRegex(ValueError, 'selected tip changed'):
                    binding_preflight(args, rpc)
                snapshot.side_effect = None
                manifest.write_bytes(b'other committee')
                with self.assertRaisesRegex(ValueError, 'unexpected approved file'):
                    binding_preflight(args, rpc)
                self.assertEqual(builder.call_count, 4)

    def test_deployed_binding_preflight_does_not_authorize_expired_enrollment(self):
        source, amount = next(iter(ROOTS.items()))
        parent, tip = 'a2'*64, 'a1'*64
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = SimpleNamespace(fee_outpoint=source, parent=parent, header='ab'*64, state_root='cc'*64,
                                   carriage=root/'state', manifest=root/'manifest', cli=root/'cli', borsh_port=1,
                                   override_params_file=root/'node.json')
            args.carriage.write_bytes(b'selected')
            args.manifest.write_bytes(b'original')
            args.cli.write_bytes(b'cli')
            args.override_params_file.write_bytes(b'profile')
            profile = dict(genesisHash=TESTNET12_GENESIS, consensusParamsId='bc'*32, consensusScheduleId='cd'*32)
            review = dict(profile, selectedParent=parent, daa=31025, reviewDaa=31026,
                          migrationActivationDaa=24618, commonRolesActivationDaa=24618, initialRecoveryActivationDaa=24618,
                          authorityEnrolled=False, committeeConsentTransactionPresent=False, serviceUntilExclusive=28714,
                          enrollmentEligibilityError=None, marketAndAuthorityPreflightPassed=False,
                          genesisMarkets=[dict(marketEligibleUnderMigrationRules=True, enrollmentMarketError=None,
                                               migrationPending=False, migrationCompleted=False, moe3Exists=False)],
                          coinbaseSpendMaturityDaa=600, bindingReview={'inventory':INVENTORY, 'class':CLASS,
                          'registeredHex64MarketEligible':True, 'container':None,
                          'activeRegistrant':dict(outpoint=REGISTRANT_BOND, address=ADDRESS)})

            def native(command):
                self.assertIn('review-mad2-enrollment', command)
                self.assertNotIn('--funding', command)
                self.assertEqual(command[command.index('--pinned-block') + 1], tip)
                self.assertEqual(Path(command[command.index('--override-params-file') + 1]).read_bytes(), b'profile')
                return json.dumps(review)

            def call(method, params=None):
                if method == 'getBlock':
                    return dict(block=dict(header=dict(hash=tip, daaScore=31026)))
                if method == 'getPalwStateCarriage':
                    return dict(available=True, offset=0, totalBytes=8, header=dict(hash=tip),
                                parentHeader=dict(hash=parent), stateRoot=args.state_root, bytes=b'selected'.hex())
                if method == 'getPalwNodeStatus':
                    return profile
                self.fail(method)

            rpc = Mock()
            rpc.call.side_effect = call
            entry = dict(amount=amount, scriptPublicKey=SCRIPT, blockDaaScore=14267, isCoinbase=True)
            with (patch('smol_admission_carriers.MANIFEST_DIGESTS', (hashlib.sha256(b'original').hexdigest(),)),
                  patch('smol_admission_carriers.ENROLLMENT_CLI_SHA256', hashlib.sha256(b'cli').hexdigest()),
                  patch('smol_admission_carriers.snapshot', return_value=(31025, tip, 31027)),
                  patch('smol_admission_carriers.spendable', return_value={source:entry}),
                  patch('smol_admission_carriers.subprocess.check_output', side_effect=native),
                  patch('smol_admission_carriers.subprocess.run', side_effect=AssertionError('unexpected funding'))):
                result = binding_preflight(args, rpc)
                self.assertEqual(result['feeOutpoint'], source)
                self.assertFalse(result['enrollmentEligibilityProven'])
                self.assertEqual(result['reviewDaa'], 31026)
                self.assertEqual(result['parentDaa'], 31025)
                self.assertEqual(result['reviewClockSource'], 'selectedTip')
                self.assertEqual(result['serviceUntilExclusive'], 28714)
                for key, bad in [('reviewDaa',31025), ('daa',31024), ('selectedParent',tip),
                                 ('committeeConsentTransactionPresent',True), ('consensusParamsId','dd'*32)]:
                    original = review[key]
                    review[key] = bad
                    with self.subTest(key=key), self.assertRaises(ValueError):
                        binding_preflight(args, rpc)
                    review[key] = original
                args.carriage.write_bytes(b'other')
                with self.assertRaisesRegex(ValueError, 'carriage differs'):
                    binding_preflight(args, rpc)

    def test_binding_acceptance_controls_each_admission_spend(self):
        row = {'class':CLASS, 'inventory':INVENTORY, 'container':None}
        review = dict(bindingReview=row)
        for signer in [None, dict(outpoint=REGISTRANT_BOND, address='another'), dict(outpoint='another', address=ADDRESS)]:
            row['activeRegistrant'] = signer
            with self.assertRaisesRegex(ValueError, 'active SmolLM2 registrant'):
                check_binding(review, 'binding')
        row['activeRegistrant'] = dict(outpoint=REGISTRANT_BOND, address=ADDRESS)
        check_binding(review, 'binding')
        for stage in ('enrollment', 'proposal', 'vote'):
            with self.assertRaisesRegex(ValueError, 'not yet accepted'):
                check_binding(review, stage)
        row['container'] = CONTAINER
        with self.assertRaisesRegex(ValueError, 'already accepted'):
            check_binding(review, 'binding')
        for stage in ('enrollment', 'proposal', 'vote'):
            check_binding(review, stage)
        row['container'] = 'ff' * 64
        for stage in ('binding', 'enrollment', 'proposal', 'vote'):
            with self.assertRaisesRegex(ValueError, 'conflicting'):
                check_binding(review, stage)
        row['inventory'] = '00' * 64
        with self.assertRaisesRegex(ValueError, 'identity'):
            check_binding(review, 'binding')

    def test_local_review_requires_deployed_profile(self):
        profile = dict(genesisHash=TESTNET12_GENESIS, consensusParamsId='bc'*32, consensusScheduleId='cd'*32)
        rpc = Mock()
        rpc.call.return_value = profile
        alternate = dict(profile, genesisHash='ab'*64)
        rpc.call.return_value = alternate
        with self.assertRaisesRegex(ValueError, 'public testnet-12'):
            check_live_profile(alternate, rpc)
        rpc.call.return_value = profile
        check_live_profile(profile, rpc)
        for key in profile:
            for value in (None, '00', 'ef'*(len(profile[key])//2)):
                with self.subTest(key=key, value=value), self.assertRaisesRegex(ValueError, key):
                    check_live_profile(dict(profile, **{key:value}), rpc)

    def test_coinbase_maturity_at_selected_parent(self):
        entry = dict(blockDaaScore=100, isCoinbase=True)
        with self.assertRaisesRegex(ValueError, 'not mature'):
            check_coin_maturity(entry, 109, 10)
        check_coin_maturity(entry, 110, 10)
        check_coin_maturity(dict(entry, isCoinbase=False), 101, 10)

    def test_requires_active_migration_before_funding(self):
        market = dict(marketEligibleUnderMigrationRules=True, enrollmentMarketError=None,
                      migrationPending=False, migrationCompleted=False, moe3Exists=False)
        review = dict(selectedParent='p', daa=12, migrationActivationDaa=12, commonRolesActivationDaa=12, initialRecoveryActivationDaa=12, genesisMarkets=[market], authorityEnrolled=False)
        check_migration(review, 'p')
        with self.assertRaisesRegex(ValueError, 'no market migration activation DAA'):
            check_migration(dict(review, migrationActivationDaa=None, daa=99999), 'p')
        with self.assertRaisesRegex(ValueError, 'activates at DAA 13; selected parent DAA is 12'):
            check_migration(dict(review, migrationActivationDaa=13, commonRolesActivationDaa=13, initialRecoveryActivationDaa=13), 'p')
        for change in (dict(migrationActivationDaa=False), dict(migrationActivationDaa=-1),
                       dict(selectedParent='other'), dict(genesisMarkets=[]),
                       dict(genesisMarkets=[dict(market, enrollmentMarketError='pending')])):
            with self.subTest(change=change), self.assertRaises(ValueError):
                check_migration(dict(review, **change), 'p')

        for field in ('commonRolesActivationDaa', 'initialRecoveryActivationDaa'):
            for boundary in (None, False, 11, 13):
                with self.subTest(field=field, boundary=boundary), self.assertRaisesRegex(ValueError, field):
                    check_migration(dict(review, **{field: boundary}), 'p')
            missing = dict(review)
            del missing[field]
            with self.assertRaisesRegex(ValueError, field):
                check_migration(missing, 'p')

        for key in ('migrationPending', 'migrationCompleted', 'moe3Exists'):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, 'cannot start migration'):
                check_migration(dict(review, genesisMarkets=[dict(market, **{key: True})]), 'p')

    def test_followup_admission_uses_the_selected_committee_and_migration_state(self):
        pending = dict(migrationPending=True, migrationCompleted=False, moe3Exists=False)
        completed = dict(migrationPending=False, migrationCompleted=True, moe3Exists=True,
                         marketEligibleUnderMigrationRules=False, enrollmentMarketError='already initialized')
        review = dict(selectedParent='p', daa=20, migrationActivationDaa=12, commonRolesActivationDaa=12, initialRecoveryActivationDaa=12, authorityEnrolled=True,
                      enrolledAuthorityMatchesManifest=True, genesisMarkets=[completed, pending])
        for stage in ('binding', 'proposal', 'vote'):
            check_migration(review, 'p', stage)
        with self.assertRaisesRegex(ValueError, 'already enrolled'):
            check_migration(review, 'p', 'enrollment')
        for stage in ('proposal', 'vote'):
            with self.assertRaisesRegex(ValueError, 'enrollment required'):
                check_migration(dict(review, authorityEnrolled=False), 'p', stage)
            with self.assertRaisesRegex(ValueError, 'manifest'):
                check_migration(dict(review, enrolledAuthorityMatchesManifest=False), 'p', stage)
            for row in (dict(completed, moe3Exists=False), dict(completed, migrationPending=True),
                        dict(pending, migrationPending=False), dict(pending, moe3Exists=True)):
                with self.subTest(stage=stage, row=row), self.assertRaisesRegex(ValueError, 'inconsistent'):
                    check_migration(dict(review, genesisMarkets=[row]), 'p', stage)

    def test_vote_funding_uses_proposal_roster_after_rotation(self):
        roster = dict(rosterMarker='a'*128, policy='b'*128, version=1)
        review = dict(roster, selectedParent='p', daa=20, migrationActivationDaa=12, commonRolesActivationDaa=12, initialRecoveryActivationDaa=12,
                      authorityEnrolled=True, enrolledAuthorityMatchesManifest=False,
                      genesisMarkets=[dict(migrationPending=False, migrationCompleted=True, moe3Exists=True)])
        check_migration(review, 'p', 'vote', roster)
        for wrong in (dict(roster, version=2), {}, None):
            with self.assertRaisesRegex(ValueError, 'manifest'):
                check_migration(review, 'p', 'vote', wrong)
        with self.assertRaisesRegex(ValueError, 'manifest'):
            check_migration(review, 'p', 'proposal', roster)

    def test_fee_input_requires_registrant_lock_view_and_no_local_reservation(self):
        source = next(iter(ROOTS))
        txid, index = source.split(':')
        outpoint = dict(transactionId=txid, index=int(index))
        fees = [dict(point=outpoint)]
        entry = dict(amount=ROOTS[source], scriptPublicKey=SCRIPT)
        def check(locks, stake=False):
            rpc = Mock()
            rpc.call.side_effect = [dict(entries=[dict(outpoint=outpoint, utxoEntry=entry)]), dict(entries=[]),
                                    dict(available=True, bondKnown=True, classId=CLASS, lockedBondOutpoints=locks,
                                         chainPoint='a1'*64, daaScore=102),
                                    dict(available=stake)]
            return spendable(rpc, fees, **self.LOCK_CLOCK)
        self.assertEqual(check([REGISTRANT_BOND]), {source: entry})
        for status in (True, None):
            with self.subTest(stake=status), self.assertRaisesRegex(ValueError, 'stake bond'):
                check([REGISTRANT_BOND], status)
        with self.assertRaisesRegex(ValueError, 'reserved by PALW'):
            check([REGISTRANT_BOND, source])
        with self.assertRaisesRegex(ValueError, 'view unavailable'):
            check([])

    def test_duplicate_fee_row_cannot_mask_a_conflicting_amount(self):
        source = next(iter(ROOTS))
        txid, index = source.split(':')
        outpoint = dict(transactionId=txid, index=int(index))
        for initial in (0, ROOTS[source]):
            rpc = Mock()
            rows = [dict(outpoint=outpoint, utxoEntry=dict(amount=n)) for n in (initial, ROOTS[source])]
            rpc.call.side_effect = [dict(entries=rows), dict(entries=[]),
                                    dict(available=True, bondKnown=True, classId=CLASS, lockedBondOutpoints=[REGISTRANT_BOND],
                                         chainPoint='a1'*64, daaScore=102),
                                    dict(available=False)]
            with self.subTest(initial=initial), self.assertRaisesRegex(ValueError, 'duplicate fee UTXO'):
                spendable(rpc, [dict(point=outpoint)], **self.LOCK_CLOCK)

    def test_enrollment_checks_the_separate_consent_fee_input_for_conflicts(self):
        txid, index = next(iter(ROOTS)).split(':')
        fees = [dict(point=dict(transactionId=txid, index=int(index)))]
        txid, index = CONSENT_FEE_INPUT.split(':')
        point = dict(transactionId=txid, index=int(index))
        pending = dict(sending=[dict(transaction=dict(inputs=[dict(previousOutpoint=point)]))], receiving=[])
        rpc = Mock()
        rpc.call.side_effect = [dict(entries=[]), dict(entries=[pending])]
        with self.assertRaisesRegex(ValueError, 'already pending'):
            spendable(rpc, fees, (CONSENT_FEE_INPUT,), **self.LOCK_CLOCK)
        rpc.call.side_effect = [dict(entries=[]), dict(entries=[]),
                                dict(available=True, bondKnown=True, classId=CLASS,
                                     lockedBondOutpoints=[REGISTRANT_BOND, CONSENT_FEE_INPUT], chainPoint='a1'*64,
                                     daaScore=102)]
        with self.assertRaisesRegex(ValueError, 'locked or reserved'):
            spendable(rpc, fees, (CONSENT_FEE_INPUT,), **self.LOCK_CLOCK)

    def prepare_enrollment(self, db, change=None, *, legacy=False, old_cli=False, replace_cli=False, profile=None,
                           parent_change=None, tip_change=None, lock_before=None, consent_clock=None):
        # No key, node or signer. Use the real funding checks, packet and journal.
        def outpoint(source):
            txid, index = source.split(':')
            return dict(transactionId=txid, index=int(index))

        source = next(iter(ROOTS))
        primary, consent = outpoint(source), outpoint(CONSENT_FEE_INPUT)
        tip, parent = 'a1'*64, 'a2'*64
        args = SimpleNamespace(stage='enrollment', db=db, parent=parent, header='a3'*64, history=None,
                               request=db.parent/'request', manifest=db.parent/'manifest', candidate=db.parent/'candidate',
                               bond_consent_transaction=db.parent/'support', cli=db.parent/'cli', borsh_port=1)
        if profile:
            args.override_params_file = db.parent/'node.json'
            args.override_params_file.write_bytes(b'{"test":1}')
            args.carriage = db.parent/'state'
            args.carriage.write_bytes(b'state')
            args.state_root = 'fe'*64
        args.request.write_text(json.dumps(dict(point=primary)))
        args.cli.write_bytes(b'legacy' if old_cli else b'current')

        def carrier(tag, point, value):
            return dict(payload=tag.hex(), subnetworkId='4b' + '00'*19,
                        inputs=[dict(previousOutpoint=point, signatureScript='01')],
                        outputs=[dict(value=value, scriptPublicKey=SCRIPT)])

        enrollment = carrier(b'MAD2AU01', primary, ROOTS[source] - 43)
        support = carrier(b'MAD2BD01', consent, CONSENT_INPUT_SOMPI - 13)
        args.bond_consent_transaction.write_text(json.dumps(support))
        args.manifest.write_text(json.dumps(dict(mad2EnrollmentPayloadHex=enrollment['payload'])))
        args.candidate.write_text('{}')
        envelope = dict(source_parent=parent, pinned_block=tip, genesis=TESTNET12_GENESIS,
                        transactions=[enrollment, support])
        reviewed = dict(fundedGovernanceActive=True, daa=100, reviewDaa=100, coinbaseSpendMaturityDaa=2,
                        policy=1, version=1, rosterMarker='b1'*64, plan='b2'*64, selectedParent=parent,
                        migrationActivationDaa=90, commonAdmissionActive=True, marketMigrationActive=True,
                        authorityEnrolled=False, serviceUntilExclusive=4186 if legacy else 102,
                        committeeConsentTransactionPresent=False, marketAndAuthorityPreflightPassed=False,
                        genesisHash=TESTNET12_GENESIS, consensusParamsId='ba'*32, consensusScheduleId='bb'*32,
                        bindingReview={'inventory': INVENTORY, 'container': CONTAINER, 'class': CLASS,
                                       'registeredHex64MarketEligible': True,
                                       'activeRegistrant': dict(outpoint=REGISTRANT_BOND, address=ADDRESS)})
        reviewed.update(commonRolesActivationDaa=90, initialRecoveryActivationDaa=90,
                        genesisMarkets=[dict(marketEligibleUnderMigrationRules=True, enrollmentMarketError=None,
                                             migrationPending=False, migrationCompleted=False, moe3Exists=False)])
        if profile:
            reviewed.update(reviewDaa=101)
        if not legacy:
            reviewed['enrollmentEligibilityError'] = None
        reviewed.update(parent_change or {})
        current = dict(reviewed, reviewDaa=101, committeeConsentTransactionPresent=True,
                       marketAndAuthorityPreflightPassed=True)
        current['enrollmentEligibilityError'] = None
        current.update(tip_change or {})
        issued = False

        prefixes = []

        def check_prefix(command):
            if not profile:
                self.assertNotIn('--override-params-file', command)
                return
            prefix = command[:command.index('mining')]
            frozen = Path(prefix[prefix.index('--override-params-file') + 1])
            self.assertNotEqual(frozen, args.override_params_file)
            self.assertEqual(frozen.read_bytes(), b'{"test":1}')
            prefixes.append(prefix)
            self.assertEqual(prefix, prefixes[0])

        def review(command):
            check_prefix(command)
            self.assertIn('review-mad2-enrollment', command)
            self.assertNotIn('--funding', command)
            self.assertEqual(command[command.index('--pinned-block') + 1], tip)
            combined = Path(command[command.index('--manifest') + 1])
            if profile and len(prefixes) == 1:
                self.assertEqual(combined.read_bytes(), args.manifest.read_bytes())
                args.override_params_file.write_bytes(b'changed')
                return json.dumps(reviewed)
            if profile == 'tamper':
                Path(command[command.index('--override-params-file') + 1]).write_bytes(b'replaced')
            self.assertEqual(json.loads(combined.read_bytes())['bondConsentTransaction'], support)
            if replace_cli:
                args.cli.write_bytes(b'replaced')
            return json.dumps(current)

        def builder(command, **options):
            nonlocal issued
            self.assertIsNone(consent_clock, 'signer reached with mismatched consent observation')
            self.assertIsNone(lock_before, 'signer reached with mismatched lock observation')
            self.assertFalse(old_cli or replace_cli or parent_change or tip_change, 'signer reached despite failed enrollment review')
            check_prefix(command)
            if profile:
                self.assertEqual(profile, 'ok')
                self.assertEqual(len(prefixes), 3)
            self.assertIn('fund-mad2-enrollment', command)
            self.assertFalse(issued)
            issued = True
            Path(command[-1]).write_text(json.dumps(envelope))
            receipt = dict(pinnedBlock=tip, transactionId='c1'*64, committeeConsentTransactionId='c2'*64)
            return SimpleNamespace(stdout=json.dumps(receipt))

        def call(method, params=None):
            fault = change if issued else None
            if method == 'getServerInfo':
                return dict(isSynced=True)
            if method == 'getBlockDagInfo':
                return dict(network='testnet-12', sink='a4'*64 if fault == 'branch' else tip,
                            virtualDaaScore=103 if fault == 'clock' else 102)
            if method == 'getPalwNodeStatus':
                return {k:reviewed[k] for k in ('genesisHash', 'consensusParamsId', 'consensusScheduleId')}
            if method == 'getPalwStateCarriage':
                self.assertEqual(params['blockHash'], tip)
                data = b'other' if profile == 'bad-state' else b'state'
                return dict(available=True, offset=0, totalBytes=len(data), header=dict(hash=tip),
                            parentHeader=dict(hash=parent), stateRoot='fa'*64 if profile == 'bad-root' else args.state_root,
                            bytes=data.hex())
            if method == 'getBlock':
                digest = params['hash']
                if digest == parent:
                    return dict(block=dict(header=dict(hash=parent, daaScore=100)))
                self.assertEqual(digest, 'a4'*64 if fault == 'branch' else tip)
                return dict(block=dict(header=dict(hash=digest, daaScore=101, palwStateRoot=args.header),
                                       verboseData=dict(selectedParentHash=parent)))
            if method == 'getUtxosByAddresses':
                def coin(point, value):
                    return dict(outpoint=point, utxoEntry=dict(amount=value, scriptPublicKey=SCRIPT,
                                                             blockDaaScore=11, isCoinbase=False))
                entries = [coin(primary, ROOTS[source] - int(fault == 'primary'))]
                if fault != 'missing':
                    entries.append(coin(consent, CONSENT_INPUT_SOMPI - int(fault == 'amount')))
                return dict(entries=entries)
            if method == 'getMempoolEntriesByAddresses':
                pending = dict(sending=[dict(transaction=support)], receiving=[])
                return dict(entries=[pending] if fault == 'pending' else [])
            if method == 'getPalwProducerFacts':
                locks = [REGISTRANT_BOND] + ([CONSENT_FEE_INPUT] if fault == 'lock' else [])
                clock = dict(chainPoint='a4'*64 if fault == 'lock-tip' else tip,
                             daaScore=103 if fault == 'lock-clock' else 102)
                if not issued and lock_before is not None:
                    clock = lock_before
                return dict(available=True, bondKnown=True, classId=CLASS, lockedBondOutpoints=locks, **clock)
            if method == 'getStakeBond':
                return dict(available=fault == 'stake' and params['bondOutpoint'] == CONSENT_FEE_INPUT)
            if method == 'getPalwAcceptanceReads':
                clock = dict(virtualDaa=102) if consent_clock is None else consent_clock
                return dict(available=True, sink=tip, **clock, outpoints=[dict(outpoint=CONSENT_FEE_INPUT, present=True,
                            amount=CONSENT_INPUT_SOMPI, scriptVersion=0, scriptHex=SCRIPT[4:])])
            self.fail(method)

        rpc = Mock()
        rpc.call.side_effect = call
        with (patch('smol_admission_carriers.read_admission', return_value=reviewed),
              patch('smol_admission_carriers.MANIFEST_DIGESTS', (hashlib.sha256(args.manifest.read_bytes()).hexdigest(),)),
              patch('smol_admission_carriers.CANDIDATE', hashlib.sha256(args.candidate.read_bytes()).hexdigest()),
              patch('smol_admission_carriers.ENROLLMENT_CLI_SHA256', hashlib.sha256(b'current').hexdigest()),
              patch('smol_admission_carriers.subprocess.check_output', side_effect=review),
              patch('smol_admission_carriers.subprocess.run', side_effect=builder)):
            result = prepare(args, rpc)
        self.assertTrue(issued)
        self.assertEqual(result['signedStage'], envelope)
        self.assertEqual(heartbeat_packet(db, 'enrollment'), envelope)
        self.assertEqual(lookup(db, 'enrollment'), dict(txid='c1'*64, outpoint=source, fee=43))

    def prepare_followup(self, db, stage, fault=None):
        # RC1 emits a report on stdout and a separate SignedStage on disk.
        # Keep the actual preparation, profile pinning, reservation and recovery paths.
        tip, parent, other = 'a1'*64, 'a2'*64, 'a4'*64
        vote = stage == 'vote'
        args = SimpleNamespace(stage=stage, db=db, parent=parent, header='a3'*64, history=None,
                               request=db.parent/'request', manifest=db.parent/'manifest', candidate=db.parent/'candidate',
                               cli=db.parent/'cli', borsh_port=1, override_params_file=db.parent/'node.json',
                               carriage=db.parent/'state', state_root='fe'*64)
        args.cli.write_bytes(b'current')
        args.carriage.write_bytes(b'state')
        args.override_params_file.write_bytes(b'{"test":1}')
        args.manifest.write_text(json.dumps(dict(network='testnet-12', mad2TermsHex='01', mad2EnrollmentPayloadHex='02')))
        descriptor, disclosure = 'd1'*64, b'\x11\x12'
        args.candidate.write_text(json.dumps(dict(network='testnet-12', classId=CLASS, inventoryRoot=INVENTORY,
                                                  descriptor=descriptor, programDisclosureHex=disclosure.hex())))
        roster = dict(rosterMarker='b1'*64, policy='b2'*64, version=1)
        opening = dict(selectedTip=tip, selectedDaa=101, proposalBlock='b3'*64, commitment='b4'*64,
                       authority=dict(roster, version=2) if fault == 'roster' else roster,
                       deadlineExclusive=120, generation=1, descriptor=descriptor)
        review = dict(roster, selectedParent=other if fault == 'parent' else parent, daa=100, reviewDaa=101,
                      migrationActivationDaa=90, commonRolesActivationDaa=90, initialRecoveryActivationDaa=90,
                      genesisHash=TESTNET12_GENESIS, consensusParamsId='ba'*32, consensusScheduleId='bb'*32,
                      coinbaseSpendMaturityDaa=2, commonAdmissionActive=True, marketMigrationActive=True,
                      authorityEnrolled=fault != 'unenrolled', enrolledAuthorityMatchesManifest=not vote,
                      committeeConsentTransactionPresent=False, enrollmentEligibilityError='already enrolled',
                      fundedGovernanceActive=True, serviceUntilExclusive=4186,
                      genesisMarkets=[dict(migrationPending=False, migrationCompleted=True, moe3Exists=True)],
                      bindingReview=dict(inventory=INVENTORY, container=CONTAINER, **{'class': CLASS},
                                         registeredHex64MarketEligible=True))
        stages = ['vote'] if vote else ['proposal', 'disclosure']
        payloads = [b'MAD2QC03'] if vote else [b'MAD2PR02', b'MAD2HX01' + disclosure]
        ids, fees, txs, entries = [], [], [], []
        for i, (source, payload) in enumerate(zip(ROOTS, payloads)):
            txid, index = source.split(':')
            point = dict(transactionId=txid, index=int(index))
            ids.append(('c1' if i == 0 else 'c2')*64)
            fees.append(dict(point=point, payer_seed='unused'))
            entries.append(dict(outpoint=point, utxoEntry=dict(amount=ROOTS[source], scriptPublicKey=SCRIPT,
                                                               blockDaaScore=11, isCoinbase=False)))
            txs.append(dict(payload=payload.hex(), subnetworkId='4b' + '00'*19,
                            inputs=[dict(previousOutpoint=point, signatureScript='01')],
                            outputs=[dict(value=ROOTS[source] - 43 - i, scriptPublicKey=SCRIPT)]))
        report = dict(point=parent, selectedParent=parent, reviewDaa=101, deadlineExclusive=120,
                      commitment=opening['commitment'], transactions=txs)
        if vote:
            request = dict(yes=True, anchor=opening['proposalBlock'], expectedCommitment=opening['commitment'],
                           operation=dict(action='assemble', funding=fees[0],
                                          votes=[dict(slot=i, signatureHex='01') for i in range(3)]))
            report.update(anchor=request['anchor'], yes=True, transactionId=ids[0], decisionMarker='d2'*64)
        else:
            request = dict(proposalId='d3'*64, deadlineExclusive=120, fees=fees)
            report.update(proposalId=request['proposalId'], descriptor=descriptor, generation=1, transactionIds=ids)
        if fault == 'expired':
            opening['deadlineExclusive'] = 101
            if not vote:
                request['deadlineExclusive'] = 101
        if fault == 'inactive':
            review['commonAdmissionActive'] = False
        if fault == 'reviewClock':
            review['reviewDaa'] = 100
        if fault == 'packetClock':
            report['reviewDaa'] = 100
        if fault == 'id':
            if vote:
                report['transactionId'] = '00'*64
            else:
                report['transactionIds'] = [ids[0], ids[0]]
        if fault == 'count':
            report['transactions'] = txs + [txs[0]]
        if fault == 'deadline':
            report['deadlineExclusive'] += 1
        if fault == 'missingSig':
            txs[0]['inputs'][0]['signatureScript'] = ''
        if fault == 'disclosure':
            txs[1]['payload'] = b'MAD2HX01other'.hex()
        if fault == 'initialWindowClosed':
            review.update(fundedGovernanceActive=False, serviceUntilExclusive=None)
        args.request.write_text(json.dumps(request))
        issued = False
        prefixes = []

        def check_command(command):
            prefix = command[:command.index('mining')]
            frozen = Path(prefix[prefix.index('--override-params-file') + 1])
            self.assertNotEqual(frozen, args.override_params_file)
            self.assertEqual(frozen.read_bytes(), b'{"test":1}')
            prefixes.append(prefix)
            self.assertEqual(prefixes[0], prefix)
            self.assertEqual(command[command.index('--pinned-block') + 1], tip)

        def observe(command):
            check_command(command)
            self.assertIn('review-mad2-enrollment', command)
            args.override_params_file.write_bytes(b'changed')
            return json.dumps(review)

        def builder(command, **options):
            nonlocal issued
            self.assertNotIn(fault, ('unenrolled', 'parent', 'roster'))
            self.assertFalse(issued)
            self.assertTrue(prefixes)
            check_command(command)
            self.assertIn('prepare-mad2-model-quorum' if vote else 'prepare-mad2-model-proposal', command)
            self.assertNotIn('--class', command)
            checked = json.loads(Path(command[command.index('--request') + 1]).read_bytes())
            if vote:
                self.assertEqual(Path(command[command.index('--manifest') + 1]).read_bytes(), args.manifest.read_bytes())
                self.assertEqual(checked['operation']['votes'], request['operation']['votes'])
            candidate = checked['candidate'] if vote else command[command.index('--candidate') + 1]
            self.assertEqual(Path(candidate).read_bytes(), args.candidate.read_bytes())
            issued = True
            saved = json.loads(json.dumps(report['transactions']))
            if fault == 'packet':
                saved[-1]['inputs'][0]['signatureScript'] = '02'
            envelope = dict(genesis=TESTNET12_GENESIS, pinned_block=tip, source_parent=parent, transactions=saved)
            if fault == 'pinned':
                envelope['pinned_block'] = other
            Path(command[command.index('--output-packet') + 1]).write_text(json.dumps(envelope))
            return SimpleNamespace(stdout=json.dumps(report))

        def call(method, params=None):
            if method == 'getPalwNodeStatus':
                return {k:review[k] for k in ('genesisHash', 'consensusParamsId', 'consensusScheduleId')}
            if method == 'getPalwStateCarriage':
                self.assertEqual(params['blockHash'], tip)
                return dict(available=True, offset=0, totalBytes=5, header=dict(hash=tip),
                            parentHeader=dict(hash=parent), stateRoot=args.state_root, bytes=b'state'.hex())
            if method == 'getBlock':
                self.assertEqual(params['hash'], tip)
                return dict(block=dict(header=dict(hash=tip, daaScore=101)))
            if method == 'getUtxosByAddresses':
                return dict(entries=entries)
            if method == 'getMempoolEntriesByAddresses':
                return dict(entries=[])
            if method == 'getPalwProducerFacts':
                return dict(available=True, bondKnown=True, classId=CLASS, lockedBondOutpoints=[REGISTRANT_BOND],
                            chainPoint=tip, daaScore=102)
            if method == 'getStakeBond':
                return dict(available=False)
            self.fail(method)

        rpc = Mock()
        rpc.call.side_effect = call
        def current(*args, **kwargs):
            return 100, other if issued and fault == 'tip' else tip, 102

        with (patch('smol_admission_carriers.snapshot', side_effect=current),
              patch('smol_admission_carriers.verify_proposal', return_value=opening) as audited,
              patch('smol_admission_carriers.MANIFEST_DIGESTS', (hashlib.sha256(args.manifest.read_bytes()).hexdigest(),)),
              patch('smol_admission_carriers.CANDIDATE', hashlib.sha256(args.candidate.read_bytes()).hexdigest()),
              patch('smol_admission_carriers.ENROLLMENT_CLI_SHA256', hashlib.sha256(b'current').hexdigest()),
              patch('smol_admission_carriers.subprocess.check_output', side_effect=observe),
              patch('smol_admission_carriers.subprocess.run', side_effect=builder)):
            if fault and fault != 'initialWindowClosed':
                with self.assertRaises(ValueError):
                    prepare(args, rpc)
                self.assertTrue(prefixes)
                self.assertEqual(issued, fault not in ('unenrolled', 'parent', 'roster', 'expired', 'inactive', 'reviewClock'))
                self.assertFalse(db.exists())
                return
            result = prepare(args, rpc)
        self.assertTrue(issued)
        self.assertEqual(audited.called, vote)
        for i, name in enumerate(stages):
            self.assertEqual(lookup(db, name, include_transaction=True),
                             dict(txid=ids[i], outpoint=list(ROOTS)[i], fee=43+i, transaction=txs[i]))
        if vote:
            self.assertEqual(result['transaction'], txs[0])
            expected = dict(stage='vote', selectedParent=parent, templateParent=tip, marker=report['decisionMarker'],
                            transactionId=ids[0], transaction=txs[0], deadlineExclusive=120)
        else:
            self.assertEqual(lookup_packet(db, stage), dict(report, templateParent=tip))
            # local_mad2::Packet denies unknown fields, including CLI audit fields.
            expected = dict(selectedParent=parent, templateParent=tip, proposalId=request['proposalId'],
                            descriptor=descriptor, generation=1, deadlineExclusive=120,
                            commitment=opening['commitment'], transactionIds=ids, transactions=txs)
        self.assertEqual(heartbeat_packet(db, stage), expected)
        # Losing stdout must lead to recovery, never a second signature.
        with patch('smol_admission_carriers.subprocess.run') as signer:
            with self.assertRaisesRegex(ValueError, 'already reserved'):
                prepare(args, Mock())
            signer.assert_not_called()
        self.assertEqual(heartbeat_packet(db, stage), expected)

    def test_override_reserves_proposal_pair_and_rotated_roster_vote_for_heartbeat(self):
        for stage in ('proposal', 'vote'):
            for variant in (None, 'initialWindowClosed'):
                with self.subTest(stage=stage, variant=variant), tempfile.TemporaryDirectory() as directory:
                    self.prepare_followup(Path(directory)/'fees.db', stage, variant)

    def test_override_followups_reject_unreviewed_authority_parent_and_changed_packet_or_tip(self):
        for stage in ('proposal', 'vote'):
            for fault in ('unenrolled', 'parent', 'packet', 'tip', 'expired', 'inactive', 'reviewClock',
                          'packetClock', 'deadline', 'count', 'id', 'missingSig', 'pinned',
                          'roster' if stage == 'vote' else 'disclosure'):
                with self.subTest(stage=stage, fault=fault), tempfile.TemporaryDirectory() as directory:
                    self.prepare_followup(Path(directory)/'fees.db', stage, fault)

    def test_prepare_keeps_both_inputs_through_enrollment_and_recovery(self):
        for legacy in (False, True):
            with self.subTest(legacy=legacy), tempfile.TemporaryDirectory() as tmp:
                self.prepare_enrollment(Path(tmp)/'journal.db', legacy=legacy)

    def test_enrollment_reviews_both_manifests_and_funds_with_one_frozen_profile(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.prepare_enrollment(Path(tmp)/'journal.db', profile='ok')

    def test_enrollment_profile_and_carriage_are_checked_before_funding(self):
        for mode in ('bad-state', 'bad-root', 'tamper'):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp:
                db = Path(tmp)/'journal.db'
                with self.assertRaisesRegex(ValueError, 'MAD2 frozen profile' if mode == 'tamper' else 'MAD2 selected carriage'):
                    self.prepare_enrollment(db, profile=mode)
                self.assertFalse(db.exists())

    def test_enrollment_rejects_expiry_or_ineligibility_before_fee_signing(self):
        for changes in (
            dict(old_cli=True, legacy=True),
            dict(replace_cli=True),
            dict(parent_change=dict(serviceUntilExclusive=100)),
            dict(parent_change=dict(serviceUntilExclusive=101)),  # parent open, selected header closed
            dict(parent_change=dict(reviewDaa=101)),
            dict(parent_change=dict(enrollmentEligibilityError='boundary not committed')),
            dict(legacy=True, parent_change=dict(serviceUntilExclusive=102)),
            dict(tip_change=dict(reviewDaa=100)),
            dict(tip_change=dict(serviceUntilExclusive=True)),
            dict(tip_change=dict(enrollmentEligibilityError='already used')),
            dict(tip_change=dict(committeeConsentTransactionPresent=False)),
            dict(tip_change=dict(marketAndAuthorityPreflightPassed=False)),
            dict(tip_change=dict(authorityEnrolled=True)),
            dict(tip_change=dict(bindingReview={'inventory': INVENTORY, 'class': CLASS, 'container': CONTAINER,
                                                'registeredHex64MarketEligible': True, 'activeRegistrant': None})),
            dict(tip_change=dict(selectedParent='ff'*64)),
            dict(tip_change=dict(consensusScheduleId='cc'*32)),
        ):
            with self.subTest(changes=changes), tempfile.TemporaryDirectory() as tmp:
                db = Path(tmp)/'journal.db'
                with self.assertRaisesRegex(ValueError, 'MAD2|consensusScheduleId'):
                    self.prepare_enrollment(db, **changes)
                self.assertFalse(db.exists())

    def test_enrollment_requires_consent_at_same_virtual_clock_before_signing(self):
        for clock in ({}, dict(virtualDaa=101), dict(virtualDaa=103), dict(virtualDaa=102.0), dict(virtualDaa=True)):
            with self.subTest(clock=clock), tempfile.TemporaryDirectory() as tmp:
                db = Path(tmp)/'journal.db'
                with self.assertRaisesRegex(ValueError, 'committee fee input unavailable'):
                    self.prepare_enrollment(db, consent_clock=clock)
                self.assertFalse(db.exists())

    def test_enrollment_requires_lock_sink_and_virtual_daa_before_signing(self):
        for clock in ({}, dict(chainPoint='a1'*64), dict(daaScore=102),
                      dict(chainPoint='a4'*64, daaScore=102),
                      dict(chainPoint='a1'*64, daaScore=100), dict(chainPoint='a1'*64, daaScore=101),
                      dict(chainPoint='a1'*64, daaScore=102.0)):
            with self.subTest(clock=clock), tempfile.TemporaryDirectory() as tmp:
                db = Path(tmp)/'journal.db'
                with self.assertRaisesRegex(ValueError, 'lock observation'):
                    self.prepare_enrollment(db, lock_before=clock)
                self.assertFalse(db.exists())

    def test_prepare_rechecks_consent_and_registration_before_reserving(self):
        for change, reason in [('missing', 'funding changed'), ('amount', 'funding changed'),
                               ('primary', 'funding changed'), ('pending', 'already pending'),
                               ('lock', 'locked or reserved'), ('stake', 'stake bond'),
                               ('branch', 'carriage child changed'), ('clock', 'virtual DAA changed'),
                               ('lock-tip', 'lock observation'), ('lock-clock', 'lock observation')]:
            with self.subTest(change=change), tempfile.TemporaryDirectory() as tmp:
                db = Path(tmp)/'journal.db'
                with self.assertRaisesRegex(ValueError, reason):
                    self.prepare_enrollment(db, change)
                self.assertFalse(db.exists())
                # Existing reservations must remain exactly as they were.
                reserve(db, [('binding', 'd1'*64, list(ROOTS)[1], 51)])
                original = db.read_bytes()
                with self.assertRaisesRegex(ValueError, reason):
                    self.prepare_enrollment(db, change)
                self.assertEqual(db.read_bytes(), original)

    def test_pending_conflicts_with_authorized_root(self):
        txid, index = next(iter(ROOTS)).split(':')
        point = {'transactionId':txid, 'index':int(index)}
        rpc = Mock()
        rpc.call.side_effect = [{'entries':[]}, {'entries':[{'sending':[], 'receiving':[
            {'transaction':{'inputs':[{'previousOutpoint':point}]}}]}]}]
        with self.assertRaisesRegex(ValueError,'already pending'):
            spendable(rpc, [{'point':point}], **self.LOCK_CLOCK)


class OverrideAuditTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.parent, self.accept, self.tip, self.coinbase, self.txid = [f'{i:0128x}' for i in range(1, 6)]
        self.profile = dict(genesisHash=TESTNET12_GENESIS, consensusParamsId='a1'*32, consensusScheduleId='a2'*32)
        self.args = SimpleNamespace(db=root/'fees', cli=root/'cli', borsh_port=2, override_params_file=root/'profile',
                                    manifest=root/'manifest', carriage=root/'state', parent=self.accept,
                                    carrier_block=self.parent, accepting_block=self.accept)
        self.args.cli.write_bytes(b'cli')
        self.args.override_params_file.write_bytes(b'override')
        self.args.carriage.write_bytes(b'selected')
        self.args.manifest.write_bytes(b'manifest')
        self.review = dict(self.profile, selectedParent=self.accept, daa=32002, reviewDaa=32003,
                           committeeConsentTransactionPresent=False, enrollmentEligibilityError='already enrolled',
                           bindingReview={'class': CLASS, 'container': CONTAINER, 'inventory': INVENTORY})
        self.live = dict(kind='palwMad2Admission', selectedBlock=self.tip, selectedDaa=32003, model=dict(
            model=CLASS, registeredTirInventoryRoot=INVENTORY, containerBinding=dict(containerRoot=CONTAINER, boundDaa=32002)))
        source, value = next(iter(ROOTS.items()))
        prev, idx = source.split(':')
        reserve(self.args.db, [('binding', self.txid, source, 10)])
        self.txs = [dict(verboseData=dict(blockHash=self.parent, transactionId=self.coinbase, hash='da'*64),
                         subnetworkId='01'+'00'*19),
                    dict(verboseData=dict(blockHash=self.parent, transactionId=self.txid, hash='db'*64),
                         subnetworkId='4b'+'00'*19, payload=FundingTests().binding_payload(),
                         inputs=[dict(previousOutpoint=dict(transactionId=prev, index=int(idx)))],
                         outputs=[dict(value=value-10, scriptPublicKey=SCRIPT)])]
        self.proofs = {}
        self.blocks = {self.parent:dict(header=dict(hash=self.parent, daaScore=32001), transactions=self.txs)}
        for n, (block_id, parent) in enumerate(((self.accept, self.parent), (self.tip, self.accept))):
            def field(raw):
                return struct.pack('<Q', len(raw)) + raw
            raw = field(b'classes') + struct.pack('<Q', 1) + field(bytes.fromhex(CLASS)) + field(bytes.fromhex(INVENTORY))
            digest = hashlib.blake2b(raw, key=b'misaka-palw/state-v2/collection/v1').digest()
            pre = b'\x16\x00' + bytes(128) + digest + b'staged_public_courts/v1' + bytes([n+1])*64
            commitment = hashlib.blake2b(pre, key=b'misaka-palw/state-v2/state-root/v1').hexdigest()
            header = dict(hash=block_id, daaScore=32002+n, palwStateRoot=commitment)
            self.blocks[block_id] = dict(header=header, verboseData=dict(isChainBlock=True, selectedParentHash=parent,
                                                                      mergeSetBluesHashes=[parent], mergeSetRedsHashes=[]))
            self.proofs[block_id] = dict(available=True, blockHash=block_id, header=header, collection='classes',
                                         statePreimage=pre.hex(), rows=[dict(key=CLASS, value=INVENTORY)])
        self.args.header = self.args.state_root = commitment
        self.sink = self.tip
        self.rpc = Mock(call=self.call)
        self.change = lambda frozen: None
        for stub in (patch('smol_admission_carriers.MANIFEST_DIGESTS', (hashlib.sha256(b'manifest').hexdigest(),)),
                     patch('smol_admission_carriers.ENROLLMENT_CLI_SHA256', hashlib.sha256(b'cli').hexdigest()),
                     patch('smol_admission_carriers.subprocess.check_output', side_effect=self.native),
                     patch('smol_admission_carriers.subprocess.run', side_effect=AssertionError('unexpected funding')),
                     patch('smol_admission_carriers.read_admission', side_effect=AssertionError('used fixture')),
                     patch('smol_admission_carriers.binding_at_header', side_effect=AssertionError('used fixture'))):
            stub.start()
            self.addCleanup(stub.stop)

    def native(self, command):
        self.assertEqual(command[command.index('mining')+1], 'review-mad2-enrollment')
        self.assertEqual(command[command.index('--pinned-block')+1], self.tip)
        frozen = Path(command[command.index('--override-params-file')+1])
        self.assertNotEqual(frozen, self.args.override_params_file)
        self.assertEqual(frozen.read_bytes(), b'override')
        self.change(frozen)
        return json.dumps(self.review)

    def call(self, method, params=None):
        if method == 'getServerInfo':
            return dict(isSynced=True)
        if method == 'getBlockDagInfo':
            return dict(network='testnet-12', sink=self.sink)
        if method == 'getPalwNodeStatus':
            return self.profile
        if method == 'getBlock':
            return dict(block=self.blocks[params['hash']])
        if method == 'getPalwStateCarriage':
            return dict(available=True, offset=0, totalBytes=8, header=dict(hash=self.tip),
                        parentHeader=dict(hash=self.accept), stateRoot=self.args.state_root, bytes=b'selected'.hex())
        if method == 'getPalwStateProof':
            return self.proofs[params['blockHash']]
        if method == 'getVirtualChainFromBlock':
            return dict(removedChainBlockHashes=[], addedChainBlockHashes=[self.accept,self.tip],
                        acceptedTransactionIds=[dict(acceptingBlockHash=self.accept,
                                                     acceptedTransactionIds=[tx['verboseData']['transactionId'] for tx in self.txs])])
        if method == 'getVirtualChainFromBlockV2':
            return dict(removedChainBlockHashes=[], addedChainBlockHashes=[self.accept,self.tip],
                        chainBlockAcceptedTransactions=[dict(chainBlockHeader=dict(hash=self.accept), acceptedTransactions=self.txs)])
        if method == 'getPalwFenceSchedule':
            return dict(available=True, found=True, viewJson=json.dumps(self.live))
        self.fail(method)

    def test_override_uses_current_cli_and_selected_history_without_reserving(self):
        before = self.args.db.read_bytes()
        result = verify_binding(self.args, self.rpc)
        self.assertEqual(result['feeSompi'], 10)
        self.assertEqual(result['profileReview']['sha256'], hashlib.sha256(b'override').hexdigest())
        transition = result['profileReview']['transition']
        self.assertTrue(transition['uniqueLifecycleOrigin'])
        self.assertFalse(transition['historicalBindingRowsRead'])
        self.assertEqual(transition['boundDaa'], 32002)
        self.assertEqual(before, self.args.db.read_bytes())

    def test_override_rejects_unrelated_inner_root_before_cli(self):
        self.args.state_root = 'cc'*64
        with self.assertRaisesRegex(ValueError, 'state root differs'):
            verify_binding(self.args, self.rpc)

    def test_override_budget_cross_checks_vote_and_enrollment(self):
        vote = dict(yes=True, selectedTip=self.tip, selectedDaa=32003,
                    containerBinding=dict(boundDaa=32002))
        enrollment = dict(selectedTip=self.tip, selectedDaa=32003)
        with patch('smol_admission_carriers.verify_vote', return_value=vote), \
                patch('smol_admission_carriers.verify_enrollment', return_value=enrollment):
            for row, change, msg in (
                    (vote, dict(selectedDaa=32004), 'different selected DAA'),
                    (enrollment, dict(selectedDaa=32002), 'different selected DAA'),
                    (vote['containerBinding'], dict(boundDaa=32001), 'different binding acceptance')):
                with self.subTest(change=change), patch.dict(row, change), self.assertRaisesRegex(ValueError, msg):
                    verify_budget(self.args, self.rpc)

    def test_override_refuses_profile_and_tip_switches(self):
        for source in (False, True):
            self.args.override_params_file.write_bytes(b'override')
            self.change = lambda path: (self.args.override_params_file if source else path).write_bytes(b'replaced')
            with self.assertRaisesRegex(ValueError, 'profile changed'):
                verify_binding(self.args, self.rpc)
        self.args.override_params_file.write_bytes(b'override')
        self.change = lambda _: setattr(self, 'sink', self.accept)
        with self.assertRaisesRegex(ValueError, 'sink'):
            verify_binding(self.args, self.rpc)
        self.sink = self.tip
        self.change = lambda _: self.profile.update(consensusParamsId='e1'*32)
        with self.assertRaisesRegex(ValueError, 'running node'):
            verify_binding(self.args, self.rpc)

    def test_ambiguous_duplicate_or_uncommitted_transition_is_held(self):
        for data, change, why in (
                (self.blocks[self.parent]['header'], dict(daaScore=32002), 'ambiguous'),
                (self.blocks[self.tip]['header'], dict(daaScore=32002), 'clock'),
                (self.proofs[self.accept]['rows'][0], dict(value='50'*64), 'inventory'),
                (self.proofs[self.tip], dict(statePreimage='00'), 'commitment'),
                (self.live['model']['containerBinding'], dict(boundDaa=32001), 'original binding'),
                (self.live, dict(selectedBlock=self.parent), 'original binding')):
            with self.subTest(change=change), patch.dict(data, change), self.assertRaisesRegex(ValueError, why):
                verify_binding(self.args, self.rpc)
        self.txs.append(dict(verboseData=dict(blockHash=self.parent, transactionId='61'*64, hash='62'*64),
                             subnetworkId='4b'+'00'*19))
        with self.assertRaisesRegex(ValueError, 'ambiguous binding lifecycle'):
            verify_binding(self.args, self.rpc)

    def funded_committee(self):
        txid, n = CONSENT_FEE_INPUT.split(':')
        pay = dict(inputs=[dict(previousOutpoint=dict(transactionId=txid, index=int(n)), signatureScript='01')],
                   outputs=[dict(scriptPublicKey=SCRIPT, value=CONSENT_INPUT_SOMPI - 3)],
                   subnetworkId='4b'+'00'*19, payload=b'MAD2BD01'.hex())
        consent = dict(feeInput=CONSENT_FEE_INPUT, transactionId='aa'*64, inputSompi=CONSENT_INPUT_SOMPI, feeSompi=3)
        terms = dict(rosterMarker='abc', policy='def', version=1)
        packet = dict(terms, selectedParent=self.parent, templateParent=self.accept, transactionId='11'*64,
                      transaction={}, committeeConsent=consent, signedStage=dict(source_parent=self.parent,
                      pinned_block=self.accept, genesis=TESTNET12_GENESIS, transactions=[{}, pay]))
        decision = dict(terms, block='12'*64)
        report = dict(selectedDaa=32003, authorityEnrolled=True, authority=decision, model=dict(effectiveAdmissionAuthority=decision))
        for stub in (patch('smol_admission_carriers.lookup_packet', return_value=packet),
                     patch('smol_admission_carriers._selected_admission_view', return_value=(self.tip,report)),
                     patch('smol_admission_carriers.verify_inclusion', return_value=(32002,self.tip))):
            stub.start()
            self.addCleanup(stub.stop)
        return packet, pay, consent

    def test_override_requires_original_consent_input_amount_change_and_cap(self):
        packet, pay, consent = self.funded_committee()
        self.assertEqual(verify_enrollment(self.args,self.rpc)['separateCommitteeConsent'], consent)
        with patch.dict(packet, committeeConsent=None), self.assertRaisesRegex(ValueError, 'missing separate'):
            verify_enrollment(self.args,self.rpc)
        with patch.dict(pay['outputs'][0], scriptPublicKey='dead'), self.assertRaisesRegex(ValueError, 'change'):
            verify_enrollment(self.args,self.rpc)
        for amount, fee in [(CONSENT_INPUT_SOMPI+1, 3), (CONSENT_INPUT_SOMPI, CONSENT_FEE_CAP+1)]:
            with patch.dict(consent,inputSompi=amount,feeSompi=fee), patch.dict(pay['outputs'][0],value=amount-fee), \
                    self.assertRaisesRegex(ValueError, 'committee consent funding'):
                verify_enrollment(self.args,self.rpc)
        with patch.dict(consent,feeInput='ce'*64+':1'), patch.dict(pay['inputs'][0]['previousOutpoint'],transactionId='ce'*64), \
                self.assertRaisesRegex(ValueError, 'committee consent funding'):
            verify_enrollment(self.args,self.rpc)

    def test_override_budget_accounts_for_five_fees_and_separate_consent(self):
        packet, _, consent = self.funded_committee()
        ids = [self.txid,packet['transactionId'],'21'*64,'22'*64,'23'*64]
        vote = dict(yes=True, selectedTip=self.tip, selectedDaa=32003, containerBinding=dict(boundDaa=32002),
                    proposalBlock='p', decisionBlock='v', proposalTransactionIds=ids[2:4], voteTransactionId=ids[4])
        receipts = {}
        bodies = {}
        source, value = next(iter(ROOTS.items()))
        for txid, stage, digest in zip(ids, ['binding','enrollment','proposal','disclosure','vote'],
                                       ['b','12'*64,'p','p','v']):
            tx, index = source.split(':')
            fee = 10 if stage == 'binding' else 1
            value -= fee
            receipts[stage] = dict(txid=txid,outpoint=source,fee=fee)
            bodies.setdefault(digest,[]).append(dict(inputs=[dict(previousOutpoint=dict(transactionId=tx,index=int(index)))],
                outputs=[dict(value=value,scriptPublicKey=SCRIPT)],subnetworkId='4b'+'00'*19,verboseData=dict(transactionId=txid)))
            source = txid+':0'
        from smol_admission_carriers import block as original
        def read(rpc,digest,body=False):
            if digest in bodies:
                return dict(header=dict(hash=digest),transactions=bodies[digest])
            return original(rpc,digest,body)
        with patch('smol_admission_carriers.block',side_effect=read), \
                patch('smol_admission_carriers.verify_vote',return_value=vote), \
                patch('smol_admission_carriers.lookup',side_effect=lambda db,stage: receipts[stage]):
            result = verify_budget(self.args,self.rpc)
            self.assertEqual(result['totalFeeSompi'],14)
            self.assertEqual(result['separateCommitteeConsent']['feeSompi'],3)
            self.assertEqual(result['profileReview']['reviewDaa'],32003)
            with patch.dict(consent,transactionId=ids[-1]), self.assertRaisesRegex(ValueError, 'overlaps'):
                verify_budget(self.args,self.rpc)

    def test_budget_rechecks_the_same_profile_after_vote(self):
        def vote(*_):
            self.profile.update(consensusScheduleId='af'*32)
            return dict(yes=True)
        with patch('smol_admission_carriers.verify_vote', side_effect=vote), self.assertRaisesRegex(ValueError, 'running node'):
            verify_budget(self.args, self.rpc)


if __name__ == '__main__':
    unittest.main()

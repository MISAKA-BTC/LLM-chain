import json
import struct
from hashlib import sha256
from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_tb1_isolated_holders as h

tb = h.tb


def material(i):
    def key(n):
        raw = bytes([n])*h.KEY_WIDTH
        return raw.hex(), tb.hash_bytes('MISAKA/TB1/common-role/channel-key/v2', raw).hex()
    signing, endpoint = key(i*4+1)
    channels = []
    for offset, purpose in enumerate(('EXEC', 'PANEL', 'ROLE'), 2):
        public, commitment = key(i*4+offset)
        channels.append(dict(purpose=purpose, publicKeyHex=public, commitment=commitment))
    return dict(algorithm='ML-DSA-87', signingKeyHex=signing, endpointKey=endpoint, channels=channels)


class HolderTest(TestCase):
    def setUp(self):
        plan = bytes(64 + 4*h.KEY_WIDTH) + struct.pack('<11Q', 4,6,8,10,12,16,18,24,28,30,36)
        wire = b'MSKPDV02' + bytes(h.PLAN_START-8) + plan + bytes(h.KEY_WIDTH)
        self.wire = wire + b''.join(bytes([i+100])*h.KEY_WIDTH for i in range(16))
        self.before = dict(network='devnet-1', genesis='01'*64, recoveryDaa=40, bondCount=8,
                           predecessorPlan=tb.hash_bytes('MISAKA/private/TB1/isolated-bootstrap/v1', plan).hex(),
                           capacityPolicy=tb.ADOPTED_STAGE_POLICY_ID, manifestSha256=sha256(self.wire).hexdigest(),
                           shortCourtProfile=False, build=dict(privateIntegrationConfig=True),
                           consensusParamsId='02'*32, consensusScheduleId='03'*32, premineTxid='04'*64)
        self.previous = dict(self.before, predecessorParamsId='05'*32)
        trial = json.loads((h.isolated.gen.preview.E/'tb1-calendar-1220.json').read_bytes())['trials']['early']
        rules = h.isolated.descriptor(self.before, self.before['manifestSha256'], trial, 141)
        generation = dict(rules=rules, id=tb.generation_rule_id(rules),
                          inputSha256=sha256(h.isolated.canonical(rules)).hexdigest())
        self.after = dict(self.before, tb1Generation=generation, consensusParamsId='06'*32, consensusScheduleId='07'*32)
        self.materials = {i: material(i) for i in [7, 0, 3, 4]}
        seats, _ = h.roster(self.wire, self.before, self.materials)
        suite = '08'*64
        self.role = bytes.fromhex(suite+generation['id']) + struct.pack('<4QI', 509, 877, 1021, 100, 3300)
        panel = tb.hash_bytes('MISAKA/private/TB1/PANEL/stake-ticket/full-replay/v1', bytes([0,0,0,1])).hex()
        commitment = tb.hash_bytes('MISAKA/TB1/common-role/terms/v1', self.role).hex()
        rounds = {name: dict(vssAndFreezeBlue=row, releaseFromDaa=141+lo, deadlineExclusiveDaa=141+hi,
                             freezePolicy=policy)
                  for name, row, (lo, hi), policy in zip(('EXEC','PANEL','ROLE'), trial['initial'],
                                                          trial['windows'], ('09'*64,panel,commitment), strict=True)}
        self.proposal = dict(ruleset=dict(baseConsensusParamsId='05'*32, initialRecoveryActivationDaa=40,
                                          commonRolesActivationDaa=40, stagePolicyId=tb.ADOPTED_STAGE_POLICY_ID),
                             stableAnchor='01'*64, validFromDaa=141, deadlineExclusiveDaa=157, suite=suite,
                             seats=seats, rounds=rounds, serviceFromDaa=157, serviceUntilExclusive=509,
                             evidenceUntilExclusive=653, exposureSompi=100, maxCandidates=3300)

    def test_unsigned_316_split_seven(self):
        import testnet12_tb1_common_search as search
        data = json.loads((h.isolated.gen.preview.E/'tb1-calendar-1220.json').read_bytes())
        result = search.search(data, (316,), split=True)
        floor = result['verification']['requirements']
        self.assertEqual(floor['openingCapSompi'], 3162273)
        self.assertEqual(len(floor['bindings']), 4)
        self.assertFalse(floor['paymentAuthorized'])
        trial = result['candidate']
        rules = h.isolated.descriptor(self.before, self.before['manifestSha256'], trial, 141)
        self.assertEqual(rules['daa_after_start'], trial['successor_windows'])
        generation = dict(rules=rules, id=tb.generation_rule_id(rules),
                          inputSha256=sha256(h.isolated.canonical(rules)).hexdigest())
        after = dict(self.after, tb1Generation=generation)
        def exercise(spec):
            return h.unsigned_seven(self.wire, self.before, after, self.previous,
                                    {i: material(i) for i in range(8)}, self.proposal, spec, blue=120)
        proposal, role, requests = exercise(trial)
        self.assertEqual(proposal['rounds']['EXEC']['releaseFromDaa'], 141+135)
        self.assertEqual(self.proposal['serviceUntilExclusive'], 509)
        self.assertEqual(len(requests), 8)
        for row in requests.values():
            self.assertEqual(row['maximum_evidence_until_daa'], 141+316*7+144)
            self.assertEqual(row['maximum_retained_bytes'], floor['dutyFloor']['maximum_retained_bytes'])
        with self.assertRaises(ValueError):
            exercise(dict(trial, service=315))
        with self.assertRaises(ValueError):
            exercise(dict(trial, successor_windows=trial['windows']))

    def prepare(self):
        return h.prepare(self.wire, self.before, self.after, self.previous, self.materials, self.proposal, self.role)

    def test_successor_coverage_follows_draw_instead_of_initial_four(self):
        seats = sum([h.roster(self.wire, self.after, range(i, i+4))[0] for i in (0, 4)], [])
        operators = {r['index']: r['operator'] for r in seats}
        rows = [bytes.fromhex(operators[i]+self.after['premineTxid'])+struct.pack('<I', i) for i in range(8)]
        configured = {i: operators[i] for i in range(4)}
        ref = bytes([9])*64
        g = dict(roleRound=ref.hex(), successor=None)
        court = {b'TB1CRF01'+ref: bytes(128)+ref+bytes(128)+b'\x0f'+self.role+struct.pack('<I', 8)+b''.join(sorted(rows))}
        def check():
            return h.successor_coverage(self.wire, self.after, g, court, configured)
        self.assertIsNone(check()['unconfiguredSelected'])
        self.assertEqual(check()['unconfiguredCandidates'], [4,5,6,7])
        g['successor'] = dict(resultBlock='11'*64, assignment='22'*64)
        self.assertRaises(ValueError, check)
        prefix = bytes.fromhex('11'*64)+bytes(64)+ref+bytes.fromhex('22'*64)
        key = b'TB1CRA01'+ref
        court[key] = prefix+b''.join(rows[i] for i in (7,6,0,2))
        self.assertEqual(check()['unconfiguredSelected'], [6,7])
        configured.update(operators)
        self.assertFalse(check()['signingAuthorized'])
        self.assertEqual(check()['unconfiguredSelected'], [])
        with patch.dict(configured, {7: operators[3]}):
            self.assertRaises(ValueError, check)
        for bad in (court[key][:-1], prefix+rows[0]*4, prefix+bytes(528), bytes(64)+court[key][64:]):
            with patch.dict(court, {key: bad}):
                self.assertRaises(ValueError, check)

    def test_all_candidates_keep_initial_authority_and_use_distinct_endpoints(self):
        mats = {i: material(i) for i in range(8)}
        ports = {i: 35000+i for i in mats}
        def prepare():
            return h.candidate_requests(self.wire, self.before, self.after, self.previous, mats, self.proposal, self.role)
        req = prepare()
        original = self.prepare()
        self.assertEqual({i: req[i] for i in original}, original)
        self.assertEqual({r['initial_authority'] for r in req.values()}, {original[0]['initial_authority']})
        self.assertEqual(len({r['owner'] for r in req.values()}), 8)
        routes = h.local_settings(self.wire, self.after, mats, ports, total=8, live=2, payload=4096)
        for i in mats:
            self.assertEqual(routes[i]['successor-peers.json']['endpoints'],
                             {mats[j]['endpointKey']: f'127.0.0.1:{ports[j]}' for j in mats})
        with patch.dict(mats, {6: mats[1]}):
            self.assertRaises(ValueError, prepare)
        del mats[6]
        self.assertRaises(ValueError, prepare)

    def test_continuing_candidate_drafts_cover_the_next_generation_only_when_requested(self):
        mats = {i: material(i) for i in range(8)}
        def requests(n):
            return h.candidate_requests(self.wire, self.before, self.after, self.previous, mats, self.proposal, self.role,
                                        successors=n)
        for n in (6, 7, 31):
            rows = requests(n)
            self.assertEqual(len(rows), 8)
            for row in rows.values():
                self.assertEqual(row['maximum_bindings'], n)
                self.assertEqual(row['maximum_signed_bytes'], n*h.BINDING_LIMIT)
                self.assertEqual(row['maximum_retained_bytes'], 2*n*h.BINDING_LIMIT)
                self.assertEqual(row['maximum_service_until_daa'], 509+368*n)
                self.assertEqual(row['maximum_evidence_until_daa'], 653+368*n)
        for n in (0, False, 256):
            self.assertRaises(ValueError, requests, n)
        self.assertEqual(self.prepare()[0]['maximum_bindings'], 3)

    def test_isolated_continuation_needs_all_original_budgets_and_eight_roots(self):
        duties = h.candidate_requests(self.wire, self.before, self.after, self.previous,
                                      {i: material(i) for i in range(8)}, self.proposal, self.role, successors=6)
        def inspected(kind, tag, terms):
            return dict(kind=kind, authorityId=f'{tag:02x}'*64, terms=terms, signaturesVerified=kind!='common-fees')
        candidates = {}
        for i, d in duties.items():
            fee_id, payer = f'{i+12:02x}'*64, f'{i+45:02x}'*64
            duty = inspected('duty-keys', i+80, d)
            parent = dict(version=1, payer=payer, change_recipient=payer, maximum_actions=300, maximum_reserved_input_sompi=5000,
                          fee_plan=fee_id, service_income=None, confirmed_change=dict(maximum_depth=99),
                          authorized_sources=[dict(transactionId=f'{i+90:02x}'*64, index=j) for j in range(3)])
            for k in ('genesis','consensus_params','consensus_schedule','not_before_daa','expires_daa','drain_until_daa'):
                parent[k] = d[k]
            plan = dict(genesis=d['genesis'], entries=[dict(packet='isolated-role-split-v4.packet',
                        outpoint='ordinary-policy', assignment=duty['authorityId'])])
            candidates[i] = {r['kind']: r for r in [duty, inspected('common-fees', i+12, plan),
                                                      inspected('operation-policy', i+20, parent)]}
        def draft(fleet_input=32000):
            return h.continuation_requests(self.after, candidates, pending_actions=3, pending_input=4000,
                                           protected_input=1000, fleet_actions=24, fleet_input=fleet_input)
        self.assertEqual(len(draft()), 8)
        self.assertEqual(draft()[7]['expires_daa'], duties[7]['expires_daa'])
        self.assertRaises(ValueError, draft, 31999)
        for obj, change in [(duties[1], dict(maximum_bindings=3)), (self.after, dict(network='testnet-12')),
                            (candidates[4]['operation-policy'], dict(signaturesVerified=False)),
                            (candidates[7]['operation-policy']['terms'], dict(expires_daa=300)),
                            (candidates[5]['operation-policy']['terms'],
                             dict(authorized_sources=candidates[0]['operation-policy']['terms']['authorized_sources']))]:
            with patch.dict(obj, change):
                self.assertRaises(ValueError, draft)

    def test_standby_payer_binds_spent_original_and_consistent_unspent_change(self):
        from copy import deepcopy
        from smol_admission_carriers import point
        duty, src = self.fee_inputs()
        script = src['utxoEntry']['scriptPublicKey']
        assignment = duty['terms']['initial_assignment']
        target = dict(transactionId='aa'*64, index=0)
        value = 10**10-652062
        payload = b'TB1KEY02'+bytes(64)+bytes.fromhex(assignment)+bytes(33964-136)
        tx = dict(payload=payload.hex(), subnetworkId='4b'+'00'*19, inputs=[dict(previousOutpoint=src['outpoint'])],
                  outputs=[dict(value=value, scriptPublicKey=script)])
        payment = dict(transactionId=target['transactionId'], fundingOutpoint=src['outpoint'], assignment=assignment,
                       feeSompi=652062, transactions=[tx])
        row = dict(outpoint=point(target), present=True, amount=value, isCoinbase=False,
                   scriptVersion=0, scriptHex=script[4:], blockDaaScore=143)
        reading = dict(available=True, sink='11'*64, virtualDaa=456,
                       outpoints=[dict(outpoint=point(src['outpoint']), present=False), row])
        receipt = dict(payment=payment, selected=reading['sink'], virtualDaa=456,
                       reads=[deepcopy(reading) for _ in range(4)])
        def draft():
            return h.binding_change_source(src, duty['terms'], receipt, 10**6)
        self.assertEqual(draft(), (target, value))
        dest = [dict(transactionId='bb'*64, index=i) for i in range(16)]
        per, extra = divmod(value-10**6, 16)
        outputs = [dict(value=per+(extra if i == 0 else 0), scriptPublicKey=script) for i in range(16)]
        split = dict(transaction=dict(verboseData=dict(transactionId='bb'*64), inputs=[dict(previousOutpoint=target)],
                                         outputs=outputs, payload='', subnetworkId='00'*20),
                     bindingChange=receipt, selected='33'*64, virtualDaa=460)
        descendants = [dict(row, outpoint=point(d), amount=o['value'], blockDaaScore=459) for d, o in zip(dest, outputs)]
        split['reads'] = [dict(available=True, sink='33'*64, virtualDaa=460,
                               outpoints=[dict(outpoint=point(target), present=False), *descendants]) for _ in range(4)]
        policy = h.payer_request(self.wire, self.after, 0, duty, src, fee_cap=10**6,
                                 actions=535, bytes_per_action=2**20, split=split)[1]
        self.assertEqual(policy['authorized_sources'], dest)
        self.assertEqual(policy['maximum_reserved_input_sompi'], 535*(per+extra))
        utxos = [dict(outpoint=d, utxoEntry=dict(src['utxoEntry'], amount=o['value'], blockDaaScore=459))
                 for d, o in zip(dest, outputs)]
        report = h.inspect_reserved_float(self.after, policy, [], [], utxos, 460, split=split)
        self.assertEqual(report['bond'], 0)
        with self.assertRaises(ValueError):
            h.inspect_reserved_float(self.after, policy, [], [], [src, *utxos], 460, split=split)
        last = receipt['reads'][-1]
        for obj, change in [(last, dict(sink='22'*64)), (last['outpoints'][0], dict(present=True)),
                            (last['outpoints'][1], dict(present=False)), (last['outpoints'][1], dict(amount=value+1)),
                            (tx['outputs'][0], dict(scriptPublicKey='0000')), (payment, dict(feeSompi=0)),
                            (tx, dict(payload=bytes(33964).hex())), (payment, dict(assignment='11'*64))]:
            with patch.dict(obj, change):
                self.assertRaises(ValueError, draft)

    def test_binds_four_distinct_keys_and_one_identical_native_assignment(self):
        rows = self.prepare()
        self.assertEqual(list(rows), [s['index'] for s in self.proposal['seats']])
        self.assertEqual(len({t['initial_assignment'] for t in rows.values()}), 1)
        self.assertEqual(len({t['initial_authority'] for t in rows.values()}), 1)
        self.assertEqual(len({t['worker'] for t in rows.values()}), 4)
        for t in rows.values():
            self.assertEqual((t['version'], t['maximum_bindings'], t['maximum_successor_generations']), (4, 3, 3))
            self.assertEqual((t['expires_daa'], t['drain_until_daa']), (1613, 1757))
            self.assertEqual(t['maximum_signed_bytes'], 3*34436)
        self.materials[4] = material(1)
        revised = self.prepare()
        self.assertEqual(rows[7]['initial_assignment'], revised[7]['initial_assignment'])
        self.assertNotEqual(rows[7]['initial_authority'], revised[7]['initial_authority'])

    def test_refuses_changes_to_owners_or_predecessor(self):
        old = self.wire
        self.wire = old[:-1]+b'X'
        with self.assertRaises(ValueError):
            self.prepare()
        self.wire = old
        self.previous['consensusScheduleId'] = '41'*32
        with self.assertRaises(ValueError):
            self.prepare()

    def test_rejects_reordered_roster_duplicate_channels_and_expiry_change(self):
        self.proposal['seats'].reverse()
        with self.assertRaises(ValueError):
            self.prepare()
        self.proposal['seats'].reverse()
        self.materials[3] = self.materials[0]
        with self.assertRaises(ValueError):
            self.prepare()
        self.materials[3] = material(3)
        self.proposal['serviceUntilExclusive'] += 1
        with self.assertRaises(ValueError):
            self.prepare()

    def test_earlier_or_public_contract_rejected(self):
        self.proposal['validFromDaa'] = 140
        with self.assertRaises(ValueError):
            self.prepare()
        self.proposal['validFromDaa'] = 141
        self.before['genesis'] = tb.GENESIS
        with self.assertRaises(ValueError):
            self.prepare()

    def test_four_loopback_routes_and_managed_roots_without_fee_permissions(self):
        ports = {i: 35000+i for i in self.materials}
        def settings():
            return h.local_settings(self.wire, self.before, self.materials, ports, total=8, live=2, payload=4096)
        for i, row in settings().items():
            self.assertEqual(set(row), {'successor-peers.json', 'managed-court-archives-v1.json'})
            routes = row['successor-peers.json']
            self.assertEqual(routes['listen'], '127.0.0.1:'+str(ports[i]))
            self.assertEqual(routes['endpoints'][self.materials[i]['endpointKey']], routes['listen'])
            self.assertEqual(len(routes['endpoints']), 4)
        ports[0] = ports[4]
        with self.assertRaises(ValueError):
            settings()

    def fee_inputs(self):
        owner = self.wire[h.BOND_START:h.BOND_START+h.KEY_WIDTH]
        payload = h.blake2b(owner, key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
        duty = dict(terms=self.prepare()[0], kind='duty-keys', signaturesVerified=True, authorityId='ab'*64)
        coin = dict(amount=10**10, blockDaaScore=0, isCoinbase=False, scriptPublicKey='000076c440'+payload+'88a6')
        return duty, dict(outpoint=dict(transactionId=self.after['premineTxid'], index=41), utxoEntry=coin)

    def payer(self, duty, coin, actions=535):
        return h.payer_request(self.wire, self.after, 0, duty, coin, fee_cap=10**6,
                               actions=actions, bytes_per_action=2**20)

    def test_payer_is_bound_to_native_fee_scope_and_only_confirmed_change(self):
        duty, coin = self.fee_inputs()
        fees, policy = self.payer(duty, coin)
        self.assertEqual(policy['authorized_sources'], [coin['outpoint']])
        self.assertEqual(policy['payer'], policy['change_recipient'])
        self.assertIsNone(policy['service_income'])
        self.assertEqual(policy['confirmed_change']['maximum_outputs'], 534)
        self.assertEqual(policy['maximum_total_fees_sompi'], 535*10**6)
        self.assertEqual(policy['drain_until_daa'], duty['terms']['drain_until_daa'])
        self.assertEqual(fees['entries'], [dict(packet='resident-role-publication-v1.packet',
                                                assignment=duty['authorityId'], outpoint='ordinary-policy')])
        duty['authorityId'] = 'cd'*64
        self.assertNotEqual(policy['fee_plan'], self.payer(duty, coin)[1]['fee_plan'])

    def test_signed_split_scope_uses_only_confirmed_self_outputs(self):
        from copy import deepcopy
        from smol_admission_carriers import point
        duty, source = self.fee_inputs()
        old = self.payer(duty, source)[1]
        script = source['utxoEntry']['scriptPublicKey']
        txid = '85'*64
        tx = dict(verboseData=dict(transactionId=txid), subnetworkId='00'*20, payload='',
                  inputs=[dict(previousOutpoint=source['outpoint'])],
                  outputs=[dict(value=3333000000, scriptPublicKey=script) for _ in range(3)])
        coins = [dict(outpoint=point(source['outpoint']), present=False)]
        coins.extend(dict(outpoint=txid+':'+str(i), present=True, isCoinbase=False, amount=o['value'],
                          blockDaaScore=10, scriptVersion=0, scriptHex=script[4:]) for i, o in enumerate(tx['outputs']))
        read = dict(available=True, sink='83'*64, virtualDaa=11, outpoints=coins)
        split = dict(selected=read['sink'], virtualDaa=11, transaction=tx, reads=[deepcopy(read) for _ in range(4)])
        def draft():
            return h.payer_request(self.wire, self.after, 0, duty, source, fee_cap=10**6,
                                   actions=535, bytes_per_action=2**20, split=split)
        fees, policy = draft()
        self.assertEqual(fees['entries'][0]['packet'], 'isolated-role-split-v4.packet')
        self.assertNotEqual(old['fee_plan'], policy['fee_plan'])
        self.assertEqual(policy['authorized_sources'], [dict(transactionId=txid, index=i) for i in range(3)])
        self.assertEqual(policy['maximum_total_fees_sompi'], old['maximum_total_fees_sompi'])
        peer = split['reads'][-1]
        for obj, delta in [(peer, dict(sink='01'*64)), (peer['outpoints'][0], dict(present=True)),
                           (peer['outpoints'][1], dict(present=False)), (peer['outpoints'][2], dict(blockDaaScore=12)),
                           (tx['outputs'][0], dict(value=3332999999)), (tx['outputs'][1], dict(scriptPublicKey='00')),
                           (tx['inputs'][0], dict(previousOutpoint=dict(source['outpoint'], index=40))),
                           (split, dict(reads=split['reads'][:3]))]:
            with patch.dict(obj, delta), self.assertRaises(ValueError):
                draft()

    def test_resists_bond_treasury_and_other_payer_substitution(self):
        duty, coin = self.fee_inputs()
        for index in [0, 7, 40, 42, 41.0]:
            coin['outpoint']['index'] = index
            with self.assertRaises(ValueError):
                self.payer(duty, coin)
        for field, value in [('amount', 1), ('blockDaaScore', 1), ('isCoinbase', True), ('scriptPublicKey', '00')]:
            duty, coin = self.fee_inputs()
            coin['utxoEntry'][field] = value
            with self.assertRaises(ValueError):
                self.payer(duty, coin)

    def test_rejects_overbudget_and_unverified_or_other_duty(self):
        duty, coin = self.fee_inputs()
        for actions in [True, 1, 10**4, 2**32]:
            with self.assertRaises(ValueError):
                self.payer(duty, coin, actions)
        with self.assertRaises(ValueError):
            self.payer(dict(duty, signaturesVerified=False), coin)
        for field, value in [('version', 3), ('consensus_schedule', '11'*32), ('owner', '12'*64)]:
            with self.assertRaises(ValueError):
                self.payer(dict(duty, terms=dict(duty['terms'], **{field:value})), coin)


    def candidate(self, *, mutate=None, first=None, second=None, overrides=None, signed=3, **plan):
        requests = h.prepare(self.wire, self.before, self.after, self.previous, self.materials,
                             self.proposal, self.role, successors=signed)
        expected = requests[0]['initial_authority']
        duties = {i: dict(kind='duty-keys', terms=t, signaturesVerified=True, authorityId=f'{i+1:02x}'*64)
                  for i, t in requests.items()}
        if mutate:
            mutate(duties)
        pin = dict(allocation='17 outputs', selected='tip', recovery='absent', preparation='absent', virtualDaa=141, daa=140, blue=282,
                   matchingPeers=4, signingAuthorized=False, submitted=False)
        anchor = dict(point='tip', anchor=self.proposal['stableAnchor'], parentFinalityPoint='root', stable=True)
        native = dict(point='tip', assignment=expected, daa=140, candidateClock=[141, 283], lifecycleSlotClear=True,
                      committedRoot='root')
        with patch.object(h, 'observe_unspent', side_effect=[dict(pin, **(first or {})), dict(pin, **(second or {}))]), \
                patch.object(h, 'intact_premine', return_value=pin['allocation']), \
                patch.object(h, 'check_fee_sources', return_value=9), \
                patch('paid_devnet_resume.read_view', return_value=anchor), \
                patch.object(tb, 'review_selected_assignment', side_effect=[native]*3+[dict(native, **(overrides or {}))]):
            peers = [Mock() for _ in range(4)]
            for peer in peers:
                peer.call.return_value = dict(entries=[])
            return h.review_initial(peers, self.wire, self.before, self.after, self.previous,
                                    self.materials, self.proposal, self.role, duties, ['misakadev:1'], 'misakadev:1', **plan)

    def test_actual_candidate_may_cross_fence_but_does_not_grant_authority(self):
        row = self.candidate()
        self.assertEqual(row['native']['candidateClock'], [141, 283])
        self.assertFalse(row['nativeAdmissionConfirmed'] or row['signingAuthorized'] or row['submitted'])

    def test_initial_preview_requires_exact_planned_horizon_on_all_four_seats(self):
        for n in (6, 7, 31):
            preview = self.candidate(signed=n, successors=n)
            self.assertFalse(preview['signingAuthorized'] or preview['nativeAdmissionConfirmed'])
            with self.assertRaisesRegex(ValueError, 'different Holder mandate'):
                self.candidate(signed=n)
            with self.assertRaisesRegex(ValueError, 'different Holder mandate'):
                self.candidate(successors=n)
        old = self.prepare()[0]
        with self.assertRaisesRegex(ValueError, 'different Holder mandate'):
            self.candidate(signed=6, successors=6, mutate=lambda views: views[0].update(terms=old))

    def test_no_clock_substitution_or_recovery_after_previous_use(self):
        for cut in [dict(virtualDaa=140), dict(virtualDaa=157), dict(recovery='authorized'), dict(preparation='prepared')]:
            with self.assertRaises(ValueError):
                self.candidate(first=cut)

    def test_drop_changed_ledger_unverified_or_disagreeing_candidate(self):
        with self.assertRaises(ValueError):
            self.candidate(mutate=lambda views: views[0].update(signaturesVerified=False))
        with self.assertRaises(ValueError):
            self.candidate(mutate=lambda views: views[0]['terms'].update(maximum_signed_bytes=1))
        for final in [dict(selected='other'), dict(observerSessionsSha256='other')]:
            with self.assertRaises(ValueError):
                self.candidate(second=final)
        for fields in [dict(committedRoot='other'), dict(lifecycleSlotClear=False), dict(candidateClock=[142, 283])]:
            with self.assertRaises(ValueError):
                self.candidate(overrides=fields)


class PremineTest(TestCase):
    def setUp(self):
        owner = lambda i: bytes([i])*h.KEY_WIDTH
        self.wire = (b'MSKPDV02' + bytes(h.PLAN_START-8+h.PLAN_LEN) + owner(42)
                     + b''.join(owner(i+1) + owner(i+11) for i in range(8)))
        plan = self.wire[h.PLAN_START:h.PLAN_START+h.PLAN_LEN]
        digest = sha256(self.wire)
        txid = h.blake2b(digest.digest(), key=b'misaka/paid-devnet-1/premine').hexdigest()
        self.profile = dict(network='devnet-1', genesis='01'*64, consensusParamsId='02'*32,
                            consensusScheduleId='03'*32, build=dict(privateIntegrationConfig=True),
                            shortCourtProfile=False, manifestSha256=digest.hexdigest(), premineTxid=txid, bondCount=8,
                            predecessorPlan=tb.hash_bytes('MISAKA/private/TB1/isolated-bootstrap/v1', plan).hex())
        self.addresses = [f'misakadev:{i}' for i in range(9)]
        self.rows = []
        for i in [*range(8), *range(40, 49)]:
            key = owner(i-40 if i > 40 else 42)
            script = '000076c440' + h.blake2b(key, key=b'kaspa-pq-v2/address/mldsa87').hexdigest() + '88a6'
            amount = 93_906_321_001_040 if i < 40 else 999_248_669_431_991_680 if i == 40 else 10**10
            self.rows.append(dict(outpoint=dict(index=i, transactionId=txid),
                                  utxoEntry=dict(scriptPublicKey=script, amount=amount, blockDaaScore=0, isCoinbase=False)))

    def test_reorder_safe_but_duplicates_or_value_moves_fail(self):
        def check(rows):
            return h.intact_premine(self.wire, self.profile, rows)
        self.assertEqual(check(self.rows), check(self.rows[::-1]))
        self.assertEqual(check(self.rows)['totalSompi'], 10**18)
        with self.assertRaises(ValueError):
            check(self.rows[:-1]+[self.rows[0]])
        self.rows[0]['utxoEntry']['amount'] -= 1
        self.rows[8]['utxoEntry']['amount'] += 1
        with self.assertRaises(ValueError):
            check(self.rows)

    def observe(self, *, aliases=False, drift=False, other_parent=False):
        profile = self.profile
        entries = self.rows

        class Peer:
            def __init__(self, index):
                self.i = index
                self.n = 0

            def call(self, method, args):
                if method == 'getPalwNodeStatus':
                    self.n += 1
                    return dict(genesisHash=profile['genesis'], consensusParamsId=profile['consensusParamsId'],
                                consensusScheduleId=profile['consensusScheduleId'], importSessionAvailable=True,
                                pruningImportStable=True, importSessionEpoch=self.i + int(drift and self.n == 3))
                if method == 'getInfo':
                    return dict(p2pId='same' if aliases else str(self.i), isSynced=True)
                if method == 'getBlockDagInfo':
                    return dict(sink='tip', virtualDaaScore=41,
                                virtualParentHashes=['tip', 'other'] if self.i == 3 and other_parent else ['tip'])
                if method == 'getPalwFenceSchedule':
                    v = dict(network='devnet-1', timingInput='verified_plan', selectedTip='tip', nowDaa=40,
                             selectedTipBlueScore=82, tb1BootstrapPlanId=profile['predecessorPlan'],
                             bootstrapPreparation=dict(state='absent'), initialRecovery=dict(state='absent'))
                    return dict(available=True, found=True, viewJson=json.dumps(v))
                if method == 'getUtxosByAddresses':
                    return dict(entries=entries)
                raise AssertionError(method)

        return h.observe_unspent([Peer(i) for i in range(4)], self.wire, profile, self.addresses)

    def test_requires_stable_distinct_observers_and_virtual_parents(self):
        result = self.observe()
        self.assertEqual(result['matchingPeers'], 4)
        self.assertFalse(result['signingAuthorized'] or result['submitted'])
        for option in ['aliases', 'drift', 'other_parent']:
            with self.assertRaises(ValueError):
                self.observe(**{option: True})

    def test_check_every_spendable_output_and_reject_conflicts(self):
        from smol_admission_carriers import point
        rows = self.rows[8:]
        for i, row in enumerate(rows):
            row['address'] = self.addresses[i]
        listed = {point(r['outpoint']): r['utxoEntry'] for r in rows}
        locks = dict(available=True, chainPoint='tip', lockedBondOutpoints=[])
        coins = dict(available=True, sink='tip', virtualDaa=144, outpoints=[
            dict(outpoint=k, present=True, isCoinbase=False, blockDaaScore=0, amount=c['amount'],
                 scriptVersion=0, scriptHex=c['scriptPublicKey'][4:]) for k, c in listed.items()])
        stake = dict(available=False)

        def check(pending=()):
            rpc = Mock()
            responses = {'getPalwProducerFacts': locks, 'getPalwAcceptanceReads': coins, 'getStakeBond': stake}
            rpc.call.side_effect = lambda method, args: responses[method]
            with patch('testnet12_registrant_observation.index', return_value=(listed, pending)):
                return h.check_fee_sources(rpc, dict(selected='tip', virtualDaa=144), self.rows)
        self.assertEqual(check(), 9)
        last = point(rows[-1]['outpoint'])
        with self.assertRaises(ValueError):
            check([last])
        for record, changes in [(locks, dict(lockedBondOutpoints=[last])), (stake, dict(available=True)),
                                (coins, dict(virtualDaa=145)), (coins['outpoints'][-1], dict(present=False))]:
            with patch.dict(record, changes), self.assertRaises(ValueError):
                check()

    def test_private_admission_reserves_no_duty_or_bond_inputs(self):
        seats = [self.rows[i]['outpoint'] for i in [3, 2, 1, 0]]
        held = [r['outpoint'] for r in self.rows[9:13]]

        def make():
            return h.initial_payments(self.wire, self.profile, self.rows, seats, held, recovery_cap=120, binding_cap=140)
        plan = make()
        self.assertEqual([p['point']['index'] for p in plan.values()], [40, 48, 47, 46, 45])
        seats.reverse()
        self.assertEqual(make(), plan)
        for point, bad in [(held[0], 45), (held[1], 41), (seats[-1], 0), (seats[0], True)]:
            with patch.dict(point, index=bad), self.assertRaises(ValueError):
                make()

    def test_account_for_five_selected_changes_and_reject_stale_or_duplicate_payments(self):
        from copy import deepcopy
        seats = [r['outpoint'] for r in self.rows[:4]]
        held = [r['outpoint'] for r in self.rows[9:13]]
        caps = dict(recovery_cap=120, binding_cap=140)
        current = deepcopy(self.rows)
        receipts = {}

        def check():
            return h.reconcile_initial(self.wire, self.profile, self.rows, current, receipts, seats, held, **caps)
        self.assertEqual(check()['payments'], 0)
        plan = h.initial_payments(self.wire, self.profile, self.rows, seats, held, **caps)
        for n, (action, item) in enumerate(plan.items(), 1):
            txid = f'{n:02x}'*64
            value = item['output']['value']-120
            tx = dict(subnetworkId='4b'+'00'*19, inputs=[dict(previousOutpoint=item['point'])],
                      outputs=[dict(item['output'], value=value)], payload=(b'TB1KEY02' if n > 1 else b'TB1RCV03').hex())
            receipts[action] = dict(transactionId=txid, transaction=tx, acceptingDaa=141+n)
            row, = (r for r in current if r['outpoint'] == item['point'])
            with self.assertRaises(ValueError):
                check()
            row['outpoint'] = dict(transactionId=txid, index=0)
            row['utxoEntry'].update(blockDaaScore=141+n, amount=value)
            self.assertEqual(check()['totalSompi'], 10**18-120*n)
        for obj, patching in [(tx, dict(outputs=tx['outputs']*2)), (tx, dict(payload='00')),
                              (tx['outputs'][0], dict(scriptPublicKey='00')), (tx['outputs'][0], dict(value=value-21)),
                              (receipts[action], dict(transactionId='01'*64)), (receipts[action], dict(acceptingDaa=147)),
                              (current[0]['utxoEntry'], dict(amount=0)), (tx['inputs'][0], dict(previousOutpoint=held[0]))]:
            with patch.dict(obj, patching), self.assertRaises(ValueError):
                check()

    def test_account_for_isolated_splits_before_recovery_and_bindings(self):
        from copy import deepcopy
        seats = [r['outpoint'] for r in self.rows[:4]]
        held = [r['outpoint'] for r in self.rows[9:13]]
        caps = dict(recovery_cap=120, binding_cap=140)
        current = deepcopy(self.rows)
        receipts = {}

        def check(mode=True):
            return h.reconcile_initial(self.wire, self.profile, self.rows, current, receipts, seats, held,
                                       **caps, split_mode=mode)

        for i, source in enumerate(self.rows[9:13]):
            txid = f'{30+i:02x}'*64
            tx = dict(subnetworkId='00'*20, payload='', inputs=[dict(previousOutpoint=source['outpoint'])], outputs=[])
            receipts[f'split-{i}'] = dict(transactionId=txid, transaction=tx, acceptingDaa=10+i)
            current.remove(source)
            for k in range(16):
                coin = dict(source['utxoEntry'], amount=624937500, blockDaaScore=10+i)
                tx['outputs'].append(dict(value=coin['amount'], scriptPublicKey=coin['scriptPublicKey']))
                current.append(dict(outpoint=dict(transactionId=txid, index=k), utxoEntry=coin))
            self.assertEqual(check()['totalSompi'], 10**18-(1+i)*10**6)
            with self.assertRaises(ValueError):
                check(False)
            if i < 3:
                with patch.dict(receipts, recovery={}), self.assertRaises(ValueError):
                    check()
        self.check_split_preview(seats, current, receipts, caps)
        plan = h.initial_payments(self.wire, self.profile, self.rows, seats, held, **caps)
        for i, (name, item) in enumerate(plan.items()):
            new_id = f'{50+i:02x}'*64
            value = item['output']['value']-120
            paid = dict(subnetworkId='4b'+'00'*19, inputs=[dict(previousOutpoint=item['point'])],
                        outputs=[dict(item['output'], value=value)], payload=(b'TB1KEY02' if i else b'TB1RCV03').hex())
            receipts[name] = dict(transactionId=new_id, transaction=paid, acceptingDaa=141+i)
            row, = (r for r in current if r['outpoint'] == item['point'])
            row.update(outpoint=dict(transactionId=new_id, index=0), utxoEntry=dict(row['utxoEntry'], amount=value, blockDaaScore=141+i))
        self.assertEqual(check()['totalSompi'], 10**18-4000600)
        self.assertEqual(check()['payments'], 9)
        for obj, changes in [(tx['outputs'][0], dict(value=624937499)), (tx['inputs'][0], dict(previousOutpoint=held[0])),
                             (tx['outputs'][1], dict(scriptPublicKey=tx['outputs'][1]['scriptPublicKey']+'00')),
                             (receipts['split-3'], dict(transactionId=new_id)), (receipts['split-3'], dict(acceptingDaa=145)),
                             (current[-1], dict(outpoint=current[-2]['outpoint']))]:
            with patch.dict(obj, changes), self.assertRaises(ValueError):
                check()

    def check_split_preview(self, seats, current, receipts, caps):
        from copy import deepcopy
        from smol_admission_carriers import point
        rows, receipts = deepcopy((current, receipts))
        children = {}
        treasury = self.rows[8]['utxoEntry']
        for i, (name, r) in enumerate(receipts.items()):
            parent, block, reward = [f'{v+i:02x}'*64 for v in (70, 80, 90)]
            r['inclusionBlock'] = parent
            cb = dict(subnetworkId='01'+'00'*19, inputs=[],
                      outputs=[dict(value=900000, scriptPublicKey=treasury['scriptPublicKey'])])
            children[name] = dict(header=dict(hash=block, daaScore=r['acceptingDaa']), transactions=[cb],
                                  verboseData=dict(hash=block, isChainBlock=True, selectedParentHash=parent, transactionIds=[reward]))
            rows.append(dict(outpoint=dict(transactionId=reward, index=0),
                             utxoEntry=dict(treasury, isCoinbase=True, blockDaaScore=r['acceptingDaa'], amount=900000)))
        history = (self.rows, receipts, children, seats, caps)
        report = h._preview_balance(self.wire, self.profile, rows, history)
        self.assertEqual(report['indexedSompi'], 10**18-400000)
        with self.assertRaises(ValueError):
            h._preview_balance(self.wire, self.profile, rows[:-1], history)
        scripts = {r['utxoEntry']['scriptPublicKey']:a for r, a in zip(self.rows[8:], self.addresses, strict=True)}
        listed = {}
        for row in rows:
            row['address'] = scripts[row['utxoEntry']['scriptPublicKey']]
            listed[point(row['outpoint'])] = row['utxoEntry']
        batches = []

        def call(method, args):
            if method == 'getPalwProducerFacts':
                return dict(available=True, chainPoint='tip', lockedBondOutpoints=[])
            if method == 'getStakeBond':
                return dict(available=False)
            self.assertEqual(method, 'getPalwAcceptanceReads')
            batches.append(len(args['outpoints']))
            return dict(available=True, sink='tip' if len(batches) < 4 else 'other', virtualDaa=144, outpoints=[
                dict(outpoint=k, present=True, isCoinbase=False, blockDaaScore=listed[k]['blockDaaScore'],
                     amount=listed[k]['amount'], scriptVersion=0, scriptHex=listed[k]['scriptPublicKey'][4:])
                for k in args['outpoints']])

        def inspect():
            return h.check_fee_sources(peer, dict(selected='tip', virtualDaa=144), rows, split_history=history)

        peer = Mock()
        peer.call.side_effect = call
        with patch('testnet12_registrant_observation.index', return_value=(listed, ())):
            self.assertEqual(inspect(), 69)
            self.assertEqual(batches, [64, 5])
            with self.assertRaisesRegex(ValueError, 'selection changed'):
                inspect()

    def test_separate_selected_worker_reward_from_recovery_change(self):
        seats = [r['outpoint'] for r in self.rows[:4]]
        held = [r['outpoint'] for r in self.rows[9:13]]
        source = self.rows[8]
        coin = source['utxoEntry']
        value = coin['amount']-554025
        output = dict(value=value, scriptPublicKey=coin['scriptPublicKey'])
        tx = dict(subnetworkId='4b'+'00'*19, inputs=[dict(previousOutpoint=source['outpoint'])],
                  outputs=[output], payload=b'TB1RCV03'.hex())
        receipt = dict(transactionId='01'*64, transaction=tx, inclusionBlock='02'*64, acceptingDaa=142)
        data = dict(isChainBlock=True, hash='03'*64, selectedParentHash='02'*64, transactionIds=['04'*64])
        cb = dict(subnetworkId='01'+'00'*19, inputs=[], outputs=[dict(output, value=498623)])
        child = dict(header=dict(hash='03'*64, daaScore=142), verboseData=data, transactions=[cb])
        change = dict(outpoint=dict(transactionId='01'*64, index=0), utxoEntry=dict(coin, amount=value, blockDaaScore=142))
        reward = dict(outpoint=dict(transactionId='04'*64, index=0),
                      utxoEntry=dict(coin, amount=498623, blockDaaScore=142, isCoinbase=True))
        current = self.rows[:8]+self.rows[9:]+[change, reward]

        def check():
            return h.reconcile_initial_rewards(self.wire, self.profile, self.rows, current, dict(recovery=receipt),
                                               dict(recovery=child), seats, held, recovery_cap=554025, binding_cap=652062)
        self.assertEqual(check()['indexedSompi'], 10**18-55402)
        with patch.dict(reward['utxoEntry'], blockDaaScore=143):
            with self.assertRaises(ValueError):
                check()
            with patch.dict(receipt, rewardAcceptingDaa=143):
                self.assertEqual(check()['indexedSompi'], 10**18-55402)
        with patch.dict(receipt, rewardAcceptingDaa=141), patch.dict(reward['utxoEntry'], blockDaaScore=141):
            with self.assertRaises(ValueError):
                check()
        for obj, changes in [(data, dict(isChainBlock=False)), (data, dict(selectedParentHash='05'*64)),
                             (data, dict(transactionIds=['06'*64])), (cb, dict(outputs=cb['outputs']*2)),
                             (reward['utxoEntry'], dict(amount=498622)), (child['header'], dict(daaScore=141))]:
            with patch.dict(obj, changes), self.assertRaises(ValueError):
                check()

class ReservedFloatTest(TestCase):
    def setUp(self):
        self.installed = dict(network='devnet-1', genesis='01'*64, build=dict(privateIntegrationConfig=True),
                              premineTxid='02'*64, consensusParamsId='03'*32, consensusScheduleId='04'*32, shortCourtProfile=False)
        self.root = dict(transactionId='02'*64, index=41)
        self.policy = dict(genesis='01'*64, consensus_params='03'*32, consensus_schedule='04'*32,
                           version=1, payer='05'*64, change_recipient='05'*64, service_income=None,
                           authorized_sources=[self.root], maximum_actions=5, maximum_fee_per_action_sompi=500,
                           maximum_total_fees_sompi=1000, maximum_reserved_input_sompi=2*10**10, maximum_signed_bytes=10000,
                           not_before_daa=100, expires_daa=400,
                           confirmed_change=dict(maximum_depth=3, maximum_outputs=3, maximum_total_sompi=2*10**10))
        self.before = dict(outpoint=self.root, utxoEntry=dict(isCoinbase=False, blockDaaScore=0, amount=10**10,
                                                             scriptPublicKey='000076c440'+'05'*64+'88a6'))
        self.after = dict(outpoint=dict(transactionId='06'*64, index=0),
                          utxoEntry=dict(self.before['utxoEntry'], blockDaaScore=200, amount=10**10-100))
        self.res = struct.pack('<64s64sI64sIBQQQ64sQQ', b'a', b'b', 1, bytes([2])*64, 41, 0, 100, 10**10, 500, b't', 0, 200)
        self.change = struct.pack('<64sIQ64s64sI', bytes([6])*64, 0, 10**10-100, b'a', b'b', 1)

    def scan(self, *rows):
        return h.inspect_reserved_float(self.installed, self.policy, [self.res], [self.change], rows, 201)

    def test_selected_input_stays_reserved_across_reorg(self):
        self.assertTrue(self.scan(self.before)['selectedInputReserved'])
        self.assertFalse(self.scan(self.after)['selectedInputReserved'])
        self.assertTrue(self.scan(self.before)['selectedInputReserved'])
        self.assertEqual(self.scan(self.before)['reservedFeesSompi'], 100)

    def test_no_result_on_split_index_or_stale_change(self):
        for rows in [[], [self.before, self.after], [self.after, self.after],
                     [dict(self.after, utxoEntry=dict(self.after['utxoEntry'], blockDaaScore=202))]]:
            with self.assertRaises(ValueError):
                self.scan(*rows)

    def test_missing_or_mismatched_change(self):
        for field in [b'', self.change[:-1], self.change[:76]+b'x'+self.change[77:]]:
            with self.assertRaises(ValueError):
                h.inspect_reserved_float(self.installed, self.policy, [self.res], [field], [self.before], 201)

    def test_fail_closed_on_wrong_payer_network_or_exhaustion(self):
        for field, value in [('maximum_signed_bytes', 499), ('maximum_total_fees_sompi', 99),
                             ('consensus_params', '00'*32), ('payer', '00'*64)]:
            with self.assertRaises(ValueError):
                h.inspect_reserved_float(self.installed, dict(self.policy, **{field:value}), [self.res], [self.change], [self.after], 201)

    def role_inputs(self):
        seats, journals, rows = [], {}, []
        for i in (3, 2, 1, 0):
            point = dict(self.root, index=41+i)
            seats.append(dict(transactionId=point['transactionId'], index=i))
            journals[i] = (dict(self.policy, authorized_sources=[point]), [], [])
            rows.append(dict(self.before, outpoint=point))
        return seats, journals, rows

    def test_role_ready_bound_follows_reservations_in_selected_order(self):
        seats, journals, rows = self.role_inputs()

        def inspect():
            return h.role_ready_funding_bound(self.installed, seats, journals, rows, 201)

        self.assertEqual(inspect()['newActionsUpperBound'], [4]*4)
        journals[0] = (self.policy, [self.res], [self.change])
        self.assertEqual(inspect()['newActionsUpperBound'], [4, 4, 4, 0])
        self.assertFalse(inspect()['insufficientForFreshRoleReady'])
        journals[1][0]['expires_daa'] = 201
        self.assertTrue(inspect()['insufficientForFreshRoleReady'])
        rows[-1] = self.after
        self.assertEqual(inspect()['newActionsUpperBound'], [4, 4, 0, 3])
        self.assertFalse(inspect()['insufficientForFreshRoleReady'])
        journals[2][0]['maximum_actions'] = 2
        self.assertEqual(inspect()['usableReadyUpperBound'], 8)
        self.assertTrue(inspect()['insufficientForFreshRoleReady'])

    def test_role_ready_bound_rejects_missing_swapped_or_duplicate_seats(self):
        seats, journals, rows = self.role_inputs()
        for roster, book in [(seats, {i:journals[i] for i in range(3)}),
                             (seats, {**journals, 0:journals[1], 1:journals[0]}),
                             (seats[:3]+seats[:1], journals),
                             (seats[:3]+[dict(seats[3], transactionId='03'*64)], journals)]:
            with self.assertRaises(ValueError):
                h.role_ready_funding_bound(self.installed, roster, book, rows, 201)

    def split_books(self):
        from smol_admission_carriers import point
        seats, journals, old = self.role_inputs()
        splits, rows = {}, []
        for seat, original in zip(seats, old, strict=True):
            i = seat['index']
            txid, payer = f'{20+i:02x}'*64, f'{30+i:02x}'*64
            script = '000076c440'+payer+'88a6'
            amount = 3333000000
            roots = [dict(transactionId=txid, index=k) for k in range(3)]
            policy = dict(self.policy, authorized_sources=roots, payer=payer, change_recipient=payer,
                          maximum_fee_per_action_sompi=10**6, maximum_total_fees_sompi=535*10**6,
                          maximum_actions=535, maximum_reserved_input_sompi=535*amount,
                          confirmed_change=dict(maximum_outputs=534, maximum_depth=534, maximum_total_sompi=534*amount))
            tx = dict(verboseData=dict(transactionId=txid), subnetworkId='00'*20, payload='',
                      inputs=[dict(previousOutpoint=original['outpoint'])],
                      outputs=[dict(value=amount, scriptPublicKey=script) for _ in roots])
            coins = [dict(outpoint=point(original['outpoint']), present=False)]
            for root in roots:
                coins.append(dict(outpoint=point(root), present=True, blockDaaScore=110, amount=amount,
                                  isCoinbase=False, scriptVersion=0, scriptHex=script[4:]))
                rows.append(dict(outpoint=root, utxoEntry=dict(amount=amount, isCoinbase=False,
                                                               blockDaaScore=110, scriptPublicKey=script)))
            read = dict(available=True, sink='83'*64, virtualDaa=120, outpoints=coins)
            splits[i] = dict(selected=read['sink'], virtualDaa=120, transaction=tx, reads=[read]*4)
            journals[i] = (policy, [], [])
            change = self.reserve_output(journals[i], rows[-2], 40+i, 1)
            if i == 3:
                rows[-2] = change
        return seats, journals, rows, splits

    @staticmethod
    def reserve_output(book, row, tag, depth):
        key, coin = row['outpoint'], row['utxoEntry']
        dest, value = bytes([tag])*64, coin['amount']-250000
        book[1].append(struct.pack('<64s64sI64sIBQQQ64sQQ', dest, b'b', 1, bytes.fromhex(key['transactionId']),
                                   key['index'], 0, 250000, coin['amount'], 500, b't', 0, 200))
        book[2].insert(0, struct.pack('<64sIQ64s64sI', dest, 0, value, dest, b'b', depth))
        return dict(outpoint=dict(transactionId=dest.hex(), index=0),
                    utxoEntry=dict(coin, amount=value, blockDaaScore=200))

    def test_split_joint_reservations_and_individual_reorg(self):
        seats, journals, rows, splits = self.split_books()

        def bound():
            return h.role_ready_funding_bound(self.installed, seats, journals, rows, 201, splits=splits)

        self.assertEqual(bound()['usableReadyUpperBound'], 12)
        for i in range(4):
            report = h.inspect_reserved_float(self.installed, *journals[i], rows, 201, split=splits[i])
            self.assertEqual(report['sharedInputsReserved'], int(i != 3))
            self.assertFalse(report['selectedInputReserved'])
        for i, pos in [(3, 0), (2, 3)]:
            first = self.reserve_output(journals[i], rows[pos], 50+i, 1)
            rows[pos] = self.reserve_output(journals[i], first, 60+i, 2)
        self.assertEqual(bound()['newActionsUpperBound'], [532, 532, 534, 534])
        rows[3] = first
        self.assertEqual(bound()['usableReadyUpperBound'], 9)
        rows[0] = self.split_books()[2][0]
        self.assertEqual(bound()['usableReadyUpperBound'], 6)
        self.assertTrue(bound()['insufficientForFreshRoleReady'])

    def test_split_rejects_missing_outputs_wrong_lineage_and_reused_sources(self):
        seats, journals, rows, splits = self.split_books()
        for index, books in [(rows[:-1], splits), (rows+[self.before], splits),
                             (rows, {**splits, 1:splits[0]}), (rows, {bool(k) if k == 0 else k:v for k,v in splits.items()})]:
            with self.assertRaises(ValueError):
                h.role_ready_funding_bound(self.installed, seats, journals, index, 201, splits=books)
        self.reserve_output(journals[0], rows[-3], 70, 2)
        with self.assertRaisesRegex(ValueError, 'lineage'):
            h.role_ready_funding_bound(self.installed, seats, journals, rows, 201, splits=splits)

    def test_missing_signed_shared_action_remains_reserved_without_inventing_change(self):
        seats, journals, rows, splits = self.split_books()
        _, _, _, action, binding, _ = struct.unpack('<64sIQ64s64sI', journals[0][2].pop())

        def scan(gaps):
            return h.inspect_reserved_float(self.installed, *journals[0], rows, 201, split=splits[0], uncertain_intents=gaps)

        for invalid in [None, {}, {action: bytes(64)}, {bytes(64): binding}]:
            with self.assertRaises(ValueError):
                scan(invalid)
        gaps = {action: binding}
        report = scan(gaps)
        self.assertEqual(report['uncertainSharedReservations'], 1)
        self.assertEqual(report['sharedInputsReserved'], 1)
        self.assertEqual(report['reservedFeesSompi'], 250000)
        self.assertFalse(report['selectedInputReserved'])
        upper = h.role_ready_funding_bound(self.installed, seats, journals, rows, 201, splits=splits, uncertain_by_bond={0:gaps})
        self.assertEqual(upper['newActionsUpperBound'], [534]*4)
        self.reserve_output(journals[0], rows[-3], 81, 1)
        _, _, _, individual, intent, _ = struct.unpack('<64sIQ64s64sI', journals[0][2].pop())
        with self.assertRaises(ValueError):
            scan({**gaps, individual:intent})

    def selected_change(self):
        import testnet12_selected_carrier as carrier
        from testnet12_tb1_ledger_capture import Selected, signed_record
        _, books, rows, splits = self.split_books()
        rows = rows[-3:]
        policy, records, changes = books[0]
        records.clear()
        changes.clear()
        original = rows[0]['outpoint']
        source = original['transactionId']
        split = splits[0]['transaction']
        amount = rows[0]['utxoEntry']['amount']
        output = dict(split['outputs'][0], value=amount-250000)
        tx = dict(inputs=[dict(previousOutpoint=original, signatureScript='0102', sequence=12, sigOpCount=1)],
                  outputs=[output], subnetworkId='4b'+'00'*19, gas=0, version=0, mass=3, payload='ab', lockTime=0)
        tid = carrier.transaction_hash(tx, identifier=True)
        tx['verboseData'] = dict(transactionId=tid, hash=carrier.transaction_hash(tx))
        blocks, accepts = [], []
        for i in range(1, 7):
            key = f'{i:02x}'*64
            ids, txs = ['ff'*64], [{}]
            if i in (2, 4):
                ids.append(source if i == 2 else tid)
                txs.append(split if i == 2 else tx)
            if i > 1:
                accepts.append(dict(acceptingBlockHash=key, acceptedTransactionIds=blocks[-1]['verboseData']['transactionIds'][1:]))
            blocks.append(dict(header=dict(hash=key, blueScore=i, daaScore=194+i), transactions=txs,
                               verboseData=dict(hash=key, selectedParentHash=f'{i-1:02x}'*64, isChainBlock=True, transactionIds=ids)))
        chain = Selected(dict(blocks=blocks, acceptedTransactionIds=accepts))
        for action, parent, value, tip in [(b'a'*64, source, amount, 3), (b'c'*64, tid, output['value'], 6)]:
            records.append(struct.pack('<64s64sI64sIBQQQ64sQQ', action, b'b'*64, 1, bytes.fromhex(parent),
                                       0, 0, 250000, value, 500, bytes([tip])*64, 0, 200))
        changes.append(struct.pack('<64sIQ64s64sI', bytes.fromhex(tid), 0, output['value'], b'a'*64, b'b'*64, 1))
        rows[0] = dict(outpoint=dict(transactionId=tid, index=0),
                       utxoEntry=dict(rows[0]['utxoEntry'], amount=output['value'], blockDaaScore=198))
        signed = {b'a'*64: signed_record(tx)}

        def check(evidence=True):
            return h.inspect_reserved_float(self.installed, policy, records, changes, rows, 201, split=splits[0],
                                            uncertain_intents={b'c'*64: b'b'*64},
                                            selected_journal=(chain, key, signed) if evidence else None)
        return check, chain, tid, signed, rows

    def test_held_individual_change_requires_receipt_and_original(self):
        check, chain, tid, signed, rows = self.selected_change()
        report = check()
        self.assertTrue(report['diagnosticOnly'] and report['selectedInputReserved'])
        self.assertEqual(report['heldInputSompi'], rows[0]['utxoEntry']['amount'])
        self.assertEqual(report['heldFeesSompi'], 250000)
        self.assertEqual(report['heldChangeInputs'], 1)
        self.assertEqual(report['uncertainSharedReservations'], 0)
        self.assertEqual(report, check())
        with self.assertRaises(ValueError):
            check(False)
        for target, updates in [(signed, {b'a'*64: signed[b'a'*64][:-1]}), (signed, {b'd'*64: b'x'}),
                                (chain.spent, {(tid, 0): 'ab'*64}), (chain.accepted, {'ab'*64: '06'*64}),
                                (chain.transactions[tid][1]['inputs'][0], dict(signatureScript='0103'))]:
            with patch.dict(target, updates), self.assertRaises(ValueError):
                check()

    def test_held_change_rejects_rollback_or_unconfirmed_ancestor(self):
        check, chain, tid, _, rows = self.selected_change()
        with patch.dict(chain.accepted, {'14'*64:'04'*64}):
            self.assertEqual(check()['acceptedAfterReservation'], 1)
        with patch.dict(chain.accepted, {'14'*64:'05'*64}), self.assertRaises(ValueError):
            check()
        rows[0] = self.split_books()[2][-3]
        with self.assertRaisesRegex(ValueError, 'not selected'):
            check()


class PaidCalendar(TestCase):
    def test_successor_exec_only_for_pinned_calendar(self):
        from pathlib import Path
        trial = json.loads((Path(__file__).parent/'testnet12_tb1_edge_worker/trial.json').read_bytes())
        rules = dict(receipt_calendar=True, follow_plan='fixture', edge_commitments=['a','b','c'],
                     activation_daa=141, daa_after_start=trial['successor_windows'], blue_after_result=trial['successor'])
        h.check_trial_windows(trial, rules)
        for change in (dict(receipt_calendar=False), dict(follow_plan=None), dict(edge_commitments=[]),
                       dict(activation_daa=142), dict(daa_after_start=trial['windows']), dict(blue_after_result=[])):
            with self.assertRaises(ValueError):
                h.check_trial_windows(trial, dict(rules, **change))
        for modified in (dict(trial, initial=trial['successor']), dict(trial, service=315),
                         dict(trial, windows=trial['successor_windows'])):
            with self.assertRaises(ValueError):
                h.check_trial_windows(modified, rules)

    def test_continuity_successor_requires_exact_calendar_and_native_rules(self):
        from pathlib import Path
        trial = json.loads((Path(__file__).parent/'testnet12_tb1_edge_worker/trial-continuity.json').read_bytes())
        self.assertEqual(trial['successor_windows'], [[156, 162], [163, 170], [284, 316]])
        rules = dict(receipt_calendar=True, follow_plan='fixture', edge_commitments=['a','b','c'],
                     activation_daa=141, daa_after_start=trial['successor_windows'], blue_after_result=trial['successor'])
        h.check_trial_windows(trial, rules)
        for change in (dict(receipt_calendar=False), dict(follow_plan=None), dict(edge_commitments=[]),
                       dict(activation_daa=142), dict(daa_after_start=trial['windows']), dict(blue_after_result=[])):
            with self.assertRaises(ValueError):
                h.check_trial_windows(trial, dict(rules, **change))
        for key, i, j in [('initial', 1, 0), ('successor', 1, 1), ('windows', 1, 0),
                          ('successor_windows', 1, 0), ('successor_windows', 1, 1)]:
            modified = json.loads(json.dumps(trial))
            modified[key][i][j] += 1
            with self.assertRaises(ValueError):
                h.check_trial_windows(modified, dict(rules, daa_after_start=modified['successor_windows'],
                                                      blue_after_result=modified['successor']))

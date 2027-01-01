"""Synthetic observations and stopped storage. No DB opens, process starts or signatures."""
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import test_testnet12_selected_carrier as carrier
from test_tb1_direct_allocation import lane
from test_tb1_direct_launch import h
from testnet12_tb1_edge_worker import direct_bootstrap as b


def save(path, value):
    return b._save(path,b.canonical(value))


class Bodies(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        (self.root/'direct-predecessor-run').mkdir(mode=0o700)
        self.source = carrier.Selected()
        self.source.setUp()
        self.receipts = [dict(receipt=self.source.receipt())]
        for i in (2,3,4,5):
            block = self.source.blocks[carrier.h(i)]
            parents = {2:[1],3:[2,5],4:[3],5:[1]}[i]
            block['header'].update(parentsByLevel=[[carrier.h(p) for p in parents]],blueScore=i,
                                   utxoCommitment=carrier.h(55))
            block['verboseData'].update(hash=carrier.h(i),selectedParentHash=carrier.h(parents[0]))
        self.point = dict(block=carrier.h(4),parent=carrier.h(3),genesis=carrier.h(1),
                          daa=31904,blue=4,utxoCommitment=carrier.h(55))

    def capture(self):
        return b.capture(self.root,self.source.peer,self.point,self.receipts,Mock())

    def test_merged_source_precedes_acceptance(self):
        entry = self.capture()
        rows = b.launch._json(self.root,entry,1<<20)['blocks']
        self.assertEqual([r['block'] for r in rows],list(map(carrier.h,[2,5,3,4])))
        self.assertEqual(self.capture(),entry)

    def test_corrupt_or_unrelated_material_rejected(self):
        tx = self.source.blocks[carrier.h(5)]['transactions'][0]
        original = deepcopy(tx)
        tx['inputs'][0]['signatureScript']='01'
        with self.assertRaises(ValueError):
            self.capture()
        tx.update(original)
        self.receipts[0]['receipt']['sources']=[carrier.h(7)]
        with self.assertRaisesRegex(ValueError,'incomplete'):
            self.capture()

    def test_no_cycles_or_changed_sink(self):
        self.point['daa']+=1
        with self.assertRaisesRegex(ValueError,'funding tip'):
            self.capture()
        self.point['daa']-=1
        block = self.source.blocks[carrier.h(2)]
        block['header']['parentsByLevel']=[[carrier.h(4)]]
        block['verboseData']['selectedParentHash']=carrier.h(4)
        with self.assertRaisesRegex(ValueError,'cyclic'):
            self.capture()


class NativeAudit(unittest.TestCase):
    def setUp(self):
        self.root = root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.point = point = dict(block=h(20),daa=5,blue=7,utxoCommitment=h(22),
                                  genesis=h(2),params='1'*64,schedule='2'*64)
        self.cfg = cfg = dict(session='test',genesis=point['genesis'],network='devnet-1',clock=dict(mode='wall'),
                consensusParamsId=point['params'],consensusScheduleId=point['schedule'],consensusIdentityId='3'*64,
                nodeBinary={},sourceCommit='4'*40,manifestSha256='5'*64)
        specs = [dict(node=i) for i in range(8)]
        self.prepared = prepared = dict(launch=cfg,specs=specs)
        save(root/'direct-predecessor-launch.json',prepared)
        self.book = book = dict(session=cfg['session'],launchSha256=b.f.pin(prepared),
                                 identity=dict(genesis=cfg['genesis']),lanes=[lane(i) for i in range(4)])
        save(root/'direct-allocation.json',book)
        self.logs = logs = root/'direct-predecessor-run'
        logs.mkdir(mode=0o700)
        pids, nodes, receipts = [], [], []
        for i,spec in enumerate(specs):
            home = root/f'node-{i+1}'
            pids.append(801+i)
            nodes.append(dict(peer=str(i),sink=point['block'],selectedDaa=5))
            save(logs/f'node-{i+1}.json',dict(pid=pids[-1],specSha256=b.f.pin(spec)))
            db = home/'db/misaka-devnet-1/datadir/consensus/consensus-001'
            db.mkdir(mode=0o700,parents=True)
            save(db/'IDENTITY',i)
            if i>=4:
                continue
            (home/'predecessor-openings').mkdir(mode=0o700)
            journal = home/'journal'
            journal.mkdir(mode=0o700)
            (journal/cfg['genesis']).mkdir(mode=0o700)
            seat = book['lanes'][i]
            save(journal/'allocation.json',dict(planSha256=b.f.pin(book),seat=i,root=seat['root']))
            for row in seat['rows']:
                terms = b.f.terms(dict(identity=book['identity'],payer=seat['payer']),row,dict(outpoint=row['source']))
                folder = journal/terms['journalId']
                folder.mkdir(mode=0o700)
                (folder/'native').mkdir(mode=0o700)
                records = {key:dict(name=key,label=row['label']) for key in b.pay.DELIVERED}
                for key,item in records.items():
                    save(folder/'native'/key,item)
                entry = dict(label=row['label'],journalSha256=b.f.pin(records),receipt={})
                save(folder/'receipt.json',entry)
                receipts.append(entry)
        self.folder = folder
        save(logs/'connected.json',dict(peers=[n['peer'] for n in nodes],genesis=point['genesis'],
                                        predecessorSha256=b.f.pin(prepared)))
        save(logs/'stopped.json',dict(pids=pids,exits=[0]*8,issues=[]))
        self.clock = SimpleNamespace(check_allocation=Mock(),prep=dict(preparationSeconds=3000),until=3000)
        self.confirmed = dict(kind='confirmed',planSha256=b.f.pin(book),receipts=receipts)
        save(root/'direct-allocation-confirmed.json',self.confirmed)
        self.report = dict(checkpoint=point,nodes=nodes,confirmationSha256=b.f.pin(self.confirmed),
                           preparationSha256=b.f.pin(self.clock.prep),journalsSha256=b.f.pin(b.journal_rows(root,book,receipts)))
        save(root/'direct-predecessor-checkpoint.json',self.report)

    def sources(self):
        return b.owner_sources(self.root,self.prepared,self.report,self.book,self.confirmed,Mock())

    def test_original_four_signers_only(self):
        pin = self.sources()
        inventory = b.launch._json(self.root,pin,1<<20)
        self.assertEqual([Path(r['journal']).parent.name for r in inventory['sources']],
                         [f'node-{n}' for n in range(1,5)])
        self.assertEqual(b.launch._sources(self.root,self.cfg,pin),self.point)
        self.assertEqual(self.sources(),pin)

    def test_changed_or_added_signer_record(self):
        save(self.folder/'replacement.json',{})
        with self.assertRaisesRegex(ValueError,'after selection'):
            self.sources()
        (self.folder/'replacement.json').unlink()
        (self.folder/'native/scope.json').write_bytes(b'{}')
        with self.assertRaisesRegex(ValueError,'selected signing journal'):
            self.sources()

    def test_failed_shutdown_or_unused_duplicate_db_is_rejected(self):
        stopped = self.logs/'stopped.json'
        original = stopped.read_bytes()
        stopped.write_bytes(b'{}')
        with self.assertRaisesRegex(ValueError,'shutdown'):
            self.sources()
        stopped.write_bytes(original)
        path = next((self.root/'node-8').rglob('IDENTITY'))
        path.write_bytes(next((self.root/'node-1').rglob('IDENTITY')).read_bytes())
        with self.assertRaisesRegex(ValueError,'duplicate RocksDB'):
            self.sources()

    def test_absent_or_changed_stopped_inventory_blocks_native_inspection(self):
        with self.assertRaises(FileNotFoundError):
            b.inspect_twice(self.root,self.clock,terms={},guard=Mock())
        self.sources()
        self.report.update(bodies={})
        (self.root/'direct-predecessor-checkpoint.json').write_bytes(b.canonical(self.report))
        with self.assertRaisesRegex(ValueError,'stopped predecessor'):
            b.inspect_twice(self.root,self.clock,terms={},guard=Mock())

    def discover(self, change):
        sources = self.sources()
        row = dict(point=h(20),daa=5,blue=7,palw=h(21),utxo=h(22),evm=h(0),effectiveOrder=h(23),
                   certifiedIndex=h(24),pendingLiabilities=h(25),retainedMaterial=h(26))
        spec = dict(activation_daa=6, history=dict(max_merge_groups=2), bootstrap=dict(block=h(20), legacy_identity='3'*64,
                    legacy_schedule='2'*64, daa_score=5, blue_score=7))
        argv = ['node','--print-paid-devnet-genesis','devnet-1','wire','5'*64,'econ']

        def execute(cmd, *args, **kwargs):
            self.assertEqual(cmd[6::3], ['--observe-w13-funding','--gc2-bootstrap-sources'])
            result = dict(activationAuthorized=False, sourceCommit=self.cfg['sourceCommit'], genesis=h(2),
                          manifestSha256='5'*64, selectionSha256=cmd[8], sourcesSha256=cmd[11],
                          fourDbBootstrapInventory=[row.copy() for _ in range(4)])
            change(result)
            return b.canonical(result)

        with patch.object(b.launch,'profile',return_value=(argv[2:],b'')), \
                patch.object(b.launch,'inspection',return_value=argv), patch('paid_autonomous_four._preflight_output', execute):
            return b._observed_terms(self.root,self.cfg,self.point,sources,spec,self.clock,Mock())

    def test_all_seven_commitments_come_from_stopped_originals(self):
        pin, _ = self.discover(lambda result: None)
        terms = b.launch._json(self.root,pin,32768)
        self.assertEqual(terms['bootstrap'], dict(block=h(20), legacy_identity='3'*64, legacy_schedule='2'*64,
                daa_score=5, blue_score=7, palw_state=h(21), utxo_state=h(22), evm_state=h(0),
                effective_order=h(23), certified_index=h(24), pending_liabilities=h(25), retained_material=h(26)))

    def test_discovery_rejects_rebound_pin_mismatched_root_or_foreign_utxo(self):
        for change in (lambda r:r.update(activationAuthorized=True),lambda r:r.update(sourcesSha256='a'*64),
                       lambda r:r['fourDbBootstrapInventory'].pop(),
                       lambda r:r['fourDbBootstrapInventory'][3].update(palw=h(9)),
                       lambda r:[row.update(utxo=h(99)) for row in r['fourDbBootstrapInventory']]):
            with self.assertRaises(ValueError):
                self.discover(change)
        self.assertFalse((self.root/'direct-observed-p2-terms.json').exists())

    def inspect(self, change=None):
        self.sources()
        binary = b'MSKGC203'+bytes(512)
        row = dict(point=h(20),daa=5,blue=7,palw=h(21),utxo=h(22),evm=h(0),effectiveOrder=h(23),
                   certifiedIndex=h(24),pendingLiabilities=h(25),retainedMaterial=h(26))
        proposal = dict(self.cfg,build=dict(sourceCommit=self.cfg['sourceCommit']),
                        fourDbBootstrapInventory=[row.copy() for _ in range(4)],
                        initialP2Candidate=dict(inputProfileId=h(28),profileId=h(27),manifestHex=binary.hex(),
                            activationAuthorized=False,matchesPinnedBootstrap=False,sha256=b.sha256(binary).hexdigest()))
        second = deepcopy(proposal)
        second['initialP2Candidate'].update(inputProfileId=h(27),matchesPinnedBootstrap=True)
        second.update(isolatedGc2=dict(profileId=h(27),activationDaa=6,execAnnex=dict(activationDaa=10),
                                       bootstrapBlock=h(20),bootstrapDaa=5,bootstrapBlue=7))
        if change:
            change(second)
        terms = save(self.root/'terms.json',dict(version=2,genesis=h(2),activation_daa=6,exec_annex=dict(activation_daa=10),
                     bootstrap=dict(block=h(20),legacy_identity='3'*64,legacy_schedule='2'*64,daa_score=5,blue_score=7),
                     confirmation_depth=3,confirmation_work_le=[1]+[0]*63))
        self.enterContext(patch.object(b.launch,'inspection',side_effect=lambda *args:['node','inspect','devnet-1','wire','5'*64,'econ']))
        self.execute = self.enterContext(patch('paid_autonomous_four._preflight_output',
                                 side_effect=[b.canonical(proposal),b.canonical(second)]))
        return b.inspect_twice(self.root,self.clock,terms=terms,guard=Mock())

    def test_native_candidate_must_be_reinspected(self):
        result = self.inspect()
        self.assertEqual(self.execute.call_count,2)
        first,second = [call.args[0] for call in self.execute.call_args_list]
        self.assertEqual(first[6],'--initial-p2-terms')
        self.assertEqual(second[6:9],['--gc2-isolated-profile',result['p2']['path'],result['p2']['sha256']])

    def test_even_four_identical_substituted_observations_are_rejected(self):
        def change(summary):
            for row in summary['fourDbBootstrapInventory']:
                row.update(palw=h(99))
        with self.assertRaisesRegex(ValueError,'different native P2 observations'):
            self.inspect(change)


class ReplayBarrier(unittest.TestCase):
    def setUp(self):
        self.ids = [str(i) for i in range(8)]
        self.peers = [Mock(name=i) for i in self.ids]
        self.native = dict(genesis=h(1),consensusParamsId='3'*64,consensusScheduleId='4'*64,
                           isolatedGc2=dict(bootstrapBlock=h(20)))
        self.reply = dict(getConnectedPeerInfo=dict(peerInfo=[]),getBlockDagInfo=dict(sink=h(20)),
                          getInfo=dict(isSynced=True))
        for peer in self.peers:
            peer.call.side_effect = lambda method,params:self.reply[method]
        self.connect = self.enterContext(patch.object(b.launch.local,'connect'))
        self.enterContext(patch.object(b.launch.local,'peer',side_effect=lambda _,i:self.peers[i]))
        self.enterContext(patch.object(b.launch.local,'identity',side_effect=lambda peer,_:self.ids[self.peers.index(peer)]))
        self.ready = Mock(return_value='verified')
        self.guard = Mock()
        self.receipt = dict(transactionId=h(77),signedHash=h(78),sources=[h(9)])
        self.confirmed = dict(kind='confirmed',receipts=[dict(receipt=self.receipt)])
        point = dict(block=h(20),genesis=h(1),daa=3,params='1'*64,schedule='2'*64)
        self.report = dict(checkpoint=point,confirmationSha256=b.f.pin(self.confirmed))
        self.cut = dict(checkpoint=dict(point,params='3'*64,schedule='4'*64),
                        nodes=[dict(peer=i,sink=h(20),selectedDaa=3,importEpoch=1) for i in self.ids])
        self.read = self.enterContext(patch('palw_fleet_pin.observe_eight_local',return_value=self.cut))
        self.batch = self.enterContext(patch('testnet12_selected_carrier.batch_receipts',return_value={h(77):self.receipt}))

    def wait(self):
        return b.wait_replay(dict(ports=list(range(8))),self.native,self.guard,self.ready)

    def verify(self):
        return b.verify_replay(self.peers,self.ids,self.native,self.report,self.confirmed,self.guard)

    def test_unlinked_eight_only_and_close(self):
        self.assertEqual(self.wait(),'verified')
        self.ready.assert_called_once_with(self.guard,self.peers,self.ids)
        self.connect.assert_not_called()
        for peer in self.peers:
            peer.close.assert_called_once()

    def test_foreign_link_or_duplicate_blocks_worker(self):
        self.reply['getConnectedPeerInfo']['peerInfo']=[dict(id='1')]
        with self.assertRaisesRegex(ValueError,'connection'):
            self.wait()
        self.reply['getConnectedPeerInfo']['peerInfo']=[]
        self.ids[2]=self.ids[1]
        with self.assertRaisesRegex(ValueError,'identity'):
            self.wait()
        self.ready.assert_not_called()

    def test_no_retry_of_worker_after_timeout(self):
        self.ready.side_effect=TimeoutError()
        with self.assertRaises(TimeoutError):
            self.wait()
        self.ready.assert_called_once()

    def test_every_funding_receipt_twice_pinned(self):
        self.assertEqual(len(self.verify()['receiptsSha256']),8)
        self.assertEqual(self.read.call_count,2)
        self.assertEqual([c.args[0] for c in self.batch.call_args_list],self.peers)
        self.assertEqual(self.batch.call_args.args[1:],(h(1),h(20),{h(77):h(78)}))

    def test_shift_or_changed_signature_rejected(self):
        later=deepcopy(self.cut)
        later['nodes'][6]['importEpoch']=2
        self.read.side_effect=[self.cut,later]
        with self.assertRaisesRegex(ValueError,'generation'):
            self.verify()
        self.read.side_effect=None
        self.batch.return_value={h(77):dict(self.receipt,signedHash=h(80))}
        with self.assertRaisesRegex(ValueError,'receipts'):
            self.verify()

    def linked(self,i,method):
        if method=='getConnectedPeerInfo':
            return dict(peerInfo=[dict(id=peer,is_outbound=i==0) for peer in (self.ids[1:] if i==0 else self.ids[:1])])
        return self.reply[method]

    def anchor_setup(self):
        for i,peer in enumerate(self.peers):
            peer.call.side_effect=lambda m,p,i=i:self.linked(i,m)
        self.native['isolatedGc2'].update(bootstrapBlue=3,activationDaa=4,execAnnex=dict(activationDaa=7))
        self.cut['checkpoint'].update(daa=4,blue=5,block=h(21),parentStateRoot=h(80))
        for node in self.cut['nodes']:
            node.update(selectedDaa=4,sink=h(21),genesis=h(1),params='3'*64,schedule='4'*64)
        self.view = dict(kind='minimal-resident-state-v1',version=1,readOnly=True,found=True,selectedBlock=h(21),
                         selectedDaa='4',selectedBlue='5',importEpoch='1',configuredMinimalActivation=None,
                         nativeMinimalActivation=None,nativePostStateRoot=h(81),genesis=h(1),
                         consensusParamsId='3'*64,consensusScheduleId='4'*64)
        self.enterContext(patch('palw_fleet_pin.selected',return_value=dict(block=h(20))))

    def anchor(self):
        self.reply['getPalwFenceSchedule']=dict(available=True,found=True,viewJson=b.json.dumps(self.view))
        return b.observe_anchor(self.peers,self.native,self.cut,h(21),self.guard)

    def test_post_state_not_header_parent(self):
        self.anchor_setup()
        self.assertEqual(self.anchor()['anchor'],dict(block=h(21),daa_score=4,blue_score=5,palw_state=h(81)))
        self.cut['checkpoint']['daa']=7
        with self.assertRaisesRegex(ValueError,'pre-annex'):
            self.anchor()

    def test_reject_minimal_already_active_or_mixed_root(self):
        self.anchor_setup()
        self.view.update(nativeMinimalActivation=h(91))
        with self.assertRaisesRegex(ValueError,'post-state'):
            self.anchor()
        self.view.update(nativeMinimalActivation=None)
        different = dict(self.view,nativePostStateRoot=h(83))
        self.peers[-1].call.side_effect=lambda m,p:(dict(available=True,found=True,viewJson=b.json.dumps(different))
                                                   if m=='getPalwFenceSchedule' else self.linked(7,m))
        with self.assertRaisesRegex(ValueError,'post-state'):
            self.anchor()

    def setup_clock(self):
        from io import BytesIO
        self.root=Path(self.enterContext(TemporaryDirectory())).resolve()
        (self.root/'direct-prefix-run').mkdir(mode=0o700)
        self.native.update(tb1CarriageVersion=6,manifestSha256='d'*64)
        self.native['isolatedGc2'].update(bootstrapDaa=3,activationDaa=4,execAnnex=dict(activationDaa=7),profileId=h(99))
        profile=['devnet-1','manifest','d'*64,'economics']
        self.enterContext(patch.object(b.launch,'profile',return_value=(profile,bytes(14000))))
        self.enterContext(patch.object(b.launch.local,'dev_address',return_value='treasury'))
        self.enterContext(patch.object(b.time,'time_ns',return_value=1000_000_000))
        self.enterContext(patch('palw_fleet_pin.selected',return_value=dict(block=h(21),daa=4)))
        self.clock=SimpleNamespace(wall_stop=2000_000_000)
        self.prepared=dict(topology=dict(profile=profile),specs=[dict(argv=['--palw-heartbeat-miner-address=treasury'])],
                           portBase=32000)
        self.stream=BytesIO()
        def call(i,m):
            if not self.stream.closed:
                return self.reply[m]
            return dict(sink=h(21)) if m=='getBlockDagInfo' else self.linked(i,m)
        for i,peer in enumerate(self.peers):
            peer.call.side_effect=lambda m,p,i=i:call(i,m)

    def advance(self):
        return b.advance_clock(self.root,self.prepared,self.native,self.peers,self.ids,self.clock,self.stream,self.guard)

    def test_first_binding_can_use_verified_replay_under_live_clock(self):
        self.setup_clock()
        self.native['isolatedGc2'].update(bootstrapDaa=14,activationDaa=16,execAnnex=dict(activationDaa=26))
        for i,peer in enumerate(self.peers):
            peer.call.side_effect=lambda m,p,i=i:self.linked(i,m) if self.stream.closed else self.reply[m]
        meta=dict(serviceFromDaa=16,bindingFromDaa=14,allocationFromDaa=11,deadlineExclusive=731,serviceUntilExclusive=4112)
        with patch('palw_fleet_pin.selected',return_value=dict(block=h(20),daa=14)):
            block=b.advance_clock(self.root,self.prepared,self.native,self.peers,self.ids,self.clock,
                                  self.stream,self.guard,admission=meta)
        self.assertEqual(block,h(20))
        order=b.pay._read(self.root/'direct-prefix-run'/'follow.json')
        self.assertTrue(order['firstListing'])
        self.assertNotIn('activationDaa',order)
        self.assertEqual(order['untilMs'],2000)

    def test_late_funding_never_starts_first_listing_clock(self):
        self.setup_clock()
        self.native['isolatedGc2'].update(bootstrapDaa=15,activationDaa=16,execAnnex=dict(activationDaa=26))
        meta=dict(serviceFromDaa=16,bindingFromDaa=14,allocationFromDaa=11,deadlineExclusive=731,serviceUntilExclusive=4112)
        with self.assertRaisesRegex(ValueError,'missed Genesis binding'):
            b.advance_clock(self.root,self.prepared,self.native,self.peers,self.ids,self.clock,
                            self.stream,self.guard,admission=meta)
        self.assertFalse(self.stream.closed)
        self.assertEqual(self.stream.getvalue(),b'')
        self.assertFalse((self.root/'direct-prefix-run'/'follow.json').exists())

    def test_clock_only_after_replay_no_peer_rpc(self):
        self.setup_clock()
        self.assertEqual(self.advance(),h(21))
        self.assertTrue(self.stream.closed)
        self.assertEqual(b.pay._read(self.root/'direct-prefix-run'/'follow.json'),
                         dict(genesis=h(1),profile=h(99),sink=h(20),untilMs=2000,
                              payAddress='treasury',portBase=32000,peers=self.ids))
        for peer in self.peers:
            self.assertEqual({c.args[0] for c in peer.call.call_args_list},{'getConnectedPeerInfo','getBlockDagInfo'})

    def test_expiry_or_changed_owner_prevents_order(self):
        self.setup_clock()
        self.clock.wall_stop=1000_000_000
        with self.assertRaisesRegex(ValueError,'expired'):
            self.advance()
        self.clock.wall_stop=2000_000_000
        self.prepared['specs'][0]['argv'][0]+='extra'
        with self.assertRaisesRegex(ValueError,'owner'):
            self.advance()
        self.assertEqual(self.stream.getvalue(),b'')

    def test_peer_reversal_or_missing_or_duplicate(self):
        for links in ([],[dict(id='0',is_outbound=True)],[dict(id='4',is_outbound=False)],
                      [dict(id='0',is_outbound=False)]*2):
            self.reply['getConnectedPeerInfo']['peerInfo']=links
            with self.assertRaises(ValueError):
                b._links(self.peers[1],self.ids,1,required=True)

    def test_changed_identity_while_waiting_for_clock(self):
        self.setup_clock()
        def replace(peer, native):
            return 'other' if self.stream.closed else self.ids[self.peers.index(peer)]
        with patch.object(b.launch.local,'identity',side_effect=replace),self.assertRaisesRegex(ValueError,'replaced'):
            self.advance()

    def test_lost_peer_at_anchor(self):
        self.anchor_setup()
        self.peers[7].call.side_effect=lambda m,p:self.reply[m]
        with self.assertRaisesRegex(ValueError,'lost P2 peer'):
            self.anchor()

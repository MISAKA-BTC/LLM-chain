import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from testnet12_source_trace import report


GENESIS = '11'*64
PARENT = '22'*64
CLAIM = '33'*64
RESERVATION = '44'*64
BLOCK = '55'*64


def publication(parent=PARENT, claim=CLAIM, reservation=RESERVATION, outcome='source_request_published'):
    return json.dumps(dict(outcome=outcome, claim=claim, reservation=reservation, sink=parent,
                           stateAt='66'*64, headerDaa=1864, nextAction='watch_for_funded_source'))+'\n'


def producer(phase, parent=PARENT, claim=CLAIM, reservation=RESERVATION, contract='Expiry', bucket=None, block=None):
    def option(value):
        return 'None' if value is None else f'Some({value})'
    return (f'2026-12-17 13:50:48.868+09:00 [INFO ] [palw-producer] award_source phase={phase} '
            f'parent={parent} claim={claim} reservation={reservation} contract={contract} '
            f'bucket={option(bucket)} block={option(block)}\n')


class SourceTraceTest(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        session = Path(directory.name).resolve()
        self.runtime = session/'runtime-eight-123'
        workers = self.runtime/'ordinary-workers'
        workers.mkdir(parents=True)
        self.sources = session/'producer-requests'
        self.sources.mkdir()
        self.node = session/'node-1/node.log'
        self.node.parent.mkdir()
        self.stdout = workers/'worker-2.stdout'
        roster = [dict(command='mine-paid-series'), dict(command='follow-paid-claim', outputPacket='final-paid.json'),
                  dict(command='follow-paid-claim', outputPacket='award-paid.json')]
        binary = dict(path='/isolated/cli', sha256='a'*64)
        self.topology = self.runtime/'topology.json'
        nodes = [dict(argv=['--palw-produce', f'--appdir={session}/node-{i+1}/db']) for i in range(8)]
        self.topology.write_text(json.dumps(dict(node=nodes)))
        (self.runtime/'active-topology.json').write_bytes(self.topology.read_bytes())
        manifest = dict(topology=dict(path=str(self.topology), sha256=hashlib.sha256(self.topology.read_bytes()).hexdigest()),
                        genesis=GENESIS, sourceCommit='a'*40, workerBinary=binary,
                        sourceProducer=0, sourceDirectory=str(self.sources), workers=roster)
        (workers/'manifest.json').write_text(json.dumps(manifest))
        self.start = workers/'worker-2-started.json'
        self.start.write_text(json.dumps(dict(index=2, sourceCommit='a'*40,
                                              executable=binary['path'], binarySha256=binary['sha256'])))

    def install(self, parent=PARENT, genesis=GENESIS, version=2, filename=None):
        wire = bytes.fromhex(genesis) + b'MOE2REF1' + bytes.fromhex(CLAIM) + bytes(32) + bytes(64)
        wire += (1).to_bytes(8, 'big') + bytes.fromhex(RESERVATION)
        packet = dict(parent=parent, extraData=f'MOE3SRC{version}'+wire.hex())
        path = self.sources/(filename or f'{parent}.json')
        path.write_text(json.dumps(packet))
        return path

    def test_same_bucket_on_different_templates_and_unlabelled_history(self):
        self.install()
        self.stdout.write_text(publication())
        log = ''
        for key in ['a1'*64,'a2'*64,'a1'*64,None]:
            line = producer('class_lost',bucket=0)
            log += line if key is None else line.rstrip()+' template='+key+'\n'
        self.node.write_text(log)
        result = report(self.runtime)
        row, = result['requests']
        self.assertEqual(row['drawCoordinates'],dict(observed=3,distinct=2,repeated=1,untagged=1))
        self.assertNotIn('template',row['events'][-1])
        self.assertFalse(result['qualification'])
        for invalid in (producer('read'),producer('draw_won',bucket=1<<42)):
            self.node.write_text(invalid.rstrip()+' template='+'ff'*64+'\n')
            self.assertEqual(report(self.runtime)['malformedProducerRows'],1)

    def test_published_then_multiple_draws_and_submission_are_diagnostics(self):
        self.install()
        self.stdout.write_text('unrelated\n'+publication()+publication(outcome='source_request_allowance_exhausted'))
        phases = ['class_lost', 'network_check_error', 'network_lost', 'draw_won']
        log = ''.join(producer('read')+producer('funding_checked')+producer(phase, bucket=i)
                      for i, phase in enumerate(phases))
        log += producer('submitting', bucket=3, block=BLOCK)+producer('submitted', bucket=3, block=BLOCK)
        self.node.write_text(log)
        result = report(self.runtime)
        row, = result['requests']
        self.assertEqual(row['published'], dict(workerIndex=2, line=2, headerDaa=1864))
        self.assertEqual([row['phaseCounts'][p] for p in ['read', 'funding_checked', *phases, 'submitted']],
                         [4, 4, 1, 1, 1, 1, 1])
        self.assertEqual(row['events'][-1], dict(phase='submitted', bucket=3, block=BLOCK, line=14, contract='Expiry'))
        self.assertFalse(result['qualification'])
        self.assertTrue(result['diagnosticOnly'])
        self.assertIsNone(result['settlement'])
        self.assertIsNone(result['selectedAward'])
        self.assertEqual(result['inputs']['node-1/node.log'], hashlib.sha256(log.encode()).hexdigest())
        self.assertEqual(report(self.runtime), result)

    def test_old_three_parent_files_without_read_logs_do_not_imply_losses(self):
        for i in range(3):
            self.install(parent=f'2{i}'*64, version=i+1)
        self.install(filename='.source-any-1.json')
        self.stdout.write_text(publication(outcome='source_request_allowance_exhausted'))
        self.node.write_text('[palw-producer] stage=before_inference decision=allowed\n')
        result = report(self.runtime)
        self.assertEqual(len(result['requests']), 3)
        self.assertEqual([row['installedContract'] for row in result['requests']], ['Legacy', 'Expiry', 'Deferred'])
        for row in result['requests']:
            self.assertIsNone(row['published'])
            self.assertEqual(row['events'], [])
            self.assertFalse(any(row['phaseCounts'].values()))

    def test_no_matching_by_claim_alone_or_manufactured_draw(self):
        other = '99'*64
        self.install()
        self.stdout.write_text(publication()+publication(parent=other, outcome='source_request_parent_occupied'))
        self.node.write_text(producer('class_lost', parent=other, bucket=2)
                             +producer('network_lost', claim=other, bucket=3)
                             +producer('submitted', reservation=other, bucket=3, block=BLOCK)
                             +producer('draw_won', contract='Deferred', bucket=3)
                             +producer('read')+producer('zero_issuance')+producer('network_lost')
                             +producer('submitted', bucket=2))
        result = report(self.runtime)
        self.assertEqual((result['unmatchedProducerRows'], result['malformedProducerRows']), (4, 2))
        row, = result['requests']
        self.assertEqual([event['phase'] for event in row['events']], ['read', 'zero_issuance'])

    def test_log_follows_pinned_store_even_for_nonzero_producer(self):
        manifest = self.runtime/'ordinary-workers/manifest.json'
        manifest.write_text(json.dumps(dict(json.loads(manifest.read_bytes()), sourceProducer=1)))
        self.install()
        self.node.write_text(producer('network_lost', bucket=4))
        path = self.runtime.parent/'node-2/node.log'
        path.parent.mkdir()
        path.write_text(producer('read'))
        self.stdout.write_text(publication(outcome='source_request_allowance_exhausted')*2)
        result = report(self.runtime)
        self.assertEqual(result['allowanceExhaustion'], [dict(claim=CLAIM, reservation=RESERVATION,
                                                              firstObservedDaa=1864, logRows=2)])
        self.assertEqual([e['phase'] for e in result['requests'][0]['events']], ['read'])
        self.assertNotIn('node-1/node.log', result['inputs'])

    def test_topology_mismatch_rejected_before_log_read(self):
        (self.runtime/'active-topology.json').write_text('{}')
        with self.assertRaisesRegex(ValueError, 'active topology'):
            report(self.runtime)
        self.topology.write_text('{}')
        with self.assertRaisesRegex(ValueError, 'changed worker topology'):
            report(self.runtime)

    def test_missing_files_and_incomplete_attempts_stay_unknown(self):
        self.stdout.write_text(publication())
        result = report(self.runtime)
        self.assertEqual(result['missingInputs'], ['node-1/node.log'])
        self.assertEqual(result['requests'][0]['events'], [])
        self.node.write_text(producer('read')+producer('funding_checked')+producer('network_check_error', bucket=1))
        counts = report(self.runtime)['requests'][0]['phaseCounts']
        self.assertEqual(counts['network_check_error'], 1)
        for phase in ('class_lost', 'network_lost', 'draw_won', 'submitted'):
            self.assertEqual(counts[phase], 0)

    def test_logs_only_follow_configured_producer(self):
        self.sources.rmdir()
        manifest = self.start.parent/'manifest.json'
        manifest.write_text(json.dumps(dict(json.loads(manifest.read_bytes()), sourceProducer=4)))
        self.stdout.write_text(publication())
        self.node.write_text(producer('network_lost', bucket=1))
        node = self.runtime.parent/'node-5/node.log'
        node.parent.mkdir()
        node.write_text(producer('read'))
        result = report(self.runtime)
        self.assertEqual(result['missingInputs'], ['producer-requests'])
        row, = result['requests']
        self.assertIsNone(row['installedContract'])
        self.assertEqual([event['phase'] for event in row['events']], ['read'])

    def test_reject_cross_session_ambiguous_and_indirect_evidence(self):
        self.install(genesis='99'*64)
        with self.assertRaises(ValueError):
            report(self.runtime)
        path = self.install()
        for text in (publication(reservation='99'*64), publication()+publication()):
            self.stdout.write_text(text)
            with self.assertRaises(ValueError):
                report(self.runtime)
        self.stdout.write_text(publication())
        self.node.symlink_to(path)
        with self.assertRaises(ValueError):
            report(self.runtime)

    def test_changed_worker_or_conflicting_publication_fails_closed(self):
        self.stdout.write_text(publication())
        start = json.loads(self.start.read_bytes())
        self.start.write_text(json.dumps(dict(start, sourceCommit='f'*40)))
        with self.assertRaisesRegex(ValueError, 'follower differs'):
            report(self.runtime)
        self.start.write_text(json.dumps(start))
        self.stdout.write_text(publication().replace('{', '{"claim": "invalid", '))
        with self.assertRaisesRegex(ValueError, 'duplicate JSON field'):
            report(self.runtime)

"""Synthetic G1 cases. Never run a miner, sign or open live records."""
from copy import deepcopy
from hashlib import blake2b
import os
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
import unittest

from t13_g14_readback import FRAME, check_rows, elected, journal, render, retained


def fixture():
    def segment(tokens):
        return struct.pack('<I', len(tokens)) + b''.join(struct.pack('<I', t) for t in tokens)

    frame = bytes(64) + b''.join(map(segment, ([70], range(16), [71], [72])))
    attempt = bytes([0xAF])*32
    inputs = [70] + [10, 15]*32 + [71, 11, 72]
    geometry = dict(frameTokens=67, jobTokenIds=[11], maxLeaves=70, decodeLimit=2,
                    descriptor=blake2b(frame, key=FRAME).hexdigest())
    claim, reviewer, close, duty, block = [bytes([i])*64 for i in range(1, 6)]
    common = dict(close=close.hex(), decodeLimit=2, descriptor=geometry['descriptor'],
                  attempt=attempt.hex(), inputTokens=inputs, eos=2)
    header = dict(common, slot=0)
    panel = dict(common, actor=reviewer.hex(), original=block.hex(), duty=duty.hex(), claim=claim.hex())
    counts = [len(inputs), 2, 64, len(inputs)+2]
    roots = [bytes([t])*64 for t in range(6, 10)]
    ticket = bytes([42])*32
    body = dict(counts=counts, roots=[s.hex() for s in roots], ticket=list(ticket))
    traces = [dict(position=i, tiles=20800, tileOffset=i*3502208, token=token, root='ab'*64)
              for i, token in enumerate(inputs+[8])]
    trailer = dict(answer=[8, 2], body=body, claim=claim.hex())
    rows = [header, *traces, trailer]
    replay = [panel, *traces, trailer]
    original = b'TB1ORG01'+struct.pack('<4Q', *counts)+b''.join(roots)+ticket
    reference = b'MOE2REF2'+claim+attempt+close
    lot = b'G14LOT01'+bytes(128)+claim+block+bytes(192)+duty+reviewer
    return [deepcopy(s) for s in (rows, rows, replay, replay)], dict(
        geometry=geometry, frame=frame, original=original, reference=reference,
        lot=lot, close=close.hex(), claim=claim.hex(), reviewer=reviewer.hex())


class TraceReview(unittest.TestCase):
    def test_contract_and_pair(self):
        records, terms = fixture()
        self.assertEqual(check_rows(*records, **terms), dict(positions=69, tiles=1435200, roots=4, answers=2))

    def test_changed_streams(self):
        for field in ('actor', 'answer', 'root', 'missing', 'duplicate', 'float', 'offset', 'mirror'):
            records, terms = fixture()
            if field == 'actor':
                for stream in records[2:]:
                    stream[0]['actor'] = 'ff'*64
            elif field == 'answer':
                records[2][-1]['answer'].reverse()
            elif field == 'root':
                records[2][-1]['body']['roots'].reverse()
            elif field == 'missing':
                for stream in records:
                    stream.pop(2)
            elif field == 'mirror':
                records[1][1]['token'] += 1
            else:
                key, wrong = {'duplicate': ('position', 0), 'float': ('tiles', 20800.0),
                              'offset': ('tileOffset', 0)}[field]
                for stream in records:
                    stream[2][key] = wrong
            with self.subTest(field=field), self.assertRaises(ValueError):
                check_rows(*records, **terms)

    def test_consistent_but_wrong_streams(self):
        for field in ('attempt', 'ticket', 'counts', 'input', 'job', 'frame'):
            records, terms = fixture()
            if field == 'attempt':
                for stream in records:
                    stream[0]['attempt'] = '00'*32
            elif field == 'ticket':
                terms['original'] = terms['original'][:-32] + bytes([128]) + bytes(31)
                for stream in records:
                    stream[-1]['body']['ticket'] = list(terms['original'][-32:])
            elif field == 'counts':
                for stream in records:
                    stream[-1]['body']['counts'][0] += 1
            elif field == 'input':
                for stream in records:
                    stream[0]['inputTokens'][1] += 1
                    stream[2]['token'] += 1
            elif field == 'job':
                terms['geometry']['jobTokenIds'] = [99]
            else:
                terms['frame'] += bytes(4)
            with self.subTest(field=field), self.assertRaises(ValueError):
                check_rows(*records, **terms)

    def test_common_extra_header_and_partial_trailer(self):
        for bad in ('duplicate', 'missing', 'extra'):
            records, terms = fixture()
            for stream in records:
                if bad == 'duplicate':
                    stream.insert(1, stream[0])
                elif bad == 'missing':
                    stream.pop()
                else:
                    stream.append(stream[-1])
            with self.subTest(change=bad), self.assertRaises(ValueError):
                check_rows(*records, **terms)

    def test_parser_does_not_skip_incomplete_or_duplicate_records(self):
        for raw in (b'{}', b'{}\n\n', b'{"position":0,"position":1}\n', b'{}\n{\n'):
            with self.assertRaises(ValueError):
                journal(raw)
        _, terms = fixture()
        for bad in (b'', terms['frame'][:-1], bytes(64)+bytes([255])*4):
            with self.assertRaises(ValueError):
                render(bad, bytes(32), [11])

    def test_nonproducer_seat_and_assignment(self):
        signers = [dict(bond=dict(index=i), actor=str(i)) for i in range(1, 4)]
        results = {i: dict(actor=str(i), claim='claim', assignment='a',
                           outcome='g14_approved' if i == 3 else 'seat_not_selected') for i in range(1, 4)}
        self.assertEqual(elected(results, signers, 'claim', 'a', 'p')['actor'], '3')
        for assignment, producer in [('b', 'p'), ('a', '3')]:
            with self.assertRaises(ValueError):
                elected(results, signers, 'claim', assignment, producer)
        for change in ('actor', 'bond', 'role'):
            altered = deepcopy(signers)
            if change == 'actor':
                altered[0]['actor'] = '2'
            elif change == 'bond':
                altered[0]['bond']['index'] = True
            else:
                altered[1]['actor'] = 'other'
            with self.subTest(change=change), self.assertRaises(ValueError):
                elected(results, altered, 'claim', 'a', 'p')
        results[1]['outcome'] = 'g14_approved'
        with self.assertRaises(ValueError):
            elected(results, signers, 'claim', 'a', 'p')

    def test_links_are_restricted_to_the_publication_pair(self):
        with TemporaryDirectory() as tmp:
            directory = Path(tmp).resolve()
            primary = directory/'g14'
            primary.write_bytes(b'{}\n')
            primary.chmod(0o600)
            with self.assertRaises(ValueError):
                retained(primary, linked=True)
            os.link(primary, directory/'approval')
            with self.assertRaises(ValueError):
                retained(primary)
            self.assertEqual(retained(primary, linked=True), retained(directory/'approval', linked=True))
            os.link(primary, directory/'third')
            with self.assertRaises(ValueError):
                retained(primary, linked=True)

from hashlib import sha256
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

from testnet12_tb1_retention import log_position, observation, pressure
from testnet12_tb1_edge_source import check_retention


def warning(quote=9, free=10, pending=19, reserve=8 << 30):
    return (f'2026-12-25 09:49:17.088+09:00 [WARN ] [palw-producer] holding before inference: class={"fa"*64} '
            f'retention_quote={quote}: retention volume insufficient: free={free} '
            f'pending_including_attempt={pending} reserve={reserve}\n').encode()


class Pressure(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.log = self.root/'node-1.log'
        self.log.touch(mode=0o600)

    def test_shortfall_uses_inclusive_pending_once(self):
        reserve = (1 << 64)-20
        line = warning(free=(1 << 64)-2,reserve=reserve)
        self.assertEqual(pressure(line)['missingBytes'],1)
        self.assertIsNone(pressure(warning(free=(1 << 64)-1,reserve=reserve)))
        self.assertIsNone(pressure(warning(reserve=reserve+1)))
        self.assertEqual(pressure(warning(free=0))['missingBytes'],(8 << 30)+19)

    def test_exact_native_format_only(self):
        line = warning()
        for bad in (warning('09'),warning(0),warning(pending=8),warning(free=-1),warning(reserve=1),
                    warning(free=1 << 64),warning(pending='0'*1000),line+line,line[:-1],line[:-1]+b' /path\n',
                    b'foreign '+line,line.replace(b'[WARN ]',b'[DEBUG]'),line.replace(b'fa',b'XX')):
            self.assertIsNone(pressure(bad))

    def test_only_new_lines_without_raw_data(self):
        self.log.write_bytes(warning(free=0))
        start = log_position(self.log)
        data = b'local /hidden\n'+warning()+warning(pending=20)
        with self.log.open('ab') as stream:
            stream.write(data)
        row = observation(self.log,start)
        self.assertEqual(row['coverage'],'complete')
        self.assertEqual(row['sha256'],sha256(data).hexdigest())
        self.assertEqual(row['reservationWarnings'],2)
        self.assertEqual(row['peak']['offset'],start.st_size+len(data)-len(warning(pending=20)))
        self.assertEqual(row['peak']['missingBytes'],(8 << 30)+10)
        self.assertFalse(row['jobAttributed'] or row['qualification'])
        self.assertNotIn('/hidden',str(row))
        self.assertNotIn('fa'*64,str(row))

    def test_stopping_line_never_counts_as_live_pressure(self):
        self.log.write_bytes(warning().replace(b'[WARN ]',b'[INFO ]'))
        row = observation(self.log)
        self.assertEqual((row['coverage'],row['reservationWarnings'],row['stoppingLines']),('complete',0,1))
        self.assertIsNone(row['peak'])

    def test_partial_and_long_records_are_not_evidence(self):
        self.log.write_bytes(b'earlier')
        start = log_position(self.log)
        with self.log.open('ab') as stream:
            stream.write(warning()+b'x'*4096+warning()+warning()+warning(pending=8)+warning()[:-1])
        row = observation(self.log,start)
        self.assertEqual(row['coverage'],'partial')
        self.assertEqual(row['reservationWarnings'],1)
        self.assertEqual(row['rejectedLines'],4)

    def test_missing_replaced_shrunk_or_oversized(self):
        self.log.write_bytes(warning())
        start = log_position(self.log)
        self.log.rename(self.root/'old')
        self.assertEqual(observation(self.log,start)['coverage'],'unavailable')
        self.log.write_bytes(warning()*2)
        self.assertEqual(observation(self.log,start)['coverage'],'changed')
        start = log_position(self.log)
        self.log.write_bytes(warning())
        self.assertEqual(observation(self.log,start)['coverage'],'changed')
        with self.log.open('ab') as stream:
            stream.truncate(start.st_size+(16 << 20)+1)
        self.assertEqual(observation(self.log,start)['coverage'],'oversize')

    def test_hard_link_and_redirect(self):
        os.link(self.log,self.root/'alias')
        self.assertEqual(observation(self.log)['coverage'],'unavailable')
        self.log.unlink()
        self.log.symlink_to(self.root/'alias')
        self.assertEqual(observation(self.log)['coverage'],'unavailable')

    def test_persist_before_refusal_without_overwrite(self):
        record = self.root/'retention-room.json'
        volume = SimpleNamespace(f_blocks=100 << 30, f_frsize=1, f_bavail=(8 << 30)+9_770_921)
        with patch('testnet12_tb1_edge_source.os.statvfs',return_value=volume):
            with self.assertRaisesRegex(ValueError,'hold before inference'):
                check_retention(self.root,record=record)
            room = json.loads(record.read_bytes())
            self.assertEqual(room['missingBytes'],1)
            self.assertFalse(room['signingAuthorized'])
            volume.f_bavail += 1
            self.assertEqual(check_retention(self.root)['missingBytes'],0)
            with self.assertRaises((FileExistsError,ValueError)):
                check_retention(self.root,record=record)
            self.assertEqual(json.loads(record.read_bytes()),room)

"""Exercise the T12 seat overlay script on a temporary layout with synthetic unit properties."""
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


class StoppedSeat(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.root = self.tmp / 'rollout'
        self.network = self.root / 'active/misaka-testnet-12'
        meta = self.network / 'datadir/meta'
        meta.mkdir(parents=True)
        (meta / 'CURRENT').write_text('pointer')
        (meta / 'LOCK').touch()
        (self.network / 'state').write_text('seat')
        self.ledger = self.tmp / 'ledger'
        self.ledger.mkdir()
        self.backups = self.tmp / 'backups'
        self.helper = self.root / 'copy_host_ledger.py'
        self.helper.write_text("""import sys,shutil
shutil.copytree(sys.argv[1],sys.argv[2])
""")
        self.script = (Path(__file__).resolve().parents[1] / 'testnet12_stopped_seat_backup.sh').read_text()
        (self.tmp / 'boot').write_bytes(b'fixture-boot')
        self.script = self.script.replace('/proc/sys/kernel/random/boot_id', str(self.tmp / 'boot'))
        self.script = (self.script.replace('/root/bmr1-rollout-e4da2f2-20261202', str(self.root))
                       .replace('/root/palw-update-2b67d21d6.prep', str(self.backups))
                       .replace('/root/palw-update-7ad4e4638.prep', str(self.tmp / 'ordinary'))
                       .replace('/root/palw-node-candidate-7ad4e4638', str(self.tmp))
                       .replace('/run/misaka-palw', str(self.ledger))
                       .replace('a06ff785065856f9096594dc5683b0293b53991a30150d051a279a5bbdf1c942',
                                hashlib.sha256(self.helper.read_bytes()).hexdigest()))
        self.assertNotIn('/root/', self.script)
        self.assertNotIn('/run/misaka-palw', self.script)
        for name, text in {
            'systemctl': '''case "$1:$4" in
cat:*) echo fixture ;;
show:LoadState) echo loaded ;;
show:ActiveState) echo inactive ;;
show:MainPID|show:ExecMainStatus) echo 0 ;;
show:Result) echo success ;;
show:ExecStart) echo "path=$FIXTURE/launcher" ;;
show:InactiveEnterTimestampMonotonic)
  if [[ -d "$FIXTURE/backups" ]]; then echo "$SECOND"; else echo 1; fi ;;
*) exit 2 ;;
esac''',
            'launcher': 'exit 99',
            'fuser': 'exit 1',
        }.items():
            path = self.tmp / name
            path.write_text('#!/bin/bash\n' + text + '\n')
            path.chmod(0o700)
        if os.uname().sysname != 'Linux':
            self.script = self.script.replace('-aHAX --numeric-ids', '-aH')

    def invoke(self, unit='misaka-t12-node0.service', second='1', source=None):
        env = dict(os.environ, FIXTURE=str(self.tmp), SECOND=second, PATH=str(self.tmp)+':'+os.environ['PATH'])
        return subprocess.run(['bash', '-s', '--', unit] + ([] if source is None else [source]), input=self.script, text=True, capture_output=True,
                              env=env, timeout=15)

    def test_ordinary_only_from_current_launcher(self):
        unit = 'kaspad-t12.service'
        self.assertNotEqual(self.invoke(unit, source='other').returncode, 0)
        self.assertNotEqual(self.invoke(unit, source='7ad4e4638').returncode, 0)
        cmd = self.tmp/'systemctl'
        cmd.write_text(cmd.read_text().replace('path=$FIXTURE/launcher', 'path=$FIXTURE/start-candidate'))
        (self.tmp/'launcher').rename(self.tmp/'start-candidate')
        result = self.invoke(unit, source='7ad4e4638')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(Path(result.stdout.splitlines()[0]).parent, self.tmp/'ordinary')

    def test_relay_without_ledger(self):
        result = self.invoke('kaspad-t12.service')
        self.assertEqual(result.returncode, 0, result.stderr)
        dest = Path(result.stdout.splitlines()[0])
        self.assertEqual((dest/'ledger-state').read_text().strip(), 'absent')
        self.assertFalse((dest/'network/datadir').exists())
        self.assertEqual((dest/'network/state').read_text(), 'seat')

    def test_ledger_and_epoch(self):
        self.assertNotEqual(self.invoke().returncode, 0)
        (self.ledger/'host-ledger-v1').write_text('data')
        self.assertNotEqual(self.invoke().returncode, 0)
        (self.ledger/'host-ledger-v1.lock').touch()
        self.assertNotEqual(self.invoke(second='2').returncode, 0)
        self.assertFalse(list(self.backups.glob('*/seat-overlay-verified')))
        result = self.invoke()
        self.assertEqual(result.returncode, 0, result.stderr)
        dest = Path(result.stdout.splitlines()[0])
        self.assertEqual((dest/'host-ledger/host-ledger-v1').read_text(), 'data')
        self.assertEqual((dest/'stopped-since').read_text().strip(), '1')
        self.helper.write_text('exit(0)')
        self.assertNotEqual(self.invoke().returncode, 0)

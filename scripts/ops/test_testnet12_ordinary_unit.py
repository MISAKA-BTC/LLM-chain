import unittest
from unittest.mock import patch
from hashlib import sha256

import testnet12_ordinary_unit as unit


class CutoverUnit(unittest.TestCase):
    def fixture(self, name, mode):
        base = b'[Service]\nExecStart=/old\n'
        launcher = unit.LAUNCHERS[mode]
        fragment = unit.ROOT / name
        override = f"{fragment}.d/{'z'*81}-ordinary-7ad4e4638.conf"
        props = dict(LoadState='loaded', NeedDaemonReload='no', FragmentPath=str(fragment),
                     DropInPaths=f"{fragment}.d/{'z'*80}-prior.conf",
                     ExecStart=f'{{ path={launcher} ; argv[]={launcher} ; ignore_errors=no ; pid=0 }}')
        data = base
        if mode != 'original':
            props['DropInPaths'] += ' ' + override
            data += f'\n# {override}\n[Service]\nExecStart=\nExecStart={launcher}\n'.encode()
        return name, mode, sha256(base).hexdigest(), props, data

    def test_all_paths(self):
        for name in unit.launch.TEMPLATES:
            for mode in unit.LAUNCHERS:
                self.assertEqual(unit.check(*self.fixture(name, mode))['mode'], mode)

    def test_drift(self):
        name, mode, pin, props, data = self.fixture(unit.launch.IBM, 'candidate')
        for change in [dict(NeedDaemonReload='yes'), dict(LoadState='error'), dict(FragmentPath='/tmp/unit'),
                       dict(DropInPaths=props['DropInPaths']+' /run/last.conf'),
                       dict(ExecStart=props['ExecStart']+' { path=/other }'),
                       dict(ExecStart=props['ExecStart'].replace(' ; ignore', ' --yes ; ignore'))]:
            with self.assertRaises(ValueError):
                unit.check(name, mode, pin, dict(props, **change), data)
        for raw in (b'altered'+data, data+b'Restart=always\n', data.replace(b'ExecStart=\n', b'')):
            with self.assertRaises(ValueError):
                unit.check(name, mode, pin, props, raw)

    def test_changed_during_read(self):
        name, mode, pin, props, data = self.fixture(unit.launch.RELAY, 'original')
        raw = '\n'.join(f'{k}={v}' for k, v in props.items())
        for answers in [[raw, data, raw, data+b' '], [raw, data, raw+' ']]:
            with patch.object(unit.subprocess, 'check_output', side_effect=answers), self.assertRaises(ValueError):
                unit.observe(name, mode, pin)

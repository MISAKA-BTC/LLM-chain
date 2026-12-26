"""Synthetic effective units and drop-ins, with no live systemd commands."""
from hashlib import sha256
import unittest
from unittest.mock import patch

import testnet12_mad2_unit as service


class EffectiveUnit(unittest.TestCase):
    def fixture(self, unit, integrated):
        root = service.ordinary.ROOT
        directory = root / (unit + ".d")
        old = service.ordinary.LAUNCHERS["candidate"]
        start = service.START if integrated else old
        paths = [str(directory / service.ordinary.OVERRIDE)]
        data = (f"# {root/unit}\n[Unit]\nDescription=fixture\n\n# {paths[0]}\n"
                f"[Service]\nExecStart=\nExecStart={old}\n").encode()
        self.enterContext(patch.dict(service.PINS, {unit: (sha256(data).hexdigest(), "unused")}))
        if integrated:
            paths.append(str(directory / service.OVERRIDE))
            data += f"\n# {paths[-1]}\n".encode() + service.BODY
        props = dict(LoadState="loaded", NeedDaemonReload="no", FragmentPath=str(root/unit),
                     DropInPaths=" ".join(paths), MainPID="21", NRestarts="0", InvocationID="a"*32,
                     ExecStart=f"{{ path={start} ; argv[]={start} ; ignore_errors=no ; }}")
        return props, data

    def test_all_units_both_states(self):
        for unit in tuple(service.PINS):
            for integrated in (False, True):
                props, data = self.fixture(unit, integrated)
                result = service.check(unit, props, data, integrated=integrated)
                self.assertFalse(result["deploymentAuthorized"])
                self.assertEqual(result["effectiveSha256"], sha256(data).hexdigest())
                self.assertRaises(ValueError, service.check, unit, props, data, integrated=not integrated)

    def test_no_extra_command_reload_or_recovery(self):
        unit = service.ordinary.launch.IBM
        props, data = self.fixture(unit, True)
        cmd = props["ExecStart"]
        for change in (dict(ExecStart=cmd.replace(" ; ignore_errors", " arg ; ignore_errors")),
                       dict(ExecStart=cmd+cmd), dict(ExecStart=cmd.replace("start-mad2", "recover-v8")),
                       dict(NeedDaemonReload="yes"), dict(DropInPaths=props["DropInPaths"].split()[1]),
                       dict(DropInPaths=props["DropInPaths"]+" /tmp/new.conf")):
            self.assertRaises(ValueError, service.check, unit, props | change, data, integrated=True)

    def test_no_changed_base_or_override(self):
        unit = service.ordinary.launch.RELAY
        props, data = self.fixture(unit, True)
        for changed in (data+b"\n", data.replace(b"fixture", b"other"), data.replace(b"start-mad2", b"other")):
            self.assertRaises(ValueError, service.check, unit, props, changed, integrated=True)

    def test_change_during_read(self):
        unit = service.ordinary.launch.IBM
        props, data = self.fixture(unit, True)

        def raw(**extra):
            return "".join(f"{key}={val}\n" for key, val in (props | extra).items())

        for tail in ((data, raw(InvocationID="b"*32)), (data, raw(MainPID="22")), (b"other",)):
            with patch.object(service.subprocess, "check_output", side_effect=[raw(), data, *tail]):
                self.assertRaisesRegex(ValueError, "changed during", service.observe, unit, integrated=True)

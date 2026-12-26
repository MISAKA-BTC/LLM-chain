from unittest import TestCase
from unittest.mock import patch

import testnet12_mad2_stop_reconcile as rec


class Reconcile(TestCase):
    def setUp(self):
        self.a, self.b, self.c, self.d = rec.service.PINS
        self.checked, self.confirmed, self.readings = {}, {}, {}
        for i, u in enumerate(rec.service.PINS):
            gen = dict(bootSha256=str(i+1)*64, activeSince=10, execSince=9)
            self.checked[u] = dict(unit=u, generation=gen, binding=u, token="token-"+u)
            row = dict(unit=u, generation=gen.copy(), startAuthorized=False)
            if i < 2:
                row.update(status="stopped", stoppedSince="80")
                if not i:
                    self.confirmed[u] = dict(unit=u, receipt="receipt", token="token-"+u,
                                             bootSha256=gen["bootSha256"], stoppedSince="80")
            else:
                row.update(status="running", binding=u)
            self.readings[u] = row

    def check(self):
        return rec.reconcile(self.checked, self.confirmed, self.readings, "receipt")

    def test_missing_reply_never_counts_as_confirmed(self):
        self.assertEqual(self.check(), dict(stopped=[self.a], stoppedWithoutReply=[self.b],
                         running=sorted([self.c, self.d]), retryAllowed=False,
                         startAuthorized=False, deploymentAuthorized=False))

    def test_reboot_restart_and_other_receipt(self):
        for change in (dict(activeSince=12), dict(bootSha256="f"*64), dict(execSince=11)):
            with patch.dict(self.readings[self.b]["generation"], change):
                self.assertRaisesRegex(ValueError, "generation", self.check)
        for change in (dict(receipt="prior"), dict(token="other"), dict(stoppedSince="81")):
            with patch.dict(self.confirmed[self.a], change):
                self.assertRaisesRegex(ValueError, "receipt", self.check)

    def test_different_peer_and_missing_host(self):
        with patch.dict(self.readings[self.d], binding=self.c):
            self.assertRaisesRegex(ValueError, "running", self.check)
        del self.readings[self.c]
        self.assertRaisesRegex(ValueError, "incomplete", self.check)

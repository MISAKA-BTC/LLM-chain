"""Exercise desktop POST routing without a listener, node or wallet."""
from pathlib import Path
import runpy
import unittest
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[1]
WEB = runpy.run_path(str(ROOT / "scripts/misaka-desktop-web.py"))


class RetirementTest(unittest.TestCase):
    def test_no_dispatch_for_retired_actions(self):
        post = WEB["Handler"].do_POST
        with patch.dict(post.__globals__, run_script=Mock(side_effect=AssertionError)):
            for path, code in [
                ("/api/validator/bond?amount=10MSK", 410),
                ("/api/validator/service/apply", 410),
                ("/api/run?cmd=bond", 400),
                ("/api/run?cmd=auto-validator", 400),
                ("/api/run?cmd=validator-start", 400),
            ]:
                with self.subTest(path=path):
                    handler = Mock(path=path)
                    handler.require_token.return_value = True
                    post(handler)
                    response, status = handler.send_json.call_args.args
                    self.assertFalse(response["ok"])
                    self.assertEqual(status, code)
                    handler.server.job.start.assert_not_called()

    def test_recovery_controls_remain(self):
        for cmd in ("keygen", "balance", "validator-stop", "stop-all"):
            self.assertEqual(WEB["COMMANDS"][cmd], [cmd])
        setup = (ROOT / "ui/setup.html").read_text()
        for endpoint in ("status", "chain-status", "balance", "logs"):
            self.assertIn("/api/validator/" + endpoint, setup)
        for action in ("autoValidatorJoin", "/api/validator/bond", "/api/validator/service/apply"):
            self.assertNotIn(action, setup)

    def test_retired_guidance_absent_in_both_languages_and_static_markup(self):
        for page in ("setup", "dashboard", "learn"):
            with self.subTest(page=page):
                source = (ROOT / f"ui/{page}.html").read_text()
                self.assertNotRegex(
                    source,
                    r"(?i)自動でvalidator参加|validator準備|validator参加する|Bond作成|validator開始"
                    r"|auto validator|validator setup|start (?:the )?validator|bond submission"
                    r"|bond creation|create (?:the |a )?bond|after bond|prepare mature UTXOs for bond",
                )
                self.assertIn("旧", source)
                self.assertIn("legacy", source.lower())

    def test_dashboard_health_is_independent_of_legacy_participation(self):
        source = (ROOT / "ui/dashboard.html").read_text()
        health = source.split("function renderImpact(", 1)[1].split("setPill('overallPill'", 1)[0]
        self.assertIn("const ok = syncState.code === 'synced' && p2p.listening;", health)
        self.assertNotIn("attestation.success", health)
        self.assertNotIn("v.serviceState", health)


if __name__ == "__main__":
    unittest.main()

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


if __name__ == "__main__":
    unittest.main()

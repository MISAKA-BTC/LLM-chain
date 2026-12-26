import io
import sqlite3
from contextlib import closing
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import agent_graph as graph


class ReviewTest(unittest.TestCase):
    def test_model_output_is_not_capped_by_the_client(self):
        with patch.object(graph.subprocess, "check_output", return_value=b"mock"), \
                patch.object(graph.urllib.request, "build_opener") as build:
            opener = build.return_value
            opener.open.return_value.__enter__.return_value = io.BytesIO(b'{"status":"completed"}')
            graph.request_review("implement", "sample")
            body = graph.json.loads(opener.open.call_args.args[0].data)
            self.assertEqual(body, dict(model="gpt-6.3-astra", input="sample", store=False,
                                        service_tier="default", reasoning=dict(effort="xhigh")))
            self.assertGreaterEqual(graph.RESERVE, 13000 * 10 + 128000 * 40)

    def test_incomplete_review_reports_usage_and_is_not_retried(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(graph, "STATE", Path(folder)), \
                patch.object(graph, "request_review") as api, patch("sys.stderr", new_callable=io.StringIO) as err:
            (Path(folder) / "budget.json").write_text(graph.json.dumps(
                dict(monthly_cents=1600, monthly_calls=3, verified_cents=1600, grants={"2099-01-01": 1600})))
            api.return_value = dict(status="incomplete", incomplete_details={"reason": "max_output_tokens"},
                                    usage=dict(input_tokens=335, output_tokens=1000, output_tokens_details=dict(reasoning_tokens=650)))
            with self.assertRaisesRegex(graph.ReviewIncomplete, "出力上限"):
                graph.review("consensus", "digest", "sample")
            self.assertIn("計 1335 トークン", err.getvalue())
            self.assertIn("うち推論 650", err.getvalue())
            self.assertIn("$0.042680", err.getvalue())
            with closing(sqlite3.connect(Path(folder) / "usage.sqlite")) as db, db:
                self.assertEqual(db.execute("SELECT input_tokens, output_tokens, charged FROM calls").fetchone(),
                                 (335, 1000, 42680))
                self.assertEqual(db.execute("SELECT effort,status,reasoning_tokens FROM call_details").fetchone(),
                                 ("xhigh", "incomplete", 650))
            with self.assertRaisesRegex(ValueError, "duplicate"):
                graph.review("consensus", "digest", "sample")
            api.assert_called_once()

    def test_limits(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(graph, "STATE", Path(folder)), patch.object(graph, "request_review") as api:
            config = Path(folder) / "budget.json"
            config.write_text('{"monthly_cents":0,"monthly_calls":2}')
            with self.assertRaises(ValueError):
                graph.review("rfc", "digest", "sample")
            api.assert_not_called()
            with patch.object(graph, "json", wraps=graph.json) as codec:
                codec.loads.return_value = dict(monthly_cents=36000, monthly_calls=36000,
                                               verified_cents=36000, grants={"2000-01-01": 36000})
                with self.assertRaises(ValueError):
                    graph.review("rfc", "digest", "sample")
                api.assert_not_called()
            def configure(cents, credit=1600):
                config.write_text(graph.json.dumps(dict(monthly_cents=cents, monthly_calls=2,
                                                        verified_cents=credit, grants={"2099-01-01": 1600})))
            configure(524)
            with self.assertRaises(ValueError):
                graph.review("rfc", "digest", "sample")
            api.assert_not_called()
            configure(525)
            api.return_value = dict(status="completed", usage=dict(input_tokens=10, output_tokens=5),
                                    output=[dict(content=[dict(type="output_text", text="sample")])])
            graph.review("rfc", "digest", "sample")
            with closing(sqlite3.connect(Path(folder) / "usage.sqlite")) as db, db:
                db.execute("UPDATE calls SET month='2000-01'")
                self.assertEqual(db.execute("SELECT estimated FROM calls").fetchone(), (280,))
            with self.assertRaises(ValueError):
                graph.review("rfc", "digest", "sample")
            configure(525, credit=525)
            with self.assertRaisesRegex(ValueError, "budget"):
                graph.review("rfc", "second", "sample")
            configure(525)
            api.side_effect = TimeoutError
            with self.assertRaises(ValueError):
                graph.review("rfc", "digest", "sample")
            with self.assertRaises(TimeoutError):
                graph.review("rfc", "second", "sample")
            with self.assertRaises(ValueError):
                graph.review("rfc", "third", "sample")
            self.assertEqual(api.call_count, 2)

    def test_cost_and_invalid_counters(self):
        usage = dict(input_tokens=1000, output_tokens=400,
                     input_tokens_details=dict(cached_tokens=201, cache_write_tokens=100),
                     output_tokens_details=dict(reasoning_tokens=360))
        self.assertEqual(graph.metering(usage), (1000, 400, 201, 100, 360, 22673))
        for bad in [dict(input_tokens=True), dict(input_tokens=300), dict(output_tokens=359),
                    dict(input_tokens_details=dict(cached_tokens=-1))]:
            with self.assertRaises(ValueError):
                graph.metering(dict(usage, **bad))

    def test_wire_preview_binds_model_and_reasoning(self):
        import hashlib
        from contextlib import redirect_stdout
        for stage in graph.STAGES:
            with tempfile.TemporaryDirectory() as folder:
                path = Path(folder) / "task"
                path.write_text("sample")
                args = ["agent_graph.py", stage, str(path)]
                with patch.object(graph.sys, "argv", args), redirect_stdout(io.StringIO()) as preview:
                    graph.main()
                _, wire, digest = preview.getvalue().splitlines()
                self.assertEqual(hashlib.sha256(wire.encode()).hexdigest(), digest)
                body = graph.json.loads(wire)
                self.assertEqual(body["reasoning"]["effort"], "xhigh" if stage in ("implement","consensus") else "high")
                self.assertNotIn("max_output_tokens", body)
                with patch.object(graph, "review") as review, patch.object(graph.sys, "argv", args+[
                        "--send-approved-sha256",digest]), redirect_stdout(io.StringIO()):
                    graph.main()
                    review.assert_called_once_with(stage,digest,body["input"])

    def test_delegation_stages_are_separate_and_stateless(self):
        from contextlib import redirect_stdout
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "case"
            path.write_text("public example")
            digests = set()
            for stage, label in [("investigate", "Investigate"), ("review", "Review only"),
                                 ("implement", "Write concrete"), ("tests", "Write runnable")]:
                args = ["agent_graph.py", stage, str(path)]
                with patch.object(graph.sys, "argv", args), redirect_stdout(io.StringIO()) as preview:
                    graph.main()
                _, wire, digest = preview.getvalue().splitlines()
                body = graph.json.loads(wire)
                self.assertTrue(body["input"].startswith(label))
                self.assertTrue(body["input"].endswith("public example"))
                self.assertIs(body["store"], False)
                for field in ("tools", "previous_response_id", "conversation"):
                    self.assertNotIn(field, body)
                self.assertNotIn(digest, digests)
                digests.add(digest)

    def test_old_ledger_preserved_and_empty_text_is_metered(self):
        import hashlib
        with tempfile.TemporaryDirectory() as folder, patch.object(graph, "STATE", Path(folder)), \
                patch.object(graph, "request_review") as api, patch("sys.stderr", new_callable=io.StringIO):
            (Path(folder) / "budget.json").write_text(graph.json.dumps(
                dict(monthly_cents=1200, monthly_calls=5, verified_cents=1200, grants={"2099-01-01": 1200})))
            with closing(sqlite3.connect(Path(folder) / "usage.sqlite")) as db, db:
                db.execute("CREATE TABLE calls(month,stage,digest,model,charged,input_tokens,output_tokens,estimated)")
                db.execute("INSERT INTO calls VALUES('2026-01','rfc',?,'gpt-4.1-mini',2,1,1,2)",
                           (hashlib.sha256(b"old").hexdigest(),))
            with self.assertRaisesRegex(ValueError, "duplicate"):
                graph.review("rfc", "new-request-id", "old")
            api.assert_not_called()
            api.return_value = dict(status="completed", usage=dict(input_tokens=103, output_tokens=55),
                                    output=[dict(type="reasoning")])
            with self.assertRaisesRegex(graph.ReviewIncomplete, "空"):
                graph.review("implement", "digest", "new task")
            with closing(sqlite3.connect(Path(folder) / "usage.sqlite")) as db:
                self.assertEqual(db.execute("select status from call_details").fetchone(), ("empty",))
                self.assertEqual(db.execute("select charged from calls order by rowid").fetchall(), [(2,), (3024,)])

    def test_unsent_release_malformed_charge_timeout_hold(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(graph, "STATE", Path(folder)), \
                patch("sys.stderr", new_callable=io.StringIO):
            (Path(folder) / "budget.json").write_text(graph.json.dumps(
                dict(monthly_cents=1400, monthly_calls=3, verified_cents=1400, grants={"2099-01-01": 1400})))
            with patch.object(graph.subprocess, "check_output", side_effect=OSError), \
                    self.assertRaises(graph.NotSent):
                graph.review("tests", "digest", "fixture")
            with patch.object(graph, "request_review", return_value=dict(
                    status="completed", usage=dict(input_tokens=100, output_tokens=2))), \
                    self.assertRaisesRegex(graph.ReviewIncomplete, "形式"):
                graph.review("tests", "digest", "fixture")
            with patch.object(graph, "request_review", side_effect=TimeoutError), self.assertRaises(TimeoutError):
                graph.review("tests", "new", "other")
            with closing(sqlite3.connect(Path(folder) / "usage.sqlite")) as db:
                self.assertEqual(db.execute("select status,charged from calls join call_details using(digest) "
                                            "order by calls.rowid").fetchall(),
                                 [("malformed", 880), ("reserved", graph.RESERVE)])
            self.assertIsNone(graph.NoRedirect().redirect_request(None, None, 302, "", {}, "https://example.org"))

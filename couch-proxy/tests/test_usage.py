"""Offline checks for the isolated Python entry point used by the service managers."""

import datetime
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest


PROXY = Path(__file__).resolve().parents[1] / "proxy" / "advisor_proxy.py"


class UsageTest(unittest.TestCase):
    def test_stream_waits_for_message_stop_and_separates_advisor_tokens(self):
        usage = runpy.run_path(str(PROXY))["Usage"]()
        usage.event({"type": "message_start", "message": {"usage": {"input_tokens": 20}}}, 0)
        usage.event({"type": "message_delta", "usage": {"output_tokens": 1}}, 1)
        usage.event({"type": "message_delta", "usage": {
            "output_tokens": 5,
            "iterations": [{"type": "advisor_message", "input_tokens": 11, "output_tokens": 3}],
        }}, 2)
        self.assertFalse(usage.fields()["usage_final"])
        usage.event({"type": "message_stop"}, 3)
        fields = usage.fields()
        self.assertTrue(fields["usage_final"])
        self.assertEqual(fields["executor_tokens"]["input_tokens"], 20)
        self.assertEqual(fields["executor_tokens"]["output_tokens"], 5)
        self.assertEqual(fields["advisor_tokens"]["input_tokens"], 11)

    def test_isolated_stats_counts_rotated_logs_and_omits_incomplete_usage(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "proxy.jsonl"
            today = datetime.date.today().isoformat()
            entry = {"ts": today, "status": 200, "outcome": "ok", "executor_tokens": {"input_tokens": 9}}
            log.write_text(json.dumps(entry) + "\n", encoding="utf-8")
            old = {**entry, "outcome": "client_aborted"}
            log.with_suffix(".jsonl.1").write_text(json.dumps(old) + "\n", encoding="utf-8")
            output = subprocess.check_output(
                [sys.executable, "-I", str(PROXY), "stats", "--days", "1"],
                env={**os.environ, "ADVISOR_PROXY_LOG": str(log)}, cwd=tmp, text=True,
            )
        header, data = output.splitlines()
        row = dict(zip(header.split(), data.split()))
        self.assertEqual((row["period"], row["req"], row["ex_in"], row["unk"], row["broken"]),
                         (today, "2", "9", "1", "1"))


if __name__ == "__main__":
    unittest.main()

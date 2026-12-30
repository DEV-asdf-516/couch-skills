"""Summarize both current and rotated proxy logs."""

import datetime
import glob
import json

TOKEN_COLS = (("in", "input_tokens"), ("out", "output_tokens"), ("cr", "cache_read_input_tokens"),
              ("cw", "cache_creation_input_tokens"))
STATS_COLS = (["req", "att", "ok", "cap", "fail", "trunc"]
              + [f"{who}_{col}" for who in ("ex", "adv") for col, _ in TOKEN_COLS]
              + ["unk", "adv_unk", "http_err", "sse_err", "broken"])


def stats(argv, log_path):
    days = int(argv[argv.index("--days") + 1]) if "--days" in argv else 7
    weekly = "--weekly" in argv
    since = (datetime.date.today() - datetime.timedelta(days=days - 1)).isoformat()
    rows = {}
    for path in sorted(glob.glob(glob.escape(log_path) + "*")):
        with open(path, encoding="utf-8", errors="replace") as f:
            for line in f:
                try:
                    r = json.loads(line)
                except ValueError:
                    continue
                if not isinstance(r, dict) or not isinstance(r.get("ts"), str):
                    continue
                day = r["ts"][:10]
                try:
                    date = datetime.date.fromisoformat(day)
                except ValueError:
                    continue
                if day < since:
                    continue
                if weekly:
                    y, w, _ = date.isocalendar()
                    day = f"{y}-W{w:02d}"
                row = rows.setdefault(day, {c: 0 for c in STATS_COLS})
                row["req"] += 1
                row_attempts = r.get("advisor_attempts", r.get("advisor_calls", 0)) or 0
                row["att"] += row_attempts
                row["ok"] += r.get("advisor_success") or 0
                errors = r.get("advisor_errors") or {}
                row["cap"] += errors.get("max_uses_exceeded", r.get("max_uses_exceeded", 0)) or 0
                row["fail"] += sum(v for k, v in errors.items() if k != "max_uses_exceeded")
                row["trunc"] += r.get("advisor_truncated") or 0
                status = r.get("status")
                # v3 records could carry usage_final=true on a cut stream, so the outcome must agree too.
                usage_final = r.get("outcome") == "ok" and r.get("usage_final", True)
                # Results can arrive in a later request than their server_tool_use, so any advisor block counts.
                advisor_seen = row_attempts or r.get("advisor_success") or errors or r.get("advisor_tokens")
                if not usage_final and status is not None and status < 400:
                    # Partial usage is unknown cost, not a lower bound worth summing.
                    row["unk"] += 1
                    row["adv_unk"] += 1 if advisor_seen else 0
                elif usage_final:
                    ex = r.get("executor_tokens") or {}
                    adv = r.get("advisor_tokens") or {}
                    # A successful advisor call is billed through usage.iterations; without it the cost is unknown.
                    row["adv_unk"] += 1 if (r.get("advisor_success") and not adv) else 0
                    for col, key in TOKEN_COLS:
                        row["ex_" + col] += ex.get(key) or 0
                        row["adv_" + col] += adv.get(key) or 0
                row["http_err"] += 1 if (status is None or status >= 400) else 0
                row["sse_err"] += 1 if (status is not None and status < 400 and r.get("api_error_type")) else 0
                row["broken"] += 1 if r.get("outcome") in ("upstream_stream_broken", "stream_incomplete", "client_aborted") else 0
    print("period      " + " ".join(f"{c:>9}" for c in STATS_COLS))
    for key in sorted(rows):
        print(f"{key:<11} " + " ".join(f"{rows[key][c]:>9}" for c in STATS_COLS))


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser(prog="couch-proxy stats")
    parser.add_argument("log_path", help=argparse.SUPPRESS)
    parser.add_argument("--days", type=int, default=7)
    parser.add_argument("--weekly", action="store_true")
    options = parser.parse_args()
    if not 1 <= options.days <= datetime.date.today().toordinal():
        parser.error("--days must be positive and within the calendar range")
    stats(["--days", str(options.days)] + (["--weekly"] if options.weekly else []), options.log_path)

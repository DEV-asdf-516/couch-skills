"""Local pass-through proxy that caps the advisor server tool.

Serve:  python3 -I advisor_proxy.py
Stats:  python3 -I advisor_proxy.py stats [--days N] [--weekly]
Health: curl -s http://127.0.0.1:$PORT/__advisor_proxy/health

Env:    ADVISOR_MAX_USES (default 1), ADVISOR_MAX_TOKENS (unset = no cap),
        ADVISOR_PROXY_PORT (8787), ADVISOR_UPSTREAM (https://api.anthropic.com),
        ADVISOR_PROXY_LOG (./advisor-proxy.jsonl), ADVISOR_LOG_MAX_BYTES (5 MiB),
        ADVISOR_LOG_KEEP (3), ADVISOR_UPSTREAM_TIMEOUT (600 s)

The advisor definition is rewritten identically on every request: any change
to it mid-conversation is a tools edit that breaks caches and can 400.
The proxy never retries and never falls back to a direct connection.
Only counts, codes and timings are logged.
"""
import datetime
import glob
import http.client
import json
import os
import socket
import ssl
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit

MAX_USES = int(os.environ.get("ADVISOR_MAX_USES", "1"))
MAX_TOKENS = int(os.environ["ADVISOR_MAX_TOKENS"]) if os.environ.get("ADVISOR_MAX_TOKENS") else None
PORT = int(os.environ.get("ADVISOR_PROXY_PORT", "8787"))
UPSTREAM = urlsplit(os.environ.get("ADVISOR_UPSTREAM", "https://api.anthropic.com"))
LOG_PATH = os.environ.get("ADVISOR_PROXY_LOG", os.path.join(os.getcwd(), "advisor-proxy.jsonl"))
LOG_MAX_BYTES = int(os.environ.get("ADVISOR_LOG_MAX_BYTES", str(5 * 1024 * 1024)))
LOG_KEEP = int(os.environ.get("ADVISOR_LOG_KEEP", "3"))
UPSTREAM_TIMEOUT = float(os.environ.get("ADVISOR_UPSTREAM_TIMEOUT", "600"))
JSON_BODY_LIMIT = 4 * 1024 * 1024
HEALTH_PATH = "/__advisor_proxy/health"

SYSTEM_CA = "/etc/ssl/cert.pem"
TLS = ssl.create_default_context(cafile=SYSTEM_CA if os.path.exists(SYSTEM_CA) else None)
HOP_HEADERS = {"connection", "keep-alive", "transfer-encoding", "content-length", "host", "accept-encoding"}
STARTED = time.time()
LOG_LOCK = threading.Lock()
USAGE_FIELDS = ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens")


def rewrite_advisor(body):
    try:
        payload = json.loads(body)
    except ValueError:
        return body, None
    tools = payload.get("tools") if isinstance(payload, dict) else None
    if not isinstance(tools, list):
        return body, None
    advisor = next((t for t in tools if isinstance(t, dict) and str(t.get("type", "")).startswith("advisor_")), None)
    if advisor is None:
        return body, None
    advisor["max_uses"] = MAX_USES
    if MAX_TOKENS is not None:
        advisor["max_tokens"] = MAX_TOKENS
    try:
        out = json.dumps(payload, ensure_ascii=False, separators=(",", ":")).encode()
    except UnicodeEncodeError:
        # A lone surrogate cannot be UTF-8 encoded; \u escapes carry it unchanged.
        out = json.dumps(payload, separators=(",", ":")).encode()
    return out, payload.get("model")


class Usage:
    """Folds Messages API events into one record without keeping the stream."""

    def __init__(self):
        self.usage = None
        self.attempts = 0
        self.success = 0
        self.errors = {}
        self.truncated = 0
        self.error_type = None
        self.advisor_ms = 0
        self.stopped = False
        self.final_usage = False
        self._delta_usage = False
        self._advisor_stop_at = None
        self._advisor_index = None

    def event(self, ev, now):
        kind = ev.get("type")
        if kind == "message_start":
            self.usage = (ev.get("message") or {}).get("usage") or self.usage
        elif kind == "message_delta":
            # message_delta usage is cumulative: replace, never add.
            if ev.get("usage"):
                self.usage = {**(self.usage or {}), **ev["usage"]}
                self._delta_usage = True
        elif kind == "content_block_start":
            self.block((ev.get("content_block") or {}), ev.get("index"), now)
        elif kind == "content_block_stop":
            if self._advisor_index is not None and ev.get("index") == self._advisor_index:
                self._advisor_stop_at = now
                self._advisor_index = None
        elif kind == "message_stop":
            # message_delta can repeat mid-stream; usage is final only once the message stops.
            self.stopped = True
            self.final_usage = self._delta_usage
        elif kind == "error":
            self.error_type = (ev.get("error") or {}).get("type") or "unknown"
            self.stopped = True

    def block(self, block, index, now):
        kind = block.get("type")
        if kind == "server_tool_use" and block.get("name") == "advisor":
            self.attempts += 1
            self._advisor_index = index
        elif kind == "advisor_tool_result":
            content = block.get("content") or {}
            if content.get("type") == "advisor_tool_result_error":
                code = content.get("error_code") or "unknown"
                self.errors[code] = self.errors.get(code, 0) + 1
            else:
                self.success += 1
            if content.get("stop_reason") == "max_tokens":
                self.truncated += 1
            if self._advisor_stop_at is not None:
                self.advisor_ms += int((now - self._advisor_stop_at) * 1000)
                self._advisor_stop_at = None

    def message(self, msg):
        if msg.get("type") == "error":
            self.error_type = (msg.get("error") or {}).get("type") or "unknown"
            return
        for block in msg.get("content") or []:
            if isinstance(block, dict):
                self.block(block, None, 0)
        self.usage = msg.get("usage") or self.usage
        self.final_usage = bool(msg.get("usage"))

    def fields(self):
        usage = self.usage or {}
        executor = {k: usage.get(k) for k in USAGE_FIELDS}
        advisor = {k: 0 for k in USAGE_FIELDS}
        advisor_model = None
        iterations = usage.get("iterations") or []
        for it in iterations:
            if it.get("type") == "advisor_message":
                advisor_model = it.get("model") or advisor_model
                for k in USAGE_FIELDS:
                    advisor[k] += it.get(k) or 0
        return {
            "advisor_attempts": self.attempts,
            "advisor_success": self.success,
            "advisor_errors": self.errors or None,
            "advisor_truncated": self.truncated,
            "advisor_model": advisor_model,
            "advisor_ms": self.advisor_ms if self.attempts else None,
            "executor_tokens": executor if self.usage else None,
            "advisor_tokens": advisor if any(it.get("type") == "advisor_message" for it in iterations) else None,
            "api_error_type": self.error_type,
            "usage_final": self.final_usage,
        }


def rotate_if_needed():
    try:
        if os.path.getsize(LOG_PATH) < LOG_MAX_BYTES:
            return
    except OSError:
        return
    for i in range(LOG_KEEP - 1, 0, -1):
        older = f"{LOG_PATH}.{i}"
        if os.path.exists(older):
            os.replace(older, f"{LOG_PATH}.{i + 1}")
    os.replace(LOG_PATH, f"{LOG_PATH}.1")
    surplus = f"{LOG_PATH}.{LOG_KEEP + 1}"
    if os.path.exists(surplus):
        os.remove(surplus)


def log(record):
    with LOG_LOCK:
        rotate_if_needed()
        fd = os.open(LOG_PATH, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
        if hasattr(os, "fchmod"):  # Windows has no fchmod before Python 3.13.
            os.fchmod(fd, 0o600)
        with os.fdopen(fd, "a", encoding="utf-8") as f:
            f.write(json.dumps(record) + "\n")


class ClientGone(Exception):
    pass


# Windows reports a client hang-up as ConnectionAbortedError, so match every ConnectionError.
CLIENT_GONE_ERRORS = (ConnectionError, socket.timeout)


class Proxy(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _send_json(self, status, obj):
        data = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _write_chunk(self, chunk):
        try:
            self.wfile.write(b"%x\r\n%s\r\n" % (len(chunk), chunk))
            self.wfile.flush()
        except CLIENT_GONE_ERRORS as exc:
            raise ClientGone() from exc

    def _read_body(self):
        if "chunked" not in (self.headers.get("Transfer-Encoding") or "").lower():
            return self.rfile.read(int(self.headers.get("Content-Length") or 0))
        parts = []
        while True:
            size = int(self.rfile.readline().split(b";")[0].strip(), 16)
            if size == 0:
                break
            parts.append(self.rfile.read(size))
            self.rfile.readline()
        while self.rfile.readline() not in (b"\r\n", b"\n", b""):
            pass
        return b"".join(parts)

    def do_GET(self):
        if self.path == HEALTH_PATH:
            self._send_json(200, {"ok": True, "max_uses": MAX_USES, "max_tokens": MAX_TOKENS,
                                  "upstream": UPSTREAM.geturl(), "uptime_s": int(time.time() - STARTED)})
            return
        self._forward()

    def do_POST(self):
        self._forward()

    def _forward(self):
        started = time.monotonic()
        is_messages = self.command == "POST" and self.path.split("?")[0].endswith("/v1/messages")
        record = {"ts": time.strftime("%Y-%m-%dT%H:%M:%S"), "path": self.path.split("?")[0]}
        probe = self.headers.get("X-Couch-Proxy-Probe")
        if probe:
            record["probe"] = probe
        usage = Usage()
        upstream = None
        try:
            try:
                body = self._read_body()
                executor_model = None
                if is_messages:
                    body, executor_model = rewrite_advisor(body)
            except Exception as exc:
                record["outcome"] = "proxy_error"
                record["exception"] = type(exc).__name__
                self.close_connection = True
                self._send_json(502, {"type": "error", "error": {"type": "api_error",
                                      "message": f"advisor proxy: could not prepare request ({type(exc).__name__})"}})
                return
            capped = executor_model is not None
            record.update({"model": executor_model, "capped": capped, "max_uses": MAX_USES if capped else None,
                           "max_tokens": MAX_TOKENS if capped else None})
            if UPSTREAM.scheme == "https":
                upstream = http.client.HTTPSConnection(UPSTREAM.netloc, timeout=UPSTREAM_TIMEOUT, context=TLS)
            else:
                upstream = http.client.HTTPConnection(UPSTREAM.netloc, timeout=UPSTREAM_TIMEOUT)
            headers = {k: v for k, v in self.headers.items() if k.lower() not in HOP_HEADERS and k.lower() != "x-couch-proxy-probe"}
            headers["Accept-Encoding"] = "identity"
            headers["Content-Length"] = str(len(body))
            try:
                upstream.request(self.command, self.path, body=body, headers=headers)
                resp = upstream.getresponse()
            except (OSError, http.client.HTTPException) as exc:
                record["outcome"] = "upstream_connect_failed"
                record["exception"] = type(exc).__name__
                self._send_json(502, {"type": "error", "error": {"type": "api_error",
                                      "message": f"advisor proxy: upstream unreachable ({type(exc).__name__})"}})
                return
            record["status"] = resp.status
            record["ttfb_ms"] = int((time.monotonic() - started) * 1000)
            self.send_response(resp.status, resp.reason)
            for k, v in resp.getheaders():
                if k.lower() not in HOP_HEADERS:
                    self.send_header(k, v)
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()
            is_sse = "text/event-stream" in (resp.getheader("Content-Type") or "")
            record["outcome"] = self._relay(resp, usage, is_sse and is_messages, is_messages and not is_sse)
        except (ClientGone, *CLIENT_GONE_ERRORS):
            # Headers, error bodies and stream chunks all fail here when the client hangs up.
            self.close_connection = True
            record["outcome"] = "client_aborted"
        finally:
            if upstream is not None:
                upstream.close()
            if is_messages:
                record["total_ms"] = int((time.monotonic() - started) * 1000)
                record.update(usage.fields())
                log(record)

    def _relay(self, resp, usage, parse_sse, parse_json):
        pending = b""
        json_buf = bytearray()
        data_lines = []
        try:
            while True:
                chunk = resp.read1(65536)
                if not chunk:
                    break
                self._write_chunk(chunk)
                if parse_json and len(json_buf) <= JSON_BODY_LIMIT:
                    json_buf += chunk
                if not parse_sse:
                    continue
                pending += chunk
                *lines, pending = pending.split(b"\n")
                now = time.monotonic()
                for raw in lines:
                    line = raw.rstrip(b"\r")
                    if line.startswith(b"data:"):
                        data_lines.append(line[5:].strip())
                    elif not line and data_lines:
                        try:
                            usage.event(json.loads(b"\n".join(data_lines)), now)
                        except ValueError:
                            pass
                        data_lines = []
        except (OSError, http.client.HTTPException):
            # No terminating chunk: the client must see a truncated response, not a complete one.
            self.close_connection = True
            return "upstream_stream_broken"
        if resp.length or (parse_sse and not usage.stopped):
            # EOF before message_stop/error is a cut stream, so withhold the terminating chunk too.
            self.close_connection = True
            return "upstream_stream_broken" if resp.length else "stream_incomplete"
        self._write_chunk(b"")
        if parse_json and len(json_buf) <= JSON_BODY_LIMIT:
            try:
                usage.message(json.loads(bytes(json_buf)))
            except ValueError:
                pass
        if usage.error_type:
            return "api_error_event" if parse_sse else "api_error"
        return "ok"


class Server(ThreadingHTTPServer):
    daemon_threads = True
    # On Windows SO_REUSEADDR lets a second proxy bind the same listening port.
    allow_reuse_address = sys.platform != "win32"

    def handle_error(self, request, client_address):
        exc = sys.exc_info()[1]
        if isinstance(exc, ConnectionError):
            return
        super().handle_error(request, client_address)


TOKEN_COLS = (("in", "input_tokens"), ("out", "output_tokens"), ("cr", "cache_read_input_tokens"),
              ("cw", "cache_creation_input_tokens"))
STATS_COLS = (["req", "att", "ok", "cap", "fail", "trunc"]
              + [f"{who}_{col}" for who in ("ex", "adv") for col, _ in TOKEN_COLS]
              + ["unk", "adv_unk", "http_err", "sse_err", "broken"])


def stats(argv):
    days = int(argv[argv.index("--days") + 1]) if "--days" in argv else 7
    weekly = "--weekly" in argv
    since = (datetime.date.today() - datetime.timedelta(days=days - 1)).isoformat()
    rows = {}
    for path in sorted(glob.glob(LOG_PATH + "*")):
        with open(path, encoding="utf-8", errors="replace") as f:
            for line in f:
                try:
                    r = json.loads(line)
                except ValueError:
                    continue
                day = (r.get("ts") or "")[:10]
                if day < since:
                    continue
                if weekly:
                    y, w, _ = datetime.date.fromisoformat(day).isocalendar()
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
    if sys.argv[1:2] == ["stats"]:
        stats(sys.argv[2:])
        sys.exit(0)
    print(f"advisor proxy on 127.0.0.1:{PORT} -> {UPSTREAM.geturl()} "
          f"(max_uses={MAX_USES}, max_tokens={MAX_TOKENS}, log={LOG_PATH})", file=sys.stderr)
    Server(("127.0.0.1", PORT), Proxy).serve_forever()

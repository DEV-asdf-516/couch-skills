"""Accumulate streaming and complete response usage without holding response bodies."""

USAGE_FIELDS = ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens")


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

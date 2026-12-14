"""mitmproxy addon: route Anthropic Messages API calls through the advisor proxy.

Only api.anthropic.com is intercepted (allow_hosts); every other request goes
to its original destination untouched, so Remote Control keeps a first-party
ANTHROPIC_BASE_URL.
"""
import os

from mitmproxy import http

ADVISOR_PORT = int(os.environ.get("ADVISOR_PROXY_PORT", "8788"))
API_HOST = "api.anthropic.com"


def request(flow: http.HTTPFlow) -> None:
    req = flow.request
    if req.pretty_host != API_HOST or req.method != "POST":
        return
    if not req.path.split("?")[0].endswith("/v1/messages"):
        return
    req.scheme = "http"
    req.host = "127.0.0.1"
    req.port = ADVISOR_PORT


def responseheaders(flow: http.HTTPFlow) -> None:
    flow.response.stream = True

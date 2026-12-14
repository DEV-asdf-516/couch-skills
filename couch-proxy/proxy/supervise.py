"""Windows supervisor: keeps the advisor proxy and mitmdump running without console windows.

Task Scheduler has no KeepAlive, so this process restarts either child when it exits.
Reads couch-proxy.json written by setup in the same folder.
"""
import json
import msvcrt
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0x08000000)


def main():
    lock = open(os.path.join(HERE, "supervise.lock"), "w")
    try:
        msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
    except OSError:
        return
    with open(os.path.join(HERE, "supervise.pid"), "w") as f:
        f.write(str(os.getpid()))
    with open(os.path.join(HERE, "couch-proxy.json"), encoding="utf-8") as f:
        state = json.load(f)
    env = dict(os.environ, ADVISOR_PROXY_PORT=str(state["port"]), ADVISOR_MAX_USES=str(state["maxUses"]),
               ADVISOR_PROXY_LOG=os.path.join(HERE, "advisor-proxy.jsonl"))
    children = {
        "proxy.err": [state["python"], "-I", os.path.join(HERE, "advisor_proxy.py")],
        "mitm.err": [state["mitmdump"], "-q", "--set", "confdir=" + os.path.join(HERE, "mitm"),
                     "-s", os.path.join(HERE, "mitm_addon.py")],
    }
    running = {}
    while True:
        for log, args in children.items():
            proc = running.get(log)
            if proc is not None and proc.poll() is None:
                continue
            out = open(os.path.join(HERE, log), "ab")
            running[log] = subprocess.Popen(args, env=env, stdout=out, stderr=out, stdin=subprocess.DEVNULL,
                                            creationflags=NO_WINDOW)
        time.sleep(2)


if __name__ == "__main__":
    sys.exit(main())

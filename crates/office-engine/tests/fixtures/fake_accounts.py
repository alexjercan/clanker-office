"""The account commands of the five tools. The fake of the sessions follows this text in the same file.

The file "<name>.account" selects the answer:
  yes         signed in, and no quota is used up (also without the file)
  out         signed out
  exhausted   a quota is used up until the Unix time in "<name>.reset"
"""

import json
import os
from pathlib import Path
import sys
from datetime import datetime, timezone

NAME = Path(sys.argv[0]).name
STATE = Path(os.environ["FAKE_STATE"])


def setting(kind, default):
    file = STATE / f"{NAME}.{kind}"
    return file.read_text() if file.exists() else default


ACCOUNT = setting("account", "yes")
RESET = int(setting("reset", "4000000000"))
USED = 100 if ACCOUNT == "exhausted" else 10


def note():
    with open(STATE / f"{NAME}.probes", "a") as out:
        print(json.dumps(ACCOUNT), file=out)


def claude():
    if sys.argv[1] == "auth":
        note()
        print(json.dumps({"loggedIn": ACCOUNT != "out"}))
        sys.exit(1 if ACCOUNT == "out" else 0)
    request = json.loads(sys.stdin.readline())
    resets_at = datetime.fromtimestamp(RESET, timezone.utc).isoformat()
    limits = {"five_hour": {"utilization": USED, "resets_at": resets_at}, "seven_day": None}
    response = {"subtype": "success", "request_id": request["request_id"], "response": {"rate_limits": limits}}
    print(json.dumps({"type": "control_response", "response": response}), flush=True)
    sys.stdin.read()


def codex_account():
    note()
    return {"account": None if ACCOUNT == "out" else {"type": "chatgpt"}}


# The app server of a session has the same arguments, so the session fake answers these methods.
CODEX_ACCOUNT = {
    "account/read": codex_account,
    "account/rateLimits/read": lambda: {"rateLimits": {
        "primary": {"usedPercent": USED, "windowDurationMins": 300, "resetsAt": RESET}, "secondary": None}},
}


def pi():
    note()
    print(json.dumps({"status": "not_ready" if ACCOUNT == "out" else "ready"}))
    sys.exit(1 if ACCOUNT == "out" else 0)


def agy():
    note()
    if ACCOUNT == "out":
        print("Error: Please sign in to view account usage. Launch the CLI without arguments to sign in.", file=sys.stderr)
        sys.exit(1)
    print(json.dumps({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": [
        {"buckets": [{"id": "gemini-5h", "remaining_fraction": 1 - USED / 100}]}]}}}))


def copilot():
    note()
    stream = sys.stdin.buffer
    while header := stream.readline():
        stream.readline()
        request = json.loads(stream.read(int(header.split(b":", 1)[1])))
        result = {"isAuthenticated": ACCOUNT != "out"} if request["method"] == "auth.getStatus" else {"quotaSnapshots": {}}
        body = json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result})
        print(f"Content-Length: {len(body)}\r\n\r\n{body}", end="", flush=True)


PROBES = {
    "claude": lambda args: args[0] == "auth" or "--safe-mode" in args and "--fork-session" not in args,
    "pi": lambda args: args[0] == "auth",
    "agy": lambda args: args[0] == "usage",
    "copilot": lambda args: "--headless" in args,
}
if NAME in PROBES and PROBES[NAME](sys.argv[1:]):
    {"claude": claude, "pi": pi, "agy": agy, "copilot": copilot}[NAME]()
    sys.exit(0)


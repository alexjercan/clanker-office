"""One fake for the account commands of all five tools. The name of the file selects the tool."""
import json
import os
from pathlib import Path
import signal
import sys
import time

name = Path(sys.argv[0]).name
mode = os.environ["FAKE_MODE"]
os.chdir(os.environ["FAKE_STATE"])
with open(name + ".invocations", "a") as out:
    out.write("started\n")
if mode == "hang":
    child = os.fork()
    if child:
        Path(name + ".tmp").write_text(f"{os.getpid()} {child}")
        Path(name + ".tmp").rename(name + ".pids")
    while True:
        signal.pause()
if name == "copilot":
    assert sys.argv[1:] == ["--headless", "--stdio"]
    stream = sys.stdin.buffer
    def expect_request(id_, method):
        header = stream.readline()
        assert header.startswith(b"Content-Length: ") and stream.readline() == b"\r\n"
        request = json.loads(stream.read(int(header.split(b":", 1)[1])))
        assert request == {"jsonrpc": "2.0", "id": id_, "method": method, "params": {}}
        with open("copilot.methods", "a") as out:
            print(method, file=out)

    def frame_for(**message):
        body = json.dumps(dict(jsonrpc="2.0", **message))
        return f"Content-Length: {len(body)}\r\n\r\n{body}"

    def send_frame(**message):
        frame = frame_for(**message)
        for offset in range(0, len(frame), 17):
            print(frame[offset:offset + 17], end="", flush=True)
            time.sleep(0.01)

    expect_request(1, "auth.getStatus")
    auth = mode != "out" if mode != "bad" else "unexpected"
    send_frame(id=1, result={"isAuthenticated": auth})
    if auth is True:
        expect_request(2, "account.getQuota")
        if mode == "quota_hang":
            signal.pause()
        if mode == "quota_error":
            send_frame(id=2, error={"code": -32601, "message": "Method not found"})
        else:
            quota = {"entitlementRequests": 1500, "remainingPercentage": 72.5, "resetDate": "2099-01-01T00:00:00.000Z"}
            if mode == "exhausted":
                quota.update(remainingPercentage=0, resetDate="2099-01-15T12:52:11Z")
            if mode == "unlimited":
                quota.update(entitlementRequests=-1)
            if mode == "invalid_quota":
                quota.update(remainingPercentage=200)
            reply = {"quotaSnapshots": {"premium_interactions": quota}}
            if mode == "buffered_eof":
                notification = frame_for(method="probe/update", params={})
                print(notification * 2 + frame_for(id=2, result=reply), end="", flush=True)
            else:
                send_frame(id=2, result=reply)
    sys.exit(0)
if name == "pi":
    assert sys.argv[1:4] == ["auth", "check", "--model"]
    assert sys.argv[5:] == ["--no-refresh", "--json"]
    model = sys.argv[4]
    with open("pi.models", "a") as out:
        print(model, file=out)
    if mode == "custom":
        mode = {"example/missing": "out", "example/ready": "yes"}[model]
    else:
        assert model == "local/model"
    assert not sys.stdin.read()
    status, code = {"yes": ("ready", 0), "out": ("not_ready", 1), "bad": ("invalid", 2)}[mode]
    print(json.dumps({"status": status, "provider": "gemma"}))
    sys.exit(code)
if name == "agy":
    assert sys.argv[1:] == ["usage", "--json"]
    assert not sys.stdin.read()
    if mode == "out":
        print("Error: Please sign in to view account usage. Launch the CLI without arguments to sign in.", file=sys.stderr)
        sys.exit(1)
    if mode == "bad":
        print("Could not load usage", file=sys.stderr)
        sys.exit(1)
    weekly = {"id": "gemini-weekly", "remaining_fraction": 0.125, "reset_time": "2028-03-01T00:00:00Z"}
    five_hour = {"id": "gemini-5h", "remaining_fraction": 0.75}
    if mode == "partial":
        five_hour.pop("remaining_fraction")
    groups = [{"buckets": [{"id": "3p-weekly", "remaining_fraction": 0.1}]},
              {"buckets": [weekly, five_hour]}]
    print(json.dumps({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": groups}}}))
    sys.exit(0)
if name == "claude" and sys.argv[1] != "auth":
    assert sys.argv[1:] == ["--print", "--input-format", "stream-json", "--output-format", "stream-json",
                            "--verbose", "--safe-mode", "--no-session-persistence"]
    request = json.loads(sys.stdin.readline())
    assert request["type"] == "control_request" and request["request"] == {"subtype": "get_usage"}
    with open("claude.usage", "a") as out:
        out.write("get_usage\n")
    if mode == "quota_hang":
        signal.pause()
    weekly = {"utilization": 62.5, "resets_at": "2028-03-01T00:00:00.243297+00:00"}
    if mode == "partial":
        weekly["resets_at"] = "2028-03-01T00:00:00+02:00"  # Not UTC.
    limits = {"five_hour": {"utilization": 23, "resets_at": "2026-12-16T16:59:59.943256+00:00"},
              "seven_day": weekly, "seven_day_opus": None}
    response = {"subtype": "success", "request_id": request["request_id"],
                "response": {"rate_limits": None if mode == "no_limits" else limits}}
    if mode == "quota_error":
        response = {"subtype": "error", "request_id": request["request_id"], "error": "offline"}
    print(json.dumps({"type": "system", "subtype": "init"}), flush=True)
    print(json.dumps({"type": "control_response", "response": {**response, "request_id": "other"}}), flush=True)
    line = json.dumps({"type": "control_response", "response": response})
    print(line[:10], end="", flush=True)
    time.sleep(0.01)
    print(line[10:], flush=True)
    sys.stdin.read()
    sys.exit(0)
if name == "claude":
    assert sys.argv[1:] == ["auth", "status", "--json"]
    assert not sys.stdin.read()
    if mode == "bad":
        print('{"loggedIn":true}extra')
        sys.exit(0)
    logged_in = mode != "out"
    print(json.dumps({"loggedIn": logged_in, "authMethod": "claude.ai" if logged_in else "none"}, indent=2), flush=True)
    if mode == "auth_hang":
        os.close(1)
        signal.pause()
    sys.exit(0 if logged_in else 1)

assert name == "codex" and sys.argv[1:] == ["app-server", "--stdio", "--config", 'sandbox_mode="danger-full-access"']
for line in sys.stdin:
    request = json.loads(line)
    assert "jsonrpc" not in request
    method = request["method"]
    with open("codex.methods", "a") as out:
        out.write(method + "\n")
    if method == "initialized":
        assert "id" not in request
        continue
    request_id = request["id"]
    if method == "initialize":
        assert request["params"]["clientInfo"]["name"] == "clanker"
        if mode == "drop_input":
            os.close(0)
        reply = {"userAgent": "fake-codex"}
    elif method == "account/read":
        assert request["params"] == {"refreshToken": False}
        if mode == "bad":
            reply = {}  # Missing account is a failure, not signed out.
        else:
            reply = {"account": None if mode == "out" else {"type": "chatgpt"}}
    else:
        assert method == "account/rateLimits/read"
        if mode == "quota_error":
            print(json.dumps({"id": request_id, "error": {"code": -32603, "message": "offline"}}), flush=True)
            continue
        if mode == "oversize":
            print("{" + " " * (64 * 1024), flush=True)
            continue
        if mode == "quota_hang":
            signal.pause()
        secondary = {"usedPercent": 52.5, "windowDurationMins": 10080, "resetsAt": 4000000000}
        if mode == "partial":
            secondary["resetsAt"] = None
        reply = {"rateLimits": {
            "primary": {"usedPercent": 25, "windowDurationMins": 300, "resetsAt": 1730947200},
            "secondary": secondary,
        }}
        print(json.dumps({"method": "account/rateLimits/updated", "params": {"rateLimits": None}}), flush=True)
    # Methods from the server with the same ID are not responses. Split the real
    # response across writes to exercise framing independently of line parsing.
    print(json.dumps({"id": request_id, "method": "fake/serverRequest"}), flush=True)
    response = json.dumps({"id": request_id, "result": reply})
    print(response[:10], end="", flush=True)
    time.sleep(0.01)
    print(response[10:], flush=True)
    if mode == "drop_input":
        signal.pause()

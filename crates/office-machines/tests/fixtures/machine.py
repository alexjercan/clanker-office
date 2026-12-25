"""A small MCP server on standard input and output. FAKE_MODE changes its behavior."""

import json
import os
import sys
import time

mode = os.environ.get("FAKE_MODE", "")
state = os.environ["FAKE_STATE"]
with open(os.path.join(state, "starts"), "a") as log:
    log.write(json.dumps({"pid": os.getpid(), "argv": sys.argv[1:], "cwd": os.getcwd()}) + "\n")


def send(message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)


def tool(name, **more):
    return {"name": name, "description": f"Tool {name}.", "inputSchema": {"type": "object"}, **more}


def tools():
    if mode == "long-name":
        return [tool("x" * 60)]
    if mode == "twice":
        return [tool("same"), tool("same")]
    if mode == "no-schema":
        return [{"name": "bare"}]
    if os.path.exists(os.path.join(state, "more")):
        return [tool("extra")]
    return [
        tool("echo", annotations={"readOnlyHint": True}),
        tool("secret"),
        tool("fail"),
        tool("exit"),
        tool("grow"),
        tool("wait"),
    ]


def call(id, name, arguments):
    if name == "echo":
        text = json.dumps(arguments)
        send({"id": id, "result": {"content": [{"type": "text", "text": text}], "structuredContent": arguments}})
    elif name == "secret":
        text = "The token is " + os.environ.get("SERVICE_TOKEN", "missing")
        print(text, file=sys.stderr, flush=True)
        send({"id": id, "result": {"content": [{"type": "text", "text": text}]}})
    elif name == "fail":
        send({"id": id, "result": {"content": [{"type": "text", "text": "It failed."}], "isError": True}})
    elif name == "exit":
        print("Fatal: " + os.environ.get("SERVICE_TOKEN", "out of paper"), file=sys.stderr, flush=True)
        sys.exit(3)
    elif name == "grow":
        open(os.path.join(state, "more"), "w").close()
        send({"method": "notifications/tools/list_changed"})
        send({"id": id, "result": {"content": [{"type": "text", "text": "ok"}]}})
    elif name == "wait":
        time.sleep(0.2)
        send({"id": id, "result": {"content": [{"type": "text", "text": "done"}]}})
    else:
        send({"id": id, "error": {"code": -32602, "message": "Unknown tool"}})


for line in sys.stdin:
    message = json.loads(line)
    method, id = message.get("method"), message.get("id")
    if method == "initialize":
        if mode == "exit-at-start":
            print("No license", file=sys.stderr, flush=True)
            sys.exit(1)
        if mode == "garbage":
            print("hello", flush=True)
        send({"id": id, "result": {"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {}}})
        send({"id": 1000, "method": "ping"})
    elif method == "tools/list":
        items = tools()
        if message["params"].get("cursor"):
            send({"id": id, "result": {"tools": items[1:]}})
        elif len(items) > 1:
            send({"id": id, "result": {"tools": items[:1], "nextCursor": "2"}})
        else:
            send({"id": id, "result": {"tools": items}})
    elif method == "tools/call":
        call(id, message["params"]["name"], message["params"]["arguments"])

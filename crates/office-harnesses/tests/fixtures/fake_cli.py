"""One fake for all five command line tools. The name of the file selects the tool.

The prompt selects the behavior:
  recall        answer with the first prompt of the session
  tools         call a tool, then answer
  wait          call a tool, then wait for a cancel or a steer
  fail          the turn fails
  exit          the process ends during the turn
  leak          put the credential in all places that the user can see
  leak-error    fail with an error that has the credential
  long          answer with 20000 letters
  gate          work until the file "gate" exists, then answer
  ask           ask for a permission, then answer (AGY and Copilot)
  other text    answer with "Echo: <text>" in two parts
No answer comes while the file "hold" exists. Its text names a part of the prompts that wait.
"""

import json
import os
from pathlib import Path
import signal
import sys
import time
import uuid

NAME = Path(sys.argv[0]).name
STATE = Path(os.environ["FAKE_STATE"])
ARGS = sys.argv[1:]
MODE = os.environ.get("FAKE_MODE", "")
if (STATE / f"{NAME}.mode").exists():
    MODE = (STATE / f"{NAME}.mode").read_text()  # A test can change it between two starts.
UPDATED = "Echo: "


def record(kind, value):
    with open(STATE / f"{NAME}.{kind}", "a") as out:
        print(json.dumps(value), file=out)


def send(frame):
    print(json.dumps(frame), flush=True)


def lines():
    for line in iter(sys.stdin.readline, ""):
        frame = json.loads(line)
        record("input", frame)
        yield frame


def option(name):
    return ARGS[ARGS.index(name) + 1] if name in ARGS else None


class Session:
    """The saved conversation of the tool."""

    def __init__(self, id_, keep=True):
        self.id, self.keep = id_, keep
        self.file = STATE / f"{NAME}-{id_}.session"
        self.prompts = []

    def load(self):
        self.prompts = json.loads(self.file.read_text())
        return self

    def exists(self):
        return self.file.exists()

    def add(self, prompt):
        self.prompts.append(prompt)
        self.save()

    def save(self):
        if self.keep:
            # A kill at this moment must leave a complete file.
            part = self.file.with_suffix(f".{os.getpid()}")
            part.write_text(json.dumps(self.prompts))
            part.replace(self.file)

    def answer(self, prompt):
        if prompt == "recall":
            return "First: " + self.prompts[0]
        while prompt == "gate" and not (STATE / "gate").exists() or holds(prompt):
            time.sleep(0.02)
        return "a" * 20000 if prompt == "long" else UPDATED + prompt


def holds(prompt):
    try:
        return (STATE / "hold").read_text() in prompt
    except FileNotFoundError:
        return False


def secret():
    if NAME == "pi":
        return os.environ["CLANKER_MCP_AUTHORIZATION"]
    return TOKEN


TOKEN = ""
CODEX_ACCOUNT = globals().get("CODEX_ACCOUNT", {})  # The tests of the engine put it in front.


def connected(url):
    """The test calls the MCP server in the place of the tool."""
    record("mcp", {"url": url, "token": secret()})


def halves(text):
    middle = len(text) // 2
    return text[:middle], text[middle:]


record("argv", ARGS)
record("pid", os.getpid())
record("env", {key: value for key, value in os.environ.items()
               if key.startswith(("CLAUDE_CODE_", "CLANKER_", "RUST_LOG"))})
if MODE == "exit-at-start":
    sys.exit(3)
if MODE == "garbage":
    print("this is not JSON", flush=True)
    signal.pause()


def claude():
    global TOKEN
    fork = "--fork-session" in ARGS
    if fork:
        source = Session(option("--resume")).load()
        session = Session(str(uuid.uuid4()), keep=False)
        session.prompts = list(source.prompts)
    else:
        config = json.loads(option("--mcp-config"))
        TOKEN = config["mcpServers"]["clanker"]["headers"]["Authorization"]
        connected(config["mcpServers"]["clanker"]["url"])
        session = Session(option("--session-id") or option("--resume"))
        if option("--resume"):
            if not session.exists():
                send({"type": "result", "subtype": "error_during_execution", "is_error": True,
                      "errors": ["No conversation found with session ID"]})
                sys.exit(1)
            session.load()
    used = 1000
    waiting = False

    def delta(text):
        send({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": text}}})

    def tool(id_, input_, output, error=False, done=True):
        block = {"type": "tool_use", "id": id_, "name": "Bash", "input": input_}
        send({"type": "stream_event", "event": {"type": "content_block_start", "content_block": {**block, "input": {}}}})
        send({"type": "assistant", "message": {"content": [block]}, "parent_tool_use_id": None})
        if done:
            result = {"type": "tool_result", "tool_use_id": id_, "content": output, "is_error": error}
            send({"type": "user", "message": {"content": [result]}, "tool_use_result": {"stdout": output}})

    def message(text):
        send({"type": "stream_event", "event": {"type": "message_start"}})
        for part in halves(text):
            delta(part)
        usage = {"input_tokens": 100, "output_tokens": 20, "cache_read_input_tokens": used, "cache_creation_input_tokens": 3}
        send({"type": "assistant", "parent_tool_use_id": None,
              "message": {"model": "fake-model", "usage": usage, "content": [{"type": "text", "text": text}]}})

    def result(**fields):
        send({"type": "result", "subtype": "success", "is_error": False, "result": "",
              "modelUsage": {"fake-model": {"contextWindow": 200000}}, **fields})

    for frame in lines():
        if frame["type"] == "control_request":
            kind, id_ = frame["request"]["subtype"], frame["request_id"]
            reply = {"subtype": "success", "request_id": id_, "response": {}}
            if kind == "get_context_usage":
                reply["response"] = {"totalTokens": used, "maxTokens": 200000}
            elif MODE == "reject-cancel":
                reply = {"subtype": "error", "request_id": id_, "error": "Interrupt refused"}
            send({"type": "control_response", "response": reply})
            if kind == "interrupt" and waiting and MODE != "reject-cancel":
                waiting = False
                result(subtype="error_during_execution", is_error=True, terminal_reason="aborted_tools")
            continue
        prompt = frame["message"]["content"]
        if prompt.startswith("/compact"):
            if MODE != "no-compact":
                used = 50
                send({"type": "system", "subtype": "compact_boundary"})
            result(result="Error: Not enough messages to compact." if MODE == "no-compact" else "")
            continue
        session.add(prompt)
        if prompt == "exit":
            sys.exit(3)
        if prompt == "fail":
            result(is_error=True, result="Test provider error")
        elif prompt == "leak-error":
            result(is_error=True, result=f"Bad header: {secret()}")
        elif prompt == "wait":
            tool("t1", {"command": "sleep 100"}, "", done=False)
            waiting = True
        elif prompt == "leak":
            tool("t1", {"command": f"echo {secret()}"}, secret())
            message(f"It is {secret()} ok")
            result()
        else:
            if prompt == "tools":
                tool("t1", {"command": "ls -l", "description": "List"}, "file.txt")
                tool("t2", {"command": "false"}, "exit 1", error=True)
            message(session.answer(prompt))
            result()


def pi():
    session_id = option("--session") or option("--session-id")
    if option("--fork"):
        session = Session(session_id)
        session.file = STATE / f"copy_{session_id}.jsonl"
        session.prompts = Session(option("--fork")).load().prompts
        session.save()
    else:
        session = Session(session_id)
        if option("--session") and session.exists():
            session.load()
        elif option("--session"):
            session_id = str(uuid.uuid4())  # Pi opens a new session in this case.
        connected(os.environ["CLANKER_MCP_URL"])
    used = 1000
    waiting = False
    queue = []

    def reply(frame, success=True, **fields):
        id_ = {"id": frame["id"]} if "id" in frame else {}
        send({"type": "response", **id_, "command": frame["type"], "success": success, **fields})

    def user(text):
        send({"type": "message_start", "message": {"role": "user", "content": [{"type": "text", "text": text}]}})

    def message(text):
        send({"type": "message_start", "message": {"role": "assistant"}})
        for part in halves(text):
            send({"type": "message_update", "assistantMessageEvent": {"type": "text_delta", "delta": part}})
        send({"type": "message_end", "message": {"role": "assistant", "stopReason": "stop",
                                                 "content": [{"type": "text", "text": text}]}})

    def tool(id_, args, output, error=False, done=True):
        call = {"toolCallId": id_, "toolName": "bash"}
        send({"type": "tool_execution_start", **call, "args": args})
        if done:
            send({"type": "tool_execution_end", **call, "result": {"content": [{"type": "text", "text": output}]},
                  "isError": error, "durationMs": 25})

    def settled(aborted=False):
        send({"type": "agent_settled", "aborted": aborted})

    def failure(text):
        send({"type": "message_end", "message": {"role": "assistant", "stopReason": "error", "errorMessage": text}})
        settled()

    for frame in lines():
        kind = frame["type"]
        if kind == "get_state":
            reply(frame, data={"sessionId": session_id, "sessionFile": str(session.file)})
        elif kind == "get_session_stats":
            reply(frame, data={"contextUsage": {"tokens": used, "contextWindow": 128000}})
        elif kind == "compact":
            if MODE == "no-compact":
                reply(frame, False, error="Nothing to compact")
            else:
                used = 60
                reply(frame, data={"estimatedTokensAfter": 60})
        elif kind == "clear_queue":
            queue.clear()
            reply(frame)
        elif kind == "abort":
            if MODE == "reject-cancel":
                reply(frame, False, error="Interrupt refused")
                continue
            reply(frame)
            if waiting:
                waiting = False
                settled(aborted=True)
        elif kind == "steer":
            text = frame["message"]
            if text == "refused":
                reply(frame, False, error="Queue is full")
                continue
            if text == "/command":
                reply(frame, data={"disposition": "handled"})
                continue
            if text == "late":
                # The turn ends before Pi takes the text from its queue.
                waiting = False
                settled()
                queue.append(text)
                reply(frame)
                continue
            reply(frame)
            user("A message of an extension")
            user(text)
            message(UPDATED + text)
            waiting = False
            settled()
        elif kind == "prompt":
            prompt = frame["message"]
            if prompt == "/handled":
                reply(frame, data={"disposition": "handled"})
                continue
            assert not queue, queue
            session.add(prompt)
            reply(frame)
            if prompt == "exit":
                sys.exit(3)
            user(prompt)
            if prompt == "fail":
                failure("Test provider error")
            elif prompt == "leak-error":
                failure(f"Bad header: {secret()}")
            elif prompt == "wait":
                tool("t1", {"command": "sleep 100"}, "", done=False)
                waiting = True
            elif prompt == "leak":
                tool("t1", {"command": f"echo {secret()}"}, secret())
                message(f"It is {secret()} ok")
                settled()
            else:
                if prompt == "tools":
                    tool("t1", {"command": "ls -l", "description": "List"}, "file.txt")
                    tool("t2", {"command": "false"}, "exit 1", error=True)
                message(session.answer(prompt))
                settled()


def codex():
    global TOKEN
    session = None
    used, turn, waiting = 1000, 0, False

    def notify(method, **params):
        send({"method": method, "params": {"threadId": session.id, **params}})

    def item(done, **fields):
        notify("item/completed" if done else "item/started", turnId=str(turn), item=fields)

    def message(text):
        for part in halves(text):
            notify("item/agentMessage/delta", turnId=str(turn), itemId="m1", delta=part)
        item(True, type="agentMessage", id="m1", text=text)

    def tool(id_, command, output, status="completed", done=True):
        call = {"type": "commandExecution", "id": id_, "command": f"/bin/bash -lc '{command}'",
                "commandActions": [{"type": "unknown", "command": command}]}
        item(False, **call, status="inProgress")
        if done:
            item(True, **call, status=status, aggregatedOutput=output, durationMs=25)

    def completed(status="completed", error=None):
        notify("thread/tokenUsage/updated", turnId=str(turn),
               tokenUsage={"last": {"totalTokens": used}, "modelContextWindow": 272000})
        notify("turn/completed", turn={"id": str(turn), "status": status, "error": {"message": error} if error else None})

    for frame in lines():
        method, params = frame.get("method"), frame.get("params", {})
        if method is None:
            continue  # The answer to the server request.
        reply = {}
        if method == "initialized":
            continue
        if method in ("thread/start", "thread/resume", "thread/fork"):
            server = params["config"].get("mcp_servers.clanker")
            TOKEN = server["http_headers"]["Authorization"] if server else ""
            if server:
                connected(server["url"])
            session = Session(str(uuid.uuid4()), keep=not params.get("ephemeral"))
            if method == "thread/resume":
                session = Session(params["threadId"])
                if not session.exists():
                    send({"id": frame["id"], "error": {"code": -32600, "message": "no rollout found"}})
                    continue
                session.load()
            if method == "thread/fork":
                session.prompts = Session(params["threadId"]).load().prompts
            session.save()
            reply = {"thread": {"id": session.id}}
        elif method == "turn/interrupt":
            if MODE == "reject-cancel":
                send({"id": frame["id"], "error": {"code": -32600, "message": "Interrupt refused"}})
                continue
            send({"id": frame["id"], "result": {}})
            waiting = False
            completed("interrupted")
            continue
        elif method in ("turn/start", "thread/compact/start"):
            turn += 1
            if method == "turn/start":
                reply = {"turn": {"id": str(turn)}}
        elif method in CODEX_ACCOUNT:
            reply = CODEX_ACCOUNT[method]()
        send({"id": frame["id"], "result": reply})
        if method == "thread/compact/start":
            notify("turn/started", turn={"id": str(turn)})
            if MODE == "no-compact":
                completed("failed", "Nothing to compact")
            else:
                used = 70
                item(True, type="contextCompaction", id="c1")
                completed()
        if method != "turn/start":
            continue
        prompt = params["input"][0]["text"]
        session.add(prompt)
        notify("turn/started", turn={"id": str(turn)})
        if prompt == "exit":
            sys.exit(3)
        if prompt == "fail":
            completed("failed", "Test provider error")
        elif prompt == "leak-error":
            completed("failed", f"Bad header: {secret()}")
        elif prompt == "wait":
            tool("t1", "sleep 100", "", done=False)
        elif prompt == "leak":
            tool("t1", f"echo {secret()}", secret())
            message(f"It is {secret()} ok")
            completed()
        else:
            if prompt == "tools":
                send({"id": 900, "method": "item/commandExecution/requestApproval", "params": {}})
                tool("t1", "ls -l", "file.txt")
                tool("t2", "false", "exit 1", status="failed")
                item(True, type="mcpToolCall", id="t3", server="clanker", tool="list_agents", status="completed",
                     arguments={"query": "all"}, result={"content": []}, durationMs=5)
            message(session.answer(prompt))
            completed()


def acp():
    global TOKEN
    session = None
    used, waiting = 1000, None
    options = {"model": "", "thought_level": "low", "reasoning_effort": "high"}

    def reply(id_, **fields):
        send({"jsonrpc": "2.0", "id": id_, **fields})

    def update(kind, **fields):
        send({"jsonrpc": "2.0", "method": "session/update",
              "params": {"sessionId": session.id, "update": {"sessionUpdate": kind, **fields}}})

    def config():
        names = ("model", "thought_level") if NAME == "agy" else ("reasoning_effort",)
        return {"configOptions": [{"id": name, "currentValue": options[name]} for name in names]}

    def message(text):
        for part in halves(text):
            update("agent_message_chunk", content={"type": "text", "text": part})

    def tool(id_, command, output, status="completed", done=True):
        update("tool_call", toolCallId=id_, title="run_command", status="in_progress", rawInput={"CommandLine": command})
        if done:
            update("tool_call_update", toolCallId=id_, status=status, rawOutput=output)

    def end(reason="end_turn"):
        update("usage_update", used=used, size=100000)
        reply(turn_id, result={"stopReason": reason})

    for frame in lines():
        method, params, id_ = frame.get("method"), frame.get("params", {}), frame.get("id")
        if method is None:
            message("Permission: " + json.dumps(frame["result"]["outcome"]["outcome"]))
            end()
        elif method == "initialize":
            reply(id_, result={"protocolVersion": 1, "agentCapabilities": {
                "loadSession": True, "sessionCapabilities": {} if MODE == "no-fork" else {"fork": {}}}})
        elif method in ("session/new", "session/load", "session/resume", "session/fork"):
            if MODE == "signed-out":
                reply(id_, error={"code": -32000, "message": "Authentication required"})
                continue
            for server in params["mcpServers"]:
                TOKEN = server["headers"][0]["value"]
                connected(server["url"])
            result = config()
            if method in ("session/new", "session/fork"):
                session = Session(str(uuid.uuid4()), keep=method == "session/new")
                if method == "session/fork":
                    session.prompts = Session(params["sessionId"]).load().prompts
                result["sessionId"] = session.id
                if NAME == "agy":
                    session.save()
            else:
                session = Session(params["sessionId"])
                if not session.exists():
                    reply(id_, error={"code": -32000, "message": f"not found: {TOKEN}"})
                    continue
                session.load()
                if NAME == "agy":
                    result["sessionId"] = session.id
            reply(id_, result=result)
            commands = [] if MODE == "no-compact" else [{"name": "compact", "description": "Compact"}]
            update("available_commands_update", availableCommands=commands)
        elif method == "session/set_config_option":
            if not (MODE == "wrong-model" and params["configId"] == "model"):
                options[params["configId"]] = params["value"]
            reply(id_, result=config())
        elif method == "session/cancel":
            if waiting:
                waiting = None
                end("cancelled")
        elif method == "session/close":
            reply(id_, result={})
        elif method == "session/prompt":
            turn_id, prompt = id_, params["prompt"][0]["text"]
            if prompt == "/compact":
                used = 80 if MODE != "same-size" else used
                end()
                continue
            session.add(prompt)
            if prompt == "exit":
                sys.exit(3)
            if prompt == "fail":
                reply(id_, error={"code": -32000, "message": "Test provider error"})
            elif prompt == "leak-error":
                reply(id_, error={"code": -32000, "message": f"Bad header: {secret()}"})
            elif prompt == "wait":
                tool("t1", "sleep 100", "", done=False)
                waiting = turn_id
            elif prompt == "leak":
                tool("t1", f"echo {secret()}", secret())
                message(f"It is {secret()} ok")
                end()
            elif prompt == "ask":
                send({"jsonrpc": "2.0", "id": 77, "method": "session/request_permission", "params": {
                    "sessionId": session.id, "options": [{"optionId": "no", "kind": "reject_once"}]}})
            else:
                if prompt == "tools":
                    tool("t1", "ls -l", "file.txt")
                    tool("t2", "false", "exit 1", status="failed")
                    update("tool_call", toolCallId="t3", title="call_mcp_tool", status="completed", rawInput={
                        "ServerName": "clanker", "ToolName": "list_agents", "Arguments": {"query": "all"}})
                if prompt != "empty":
                    message(session.answer(prompt))
                end("budget" if prompt == "unusual" else "end_turn")


{"claude": claude, "pi": pi, "codex": codex, "agy": acp, "copilot": acp}[NAME]()

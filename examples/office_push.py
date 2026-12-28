#!/usr/bin/env python3
"""Send tickets, to-dos, mails and files to Clanker Office from a script.

This is a small example for tools such as a CI job. It needs only Python 3. The office of
the project must be open in the app. The protocol is in clanker/spec/backend-and-mcp.md, 2.12.

  office_push.py floors
  office_push.py ticket --title "The build fails" --body "See the log." --attach build.log
  office_push.py todo --title "Update the libraries" --priority low --tag backlog
  office_push.py todos --status pending
  office_push.py mail --to Mark --subject "Build" --body "The build is green." --from CI
  office_push.py file report.pdf --keep
"""

import argparse
import base64
import json
import os
from pathlib import Path
import re
import socket
import struct
import sys
import uuid


FILE_MAX = 8 << 20      # Bytes.
CONNECT_TIME = 5        # Seconds.
ANSWER_TIME = 30        # Seconds. The app writes the change to the disk before it answers.


class PushError(Exception):
    """A problem that ends the program. The text is for the user."""


class Connection:
    """A frame has its length as a 32-bit little-endian number, and then JSON in UTF-8."""

    def __init__(self, state_dir):
        # The app writes a new port and a new token at each start, so read them each time.
        # The token is a secret. Do not print it.
        address = json.loads((state_dir / "bridge.json").read_text(encoding="utf-8"))
        self.socket = socket.create_connection(("127.0.0.1", address["port"]), CONNECT_TIME)
        self.socket.settimeout(ANSWER_TIME)
        # The first frame has the token. It gets no answer: a wrong token closes the connection.
        self.send({"type": "hello", "token": address["token"]})

    def send(self, message):
        data = json.dumps(message).encode("utf-8")
        self.socket.sendall(struct.pack("<I", len(data)) + data)

    def receive(self):
        length, = struct.unpack("<I", self.read(4))
        message = json.loads(self.read(length))
        if message["type"] == "error":
            raise PushError(message["error"])
        return message

    def read(self, count):
        data = bytearray()
        while len(data) < count:
            part = self.socket.recv(count - len(data))
            if not part:
                raise PushError("The app closed the connection.")
            data += part
        return bytes(data)


def default_state_dir():
    if os.name == "nt":
        state = Path(os.environ["LOCALAPPDATA"])
    else:
        state = Path(os.environ.get("XDG_STATE_HOME", ""))
        if not state.is_absolute():
            state = Path.home() / ".local" / "state"
    return state / "clanker-office-v2"


def read_file(path):
    """The name and the content. The app gets the content of a file, never its path."""
    data = path.read_bytes()
    if len(data) > FILE_MAX:
        raise PushError(f"{path} is larger than 8 MiB.")
    # A name can have letters, digits, "-", "_" and ".".
    return re.sub(r"[^\w.-]", "-", path.name), base64.b64encode(data).decode("ascii")


def make_messages(args):
    """The frames for one command. Only a ticket with files has more than one."""
    # The app compares the complete path, without links, with the paths of its offices.
    base = {"path": str(args.project.resolve()), "nonce": str(args.nonce)}
    if args.command == "ticket":
        files = [read_file(path) for path in args.attach]
        ticket = {"type": "ticket.create", **base, "source": args.source, "title": args.title,
                  "body": args.body, "fields": args.field, "files": [name for name, _ in files]}
        if args.url is not None:
            ticket["url"] = args.url
        # One frame for each name, in the same order as in the ticket.
        return [ticket] + [{"type": "ticket.file", "nonce": base["nonce"], "name": name, "data": data}
                           for name, data in files]
    if args.command == "todo":
        return [{"type": "todo.create", **base, "title": args.title, "description": args.description,
                 "priority": args.priority, "tags": args.tag}]
    if args.command == "todos":
        # null is the same as no filter.
        return [{"type": "todo.list", **base, "status": args.status, "priority": args.priority,
                 "tag": args.tag}]
    if args.command == "mail":
        to = int(args.to) if args.to.isdecimal() else args.to
        mail = {"type": "mail.send", **base, "to": to, "subject": args.subject, "body": args.body}
        # Without "from", the mail comes from the user.
        if args.sender is not None:
            mail["from"] = args.sender
        return [mail]
    name, data = read_file(args.file)
    return [{"type": "printer.add", **base, "name": name, "data": data, "source": args.source,
             "keep": args.keep}]


def run(args):
    if args.command == "floors":
        connection = Connection(args.state_dir)
        connection.send({"type": "floors.list"})
        for floor in connection.receive()["floors"]:
            print(f"{floor['name']}  {floor['path']}")
        return
    messages = make_messages(args)
    connection = Connection(args.state_dir)
    for message in messages:
        connection.send(message)
    status = connection.receive()
    if status["status"] == "closed":
        raise PushError(f"No office is open for {messages[0]['path']}.")
    if status["status"] == "failed":
        raise PushError(f"The request failed: {status['error']}")
    if args.command == "todos":
        for task in status["tasks"]:
            print(f"#{task['id']}  {task['status']}  {task['priority']}  {task['title']}")
        return
    print(f"Created {args.command} #{status[args.command]} in the office {status['office']}.")


def field(text):
    label, separator, value = text.partition("=")
    if not separator:
        raise argparse.ArgumentTypeError("use LABEL=VALUE")
    return [label, value]


def parse_arguments():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--state-dir", type=Path, default=default_state_dir(), metavar="PATH",
                        help="folder with bridge.json (default: the state folder of the app)")
    parser.add_argument("--project", type=Path, default=Path.cwd(), metavar="PATH",
                        help="project folder of the office (default: the current folder)")
    parser.add_argument("--nonce", type=uuid.UUID, default=uuid.uuid4(), metavar="UUID",
                        help="use the same ID to try again: a ticket is made only once, and a to-do "
                             "or a file only once while the office stays open (default: random)")
    commands = parser.add_subparsers(dest="command", required=True)
    priorities = ["urgent", "high", "normal", "low"]

    commands.add_parser("floors", help="list the open offices")

    ticket = commands.add_parser("ticket", help="make a ticket")
    ticket.add_argument("--title", required=True)
    ticket.add_argument("--body", default="", help="text in Markdown")
    ticket.add_argument("--source", default="Script", help="who sends it (default: %(default)s)")
    ticket.add_argument("--url", help="page that the ticket is about")
    ticket.add_argument("--field", type=field, action="append", default=[], metavar="LABEL=VALUE",
                        help="more data about the source")
    ticket.add_argument("--attach", type=Path, action="append", default=[], metavar="PATH",
                        help="file to send, at most 8 times")

    todo = commands.add_parser("todo", help="make a to-do")
    todo.add_argument("--title", required=True)
    todo.add_argument("--description", default="")
    todo.add_argument("--priority", choices=priorities, default="normal")
    todo.add_argument("--tag", action="append", default=[], help="can be used more than once")

    todos = commands.add_parser("todos", help="list the to-dos")
    todos.add_argument("--status",
                       choices=["pending", "in_progress", "completed", "blocked", "cancelled"])
    todos.add_argument("--priority", choices=priorities)
    todos.add_argument("--tag")

    mail = commands.add_parser("mail", help="send a mail to an agent")
    mail.add_argument("--to", required=True, help="ID or exact name of the agent")
    mail.add_argument("--subject", required=True)
    mail.add_argument("--body", required=True, help="text in Markdown")
    mail.add_argument("--from", dest="sender", metavar="NAME", help="sender (default: you)")

    file = commands.add_parser("file", help="put a file in the printer")
    file.add_argument("file", type=Path)
    file.add_argument("--source", default="Script", help="who sends it (default: %(default)s)")
    file.add_argument("--keep", action="store_true", help="the printer does not remove it later")
    return parser.parse_args()


def main():
    try:
        run(parse_arguments())
    except FileNotFoundError as error:
        print(f"File not found: {error.filename}", file=sys.stderr)
        return 1
    except ConnectionRefusedError:
        print("The app is not running.", file=sys.stderr)
        return 1
    except (ConnectionResetError, BrokenPipeError):
        print("The app closed the connection.", file=sys.stderr)
        return 1
    except TimeoutError:
        print("The app did not answer in time.", file=sys.stderr)
        return 1
    except (PushError, OSError) as error:
        print(error, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

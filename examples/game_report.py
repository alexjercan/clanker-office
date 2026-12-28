#!/usr/bin/env python3
"""Send a bug report from a game to Clanker Office. It becomes a ticket.

This is a small example for game developers. It needs only Python 3. The office of the
project must be open in the app. The protocol is in clanker/spec/backend-and-mcp.md, 2.10
and 2.12.

Without --attach, it sends a small picture and a log that it makes itself.
"""

import argparse
import base64
import json
import os
from pathlib import Path
import re
import select
import signal
import socket
import struct
import sys
import time
import uuid
import zlib


TITLE_MAX = 256         # Bytes in UTF-8.
FILE_MAX = 8 << 20      # Bytes. The app closes the connection if a frame is much larger.
CONNECT_TIME = 5        # Seconds.
ANSWER_TIME = 30        # Seconds. The app writes the ticket to the disk before it answers.
TICK = 0.2              # Seconds between two looks at the clock during a recording.
SAMPLE_PROMPT = "The door in the first level is red.\nIt must be blue."
SAMPLE_LOG = b"INFO  Level 1 loaded\nWARN  door_01: no color is set, red is used\n"


class ReportError(Exception):
    """A problem that ends the program. The text is for the user."""


class Connection:
    """A frame has its length as a 32-bit little-endian number, and then JSON in UTF-8."""

    def __init__(self, state_dir):
        # The app writes a new port and a new token at each start, so read them each time.
        # The token is a secret. Do not print it.
        address = json.loads((state_dir / "bridge.json").read_text(encoding="utf-8"))
        self.port = address["port"]
        self.socket = socket.create_connection(("127.0.0.1", self.port), CONNECT_TIME)
        self.socket.settimeout(ANSWER_TIME)
        # The first frame has the token. It gets no answer: a wrong token closes the connection.
        self.send({"type": "hello", "token": address["token"]})

    def send(self, message):
        data = json.dumps(message).encode("utf-8")
        self.socket.sendall(struct.pack("<I", len(data)) + data)

    def receive(self):
        length, = struct.unpack("<I", self.read(4))
        return json.loads(self.read(length))

    def read(self, count):
        data = bytearray()
        while len(data) < count:
            part = self.socket.recv(count - len(data))
            if not part:
                raise ReportError("The app closed the connection.")
            data += part
        return bytes(data)

    def has_data(self, seconds):
        return bool(select.select([self.socket], [], [], seconds)[0])


def default_state_dir():
    if os.name == "nt":
        state = Path(os.environ["LOCALAPPDATA"])
    else:
        state = Path(os.environ.get("XDG_STATE_HOME", ""))
        if not state.is_absolute():
            state = Path.home() / ".local" / "state"
    return state / "clanker-office-v2"


def sample_png(width=160, height=90):
    """A gray wall with a red door. A real game sends a screenshot here."""
    def pixel(x, y):
        if 65 <= x < 95 and y >= 30:
            return (200, 40, 40)
        return (70, 70, 80) if y < 80 else (45, 40, 40)

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    # Each row starts with its filter type. 0 is no filter.
    rows = b"".join(b"\0" + bytes(c for x in range(width) for c in pixel(x, y)) for y in range(height))
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)  # 8 bits, RGB.
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def read_files(paths):
    """The names and the contents. The app gets the content of a file, never its path."""
    if not paths:
        return [("screenshot.png", sample_png()), ("log.txt", SAMPLE_LOG)]
    files = []
    for path in paths:
        data = path.read_bytes()
        if len(data) > FILE_MAX:
            raise ReportError(f"{path} is larger than 8 MiB.")
        # A name can have letters, digits, "-", "_" and ".".
        files.append((re.sub(r"[^\w.-]", "-", path.name), data))
    return files


def title_of(prompt):
    """The first line, without control characters and at most TITLE_MAX long."""
    line = re.sub(r"[\x00-\x1f\x7f-\x9f]", " ", prompt.splitlines()[0])
    return line.encode("utf-8")[:TITLE_MAX].decode("utf-8", "ignore").strip()


def body_of(prompt, files):
    """The text, and then a link to each picture. The ticket shows the picture there."""
    links = [f"![{name}](attachment:{name})" for name, _ in files if name.endswith(".png")]
    return "\n\n".join([prompt, *links])


def record(connection, seconds):
    """Record with the microphone of the app until the time is over or Ctrl-C. Return the text."""
    is_stopped = False

    def stop(*_):
        nonlocal is_stopped
        is_stopped = True

    connection.send({"type": "voice.start"})
    print(f"Speak now. The recording ends after {seconds:g} s or with Ctrl-C.")
    end = time.monotonic() + seconds
    old_handler = signal.signal(signal.SIGINT, stop)
    is_recording = True
    texts = []
    try:
        while True:
            if is_recording and (is_stopped or time.monotonic() >= end):
                # The rest of the text still comes. A second Ctrl-C ends the program.
                connection.send({"type": "voice.stop"})
                signal.signal(signal.SIGINT, old_handler)
                is_recording = False
                print("The recording ended. Waiting for the rest of the text.")
            if not connection.has_data(TICK):
                continue
            message = connection.receive()
            if message["type"] != "voice":
                continue
            if "error" in message:
                raise ReportError(f"Voice: {message['error']}")
            if "text" not in message:  # The end.
                return " ".join(texts)
            print(f"  voice: {message['text']}")
            texts.append(message["text"].strip())
    finally:
        signal.signal(signal.SIGINT, old_handler)


def send_report(connection, report, files):
    """Send the report and its files, and return the `status` message."""
    nonce = report["nonce"]
    connection.send({"type": "ticket.create", **report, "files": [name for name, _ in files]})
    print(f"Sent the report {nonce} for {report['path']}")
    # One message for each name, in the same order as in the report.
    for name, data in files:
        text = base64.b64encode(data).decode("ascii")
        connection.send({"type": "ticket.file", "nonce": nonce, "name": name, "data": text})
        print(f"Sent {name} ({len(data)} bytes)")
    while True:
        message = connection.receive()
        if message["type"] == "error":
            raise ReportError(message["error"])
        if message["type"] == "status" and message["nonce"] == nonce:
            return message


def parse_arguments():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--state-dir", type=Path, metavar="PATH",
                        help="folder with bridge.json (default: the state folder of the app)")
    parser.add_argument("--project", type=Path, default=Path.cwd(), metavar="PATH",
                        help="project folder of the office (default: the current folder)")
    parser.add_argument("--game", default="Demo Game 0.1", metavar="NAME",
                        help="name and version of the game (default: %(default)s)")
    parser.add_argument("--scene", metavar="NAME", help="what the user played")
    parser.add_argument("--prompt", metavar="TEXT",
                        help="text of the report; the first line is the title (default: a sample)")
    parser.add_argument("--attach", type=Path, action="append", metavar="PATH",
                        help="file to send, at most 8 times (default: a sample picture and a log)")
    parser.add_argument("--nonce", type=uuid.UUID, default=uuid.uuid4(), metavar="UUID",
                        help="ID of the report; the same ID makes only one ticket (default: random)")
    parser.add_argument("--voice", type=float, metavar="SECONDS",
                        help="speak the text; it comes after --prompt, or replaces the sample")
    return parser.parse_args()


def run(args):
    files = read_files(args.attach)
    connection = Connection(args.state_dir or default_state_dir())
    print(f"Connected to 127.0.0.1:{connection.port}")
    prompt = args.prompt
    if args.voice is not None:
        spoken = record(connection, args.voice)
        prompt = "\n".join(text for text in (prompt, spoken) if text)
        if not prompt:
            raise ReportError("No text was heard, so no report was sent.")
    prompt = SAMPLE_PROMPT if prompt is None else prompt.strip()
    if not prompt:
        raise ReportError("The report has no text.")
    fields = [["Game", args.game]]
    if args.scene is not None:
        fields.append(["Scene", args.scene])
    report = {
        "nonce": str(args.nonce),
        # The app compares the complete path, without links, with the paths of its offices.
        "path": str(args.project.resolve()),
        "source": "Game",
        "title": title_of(prompt),
        "body": body_of(prompt, files),
        "fields": fields,
    }
    status = send_report(connection, report, files)
    print(f"Received {json.dumps(status)}")
    if status["status"] == "created":
        print(f"Ticket #{status['ticket']} is in the office {status['office']}.")
    elif status["status"] == "closed":
        # A real game keeps the report and sends it again later, with the same nonce.
        raise ReportError(f"No office is open for {report['path']}.")
    else:
        raise ReportError(f"The report failed: {status['error']}")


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
    except (ReportError, OSError) as error:
        print(error, file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        print("Canceled.", file=sys.stderr)
        return 130
    return 0


if __name__ == "__main__":
    sys.exit(main())

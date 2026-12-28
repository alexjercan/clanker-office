#!/usr/bin/env python3
"""React to events of Clanker Office. This example writes one line for each event to a file.

It needs only Python 3. The app starts it with the event as JSON on stdin. To use it, write
this to hooks.json in the state folder of the office, with the correct path of this file:

  {
    "whiteboard": {"on": {"todo.created": [["python3", "~/hook_example.py", "~/office-events.log"]]}},
    "tickets": {"on": {"ticket.created": [["python3", "~/hook_example.py", "~/office-events.log"]]}},
    "printer": {"on": {"file.added": [["python3", "~/hook_example.py", "~/office-events.log"]]}}
  }

The app drops the output of a hook, and stops the hook after 30 seconds. If the exit code is
not 0, the app writes a line to hooks.log in the same folder. All events are in
clanker/spec/backend-and-mcp.md, 2.11.
"""

from datetime import datetime
import json
import sys


def describe(event):
    """The text for one event, or None for an event that this example does not use."""
    name = event["event"]
    if name == "todo.created":
        todo = event["todo"]
        return f"to-do #{todo['id']}: {todo['title']}"
    if name == "ticket.created":
        ticket = event["ticket"]
        return f"ticket #{ticket['id']}: {ticket['title']}"
    if name == "file.added":
        file = event["file"]
        # A script can read the file at this path, for example to print it on paper.
        return f"file #{file['id']}: {file['path']} ({file['size']} bytes)"
    return None


def main():
    if len(sys.argv) != 2:
        print("Usage: hook_example.py LOG_FILE < EVENT_JSON", file=sys.stderr)
        return 2
    event = json.loads(sys.stdin.buffer.read())
    # The change came from a script. If a hook sends changes to the app, as office_push.py does,
    # each change starts the hook again. This check stops that loop.
    if event["origin"] == "external":
        return 0
    text = describe(event)
    if text is not None:
        time = datetime.fromtimestamp(event["at"]).isoformat(" ")
        with open(sys.argv[1], "a", encoding="utf-8") as log:
            log.write(f"{time}  {event['origin']}  {text}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())

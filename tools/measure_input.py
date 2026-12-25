"""Measure how the packaged app answers to the mouse and the keys: lost clicks, wheel steps and keys, and the time
until the picture changes. The X server has no graphics card."""

import argparse
import json
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time

from test_package import CLOCK, COMPOSER, DESK_3, SLOW_CLICK, STATE, TITLE, Screen, one_turn, session, stop, until

SCREEN = (1280, 800)
PIXEL = 4
# A longer pause is more than the slowest frame of a quiet room, and never in step with it.
PAUSE = 0.25
PAUSE_STEP = 0.013
PAUSES = 9
SAMPLES = 40
CHANGE_LIMIT = 1.0
# The text of the message box.
TEXT_LEFT = 144
TEXT_ROW = COMPOSER[1]
CELL = 6
MARKS = 30
MESSAGES = 5
LINES = 40
STEPS = 10
# The first row of a high message box.
TOP_ROW = 355
# xdotool drops the spaces.
WORDS = "the.quick.brown.fox.jumps.over.the.lazy.dog.0123456789." * 4
# The tabs of the clock window. The page of the accounts is higher, so its tabs are higher too.
ACCOUNTS_TAB = (420, 150)
OFFICE_TAB = (301, 86)
FLOOR = (30, 480)
NOWHERE = (400, 300)
# The `click` of xdotool waits after the click.
CLICK = "mousedown 1\nmouseup 1"


class Input:
    """One xdotool for all actions, so that the start of a program is no part of the time."""

    def __init__(self, screen):
        self.window = screen.window
        self.tool = subprocess.Popen(["xdotool", "-"], env=screen.env, stdin=subprocess.PIPE, text=True)

    def send(self, *actions):
        self.tool.stdin.write("".join(f"{action}\n" for action in actions))
        self.tool.stdin.flush()

    def move(self, place):
        return f"mousemove --window {self.window} {place[0]} {place[1]}"

    def close(self):
        self.tool.stdin.close()
        assert self.tool.wait(timeout=20) == 0


class Office:
    """The app with one agent, and the memory of its screen."""

    def __init__(self, screen, memory, state):
        self.screen = screen
        self.memory = memory
        self.state = state
        self.input = Input(screen)

    def picture(self):
        """The X server writes each new picture into this file. A header is in front of the pixels."""
        size = SCREEN[0] * SCREEN[1] * PIXEL
        with self.memory.open("rb") as file:
            file.seek(-size, 2)
            return file.read(size)

    def sent(self):
        """Send the message. Returns the text that arrived."""
        [file] = self.state.glob(f"{STATE}/*/transcripts/agent-1.jsonl")
        before = file.stat().st_size
        self.screen.key("Return")

        def message():
            complete = file.read_bytes()[before:].rpartition(b"\n")[0]
            records = map(json.loads, complete.splitlines())
            return next((record["text"] for record in records if record.get("type") == "user"), None)

        found = until("the message", message)
        time.sleep(PAUSE)
        return found

    def times(self, name, actions, count=SAMPLES):
        """Print the time from each action to the next picture."""
        found = []
        for at in range(count):
            time.sleep(PAUSE + (at % PAUSES) * PAUSE_STEP)
            before, start = self.picture(), time.monotonic()
            self.input.send(actions[at % len(actions)])
            while time.monotonic() - start < CHANGE_LIMIT:
                if self.picture() != before:
                    found.append(1000 * (time.monotonic() - start))
                    break
        found.sort()
        middle, late = statistics.median(found), found[int(0.95 * len(found))]
        print(f"{name:28} p50 {middle:5.1f} ms  p95 {late:5.1f} ms  max {found[-1]:5.1f} ms"
              f"  ({len(found)} of {count})", flush=True)


def marks(office, pause):
    """Click between two characters of the message, move on at once, and type a letter there. A lost click puts the
    letter at another place. The clicks go from the right to the left, so the places stay the same."""
    good = 0
    for _ in range(MESSAGES):
        office.screen.click(COMPOSER)
        office.input.send(f"type --delay 20 {'.' * (2 * MARKS)}")
        time.sleep(3)
        for mark in reversed(range(MARKS)):
            place = (TEXT_LEFT + CELL * (2 * mark + 1), TEXT_ROW)
            office.input.send(office.input.move(place), CLICK, office.input.move(NOWHERE), "key --delay 0 x")
            time.sleep(pause)
        time.sleep(1)
        # Between which dots the letters are.
        good += office.sent().split(".")[1::2].count("x")
    return good


def scrolled(office, delay):
    """The first line that is visible after some steps of the wheel."""
    office.screen.click(COMPOSER)
    for line in range(LINES):
        office.input.send(f"type --delay 5 {line:02}", "key shift+Return")
    time.sleep(3)
    office.input.send(office.input.move(COMPOSER), f"click --repeat {STEPS} --delay {delay} 4")
    time.sleep(1.5)
    office.screen.save(f"wheel-{delay}")
    office.screen.click((TEXT_LEFT, TOP_ROW))
    office.input.send("type x")
    time.sleep(0.5)
    text = office.sent()
    return int(text.partition("x")[2][:2])


def measure(office):
    total = MESSAGES * MARKS
    print(f"{'short clicks':28} {marks(office, 0.06)} of {total}", flush=True)
    print(f"{'short clicks in a burst':28} {marks(office, 0)} of {total}", flush=True)
    slow, fast = (scrolled(office, delay) for delay in (100, 0))
    print(f"{'wheel':28} line {slow} after {STEPS} slow steps, line {fast} after {STEPS} fast steps", flush=True)
    office.screen.click(COMPOSER)
    office.input.send(f"type --delay 0 {WORDS}")
    time.sleep(2)
    typed = office.sent()
    print(f"{'fast text':28} {len(typed)} of {len(WORDS)} characters,"
          f" {'the same text' if typed == WORDS else 'another text'}", flush=True)

    office.screen.click(COMPOSER)
    office.input.send(office.input.move(NOWHERE))
    office.times("key to picture", ["type a"])
    office.screen.key("ctrl+a")
    office.screen.key("BackSpace")
    office.screen.key("Escape")
    office.times("move to picture, quiet room", [office.input.move(DESK_3), office.input.move(FLOOR)])
    office.screen.click(CLOCK)
    clicks = [f"{office.input.move(tab)}\n{CLICK}" for tab in (ACCOUNTS_TAB, OFFICE_TAB)]
    office.times("click to picture", clicks)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=lambda path: Path(path).resolve(), help="the Nix package or the AppImage")
    parser.add_argument("fake", type=lambda path: Path(path).resolve(), help="the example fake_claude")
    arguments = parser.parse_args()
    package = arguments.package
    program = package / "bin/office" if package.is_dir() else package
    pictures = Path(__file__).resolve().parent.parent / "target/captures/input"
    width, height = SCREEN
    with tempfile.TemporaryDirectory(prefix="office-input-") as folder, subprocess.Popen(
        ["Xvfb", "-displayfd", "1", "-screen", "0", f"{width}x{height}x24", "-nolisten", "tcp", "-noreset",
         "-fbdir", folder], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
    ) as server:
        work = Path(folder)
        for name in ["home", "tmp", "bin", "workspace"]:
            (work / name).mkdir(mode=0o700)
        shutil.copy(arguments.fake, work / "bin/claude")
        screen = Screen(f":{server.stdout.readline().strip()}", pictures)
        screen.hold = SLOW_CLICK
        app = subprocess.Popen([program, "."], cwd=work / "workspace", env=session(work, screen.env["DISPLAY"]),
                               stdin=subprocess.DEVNULL)
        try:
            screen.find(TITLE)
            time.sleep(2)
            state = work / "home/.local/state"
            one_turn(screen, lambda: state, "input")
            office = Office(screen, work / "Xvfb_screen0", state)
            measure(office)
            office.input.close()
        finally:
            stop(work, app)
            try:
                app.wait(timeout=30)
            finally:
                app.kill()
                server.terminate()


if __name__ == "__main__":
    main()

"""Measure the CPU time of the packaged app while nobody uses it. The X server has no graphics card."""

import argparse
from collections import Counter
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from test_package import SLOW_CLICK, TITLE, Screen, children, one_turn, session, stop, until

SECONDS = 60
# A new agent walks through the room first. That draws 60 pictures in a second.
SETTLE = 20
SLEEP_AFTER = "OFFICE_IDLE_SLEEP_SECS"
TICKS = os.sysconf("SC_CLK_TCK")
# Mesa draws with these threads if there is no graphics card.
DRAWING = "llvmpipe"


def used(process):
    """The CPU seconds of each kind of thread."""
    total = Counter()
    for task in Path(f"/proc/{process}/task").iterdir():
        name, _, rest = (task / "stat").read_text().partition("(")[2].rpartition(")")
        fields = rest.split()
        total[DRAWING if name.startswith(DRAWING) else "app"] += (int(fields[11]) + int(fields[12])) / TICKS
    return total


def measure(process, name):
    time.sleep(SETTLE)
    before, start = used(process), time.monotonic()
    time.sleep(SECONDS)
    after, passed = used(process), time.monotonic() - start
    app, drawing = (100 * (after[kind] - before[kind]) / passed for kind in ("app", DRAWING))
    status = Path(f"/proc/{process}/status").read_text()
    memory = int(status.partition("VmRSS:")[2].split()[0]) / 1024
    print(f"{name:32} {app:5.1f} % app {drawing:5.1f} % drawing threads {memory:6.0f} MiB", flush=True)


def run(program, fake, sleeps):
    with tempfile.TemporaryDirectory(prefix="office-idle-") as folder, subprocess.Popen(
        ["Xvfb", "-displayfd", "1", "-screen", "0", "1280x800x24", "-nolisten", "tcp", "-noreset"],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
    ) as server:
        work = Path(folder)
        for name in ["home", "tmp", "bin", "workspace"]:
            (work / name).mkdir(mode=0o700)
        shutil.copy(fake, work / "bin/claude")
        screen = Screen(f":{server.stdout.readline().strip()}", work / "pictures")
        screen.hold = SLOW_CLICK
        env = session(work, screen.env["DISPLAY"]) | ({SLEEP_AFTER: "5"} if sleeps else {})
        app = subprocess.Popen([program, "."], cwd=work / "workspace", env=env, stdin=subprocess.DEVNULL)
        try:
            screen.find(TITLE)
            if not sleeps:
                measure(app.pid, "empty room")
            one_turn(screen, lambda: work / "home/.local/state", "idle")
            if sleeps:
                until("the end of the CLI", lambda: "/claude" not in str(children(work)))
                measure(app.pid, "window of a sleeping agent")
            else:
                measure(app.pid, "window of an idle agent")
            screen.key("Escape")
            measure(app.pid, "room with a sleeping agent" if sleeps else "room with an idle agent")
        finally:
            stop(work, app)
            try:
                app.wait(timeout=30)
            finally:
                app.kill()
                server.terminate()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=lambda path: Path(path).resolve())
    parser.add_argument("fake", type=lambda path: Path(path).resolve(), help="the example fake_claude")
    arguments = parser.parse_args()
    for sleeps in (False, True):
        run(arguments.package / "bin/office", arguments.fake, sleeps)


if __name__ == "__main__":
    main()

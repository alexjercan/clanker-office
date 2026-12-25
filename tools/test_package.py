"""Start a package in an X server without a screen, hire an agent, and get one answer of a fake Claude Code.

The app gets only the variables of a desktop session. It starts in a folder that is not its own."""

import argparse
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time
import zipfile

LIMIT = 90
MOMENT = 0.5
# The second name comes from the wrapper of Nix.
OFFICE_NAMES = ("office", ".office-wrapped")
STATE = "clanker-office-v2"
TITLE = "^workspace - Office$"
# Places in the window with its first size.
DESK_3 = (400, 145)
FORM_NAME = (300, 118)
FORM_HIRE = (804, 449)
COMPOSER = (400, 440)


def until(what, found):
    end = time.monotonic() + LIMIT
    while time.monotonic() < end:
        if value := found():
            return value
        time.sleep(0.1)
    raise AssertionError(f"not in time: {what}")


class Screen:
    def __init__(self, display, pictures):
        self.env = os.environ | {"DISPLAY": display}
        self.pictures = pictures
        self.window = None

    def run(self, *arguments):
        return subprocess.run(arguments, env=self.env, capture_output=True, text=True, timeout=20)

    def xdo(self, *arguments):
        done = self.run("xdotool", *map(str, arguments))
        assert done.returncode == 0, (arguments, done.stderr)

    def find(self, title):
        def search():
            found = self.run("xdotool", "search", "--onlyvisible", "--name", title)
            return found.stdout.split()[:1] if found.returncode == 0 else None

        self.window = until(f"the window {title}", search)[0]
        self.xdo("windowfocus", "--sync", self.window)

    def click(self, place):
        self.xdo("mousemove", "--window", self.window, *place)
        for action in ("mousedown", "mouseup"):
            time.sleep(0.1)
            self.xdo(action, 1)
        time.sleep(MOMENT)

    def key(self, key):
        self.xdo("keydown", key)
        time.sleep(0.1)
        self.xdo("keyup", key)
        time.sleep(MOMENT)

    def write(self, text):
        self.xdo("type", "--delay", 60, text)
        time.sleep(MOMENT)

    def save(self, name):
        self.pictures.mkdir(parents=True, exist_ok=True)
        self.run("import", "-window", self.window, str(self.pictures / f"{name}.png"))


def one_turn(screen, state, name):
    """Hire Ada on a new project and talk to her."""
    screen.click(DESK_3)
    screen.click(FORM_NAME)
    screen.write("Ada")
    # The form offers only the installed tools, so Claude Code is the first.
    screen.save(f"{name}-form")
    screen.click(FORM_HIRE)
    screen.key("3")
    screen.click(COMPOSER)
    screen.write("Hello")
    screen.key("Return")

    def answer():
        files = state().glob(f"{STATE}/*/transcripts/agent-1.jsonl") if state() else []
        return any("Echo: Hello" in file.read_text() for file in files)

    try:
        until("the answer", answer)
    finally:
        screen.save(f"{name}-answer")


def children(folder):
    """The processes of the test, by the folder in their variables."""
    found = []
    for process in Path("/proc").iterdir():
        try:
            if str(folder).encode() in (process / "environ").read_bytes():
                found.append((process.name, (process / "cmdline").read_bytes().replace(b"\0", b" ").decode()))
        except OSError:
            pass  # It ended, or it belongs to another user.
    return [entry for entry in found if entry[1] and "dbus" not in entry[1]]


def stop(work, app):
    """End Office itself. The extracting AppImage only waits for it, and it does not pass on a signal."""
    office = [int(process) for process, command in children(work) if Path(command.split()[0]).name in OFFICE_NAMES]
    for process in office or [app.pid]:
        os.kill(process, signal.SIGTERM)


def session(work, display):
    """The variables of a desktop session."""
    variables = {"DISPLAY": display, "HOME": work / "home", "TMPDIR": work / "tmp", "XDG_RUNTIME_DIR": work / "tmp",
                 "USER": "user", "LANG": "C.UTF-8", "PATH": f"{work / 'bin'}:/run/current-system/sw/bin:/usr/bin:/bin"}
    return {name: str(value) for name, value in variables.items()}


def test_linux(program, screen, work, fake, name, more):
    env = session(work, screen.env["DISPLAY"]) | more
    shutil.copy(fake, work / "bin/claude")
    with (work / "app.log").open("wb") as log, subprocess.Popen(
        [program, "."], cwd=work / "workspace", env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log,
    ) as app:
        try:
            screen.find(TITLE)
            time.sleep(2)
            one_turn(screen, lambda: work / "home/.local/state", name)
            assert "/claude" in str(children(work)), children(work)
        finally:
            stop(work, app)
        assert app.wait(timeout=30) == 0, app.returncode
    until("all processes end", lambda: not children(work))
    assert not list((work / "tmp").glob("appimage*")), "the extracted files are still there"


def test_missing_resources(program, work):
    """The same program without its files says what is missing."""
    lonely = work / "lonely/bin"
    lonely.mkdir(parents=True)
    shutil.copy(program, lonely / "office")
    done = subprocess.run([lonely / "office"], cwd=work, env=session(work, ":0"), capture_output=True, text=True, timeout=20)
    assert done.returncode == 1 and "share/office" in done.stderr, done
    print(f"  without files: {done.stderr.strip()}")


def test_windows(archive, screen, work, fake):
    install = work / "install t\u00e9st"
    with zipfile.ZipFile(archive) as package:
        package.extractall(install)
    shutil.copy(fake, work / "bin/claude.exe")
    prefix = work / "wine"
    env = os.environ | {
        "DISPLAY": screen.env["DISPLAY"], "WINEPREFIX": str(prefix), "WINEDEBUG": "-all", "LIBGL_ALWAYS_SOFTWARE": "1",
        "WINEDLLOVERRIDES": "mscoree,mshtml=", "WINEPATH": f"Z:{work / 'bin'}".replace("/", "\\"),
    }
    env.pop("WAYLAND_DISPLAY", None)
    subprocess.run(["wineboot", "--init"], env=env, check=True, capture_output=True, timeout=LIMIT)

    def state():
        return next((prefix / "drive_c/users").glob("*/AppData/Local/clanker-office-v2/recent.json"), None)

    with (work / "app.log").open("wb") as log, subprocess.Popen(
        ["wine", str(install / "Office/bin/office.exe"), "."], cwd=work / "workspace", env=env,
        stdin=subprocess.DEVNULL, stdout=log, stderr=log,
    ) as app:
        try:
            screen.find(TITLE)
            time.sleep(2)
            saved = until("the list of projects", state)
            assert "workspace" in saved.read_text()
            one_turn(screen, lambda: saved.parents[1], "windows")
        finally:
            # This is the close button. A failed test ends the complete Wine session.
            closed = screen.window and screen.run("xdotool", "key", "--window", screen.window, "alt+F4")
            try:
                app.wait(timeout=20)
            except subprocess.TimeoutExpired:
                print(f"  office.exe did not close: {closed}")
                subprocess.run(["wineserver", "-k"], env=env, timeout=30)
                app.wait(timeout=10)
                raise
        assert app.returncode == 0, app.returncode
    subprocess.run(["wineserver", "-k"], env=env, timeout=30)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=["nix", "appimage", "windows"])
    parser.add_argument("package", type=lambda path: Path(path).resolve())
    parser.add_argument("fake", type=lambda path: Path(path).resolve(), help="the example fake_claude")
    arguments = parser.parse_args()
    runs = {"nix": [{}], "appimage": [{}, {"APPIMAGE_EXTRACT_AND_RUN": "1"}], "windows": [{}]}
    for more in runs[arguments.kind]:
        with tempfile.TemporaryDirectory(prefix="office-package-") as folder, subprocess.Popen(
            ["Xvfb", "-displayfd", "1", "-screen", "0", "1280x800x24", "-nolisten", "tcp", "-noreset"],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
        ) as server:
            work = Path(folder)
            for name in ["home", "tmp", "bin", "workspace"]:
                (work / name).mkdir(mode=0o700)
            try:
                pictures = Path(__file__).resolve().parent.parent / "target/captures/package"
                screen = Screen(f":{server.stdout.readline().strip()}", pictures)
                if arguments.kind == "windows":
                    test_windows(arguments.package, screen, work, arguments.fake)
                elif arguments.kind == "appimage":
                    test_linux(arguments.package, screen, work, arguments.fake, "appimage", more)
                else:
                    program = arguments.package / "bin/office"
                    test_missing_resources(program, work)
                    test_linux(program, screen, work, arguments.fake, "nix", more)
            except BaseException:
                log = work / "app.log"
                print(log.read_text(errors="replace")[-4000:] if log.exists() else "no log")
                raise
            finally:
                server.terminate()
        print(f"PASS: {arguments.kind} {more or ''}")


if __name__ == "__main__":
    main()

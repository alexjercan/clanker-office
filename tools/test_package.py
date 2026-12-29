"""Start a package in an X server without a screen, hire an agent, and get one answer of a fake Claude Code.
Then send a comment through the browser host of the package, as a browser does. On Windows, dictate a message too.

The app gets only the variables of a desktop session. It starts in a folder that is not its own."""

import argparse
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import shutil
import signal
import struct
import subprocess
import tempfile
import threading
import time
import zipfile

import fake_microphone

LIMIT = 90
MOMENT = 0.5
# The second name comes from the wrapper of Nix.
OFFICE_NAMES = ("office", ".office-wrapped")
STATE = "clanker-office-v2"
HOST_NAME = "com.clanker.office_design"
MANIFEST = Path(__file__).resolve().parent.parent / "extension/manifest.chromium.json"
# A package that loses short clicks gets this many seconds between down and up, if a tool only prepares it.
SLOW_CLICK = 0.1
TITLE = "^workspace - Office$"
# Places in the window with its first size.
DESK_3 = (112, 241)
FORM_NAME = (300, 118)
FORM_HIRE = (804, 449)
COMPOSER = (400, 440)
MIC = (765, 440)
CLOCK = (432, 16)
ACCOUNTS = (420, 150)
DICTATION = (539, 87)
SPEECH_URL = (500, 263)
SAVE_SPEECH = (681, 428)
SPEECH = "hello world"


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
        # The seconds between down and up. At zero, the app gets both at once.
        self.hold = 0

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
        self.xdo("mousemove", "--window", self.window, *place, "mousedown", 1, "sleep", self.hold, "mouseup", 1)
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


def transcript_has(state, text):
    files = state.glob(f"{STATE}/*/transcripts/agent-1.jsonl") if state else []
    return any(text in file.read_text() for file in files)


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

    try:
        until("the answer", lambda: transcript_has(state(), "Echo: Hello"))
    finally:
        screen.save(f"{name}-answer")


def one_comment(manifest, run, env, state):
    """Start the host of a manifest as Chromium does, and send a comment to Ada."""
    manifest = json.loads(manifest)
    [origin] = manifest["allowed_origins"]
    assert manifest["name"] == HOST_NAME and manifest["type"] == "stdio", manifest
    assert len(origin) == len("chrome-extension:///") + 32, origin
    with subprocess.Popen([*run, manifest["path"], origin, "--parent-window=0"], env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as host:

        def send(message):
            data = json.dumps(message).encode()
            # The line ends make the length 0x0D0A1A. A text mode changes each of these bytes.
            data += b"\r\n" * ((0x0D0A1A - len(data)) // 2)
            data += b" " * (0x0D0A1A - len(data))
            host.stdin.write(struct.pack("<I", len(data)) + data)
            host.stdin.flush()

        def receive():
            size, = struct.unpack("<I", host.stdout.read(4))
            message = json.loads(host.stdout.read(size))
            assert message["type"] != "error", message
            return message

        send({"type": "floors.list"})
        [floor] = receive()["floors"]
        send({"type": "browser.send", "nonce": "00000000-0000-0000-0000-000000000001", "floor": floor["id"],
              "path": floor["path"], "prompt": "Make it red", "url": "https://example.com/",
              "target": {"selector": "button", "text": "Buy", "html": "<button>Buy</button>", "html_length": 20}})
        status = receive()
        assert (status["status"], status.get("ticket"), status.get("office")) == ("created", 1, floor["name"]), status
        # The team lead gets the ticket. The fake tool only repeats the text.
        until("the ticket in the transcript", lambda: transcript_has(state, "Echo: Clanker gave you ticket #1"))
        host.stdin.close()
        assert host.wait(timeout=20) == 0, host.returncode


class SpeechService(BaseHTTPRequestHandler):
    """It hears the same words in each recording."""

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        body = json.dumps({"text": SPEECH}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def one_dictation(screen, state, name):
    """Set the service on the page of the clock, then speak a message to Ada. Her window is open."""
    with HTTPServer(("127.0.0.1", 0), SpeechService) as service:
        threading.Thread(target=service.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{service.server_port}/"
        screen.key("Escape")
        screen.click(CLOCK)
        screen.click(ACCOUNTS)
        screen.click(DICTATION)
        screen.click(SPEECH_URL)
        screen.key("ctrl+a")
        screen.write(url)
        screen.click(SAVE_SPEECH)
        until("the saved service", lambda: any(url in file.read_text() for file in state.glob(f"{STATE}/voice.json")))
        time.sleep(3)
        screen.save(f"{name}-dictation-page")
        screen.key("Escape")
        screen.key("3")
        screen.click(COMPOSER)
        screen.write("Say ")
        screen.click(MIC)
        time.sleep(1)
        screen.click(MIC)
        time.sleep(3)
        screen.save(f"{name}-dictation-text")
        screen.click(COMPOSER)
        screen.key("Return")
        until("the answer to the speech", lambda: transcript_has(state, f"Echo: Say {SPEECH}"))
        service.shutdown()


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


def software_driver():
    """The Mesa of the ci shell, for the package of Nix. Only NixOS has a driver where that package looks.
    The other libraries of the shell stay away, so a library that the package does not have is an error.
    The AppImage has its own Mesa, so it gets nothing."""
    drivers = os.environ.get("LIBGL_DRIVERS_PATH")
    assert drivers, "Start this test in the shell ci of the flake."
    return {"LD_LIBRARY_PATH": str(Path(drivers).parent), "LIBGL_DRIVERS_PATH": drivers, "LIBGL_ALWAYS_SOFTWARE": "1",
            "__GLX_VENDOR_LIBRARY_NAME": "mesa"}


def test_linux(program, screen, work, fake, name, more):
    env = session(work, screen.env["DISPLAY"]) | more
    shutil.copy(fake, work / "bin/claude")
    # Only a browser with a profile gets the host.
    profile = work / "home/.config/chromium"
    profile.mkdir(parents=True)
    with (work / "app.log").open("wb") as log, subprocess.Popen(
        [program, "."], cwd=work / "workspace", env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log,
    ) as app:
        try:
            screen.find(TITLE)
            time.sleep(2)
            one_turn(screen, lambda: work / "home/.local/state", name)
            assert "/claude" in str(children(work)), children(work)
            manifest = profile / f"NativeMessagingHosts/{HOST_NAME}.json"
            one_comment(manifest.read_text(), [], env, work / "home/.local/state")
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
    } | fake_microphone.write(work / "microphone")
    env.pop("WAYLAND_DISPLAY", None)
    subprocess.run(["wineboot", "--init"], env=env, check=True, capture_output=True, timeout=LIMIT)

    # Edge has a profile. The folder of the user has the name of the user.
    [data] = [path for path in (prefix / "drive_c/users").glob("*/AppData/Local") if path.parts[-3] != "Public"]
    (data / "Microsoft/Edge/User Data").mkdir(parents=True)

    def registered(browser):
        key = rf"HKCU\Software\{browser}\NativeMessagingHosts\{HOST_NAME}"
        done = subprocess.run(["wine", "reg", "query", key, "/ve"], env=env, capture_output=True, text=True, timeout=LIMIT)
        return done.stdout.split("REG_SZ")[1].strip() if done.returncode == 0 else None

    def unix_path(path):
        done = subprocess.run(["winepath", "-u", path], env=env, capture_output=True, text=True, timeout=LIMIT)
        return Path(done.stdout.strip())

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
            assert registered("Mozilla") and not registered("Chromium") and not registered(r"Google\Chrome")
            manifest = unix_path(registered(r"Microsoft\Edge"))
            assert manifest.parent == data / "clanker-office-design", manifest
            extension = json.loads((manifest.parent / "chromium/manifest.json").read_text())
            assert extension == json.loads(MANIFEST.read_text())
            one_comment(manifest.read_text(), ["wine"], env, data)
            one_dictation(screen, data, "windows")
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
                    test_linux(program, screen, work, arguments.fake, "nix", software_driver())
            except BaseException:
                log = work / "app.log"
                print(log.read_text(errors="replace")[-4000:] if log.exists() else "no log")
                raise
            finally:
                server.terminate()
        print(f"PASS: {arguments.kind} {more or ''}")


if __name__ == "__main__":
    main()

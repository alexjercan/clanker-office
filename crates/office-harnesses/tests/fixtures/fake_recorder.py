"""A fake pw-record. It plays one file and then waits."""

import os
from pathlib import Path
import signal
import sys

assert sys.argv[1:] == ["--raw", "--format", "s16", "--rate", "16000", "--channels", "1", "-"]
state = Path(os.environ["FAKE_STATE"])
mode = os.environ.get("FAKE_MODE")
if mode == "missing":
    sys.exit(1)
if mode == "tail":
    # A real recorder writes its last samples when it stops.
    def stop(*_):
        sys.stdout.buffer.write((state / "tail").read_bytes())
        sys.stdout.buffer.flush()
        os._exit(0)

    signal.signal(signal.SIGTERM, stop)
(state / "pids").write_text(str(os.getpid()))
sys.stdout.buffer.write((state / "pcm").read_bytes())
sys.stdout.buffer.flush()
(state / "written").touch()
while True:
    signal.pause()

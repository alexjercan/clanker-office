"""Write the settings of ALSA for a microphone that is not real: `file` gives samples, `none` has no input.

Wine uses it, so a test never opens the microphone of the user."""

import array
from pathlib import Path
import sys

SECONDS = 60
RATE = 16000
# The device has 32 bits, because ALSA reads the file in good parts only below a converter.
SETTINGS = """pcm.!default {{
    type linear
    slave {{ pcm speech format S32_LE }}
}}
pcm.speech {{
    type file
    slave.pcm {{ type null }}
    file "/dev/null"
    infile "{speech}"
    format "raw"
}}
"""


def write(folder):
    """The variables that keep Wine away from the sound of the user."""
    folder = Path(folder).resolve()
    runtime = folder / "runtime"
    runtime.mkdir(mode=0o700, parents=True, exist_ok=True)
    speech = folder / "speech.raw"
    # Each sample is one higher than the last one.
    speech.write_bytes(array.array("I", ((at & 0xFFFF) << 16 for at in range(RATE * SECONDS))).tobytes())
    (folder / "none.conf").write_text("")
    (folder / "file.conf").write_text(SETTINGS.format(speech=speech))
    return {"XDG_RUNTIME_DIR": str(runtime), "PULSE_SERVER": f"unix:{runtime}/none",
            "ALSA_CONFIG_PATH": str(folder / "file.conf")}


if __name__ == "__main__":
    write(sys.argv[1])

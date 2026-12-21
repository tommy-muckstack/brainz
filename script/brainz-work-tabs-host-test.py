"""Run only the packaged native-message entry point, without installing a host."""
import json
import struct
import subprocess
import sys
from pathlib import Path

origin = "chrome-extension://lgmbocliiljeenbbeeccbdlkjdlapdgo/"
binary = Path(sys.argv[1]) / "Contents/MacOS/brainz"
for payload in (b"{}", b"\xff", b"x" * 32769):
    response = subprocess.run(
        [binary, origin],
        timeout=30,
        capture_output=True,
        input=struct.pack("=I", len(payload)) + payload,
        check=True,
    ).stdout
    assert struct.unpack("=I", response[:4])[0] == len(response) - 4
    assert json.loads(response[4:]) == {"ok": False}
print("Rejected invalid, non-UTF-8 and oversized host frames")

#!/usr/bin/env python3
"""Check the packaged Steam artwork helper on ordinary, private raster files.

Run on each native architecture, or in a full-system guest of that architecture.
With qemu-user the emulated helper and the host ImageMagick use different ABIs;
Bubblewrap would apply the foreign seccomp program to the host decoder.
"""

import base64
from pathlib import Path
import platform
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
MAGICK = "/usr/bin/magick"


def run(argv, data=None):
    return subprocess.run(argv, input=data, capture_output=True, check=True, timeout=10).stdout


def check_bands(frame, width, height, top, bottom):
    assert run([MAGICK, "identify", "-format", "%wx%h", "BMP:-"], frame) == f"{width}x{height}".encode()
    pixels = run([MAGICK, "BMP:-", "-depth", "8", "RGBA:-"], frame)
    assert len(pixels) == width * height * 4
    for y, color in ((height // 4, top), (3 * height // 4, bottom)):
        index = 4 * (y * width + width // 2)
        # JPEG chroma conversion can round a colour channel by a few levels.
        assert all(abs(a - b) <= 3 for a, b in zip(pixels[index : index + 3], color, strict=True))
        assert pixels[index + 3] == 255


def check_formats(helper, folder):
    asset = folder / "cover"
    rgba = bytes((200, 100, 50, 0, 40, 160, 100, 128, 60, 90, 190, 255, 80, 120, 30, 255))
    run([MAGICK, "-size", "2x2", "-depth", "8", "RGBA:-", "-set", "comment", "Steam metadata", f"PNG32:{asset}"], rgba)
    frame = base64.b64decode(run([helper, "steam-art", asset]), validate=True)
    # Replace the source before opening the result. Geometry, transparency and
    # all four corner colours must survive, while source metadata must not.
    run([MAGICK, "-size", "600x450", "xc:#408050", "xc:#bd6432", "-append", f"JPEG:{asset}"])
    assert frame.startswith(b"BM") and b"Steam metadata" not in frame
    assert run([MAGICK, "BMP:-", "-depth", "8", "RGBA:-"], frame) == rgba
    jpeg = base64.b64decode(run([helper, "steam-art", asset]), validate=True)
    check_bands(jpeg, 256, 384, (64, 128, 80), (189, 100, 50))
    run(
        [
            MAGICK,
            "-size",
            "256x128",
            "xc:#2060c0",
            "xc:#a04060",
            "-append",
            "-define",
            "icon:auto-resize=16,32,256",
            f"ICO:{asset}",
        ]
    )
    assert run([MAGICK, "identify", "-format", "%wx%h\n", f"ICO:{asset}"]).splitlines() == [
        b"16x16",
        b"32x32",
        b"256x256",
    ]
    ico = base64.b64decode(run([helper, "steam-art", asset]), validate=True)
    check_bands(ico, 256, 256, (32, 96, 192), (160, 64, 96))
    asset.write_bytes(b"P6\n1 1\n255\nabc")
    refused = subprocess.run([helper, "steam-art", asset], capture_output=True, timeout=10, check=False)
    assert (refused.returncode, refused.stdout, refused.stderr) == (1, b"", b"")
    asset.unlink()
    missing = subprocess.run([helper, "steam-art", asset], capture_output=True, timeout=10, check=False)
    assert (missing.returncode, missing.stdout, missing.stderr) == (1, b"", b"")
    print(
        f"PASS Steam artwork ({helper.parent.name}): RGBA pixels, source replacement, 600x900 JPEG, multi-frame 256x256 ICO and fallback"
    )


def main():
    arch = platform.machine()
    with tempfile.TemporaryDirectory(prefix="foamy-steam-art-") as scratch:
        check_formats(ROOT / "bin" / arch / "foamy-menu-search", Path(scratch))


if __name__ == "__main__":
    main()

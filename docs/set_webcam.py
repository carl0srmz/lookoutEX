#!/usr/bin/env python3
"""Put a picture into the README's sample frame as the webcam, then commit it.

usage: docs/set_webcam.py PICTURE.png|.webp   (needs ImageMagick)

Use a picture of yourself, or of someone who agreed to be shown.
"""
import subprocess
import sys
from pathlib import Path

FRAME = "docs/screenshots/frame.png"

if len(sys.argv) != 2:
    sys.exit(__doc__)
picture = Path(sys.argv[1]).resolve()
if not picture.is_file():
    sys.exit(f"no such file: {picture}")
root = Path(__file__).resolve().parent.parent


def run(*command):
    subprocess.run(command, cwd=root, check=True)


# The app's own placement: bottom-right, within a quarter of the 1280x800 frame.
run("magick", "docs/demo/base.png", "(", f"{picture}[0]", "-resize", "320x200", ")",
    "-gravity", "southeast", "-geometry", "+20+20", "-composite", "-strip", FRAME)
run("git", "add", FRAME)
if subprocess.run(["git", "diff", "--cached", "--quiet", "--", FRAME], cwd=root).returncode == 0:
    sys.exit("the frame already shows that picture; nothing to commit")
run("git", "commit", "-m", "update", "--", FRAME)
print("Committed. To publish it: git push origin HEAD:main")

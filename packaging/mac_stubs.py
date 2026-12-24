#!/usr/bin/env python3
"""Write linker stubs for macOS system libraries, for linking without Xcode.

usage: mac_stubs.py OUT_DIR NM REFERENCE...

A stub only says which library a symbol is in. That is read, with llvm's `nm`,
from the imports of REFERENCE: Mac programs linked by Apple's own tools.
"""
import collections
import re
import subprocess
import sys
from pathlib import Path

out, nm, *references = sys.argv[1:]

# What the references don't use themselves.
EXTRA = {
    "Foundation": [], "AVFoundation": [], "CoreMedia": [], "CoreVideo": [], "IOKit": [], "ScreenCaptureKit": [],
    "ImageIO": [], "AVFAudio": [], "MediaToolbox": [], "CoreAudio": [], "CoreData": [], "CoreImage": [], "CloudKit": [],
    "Cocoa": [], "CoreServices": [], "ApplicationServices": [], "Security": [], "SystemConfiguration": [],
}
symbols = collections.defaultdict(set)
for name, extra in EXTRA.items():
    symbols[name].update(extra)
for reference in references:
    listing = subprocess.run([nm, "-m", "-u", reference], capture_output=True, text=True, check=True).stdout
    for symbol, library in re.findall(r"external (?:\[.*?\] )?(\S+) \(from (\S+)\)", listing):
        if "swift" not in library.lower() and not symbol.startswith("_$s"):
            symbols[library].add(symbol)

VERSIONS = {"AppKit": "C", "Foundation": "C"}
for library, names in sorted(symbols.items()):
    if library in ("libSystem", "libc++"):
        continue  # zig brings these
    if library.startswith("lib"):
        path = {"libobjc": "usr/lib/libobjc.A.dylib", "libiconv": "usr/lib/libiconv.2.dylib"}.get(library, f"usr/lib/{library}.dylib")
        install, stub = "/" + path, Path(out, "usr/lib", library.split(".")[0] + ".tbd")
    else:
        base = f"System/Library/Frameworks/{library}.framework"
        install = f"/{base}/Versions/{VERSIONS.get(library, 'A')}/{library}"
        stub = Path(out, base, library + ".tbd")
    plain = sorted(n for n in names if not n.startswith(("_OBJC_CLASS_$_", "_OBJC_METACLASS_$_", "_OBJC_EHTYPE_$_", "_OBJC_IVAR_$_")))
    # A class always comes with its metaclass.
    classes = sorted({n.split("$_", 1)[1] for n in names if n.startswith(("_OBJC_CLASS_$_", "_OBJC_METACLASS_$_"))})
    quote = lambda items: ", ".join(f"'{i}'" for i in items)
    stub.parent.mkdir(parents=True, exist_ok=True)
    stub.write_text(
        "--- !tapi-tbd\ntbd-version: 4\ntargets: [ x86_64-macos, arm64-macos ]\n"
        f"install-name: '{install}'\ncurrent-version: 1\ncompatibility-version: 1\n"
        "exports:\n  - targets: [ x86_64-macos, arm64-macos ]\n"
        f"    symbols: [ {quote(plain)} ]\n    objc-classes: [ {quote(classes)} ]\n...\n")
    print(f"{library}: {len(names)}")

"""Check release binaries on their build host before uploading artifacts."""

import hashlib
import os
import plistlib
import struct
import sys
import tomllib
from pathlib import Path
from zipfile import ZipFile

version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
if os.getenv("GITHUB_REF_TYPE") == "tag" and os.environ["GITHUB_REF_NAME"] != f"v{version}":
    raise ValueError("Tag does not match Cargo.toml")

if sys.platform == "win32":
    app = Path("../Ferry.exe").read_bytes()
    helper = Path("../anisette-server.exe").read_bytes()
    pe, = struct.unpack_from("<I", app, 60)
    if app[pe:pe+6] != b"PE\0\0\x64\x86" or struct.unpack_from("<H", app, pe+92)[0] != 2:
        raise ValueError("Expected Windows x64 GUI executable")
    if app.count(helper) != 1:
        raise ValueError("Expected one embedded helper")
    if b"Ferry requires --v3-only" not in helper or hashlib.sha256(helper).hexdigest().encode() not in app:
        raise ValueError("Helper or pinned digest mismatch")
else:
    with ZipFile(f"dist/Ferry-{version}-macOS-arm64.zip") as archive:
        info = plistlib.loads(archive.read("Ferry.app/Contents/Info.plist"))
        if info["CFBundleVersion"] != version or info["CFBundleIdentifier"] != "local.myloader.desktop":
            raise ValueError("Unexpected Mac bundle")
        app = archive.read("Ferry.app/Contents/MacOS/Ferry")
        if app[:8] != bytes.fromhex("cffaedfe0c000001"):
            raise ValueError("Expected Apple Silicon executables")
        if any(Path(name).name == "anisette-server" for name in archive.namelist()):
            raise ValueError("Unexpected helper in Mac app")
        if b"AOSKit.framework" not in app or b"https://sharebin.eu/files/" in app:
            raise ValueError("Expected native Mac Anisette provider")
    for path in Path("dist").glob("*.zip"):
        with ZipFile(path) as archive:
            if archive.testzip() or any(Path(n).name in ("adid", "CoreADI-26.x86_64") for n in archive.namelist()):
                raise ValueError(f"Unexpected archive contents: {path}")

if b"local.myloader.desktop" not in app or b"local.ferry.bench060" in app or b"--demo" in app:
    raise ValueError("Expected a production build")
print("Verified Ferry", version, sys.platform)

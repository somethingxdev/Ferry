"""Package the patched helper and dependency notices for both release targets."""

import hashlib
import json
import re
import subprocess
import tomllib
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile


def command(root, *args):
    return subprocess.check_output(args, cwd=root, text=True, encoding="utf-8")


def dependencies(root):
    crates = {}
    for target in ("aarch64-apple-darwin", "x86_64-pc-windows-msvc"):
        data = command(root, "cargo", "metadata", "--locked", "--format-version", "1",
                       "--filter-platform", target)
        tree = command(root, "cargo", "tree", "--locked", "--target", target,
                       "--edges", "normal", "--prefix", "none", "--format", "{p}")
        names = {tuple(line.split()[:2]) for line in tree.splitlines()}
        for pkg in json.loads(data)["packages"]:
            key = pkg["name"], "v" + pkg["version"]
            if pkg["source"] and key in names:
                crates[f"{pkg['name']}-{pkg['version']}"] = pkg
    return crates


def licenses(pkg):
    folder = Path(pkg["manifest_path"]).parent
    files = []
    for path in folder.iterdir():
        if re.match("license|licence|copying|unlicense|copyright|notice|third.party", path.name, re.I):
            for item in [path] if path.is_file() else path.rglob("*"):
                if item.is_file():
                    files.append((item.relative_to(folder).as_posix(), item))
    if files and pkg["name"] != "gpui-kit-assets":
        return files
    # Some published crates omit the workspace license file.
    name = pkg["name"]
    if "Apache-2.0" in pkg["license"]:
        files.append(("LICENSE-APACHE", folder.parent / "sha2-0.10.9/LICENSE-APACHE"))
    elif pkg["license"] == "MPL-2.0":
        files.append(("LICENSE", folder.parent / "option-ext-0.2.0/LICENSE.txt"))
    else:
        if name.startswith("objc") or name == "block2":
            name = "objc2"
        if name.startswith("rust-i18n"):
            name = "rust-i18n"
        files.append(("LICENSE", Path("licenses/fallback") / f"{name}.txt"))
    return files


def package(root, group, notices, source):
    lock = root / "Cargo.lock"
    notices.write(lock, f"{group}/Cargo.lock")
    notices.write(root / "LICENSE", f"{group}/LICENSE")
    hashes = {f"{p['name']}-{p['version']}": p["checksum"]
              for p in tomllib.loads(lock.read_text())["package"] if "checksum" in p}
    rows = ["Package | License | Source | SHA-256"]
    for key, pkg in sorted(dependencies(root).items()):
        url = f"https://crates.io/api/v1/crates/{pkg['name']}/{pkg['version']}/download"
        rows.append(f"{key} | {pkg['license']} | {url} | {hashes[key]}")
        for name, file in licenses(pkg):
            notices.writestr(f"{group}/{key}/{name}", file.read_bytes())
        if group == "Anisette" or pkg["license"] == "MPL-2.0":
            index = Path(pkg["manifest_path"]).parents[1]
            archive = index.parents[1] / "cache" / index.name / f"{key}.crate"
            if hashlib.sha256(archive.read_bytes()).hexdigest() != hashes[key]:
                raise ValueError(f"Unexpected source archive: {key}")
            output = source if group == "Anisette" else notices
            output.write(archive, f"crates/{archive.name}")
    notices.writestr(f"{group}/SOURCES.txt", "\n".join(rows) + "\n")
    print(group, len(rows) - 1, "dependencies")


def main():
    # The Windows executable still embeds the patched GPL helper.
    helper = Path("target/anisette-source")
    expected = "f79e7f43e3bdc27815588d760df126802adbd799"
    if not helper.exists():
        command(".", "git", "clone", "--no-checkout", "https://github.com/fdkevin0/anisette-server-rs.git", str(helper))
        command(helper, "git", "checkout", "--detach", expected)
    rev = command(helper, "git", "rev-parse", "HEAD").strip()
    if rev != expected or command(helper, "git", "status", "--porcelain"):
        raise ValueError("Expected a clean checkout of the pinned Windows helper")
    patch = Path("anisette-v3.patch").resolve()
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    dist = Path("dist")
    dist.mkdir(exist_ok=True)
    command(helper, "git", "apply", "--index", str(patch))
    try:
        with (ZipFile(dist / f"Ferry-{version}-notices.zip", "w", ZIP_DEFLATED) as notices,
              ZipFile(dist / "anisette-server-ferry-v3-source.zip", "w", ZIP_DEFLATED) as source):
            for path in command(helper, "git", "ls-files", "-z").split("\0"):
                if path:
                    source.write(helper / path, f"anisette-server/{path}")
            source.write(patch, "Ferry.patch")
            source.writestr("BUILD.txt", f"""Upstream: https://github.com/fdkevin0/anisette-server-rs at {rev}
GPL-2.0-only. Ferry.patch is applied. Only local V3 is enabled.
Run cargo build --locked --release --bin anisette-server inside anisette-server.
Toolchain and platform setup: https://github.com/somethingxdev/Ferry/tree/v{version}
crates/ contains the unmodified runtime dependency archives for both platforms.
""")
            package(Path("."), "Ferry", notices, source)
            package(helper, "Anisette", notices, source)
            notices.write("vendor/idevice-0.1.69/LICENSE.txt", "Ferry/idevice/LICENSE.txt")
            notices.write("licenses/fallback/isideload.txt", "Ferry/isideload/LICENSE.txt")
            notices.write(helper / "THIRD_PARTY_NOTICES.md", "Anisette/THIRD_PARTY_NOTICES.md")
    finally:
        command(helper, "git", "apply", "--index", "--reverse", str(patch))


if __name__ == "__main__":
    main()

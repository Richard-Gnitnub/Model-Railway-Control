"""Check the downloaded tar against the build job and a fresh checkout before use."""

import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tomllib

# Independent of the packager's selection and the archive's own manifest.
EXAMPLES = {"b00", "b01", "b02", "b03", "b04", "b05", "b06", "b07",
            "b09", "b11", "b04_live", "maryport-braking-profile"}
BINARY = "target/release/model-railway-control"
DISPLAY = "target/tv-display/index.html"
BUILD = "target/evidence/BUILD.json"
SUMS = "target/evidence/SHA256SUMS"
EXPECTED = {
    BINARY, DISPLAY, BUILD, SUMS, "README.md", "THIRD_PARTY_NOTICES.md", "LICENSE",
    "docs/start.md", "docs/reference.md", "docs/operations.md", "docs/bench.md",
    "docs/effects.md", "docs/goods.md", "docs/protection.md", "docs/accessory-drill.md",
    "docs/r13-automatic.md", "docs/r13-archive.md", "docs/maryport-r13-automatic.svg",
    "docs/maryport-r13-signals.svg", "docs/maryport-cab-view-b.svg", "docs/maryport-cab-view-c.svg",
    *(f"tests/fixtures/{name}.json" for name in EXAMPLES),
}


def check_guide(name, guide, source):
    """Undo only pinned engineering links, leaving operator links intact."""
    def relative(match):
        path = match[1]
        if path in EXPECTED:
            raise ValueError(f"Offline link in {name} points online: {path}")
        return "](" + os.path.relpath(path, Path(name).parent)

    for link in re.findall(r"\]\(([^)#\s]+)", guide):
        if ":" not in link and os.path.normpath(Path(name).parent / link) not in EXPECTED:
            raise ValueError(f"Missing offline link in {name}: {link}")
    return re.sub(re.escape(f"]({source}/") + r"([^#)\s]+)", relative, guide).encode()


def install():
    env = os.environ
    root = Path(env["GITHUB_WORKSPACE"])
    commit, tree = subprocess.check_output(["git", "log", "-1", "--format=%H %T"], cwd=root, text=True).split()
    if commit != env["GITHUB_SHA"]:
        raise ValueError("Unexpected verifier checkout")
    build = dict(version=tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"],
                 target="linux-x86_64", repository=env["GITHUB_REPOSITORY"], commit=commit, tree=tree,
                 run=env["GITHUB_RUN_ID"], attempt=env["GITHUB_RUN_ATTEMPT"])
    generated = {BINARY: env["BINARY_SHA256"], DISPLAY: env["DISPLAY_SHA256"]}
    checksums = []
    with tarfile.open("maryport.tar", "r:") as package:
        names = package.getnames()
        if len(names) != len(set(names)) or set(names) != EXPECTED:
            raise ValueError(f"Duplicate or unexpected inventory: {sorted(EXPECTED ^ set(names))}")
        for entry in package:
            name = entry.name
            if not entry.isfile() or entry.mode != (0o755 if name == BINARY else 0o644):
                raise ValueError(f"Invalid type or permissions: {name}")
            if name == SUMS:
                continue
            data = package.extractfile(entry).read()
            digest = hashlib.sha256(data).hexdigest()
            checksums.append(f"{digest}  {name}")
            if name in generated:
                matches = digest == generated[name]
            elif name == BUILD:
                matches = json.loads(data) == build
            else:
                original = subprocess.check_output(["git", "show", f"HEAD:{name}"], cwd=root)
                if name.endswith(".md"):
                    source = f"https://github.com/{env['GITHUB_REPOSITORY']}/blob/{commit}"
                    data = check_guide(name, data.decode(), source)
                matches = data == original
            if not matches:
                raise ValueError(f"Does not match the tested build: {name}")
        if sorted(package.extractfile(SUMS).read().decode().splitlines()) != sorted(checksums):
            raise ValueError(f"Invalid or incomplete {SUMS}")
        destination = Path(env["RUNNER_TEMP"]) / "maryport"
        destination.mkdir(mode=0o700)
        package.extractall(destination, filter="data")


if __name__ == "__main__":
    install()

"""Package the tested Linux controller, offline display and public operator files."""

import hashlib
import io
import json
import os
from pathlib import Path
import posixpath
import re
import subprocess
import tarfile
import tomllib


ROOT = Path(__file__).resolve().parents[1]
BINARY = "target/release/model-railway-control"
DISPLAY = "target/tv-display/index.html"
GUIDES = "start reference operations protection goods effects accessory-drill r13-automatic r13-archive bench"
DRAWINGS = "maryport-r13-automatic maryport-r13-signals maryport-cab-view-b maryport-cab-view-c"
INPUTS = "b00 b01 b02 b03 b04 b05 b06 b07 b09 b11 b04_live maryport-braking-profile"
PUBLIC = [
    "README.md", "LICENSE", "THIRD_PARTY_NOTICES.md",
    *(f"docs/{name}.md" for name in GUIDES.split()),
    *(f"docs/{name}.svg" for name in DRAWINGS.split()),
    *(f"tests/fixtures/{name}.json" for name in INPUTS.split()),
]


def operator_guide(name, text, source):
    """Keep operator links offline and point engineering references at this commit."""
    def link(match):
        path, _, anchor = match[1].partition("#")
        target = posixpath.normpath(posixpath.join(posixpath.dirname(name), path))
        if not path or ":" in path or target in PUBLIC:
            return match[0]
        return f"]({source}/{target}" + (f"#{anchor}" if anchor else "") + ")"

    return re.sub(r"\]\(([^)\s]+)\)", link, text)


def package():
    env = os.environ
    commit, tree = subprocess.check_output(
        ["git", "log", "-1", "--format=%H %T"], cwd=ROOT, text=True
    ).split()
    if commit != env["GITHUB_SHA"]:
        raise ValueError("Package checkout differs from the tested commit")
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
    build = dict(version=version, target="linux-x86_64", repository=env["GITHUB_REPOSITORY"],
                 commit=commit, tree=tree, run=env["GITHUB_RUN_ID"], attempt=env["GITHUB_RUN_ATTEMPT"])
    source = f"https://github.com/{build['repository']}/blob/{commit}"
    record = Path("target/evidence/BUILD.json")
    record.write_text(json.dumps(build, indent=2) + "\n")
    checksums = Path("target/evidence/SHA256SUMS")
    with tarfile.open("target/maryport.tar", "w") as archive:
        sums = []
        for name in [BINARY, DISPLAY, *PUBLIC, str(record), str(checksums)]:
            path = ROOT / name if name in PUBLIC else Path(name)
            if name == str(checksums):
                checksums.write_text("".join(sums))
            if path.is_symlink() or not path.is_file():
                raise ValueError(f"Expected regular file: {name}")
            data = path.read_bytes()
            if name.endswith(".md"):
                data = operator_guide(name, data.decode(), source).encode()
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            entry.mode = 0o755 if name == BINARY else 0o644
            archive.addfile(entry, io.BytesIO(data))
            sums.append(f"{hashlib.sha256(data).hexdigest()}  {name}\n")
    with open(env["GITHUB_OUTPUT"], "a") as output:
        print(f"tree={tree}\nversion={version}", file=output)


if __name__ == "__main__":
    package()

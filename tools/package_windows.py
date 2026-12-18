"""Build a local Windows bundle from an explicit allowlist and verify it after extraction."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
FILES = [
    "README.md",
    "docs/architecture.md",
    "docs/decisions.md",
    "docs/verification.md",
    "tools/check_discovery.py",
    "examples/parcels/checkout.py",
    "examples/parcels/rates.py",
    "examples/parcels/test_checkout.py",
    "skills/weave-init/SKILL.md",
    "skills/weave-init/agents/openai.yaml",
    "skills/weave-task/SKILL.md",
    "skills/weave-task/agents/openai.yaml",
]


def check_source_list():
    """Reject private or unrelated files selected by Cargo, even if Git ignores them."""
    listed = subprocess.run(
        ["cargo", "package", "--list", "--allow-dirty", "--locked", "--offline"],
        cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True,
    ).stdout
    selected = {name.replace("\\", "/") for name in listed.splitlines()}
    allowed = set(FILES) | {"Cargo.toml", "Cargo.toml.orig", "Cargo.lock", ".cargo_vcs_info.json"}
    source = re.compile(r"(?:(?:src|tests)/(?:[a-z_][a-z_0-9]*/)*[a-z_][a-z_0-9]*\.rs|src/workbench\.html|tools/[a-z_]+\.py)")
    if not set(FILES).issubset(selected) or any(not source.fullmatch(p) for p in selected - allowed):
        raise RuntimeError("Unexpected or missing source package member. Review cargo package --list.")
    print("Checked", len(selected), "Cargo source entries")


def payload():
    inputs = {"weave.exe": ROOT / "target/release/weave.exe"}
    inputs.update({name: ROOT / name for name in FILES})
    result = {}
    for name, path in inputs.items():
        if path.resolve(strict=True) != path or not path.is_file():
            raise ValueError(f"Expected a regular build input for {name}")
        result[name] = path.read_bytes()
    manifest = "".join(
        f"{hashlib.sha256(content).hexdigest()}  {name}\n" for name, content in sorted(result.items())
    )
    result["SHA256SUMS.txt"] = manifest.encode("utf-8")
    return result


def archive(files):
    contents = io.BytesIO()
    with zipfile.ZipFile(contents, "w") as package:
        for name, body in sorted(files.items()):
            item = zipfile.ZipInfo(name)
            item.create_system = 0
            item.external_attr = 0x20
            package.writestr(item, body, compress_type=zipfile.ZIP_DEFLATED)
    return contents.getvalue()


def verify(data, files, version, browser):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "standalone package"
        with zipfile.ZipFile(io.BytesIO(data)) as package:
            if sorted(package.namelist()) != sorted(files) or package.testzip():
                raise RuntimeError("Invalid bundle membership or checksum")
            for name in files:
                if package.read(name) != files[name]:
                    raise RuntimeError(f"Contents changed for {name}")
            package.extractall(root)
        binary = root / "weave.exe"

        def run(*args):
            return subprocess.run(
                [binary, *args], cwd=root, capture_output=True, timeout=20, check=True
            ).stdout

        if run("--version").decode().strip() != f"weave {version}":
            raise RuntimeError("Release binary version differs from Cargo.toml")
        sample = root / "examples/parcels"
        lead = json.loads(run("ask", "Simplify book_shipping", "--root", sample, "--stateless", "--json"))
        if lead["findings"][0]["kind"] != "reuse" or (sample / ".weave").exists():
            raise RuntimeError("Standalone task failed")
        for guide in ("task", "init"):
            if run("guide", guide) != files[f"skills/weave-{guide}/SKILL.md"]:
                raise RuntimeError("Rebuild the executable after updating a workflow")
        if browser:
            subprocess.run(
                [sys.executable, "-B", ROOT / "tools/check_view.py", binary, "--sample", sample],
                check=True, timeout=75,
            )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--browser", action="store_true", help="Also run the Playwright check on the extracted executable")
    options = parser.parse_args()
    if os.name != "nt":
        parser.error("Run on Windows after cargo build --release --locked")
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    check_source_list()
    files = payload()
    data = archive(files)
    verify(data, files, version, options.browser)
    digest = hashlib.sha256(data).hexdigest()
    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)
    if dist.resolve() != dist:
        raise ValueError("Expected a regular local dist directory")
    target = dist / f"weave-{version}-windows-x86_64-{digest[:10]}.zip"
    if target.exists():
        if target.is_symlink() or target.read_bytes() != data:
            raise ValueError("Existing archive differs, leaving it untouched")
    else:
        with target.open("xb") as output:
            output.write(data)
    print(f"{target} ({len(files)} files)")
    print("SHA-256", digest)


if __name__ == "__main__":
    main()

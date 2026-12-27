"""Build a local Windows bundle from an explicit allowlist and verify it after extraction."""
import argparse
from datetime import date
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
    "LICENSE",
    "README.md",
    "docs/assets/weave.svg",
    "docs/assets/weave-mark.svg",
    "docs/assets/graph-dark.png",
    "docs/assets/graph-light.png",
    "docs/assets/workbench-dark.png",
    "docs/assets/workbench-light.png",
    "docs/setup.md",
    "docs/guide.md",
    "docs/memory.md",
    "docs/architecture.md",
    "docs/decisions.md",
    "docs/verification.md",
    "docs/third-party.md",
    "docs/migrations/README.md",
    "docs/migrations/49-r1/update.md",
    "docs/migrations/49-r1/migrate.md",
    "docs/migrations/49-r2/update.md",
    "docs/migrations/49-r2/migrate.md",
    "docs/migrations/50-r1/update.md",
    "docs/migrations/50-r1/migrate.md",
    "docs/migrations/51-r1/update.md",
    "docs/migrations/51-r1/migrate.md",
    "docs/migrations/52-r1/update.md",
    "docs/migrations/52-r1/migrate.md",
    "docs/migrations/52-r2/update.md",
    "docs/migrations/52-r2/migrate.md",
    "docs/migrations/52-r3/update.md",
    "docs/migrations/52-r3/migrate.md",
    "docs/migrations/52-r4/update.md",
    "docs/migrations/52-r4/migrate.md",
    "docs/migrations/52-r5/update.md",
    "docs/migrations/52-r5/migrate.md",
    "tools/check_discovery.py",
    "examples/parcels/batches.py",
    "examples/parcels/checkout.py",
    "examples/parcels/rates.py",
    "examples/parcels/test_batches.py",
    "examples/parcels/test_checkout.py",
    "skills/weave-init/SKILL.md",
    "skills/weave-init/agents/openai.yaml",
    "skills/weave-task/SKILL.md",
    "skills/weave-reframe/SKILL.md",
    "skills/weave-invent/SKILL.md",
    "skills/weave-systems/SKILL.md",
    "skills/weave-unblock/SKILL.md",
    "skills/weave-further/SKILL.md",
    "skills/weave-task/agents/openai.yaml",
]


def check_source_list():
    """Reject private or unrelated files selected by Cargo, even if Git ignores them."""
    listed = subprocess.run(
        ["cargo", "package", "--list", "--allow-dirty", "--locked", "--offline"],
        cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True,
    ).stdout
    selected = {name.replace("\\", "/") for name in listed.splitlines()}
    workbench = {
        "build.rs", "package.json", "package-lock.json", "tsconfig.json", "src/workbench.html",
        "ui/build.mjs", "ui/main.ts", "ui/data.ts", "ui/dom.ts", "ui/report.ts",
        "ui/camera.ts", "ui/layout.ts", "ui/paths.ts", "ui/scene.tsx", "ui/evidence.tsx",
        "ui/atlas.ts", "ui/elk.ts", "ui/project.tsx", "ui/projection.ts", "ui/system.tsx",
        "ui/trace.ts", "ui/area.tsx", "ui/panes.ts",
        "ui/atlas.css", "ui/graph.css", "ui/theme.css", "ui/workbench.css",
    }
    allowed = set(FILES) | workbench | {"Cargo.toml", "Cargo.toml.orig", "Cargo.lock", ".cargo_vcs_info.json"}
    source = re.compile(r"(?:(?:src|tests)/(?:[a-z_][a-z_0-9]*/)*[a-z_][a-z_0-9]*\.rs|tools/[a-z_]+\.py)")
    if not (set(FILES) | workbench).issubset(selected) or any(not source.fullmatch(p) for p in selected - allowed):
        raise RuntimeError("Unexpected or missing source package member. Review cargo package --list.")
    print("Checked", len(selected), "Cargo source entries")


def check_guides(files):
    """Compare the bytes going into the archive, even if the build tree changes."""
    with tempfile.TemporaryDirectory() as tmp:
        exe = Path(tmp) / "weave.exe"
        exe.write_bytes(files["weave.exe"])
        project = json.loads(subprocess.check_output(
            [exe, "guide", "project", "--json"], cwd=tmp, timeout=20
        ))
        revision = project.get("prompt_revision", "")
        if not re.fullmatch(rf"{project['extractor']}-r[1-9][0-9]*", revision):
            raise RuntimeError("Rebuild the executable with this release's prompt revision")
        guides = {
            Path(name).parent.name.removeprefix("weave-"): name
            for name in files if name.endswith("/SKILL.md")
        }
        for topic in ("update", "migrate"):
            guides[topic] = f"docs/migrations/{revision}/{topic}.md"
        for topic, name in guides.items():
            embedded = subprocess.run(
                [exe, "guide", topic], cwd=tmp, capture_output=True, timeout=20
            )
            if embedded.returncode or embedded.stdout != files.get(name):
                raise RuntimeError(f"Rebuild the executable after updating {name}")


def payload():
    inputs = {"weave.exe": ROOT / "target/release/weave.exe"}
    inputs.update({name: ROOT / name for name in FILES})
    result = {}
    for name, path in inputs.items():
        if path.resolve(strict=True) != path or not path.is_file():
            raise ValueError(f"Expected a regular build input for {name}")
        result[name] = path.read_bytes()
    check_guides(result)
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


def build_paths():
    cargo = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    return [(ROOT, "workspace"), (cargo, "cargo")]


def portable_build():
    """Remap Rust source locations and MSVC's native __FILE__ strings."""
    env = os.environ.copy()
    flags = env.get("CARGO_ENCODED_RUSTFLAGS", "\x1f".join(env.get("RUSTFLAGS", "").split()))
    remap = build_paths()
    rust = [f"--remap-path-prefix={path}={label}" for path, label in remap]
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(filter(None, [flags, *rust]))
    native = ["/experimental:deterministic", *(f"/pathmap:{path}={label}" for path, label in remap)]
    env["CL"] = (env.get("CL", "") + " " + subprocess.list2cmdline(native)).strip()
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "--offline", "--target-dir", ROOT / "target"],
        cwd=ROOT, env=env, check=True,
    )


def contains_local_path(binary):
    raw = binary.lower()
    roots = [path for path, _ in build_paths()] + [Path.home()]
    return any(
        prefix.encode(encoding).lower() in raw
        for path in roots
        for prefix in (str(path), path.as_posix(), str(path).replace("\\", "\\\\"))
        for encoding in ("utf-8", "utf-16le")
    )


def save_archive(data, version):
    """Keep build candidates separate from handoffs. Check each parent before descending."""
    folder = ROOT
    for name in ("dist", "Builds", "Windows", date.today().isoformat()):
        folder = folder / name
        folder.mkdir(exist_ok=True)
        if folder.is_symlink() or folder.resolve() != folder:
            raise ValueError(f"Expected a regular local build directory at {folder}")
    digest = hashlib.sha256(data).hexdigest()
    target = folder / f"weave-{version}-windows-x86_64-{digest[:10]}.zip"
    if target.exists():
        if target.is_symlink() or target.read_bytes() != data:
            raise ValueError("Existing archive differs, leaving it untouched")
    else:
        with target.open("xb") as output:
            output.write(data)
    return target, digest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--browser", action="store_true", help="Also run the Playwright check on the extracted executable")
    parser.add_argument("--portable", action="store_true", help="Rebuild offline with remapped Rust and MSVC paths before bundling")
    options = parser.parse_args()
    if os.name != "nt":
        parser.error("Run on Windows after cargo build --release --locked")
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    check_source_list()
    if options.portable:
        portable_build()
    files = payload()
    if contains_local_path(files["weave.exe"]):
        if options.portable:
            raise RuntimeError("The portable build still contains a local path. Check the compiler's path mapping support.")
        print("The local binary contains build paths. Use --portable before sharing it.", file=sys.stderr)
    data = archive(files)
    verify(data, files, version, options.browser)
    target, digest = save_archive(data, version)
    print(f"{target} ({len(files)} files)")
    print("SHA-256", digest)


if __name__ == "__main__":
    main()

"""Reproduce Weave CLI latency on isolated inputs. Build separately in release mode."""

import argparse
import json
import math
import platform
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


def populate(root, count):
    # A stable, real positive route plus deterministic background functions.
    (root / "billing.py").write_bytes(
        b"def compute_rate(units, rush): return units * (3 if rush else 2)\n"
        b"def book_order(units, verified):\n"
        b"    if not verified: raise PermissionError('denied')\n"
        b"    return compute_rate(units, True)\n"
        b"def quote_order(units): return compute_rate(units, False)\n"
    )
    for i in range(count):
        module = "".join(
            f"def bucket_{i}_{j}(key, rows):\n"
            "    out = []\n"
            "    for row in rows:\n"
            "        if row.code == key:\n"
            "            out.append(row.value)\n"
            "    return out\n\n"
            for j in range(8)
        )
        (root / f"part_{i:04}.py").write_bytes(module.encode())


def timed(binary, root, *args, data=None):
    start = time.perf_counter_ns()
    output = subprocess.run(
        [binary, *args], cwd=root, input=data, capture_output=True, timeout=30, check=True
    ).stdout
    elapsed = (time.perf_counter_ns() - start) / 1_000_000
    return elapsed, output


def stats(pairs):
    times = sorted(t for t, _ in pairs)
    return {
        "median_ms": round(statistics.median(times), 2),
        "p95_ms": round(times[math.ceil(0.95 * len(times)) - 1], 2),
        "median_stdout_bytes": statistics.median(len(out) for _, out in pairs),
    }


def sample(binary, root, index):
    args = ["ask", "Simplify book_order", "--limit", "1", "--json"]
    trial = {}
    trial["stateless"] = timed(binary, root, *args, "--stateless")
    trial["setup"] = timed(binary, root, "setup", "--json")
    trial["warm"] = timed(binary, root, *args)
    trial["unrelated"] = timed(binary, root, "ask", "locate unrelated_marker", "--json")
    trial["bypass"] = timed(binary, root, "ask", "thanks", "--json")
    # This configuration exists only in a new temporary directory. No host runs.
    timed(binary, root, "setup", "--codex", "--json")
    config = json.loads((root / ".codex/hooks.json").read_bytes())
    command = config["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
    key = command.split()[-1]
    for label, prompt in [("hook_bypass", "thanks"), ("hook_lead", args[1])]:
        payload = json.dumps(
            {
                "session_id": "local-benchmark",
                "turn_id": f"{index}-{label}",
                "cwd": str(root),
                "hook_event_name": "UserPromptSubmit",
                "prompt": prompt,
            }
        ).encode()
        trial[label] = timed(binary, root, "hook", "--project", key, data=payload)
    target = root / "billing.py"
    target.write_bytes(target.read_bytes().replace(b"False", b"True "))
    trial["one_edit"] = timed(binary, root, *args)
    _, fresh = timed(binary, root, *args, "--stateless")
    before, warm, edit = [json.loads(trial[k][1]) for k in ["stateless", "warm", "one_edit"]]
    setup = json.loads(trial["setup"][1])
    assert setup["status"] == "ready" and setup["reused"] == 0
    assert before["findings"][0]["kind"] == "reuse"
    assert not trial["hook_bypass"][1] and b"peer_call" in trial["hook_lead"][1]
    assert json.loads(trial["unrelated"][1])["status"] == "no_match"
    assert before["snapshot"] != edit["snapshot"]
    for k in ["status", "snapshot", "coverage", "findings"]:
        assert before[k] == warm[k] and json.loads(fresh)[k] == edit[k], k
    return trial, setup


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--runs", type=int, default=9)
    parser.add_argument("--background", type=int, default=120)
    args = parser.parse_args()
    if not (1 <= args.runs <= 50 and 0 <= args.background <= 2500):
        parser.error("choose 1..50 runs and 0..2500 background files")
    samples = {}
    exe = args.binary.resolve(strict=True)
    for i in range(args.runs + 1):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            populate(root, args.background)
            trial, setup = sample(exe, root, i)
            if i:  # Discard the first whole trial. No OS cache flush.
                for name, pair in trial.items():
                    samples.setdefault(name, []).append(pair)
    print(
        json.dumps(
            {
                "platform": platform.platform(),
                "runs": args.runs,
                "files": setup["coverage"]["files"],
                "source_bytes": setup["coverage"]["bytes"],
                "functions": setup["functions"],
                "calls": setup["calls"],
                "results": {k: stats(v) for k, v in samples.items()},
            },
            indent=2,
        )
    )


if __name__ == "__main__":
    main()

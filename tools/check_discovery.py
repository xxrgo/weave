"""Reproduce a first decision and its counterexample using only Python and the Weave CLI."""
import argparse
import inspect
import itertools
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tracemalloc


def read_style(style):
    return "[" + style["section"] + "]"


def render_rows(rows, style):
    labels = []
    for row in rows:
        prefix = read_style(style)
        labels.append(prefix + row)
    return labels


def render_once(rows, style):
    labels = []
    prefix = None
    for row in rows:
        if prefix is None:
            prefix = read_style(style)
        labels.append(prefix + row)
    return labels


class ChangingStyle:
    """A valid counterexample to inferring stable values from an argument name."""
    def __init__(self):
        self.number = 0

    def __getitem__(self, key):
        self.number += 1
        return str(self.number)


def observe(render, rows, style):
    """Count calls in the fixed example. Never run commands suggested by a report."""
    calls = 0

    def count_calls(frame, event, _):
        nonlocal calls
        if event == "call" and frame.f_code is read_style.__code__:
            calls += 1

    previous = sys.getprofile()
    try:
        sys.setprofile(count_calls)
        result = render(rows, style)
    except KeyError as exc:
        result = (KeyError, exc.args)
    finally:
        sys.setprofile(previous)
    return result, calls


def check_discovery(exe, root):
    def invoke(*args, stdin=None):
        reply = subprocess.run(
            [exe, *args, "--json"], cwd=root, env={**os.environ, "PATH": ""},
            capture_output=True, input=stdin, timeout=20, check=True
        )
        return json.loads(reply.stdout)

    source = root / "labels.py"
    before = inspect.getsource(read_style) + "\n" + inspect.getsource(render_rows)
    after = inspect.getsource(read_style) + "\n" + inspect.getsource(render_once).replace("render_once", "render_rows")
    source.write_bytes(before.encode())
    anchor = "labels.py#read_style"
    ordinary = invoke("ask", "Optimize read_style", "--stateless")
    anchored = invoke("ask", "--anchor", anchor, "--stateless")
    lead = anchored["findings"][0]
    assert ordinary["findings"][0] == lead
    assert lead["standing"] == "question"
    assert {e["role"] for e in lead["evidence"]} >= {"batch_call", "loop", "candidate_definition"}
    assert list(root.iterdir()) == [source]
    print(lead["summary"])
    print(lead["check"])

    for size in [0, 1, 4096]:
        rows = [str(i) for i in range(size)]
        original, old_calls = observe(render_rows, rows, {"section": "news"})
        candidate, new_calls = observe(render_once, rows, {"section": "news"})
        assert original == candidate
        assert (old_calls, new_calls) == (size, min(size, 1))
        print(f"{size:,} rows, identical labels, {old_calls:,} and {new_calls:,} helper calls")
    for rows in [[], ["one"]]:
        assert observe(render_rows, rows, {}) == observe(render_once, rows, {})
    rows = ["first", "second"]
    assert observe(render_rows, rows, ChangingStyle())[0] != observe(render_once, rows, ChangingStyle())[0]
    print("Rejected the same change for a style that changes between accesses.")

    proposed = invoke("what-if", "--anchor", anchor, "--stateless", "--replace", source.name, stdin=after.encode())
    assert proposed["before"]["findings"][0] == lead
    assert not any(e["role"] == "batch_call" for f in proposed["after"]["findings"] for e in f["evidence"])
    assert source.read_bytes() == before.encode() and list(root.iterdir()) == [source]

    ready = invoke("setup", "--instructions")
    assert ready["project_skills"] == "installed"
    assert invoke("ask", "--anchor", anchor)["findings"][0] == lead
    assert not any((root / p).exists() for p in [".git", ".ael", ".codex/hooks.json"])
    print("Prepared and one-shot evidence agree. No time or token savings inferred.")


def integrate(batch, saved):
    for entry in batch:
        if entry not in saved:
            saved.append(entry)
    return saved


def indexed(batch, saved):
    seen = set(saved)
    for entry in batch:
        if entry not in seen:
            seen.add(entry)
            saved.append(entry)
    return saved


class Counted:
    comparisons = 0

    def __init__(self, value):
        self.value = value

    def __hash__(self):
        return hash(self.value)

    def __eq__(self, other):
        type(self).comparisons += 1
        return self.value == other.value


def check_growth(binary, root):
    """Count equality calls, then challenge the index with unhashable values."""
    source = root / "register.py"
    before = inspect.getsource(integrate)
    after = inspect.getsource(indexed).replace("def indexed(", "def integrate(")
    source.write_bytes(before.encode())

    def run(*args, body=b""):
        return json.loads(subprocess.run(
            [binary, *args, "--stateless", "--json"], cwd=root,
            input=body, capture_output=True, timeout=15, check=True).stdout)

    lead = run("ask", "Improve integrate")["findings"][0]
    assert lead["kind"] == "growth" and lead["standing"] == "question"
    assert "2N" in lead["check"] and "memory" in lead["objection"]
    proposal = run("what-if", "--anchor", "register.py#integrate", "--replace",
                   source.name, body=after.encode())
    assert proposal["before"]["findings"][0] == lead
    assert all(f["kind"] != "growth" for f in proposal["after"]["findings"])
    assert source.read_bytes() == before.encode() and not (root / ".weave").exists()

    for n in [256, 512]:
        for distinct in [True, False]:
            batch = [Counted(i if distinct else 0) for i in range(n)]
            Counted.comparisons = 0
            result = integrate(batch, [])
            scans = Counted.comparisons
            assert scans == (n * (n - 1) // 2 if distinct else n - 1)
            Counted.comparisons = 0
            proposed = indexed(batch, [])
            probes = Counted.comparisons
            assert [id(x) for x in proposed] == [id(x) for x in result]
            print(n, "distinct" if distinct else "identical",
                  "equality calls before", scans, "with index", probes)
    for batch in [[], [2, 1, 2, 3, 1, 0]]:
        assert integrate(batch, [3, 3]) == indexed(batch, [3, 3])
    assert integrate([[1], [1]], []) == [[1]]
    try:
        indexed([[1], [1]], [])
    except TypeError:
        print("Rejected the index for unhashable values. Counts exclude hash and allocation costs.")
    else:
        raise AssertionError("Expected an unhashable input to invalidate the shortcut")


def effective_count(count):
    return count or 1


def quote_basket(units):
    return effective_count(units)


def refill_shelves(stock):
    return effective_count(stock)


def preview_delivery(total):
    return effective_count(total)


def check_opportunities(binary, root):
    """Reproduce a decision across three tasks. Only run these fixed examples."""
    def run(*args, body=b""):
        return json.loads(subprocess.run(
            [binary, *args, "--json"], cwd=root, input=body, capture_output=True,
            env={**os.environ, "PATH": ""}, timeout=15, check=True).stdout)

    path = root / "units.py"
    source = "\n".join(inspect.getsource(f) for f in [
        effective_count, quote_basket, refill_shelves, preview_delivery])
    path.write_bytes(source.encode())
    (root / "test_units.py").write_bytes(
        b"def test_empty(): assert quote_basket(0) == 0\n"
        b"def test_manual(): assert refill_shelves(None) == 1\n")
    seed = run("setup")["opportunities"][0]
    assert seed["kind"] == "opportunity" and not seed.get("affected")
    for goal, entry, blocker, check, test in [
        ("Avoid empty orders", "quote_basket", "An empty basket costs money",
         "Keep a zero quantity", "test_empty"),
        ("Restock by hand", "refill_shelves", "A missing sensor value needs a default",
         "Use one for a missing reading", "test_manual")
    ]:
        run("remember", goal, "--at", "units.py:" + entry, "--blocker", blocker,
            "--test", "test_units.py:" + test, "--check", check, "--must-hold", check)
    anchor = "units.py#preview_delivery"
    lead = run("ask", "Add delivery previews", "--anchor", anchor, "--limit", "1")["findings"][0]
    assert lead["kind"] == "opportunity" and len(lead["affected"]) == 2
    assert "shared" not in lead and run("impact")["findings"][0]["kind"] == "opportunity"
    print(lead["summary"])
    print(lead["check"])

    def replay(program):
        # The strings below come only from the functions in this script.
        namespace = {"__builtins__": {}}
        exec(program, namespace)
        return [namespace["quote_basket"](0), namespace["refill_shelves"](None),
                namespace["preview_delivery"](0), namespace["preview_delivery"](5)]

    assert replay(source) == [1, 1, 1, 5]
    removed = source.replace("count or 1", "count")
    corrected = source.replace("count or 1", "1 if count is None else count")
    for proposed, expected in [(removed, [0, None, 0, 5]), (corrected, [0, 1, 0, 5])]:
        result = run("what-if", "--anchor", anchor, "--replace", path.name, body=proposed.encode())
        assert result["before"]["findings"][0] == lead
        assert all(f["kind"] != "opportunity" for f in result["after"]["findings"])
        assert replay(proposed) == expected
    assert path.read_bytes() == source.encode()
    print("Both proposals withdrew the question. Removing the default broke restocking.")
    print("Defaulting only missing input preserved the earlier checks and both preview cases.")


def check_existing_index(binary, root):
    """A disappearing question cannot tell two candidate implementations apart."""
    def run(*args, body=""):
        result = subprocess.run(
            [binary, *args, "--json"], cwd=root, input=body.encode(),
            capture_output=True, env={"PATH": ""}, timeout=15, check=True)
        return json.loads(result.stdout)

    library = """def by_code(ports):
    return {p["code"]: p for p in ports}

def by_zone(ports):
    return {p["zone"]: p for p in ports}

def first(ports, code):
    for port in ports:
        if port["code"] == code:
            return port
    return None
"""
    original = """def resolve(ports, requests):
    result = []
    for code in requests:
        port = first(ports, code)
        result.append(port)
    return result
"""
    indexed = """def resolve(ports, requests):
    index = by_code(ports)
    return [index.get(code) for code in requests]
"""
    # Only a reversible list of plain records and hashable string keys.
    preserved = indexed.replace("by_code(ports)", "by_code(reversed(ports))")
    imports = "from ports import first, by_code\n"
    catalog = root / "ports.py"
    caller = root / "route.py"
    catalog.write_bytes(library.encode())
    caller.write_bytes((imports + original).encode())
    scope = ["--anchor", "route.py#resolve"]
    cold = run("scan", *scope, "--stateless")
    assert not (root / ".weave").exists()
    lead = cold["findings"][0]
    assert [e["symbol"] for e in lead["evidence"]
            if e["role"] == "alternative_definition"] == ["by_code"]
    assert "duplicate" in lead["check"]
    run("setup", "--instructions")
    assert run("scan", *scope)["findings"] == cold["findings"]
    run("remember", "Preserve priority", "--at", "route.py:resolve",
        "--must-hold", "First match wins", "--blocker", "Repeated codes",
        "--check", "Swap two records sharing a code and repeat the request")
    for proposal in (indexed, preserved):
        result = run("what-if", "--scan", *scope, "--replace", "route.py",
                     body=imports + proposal)
        assert result["challenges"][0]["obligations"][0]["must_hold"] == "First match wins"
        assert not any(h["kind"] == "amplification" for h in result["after"]["findings"])
        assert caller.read_bytes() == (imports + original).encode()

    # Execute only this script's own fixed examples. No report supplies code.
    def evaluate(source, policy):
        namespace = {"__builtins__": {"reversed": reversed}}
        exec(source + "\n" + policy, namespace)
        return namespace["resolve"]

    changed = library.replace("in ports}", "in ports if p['active']}")
    implementations = [evaluate(library, step) for step in (original, indexed, preserved)]
    implementations.append(evaluate(changed, preserved))
    total, failures = 0, [0] * len(implementations)
    requests = list("bAa?-aa")
    for size in range(7):
        for codes in itertools.product("aAb", repeat=size):
            ports = [dict(code=value, zone=i % 2, active=i % 3 != 0)
                     for i, value in enumerate(codes)]
            expected = [ports[codes.index(k)] if k in codes else None for k in requests]
            for i, apply in enumerate(implementations):
                actual = apply(ports, requests)
                failures[i] += len(actual) != len(expected) or any(
                    a is not b for a, b in zip(actual, expected))
            total += 1
    assert failures[0] == failures[2] == 0 and failures[1] > 0 and failures[3] > 0
    catalog.write_bytes(changed.encode())
    refreshed = run("scan", *scope)["findings"][0]
    assert not any(e["role"] == "alternative_definition" for e in refreshed["evidence"])
    assert refreshed["connections"][0]["standing"] == "reported"
    print(f"{total} ordered inputs. Naive index failed {failures[1]}. "
          f"First-match version passed all. A changed filter broke {failures[3]} cases.")


def check_project_map(binary, root):
    """Compare actual recovery outcomes independently of a declared policy."""
    def ask(*args, body=""):
        result = subprocess.run([binary, *args, "--json"], cwd=root, input=body.encode(),
                                capture_output=True, env={"PATH": ""}, timeout=20)
        assert result.returncode == 0, (args, result.stderr)
        return json.loads(result.stdout)

    original = ("def checkpoint(events):\n"
                "    saved = [value for committed, value in events if committed]\n"
                "    return saved[-1] if saved else None\n")
    tail = "def checkpoint(events):\n    return events[-1][1] if events else None\n"
    backwards = ("def checkpoint(events):\n"
                 "    for committed, value in reversed(events):\n"
                 "        if committed:\n"
                 "            return value\n"
                 "    return None\n")
    forward = ("def checkpoint(events):\n"
               "    result = None\n"
               "    for committed, value in events:\n"
               "        if committed:\n"
               "            result = value\n"
               "    return result\n")
    router = "from journal.history import checkpoint\ndef decode(events): return checkpoint(events)\n"
    files = {
        "ui/restore.py": "from store.reader import resume\ndef reopen(events): return resume(events)\n",
        "store/reader.py": "from codec.router import decode\ndef resume(events): return decode(events)\n",
        "codec/router.py": router, "journal/history.py": original, "cache/history.py": tail,
        "tests/test_restore.py": ("from ui.restore import reopen\n"
                                  "def test_partial(): assert reopen([(True, 0), (False, 4)]) == 0\n"),
    }
    for name, source in files.items():
        file = root / name
        file.parent.mkdir(exist_ok=True)
        file.write_bytes(source.encode())
    entry = ("--anchor", "ui/restore.py#reopen")
    cold = ask("scan", *entry, "--stateless")
    assert not (root / ".weave").exists()
    route = cold["context"]["routes"][0]
    assert [s["to"] for s in route["steps"]] == ["store/reader.py#resume", "codec/router.py#decode",
                                                  "journal/history.py#checkpoint"]
    assert "cache/history" not in json.dumps(route)
    state = ask("setup")
    assert cold["context"] == ask("scan", *entry)["context"]
    supplied = {"components": [
        {"id": "restore", "owns": ["ui/**"], "statement": "Reopen a saved session"},
        {"id": "logs", "owns": ["journal/**"], "statement": "Store durable recovery events"}
    ], "contracts": [{"kind": "operation", "id": "logs.last", "scope": ["logs"],
                      "statement": "Resume at the last committed event",
                      "at": ["journal/history.py#checkpoint"], "tests": ["tests/test_restore.py#test_partial"]}]}
    linked = ask("map", "--from", "-", "--save", "--snapshot", state["snapshot"], body=json.dumps(supplied))
    assert linked["summary"]["bound_tests"] == 1
    note = ask("remember", "Resume committed work", "--at", "journal/history.py:checkpoint",
               "--must-hold", "Ignore uncommitted writes and preserve zero",
               "--test", "tests/test_restore.py:test_partial", "--check", "Append a pending write after zero",
               "--alternative", "Walk back to the first committed row", "--because", "The last write can be pending")
    warm = ask("scan", *entry)
    path = warm["context"]["routes"][0]
    assert path["steps"][-1]["to"] == "journal/history.py#checkpoint"
    assert path["goals"][0]["record_id"] == note["id"]
    assert "preserve zero" in path["goals"][0]["must_hold"]
    redirected = ask("what-if", "--scan", *entry, "--replace", "codec/router.py",
                     body=router.replace("journal.history", "cache.history"))
    assert "preserve zero" not in json.dumps(redirected["after"].get("context"))
    for code in (tail, backwards, forward):
        after = ask("what-if", "--scan", *entry, "--replace", "journal/history.py", body=code)["after"]
        assert after["context"]["routes"][0]["goals"][0]["state"] == "changed"
    assert ask("scan", *entry) == warm

    # Exercise the public operation using the fixed implementations above.
    # No text from Weave, the project directory or a report becomes code.
    def implementation(code):
        ns = {"__builtins__": {"reversed": reversed}}
        exec(code, ns)
        for name in ("codec/router.py", "store/reader.py", "ui/restore.py"):
            _, body = files[name].split("\n", 1)
            exec(body, ns)
        return ns["reopen"]

    def outcome(operation, events):
        try:
            return ("result", operation(events))
        except (TypeError, ValueError, OSError) as error:
            return ("error", type(error), error.args)

    reference, last, committed, stream = map(implementation, (original, tail, backwards, forward))
    count = failures = iterator_failures = 0
    for length in range(7):
        for events in itertools.product(((True, 0), (True, 2), (False, 4)), repeat=length):
            count += 1
            expected = next((events[i][1] for i in range(length - 1, -1, -1) if events[i][0]), None)
            failures += last(events) != expected
            assert reference(events) == committed(events) == stream(events) == expected
            assert reference(iter(events)) == stream(iter(events)) == expected
            iterator_failures += outcome(committed, iter(events)) != ("result", expected)
    assert failures > 0 and last(((True, 0), (False, 4))) != 0
    assert iterator_failures == count
    malformed = [(True,), (True, 2)]
    error = outcome(reference, malformed)
    assert error[:2] == ("error", ValueError) and outcome(stream, malformed) == error
    assert outcome(committed, malformed) == ("result", 2)

    def interrupted():
        yield True, 0
        raise OSError("torn record")

    assert outcome(reference, interrupted()) == outcome(stream, interrupted()) == (
        "error", OSError, ("torn record",))
    print(f"Recovery across three calls. Last-row reuse broke {failures}/{count} cases. "
          f"Reverse lookup passed {count} tuples, failed {iterator_failures} iterators and skipped a bad row. "
          "A single forward pass preserved both forms and error behavior.")


def check_conditional_policy(binary, root):
    """The same operation has a different validity rule in manual mode."""
    source = ("def poll(manual, seconds):\n"
              "    if manual: return True\n"
              "    return seconds >= 60\n")
    (root / "worker.py").write_bytes(source.encode())
    (root / "unrelated.py").write_bytes(b"def poll(manual, seconds): return True\n")
    (root / "timing.txt").write_bytes(b"Manual requests can be immediate.\n")
    entry = ["scan", "--anchor", "worker.py#poll"]

    def read(*args, body=b""):
        out = subprocess.run([binary, *args, "--json"], cwd=root, input=body,
                             env={"PATH": ""}, capture_output=True, timeout=30, check=True)
        return json.loads(out.stdout)

    data = json.dumps({
        "components": [{"id": "jobs", "statement": "Schedule checks", "owns": ["worker.py"]}],
        "contracts": [{"kind": "operation", "id": "poll.minimum", "at": ["worker.py#poll"],
                       "tests": ["timing.txt"], "statement": "Wait at least sixty seconds",
                       "when": [{"config": "config.jobs::mode", "any_of": ["automatic"]}]}]
    }).encode()
    cold = read(*entry, "--stateless", "--from", "-", body=data)
    direct = cold["context"]["contracts"][0]
    assert direct["when"][0]["any_of"] == ["automatic"] and direct["tests"] == ["timing.txt"]
    other = read("scan", "--anchor", "unrelated.py#poll", "--stateless", "--from", "-", body=data)
    assert "poll.minimum" not in json.dumps(other)
    assert not (root / ".weave").exists()
    state = read("setup")
    read("map", "--from", "-", "--save", "--snapshot", state["snapshot"], body=data)
    assert read(*entry)["context"]["contracts"][0] == direct
    other = read("what-if", "--scan", "--anchor", "worker.py#poll", "--replace", "timing.txt",
                 body=b"Manual requests are queued.\n")
    assert other["before"]["context"]["contracts"][0]["changed"] == 0
    assert other["after"]["context"]["contracts"][0]["changed"] == 1

    def implementation(src):
        env = {"__builtins__": {}}
        exec(src, env)
        return env["poll"]
    unconditional = implementation("def poll(manual, seconds): return seconds >= 60\n")
    qualified = implementation("def poll(manual, seconds): return manual or seconds >= 60\n")
    expected = implementation(source)
    cases = [(m, t) for m in (False, True) for t in (0, 1, 59, 60, 61, 600)]
    assert sum(unconditional(*k) != expected(*k) for k in cases) == 3
    assert all(qualified(*k) == expected(*k) for k in cases)
    print("Conditional rule. Unconditional delay broke 3 of 12 cases. Keeping the mode distinction passed all 12.")


def check_export(binary, root):
    """A feature can need an earlier value even when no finding is supported."""
    before = (
        "def caption(value): return {None: ''}.get(value, value)\n"
        "def decorate(label): return '[{}]'.format(label)\n"
        "def display(value): return decorate(caption(value))\n"
    )
    changed = before.replace("{None: ''}.get(value, value)", "value")
    file = root / "card.py"
    file.write_bytes(before.encode())
    (root / "other.py").write_bytes(
        b"def decorate(x): return x\ndef shortcut(x): return decorate(x)\n")

    def ask(*args, body=b""):
        return json.loads(subprocess.run(
            [binary, *args, "--json"], cwd=root, env={"PATH": ""}, input=body,
            capture_output=True, timeout=20, check=True).stdout)

    fresh = ask("scan", "--stateless")
    question = fresh["investigation"]
    assert fresh["findings"] == [] and fresh["status"] == "no_match"
    assert {e["path"] for e in question["evidence"]} == {"card.py"}
    assert {e["role"] for e in question["evidence"]} == {
        "producer_call", "producer", "consumer_call", "consumer"}
    assert not (root / ".weave").exists()
    ask("setup")
    assert ask("scan", "--anchor", "card.py#display")["investigation"] == question
    pair = ask("what-if", "--scan", "--replace", "card.py", body=changed.encode())
    assert pair["before"]["investigation"] == question
    assert pair["after"]["investigation"]["evidence"] != question["evidence"]
    assert file.read_bytes() == before.encode()

    # Execute only these two fixed examples, never a report or a supplied file.
    def outputs(source):
        ns = {"__builtins__": {}}
        exec(source, ns)
        return [(ns["display"](v), json.loads(json.dumps(ns["caption"](v)))) for v in inputs]

    inputs = [None, "", "0", 'a"b', "two\nlines", "Ω"]
    expected = [("[]" if v is None else f"[{v}]", v) for v in inputs]
    late, shared = outputs(before), outputs(changed)
    assert late[0] == late[1] and late[0][1] != expected[0][1]
    assert shared[0][0] != expected[0][0]
    separate = [(row[0], json.loads(json.dumps(v))) for v, row in zip(inputs, late)]
    assert separate == expected
    print(question["check"])
    print("Late export merged null and blank. Changing the shared step broke display. "
          "Exporting before it preserved both outputs in all six cases.")


def check_shared_producer(binary, root):
    """One caller needs a count. The other still needs every validated row."""
    source = (
        "def parse(lines):\n"
        "    values = tuple(map(int, lines))\n"
        "    return Record(size=len(values), rows=values)\n\n"
        "def count(lines): return parse(lines).size\n"
        "def export(lines): return parse(lines).rows\n"
    )
    narrowed = source.replace(", rows=values", "")
    project = root / "project"
    project.mkdir()
    (project / "rows.py").write_bytes(source.encode())
    draft = root / "candidate"
    draft.write_bytes(narrowed.encode())

    def query(*args, sample=None):
        result = subprocess.run(
            [binary, *args, "--root", project, "--stateless", "--json"],
            cwd=project, env={"PATH": ""}, capture_output=True, check=True,
            input=json.dumps(sample).encode() if sample else b"", timeout=20,
        )
        return json.loads(result.stdout)

    def implementation(text):
        # Execute only the fixed examples above, never project or report text.
        from types import SimpleNamespace
        log = []

        def convert(value):
            log.append(value)
            return int(value)

        env = {"int": convert, "Record": SimpleNamespace}
        exec(text, env)
        return env, log

    first = query("scan")
    assert first["findings"] == []
    evidence = first["investigation"]["evidence"]
    assert any(e["role"] == "other_read" and e["symbol"] == "rows" for e in evidence)
    original, conversions = implementation(source)
    candidate, _ = implementation(narrowed)
    lines = ("1", "2", "3")
    size = original["count"](lines)
    assert size == candidate["count"](lines) == len(conversions) == 3
    # Count consumes the length alone. No individual parsed value escapes
    # to the caller, though parsing each one still performs validation.
    sample = {"snapshot": first["snapshot"], "via": "rows.py:5", "at": "rows.py#parse",
              "calls": 1, "work": {"made": len(conversions), "used": 0}}
    pair = query("what-if", "--scan", "--observe", "--replace", "rows.py", "--with", draft, sample=sample)
    assert pair["before"]["reported"]["calls"] == 1 and "reported" not in pair["after"]
    assert pair["replay_experiment"]["reason"] == "baseline_observation"
    assert "export" in pair["before"]["investigation"]["follow_up"]

    try:
        candidate["export"](lines)
    except AttributeError:
        pass
    else:
        raise AssertionError("The narrowed producer should break export")
    rows = original["export"](lines)
    assert len(conversions) == 6
    conversions.clear()
    shared = original["parse"](lines)
    assert (shared.size, shared.rows) == (size, rows) and len(conversions) == 3
    try:
        original["parse"](("1", "bad"))
    except ValueError:
        pass
    else:
        raise AssertionError("Reading only the input size would skip validation")
    assert not (project / ".weave").exists()
    print("Narrowing the helper broke export. Sharing one validated result for the same "
          "immutable input preserved both outputs with three conversions instead of six.")


def check_field_sources(binary, root):
    """Two independent readers use different field names for a byte count."""
    from types import SimpleNamespace

    source = (
        "def count(raw): return len(raw)\n"
        "def render(raw):\n"
        "    return View(size=count(raw), text=raw.decode('utf-8'))\n"
        "def badge(raw): return render(raw).size\n"
        "def display(raw): return render(raw).text\n"
        "def quote(packet):\n"
        "    return Ticket(octets=count(packet))\n"
        "def reserve(raw): return quote(raw).octets\n"
    )
    (root / "reader.py").write_text(source, encoding="utf8")

    def ask(*args, body=None):
        process = subprocess.run(
            [binary, *args, "--anchor", "reader.py#badge", "--stateless", "--json"],
            cwd=root, env={"PATH": ""}, capture_output=True,
            input=body, check=True, timeout=20,
        )
        return json.loads(process.stdout)

    inquiry = ask("scan")["investigation"]
    by_role = {e["role"]: e for e in inquiry["evidence"]}
    assert by_role["field_calculation"]["symbol"] == "count"
    assert by_role["peer_field"]["symbol"] == "octets"
    assert by_role["other_read"]["symbol"] == "text"
    altered = source.replace("return len(raw)", "return len(raw.decode('utf-8'))")
    pair = ask("what-if", "--scan", "--replace", "reader.py", body=altered.encode())
    assert pair["replay_experiment"]["reason"] == "shared_path_changed"
    assert not (root / ".weave").exists()

    def readers(text):
        # Run only the two fixed strings above.
        names = {"View": SimpleNamespace, "Ticket": SimpleNamespace}
        exec(text, names)
        return names

    initial, changed = readers(source), readers(altered)
    sample = "Δ".encode()
    assert initial["badge"](sample) == initial["reserve"](sample) == 2
    assert changed["badge"](sample) == changed["reserve"](sample) == 1
    assert initial["display"](sample) == changed["display"](sample) == "Δ"
    assert initial["reserve"](b"\xff") == 1
    try:
        initial["badge"](b"\xff")
    except UnicodeDecodeError:
        pass
    else:
        raise AssertionError("Expected the original badge to reject invalid UTF-8.")
    print(inquiry["check"])
    print("Equal counts masked a lost decoding error. Changing the common helper "
          "kept the counts equal but changed their units.")


def check_request_order(binary, root):
    """Test the separate public entry even when every composed call passes."""
    def run(*args, stdin=None):
        return json.loads(subprocess.check_output(
            [binary, *args, "--json"], cwd=root, input=stdin,
            env={**os.environ, "PATH": ""}, timeout=20,
        ))

    source = """def organize(requests):
    keys = sorted(set(requests))
    position = {key: i for i, key in enumerate(keys)}
    return keys, [position[key] for key in requests]

def pick(stock, requests):
    keys, order = organize(requests)
    rows = [stock[key] for key in keys]
    return [rows[i] for i in order]

def invoice(stock, requests):
    keys, order = organize(requests)
    rows = pick(stock, keys)
    counts = [0] * len(keys)
    for index in order:
        counts[index] += 1
    return list(zip(rows, counts))
"""
    # Only these fixed programs are executed. No report text becomes code.
    proposal = source.replace("return [rows[i] for i in order]", "return rows")
    def program(text):
        ns = {}
        exec(text, ns)
        return ns

    file = root / "orders.py"
    file.write_bytes(source.encode())
    focus = ["--anchor", "orders.py#invoice"]
    cold = run("scan", "--stateless", *focus)
    question = cold["investigation"]
    roles = {v["role"] for v in question["evidence"]}
    assert {"first_unpack", "composed_call", "second_unpack"} <= roles
    assert not (root / ".weave").exists()
    run("setup")
    assert run("scan", *focus)["investigation"] == question
    replay = run("what-if", "--scan", *focus, "--replace", file.name,
                 stdin=proposal.encode())
    assert replay["replay_experiment"]["reason"] == "shared_path_changed"
    assert file.read_bytes() == source.encode()

    original, broken = program(source), program(proposal)
    stock = ["Pen", "Paper", "Clips", "Tape"]
    total = failures = 0
    for length in range(6):
        for order in itertools.product(range(len(stock)), repeat=length):
            expected = [stock[i] for i in order]
            bill = [(v, order.count(i)) for i, v in enumerate(stock) if i in order]
            assert original["pick"](stock, order) == expected
            assert original["invoice"](stock, order) == broken["invoice"](stock, order) == bill
            failures += broken["pick"](stock, order) != expected
            total += 1
    assert (failures, total) == (1349, 1365)
    print(question["check"])
    print(f"All {total} invoices agreed. The shortcut broke {failures} direct orders.")


def check_batches(binary, root):
    """Try a proposed manifest, then change only the encoding decision."""
    sample = Path(__file__).resolve().parents[1] / "examples" / "parcels"
    source = (sample / "batches.py").read_text(encoding="utf-8")
    tests = (sample / "test_batches.py").read_bytes()
    file = root / "batches.py"
    file.write_bytes(source.encode())
    (root / "test_batches.py").write_bytes(tests)

    def run(*args, text=""):
        return json.loads(subprocess.check_output(
            [binary, *args, "--json"], cwd=root, input=text.encode(),
            env={**os.environ, "PATH": ""}, timeout=20,
        ))

    # Only the bundled example and fixed changes below are executed.
    # Project data and scanner output never supply code.
    def program(text):
        ns = {}
        exec(compile(text, "batches.py", "exec"), ns)
        return ns

    def check_routes(ns):
        wrong = total = 0
        for length in range(6):
            for route in itertools.product(("Elm", "Pine", "Lake"), repeat=length):
                expected = [(k, len(list(g))) for k, g in itertools.groupby(route)]
                for indexed in (False, True):
                    assert ns["labels"](iter(route), indexed) == list(route)
                    stops, counts = ns["manifest"](iter(route), indexed)
                    wrong += list(zip(stops, counts, strict=True)) != expected
                    total += 1
        return wrong, total

    focus = ("--anchor", "batches.py#manifest")
    cold = run("scan", "--stateless", *focus)
    hit = cold["findings"][0]
    assert hit["kind"] == "result_branch"
    assert [e["symbol"] for e in hit["evidence"] if e["role"] == "unpack_test"] == ["manifest", "labels"]
    assert not (root / ".weave").exists()
    scope = run("setup")["memory"]
    assert run("scan", *focus)["findings"] == cold["findings"]
    print(hit["summary"])
    print(hit["alternative"])

    start = source.index("    stops, marks, cumulative = pack")
    end = source.index("\n\ndef labels", start)
    shortcut = source[:start] + "    return pack(route, indexed)[:2]\n" + source[end:]
    direct = source[:start] + "    return group_stops(route)\n" + source[end:]
    for proposed in (shortcut, direct):
        result = run("what-if", "--scan", *focus, "--replace", file.name, text=proposed)
        assert result["challenges"][0]["check"] == hit["check"]
        assert file.read_bytes() == source.encode()
    # Same producer, same branches, different meaning at the next read.
    helper = source.replace("end - start for start, end", "end for start, end")
    change = run("what-if", "--scan", *focus, "--replace", file.name, text=helper)
    warning = change["challenges"][0]
    assert warning["reason"] == "result_consumer_changed"
    assert warning["stages"][0]["symbol"] == "from_ends"
    bad, n = check_routes(program(shortcut))
    assert (bad, n) == (348, 728)
    assert check_routes(program(helper)) == (bad, n)
    assert check_routes(program(source)) == check_routes(program(direct)) == (0, n)
    print("Elm, Elm, Pine, Elm needs counts [2, 1, 1]. Indexed runs end at [2, 3, 4].")
    print(f"All {n} label lists agreed. The shortcut broke {bad} manifests.")
    print("Computing counts before encoding passed both checks in every case.")

    if scope == "off":
        denied = subprocess.run([binary, "remember", "Preserve parcel counts", "--at", "batches.py:manifest",
                                 "--check", "Compare counts"], cwd=root, capture_output=True, timeout=20)
        assert denied.returncode == 3 and not (root / ".weave/records.v1.json").exists()
        print("Memory off. Setup did not authorize retention. Use the test fixture for notebook cases.")
        return False
    assert scope == "reports"
    # A shortcut that passed before indexing was introduced. The entry and
    # check stay byte-identical. Only the producer changes in the next step.
    old = shortcut.replace("    if indexed:\n        return stops, list(accumulate(counts)), True\n", "")
    file.write_bytes(old.encode())
    record = run("remember", "Preserve parcel counts", "--at", "batches.py:manifest",
                 "--test", "test_batches.py:BatchTests::test_manifest_tracks_consecutive_stops",
                 "--check", "Repeat a stop and compare counts in both storage modes.")
    snapshot = run("status")["snapshot"]
    assert check_routes(program(old)) == (0, n)
    receipt = run("recheck", record["id"], "--snapshot", snapshot, "--at", "batches.py:pack",
                  "--passed", "Labels and per-stop quantities agreed on both modes.")
    assert receipt["state"] == "current"
    file.write_bytes(shortcut.encode())
    changed = run("memories")["records"][0]["rechecks"][-1]
    assert changed["state"] == "changed"
    assert any(e["symbol"] == "pack" and e["role"] == "changed_input" for e in changed["evidence"])
    assert file.read_bytes() == shortcut.encode()
    assert check_routes(program(shortcut)) == (bad, n)
    print("Changing only pack reopened the earlier pass. Replaying the check exposed the error.")
    return True


def check_composition(binary, root):
    """A one-use source looks worse until both readers change. No code comes from a report."""
    entry = ("from intake import collect\nfrom policy import validate\nfrom output import publish\n"
             "def post(values, sink):\n"
             "    items = collect(values)\n"
             "    approved = validate(items)\n"
             "    return publish(approved, sink)\n")
    versions = {
        "intake.py": ("def collect(values): return list(values)\n",
                      "def collect(values): return iter(values)\n"),
        "policy.py": (
            "def validate(items):\n"
            "    for v in items:\n"
            "        if v < 0: raise ValueError('negative')\n"
            "    return items\n",
            "def validate(items):\n"
            "    bad = False\n"
            "    for v in items:\n"
            "        if v < 0: bad = True\n"
            "        yield v\n"
            "    if bad: raise ValueError('negative')\n"),
        "output.py": (
            "def publish(items, sink):\n"
            "    sink.append('opened')\n"
            "    sink.append(sum(items))\n",
            "def publish(items, sink):\n"
            "    total = sum(items)\n"
            "    sink.extend(('opened', total))\n"),
    }
    (root / "report.py").write_bytes(entry.encode())
    (root / "case.txt").write_bytes(b"abort late with no output, then retry\n")
    for name, (start, _) in versions.items():
        (root / name).write_bytes(start.encode())

    def ask(*args, data=None):
        result = subprocess.run([binary, *args, "--json"], cwd=root,
                                input=None if data is None else json.dumps(data).encode(),
                                capture_output=True, env={**os.environ, "PATH": ""}, timeout=30, check=True)
        return json.loads(result.stdout)

    def program(flags, early=False):
        ns = {}
        for pair, selected in zip(versions.values(), flags, strict=True):
            code = pair[selected]
            if early:
                code = code.replace("bad = True", "raise ValueError('negative')")
            exec(code, ns)
        exec(entry[entry.index("def post"):], ns)
        return ns["post"]

    def outcomes(post, rows, torn):
        def source():
            yield from rows
            if torn:
                raise OSError("torn")
        sink = []
        error = None
        try:
            post(source(), sink)
        except (OSError, ValueError) as exc:
            error = (type(exc), exc.args)
        first = tuple(sink)
        post(iter((1, 2)), sink)
        return error, first, tuple(sink)

    def expected(rows, torn):
        # The input may fail after an invalid item. Reading the complete
        # source has precedence. The sink is observable across a retry.
        error = ((OSError, ("torn",)) if torn else
                 (ValueError, ("negative",)) if min(rows, default=0) < 0 else None)
        first = () if error else ("opened", sum(rows))
        return error, first, first + ("opened", 3)

    focus = ("--anchor", "report.py#post")
    cold = ask("scan", "--stateless", *focus)
    assert not (root / ".weave").exists()
    assert {"input_call", "producer_call", "consumer_call"} <= {
        s["role"] for s in cold["investigation"]["evidence"]}
    state = ask("setup")
    assert state["snapshot"] == cold["snapshot"]
    plan = {"focus": "one_pass", "changes": [
        {"id": "one_pass", "at": "intake.py#collect", "needs": ["validate_while_reading"]},
        {"id": "validate_while_reading", "at": "policy.py#validate", "needs": [["delay", "undo"]]},
        {"id": "delay", "at": "output.py#publish", "test": "case.txt"},
        {"id": "undo", "fixed": True},
        {"id": "preview", "needs": ["delay"]}]}
    proposed = ask("what-if", "--design", "-", data=plan)
    [route] = proposed["design"]["routes"]
    assert route["together"] == ["delay", "one_pass", "validate_while_reading"]
    assert route["also"][0]["id"] == "preview"
    assert "after" not in proposed
    cases = [(values, torn) for n in range(6)
             for values in itertools.product((-1, 0, 2), repeat=n) for torn in (False, True)]
    errors = {}
    snapshots = set()
    with tempfile.TemporaryDirectory() as folder:
        for flags in itertools.product((0, 1), repeat=3):
            args = []
            for name, change in zip(versions, flags, strict=True):
                if change:
                    replacement = Path(folder) / name
                    replacement.write_bytes(versions[name][1].encode())
                    args += ["--replace", name, "--with", replacement]
            if args:
                pair = ask("what-if", "--scan", *focus, *args)
                assert pair["before"]["snapshot"] == state["snapshot"]
                snapshots.add(pair["after"]["snapshot"])
            post = program(flags)
            errors[flags] = sum(outcomes(post, *case) != expected(*case) for case in cases)
    full = (1, 1, 1)
    early = program(full, early=True)
    assert len(snapshots) == 7 and state["snapshot"] not in snapshots
    assert not errors[0, 0, 0] and not errors[full]
    assert errors[1, 0, 0] and errors[1, 1, 0] and errors[1, 0, 1]
    assert all(outcomes(early, *c) == expected(*c) for c in cases if not c[1])
    missed = sum(outcomes(early, *c) != expected(*c) for c in cases)
    assert missed and ask("scan", *focus)["snapshot"] == state["snapshot"]
    # Include collection, validation, and the complete publication. This
    # process owns the counter. Allocations before the call are excluded.
    def peak(flags):
        post = program(flags)
        sink = []
        samples = range(100_000)
        tracemalloc.start()
        try:
            post(samples, sink)
            high = tracemalloc.get_traced_memory()[1]
        finally:
            tracemalloc.stop()
        assert sink == ["opened", 4_999_950_000]
        return high

    costs = [peak(flags) for flags in ((0, 0, 0), (0, 1, 1), full)]
    print(f"Eight compositions on {len(cases)} inputs each. A one-use input alone broke "
          f"{errors[1, 0, 0]} cases. Incremental validation left {errors[1, 1, 0]} errors. "
          f"Deferring publication fixed them. Rejecting immediately lost {missed} input failures.")
    print("Peak traced bytes for 100,000 readings including publication. "
          f"Original {costs[0]}, new readers {costs[1]}, complete proposal {costs[2]}.")



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--batches", action="store_true", help="Run only the parcel manifest comparison")
    args = parser.parse_args()
    if not __debug__:
        raise SystemExit("Run with Python assertions enabled.")
    with tempfile.TemporaryDirectory() as tmp:
        reports = check_batches(args.binary.resolve(strict=True), Path(tmp))
    if args.batches:
        return
    with tempfile.TemporaryDirectory() as tmp:
        check_composition(args.binary.resolve(strict=True), Path(tmp))
    with tempfile.TemporaryDirectory() as tmp:
        check_discovery(args.binary.resolve(strict=True), Path(tmp))
    with tempfile.TemporaryDirectory() as tmp:
        check_growth(args.binary.resolve(strict=True), Path(tmp))
    if reports:
        for check in (check_opportunities, check_existing_index, check_project_map):
            with tempfile.TemporaryDirectory() as tmp:
                check(args.binary.resolve(strict=True), Path(tmp))
    else:
        print("Three retained-history scenarios require the simulated owner. See docs/verification.md.")
    with tempfile.TemporaryDirectory() as tmp:
        check_conditional_policy(args.binary.resolve(strict=True), Path(tmp))
    with tempfile.TemporaryDirectory() as tmp:
        check_export(args.binary.resolve(strict=True), Path(tmp))
    with tempfile.TemporaryDirectory() as tmp:
        check_shared_producer(args.binary.resolve(strict=True), Path(tmp))
    with tempfile.TemporaryDirectory() as tmp:
        check_request_order(args.binary.resolve(strict=True), Path(tmp))
    with tempfile.TemporaryDirectory() as tmp:
        check_field_sources(args.binary.resolve(strict=True), Path(tmp))


if __name__ == "__main__":
    main()

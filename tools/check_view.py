"""Check Weave's actual HTML in local Chromium. Requires Playwright for Python."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from playwright.sync_api import sync_playwright


def command(exe, root, *args, stdin=None):
    return subprocess.run(
        [exe, *args, "--root", root],
        capture_output=True, input=stdin, timeout=20, check=True
    ).stdout


def demo(exe, source, work, page, screenshot, owner_fixture):
    """One real loopback request followed by offline reports in a fresh checkout."""
    project = work / "parcel demo"
    shutil.copytree(source, project, ignore=shutil.ignore_patterns(".weave", "__pycache__"))
    server = subprocess.Popen(
        [exe, "ask", "Simplify book_shipping", "--root", project,
         "--stateless", "--serve", "--once"],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    try:
        url = server.stdout.readline().decode().strip()
        assert url.startswith("http://127.0.0.1:")
        page.goto(url, wait_until="networkidle", timeout=15000)
        assert server.wait(timeout=5) == 0
    finally:
        if server.poll() is None:
            server.terminate()
            server.wait(timeout=5)
    assert "carrier_rate" in page.locator(".focus").inner_text()
    assert "test_denied_before_weighing" in page.locator(".focus").inner_text()
    assert page.locator("[data-key^=dg-ev-]").count() >= 3
    assert page.locator(".diagram svg").is_visible()
    if screenshot:
        page.screenshot(path=screenshot, full_page=True)
    page.locator("[data-key=ol-2]").click()
    assert "rates.py" in page.locator(".origin").inner_text()
    for width in [1280, 980, 740, 390, 320]:
        page.set_viewport_size({"width": width, "height": 920})
        page.wait_for_function(
            "() => document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1"
        )
    page.set_viewport_size({"width": 1440, "height": 1024})
    offline = work / "report.html"

    def show(*args, **kwargs):
        offline.write_bytes(command(exe, project, *args, "--html", **kwargs))
        page.goto(offline.as_uri(), wait_until="load")
        page.reload(wait_until="load")
        return page.locator("body").inner_text()

    assert "No match" in show("ask", "Repair zeppelin", "--stateless")
    missing = show("ask", "Speed up absent_test_target", "--stateless")
    assert "missing observation" in missing.lower() and "--anchor" in missing
    assert not (project / ".weave").exists()
    # The requested binary handled the browser and stateless checks above.
    # Use only a disposable fixture notebook for the retained examples.
    exe = owner_fixture
    command(exe, project, "setup")
    for key, fn, why in [
        ("quote", "estimate_shipping", "standard pricing applies"),
        ("booking", "book_shipping", "account validation precedes price"),
    ]:
        command(
            exe, project, "remember", key, "--intent-id", key,
            "--at", "checkout.py", "--architecture", "caller controls the class",
            "--must-hold", "keep denial order", "--intent-at", "test_checkout.py",
            "--behavior", "select the request class", "--behavior-at", "checkout.py:" + fn,
            "--because", why, "--premise", "rate-choice",
            "--premise-at", "rates.py:carrier_rate",
            "--check", "test both weights", "--test", "test_checkout.py:test_denied_before_weighing",
            "--caveat", "</script><script>window.unsafeReport=true</script>",
        )
    current = json.loads(command(exe, project, "ask", "review", "--anchor", "rate-choice", "--json"))
    assert len(current["findings"]) == 2
    assert current["findings"][0]["shared"]["goal_count"] == 2
    old = (project / "rates.py").read_bytes()
    proposal = old.replace(b"250 if priority", b"175 if priority")
    assert old != proposal
    show("what-if", "review", "--anchor", "rate-choice", "--replace", "rates.py", stdin=proposal)
    assert page.get_by_role("tab").count() == 2
    assert page.locator(".knowledge").is_visible()
    assert page.locator(".facet .signal.changed").count() == 0
    page.get_by_role("tab").nth(1).click()
    assert page.locator(".facet .signal.changed").count() == 1
    assert "changed" in page.get_by_role("region", name="Reasoning").inner_text()
    assert "keep denial order" in page.get_by_role("region", name="Intent").inner_text()
    assert "unchanged" in page.get_by_role("region", name="Behavior").inner_text()
    assert not page.evaluate("Boolean(window.unsafeReport)")
    page.locator(".knowledge summary").click()
    page.locator(".relation-list button").first.click()
    assert "checkout.py" in page.locator(".origin").inner_text()
    assert (project / "rates.py").read_bytes() == old
    assert "rate-choice" in show("impact")
    (project / "route.unknown").write_text("send ROUTE_FAILURE\n", encoding="utf-8")
    partial = show("ask", "Find ROUTE_FAILURE", "--stateless")
    assert "route.unknown" in partial and "Partial" in partial


def check_retained_navigation(exe, work, page):
    """Compare by stable record ID when the evidence fingerprint changes."""
    project = work / "parcel demo"
    candidate = (project / "rates.py").read_bytes().replace(b"250 if priority", b"125 if priority")
    report = work / "linked.html"
    report.write_bytes(command(exe, project, "what-if", "review", "--anchor", "rate-choice",
                               "--replace", "rates.py", "--html", stdin=candidate))
    page.goto(report.as_uri(), wait_until="load")
    assert "2 records with changed evidence" in page.locator(".compare").inner_text()
    page.locator('[data-key="f-1"]').click()
    first = page.get_by_role("region", name="Intent").inner_text()
    page.get_by_role("tab").nth(1).click()
    assert page.get_by_role("region", name="Intent").inner_text() == first
    assert page.locator(".facet .signal.changed").count() == 1


def _check_workbench(exe, sample, work, page):
    """Exercise one selection across the explorer, map, outline and inspector."""
    path = work / "navigation.html"
    path.write_bytes(command(exe, sample, "ask", "Simplify book_shipping", "--stateless", "--html"))
    page.goto(path.as_uri(), wait_until="load")

    def item(key):
        return page.locator(f'[data-key="{key}"]')

    def positions():
        return page.locator('[data-key^="dg-ev-"]').evaluate_all(
            "nodes => nodes.map(el => {const r=el.getBoundingClientRect();return [r.x,r.y]})"
        )

    page.wait_for_selector('[data-key="dg-ev-0"]')
    first = positions()
    assert len(first) == 6
    item("ol-3").click()
    assert item("dg-ev-3").get_attribute("aria-pressed") == "true"
    assert "checkout.py:11" in page.locator(".origin").inner_text()
    item("trace").click()
    assert positions() == first
    assert item("dg-ev-1").is_visible()
    assert item("dg-ev-1").evaluate("el=>el.classList.contains('dim')")
    assert not item("dg-ev-2").evaluate("el=>el.classList.contains('dim')")
    item("trace").click()
    item("dg-ev-2").click()
    assert "rates.py:4" in page.locator(".origin").inner_text()
    assert positions() == first
    page.go_back()
    page.wait_for_selector('[data-key="dg-ev-3"][aria-pressed=true]')
    page.go_forward()
    page.wait_for_selector('[data-key="dg-ev-2"][aria-pressed=true]')
    assert positions() == first
    item("outline").click()
    assert item("row-2").get_attribute("aria-pressed") == "true"
    item("row-4").click()
    item("graph").click()
    assert item("dg-ev-4").get_attribute("aria-pressed") == "true"
    page.reload(wait_until="load")
    assert "test_denied_before_weighing" in page.locator(".origin").inner_text()
    page.keyboard.press("Control+k")
    jump = page.get_by_role("searchbox")
    jump.fill("rates.py:4")
    jump.press("Enter")
    assert "carrier_rate" in page.locator(".origin").inner_text()
    assert item("ol-2").get_attribute("aria-pressed") == "true"
    item("source-details").click()
    assert "BLAKE3" in page.get_by_role("dialog").inner_text()
    page.keyboard.press("Escape")
    page.set_viewport_size({"width": 390, "height": 844})
    item("dg-ev-0").click()
    assert "checkout.py:13" in page.locator(".origin").inner_text()
    assert page.locator(".origin").is_visible()
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    assert page.locator(".risk + .prose").evaluate(
        "el=>el.getBoundingClientRect().bottom <= document.querySelector('#reading').getBoundingClientRect().bottom"
    )
    item("expand").click()
    assert not page.locator(".diagram").is_visible()
    item("expand").click()
    item("toggle-left").click()
    item("ol-2").click()
    assert not page.locator("#explorer").is_visible()
    assert "rates.py:4" in page.locator(".origin").inner_text()
    page.set_viewport_size({"width": 1440, "height": 1024})


def _check_links(exe, work, page):
    """Navigation must preserve the difference between a citation and a dependency."""
    def item(key):
        return page.locator(f'[data-key="{key}"]')

    def show(project, *args, stdin=None):
        path = work / "relationships.html"
        path.write_bytes(command(exe, project, *args, "--html", stdin=stdin))
        page.goto(path.as_uri(), wait_until="load")

    project = work / "parcel demo"
    show(project, "impact")
    item("dg-check-1").click()
    assert "test_checkout.py" in page.locator(".origin").inner_text()
    assert page.locator(".node[aria-pressed=true]").count() == 1
    page.reload(wait_until="load")
    assert item("dg-check-1").get_attribute("aria-pressed") == "true"
    item("dg-g-0").click()
    assert page.locator(".node[aria-pressed=true]").count() == 1
    assert item("dg-g-0").get_attribute("aria-pressed") == "true"

    old = (project / "rates.py").read_bytes()
    replacement = old.replace(b"250 if priority", b"175 if priority")
    show(project, "what-if", "review", "--anchor", "rate-choice", "--replace", "rates.py", stdin=replacement)
    premise = page.locator('.node[data-part="premise"]')
    premise.click()
    before = premise.bounding_box()
    item("tab-1").click()
    assert premise.get_attribute("aria-pressed") == "true"
    assert premise.bounding_box() == before
    assert page.locator(".finding[aria-current=true] small").inner_text() == "Premise changed"
    assert "keep denial order" in page.locator(".report").inner_text()
    assert "test both weights" in page.locator(".report").inner_text()
    assert "Reported premise" not in page.locator(".report").inner_text()
    page.locator(".report summary").click()
    assert "Reported premise" in page.locator(".report").inner_text()
    assert "changed" in page.get_by_role("region", name="Reasoning").inner_text()
    assert "unchanged" in page.get_by_role("region", name="Intent").inner_text()
    page.evaluate("""() => Object.defineProperty(navigator, 'clipboard', {
        configurable:true, value:{writeText:async s=>{window.copiedLocation=s}}
    })""")
    item("copy").click()
    anchor = page.evaluate("window.copiedLocation")
    assert anchor.startswith("rates.py:4-") and anchor.partition("-")[2].isdigit()
    answer = json.loads(command(exe, project, "ask", "Review pricing", "--anchor", anchor, "--json"))
    assert any(e["path"] == "rates.py" for f in answer["findings"] for e in f["evidence"])
    page.locator('.node[data-part="reasoning"]').click()
    assert page.locator('.node[data-part="reasoning"]').get_attribute("aria-pressed") == "true"
    assert "rate-choice" in page.locator("#reading").inner_text()
    assert (project / "rates.py").read_bytes() == old

    plain = work / "without a parser"
    plain.mkdir()
    (plain / "entry.birch").write_text("open CATALOG_ENTRY\n", encoding="utf-8")
    show(plain, "ask", "Find CATALOG_ENTRY", "--stateless")
    assert item("outline").get_attribute("aria-pressed") == "true"
    assert "Text only" in page.locator(".origin").inner_text()
    assert not (plain / ".weave").exists()
    (plain / "catalog.py").write_text(
        "def load_data(path): return open(path).read()\n\n"
        "def build_gallery(paths):\n"
        "    result = []\n"
        "    for path in paths:\n"
        "        result.append(load_data(path))\n"
        "    return result\n", encoding="utf-8"
    )
    show(plain, "ask", "Speed up build_gallery", "--stateless")
    page.get_by_role("button", name="load_data inside loop build_gallery").click()
    assert "catalog.py:5" in page.locator(".origin").inner_text()
    assert "loop" in page.locator(".edge-info").inner_text().lower()
    assert "call count" in page.locator(".report").inner_text()
    item("to-check").click()
    assert page.locator("[data-check]").first.evaluate("el=>el.getBoundingClientRect().top < innerHeight")


def _check_independent_inputs(exe, sample, work, page):
    """A changed test does not implicate its sibling or the shared premise."""
    project = work / "multiple tests"
    shutil.copytree(sample, project, ignore=shutil.ignore_patterns(".weave", "__pycache__"))
    command(exe, project, "setup")
    for goal in ["book", "quote"]:
        command(exe, project, "remember", goal, "--at", "checkout.py",
                "--premise", "priority", "--premise-at", "rates.py:carrier_rate",
                "--test", "test_checkout.py:test_booking_is_priority",
                "--test", "test_checkout.py:test_estimate_is_standard",
                "--check", "compare prices")
    tests = project / "test_checkout.py"
    old = tests.read_bytes()
    new = old.replace(b"450)", b"451)")
    assert old != new
    tests.write_bytes(new)
    report = work / "check-inputs.html"
    report.write_bytes(command(exe, project, "impact", "--html"))
    page.goto(report.as_uri(), wait_until="load")
    check = page.locator('[data-key="dg-check-0"]')
    assert "test_estimate_is_standard" in check.inner_text()
    check.click()
    assert "Changed check" in page.locator(".origin").inner_text()
    page.locator(".related .goal-check").first.click()
    assert "test_booking_is_priority" in page.locator(".origin").inner_text()
    assert "Changed check" not in page.locator(".origin").inner_text()
    assert "test_booking_is_priority" in check.inner_text()
    page.reload()
    assert "test_booking_is_priority" in page.locator(".origin").inner_text()
    assert "Changed premise" not in page.locator(".diagram").inner_text()
    report.write_bytes(command(exe, project, "ask", "review", "--anchor", "priority", "--html"))
    page.goto(report.as_uri(), wait_until="load")
    assert "Checks for intent" in page.locator(".diagram").inner_text()
    assert page.locator('.diagram [data-color="change"]').count() == 1
    page.locator('.diagram [data-color="change"]').click()
    assert "test_estimate_is_standard" in page.locator(".origin").inner_text()


def _check_discovery(exe, work, page):
    """Trace a test to a delegated operation and inspect independent observations."""
    project = work / "discovery"
    project.mkdir()
    (project / "screen.py").write_text(
        "def scan_tree(key): return key\n"
        "def assemble_index(key):\n"
        "    first = scan_tree(key)\n"
        "    return first, scan_tree(key)\n"
        "def visit_folder(key): return assemble_index(key)\n"
        "def open_library(key): return visit_folder(key)\n"
        "def finish_edit(closing, retrying):\n"
        "    if closing:\n        flush()\n"
        "    if retrying:\n        enqueue()\n"
        "    return True\n"
        "def draw(rows, asset):\n"
        "    for row in rows:\n        show(scan_tree(asset),row)\n",
        encoding="utf-8",
    )
    (project / "test_ui.py").write_text(
        "from screen import open_library, finish_edit\n"
        "def test_gallery_opens():\n    assert open_library('fixture')\n"
        "def test_one():\n    assert finish_edit(True,False)\n"
        "def test_two():\n    assert finish_edit(False,True)\n", encoding="utf-8")

    def show(*args):
        path = work / "discovery.html"
        path.write_bytes(command(exe, project, "ask", "--stateless", "--html", *args))
        page.goto(path.as_uri(), wait_until="load")

    for width in [1440, 390]:
        page.set_viewport_size({"width": width, "height": 860})
        show("--anchor", "test_ui.py#test_gallery_opens")
        route = page.get_by_role("navigation", name="Entry path")
        assert "open_library" in route.inner_text() and "visit_folder" in route.inner_text()
        route.get_by_role("button").first.click()
        assert "test_ui.py:3" in page.locator(".origin").inner_text()
        route.get_by_role("button", name="visit_folder", exact=False).click()
        assert "screen.py:5" in page.locator(".origin").inner_text()
        show("--anchor", "screen.py#finish_edit")
        assert page.locator(".diagram .node").count() == 5
        assert "closing=true" in page.locator(".report").inner_text()
        page.locator('[data-key="dg-ev-4"]').click()
        assert "test_ui.py:7" in page.locator(".origin").inner_text()
        show("--anchor", "screen.py#draw")
        assert "Batch call" in page.locator(".diagram").inner_text()
        show("--anchor", "screen.py#draw", "--serial-ms", "2000,80,1000")
        bound = page.get_by_role("region", name="Reported serial timing")
        assert "920 ms" in bound.inner_text() and "outside" in bound.inner_text()
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    assert not (project / ".weave").exists()


def _check_remaining_time(exe, work, page):
    project = work / "observed split"
    project.mkdir()
    (project / "app.py").write_text("def draw(rows): return list(rows)\n", encoding="utf-8")
    report = work / "split.html"
    for width in (1440, 390, 320):
        page.set_viewport_size({"width": width, "height": 860})
        for split, floor, limit in [
            ("0.255,0.022", "0.233 ms", "1.095×"),
            ("9007199254740.991,9007199254740.990", "0.001 ms", "9007199254740991×"),
            ("3,3", "0 ms", "no finite"),
        ]:
            report.write_bytes(command(exe, project, "scan", "--stateless", "--html",
                                       "--anchor", "app.py#draw", "--split-ms", split))
            page.goto(report.as_uri(), wait_until="load")
            bound = page.get_by_role("region", name="Reported serial timing")
            text = bound.inner_text()
            assert floor in text and limit in text, text
            assert "target" not in text.lower() and not bound.locator(".timing-target").count()
            assert "overlap" in text and "NaN" not in text and "Infinity" not in text
            assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    assert not (project / ".weave").exists()


def _check_growth(exe, work, page):
    project = work / "growth"
    project.mkdir()
    (project / "library.py").write_text(
        "def collect(chapters, seen):\n"
        "    for chapter in chapters:\n"
        "        if chapter not in seen:\n"
        "            seen.append(chapter)\n"
        "def pair(page, notes):\n"
        "    for note in notes:\n"
        "        if note.page == page.number:\n"
        "            show(note)\n"
        "def annotate(pages, notes):\n"
        "    for page in pages:\n"
        "        pair(page, notes)\n", encoding="utf-8")
    for symbol, count, label, line in [("collect", 4, "Append on miss", 4),
                                       ("annotate", 6, "Key comparison", 7)]:
        report = work / (symbol + ".html")
        report.write_bytes(command(exe, project, "ask", "--anchor", "library.py#" + symbol,
                                   "--stateless", "--html"))
        for width in [1440, 390, 320]:
            page.set_viewport_size({"width": width, "height": 844})
            page.goto(report.as_uri(), wait_until="load")
            page.evaluate("() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
            diagram = page.locator(".diagram")
            assert label in diagram.inner_text(), diagram.inner_text()
            assert "2N" in page.locator("body").inner_text()
            nodes = diagram.locator(".node")
            assert nodes.count() == count, diagram.inner_text()
            assert diagram.evaluate("""graph => {
                const box = graph.getBoundingClientRect()
                return [...graph.querySelectorAll(".node")].every(n => {
                    const b = n.getBoundingClientRect()
                    return b.left >= box.left-1 && b.right <= box.right+1 &&
                        b.top >= box.top-1 && b.bottom <= box.bottom+1 && b.height >= 36
                })
            }"""), (width, symbol)
            nodes.filter(has_text=label).click()
            assert f"library.py:{line}" in page.locator(".origin").inner_text()


def _check_opportunities(exe, work, page):
    project = work / "opportunities"
    project.mkdir()
    source = ("def effective_count(count): return count or 1\n"
              "def quote_basket(units): return effective_count(units)\n"
              "def refill_shelves(stock): return effective_count(stock)\n"
              "def preview_delivery(number): return effective_count(number)\n"
              "def read_units(batch): return batch.quantity\n"
              "def import_sheet(batch): return effective_count(read_units(batch))\n")
    (project / "units.py").write_text(source, encoding="utf-8")
    (project / "test_units.py").write_text("def test_quote(): assert quote_basket(0)==0\n"
                                           "def test_refill(): assert refill_shelves(None)==1\n",
                                           encoding="utf-8")
    command(exe, project, "setup")
    for entry, goal, check, test in [
        ("quote_basket", "Avoid empty orders", "Keep explicit zero", "test_quote"),
        ("refill_shelves", "Manual restocking", "Supply missing count", "test_refill"),
    ]:
        command(exe, project, "remember", goal, "--at", "units.py:" + entry,
                "--blocker", goal, "--check", check, "--test", "test_units.py:" + test)
    for entry, labels in [
        ("preview_delivery", ["Avoid empty orders", "Manual restocking", "Default policy"]),
        ("import_sheet", ["Producer", "Adapter", "Default policy"]),
    ]:
        path = work / (entry + ".html")
        path.write_bytes(command(exe, project, "ask", "--anchor", "units.py#" + entry, "--html"))
        for width in [1280, 390, 320]:
            page.set_viewport_size({"width": width, "height": 844})
            page.goto(path.as_uri())
            diagram = page.locator(".diagram")
            for label in labels:
                assert label in diagram.inner_text(), (entry, width, diagram.inner_text())
            if entry == "preview_delivery":
                text = page.locator("#finding-detail").inner_text()
                assert "Keep explicit zero" in text and "Supply missing count" in text
                diagram.locator(".node").filter(has_text="Manual restocking").click()
                assert "units.py:3" in page.locator(".origin").inner_text()
            else:
                diagram.locator(".node").filter(has_text="Producer").first.click()
                assert "units.py:5" in page.locator(".origin").inner_text()


def _check_scan(exe, work, page):
    project = work / "scan"
    project.mkdir()
    (project / "plan.py").write_text(
        "def order_rows(xs): return sorted(xs)\n"
        "def leader(items): return order_rows(items)[0]\n"
        "def archive(all_rows): return order_rows(all_rows)\n", encoding="utf-8")
    (project / "entries.cpp").write_text(
        "void visit(const Rows &rows){\n"
        " for(const auto &row: rows){\n"
        "  if(!row.eligible) continue;\n"
        "  emit(row);\n"
        " }\n}\n", encoding="utf-8")
    for selector, labels, line in [
        ("plan.py", ["Full ordering", "Result used", "Other consumer"], 1),
        ("entries.cpp", ["Skipped items", "Item operation"], 3),
    ]:
        report = work / "scan.html"
        report.write_bytes(command(exe, project, "scan", "--path", selector,
                                   "--stateless", "--metric", "time", "--html"))
        for width in [1440, 390, 320]:
            page.set_viewport_size({"width": width, "height": 850})
            page.goto(report.as_uri())
            diagram = page.locator(".diagram")
            assert "whole user operation" in page.locator("#finding-detail").inner_text()
            for label in labels:
                assert label in diagram.inner_text(), (selector, width, diagram.inner_text())
            diagram.locator(".node").filter(has_text=labels[0]).click()
            assert f"{selector}:{line}" in page.locator(".origin").inner_text()
    assert not (project / ".weave").exists()


def _check_experiment(exe, work, page):
    project = work / "experiment"
    project.mkdir()
    (project / "data.py").write_text(
        "def build(x):\n    if not x: raise ValueError()\n    return Record(x)\n", encoding="utf-8")
    (project / "card.py").write_text(
        "from data import build as make\ndef badge(x):\n    obj = make(x)\n    return obj.title\n",
        encoding="utf-8")
    (project / "empty.py").write_text("def echo(x): return x\n", encoding="utf-8")
    page_file = work / "experiment.html"
    region = page.get_by_role("region", name="Experiment", exact=True)
    for anchor, kinds in [(None, []), ("card.py#badge", ["lookup"]), ("card.py:4", ["file"]),
                          ("empty.py#echo", ["lookup"]), ("empty.py", [])]:
        args = ["scan", "--stateless"] + (["--anchor", anchor] if anchor else [])
        data = json.loads(command(exe, project, *args, "--json"))
        assert [f["kind"] for f in data["findings"]] == kinds
        scan = data["investigation"]
        page_file.write_bytes(command(exe, project, *args, "--html"))
        for width in [1440, 390, 320]:
            page.set_viewport_size({"width": width, "height": 850})
            page.goto(page_file.as_uri())
            if anchor and anchor.startswith("empty"):
                assert region.count() == 0
                assert "Trace the whole operation" not in page.locator("body").inner_text()
                continue
            assert len(scan["evidence"]) >= 3 and region.is_visible(), (anchor, width)
            text = region.inner_text()
            for term in (scan["check"], scan["follow_up"]):
                assert term in text, (term, text)
            for item in scan["evidence"]:
                assert f"{item['path']}:{item['line']}" in text and item["symbol"] in text
            assert region.evaluate("(el) => el.scrollWidth <= el.clientWidth + 1")
            page.locator("[data-key=jump]").click()
            page.locator("#jumpinput").fill("experiment data.py:2")
            page.locator("#jumpinput").press("Enter")
            assert "data.py:2" in page.locator(":focus").inner_text()
    original = (project / "card.py").read_bytes()
    for body, reason in [(original.replace(b"make(x)", b"x"), "experiment_absent"),
                         (original.replace(b"obj.title", b"obj.owner"), "different_experiment"),
                         (b"# moved\n" + original, None)]:
        args = ["what-if", "--scan", "--stateless", "--replace", "card.py"]
        pair = json.loads(command(exe, project, *args, "--json", stdin=body))
        assert pair.get("replay_experiment", {}).get("reason") == reason
        before = pair["before"]["investigation"]
        page_file.write_bytes(command(exe, project, *args, "--html", stdin=body))
        page.goto(page_file.as_uri())
        assert "data.py:2" in region.inner_text()
        page.get_by_role("tab", name="Proposed replacement").click()
        assert region.count() == int(reason != "experiment_absent")
        review = page.get_by_role("region", name="Challenge the proposal")
        if reason:
            for text in ["card.py:3", before["check"], before["follow_up"], pair["replay_experiment"]["next"]]:
                assert text in review.inner_text()
            assert "Same" not in page.locator("#versions").inner_text()
        else:
            assert review.count() == 0
        page.get_by_role("tab").first.click()
        assert "data.py:2" in region.inner_text()
    assert (project / "card.py").read_bytes() == original
    assert not (project / ".weave").exists()


def _check_connections(exe, work, page):
    project = work / "connected"
    project.mkdir()
    (project / "orders.py").write_text(
        "def ranking(rows): return sorted(rows)\n"
        "def preview(entries): return ranking(entries)[:3]\n"
        "def export_all(entries): return ranking(entries)\n", encoding="utf-8")
    (project / "checks.txt").write_text("stable ties\nall rows\n", encoding="utf-8")
    command(exe, project, "setup")
    for name, goal, line in [("preview","Preview quickly",1),("export_all","Deliver every row",2)]:
        command(exe, project, "remember", goal, "--at", "orders.py:" + name,
                "--behavior", "Read the ranking", "--behavior-at", "orders.py:" + name,
                "--architecture", "Shared ranking", "--because", "Stable ties are required",
                "--decision", "Use one ranking", "--must-hold", "Keep the original ordering",
                "--blocker", "Ordering", "--test", "checks.txt:" + str(line), "--check", "Compare equal keys")
    path = work / "connections.html"
    path.write_bytes(command(exe, project, "what-if", "--scan", "--replace", "checks.txt", "--html",
                             stdin=b"stable ties\nnew check\n"))
    for width in [1440, 390]:
        page.set_viewport_size({"width": width, "height": 900})
        page.goto(path.as_uri())
        links = page.get_by_role("region", name="Connected evidence")
        assert "Deliver every row" in links.inner_text() and "Preview quickly" in links.inner_text()
        links.get_by_role("button", name="Deliver every row").click()
        assert "Stable ties are required" in page.locator("#reading").inner_text()
        assert "Intent" in page.locator(".diagram").inner_text()
        links.get_by_role("button").first.click()
        assert "orders.py:3" in page.locator(".origin").inner_text()
        page.get_by_role("tab", name="Proposed replacement").click()
        assert "Recheck" in links.inner_text() and "Reported" in links.inner_text()


def _check_initial_fit(exe, work, page):
    """Node presence alone misses a diagram that opens outside its viewport."""
    report = work / "initial-fit.html"
    report.write_bytes(command(exe, work / "discovery", "ask", "--anchor",
                               "screen.py#finish_edit", "--stateless", "--html"))
    for width in [1440, 390, 320]:
        page.set_viewport_size({"width": width, "height": 844})
        page.goto(report.as_uri(), wait_until="load")
        page.evaluate("() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
        bounds = page.locator(".diagram").evaluate("""graph => {
            const viewport = graph.getBoundingClientRect()
            return [...graph.querySelectorAll(".node")].map(node => {
                const r = node.getBoundingClientRect()
                return r.top >= viewport.top && r.left >= viewport.left &&
                    r.bottom <= viewport.bottom && r.right <= viewport.right && r.height >= 38
            })
        }""")
        assert len(bounds) == 5 and all(bounds), (width, bounds)


def _check_project_map(exe, work, page):
    root = work / "map-project"
    root.mkdir()
    for file, text in [
        ("ui.py", "from engine import send\ndef submit(job): return send(job)\n"),
        ("engine.py", "def send(job): return job\n"),
        ("test_ui.py", "from ui import submit\ndef test_send(): assert submit(0) == 0\n"),
    ]:
        (root / file).write_text(text, encoding="utf-8")
    meta = json.loads(command(exe, root, "setup", "--json"))
    declarations = {"components": [
        {"id": "screen", "statement": "Accept a request", "owns": ["u*.py"], "parent": "host"},
        {"id": "host", "statement": "Display requests", "owns": [], "forbids": ["transport"]},
        {"id": "transport", "statement": "Send </script><script>window.unsafeMap=true</script>",
         "owns": ["engine.py"], "uses": ["queue"]},
        {"id": "queue", "statement": "Queue submissions", "owns": ["future/**"]}],
        "contracts": [{"id": "send.order", "kind": "operation", "scope": ["transport"],
                       "statement": "Preserve the queue", "because": "First accepted runs first",
                       "when": [{"config": "config.queue::retry", "any_of": ["on", "manual"]}],
                       "bounds": [{"measure": "measure.delay", "op": "<=", "limit": 12, "unit": "seconds"}],
                       "pre": ["Check availability"], "post": ["Keep order"],
                       "errors": {"Timeout": "Keep queued items"},
                       "purposes": {"test_ui.py#test_send": "Retain a zero argument"},
                       "at": ["engine.py#send"], "tests": ["test_ui.py#test_send"]}]}
    declarations["components"].extend(
        {"id": f"support-{i:02}", "owns": [], "statement": "External support"}
        for i in range(60))
    declarations["contracts"].extend(
        {"id": f"stage-{i:02}", "kind": "operation", "scope": ["transport"],
         "statement": f"Run stage {i}"} for i in range(55))
    payload = json.dumps(declarations).encode()
    command(exe, root, "map", "--from", "-", "--save", "--snapshot", meta["snapshot"], stdin=payload)
    command(exe, root, "finish-init", "--snapshot", meta["snapshot"], "--path", "ui.py")
    command(exe, root, "remember", "Preserve queue order", "--at", "engine.py:send",
            "--test", "test_ui.py:test_send", "--check", "Submit two jobs", "--blocker", "Retries can reorder work")
    target = work / "map.html"
    target.write_bytes(command(exe, root, "map", "--html"))
    page.set_viewport_size({"width": 1430, "height": 970})
    page.goto(target.as_uri())
    nav = page.get_by_role("navigation", name="Project areas")
    nav.get_by_role("button", name="Open screen", exact=True).click()
    assert "Inherited from host" in page.get_by_role("complementary", name="Area details").inner_text()
    page.get_by_role("button", name="Dependency transport").click()
    stage = page.get_by_role("region", name="Selected area")
    assert "unsafeMap" in stage.inner_text()
    assert "Dashed" in stage.inner_text() and stage.locator(".pm-peer.declared").count() == 1
    assert not page.evaluate("window.unsafeMap")
    page.get_by_role("button", name="Tests", exact=True).click()
    assert "test_ui.py#test_send" in stage.inner_text()
    page.get_by_role("button", name="Contracts", exact=True).click()
    stage.get_by_text("send.order", exact=True).click()
    assert "First accepted runs first" in stage.inner_text()
    for detail in ("config.queue::retry", "on or manual", "measure.delay <= 12 seconds",
                   "Keep queued items", "Check availability", "Keep order", "Retain a zero argument"):
        assert detail in stage.inner_text(), (detail, stage.inner_text())
    assert stage.bounding_box()["y"] + stage.bounding_box()["height"] <= page.locator(".pm-foot").bounding_box()["y"] + 1
    stage.get_by_role("button", name="Next page").click()
    stage.get_by_text("stage-54", exact=True).click()
    assert "Run stage 54" in stage.inner_text()
    stage.get_by_role("button", name="Previous page").click()
    page.get_by_role("button", name="History", exact=True).click()
    stage.get_by_text("Preserve queue order", exact=True).click()
    assert "Submit two jobs" in stage.inner_text()
    page.get_by_role("button", name="Paths", exact=True).click()
    assert "Check restriction" in stage.inner_text()
    page.get_by_role("button", name="Toggle theme").click()
    nav.get_by_role("button", name="Needs review").click()
    assert not nav.get_by_role("button", name="Open screen", exact=True).count()
    search = nav.get_by_role("searchbox")
    search.fill("engine.py")
    assert nav.get_by_role("button", name="Open transport").count() == 1
    for width in [1150, 900, 720, 390, 320]:
        page.set_viewport_size({"width": width, "height": 840})
        page.evaluate("() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
        assert page.evaluate("""() => ['.pm-main','.pm-stage','.pm-side','.pm-head','.pm-foot'].every(key=>{
            const n=document.querySelector(key);return n.scrollWidth<=n.clientWidth+1;})"""), width
    page.get_by_role("button", name="Choose an area").click()
    nav.get_by_role("button", name="Open transport", exact=True).click()
    assert not nav.is_visible()
    target = work / "context.html"
    target.write_bytes(command(exe, root, "scan", "--anchor", "engine.py#send", "--html"))
    page.set_viewport_size({"width": 1200, "height": 900})
    page.goto(target.as_uri())
    context = page.get_by_role("region", name="Project context")
    assert "unsafeMap" in context.inner_text() and not page.evaluate("window.unsafeMap")
    context.get_by_text("send.order").click()
    assert "test_ui.py#test_send" in context.inner_text()
    assert "on or manual" in context.inner_text() and "Keep queued items" in context.inner_text()


def _check_stage_challenges(exe, work, page):
    project = work / "stages"
    project.mkdir()
    baseline = b"def records(xs): yield from xs\ndef read(xs): return list(records(xs))\n"
    (project / "source.py").write_bytes(baseline)
    proposal = baseline.replace(b"list(records(xs))", b"records(xs)")
    report = work / "consumption.html"
    report.write_bytes(command(exe, project, "what-if", "--scan", "--stateless",
                               "--anchor", "source.py#read", "--replace", "source.py",
                               "--html", stdin=proposal))
    page.goto(report.as_uri(), wait_until="load")
    page.get_by_role("tab", name="Proposed replacement").click()
    challenge = page.get_by_role("region", name="Challenge the proposal").inner_text()
    for expected in ("Original wrapper", "Proposed producer", "source.py:2", "snapshot"):
        assert expected in challenge, challenge
    assert (project / "source.py").read_bytes() == baseline
    assert not (project / ".weave").exists()


def _check_runtime_surface(exe, work, page):
    project = work / "recipients"
    project.mkdir()
    (project / "src").mkdir()
    (project / "src" / "a.ts").write_text(
        "export function last(series: number[]){ return series.at(-1); }\n",
        encoding="utf8",
    )
    config = b'{"compilerOptions":{"lib":["ES2019"]},"include":["src"]}\n'
    (project / "tsconfig.json").write_bytes(config)
    report = work / "declarations.html"
    report.write_bytes(command(
        exe, project, "what-if", "--scan", "--stateless",
        "--anchor", "src/a.ts:1", "--replace", "tsconfig.json", "--html",
        stdin=config.replace(b"ES2019", b"ES2022"),
    ))
    page.goto(report.as_uri(), wait_until="load")
    assert "ES2022.Array" in page.locator("body").inner_text()
    page.get_by_role("tab", name="Proposed replacement").click()
    challenge = page.get_by_role("region", name="Challenge the proposal").inner_text()
    assert "API call is unchanged" in challenge, challenge
    assert (project / "tsconfig.json").read_bytes() == config
    assert not (project / ".weave").exists()


def _check_result_branches(exe, sample, work, page):
    project = work / "batch comparison"
    project.mkdir()
    source = (sample / "batches.py").read_bytes()
    (project / "batches.py").write_bytes(source)
    proposal = source.replace(b"if indexed:", b"if not indexed:")
    report = work / "batches.html"
    report.write_bytes(command(exe, project, "what-if", "--scan", "--stateless",
                               "--anchor", "batches.py#manifest", "--replace", "batches.py",
                               "--html", stdin=proposal))
    for width in (1440, 390, 320):
        page.set_viewport_size({"width": width, "height": 920})
        page.goto(report.as_uri())
        diagram = page.locator(".diagram")
        assert diagram.locator(".node").count() == 7
        assert diagram.locator(".edge").count() == 6
        assert diagram.locator(".node").filter(has_text="Unpack and test").count() == 2
        assert diagram.locator(".node").filter(has_text="Other path").count() == 2
        for action in ("Return directly", "from_ends", "print_to_ends", "print_counts"):
            assert action in diagram.inner_text(), (action, diagram.inner_text())
        assert "output 3" in page.locator("#finding-detail").inner_text()
        diagram.locator("[data-key=dg-ev-4]").click()
        line = source[:source.index(b"    stops, marks", source.index(b"def labels"))].count(b"\n") + 1
        assert f"batches.py:{line}" in page.locator(".origin").inner_text()
        page.get_by_role("tab", name="Proposed replacement").click()
        challenge = page.get_by_role("region", name="Challenge the proposal").inner_text()
        assert "Replay both outcomes" in challenge and "output 3" in challenge, challenge
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth + 1")
    assert (project / "batches.py").read_bytes() == source
    assert not (project / ".weave").exists()


def _check_system_graph(exe, work, page):
    """Navigate real imports, including a same-name decoy and a changed binding."""
    root = work / "system map"
    for folder in ("entry", "billing", "store", "other"):
        (root / folder).mkdir(parents=True)
    (root / "entry/web.py").write_text(
        "from billing.cart import total\ndef charge(x): return total(x)\n", encoding="utf-8")
    (root / "store/items.py").write_text("def price(x): return x+1\n", encoding="utf-8")
    (root / "other/items.py").write_text("def price(x): return x+2\n", encoding="utf-8")
    cart = root / "billing/cart.py"
    cart.write_text("from store.items import price\ndef total(x): return price(x)\n", encoding="utf-8")
    page.set_viewport_size({"width": 1460, "height": 940})

    def button(label):
        return page.get_by_role("button", name=label, exact=True)

    def settled():
        page.wait_for_selector('.map-canvas .diagram[aria-busy="false"] .map-node')
        assert "worker unavailable" not in page.locator(".map-caption").inner_text()

    for mode, target, result in [("fresh", "store", "8"), ("prepared", "store", "8"), ("edited", "other", "9")]:
        if mode == "prepared":
            command(exe, root, "setup")
            saved = (root / ".weave/graph.v1").read_bytes()
        if mode == "edited":
            cart.write_text(cart.read_text().replace("store.", "other."), encoding="utf-8")
        # Independent check of the disposable example only. The product
        # receives no expected outcome or trace and executes no project code.
        assert subprocess.check_output(
            [sys.executable, "-I", "-B", "-c",
             "import sys;sys.path.insert(0,'.');from entry.web import charge;print(charge(7))"],
            cwd=root, text=True).strip() == result
        file = work / f"{mode}-map.html"
        file.write_bytes(command(exe, root, "map", "--html", *(["--stateless"] if mode == "fresh" else [])))
        page.goto(file.as_uri())
        settled()
        assert page.locator(".map-node").count() == 4
        if mode == "fresh":
            # A layer only changes the visible edges. A user looking at
            # one endpoint must not lose their bearings or zoom level.
            explorer = page.get_by_role("separator", name="Resize explorer")
            nav = page.get_by_role("navigation", name="Project areas")
            width = nav.bounding_box()["width"]
            explorer.press("ArrowRight")
            assert nav.bounding_box()["width"] == width + 16
            explorer.press("Enter")
            assert nav.bounding_box()["width"] == width
            button("Zoom in").click()
            page.locator(".map-plane").evaluate("p => Promise.allSettled(p.getAnimations().map(a=>a.finished))")
            location = button("Path billing/").bounding_box()
            button("Calls").click()
            assert page.locator(".connection").count() == 0
            assert button("Path billing/").bounding_box() == location
            button("Calls").click()
            assert page.locator(".connection").count() == 2
            assert button("Path billing/").bounding_box() == location
            button("Fit").click()
        button("Path billing/").click()
        button("Explore area").click()
        settled()
        assert button("Dependency " + target + "/").count() == 1
        button("Call graph").click()
        settled()
        assert "billing/cart.py#total" in page.locator(".source-switch").inner_text()
        assert button("Callee price").count() == 1
        button("Callee price").click()
        settled()
        assert target + "/items.py#price" in page.locator(".source-switch").inner_text()
        assert button("Caller total").count() == 1
        page.go_back()
        page.locator(".source-switch").filter(has_text="billing/cart.py#total").wait_for()
        if mode == "fresh":
            assert not (root / ".weave").exists()
        else:
            assert saved == (root / ".weave/graph.v1").read_bytes()

    # A chosen callee can be outside the first page of neighbors. Trace
    # should lead directly to that pair, with the whole context one step away.
    (root / "entry/batch.py").write_text(
        "".join(f"def helper_{n}(): return {n}\n" for n in range(14)) +
        "def batch():\n" + "".join(f"    helper_{n}()\n" for n in range(14)), encoding="utf-8")
    file = work / "neighbors.html"
    file.write_bytes(command(exe, root, "map", "--stateless", "--html"))
    page.goto(file.as_uri())
    button("Open entry/").click()
    button("Paths").click()
    row = page.locator(".pm-record").filter(has_text="batch → helper_13")
    row.locator("summary").click()
    row.get_by_role("button", name="Trace this path").click()
    settled()
    assert button("Callee helper_13").count() == 1
    assert page.locator(".map-node").count() == 2
    page.reload()
    settled()
    assert button("Callee helper_13").count() == 1
    button("All neighbors").click()
    settled()
    assert button("Next neighbors").is_enabled()
    button("Next neighbors").click()
    settled()
    assert button("Callee helper_13").count() == 1


def _check_large_graph(exe, engine):
    """Opt-in real cache and Workbench test. Use an optimized executable."""
    with tempfile.TemporaryDirectory(prefix="weave-scale-") as tmp:
        root = Path(tmp) / "app"
        # The index exceeds 128 MiB even though this source is much smaller.
        for i in range(1800):
            source = root / f"service{i//10:03}/source{i}.py"
            source.parent.mkdir(parents=True, exist_ok=True)
            source.write_text("".join(
                f"def cost_{i}_{k}(row):\n    value = read_{i}_{k}(row)\n"
                f"    return value if value else 1\n\ndef read_{i}_{k}(row):\n    return row.value\n"
                for k in range(125)), encoding="utf-8")
        folder = root / "docs"
        folder.mkdir()
        for n in range(12001):
            (folder / f"entry-{n:05}.md").write_bytes(b"Entry\n")

        def report(*args):
            return subprocess.check_output([exe, *args, "--root", root], timeout=180)

        first = json.loads(report("setup", "--json"))
        graph = root / ".weave/graph.v1"
        size = graph.stat().st_size
        assert 128 << 20 < size <= 512 << 20, size
        warm = json.loads(report("status", "--json"))
        assert warm["index_current"] and warm["snapshot"] == first["snapshot"]
        assert warm["reused"] == 13801 and warm["calls"] == 225000
        target = Path(tmp) / "large.html"
        target.write_bytes(report("map", "--html"))
        with sync_playwright() as playwright:
            browser = getattr(playwright, engine).launch(headless=True)
            page = browser.new_page(viewport={"width": 1500, "height": 960})
            errors = []
            page.on("pageerror", lambda e: errors.append(str(e)))

            def jump(value):
                page.keyboard.press("Control+k")
                search = page.get_by_role("searchbox", name="Search areas or files")
                search.fill(value)
                search.press("Enter")

            try:
                page.goto(target.as_uri())
                page.wait_for_selector('.diagram[aria-busy="false"] .map-node')
                assert "225,000 paths" in page.locator(".pm-foot").inner_text()
                assert page.locator(".map-node").count() < 181
                jump("docs/entry-12000.md")
                assert "docs/entry-12000.md" in page.locator(".records").inner_text()
                jump("service179/")
                page.get_by_role("button", name="Paths", exact=True).click()
                page.get_by_role("searchbox", name="Filter Paths").fill("cost_1799_99")
                page.locator(".pm-record summary").click()
                page.get_by_role("button", name="Trace this path").click()
                page.get_by_role("button", name="Callee read_1799_99").click()
                assert "service179/source1799.py#read_1799_99" in page.locator(".source-switch").inner_text()
                assert not errors, errors
                print(engine, size, "bytes, full reuse, file 12,001 and call 225,000 reached.")
            finally:
                browser.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--sample", type=Path, default=Path(__file__).resolve().parents[1] / "examples/parcels")
    parser.add_argument("--screenshot", type=Path)
    parser.add_argument("--large-graph", action="store_true",
                        help="Run the 225,000-call scale test alone (use a release CLI and allow several GiB).")
    parser.add_argument("--engine", choices=("chromium", "firefox", "webkit"), default="chromium")
    args = parser.parse_args()
    exe = args.binary.resolve(strict=True)
    if args.large_graph:
        return _check_large_graph(exe, args.engine)
    build = subprocess.check_output(
        ["cargo", "test", "--offline", "--locked", "--test", "notebook_fixture",
         "--no-run", "--message-format=json"], cwd=Path(__file__).resolve().parents[1])
    owner_fixture = Path(next(item["executable"] for item in map(json.loads, build.splitlines())
                              if item.get("target", {}).get("name") == "notebook_fixture" and item.get("executable")))
    print("Notebook scenarios use the simulated owner in", owner_fixture)
    with sync_playwright() as playwright, tempfile.TemporaryDirectory() as tmp:
        browser = getattr(playwright, args.engine).launch(headless=True)
        page = browser.new_page(viewport={"width": 1440, "height": 1050})
        page.set_default_timeout(5000)
        problems, requests, workers = [], [], set()
        page.on("pageerror", lambda e: problems.append(str(e)))
        page.on("request", lambda r: requests.append(r.url))
        page.on("worker", lambda w: workers.add(w.url))
        try:
            demo(exe, args.sample.resolve(), Path(tmp), page, args.screenshot, owner_fixture)
            check_retained_navigation(owner_fixture, Path(tmp), page)
            _check_workbench(exe, args.sample.resolve(), Path(tmp), page)
            _check_links(owner_fixture, Path(tmp), page)
            _check_independent_inputs(owner_fixture, args.sample.resolve(), Path(tmp), page)
            _check_discovery(exe, Path(tmp), page)
            _check_remaining_time(exe, Path(tmp), page)
            _check_growth(exe, Path(tmp), page)
            _check_scan(exe, Path(tmp), page)
            _check_experiment(exe, Path(tmp), page)
            _check_connections(owner_fixture, Path(tmp), page)
            _check_opportunities(owner_fixture, Path(tmp), page)
            _check_initial_fit(exe, Path(tmp), page)
            _check_project_map(owner_fixture, Path(tmp), page)
            _check_stage_challenges(exe, Path(tmp), page)
            _check_runtime_surface(exe, Path(tmp), page)
            _check_result_branches(exe, args.sample.resolve(), Path(tmp), page)
            _check_system_graph(exe, Path(tmp), page)
            # Chromium reports the local layout worker as a request. Only
            # discount an actual worker created by an offline map.
            assert workers and all(url.startswith("blob:null/") for url in workers), workers
            network = [url for url in requests if not url.startswith("file:") and url not in workers]
            assert len(network) == 1 and network[0].startswith("http://127.0.0.1:"), network
            assert not problems, problems
            print(browser.browser_type.name, browser.version, "passed loopback, offline, responsive, source navigation,",
                  "linked premises, proposed state, unsafe text, quiet and partial cases,",
                  "history, project map, stable graph, keyboard search, phone selection and independent checks.")
        finally:
            browser.close()


if __name__ == "__main__":
    main()

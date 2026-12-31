"""Build the real apps and exercise them in headless Chromium on loopback."""

import argparse
import contextlib
import functools
import http.server
import json
import os
import re
from pathlib import Path
import subprocess
import tempfile
import threading
from urllib.parse import urljoin, urlsplit

from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""


def cargo(*args):
    return subprocess.check_output(["cargo", *args], cwd=ROOT, encoding="utf-8")


def target(manifest):
    metadata = cargo("metadata", "--format-version=1", "--no-deps", "--manifest-path", manifest)
    return Path(json.loads(metadata)["target_directory"])


def cli(binary, *args, cwd=ROOT, success=True):
    env = os.environ.copy()
    env.pop("LUMIVY_PATH", None)
    if cwd != ROOT:
        env["CARGO_TARGET_DIR"] = str(cwd.parent / "starter-target")
    result = subprocess.run([binary, *args, "--json"], cwd=cwd, env=env, stdout=subprocess.PIPE,
                            encoding="utf-8", check=False)
    report = json.loads(result.stdout)
    assert report["schema"] == 1 and report["ok"] is success, report
    assert (result.returncode == 0) is success, report
    return report


@contextlib.contextmanager
def serve(directory):
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=directory)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


@contextlib.contextmanager
def fullstack(dist):
    manifest = "examples/fullstack-app/Cargo.toml"
    cargo("build", "--locked", "--manifest-path", manifest, "--bin", "lumivy-fullstack-app")
    exe = target(manifest) / "debug" / ("lumivy-fullstack-app" + EXE)
    with subprocess.Popen([exe, "--dist", dist, "--port", "0"], cwd=ROOT,
                          stdout=subprocess.PIPE, encoding="utf-8") as server:
        try:
            url = server.stdout.readline().strip().split()[-1]
            assert url.startswith("http://127.0.0.1:"), url
            yield url
        finally:
            server.terminate()


def starter(page, binary, root):
    app = root / "Büro Apps" / "new-app"
    cli(binary, "new", app, "--lumivy-path", "crates/lumivy")
    assert (app / "AGENTS.md").is_file()
    # Check that a bad edit yields usable diagnostics and can be repaired.
    source = app / "src/lib.rs"
    original = source.read_text(encoding="utf-8")
    source.write_text(original.replace("on:click", "on:clik"), encoding="utf-8")
    bad = cli(binary, "check", cwd=app, success=False)
    error = bad["checks"][0]["diagnostics"][0]
    assert error["file"].endswith("lib.rs") and error["line"] > 0, error
    assert "unknown event" in error["message"] and "on:click" in error["message"], error
    source.write_text(original.replace("*n += 1", "*n += 2"), encoding="utf-8")
    broken = cli(binary, "check", cwd=app, success=False)
    failure = broken["checks"][0]["diagnostics"][0]
    assert failure["test"] == "increments_the_counter" and failure["file"].endswith("app.rs"), failure
    assert broken["tests"]["failed"] == 1
    source.write_text(original, encoding="utf-8")
    cargo("fmt", "--manifest-path", app / "Cargo.toml", "--check")
    cli(binary, "check", "--wasm", cwd=app)
    (app / "style.css").write_text("body { color: black }", encoding="utf-8")
    bundle = cli(binary, "build", "--release", "--no-opt", cwd=app)
    assert (Path(bundle["out_dir"]) / "style.css").is_file()
    for asset in ("wasm", "js"):
        assert Path(bundle[asset]).stat().st_size == bundle[asset + "_bytes"] > 0
    for path in [".", "public/dist"]:
        result = cli(binary, "build", "--out-dir", path, cwd=app, success=False)
        assert "--out-dir" in result["error"], result
    with serve(bundle["out_dir"]) as url:
        page.goto(url)
        expect(page.locator("main p")).to_have_text("Count: 0")
        button = page.get_by_role("button", name="Increment")
        button.click()
        button.click()
        expect(page.locator("main p")).to_have_text("Count: 2")
    # Share compiled dependencies while testing each generated standalone workspace.
    recipes = cli(binary, "templates")["templates"]
    assert recipes == ["counter", "form", "store", "theme-toggle", "todo"]
    for recipe in recipes[1:]:
        project = app.parent / recipe
        cli(binary, "new", project, "--template", recipe)
        cargo("fmt", "--manifest-path", project / "Cargo.toml", "--check")
        cli(binary, "check", "--wasm", cwd=project)
        bundle = cli(binary, "build", cwd=project)
        with serve(bundle["out_dir"]) as url:
            page.goto(url)
            if recipe == "form":
                page.get_by_role("button", name="Save").click()
                expect(page.get_by_role("alert")).to_have_count(2)
                expect(page.get_by_label("Name")).to_have_attribute("aria-invalid", "true")
                page.get_by_label("Name").fill("Ada")
                expect(page.get_by_label("Name")).to_have_attribute("aria-invalid", "false")
                expect(page.get_by_label("Email")).to_have_attribute("aria-invalid", "true")
                page.get_by_label("Email").fill("ada@example.org")
                page.get_by_role("button", name="Save").click()
                expect(page.get_by_role("status")).to_have_text("Saved Ada <ada@example.org>")
                expect(page.get_by_role("alert")).to_have_count(0)
                expect(page.get_by_label("Email")).to_have_value("")
            elif recipe == "store":
                page.get_by_role("button", name="Increment").click()
                page.get_by_role("button", name="Toggle theme").click()
                expect(page.locator("main p")).to_have_text("Clicks: 1 (dark mode)")
                page.get_by_role("button", name="Reset").click()
                expect(page.locator("main p")).to_have_text("Clicks: 0 (dark mode)")
            elif recipe == "theme-toggle":
                toggle = page.get_by_role("button", name="Dark mode")
                toggle.click()
                expect(toggle).to_have_attribute("aria-pressed", "true")
                expect(page.locator("main")).to_have_class("dark")
                expect(page.locator("main")).to_have_css("background-color", "rgb(23, 23, 23)")
                toggle.click()
                expect(toggle).to_have_attribute("aria-pressed", "false")
                expect(page.locator("main.dark")).to_have_count(0)
            elif recipe == "todo":
                draft = page.get_by_label("New task")
                for task in ["Read", "Write & publish"]:
                    draft.fill(task)
                    draft.press("Enter")
                    expect(draft).to_have_value("")
                page.get_by_role("button", name="Remove Read").click()
                expect(page.get_by_role("listitem")).to_have_count(1)
                page.get_by_role("button", name="Remove Write & publish").click()
                expect(page.get_by_text("No tasks yet.")).to_be_visible()
    # A generated directory inside the app must not cause a rebuild loop.
    log_path = app.parent / "dev.log"
    with open(log_path, "w", encoding="utf-8") as log, \
            subprocess.Popen([binary, "dev", "--port", "0", "--out-dir", "dev-bundle"],
                             env={**os.environ, "CARGO_TARGET_DIR": str(app.parent / "starter-target")},
                             cwd=app, stdout=subprocess.PIPE, stderr=log, encoding="utf-8") as dev:
        try:
            url = dev.stdout.readline().strip().split()[-1]
            assert url.startswith("http://127.0.0.1:") and not url.endswith(":0")
            page.goto(url)
            expect(page.locator("main p")).to_have_text("Count: 0")
            # Markup only: template hot reload, no cargo build.
            builds = log_path.read_text(encoding="utf-8").count("built in")
            markup = original.replace("Hello Lumivy", "Updated").replace(
                '<h1>"Updated"</h1>', '<h1 class="hot">"Updated"</h1>\n            <hr/>')
            source.write_text(markup, encoding="utf-8")
            expect(page.locator("main h1.hot")).to_have_text("Updated", timeout=30000)
            expect(page.locator("main hr")).to_have_count(1)
            page.get_by_role("button", name="Increment").click()
            expect(page.locator("main p")).to_have_text("Count: 1")
            text = log_path.read_text(encoding="utf-8")
            assert "templates updated" in text and text.count("built in") == builds, text
            # Code: a real build.
            source.write_text(markup.replace("*n += 1", "*n += 5"), encoding="utf-8")
            page.wait_for_function("document.querySelector('main p')?.textContent === 'Count: 0'"
                                   " && !window.$lumivyTpl", timeout=60000)
            page.get_by_role("button", name="Increment").click()
            expect(page.locator("main p")).to_have_text("Count: 5")
            expect(page.locator("main h1.hot")).to_have_text("Updated")
            page.goto("about:blank")
        finally:
            dev.terminate()
            source.write_text(original, encoding="utf-8")
    print("ok: all five starters, diagnostics, recovery, WASM, interactions, live and template reload")


def islands(page, dist):
    page_errors = []
    page.on("pageerror", lambda error: page_errors.append(str(error)))
    with fullstack(dist) as url:
        probe_page = page.context.browser.new_page()
        probe_page.set_default_timeout(10000)
        probe_errors = []
        probe_page.on("pageerror", lambda error: probe_errors.append(str(error)))
        try:
            probe_page.goto(url + "/islands?__resource_probe=1")
            probe = probe_page.evaluate(
                "async () => { const m = await import('./lumivy_fullstack_app.js');"
                " await m.default(); return m.__lumivy_resource_probe(); }"
            )
            assert probe == 102, probe
            assert not probe_errors, probe_errors
        finally:
            probe_page.close()
        page.goto(url + "/islands")
        first = page.locator('lumivy-island[data-island="counter"]').first
        echo = page.locator('lumivy-island[data-island="echo"]')
        later = page.locator('lumivy-island[data-island="counter"]').last
        expect(first).to_have_attribute("data-state", '["5"]')
        expect(first).to_have_attribute("data-hydrated", "")
        # Other strategies wait for their trigger.
        assert echo.get_attribute("data-hydrated") is None
        assert later.get_attribute("data-hydrated") is None
        started = page.evaluate("performance.now()")
        first.get_by_role("button").click()
        expect(first.get_by_role("button")).to_have_text("Zähler: 6")
        interaction_ms = page.evaluate("performance.now()") - started
        assert interaction_ms < 1500, interaction_ms
        # The focus that hydrates the island lets the typed text through.
        echo.get_by_role("textbox").fill("Hallo")
        expect(echo).to_have_attribute("data-hydrated", "")
        expect(echo.locator("output")).to_have_text("Hallo")
        # Moving a hydrated island within the document keeps its mount alive.
        page.evaluate(
            "(() => { const el = document.querySelector('lumivy-island[data-island=\"echo\"]');"
            " el.parentElement.appendChild(el); })()"
        )
        page.wait_for_timeout(0)
        echo.get_by_role("textbox").fill("Welt")
        expect(echo.locator("output")).to_have_text("Welt")
        chunks = []
        page.on(
            "request",
            lambda request: chunks.append(request.url)
            if "/chunks/" in request.url and request.url.endswith(".wasm")
            else None,
        )
        # Experimental handler-level resumability loads its view from a chunk.
        greet = page.locator('lumivy-handler[data-lumivy-handler="greet"]')
        greet.locator("button.handler-button").click()
        expect(greet.locator(".handler-result")).to_have_text("Hallo Welt!")
        assert any(url.endswith("/chunks/greet_handler.wasm") for url in chunks), chunks
        greet.evaluate("el => el.dispatchEvent(new MouseEvent('click', {bubbles: true}))")
        expect(greet.locator(".handler-result")).to_have_text("Hallo Welt!")
        chunks.clear()
        # A virtualized list updates its window and spacer styles on scroll.
        virtual = page.locator('lumivy-island[data-island="virtual-list"]')
        expect(virtual).to_have_attribute("data-hydrated", "")
        expect(virtual.locator(".virtual-row")).to_have_count(7)
        expect(virtual.locator(".virtual-row").first).to_have_text("Zeile 0")
        expect(virtual.locator('[data-lumivy-virtual-spacer="after"]')).to_have_attribute(
            "style", "height:3860px"
        )
        virtual.locator(".virtual-viewport").evaluate(
            "el => { el.scrollTop = 1000; el.dispatchEvent(new Event('scroll')); }"
        )
        expect(virtual.locator(".virtual-row")).to_have_count(8)
        expect(virtual.locator(".virtual-row").first).to_have_text("Zeile 49")
        expect(virtual.locator('[data-lumivy-virtual-spacer="before"]')).to_have_attribute(
            "style", "height:980px"
        )
        expect(virtual.locator('[data-lumivy-virtual-spacer="after"]')).to_have_attribute(
            "style", "height:2860px"
        )
        # A lazy form island holds typing, checkbox changes and submits while loading.
        form_held = []
        page.route("**/api/notes", lambda route: form_held.append(route))
        slow_form = page.locator('lumivy-island[data-island="slow-form"]')
        form_text = slow_form.locator("input.island-form-text")
        form_check = slow_form.locator("input[type=checkbox]")
        form_multi = slow_form.locator("select.island-form-multi")
        form_file = slow_form.locator("input.island-form-file")
        page.evaluate(
            "window.__formReplays = [];"
            "document.querySelector('lumivy-island[data-island=\"slow-form\"] input.island-form-text')"
            ".addEventListener('input', (e) => window.__formReplays.push(e.target.value));"
        )
        form_text.click()
        form_text.press_sequentially("Ada")
        # Clicking the label toggles natively during loading.
        slow_form.locator("label.island-form-check").click()
        form_multi.select_option(["a", "c"])
        with page.expect_file_chooser() as chooser:
            form_file.click()
            chooser.value.set_files({"name": "a.txt", "mimeType": "text/plain", "buffer": b"x"})
        form_text.press("Enter")
        page.wait_for_function("1", polling=100)
        assert len(form_held) == 1 and slow_form.get_attribute("data-hydrated") is None
        assert not chunks, chunks
        expect(form_check).to_be_checked()
        assert page.evaluate("window.__formReplays") == []
        expect(slow_form.locator("output.island-form-state")).to_have_text("|false|0")
        form_start = page.evaluate("performance.now()")
        form_held[0].continue_()
        expect(slow_form).to_have_attribute("data-hydrated", "")
        expect(form_text).to_have_value("Ada")
        expect(form_check).to_be_checked()
        assert page.evaluate("window.__formReplays") == ["A", "Ad", "Ada"]
        assert form_multi.evaluate(
            "el => Array.from(el.selectedOptions).map(o => o.value)"
        ) == ["a", "c"]
        assert form_file.evaluate("el => el.files.length") == 1
        expect(slow_form.locator("output.island-form-state")).to_have_text("Ada|true|1")
        assert any(url.endswith("/chunks/lazy_form.wasm") for url in chunks), chunks
        assert sum(1 for url in chunks if url.endswith("/chunks/lazy_form.wasm")) == 1, chunks
        assert page.evaluate("performance.now()") - form_start < 3000
        page.unroute("**/api/notes")
        # A lazy island holds clicks while its code loads and replays them.
        # Its component body comes from its own split chunk.
        chunks.clear()
        held = []
        page.route("**/api/notes", lambda route: held.append(route))
        slow = page.locator('lumivy-island[data-island="slow-counter"]')
        slow.get_by_role("button").click()
        slow.get_by_role("button").click()
        page.wait_for_function("1", polling=100)
        assert len(held) == 1 and slow.get_attribute("data-hydrated") is None
        expect(slow.get_by_role("button")).to_have_text("Zähler: 20")
        assert not chunks, chunks
        held[0].continue_()
        expect(slow).to_have_attribute("data-hydrated", "")
        expect(slow.get_by_role("button")).to_have_text("Zähler: 24")
        assert any(url.endswith("/chunks/lazy_counter.wasm") for url in chunks), chunks
        assert sum(1 for url in chunks if url.endswith("/chunks/lazy_counter.wasm")) == 1, chunks
        page.unroute("**/api/notes")
        # Removing an island drops its mount and disposes cleanups.
        page.route("**/api/cleaned", lambda route: route.fulfill(status=200, body="ok"))
        cleanup = page.locator(".cleanup lumivy-island")
        expect(cleanup).to_have_attribute("data-hydrated", "")
        with page.expect_request("**/api/cleaned"):
            page.evaluate("document.querySelector('.cleanup').remove()")
        page.unroute("**/api/cleaned")
        # Overflow keeps the newest 64 events and prints one warning.
        overflow = page.context.browser.new_page()
        overflow_errors = []
        overflow_warnings = []
        overflow_held = []
        overflow.on("pageerror", lambda error: overflow_errors.append(str(error)))
        overflow.on(
            "console",
            lambda message: overflow_warnings.append(message.text)
            if "more than 64 events" in message.text
            else None,
        )
        overflow.route("**/api/notes", lambda route: overflow_held.append(route))
        try:
            overflow.goto(url + "/islands")
            expect(
                overflow.locator('lumivy-island[data-island="counter"]').first
            ).to_have_attribute("data-hydrated", "")
            overflow.wait_for_function(
                "(() => { const input = document.querySelector("
                "'lumivy-island[data-island=\"slow-form\"] input.island-form-text');"
                " if (!input) return false;"
                " window.__overflowValues = [];"
                " input.addEventListener('input', (e) => window.__overflowValues.push(e.target.value));"
                " input.focus();"
                " for (let i = 0; i < 70; i++) {"
                "   input.value = 'v' + i;"
                "   input.dispatchEvent(new Event('input', {bubbles: true}));"
                " }"
                " return true; })()"
            )
            for _ in range(100):
                if overflow_held:
                    break
                overflow.wait_for_timeout(50)
            assert len(overflow_held) == 1
            assert len(overflow_warnings) == 1, overflow_warnings
            assert overflow.evaluate("window.__overflowValues") == []
            overflow_held[0].continue_()
            expect(overflow.locator('lumivy-island[data-island="slow-form"]')).to_have_attribute(
                "data-hydrated", ""
            )
            values = overflow.evaluate("window.__overflowValues")
            assert values == [f"v{i}" for i in range(6, 70)], values[:3] + values[-2:]
            expect(
                overflow.locator('lumivy-island[data-island="slow-form"] output.island-form-state')
            ).to_have_text("v69|false|0")
            assert not overflow_errors, overflow_errors
        finally:
            overflow.close()
        # Removing pending islands cleans observers and cancels pending loads.
        pending = page.context.browser.new_page()
        pending_errors = []
        pending_held = []
        pending_failed = []
        pending_chunks = []
        pending.add_init_script(
            "(() => {"
            " const Orig = window.IntersectionObserver;"
            " if (!Orig) return;"
            " window.__ioDisconnected = 0;"
            " window.IntersectionObserver = class extends Orig {"
            "   disconnect() { window.__ioDisconnected++; return super.disconnect(); }"
            " };"
            "})();"
        )
        pending.on("pageerror", lambda error: pending_errors.append(str(error)))
        pending.on(
            "requestfailed",
            lambda request: pending_failed.append(request.url)
            if request.url.endswith("/api/notes")
            else None,
        )
        pending.on(
            "request",
            lambda request: pending_chunks.append(request.url)
            if "/chunks/" in request.url and request.url.endswith(".wasm")
            else None,
        )
        pending.route("**/api/notes", lambda route: pending_held.append(route))
        try:
            pending.goto(url + "/islands")
            expect(
                pending.locator('lumivy-island[data-island="counter"]').first
            ).to_have_attribute("data-hydrated", "")
            pending.evaluate(
                "document.querySelectorAll('lumivy-island[data-island=\"counter\"]')[1].remove()"
            )
            pending.wait_for_function("window.__ioDisconnected >= 1")
            pending_held_before = len(pending_held)
            pending.locator('lumivy-island[data-island="slow-counter"]').get_by_role(
                "button"
            ).click()
            for _ in range(100):
                if len(pending_held) > pending_held_before:
                    break
                pending.wait_for_timeout(50)
            assert len(pending_held) == pending_held_before + 1
            pending.evaluate("document.querySelector('.slow').remove()")
            for _ in range(100):
                if pending_failed:
                    break
                pending.wait_for_timeout(50)
            assert any(url.endswith("/api/notes") for url in pending_failed), pending_failed
            assert not pending_chunks, pending_chunks
            pending.wait_for_timeout(100)
            assert pending.locator('lumivy-island[data-island="slow-counter"]').count() == 0
            assert not pending_errors, pending_errors
        finally:
            for route in pending_held:
                try:
                    route.abort()
                except Exception:
                    pass
            pending.close()
        # A failed lazy chunk must release held events and retry on next click.
        retry = page.context.browser.new_page()
        retry_errors = []
        attempts = []

        def fail_first(route):
            attempts.append(route.request.url)
            if len(attempts) == 1:
                route.abort()
            else:
                route.continue_()

        retry.on("pageerror", lambda error: retry_errors.append(str(error)))
        retry.route("**/chunks/lazy_counter.wasm", fail_first)
        try:
            retry.goto(url + "/islands")
            expect(
                retry.locator('lumivy-island[data-island="counter"]').first
            ).to_have_attribute("data-hydrated", "")
            retry_first = retry.locator('lumivy-island[data-island="slow-counter"]')
            retry_first.get_by_role("button").click()
            for _ in range(100):
                if retry_errors:
                    break
                retry.wait_for_timeout(50)
            assert any("chunk `lazy_counter`" in error for error in retry_errors), retry_errors
            assert retry_first.get_attribute("data-hydrated") is None
            retry_first.get_by_role("button").click()
            expect(retry_first).to_have_attribute("data-hydrated", "")
            expect(retry_first.get_by_role("button")).to_have_text("Zähler: 22")
            assert len(attempts) >= 2, attempts
            retry_errors.clear()
        finally:
            retry.close()
        # A failed handler chunk clears its loading flag and retries on click.
        handler_retry = page.context.browser.new_page()
        handler_errors = []
        handler_attempts = []

        def fail_first_handler(route):
            handler_attempts.append(route.request.url)
            if len(handler_attempts) == 1:
                route.abort()
            else:
                route.continue_()

        handler_retry.on("pageerror", lambda error: handler_errors.append(str(error)))
        handler_retry.route("**/chunks/greet_handler.wasm", fail_first_handler)
        try:
            handler_retry.goto(url + "/islands")
            expect(
                handler_retry.locator('lumivy-island[data-island="counter"]').first
            ).to_have_attribute("data-hydrated", "")
            retry_greet = handler_retry.locator('lumivy-handler[data-lumivy-handler="greet"]')
            retry_greet.locator("button.handler-button").click()
            for _ in range(100):
                if handler_errors:
                    break
                handler_retry.wait_for_timeout(50)
            assert any("greet_handler" in error for error in handler_errors), handler_errors
            assert retry_greet.get_attribute("data-lumivy-loading") is None
            handler_errors.clear()
            retry_greet.locator("button.handler-button").click()
            expect(retry_greet.locator(".handler-result")).to_have_text("Hallo Welt!")
            assert len(handler_attempts) >= 2, handler_attempts
            handler_retry.wait_for_timeout(100)
            assert not handler_errors, handler_errors
        finally:
            handler_retry.close()
        later.get_by_role("button").scroll_into_view_if_needed()
        expect(later).to_have_attribute("data-hydrated", "")
        later.get_by_role("button").click()
        expect(later.get_by_role("button")).to_have_text("Zähler: 101")
        expect(page.locator("p.static")).to_have_text("Dieser Text ist reines HTML ohne WASM-Code.")
        assert not page_errors, page_errors
    print("ok: islands hydrate on load, interaction and visibility; lazy islands restore state and replay events")


def todo(page, dist):
    with serve(dist) as url:
        page.goto(url)
        expect(page.locator(".todo-row")).to_have_count(2)
        for _ in range(2):
            page.get_by_role("button", name="Löschen").first.click()
        expect(page.locator(".empty")).to_be_visible()
        draft = page.get_by_role("textbox")
        draft.fill("Rust & <HTML>")
        draft.press("Enter")
        expect(draft).to_have_value("")
        expect(page.locator(".todo-row span")).to_have_text("Rust & <HTML>")
        expect(page.locator(".count")).to_have_text("Aufgaben: 1")
    print("ok: keyed list, conditional branch and bound form")


def lens_build(out):
    """The counter demo built with the `lens` feature, as wasm-bindgen output."""
    cargo("build", "--locked", "-p", "lumivy-demo", "--lib", "--target", "wasm32-unknown-unknown",
          "--features", "lumivy/lens")
    wasm = target("Cargo.toml") / "wasm32-unknown-unknown" / "debug" / "lumivy_demo.wasm"
    subprocess.check_call(["wasm-bindgen", "--target", "web", "--out-dir", str(out), str(wasm)])
    (out / "index.html").write_bytes((ROOT / "examples" / "demo" / "index.html").read_bytes())
    return out


def lens(page, dist):
    with serve(dist) as url:
        page.goto(url)
        panel = page.locator("[data-lumivy-lens-panel]")
        expect(panel).to_contain_text("0 DOM updates since the last input, 0 total")
        button = page.get_by_role("button").first
        button.click()
        expect(panel).to_contain_text("1 DOM update since the last input, 1 total")
        button.click()
        button.click()
        expect(panel).to_contain_text("1 DOM update since the last input, 3 total")
        expect(page.locator("[data-lumivy-lens-flash]")).not_to_have_count(0)
        page.keyboard.press("Alt+Shift+L")
        expect(page.locator("[data-lumivy-lens]")).to_be_hidden()
    print("ok: lens overlay counts and highlights updates")


DOCTOR_APP = """use lumivy::{for_each, signal, view, View};

pub fn app() -> View {
    let todos = signal(vec![(1u32, "open"), (2, "open")]);
    let first = signal(1);
    let last = signal(1);
    view! {
        <main>
            <button id="done" on:click={move || todos.update(|t| t[0].1 = "done")}>"done"</button>
            <button id="both" on:click={move || { first.set(2); last.set(2); }}>"both"</button>
            <p>{move || format!("{} {}", first.get(), last.get())}</p>
            <ul>{for_each(todos, |t| t.0, move |t| {
                let now = first.get();
                view! { <li>{t.1} {now}</li> }
            })}</ul>
        </main>
    }
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    lumivy::mount_app("app", app).unwrap().forget();
}
"""
DOCTOR_TEST = """#[test]
fn clicks() {
    let ui = lumivy::testing::mount(&%s::app());
    ui.click("done").unwrap();
    ui.click("both").unwrap();
}
"""


def doctor(page, binary, root):
    """Lens Doctor names the same mistakes in `check --doctor` and in the page of `dev --lens`."""
    app = root / "Büro Apps" / "doctor-app"
    cli(binary, "new", app, "--lumivy-path", "crates/lumivy")
    (app / "src/lib.rs").write_text(DOCTOR_APP, encoding="utf-8")
    (app / "tests/app.rs").write_text(DOCTOR_TEST % "doctor_app", encoding="utf-8")
    report = cli(binary, "check", "--doctor", cwd=app, success=False)
    native, found = report["checks"]
    assert native["ok"] and found["name"] == "doctor", report
    places = [(d["code"], d["line"]) for d in found["diagnostics"]]
    assert places == [("LUM003", 10), ("LUM004", 12), ("LUM007", 13)], found
    with open(app.parent / "doctor.log", "w", encoding="utf-8") as log, \
            subprocess.Popen([binary, "dev", "--lens", "--port", "0"],
                             env={**os.environ, "CARGO_TARGET_DIR": str(app.parent / "starter-target")},
                             cwd=app, stdout=subprocess.PIPE, stderr=log, encoding="utf-8") as dev:
        messages = []
        listen = lambda m: messages.append(m.text)
        page.on("console", listen)
        try:
            page.goto(dev.stdout.readline().strip().split()[-1])
            panel = page.locator("[data-lumivy-lens-doctor]")
            expect(panel).to_be_hidden()
            page.locator("#done").click()
            expect(panel).to_contain_text("LUM004 src/lib.rs:12:")
            page.locator("#both").click()
            expect(panel).to_contain_text("3 findings")
            expect(panel).to_contain_text("LUM003 src/lib.rs:10:")
            expect(panel).to_contain_text("LUM007 src/lib.rs:13:")
            text = next(m for m in messages if "LUM003" in m)
            assert "fix: put the writes into one `batch" in text, text
            # The template that holds the text that ran twice.
            assert "runs again: src/lib.rs:7:" in text, text
            page.goto("about:blank")
        finally:
            page.remove_listener("console", listen)
            dev.terminate()
    print("ok: lens doctor in check and in the page")


INTERVAL_APP = """use lumivy::{effect, set_interval, show, signal, view, View};

pub fn app() -> View {
    let open = signal(true);
    let ticks = signal(0);
    let closing = signal(false);
    let closed = signal(0);
    let ms = signal(100);
    let paced = signal(0);
    effect(move || set_interval(ms.get(), move || paced.update(|n| *n += 1)));
    view! {
        <main>
            <button id="toggle" on:click={move || open.update(|o| *o = !*o)}>"toggle"</button>
            <output id="ticks">{ticks}</output>
            {show(move || open.get(), move || {
                set_interval(100, move || ticks.update(|n| *n += 1));
                view! { <p id="panel">"open"</p> }
            })}
            <button id="close" on:click={move || closing.set(true)}>"close"</button>
            <output id="closed">{closed}</output>
            {show(move || closing.get(), move || {
                let own = signal(1);
                set_interval(100, move || {
                    closing.set(false);
                    closed.update(|n| *n += own.get());
                });
                view! { <p id="closing">"closing"</p> }
            })}
            <button id="slow" on:click={move || ms.set(500)}>"slow"</button>
            <button id="never" on:click={move || ms.set(u32::MAX)}>"never"</button>
            <output id="paced">{paced}</output>
            <button id="orphan" on:click={move || set_interval(100, move || ticks.set(-1))}>"orphan"</button>
        </main>
    }
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    lumivy::mount_app("app", app).unwrap().forget();
}
"""
INTERVAL_TEST = """#[test]
fn renders_without_a_timer() {
    let ui = lumivy::testing::mount(&%s::app());
    assert!(ui.html().contains("<p>open</p>"));
}
"""


def interval(browser, binary, root):
    """`set_interval` runs once per live scope and stops with it."""
    app = root / "Büro Apps" / "interval-app"
    cli(binary, "new", app, "--lumivy-path", "crates/lumivy")
    (app / "src/lib.rs").write_text(INTERVAL_APP, encoding="utf-8")
    (app / "tests/app.rs").write_text(INTERVAL_TEST % "interval_app", encoding="utf-8")
    cli(binary, "check", "--wasm", cwd=app)
    dist = cli(binary, "build", cwd=app)["out_dir"]
    # An own context, because the fake clock stays installed.
    context = browser.new_context()
    try:
        page = context.new_page()
        page.set_default_timeout(10000)
        errors, messages = [], []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.on("console", lambda m: messages.append(m.text))
        page.clock.install(time=0)
        with serve(dist) as url:
            page.goto(url)
            expect(page.locator("#panel")).to_be_visible()
            page.clock.pause_at(60_000)
            count = lambda name: int(page.locator(name).inner_text())

            def ticks(name, ms):
                before = count(name)
                page.clock.run_for(ms)
                return count(name) - before

            assert ticks("#ticks", 1000) == 10
            for _ in range(3):
                page.locator("#toggle").click()
                expect(page.locator("#panel")).to_have_count(0)
                assert ticks("#ticks", 1000) == 0, "timer outlived its view"
                page.locator("#toggle").click()
                expect(page.locator("#panel")).to_be_visible()
                assert ticks("#ticks", 1000) == 10, "not exactly one timer"
            # A tick that removes its own view finishes, then never runs again.
            page.locator("#close").click()
            expect(page.locator("#closing")).to_be_visible()
            assert ticks("#closed", 1000) == 1
            expect(page.locator("#closing")).to_have_count(0)
            # An effect replaces its timer when it runs again.
            assert ticks("#paced", 1000) == 10
            page.locator("#slow").click()
            assert ticks("#paced", 1000) == 2
            # Delays beyond the browser's 32-bit limit must not wrap to 0.
            page.locator("#never").click()
            assert ticks("#paced", 1000) == 0
            # No scope, no timer: it could never be stopped.
            assert not any("set_interval" in m for m in messages), messages
            page.locator("#orphan").click()
            assert ticks("#ticks", 1000) == 10
            assert any("set_interval" in m for m in messages), messages
            assert not errors, errors
    finally:
        context.close()
    print("ok: set_interval stops with its scope")


def lens_fullstack_build(out):
    """Fullstack islands built with the `lens` feature, as wasm-bindgen output."""
    manifest = "examples/fullstack-app/Cargo.toml"
    cargo("build", "--lib", "--manifest-path", manifest, "--target", "wasm32-unknown-unknown",
          "--features", "lumivy/lens")
    wasm = target(manifest) / "wasm32-unknown-unknown" / "debug" / "lumivy_fullstack_app.wasm"
    subprocess.check_call(["wasm-bindgen", "--target", "web", "--out-dir", str(out), str(wasm)])
    (out / "index.html").write_bytes((ROOT / "examples/fullstack-app/index.html").read_bytes())
    return out


def lens_islands(page, dist):
    """Lens keeps the first island's signal mismatch after later islands hydrate."""
    lens_page = page.context.browser.new_page()
    lens_page.set_default_timeout(10000)
    errors = []
    lens_page.on("pageerror", lambda error: errors.append(str(error)))
    held = []

    def delay_wasm(route):
        if not held:
            held.append(route)
        else:
            route.continue_()

    try:
        with fullstack(dist) as url:
            lens_page.route("**/*.wasm", delay_wasm)
            lens_page.goto(url + "/islands", wait_until="domcontentloaded")
            lens_page.wait_for_selector('lumivy-island[data-island="counter"]')
            lens_page.evaluate(
                "document.querySelector('lumivy-island[data-island=\"counter\"]')"
                ".removeAttribute('data-state')"
            )
            for _ in range(100):
                if held:
                    break
                lens_page.wait_for_timeout(50)
            assert held, "wasm request not held"
            held.pop().continue_()
            panel = lens_page.locator("[data-lumivy-lens-panel]")
            expect(panel).to_contain_text("Hydration:")
            for name in ("cleanup", "virtual-list"):
                expect(
                    lens_page.locator(f'lumivy-island[data-island="{name}"]')
                ).to_have_attribute("data-hydrated", "")
            expect(panel).to_contain_text("0 replaced")
            expect(panel).to_contain_text("0 unexpected")
            expect(panel).to_contain_text("1 signal mismatch")
            doctor_panel = lens_page.locator("[data-lumivy-lens-doctor]")
            expect(doctor_panel).to_contain_text("1 finding,")
            expect(doctor_panel).to_contain_text("LUM006")
            text = panel.text_content()
            match = re.search(r"(\d+) reused", text)
            assert match and int(match.group(1)) >= 3, text
        assert not errors, errors
    finally:
        lens_page.close()
    print("ok: lens hydration diagnostics accumulate across islands")


def lazy_fullstack(page, dist):
    """Split fullstack build: lazy report route preloads on visibility and hover."""
    dist = Path(dist)
    with fullstack(dist) as url:
        with page.expect_request(lambda r: r.url.endswith("/chunks/report.wasm")) as request:
            page.goto(url)
        assert request.value.url.endswith("/chunks/report.wasm")
        page.wait_for_function("document.body.innerText.includes('DOM gemounted')")
        page.locator('a[href="/report"]').click()
        expect(page.locator("#report-summary")).to_contain_text("Primzahlen bis 20000: 2262")

        # Direct load waits for the route chunk before hydrating and keeps SSR DOM.
        def record_report(name):
            def record(route):
                page.evaluate(f"window.{name} = document.querySelector('#report-summary')")
                route.continue_()
            return record

        def check_direct(path, name):
            page.route("**/*.wasm", record_report(name), times=1)
            page.goto(url + path, wait_until="networkidle")
            expect(page.locator("#report-summary")).to_contain_text("Letzte 19997")
            page.get_by_role("button", name="DE").click()
            expect(page.get_by_role("button", name="EN")).to_be_visible()
            assert page.evaluate(
                f"window.{name} && window.{name} === document.querySelector('#report-summary')"
            )

        check_direct("/report", "reportRoot")
        # Trailing slashes and percent-encoded segments match the same route.
        check_direct("/report///", "reportSlashRoot")
        check_direct("/%72eport", "reportEncodedRoot")

        # With no IntersectionObserver only hover preloads the chunk.
        hover = page.context.browser.new_page()
        hover_errors = []
        hover.on("pageerror", lambda error: hover_errors.append(str(error)))
        hover.add_init_script("Object.defineProperty(window, 'IntersectionObserver', {value: undefined});")
        try:
            hover.goto(url)
            hover.wait_for_function("document.body.innerText.includes('DOM gemounted')")
            with hover.expect_request(lambda r: r.url.endswith("/chunks/report.wasm"), timeout=5000):
                hover.evaluate("document.querySelector('a[href=\"/report\"]').dispatchEvent(new MouseEvent('mouseover', {bubbles: true}))")
            assert not hover_errors, hover_errors
        finally:
            hover.close()

        # A failed speculative preload must not poison later navigation.
        retry = page.context.browser.new_page()
        retry_errors = []
        attempts = []
        failures = []

        def fail_first(route):
            attempts.append(route.request.url)
            if len(attempts) == 1:
                route.abort()
            else:
                route.continue_()

        retry.on("pageerror", lambda error: retry_errors.append(str(error)))
        retry.on(
            "requestfailed",
            lambda request: failures.append(request.url)
            if request.url.endswith("/chunks/report.wasm")
            else None,
        )
        retry.route("**/chunks/report.wasm", fail_first)
        try:
            retry.goto(url)
            retry.wait_for_function("document.body.innerText.includes('DOM gemounted')")
            for _ in range(100):
                if failures:
                    break
                retry.wait_for_timeout(50)
            assert failures, "visible link should preload and fail once"
            retry.evaluate("new Promise((resolve) => setTimeout(resolve, 0))")
            retry.locator('a[href="/report"]').click()
            expect(retry.locator("#report-summary")).to_contain_text("Primzahlen bis 20000: 2262")
            assert len(attempts) >= 2, attempts
            assert not retry_errors, retry_errors
        finally:
            retry.close()

        # A failed load names its chunk asynchronously and leaves the app usable.
        broken = page.context.browser.new_page()
        broken_errors = []
        broken.on("pageerror", lambda error: broken_errors.append(str(error)))
        broken.route("**/chunks/report.wasm", lambda route: route.abort())
        try:
            broken.goto(url)
            broken.wait_for_function("document.body.innerText.includes('DOM gemounted')")
            broken.locator('a[href="/report"]').click()
            for _ in range(100):
                if broken_errors:
                    break
                broken.wait_for_timeout(50)
            assert any("chunk `report`" in error for error in broken_errors), broken_errors
            broken.locator('a[href="/"]').click()
            broken.get_by_role("button", name="+1", exact=True).click()
            expect(broken.get_by_text("Klicks: 1", exact=True)).to_be_visible()
        finally:
            broken.close()

        # A failed state slot stays reserved until its last waiter is dropped.
        loader = page.context.browser.new_page()
        try:
            snippet = next(
                path for path in (dist / "snippets").rglob("*.js")
                if "export function ls_load" in path.read_text(encoding="utf-8")
            )
            loader.goto(url + "/chunks.json")
            ids = loader.evaluate(
                """async (src) => {
                    const m = await import(src);
                    const ex = { __lumivy_chunk_ready() {} };
                    const table = { grow() { return 7; } };
                    const waitFailed = async (id) => {
                        for (let i = 0; i < 500; i++) {
                            if (m.ls_state(id) === -1) return;
                            await new Promise((resolve) => setTimeout(resolve, 10));
                        }
                        throw new Error("timeout waiting for chunk failure");
                    };
                    const originalFetch = window.fetch;
                    let rejectFetch;
                    window.fetch = () => new Promise((_, reject) => {
                        rejectFetch = () => reject(new Error("cancelled"));
                    });
                    const pending = m.ls_load("cancel", "z", ex, table);
                    m.ls_drop(pending);
                    rejectFetch();
                    await new Promise((resolve) => setTimeout(resolve, 0));
                    if (m.ls_state(pending) !== 0) {
                        throw new Error("cancelled failed slot was not reclaimed");
                    }
                    window.fetch = originalFetch;
                    const probe = m.ls_load("probe", "q", ex, table);
                    if (probe !== pending) throw new Error("reclaimed cancelled slot not reused");
                    await waitFailed(probe);
                    m.ls_drop(probe);
                    const first = m.ls_load("missing", "x", ex, table);
                    const second = m.ls_load("missing", "x", ex, table);
                    if (first !== second) throw new Error("same key should share state id");
                    await waitFailed(first);
                    m.ls_drop(first);
                    if (m.ls_state(first) !== -1) throw new Error("failed slot freed with waiter left");
                    const other = m.ls_load("other", "y", ex, table);
                    if (other === first) throw new Error("failed slot reused with waiter left");
                    m.ls_drop(second);
                    const again = m.ls_load("missing", "x", ex, table);
                    if (again !== first || m.ls_state(again) !== 0) {
                        throw new Error("expected released slot reuse");
                    }
                    await waitFailed(again);
                    m.ls_drop(again);
                    m.ls_drop(other);
                    return [first, other, again];
                }""",
                url + "/" + snippet.relative_to(dist).as_posix(),
            )
            assert ids[0] == ids[2] and ids[0] != ids[1], ids
        finally:
            loader.close()
    print("ok: lazy route chunk preloads on visibility and hover, retries, SSR hydrates after chunk load")


def hydrate(page, dist):
    with fullstack(dist) as url:
        # Hold the WASM request until the server-rendered node is recorded.
        def record_root(route):
            page.evaluate("window.ssrRoot = document.querySelector('#app > .shell')")
            route.continue_()

        page.route("**/*.wasm", record_root, times=1)
        page.goto(url)
        expect(page).to_have_title("Start | Lumivy Fullstack")
        page.evaluate("window.ssrTags = [...document.head.querySelectorAll('[data-lumivy-head]')]")
        assert page.evaluate("window.ssrTags.length") == 2
        page.wait_for_function("document.body.innerText.includes('DOM gemounted')")
        assert page.evaluate("window.ssrRoot && window.ssrRoot === document.querySelector('#app > .shell')")
        expect(page.get_by_text("Client-Fetches: 0", exact=True)).to_be_visible()

        # Hydration takes over the server's head tags, navigation changes them.
        def description():
            return page.eval_on_selector_all("meta[name=description]", "els => els.map(e => e.content)")

        default = "SSR, Streaming und Hydration mit Lumivy in einer App."
        assert page.evaluate("window.ssrTags.every(t => t.isConnected)")
        assert page.locator("head title").count() == 1
        assert description() == [default]
        page.get_by_role("button", name="DE", exact=True).click()
        expect(page).to_have_title("Home | Lumivy Fullstack")
        page.get_by_role("button", name="EN", exact=True).click()
        page.locator('a[href="/notes"]').click()
        expect(page).to_have_title("Notizen | Lumivy Fullstack")
        assert description() == ["Notizen anlegen und löschen, ohne Server."]
        page.go_back()
        expect(page).to_have_title("Start | Lumivy Fullstack")
        assert description() == [default]
        page.get_by_role("button", name="+1", exact=True).click()
        expect(page.get_by_text("Klicks: 1", exact=True)).to_be_visible()
        page.get_by_role("button", name="Info").click()
        expect(page.locator("#modal-root [role=dialog]")).to_be_visible()
        page.get_by_role("button", name="Schließen").click()
        expect(page.locator("#modal-root [role=dialog]")).to_have_count(0)
        page.locator('a[href="/notes"]').click()
        page.get_by_role("textbox").fill("Browser test")
        page.get_by_role("button", name="Speichern").click()
        expect(page.get_by_text("Browser test", exact=True)).to_be_visible()
        page.go_back()
        expect(page.get_by_text("Klicks: 1", exact=True)).to_be_visible()
        page.locator('a[href="/admin"]').click()
        expect(page).to_have_url(url + "/login")
        # A direct visit is guarded too, and a modified click opens a new tab.
        page.goto(url + "/missing")
        expect(page).to_have_title("404 | Lumivy Fullstack")
        expect(page.locator("meta[name=robots]")).to_have_attribute("content", "noindex")
        page.locator('#app a[href="/guestbook"]').click()
        expect(page).to_have_title("Gästebuch | Lumivy Fullstack")
        expect(page.locator("meta[name=robots]")).to_have_count(0)
        page.goto(url + "/admin?x=1")
        expect(page).to_have_url(url + "/login")
        with page.context.expect_page() as opened:
            page.locator('a[href="/notes"]').first.click(modifiers=["ControlOrMeta"])
        opened.value.close()
        expect(page).to_have_url(url + "/login")

        # Client navigation loads the list through a server function.
        calls = []
        page.on("request", lambda r: calls.append(r.url) if "/_lumivy/fn/" in r.url else None)
        page.locator('a[href="/guestbook"]').click()
        expect(page.get_by_text("Gestreamt und hydriert.")).to_be_visible()
        assert any(u.endswith("::list_entries") for u in calls), calls
        page.get_by_role("button", name="Eintragen").click()
        expect(page.get_by_text("Bitte einen Namen angeben.")).to_be_visible()
        page.locator("#gb-name").fill("Browser")
        page.locator("#gb-message").fill("spam")
        page.get_by_role("button", name="Eintragen").click()
        expect(page.get_by_text("Der Server lehnt diese Nachricht ab.")).to_be_visible()
        page.locator("#gb-message").fill("Hallo vom Test")
        page.get_by_role("button", name="Eintragen").click()
        expect(page.get_by_text("Hallo vom Test")).to_be_visible()
        # It shows before the server has it, and leaving now would lose it.
        expect(page.get_by_role("button", name="Eintragen")).to_be_enabled()

        # A direct load streams the list and hydrates it without another call.
        calls.clear()
        page.goto(url + "/guestbook")
        page.wait_for_selector("#guestbook-form.ready")
        expect(page.get_by_text("Hallo vom Test")).to_be_visible()
        assert not any(u.endswith("::list_entries") for u in calls), calls
        assert page.locator("template[data-lumivy-chunk]").count() == 0
        assert page.locator(".loading").count() == 0
        # The server function set a cookie, the next page render read it.
        cookie = next(c for c in page.context.cookies() if c["name"] == "name")
        assert cookie["httpOnly"] and cookie["value"] == "Browser", cookie
        expect(page.locator("#gb-name")).to_have_value("Browser")
        page.locator("#gb-name").fill("Zweiter")
        page.locator("#gb-message").fill("Nach der Hydration")
        page.get_by_role("button", name="Eintragen").click()
        expect(page.get_by_text("Nach der Hydration")).to_be_visible()
        expect(page.locator(".entries li")).to_have_count(3)

        expect(page.get_by_role("button", name="Eintragen")).to_be_enabled()

        # A slow save shows at once. A refused one disappears again.
        entry = page.locator(".entries li")
        slow = []
        page.route("**/_lumivy/fn/*sign_guestbook", lambda route: slow.append(route))
        page.locator("#gb-name").fill("Eilig")
        page.locator("#gb-message").fill("spam sofort")
        page.get_by_role("button", name="Eintragen").click()
        expect(entry).to_have_count(4)
        expect(entry.last).to_have_text("Eilig: spam sofort")
        expect(page.get_by_role("button", name="Eintragen")).to_be_disabled()
        expect(page.locator("#gb-message")).to_have_value("")
        slow.pop().continue_()
        expect(page.get_by_text("Der Server lehnt diese Nachricht ab.")).to_be_visible()
        expect(entry).to_have_count(3)
        expect(page.locator("#gb-message")).to_have_value("spam sofort")
        page.unroute("**/_lumivy/fn/*sign_guestbook")
        plain_form(page, url)
    print("ok: optimistic save, rollback and plain form without WASM")
    print("ok: SSR reuse, head tags, data transfer, portal, navigation, form and guard")
    print("ok: server functions, streamed hydration and form validation")


def plain_form(page, url):
    """The guestbook form without WASM, then hydration of a refused post."""
    context = page.context.browser.new_context()
    plain = context.new_page()
    plain.set_default_timeout(10000)
    block = "**/*_bg.wasm"
    context.route(block, lambda route: route.abort())
    plain.goto(url + "/guestbook")
    plain.locator("#gb-name").fill("Ohne")
    plain.locator("#gb-message").fill("Ganz ohne WASM & Co")
    with plain.expect_navigation():
        plain.get_by_role("button", name="Eintragen").click()
    assert plain.url == url + "/guestbook"
    expect(plain.get_by_text("Ganz ohne WASM & Co")).to_be_visible()
    expect(plain.locator("#gb-message")).to_have_value("")

    # The server renders the refused form again, and the browser takes it over.
    plain.locator("#gb-name").fill("Ohne")
    plain.locator("#gb-message").fill("spam <b>")
    context.unroute(block)
    held = []
    context.route(block, lambda route: held.append(route))
    with plain.expect_navigation() as refused:
        plain.get_by_role("button", name="Eintragen").click()
    assert refused.value.status == 422, refused.value.status
    expect(plain.get_by_text("Der Server lehnt diese Nachricht ab.")).to_be_visible()
    expect(plain.locator("#gb-message")).to_have_value("spam <b>")
    plain.evaluate("window.alertNode = document.querySelector('[role=alert]')")
    held.pop().continue_()
    plain.wait_for_selector("#guestbook-form.ready")
    assert plain.evaluate("window.alertNode === document.querySelector('[role=alert]')")
    expect(plain.locator("#gb-message")).to_have_value("spam <b>")
    plain.locator("#gb-message").fill("Jetzt gut")
    expect(plain.get_by_text("Der Server lehnt diese Nachricht ab.")).to_have_count(0)
    plain.get_by_role("button", name="Eintragen").click()
    expect(plain.get_by_text("Jetzt gut")).to_be_visible()
    context.close()


def website(page, root):
    # Use a non-root base to catch broken project-site links.
    base = "/test-site/"
    out = root / "test-site"
    cargo("run", "--locked", "--manifest-path", "website/Cargo.toml",
          "--", "build", "--base", base, "--out", out)
    index = (out / "llms.txt").read_text(encoding="utf-8")
    full = (out / "llms-full.txt").read_text(encoding="utf-8")
    links = re.findall(r"\]\(([^)]+)\)", index)
    assert base + "docs/agents.md" in links and base + "llms-full.txt" in links
    for link in links:
        assert link.startswith(base), link
        doc = (root / link.lstrip("/")).read_text(encoding="utf-8")
        assert doc.strip() in full, link
        for href in re.findall(r"\]\(([^)]+)\)", doc):
            dest = urlsplit(urljoin(link, href))
            if not dest.scheme and not dest.netloc and dest.path:
                assert dest.path.startswith(base) and (root / dest.path.lstrip("/")).is_file(), (link, href)
    with serve(root) as host:
        page.goto(host + base)
        page.wait_for_selector("html.hydrated")
        expect(page.locator("header .brand")).to_have_text("Lumivy")
        page.locator(".cart-actions button").last.click()
        expect(page.locator(".cart b").first).to_have_text("3")
        page.locator(".search-btn").click()
        page.locator("input").first.fill("Coding agents")
        page.keyboard.press("Enter")
        expect(page).to_have_url(host + base + "docs/agents/")
        expect(page.locator("main h1")).to_contain_text("coding agents")
        expect(page.locator("footer a", has_text="llms.txt")).to_have_attribute("href", base + "llms.txt")
    print("ok: site hydration, cart, search and Markdown exports")


def lazy_split(page, binary):
    """`lumivy build --split` moves the #[lazy] report into a chunk that loads on first use."""
    report = cli(binary, "build", "--example", "lazy-report", "--release", "--no-opt", "--split")
    dist = Path(report["out_dir"])
    manifest = json.loads((dist / "chunks.json").read_text(encoding="utf-8"))
    assert manifest["chunks"]["report"]["file"] == "chunks/report.wasm", manifest
    js_text = Path(report["js"]).read_text(encoding="utf-8")
    match = re.search(r'__lumivySetBuild\("([0-9a-f]+)"\)', js_text)
    assert match, "missing build id in main JS"
    build_id = match.group(1).encode()
    assert f"?lumivy-build={build_id.decode()}" in js_text
    chunk_path = Path(report["out_dir"]) / manifest["chunks"]["report"]["file"]
    chunk_bytes = chunk_path.read_bytes()
    assert b"lumivy-build" + build_id in chunk_bytes
    files = {f["file"]: f for f in report["sizes"]["files"]}
    assert files["chunks/report.wasm"]["initial"] is False, files
    chunk_requests = []

    def on_request(request):
        if request.url.endswith("/chunks/report.wasm"):
            chunk_requests.append(request.url)

    page.on("request", on_request)
    try:
        with serve(dist) as host:
            page.goto(host + "/index.html")
            expect(page.locator("#report")).to_have_text("noch nicht geladen")
            assert not chunk_requests, chunk_requests
            expected = "n=4 mean=4.438 median=3.500 sd=2.917 min=1.5 max=9.25"
            page.locator("#load").click()
            expect(page.locator("#report")).to_have_text(expected)
            page.locator("#load").click()
            expect(page.locator("#report")).to_have_text(expected)
            assert len(chunk_requests) == 1, chunk_requests
            bad = chunk_bytes.replace(
                b"lumivy-build" + build_id, b"lumivy-build" + b"0" * len(build_id), 1
            )
            assert bad != chunk_bytes
            chunk_path.write_bytes(bad)
            other = page.context.browser.new_context()
            try:
                bad_page = other.new_page()
                bad_page.set_default_timeout(10000)
                bad_page.goto(host + "/index.html")
                expect(bad_page.locator("#report")).to_have_text("noch nicht geladen")
                with bad_page.expect_event("pageerror") as failure:
                    bad_page.locator("#load").click()
                assert "different build" in str(failure.value), failure.value
                expect(bad_page.locator("#report")).to_have_text("noch nicht geladen")
            finally:
                other.close()
                chunk_path.write_bytes(chunk_bytes)
    finally:
        page.remove_listener("request", on_request)
    print("ok: split build loads the lazy chunk once and rejects stale builds")


def browser_regressions(browser, root):
    """Run each issue reproduction in a fresh JS realm."""
    for case in sorted((ROOT / "scripts/regressions").glob("*.py")):
        import runpy
        fixture = runpy.run_path(str(case))
        app = root / "regression"
        app.mkdir(exist_ok=True)
        manifest = app / "Cargo.toml"
        manifest.write_text(f"""
[workspace]
[package]
name = "regression"
version = "0.0.0"
edition = "2021"
[lib]
path = "case.rs"
crate-type = ["cdylib"]
[dependencies]
lumivy = {{ path = "{(ROOT / 'crates/lumivy').as_posix()}" }}
wasm-bindgen = "=0.2.130"
web-sys = {{ version = "0.3", features = ["Window", "Document", "HtmlElement"] }}
""", encoding="utf-8")
        (app / "case.rs").write_text(fixture["SOURCE"], encoding="utf-8")
        target_dir = root / "regression-target"
        profile = fixture.get("PROFILE", "dev")
        output = "debug" if profile == "dev" else profile
        cargo("build", "--profile", profile, "--manifest-path", manifest, "--target-dir", target_dir,
              "--target", "wasm32-unknown-unknown")
        dist = root / case.stem
        subprocess.run(["wasm-bindgen", "--target", "web", "--out-dir", dist,
                        target_dir / "wasm32-unknown-unknown" / output / "regression.wasm"], check=True)
        (dist / "index.html").write_text('<div id="app"></div>', encoding="utf-8")
        if "prepare" in fixture:
            fixture["prepare"](dist)
        page = browser.new_page()
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        try:
            with serve(dist) as url:
                page.goto(url)
                page.evaluate("""async () => {
                    window.api = await import('./regression.js');
                    await api.default();
                    api.start();
                }""")
                fixture["check"](page)
                assert not errors, errors
        finally:
            page.close()
        print("ok:", case.stem)



def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--channel", help="Use an installed browser, e.g. chrome or msedge")
    options = args.parse_args()
    cargo("build", "--locked", "-p", "lumivy-cli")
    output = target("Cargo.toml")
    binary = output / "debug" / ("lumivy" + EXE)
    cli(binary, "doctor", "--wasm")
    with sync_playwright() as pw, tempfile.TemporaryDirectory(dir=output) as tmp:
        browser = pw.chromium.launch(channel=options.channel)
        page = browser.new_page()
        page.set_default_timeout(10000)
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        try:
            browser_regressions(browser, Path(tmp))
            starter(page, binary, Path(tmp))
            doctor(page, binary, Path(tmp))
            interval(browser, binary, Path(tmp))
            todo(page, cli(binary, "build", "--example", "todo-app")["out_dir"])
            fullstack_dist = cli(binary, "build", "--example", "fullstack-app", "--split")["out_dir"]
            hydrate(page, fullstack_dist)
            islands(page, fullstack_dist)
            lazy_fullstack(page, fullstack_dist)
            lazy_split(page, binary)
            website(page, Path(tmp))
            lens_dir = Path(tmp) / "lens"
            lens_dir.mkdir()
            lens(page, lens_build(lens_dir))
            lens_islands_dir = Path(tmp) / "lens-islands"
            lens_islands_dir.mkdir()
            lens_islands(page, lens_fullstack_build(lens_islands_dir))
            assert not errors, errors
        finally:
            if errors:
                print("Browser errors:", errors)
            browser.close()


if __name__ == "__main__":
    main()

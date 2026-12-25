"""Manual agent: runs adtwrap in an isolated sandbox, screenshots its views and builds
English manuals from them: the tutorial and the reference.

    python tools/manual/manual_agent.py [--doc tutorial|reference|both] [--no-capture] [--keep-sandbox]

Needs Python 3.10+, the release builds (adtwrap-gui.exe, adtwrap.exe) and `pip install
reportlab websocket-client`. The run never touches the real settings: it uses a scratch
settings folder and a throwaway company root, and closes only the window it started.
"""

from __future__ import annotations

import argparse
import base64
import datetime
import json
import os
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

import websocket

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
GUI_EXE = REPO / "apps/adtwrap-gui/target/release/adtwrap-gui.exe"
CLI_EXE = REPO / "target/release/adtwrap.exe"
MSI = REPO / "testdata/7z2409-x64.msi"
# An offline Visual C++ runtime, the reference manual's example of a prerequisite.
VC_REDIST = REPO / "testdata/VC_redist/VC_redist.x64.exe"
# A run captures into "<name>.new" and replaces these only once it has finished.
SCREENS = HERE / "sandbox_screens"
PDF = HERE / "Application_Tutorial_Manual.pdf"
REPORT = "run_report.json"

COMPANY = "Contoso Ltd"
AUTHOR = "Maria Lindqvist"
# The scenario's packager and computer, in place of the real ones in generated files.
SCENARIO_ENV = {"USERNAME": "mlindqvist", "COMPUTERNAME": "CONTOSO-PKG01"}
WIDTH, HEIGHT = 1440, 900


# --- sandbox ----------------------------------------------------------------------------

def edit(text: str, old: str, new: str) -> str:
    """Replace the first `old`; a settings.toml that no longer has it must stop the run, or
    the window would fall back to the real cache and sandbox folders."""
    text = text.replace("\r\n", "\n")
    if old not in text:
        raise RuntimeError(f"settings.toml has no {old.strip()!r}; update manual_agent.py")
    return text.replace(old, new, 1)


def rmtree(path: Path, onerror) -> None:
    # `onerror` is deprecated from 3.12 on and `onexc` does not exist before it.
    if sys.version_info >= (3, 12):
        shutil.rmtree(path, onexc=onerror)
    else:
        shutil.rmtree(path, onerror=onerror)


class Sandbox:
    """A scratch settings folder and company root with one package made by the CLI."""

    def __init__(self) -> None:
        # A short folder at the drive root keeps the paths in the screenshots readable and
        # free of the user's profile name; the temp folder is the fallback.
        try:
            self.root = Path(tempfile.mkdtemp(prefix="Contoso-", dir=Path(os.environ.get("SystemDrive", "C:") + "\\")))
        except OSError:
            self.root = Path(tempfile.mkdtemp(prefix="Contoso-"))
        self.settings = self.root / "settings"
        self.company = self.root / "Packages"
        self.settings.mkdir()

    def cli(self, *args: str) -> str:
        out = subprocess.run(
            [str(CLI_EXE), "--settings", str(self.settings), *args],
            capture_output=True, text=True, cwd=self.root, env={**os.environ, **SCENARIO_ENV},
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        if out.returncode != 0:
            raise RuntimeError(f"adtwrap {' '.join(args)} failed:\n{out.stdout}{out.stderr}")
        return out.stdout

    def prepare(self) -> None:
        self.cli("company", "add", "--create", COMPANY, str(self.company))
        self.cli("company", "use", COMPANY)
        self.cli("features", "--intune", "on")
        toml = self.settings / "settings.toml"
        # The toolkit cache inside the sandbox too, so no real profile path shows; the
        # build fills it from the installed module or the verified download.
        text = edit(toml.read_text(encoding="utf-8"), "[paths]\n",
                    f"[paths]\npsadt_cache = '{self.root / 'cache'}'\nsandbox = '{self.root / 'sandbox'}'\n")
        toml.write_text(text, encoding="utf-8")
        with toml.open("a", encoding="utf-8") as f:
            f.write(f'\n[package_defaults]\nauthor = "{AUTHOR}"\n')
        self.cli("new", "--from", str(MSI), "--lang", "EN")
        # Start on the start page, not on a package from an earlier window.
        text = edit(toml.read_text(encoding="utf-8"), "reopen_last = true", "reopen_last = false")
        # Light screens print better than dark ones.
        text = edit(text, 'theme = "system"', 'theme = "light"')
        toml.write_text(text, encoding="utf-8")

    def remove(self) -> None:
        def writable(func, path, _exc):
            # A build marks parts of Release\ read-only.
            os.chmod(path, stat.S_IWRITE)
            func(path)

        for _ in range(10):
            try:
                rmtree(self.root, writable)
                return
            except OSError:
                time.sleep(1)  # WebView2 lets go of its profile a moment after exit
        print(f"could not remove {self.root}; delete it by hand")


# --- DevTools driver --------------------------------------------------------------------

def trim_bottom(path: Path, margin: int = 16) -> None:
    """Cut the empty background below a full-height shot's content, keeping `margin` px."""
    from PIL import Image, ImageChops
    img = Image.open(path).convert("RGB")
    bg = Image.new("RGB", img.size, img.getpixel((img.width - 2, img.height - 2)))
    box = ImageChops.difference(img, bg).getbbox()
    if box and box[3] + margin < img.height:
        img.crop((0, 0, img.width, box[3] + margin)).save(path)


def to_secondary_screen(pid: int, timeout: float = 30) -> None:
    """Move the process's main window to a screen other than the primary one, without
    activating it, so a run does not cover the screen you work on. Screenshots come from
    DevTools at a fixed size, so where the window sits does not change them."""
    import ctypes
    from ctypes import wintypes

    user32 = ctypes.windll.user32
    monitors: list[tuple[int, int]] = []
    proc_type = ctypes.WINFUNCTYPE(ctypes.c_int, wintypes.HMONITOR, wintypes.HDC,
                                   ctypes.POINTER(wintypes.RECT), wintypes.LPARAM)

    def on_monitor(_h, _dc, rect, _l):
        r = rect.contents
        if (r.left, r.top) != (0, 0):  # the primary screen starts at 0,0
            monitors.append((r.left, r.top))
        return 1

    user32.EnumDisplayMonitors(None, None, proc_type(on_monitor), 0)
    if not monitors:
        return
    found: list[int] = []
    enum_type = ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)

    def on_window(hwnd, _l):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid and user32.IsWindowVisible(hwnd) and not user32.GetWindow(hwnd, 4):
            found.append(hwnd)
        return True

    deadline = time.time() + timeout
    while not found and time.time() < deadline:
        user32.EnumWindows(enum_type(on_window), 0)
        if not found:
            time.sleep(0.5)
    swp_nosize, swp_nozorder, swp_noactivate = 0x1, 0x4, 0x10
    x, y = monitors[0]
    for hwnd in found:
        user32.SetWindowPos(hwnd, None, x + 40, y + 40, 0, 0,
                            swp_nosize | swp_nozorder | swp_noactivate)


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Window:
    """adtwrap-gui.exe started with WebView2's DevTools port, driven over CDP."""

    def __init__(self, sandbox: Sandbox, out: Path) -> None:
        self.out = out
        self.port = free_port()
        self.ws = None
        env = {**os.environ, **SCENARIO_ENV}
        env["ADTWRAP_SETTINGS_DIR"] = str(sandbox.settings)
        env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = f"--remote-debugging-port={self.port}"
        # Its own WebView2 profile, so the user's window state is not shared.
        env["WEBVIEW2_USER_DATA_FOLDER"] = str(sandbox.root / "webview")
        self.proc = subprocess.Popen([str(GUI_EXE)], env=env, cwd=sandbox.root)
        try:
            self.ws = self._connect()
            to_secondary_screen(self.proc.pid)
            self._id = 0
            self.console: list[str] = []
            self.send("Runtime.enable")
            self.send("Log.enable")
            self.send("Page.enable")
            self.send("Emulation.setDeviceMetricsOverride",
                      width=WIDTH, height=HEIGHT, deviceScaleFactor=1, mobile=False)
        except BaseException:
            # The caller never gets a Window to close.
            self.close()
            raise

    def _connect(self) -> websocket.WebSocket:
        deadline = time.time() + 60
        while time.time() < deadline:
            if self.proc.poll() is not None:
                raise RuntimeError(f"adtwrap-gui.exe exited with {self.proc.returncode}")
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{self.port}/json", timeout=2) as r:
                    pages = [t for t in json.load(r) if t.get("type") == "page"]
                if pages:
                    return websocket.create_connection(pages[0]["webSocketDebuggerUrl"],
                                                       timeout=30, suppress_origin=True)
            except OSError:
                pass
            time.sleep(0.5)
        raise RuntimeError("the window's DevTools port did not come up")

    def send(self, method: str, **params):
        self._id += 1
        self.ws.send(json.dumps({"id": self._id, "method": method, "params": params}))
        while True:
            msg = json.loads(self.ws.recv())
            if msg.get("id") == self._id:
                if "error" in msg:
                    raise RuntimeError(f"{method}: {msg['error']}")
                return msg.get("result", {})
            self._event(msg)

    def _event(self, msg: dict) -> None:
        m, p = msg.get("method"), msg.get("params", {})
        if m == "Runtime.consoleAPICalled" and p.get("type") in ("error", "warning"):
            self.console.append(" ".join(str(a.get("value", a.get("description", "")))
                                         for a in p.get("args", [])))
        elif m == "Log.entryAdded" and p["entry"].get("level") in ("error", "warning"):
            self.console.append(p["entry"].get("text", ""))
        elif m == "Runtime.exceptionThrown":
            self.console.append(p["exceptionDetails"].get("text", "exception"))

    def js(self, expr: str):
        r = self.send("Runtime.evaluate", expression=expr, returnByValue=True, awaitPromise=True)
        if "exceptionDetails" in r:
            raise RuntimeError(f"script failed: {r['exceptionDetails'].get('text')}: {expr[:120]}")
        return r.get("result", {}).get("value")

    def wait_for(self, expr: str, timeout: float = 30) -> None:
        deadline = time.time() + timeout
        while time.time() < deadline:
            if self.js(f"!!({expr})"):
                return
            time.sleep(0.25)
        raise RuntimeError(f"timed out waiting for {expr}")

    def click(self, text: str, selector: str = "button", exact: bool = True) -> None:
        """Click the first visible element matching `selector` whose text or aria-label is `text`."""
        found = self.js(f"""(() => {{
            const want = {json.dumps(text)}, exact = {json.dumps(exact)};
            const norm = s => (s || '').replace(/\\s+/g, ' ').trim();
            for (const el of document.querySelectorAll({json.dumps(selector)})) {{
                if (!el.offsetParent && el.tagName !== 'BODY') continue;
                const t = norm(el.innerText), a = norm(el.getAttribute('aria-label'));
                if (exact ? (t === want || a === want) : (t.includes(want) || a.includes(want))) {{
                    el.scrollIntoView({{block: 'center'}}); el.click(); return true;
                }}
            }}
            return false;
        }})()""")
        if not found:
            raise RuntimeError(f"no {selector} '{text}' to click")
        self.settle()

    def type_into(self, selector: str, text: str) -> None:
        self.js(f"document.querySelector({json.dumps(selector)}).focus()")
        self.send("Input.insertText", text=text)
        self.settle()

    def step(self, title: str) -> None:
        self.click(title, "nav.rail button.step", exact=False)
        self.wait_for(f"""[...document.querySelectorAll('nav.rail button.step[aria-selected=true]')]
                          .some(b => b.innerText.includes({json.dumps(title)}))""")
        self.settle()

    def key(self, key: str, code: str, vk: int, modifiers: int = 0) -> None:
        for kind in ("keyDown", "keyUp"):
            self.send("Input.dispatchKeyEvent", type=kind, key=key, code=code,
                      windowsVirtualKeyCode=vk, modifiers=modifiers)
        self.settle()

    def settle(self, quiet: float = 0.6) -> None:
        """Wait until the DOM has stopped changing for `quiet` seconds."""
        self.js(f"""new Promise(done => {{
            let t = setTimeout(fin, {int(quiet * 1000)});
            const mo = new MutationObserver(() => {{ clearTimeout(t); t = setTimeout(fin, {int(quiet * 1000)}); }});
            function fin() {{ mo.disconnect(); done(true); }}
            mo.observe(document.body, {{subtree: true, childList: true, attributes: true, characterData: true}});
            setTimeout(fin, 8000);
        }})""")

    def shot(self, name: str) -> Path:
        self.js("window.scrollTo(0,0); document.activeElement && document.activeElement.blur && document.activeElement.blur()")
        data = self.send("Page.captureScreenshot", format="png")["data"]
        path = self.out / f"{name}.png"
        path.write_bytes(base64.b64decode(data))
        print(f"  saved {path.relative_to(REPO)}")
        return path

    def full_shot(self, name: str, selector: str, pad: int = 0) -> Path:
        """`selector`'s element at its full height: the viewport grows by what its scroll
        container hides, the shot is clipped to the element, then the viewport goes back."""
        self.js("document.activeElement && document.activeElement.blur && document.activeElement.blur()")
        hidden = self.js(f"""(() => {{
            const el = document.querySelector({json.dumps(selector)});
            if (!el) return null;
            // Folded sections ("More options" and the like) are shown open.
            el.querySelectorAll('details').forEach(d => d.open = true);
            let s = el;
            while (s && s !== document.body) {{
                const o = getComputedStyle(s).overflowY;
                if ((o === 'auto' || o === 'scroll') && s.scrollHeight > s.clientHeight) break;
                s = s.parentElement;
            }}
            if (!s || s === document.body) return 0;
            s.scrollTop = 0;
            return s.scrollHeight - s.clientHeight;
        }})()""")
        if hidden is None:
            raise RuntimeError(f"no {selector} to screenshot")
        height = min(HEIGHT + hidden + 8, 6000)
        self.send("Emulation.setDeviceMetricsOverride",
                  width=WIDTH, height=height, deviceScaleFactor=1, mobile=False)
        try:
            self.settle(0.8)
            r = self.js(f"""(() => {{ const b = document.querySelector({json.dumps(selector)}).getBoundingClientRect();
                          return [b.x, b.y, b.width, b.height]; }})()""")
            x, y, w, h = r
            clip = {"x": max(0, x - pad), "y": max(0, y - pad), "width": w + 2 * pad,
                    "height": min(h, height - y) + 2 * pad, "scale": 1}
            data = self.send("Page.captureScreenshot", format="png", clip=clip)["data"]
        finally:
            self.send("Emulation.setDeviceMetricsOverride",
                      width=WIDTH, height=HEIGHT, deviceScaleFactor=1, mobile=False)
            self.settle(0.4)
        path = self.out / f"{name}.png"
        path.write_bytes(base64.b64decode(data))
        trim_bottom(path)
        print(f"  saved {path.relative_to(REPO)}")
        return path

    def boxes(self, selectors: list[str]) -> list[list[float] | None]:
        """Each selector's first visible element as [x, y, width, height], or None.
        `css@text` takes the first `css` element whose text is `text`."""
        return self.js(f"""{json.dumps(selectors)}.map(s => {{
            const at = s.indexOf('@'), css = at < 0 ? s : s.slice(0, at), want = at < 0 ? null : s.slice(at + 1);
            for (const el of document.querySelectorAll(css)) {{
                if (want !== null && el.innerText.replace(/\\s+/g, ' ').trim() !== want) continue;
                const b = el.getBoundingClientRect();
                if (b.width > 0 && b.height > 0) return [b.x, b.y, b.width, b.height];
            }}
            return null;
        }})""")

    def annotate(self, name: str, marks: list[tuple[str, str]]) -> list[tuple[int, str]]:
        """A screenshot with a numbered badge on each (selector, label); returns the legend.
        A selector that matches nothing is left out and reported."""
        rects = self.boxes([sel for sel, _ in marks])
        path = self.shot(name)
        from PIL import Image, ImageDraw, ImageFont
        img = Image.open(path).convert("RGB")
        draw = ImageDraw.Draw(img)
        try:
            font = ImageFont.truetype("segoeuib.ttf", 15)
        except OSError:
            font = ImageFont.load_default()
        legend = []
        for (sel, label), rect in zip(marks, rects):
            if rect is None:
                print(f"  annotate {name}: nothing matches {sel}")
                continue
            n = len(legend) + 1
            x, y, w, h = rect
            draw.rectangle([x - 2, y - 2, x + w + 2, y + h + 2], outline=(232, 89, 12), width=2)
            # The badge sits on the top-left corner of a small box and in the middle of a
            # large area, where corners crowd; it is kept inside the picture.
            cx, cy = (x + w / 2, y + h / 2) if w > 300 and h > 300 else (x, y)
            cx, cy = min(max(cx, 13), WIDTH - 13), min(max(cy, 13), img.height - 13)
            draw.ellipse([cx - 12, cy - 12, cx + 12, cy + 12], fill=(232, 89, 12), outline="white", width=2)
            draw.text((cx, cy), str(n), fill="white", font=font, anchor="mm")
            legend.append((n, label))
        img.save(path)
        return legend

    def text(self) -> str:
        return self.js("document.body.innerText")

    def close(self) -> None:
        try:
            if self.ws:
                self.ws.close()
        except Exception:
            pass
        if self.proc.poll() is None:
            # Only the process this run started.
            subprocess.run(["taskkill", "/PID", str(self.proc.pid), "/T", "/F"],
                           capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW)
            try:
                self.proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                print(f"adtwrap-gui.exe (PID {self.proc.pid}) did not exit; end it by hand")


# --- the tour ---------------------------------------------------------------------------

# Each step and the screenshot it gets; content.py refers to these names.
STEPS = [("General", "04_general"), ("Source", "05_source"), ("Actions", "06_actions"),
         ("Detection", "07_detection"), ("Upgrade", "08_upgrade"), ("Behaviour", "09_behaviour"),
         ("Per user", "10_per_user"), ("Build", "11_build"), ("Test", "13_test"),
         ("Documentation", "14_documentation"), ("Publish", "15_publish")]
SETTINGS_TABS = [("Company", "17_settings_company"),
                 ("Test and sandbox", "19_settings_test_and_sandbox"),
                 ("Publishing", "20_settings_publishing")]


def tour(w: Window) -> dict[str, str]:
    """Walk the views; returns each screenshot's visible text, for the run report."""
    texts: dict[str, str] = {}

    def take(name: str) -> None:
        w.shot(name)
        texts[name] = w.text()

    w.wait_for("document.querySelector('main, .start, nav.rail, h2')", 60)
    w.settle(1.5)
    take("01_start")

    w.click("New package…")
    take("02_new_package")
    w.click("Cancel")
    w.wait_for("!document.querySelector('[role=dialog]')", 10)

    w.type_into("aside.tree input", "7-Zip")
    w.click("24.09", "aside.tree li > div", exact=False)
    take("03_package_selected")

    w.click("Open package")
    w.wait_for("document.querySelector('nav.rail')", 30)
    w.settle(1.5)
    # The sandbox's toolkit cache starts empty; fill it so the live preview shows.
    if w.js("[...document.querySelectorAll('button')].some(b => b.innerText.trim() === 'Fetch the toolkit now')"):
        w.click("Fetch the toolkit now")
        w.wait_for("!document.body.innerText.includes('is not in the cache yet')", 180)
        w.settle(1.5)
    for step, name in STEPS:
        w.step(step)
        if step == "Publish":
            # The scenario publishes to Intune: its tab, and its values in the pane. A
            # company with Intune off has no such tab; the step is pictured all the same.
            try:
                w.click("Intune", "[role=tab][id^=publish-tab]", exact=False)
            except RuntimeError as e:
                print(f"  skipped the Intune tab: {e}")
            # The click scrolled the step to the tab; the shot starts at the checklist.
            w.js("(() => { const p = document.querySelector('.view.editor > .panel'); if (p) p.scrollTop = 0; })()")
            w.settle(0.5)
        take(name)
        if step == "Build":
            w.click("Build", "button.btn.primary", exact=False)
            w.wait_for("![...document.querySelectorAll('button')].some(b => b.innerText.includes('Building'))", 240)
            w.settle(2)
            # The message about the build would cover the end of its log.
            try:
                w.wait_for("!document.querySelector('.toast')", 12)
            except RuntimeError:
                pass
            take("12_build_done")

    w.click("Settings")
    take("16_settings")
    for tab, name in SETTINGS_TABS:
        w.click(tab, "[role=tab], button", exact=True)
        take(name)
        if tab == "Company":
            # The scenario's company standard, to show the template editor.
            w.click("Templates", "[role=tab], button", exact=True)
            w.type_into("input[placeholder='New template name']", "contoso-standard")
            w.click("+ New empty")
            take("18_template_editor")
    return texts


def capture(screens: Path, run_tour, keep_sandbox: bool, workspaceone: bool = False,
            prerequisite: bool = False) -> dict:
    """One sandbox and window for `run_tour(window)`, which returns what goes into the
    run report. The screenshots replace those in `screens` only once the run finished."""
    for exe in (GUI_EXE, CLI_EXE, MSI):
        if not exe.is_file():
            sys.exit(f"missing {exe}; build the release exes first")
    new = screens.with_name(screens.name + ".new")
    if new.exists():
        shutil.rmtree(new)
    new.mkdir(parents=True)

    sandbox = Sandbox()
    print(f"sandbox: {sandbox.root}")
    window = None
    report: dict = {"sandbox": str(sandbox.root), "captured": datetime.date.today().isoformat()}
    try:
        sandbox.prepare()
        if workspaceone:
            sandbox.cli("features", "--workspaceone", "on")
        if prerequisite:
            if not VC_REDIST.is_file():
                sys.exit(f"missing {VC_REDIST}, the example prerequisite")
            project = sandbox.company / "Igor Pavlov" / "7-Zip" / "24.09" / "Project"
            sandbox.cli("prerequisite", "add", str(VC_REDIST), str(project))
        window = Window(sandbox, new)
        report.update(run_tour(window))
        report["console"] = window.console
    finally:
        try:
            if window:
                window.close()
        finally:
            if not keep_sandbox:
                sandbox.remove()
    (new / REPORT).write_text(json.dumps(report, indent=2), encoding="utf-8")
    if screens.exists():
        shutil.rmtree(screens)
    new.rename(screens)
    if report.get("console"):
        print("console errors/warnings:", *report["console"], sep="\n  ")
    return report


def captured_on(screens: Path) -> datetime.date | None:
    """The day the screenshots in `screens` were taken, from their run report."""
    try:
        report = json.loads((screens / REPORT).read_text(encoding="utf-8"))
        return datetime.date.fromisoformat(report["captured"])
    except (OSError, ValueError, KeyError):
        return None


# --- entry ------------------------------------------------------------------------------

def main(doc: str = "tutorial", no_capture: bool = False, keep_sandbox: bool = False) -> None:
    sys.path.insert(0, str(HERE))
    if doc in ("tutorial", "both"):
        if not no_capture:
            capture(SCREENS, lambda w: {"texts": tour(w)}, keep_sandbox)
        from tutorial import build_pdf  # noqa: E402  (reportlab only needed here)
        build_pdf(SCREENS, PDF, captured_on(SCREENS))
        print(f"wrote {PDF.relative_to(REPO)}")
    if doc in ("reference", "both"):
        import reference_tour  # noqa: E402
        if not no_capture:
            capture(reference_tour.SCREENS, reference_tour.tour, keep_sandbox, workspaceone=True,
                    prerequisite=True)
        import reference  # noqa: E402
        reference.build_pdf(reference_tour.SCREENS, reference.PDF, captured_on(reference_tour.SCREENS))
        print(f"wrote {reference.PDF.relative_to(REPO)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--doc", choices=["tutorial", "reference", "both"], default="tutorial",
                        help="which manual to make (default: tutorial)")
    parser.add_argument("--no-capture", action="store_true", help="reuse the last screenshots")
    parser.add_argument("--keep-sandbox", action="store_true", help="leave the temp folder")
    args = parser.parse_args()
    main(args.doc, args.no_capture, args.keep_sandbox)

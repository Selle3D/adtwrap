"""The reference manual's tour: every view of the window, each step at full height, the
dialogs, menus, Settings and the template editor. Run through manual_agent.py --doc reference.

Screens are named rNN_<what>; reference_content.py refers to these names. A part that
cannot be reached is skipped and listed under "missing" in the run report, so one changed
label does not stop the whole run.
"""

from __future__ import annotations

import json

from manual_agent import HERE, Window

SCREENS = HERE / "reference_screens"

PANEL = ".view.editor > .panel"
SIDE = "aside.side"
SETTINGS = ".view.settings"

STEPS = [("General", "r10_general"), ("Source", "r11_source"), ("Actions", "r12_actions"),
         ("Detection", "r14_detection"), ("Upgrade", "r15_upgrade"), ("Behaviour", "r16_behaviour"),
         ("Per user", "r17_per_user"), ("Build", "r18_build"), ("Test", "r20_test"),
         ("Documentation", "r21_documentation"), ("Publish", "r22_publish")]

SETTINGS_TABS = [("App", "r30_settings_app"), ("Company", "r31_settings_company"),
                 ("Templates", "r32_settings_templates"), ("Test and sandbox", "r34_settings_test"),
                 ("Toolkit", "r35_settings_toolkit"), ("Publishing", "r36_settings_publishing")]

WINDOW_MARKS = [
    (".titlebar .company", "Company switcher"),
    (".titlebar .chip", "Open package"),
    (".titlebar .undo", "Undo and redo"),
    (".titlebar button@Packages", "Packages"),
    (".titlebar button@New package…", "New package"),
    (".titlebar button@Validate", "Validate"),
    (".titlebar button@Build", "Build"),
    (".titlebar button@Build and test", "Build and test"),
    (".titlebar button[aria-label=Settings]", "Settings"),
    ("nav.rail", "Step rail"),
    (PANEL, "Step panel"),
    ("aside.script .files", "Preview file tabs"),
    ("aside.script", "Live preview"),
    ("footer.status .path", "Package folder"),
    ("footer.status .save-state", "Save state"),
    ("footer.status .diag", "Errors and warnings"),
    ("footer.status .bell", "Activity"),
]

START_MARKS = [
    ("aside.tree input", "Search"),
    ("aside.tree .fchip", "Filters"),
    ("aside.tree .tree-count", "Count and Rescan"),
    ("aside.tree li", "Package tree"),
    (".view.start .detail", "Version details"),
    (".view.start .detail button@Open package", "Open package"),
]

# What a view is made of, for checking the text against the screen.
STRUCTURE = """((root) => {
    const el = document.querySelector(root) || document.body;
    const t = s => (s || '').replace(/\\s+/g, ' ').trim();
    const vis = e => e.getBoundingClientRect().width > 0;
    const all = sel => [...el.querySelectorAll(sel)].filter(vis).map(e => t(e.innerText || e.getAttribute('aria-label') || e.placeholder)).filter(Boolean);
    return {headings: all('h2, h3, h4'), labels: all('label, .field > span'),
            buttons: [...new Set(all('button'))], selects: all('select').length,
            hints: all('.hint, .note, small, p').slice(0, 60)};
})"""


class Tour:
    def __init__(self, w: Window) -> None:
        self.w = w
        self.report: dict = {"texts": {}, "structure": {}, "legends": {}, "missing": []}

    def safe(self, what: str, fn) -> bool:
        try:
            fn()
            return True
        except Exception as e:  # noqa: BLE001  (one part failing must not stop the tour)
            print(f"  skipped {what}: {e}")
            self.report["missing"].append(f"{what}: {e}")
            # Leave any half-open dialog or menu behind.
            self.w.js("document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true}))")
            self.w.settle(0.3)
            return False

    def record(self, name: str, root: str = "body") -> None:
        self.report["texts"][name] = self.w.text()
        self.report["structure"][name] = self.w.js(f"{STRUCTURE}({json.dumps(root)})")

    def no_toasts(self) -> None:
        """Messages at the bottom right go after a few seconds; shots wait for them."""
        try:
            self.w.wait_for("!document.querySelector('.toast')", 12)
        except RuntimeError:
            pass

    def shot(self, name: str) -> None:
        self.no_toasts()
        self.w.shot(name)
        self.record(name)

    def full(self, name: str, selector: str, pad: int = 0) -> None:
        self.no_toasts()
        self.w.full_shot(name, selector, pad)
        self.record(name, selector)

    def annotate(self, name: str, marks) -> None:
        self.no_toasts()
        self.report["legends"][name] = self.w.annotate(name, marks)
        self.record(name)

    def dialog(self, name: str) -> None:
        self.w.wait_for("document.querySelector('[role=dialog]')", 10)
        self.w.settle(0.6)
        self.w.full_shot(name, "[role=dialog]", pad=12)
        self.record(name, "[role=dialog]")

    def close_dialog(self) -> None:
        for label in ("Cancel", "Close", "✕"):
            try:
                self.w.click(label, "[role=dialog] button")
                break
            except RuntimeError:
                continue
        self.w.wait_for("!document.querySelector('[role=dialog]')", 10)

    def context_menu(self, name: str, selector: str) -> None:
        self.w.js(f"""(() => {{ const el = document.querySelector({json.dumps(selector)});
            const b = el.getBoundingClientRect();
            el.dispatchEvent(new MouseEvent('contextmenu', {{bubbles: true, cancelable: true,
                clientX: b.x + 30, clientY: b.y + b.height / 2}})); }})()""")
        self.w.wait_for("document.querySelector('[role=menu]')", 5)
        self.w.settle(0.4)
        self.shot(name)
        self.w.js("document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true}))")
        self.w.js("document.body.click()")
        self.w.settle(0.4)

    # --- the views ------------------------------------------------------------------

    def start(self) -> None:
        w = self.w
        w.wait_for("document.querySelector('.view.start')", 60)
        w.settle(1.5)
        w.type_into("aside.tree input", "7-Zip")
        w.click("24.09", "aside.tree li > div", exact=False)
        self.annotate("r02_packages", START_MARKS)
        self.safe("vendor menu", lambda: self.context_menu("r03_menu_vendor", "aside.tree li > div"))
        self.safe("version menu", lambda: self.context_menu(
            "r04_menu_version", "aside.tree li li li > div"))

    def dialogs(self) -> None:
        w = self.w

        def new_package():
            w.click("New package…")
            self.dialog("r05_dialog_new_package")
            # From WinGet opens its search inside the dialog; nothing is searched.
            self.safe("WinGet search", lambda: (w.click("From WinGet…", "[role=dialog] button"),
                                                self.dialog("r05b_dialog_winget")))
            self.close_dialog()

        def new_version():
            w.click("New version from this…")
            self.dialog("r06_dialog_new_version")
            self.close_dialog()

        def add_company():
            w.click("Settings")
            w.click("Company", ".settings .tabs button")
            w.click("Create a new company…")
            self.dialog("r07_dialog_add_company")
            self.close_dialog()

        self.safe("New package dialog", new_package)
        self.safe("New version dialog", new_version)
        self.safe("Add company dialog", add_company)
        # Back to Packages whatever happened above.
        w.click("Packages")
        w.wait_for("document.querySelector('aside.tree input')", 10)
        w.settle(1)

    def open_package(self) -> None:
        w = self.w
        w.type_into("aside.tree input", "")
        if not w.js("!!document.querySelector('.view.start .detail button')"):
            w.click("24.09", "aside.tree li > div", exact=False)
        w.click("Open package")
        w.wait_for("document.querySelector('nav.rail')", 30)
        w.settle(1.5)
        if w.js("[...document.querySelectorAll('button')].some(b => b.innerText.trim() === 'Fetch the toolkit now')"):
            w.click("Fetch the toolkit now")
            w.wait_for("!document.body.innerText.includes('is not in the cache yet')", 180)
            w.settle(1.5)

    def window(self) -> None:
        w = self.w
        w.step("General")
        self.annotate("r01_window", WINDOW_MARKS)
        self.safe("activity list", lambda: (w.click("Activity", "footer.status .bell", exact=False),
                                            self.full("r08_activity", ".activity", pad=10),
                                            w.click("Close", ".activity button")))

    def steps(self) -> None:
        w = self.w
        for step, name in STEPS:
            if not self.safe(step, lambda: (w.step(step), self.full(name, PANEL))):
                continue
            extra = getattr(self, f"step_{step.lower().replace(' ', '_')}", None)
            if extra:
                self.safe(f"{step} details", extra)

    def step_actions(self) -> None:
        w = self.w
        # The example prerequisite, picked: its editor below the lanes.
        self.safe("prerequisite", lambda: (
            w.click("Microsoft Visual C++", f"{PANEL} .lane.prerequisites .card", exact=False),
            self.full("r12b_prerequisites", PANEL)))
        w.click("Start-ADTMsiProcess", f"{PANEL} .card", exact=False)
        self.full("r13_action_editor", PANEL)
        # An inline PowerShell step in Pre opens the script editor.
        w.click("+ Step", f"{PANEL} button", exact=True)
        w.settle(0.8)
        w.click("Inline PowerShell", f"{PANEL} label", exact=False)
        w.wait_for("document.querySelector('.monaco-editor .view-lines')", 15)
        x, y, _, _ = w.boxes([f"{PANEL} .monaco-editor .view-lines"])[0]
        for kind in ("mousePressed", "mouseReleased"):
            w.send("Input.dispatchMouseEvent", type=kind, x=x + 40, y=y + 8, button="left", clickCount=1)
        # Short lines, so the editor does not scroll sideways to the cursor.
        for line in ("# Mark 7-Zip as managed by Contoso", "Set-ADTRegistryKey `",
                     "-Key 'HKLM\\SOFTWARE\\Contoso\\7-Zip' `", "-Name 'Managed' -Value 1"):
            w.send("Input.insertText", text=line)
            # A key event with text, so Monaco types a line break.
            for kind in ("keyDown", "keyUp"):
                w.send("Input.dispatchKeyEvent", type=kind, key="Enter", code="Enter",
                       windowsVirtualKeyCode=13, **({"text": "\r"} if kind == "keyDown" else {}))
            w.settle(0.2)
        w.settle(1.5)
        self.full("r13b_script_editor", PANEL)
        # A second Pre step brings Clear, which asks first: the confirmation dialog. Its
        # answer removes both steps again, so the build is the package as it came.
        w.click("+ Step", f"{PANEL} button", exact=True)
        w.click("Clear", f"{PANEL} button")
        self.dialog("r09_dialog_confirm")
        w.click("Remove 2 step(s)", "[role=dialog] button")
        w.wait_for("!document.querySelector('[role=dialog]')", 10)

    def step_detection(self) -> None:
        w = self.w
        kinds = ("+ Registry", "+ File", "+ Script")
        for kind in kinds:
            w.click(kind, f"{PANEL} button")
        self.full("r14b_detection_rules", PANEL)
        # The empty rules would fail validation and land in the build: take them back.
        for _ in kinds:
            w.click("Undo", ".titlebar button")

    def step_build(self) -> None:
        w = self.w
        w.click("Build", f"{PANEL} button", exact=True)
        w.wait_for("![...document.querySelectorAll('button')].some(b => b.innerText.includes('Building'))", 240)
        w.settle(2)
        self.full("r19_build_done", PANEL)
        # The pane beside the step went to the build's log.
        self.full("r19b_build_log", SIDE)
        self.safe("build changes", self.build_changes)

    def build_changes(self) -> None:
        """A change after the build, as the Changes tab shows it; then cleared again, also
        when a part of this fails, so the rest of the tour sees the package as built. Undo
        is not used: it could take back more than this one edit. A package with a custom
        message of its own is left alone, as clearing the field would take that away."""
        w = self.w
        field = "[aria-label='Custom message in the dialog']"
        value = f"document.querySelector({json.dumps(field)}).value"
        w.step("Behaviour")
        if w.js(value):
            raise RuntimeError("the package has a custom message of its own")
        try:
            w.type_into(field, "Please save your work first.")
            w.settle(1.5)
            w.step("Build")
            w.click("Changes", f"{SIDE} [role=tab]")
            w.wait_for(f"document.querySelector('{SIDE} .chg-file')", 15)
            w.settle(1)
            self.full("r19c_build_changes", SIDE)
        finally:
            w.step("Behaviour")
            if w.js(value):
                w.js(f"document.querySelector({json.dumps(field)}).focus(); document.querySelector({json.dumps(field)}).select()")
                w.key("Backspace", "Backspace", 8)
                w.settle(1.5)
            if w.js(value):
                raise RuntimeError("the custom message could not be cleared")
        w.step("Build")
        w.click("Changes", f"{SIDE} [role=tab]")
        w.wait_for(f"!document.querySelector('{SIDE} .chg-file')", 15)

    def step_publish(self) -> None:
        w = self.w
        # r22_publish shows the first tool's tab; its values are in the pane's Preview.
        self.full("r22b_publish_preview", SIDE)
        w.click("Intune", "[role=tab][id^=publish-tab]", exact=False)
        w.settle(0.8)
        self.full("r22c_publish_intune", PANEL)
        self.full("r22d_publish_intune_values", SIDE)

    def documents(self) -> None:
        w = self.w

        def viewer():
            w.step("Documentation")
            w.click("README-DEPLOY.md", f"{PANEL} .linkbtn, {PANEL} button", exact=True)
            self.dialog("r23_dialog_document")
            self.close_dialog()

        self.safe("document viewer", viewer)

    def settings(self) -> None:
        w = self.w
        w.click("Settings")
        for tab, name in SETTINGS_TABS:
            if not self.safe(tab, lambda: (w.click(tab, ".settings .tabs button"), self.full(name, SETTINGS))):
                continue
            if tab == "Templates":
                self.safe("template editor", self.template_editor)

    def template_editor(self) -> None:
        w = self.w
        w.type_into("input[placeholder='New template name']", "contoso-standard")
        w.click("+ New empty")
        self.full("r33_template_editor", SETTINGS)



def tour(w: Window) -> dict:
    t = Tour(w)
    t.start()
    t.dialogs()
    t.open_package()
    t.window()
    t.steps()
    t.documents()
    t.settings()
    return t.report

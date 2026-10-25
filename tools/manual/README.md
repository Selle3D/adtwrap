# Manuals

`manual_agent.py` starts adtwrap in an isolated sandbox, walks through its views, saves
screenshots and builds two English PDF manuals from them:

- `Application_Tutorial_Manual.pdf`: a step-by-step tutorial in which a fictional Contoso
  packager wraps 7-Zip 24.09 for Intune (screenshots in `sandbox_screens\`);
- `Application_Reference_Manual.pdf`: every part of the window explained: the bars, the
  Packages view, the dialogs and menus, each step at full height with all its fields,
  Settings, templates, files on disk, shortcuts and the command line (screenshots in
  `reference_screens\`).

```powershell
cargo build --release                                     # adtwrap.exe
cd apps\adtwrap-gui\src-tauri; cargo tauri build --no-bundle; cd ..\..\..   # adtwrap-gui.exe
python -m pip install --user reportlab websocket-client
python tools\manual\manual_agent.py                    # the tutorial
python tools\manual\manual_agent.py --doc reference    # the reference manual
python tools\manual\manual_agent.py --doc both
```

`--no-capture` rebuilds a PDF from the screenshots already there (after a text change in
`content.py` or `reference_content.py`); `--keep-sandbox` leaves the sandbox folder for a look
afterwards.

The run never touches your own settings or packages:

- a sandbox folder `C:\Contoso-*` (the temp folder if the drive root is not writable) holds the
  settings (`ADTWRAP_SETTINGS_DIR`), the company folder, the PSADT cache, the Windows Sandbox
  work folder and the window's WebView2 profile;
- the package is made by `adtwrap new` from `testdata\7z2409-x64.msi`;
- the window is driven over WebView2's DevTools port; it builds the package (offline, the
  toolkit from the installed module or the verified download) but never starts a test or
  publishes. Parts that only appear after a test are described in the reference, not pictured;
- user name, computer name and author are the scenario's, so no real names appear in the
  screenshots;
- the window it started is closed and the sandbox folder removed at the end.

Each screenshot folder has a `run_report.json` with each screen's text and the window's console
warnings and errors. The reference's report also has each view's headings, fields and buttons,
the legend of every annotated screenshot, and under `missing` any part the tour could not reach.

| File | Holds |
| --- | --- |
| `manual_agent.py` | Sandbox, window driver (full-height shots, numbered callouts) and the tutorial's tour |
| `content.py`, `tutorial.py` | The tutorial's text and its builder |
| `reference_tour.py` | The reference manual's tour of the window |
| `reference_content.py`, `reference.py` | The reference manual's text and its builder |
| `layout.py` | The page layout both manuals share |

"""The reference manual's text. Screenshot names refer to the PNGs reference_tour.py saves;
`legend` names an annotated screenshot whose numbered badges `marks` explains."""

TITLE = "adtwrap Reference Manual"
SUBTITLE = "Every part of the window, explained"

INTRO = [
    "This manual explains every part of adtwrap: the window and its bars, the Packages view, "
    "the dialogs, each of the eleven steps with all their sections and fields, Settings, "
    "company templates, the files adtwrap writes, keyboard shortcuts and the command line. "
    "It is a reference to look things up in; the separate <i>adtwrap Tutorial</i> walks "
    "through one packaging job from start to finish.",
    "Every screenshot was taken automatically from a real adtwrap window, run in an isolated "
    "sandbox with the fictional company Contoso Ltd. and a package of 7-Zip 24.09. Step "
    "screenshots show the whole step at once, including the parts you normally scroll to, "
    "with folded sections opened.",
]

CONVENTIONS = [
    ("<b>Bold</b>", "A button, field, tab or switch exactly as the window labels it."),
    ("Step → Section", "A place in the window, e.g. General → Deployment."),
    ("Appears after a test", "A part of the window that only shows once a test in Windows Sandbox "
                             "has run; it is described but not pictured."),
    ("Ctrl+B", "A keyboard shortcut."),
]

# Each chapter: title, intro paragraphs and sections. A section may have heading, text,
# shot + caption, legend (an annotated shot) + marks, fields (name, what it does),
# bullets, steps, tip / note / warn.
CHAPTERS = [
    {
        "title": "Concepts",
        "intro": ["A few words recur throughout adtwrap. Knowing them makes every screen easier to read."],
        "sections": [
            {
                "fields": [
                    ("Company", "A folder that holds all packages of one organisation, registered in Settings → "
                                "Company. Its settings, templates and footprint ignore list live in its "
                                "<font face='Courier'>.adtwrap</font> subfolder, so everyone who opens the folder shares them."),
                    ("Package", "One application from one vendor, kept as <i>Vendor\\App</i> below the company folder."),
                    ("Version", "One version of a package, <i>Vendor\\App\\Version</i>, with its own Project, Release "
                                "and Documentation folders. A new version starts from the previous one."),
                    ("Revision", "A number (01, 02, …) for rebuilding the same application version, e.g. after a "
                                 "fix to the script. It is part of the package name."),
                    ("Project\\", "What you edit: <font face='Courier'>adtwrap.toml</font> (every setting of the "
                                  "package), Files (the installer), SupportFiles and Assets (the icon)."),
                    ("Release\\", "What a build writes: the PSADT package, the detection script and manifest, and an "
                                  "output per deployment tool. Never edit it by hand: the next build replaces it."),
                    ("Documentation\\", "NOTES.md for the next packager, the packaging report, the changelog and "
                                        "README-DEPLOY.md."),
                    ("Template", "A company standard that new and existing packages can take: settings, config.psd1 "
                                 "values, standard steps, branding and files."),
                    ("Lock", "Only one window edits a version at a time. Others can open it read-only or take over the lock."),
                    ("Deployment type", "Install, Uninstall or Repair: the three things a PSADT package does."),
                    ("Detection", "The rules that tell a deployment tool whether the app is installed."),
                    ("Footprint", "What a test step changed on the sandbox. An uninstall that leaves anything behind fails."),
                ],
            },
        ],
    },
    {
        "title": "The window",
        "intro": [
            "With a package open, the window has a title bar, the step rail, the step panel, the live "
            "preview and a status bar. The numbers in the picture match the table below it.",
        ],
        "sections": [
            {
                "legend": "r01_window",
                "caption": "The window with 7-Zip 24.09 open on the General step.",
                "marks": {
                    "Company switcher": "The active company. Click to switch to another registered company; the Packages view then lists its packages.",
                    "Open package": "The package that is open: name, version, vendor, architecture and revision. Click it to get back to the package from Packages or Settings; right-click for more.",
                    "Undo and redo": "Undo (Ctrl+Z) and redo (Ctrl+Shift+Z or Ctrl+Y) changes to the open package. Changes that touch many things ask first.",
                    "Packages": "The company's packages (the Packages view). Ctrl+O searches them.",
                    "New package": "Opens the New package dialog (Ctrl+N).",
                    "Validate": "Checks the package now and lists problems in the steps they belong to.",
                    "Build": "Builds Release\\ (Ctrl+B).",
                    "Build and test": "Builds, then runs a test with the choices on the Test step (Ctrl+Shift+B).",
                    "Settings": "Settings for you, the company, templates, testing, the toolkit and publishing.",
                    "Step rail": "The eleven steps in four groups. The number is the step's shortcut (Ctrl+1 … Ctrl+9). The dot shows its state: green no problems, amber warnings, red errors; for Build, Test and Publish whether the build is current, the test passed and the package is ready.",
                    "Step panel": "The open step's settings. It scrolls; everything is saved as you type.",
                    "Preview file tabs": "The files a build would write: the PSADT script, the detection script(s), config.psd1, strings.psd1 and README-DEPLOY.md.",
                    "Live preview": "The chosen file as the next build would write it. Lines the current step writes are highlighted, and the preview follows your edits.",
                    "Package folder": "Where the open package lives.",
                    "Save state": "<i>saved</i>, <i>saving…</i> or why a change could not be saved. Next to it: the PSADT version and the template in use.",
                    "Errors and warnings": "Counts of validation problems; click to go to the first one.",
                    "Activity": "The bell: what the window has done in this session (builds, tests, imports). A number shows new entries.",
                },
            },
            {
                "heading": "Activity list",
                "text": ["The bell opens the list of what happened in this session: builds, tests, imports and larger "
                         "changes, newest first. <b>Clear</b> empties it."],
                "shot": "r08_activity",
                "caption": "The Activity list, here still empty.",
            },
            {
                "heading": "Messages and undo",
                "text": [
                    "Short messages appear at the bottom right after an action, e.g. which toolkit a build used. "
                    "A message after a change may offer to undo it. Problems are listed at the top of the step "
                    "they belong to under <b>Problems</b>, each with the field it concerns."
                ],
            },
        ],
    },
    {
        "title": "The Packages view",
        "intro": [
            "Packages shows every package of the active company: a tree on the left, the selected "
            "version's details on the right. It is what adtwrap shows when no package is open.",
        ],
        "sections": [
            {
                "legend": "r02_packages",
                "caption": "The Packages view with 7-Zip 24.09 selected.",
                "marks": {
                    "Search": "Filters the tree by vendor, application or version as you type (Ctrl+O).",
                    "Filters": "Five chips that narrow the tree: <b>Not built</b>, <b>Test not passed</b>, <b>Has warnings</b>, <b>Changed 7 days</b> and <b>Mine</b> (packages you last changed). They combine.",
                    "Count and Rescan": "How many apps and versions the tree shows. The tree is read from the index and brought up to date when the window gets focus; <b>Rescan</b> reads every package again, which takes a while on a share with many packages.",
                    "Package tree": "Vendor → application → version. The dot after a version shows whether it is built and whether that build is current.",
                    "Version details": "The selected version: status badges (built, revision, tested, published), its folder and what its Documentation, Project and Release folders contain. Documents open in the viewer.",
                    "Open package": "Opens the version for editing. <b>New version from this…</b> starts the next version; <b>Show in Explorer</b> opens its folder.",
                },
            },
            {
                "heading": "Right-click menus",
                "text": ["Right-click a vendor or a version in the tree for these menus."],
                "shot": "r03_menu_vendor",
                "caption": "The vendor menu: a new package for this vendor, its folder, and expanding or folding the tree.",
            },
            {
                "shot": "r04_menu_version",
                "caption": "The version menu.",
                "fields": [
                    ("Open package / Open read-only", "Open for editing, or only to look while someone else holds the lock."),
                    ("New version from this…", "Opens the New version dialog."),
                    ("Build / Test in Windows Sandbox", "Build or test the version without opening it."),
                    ("Show in Explorer", "Opens the version's folder or one of its subfolders, from a submenu."),
                    ("Open NOTES.md / Open packaging report", "Opens the document in the viewer (the report exists after a build)."),
                    ("Copy path / Copy name", "Copies the version's folder or its package name."),
                ],
            },
        ],
    },
    {
        "title": "Dialogs",
        "intro": ["adtwrap asks in a dialog when it needs a few values at once, or before a change of many things."],
        "sections": [
            {
                "heading": "New package",
                "shot": "r05_dialog_new_package",
                "caption": "New package: from an installer, or empty.",
                "fields": [
                    ("Choose installer…", "Picks an MSI or EXE. You can also drop it on the window. adtwrap reads vendor, "
                                          "name, version, architecture and, for an MSI, the product code."),
                    ("Vendor, Application, Version", "Where the package goes: <i>Vendor\\Application\\Version</i>."),
                    ("Architecture, Language", "Part of the package name, e.g. x64 and EN."),
                    ("Template", "The company template the package starts with; the company default is preselected."),
                    ("Install for", "The computer (SYSTEM), every user through Active Setup, or the signed-in user. "
                                    "adtwrap proposes it from the installer."),
                    ("Folder preview", "The folders that will be created."),
                    ("Create package", "Creates it with install and uninstall steps, processes to close and a detection rule from the installer."),
                ],
            },
            {
                "heading": "New version",
                "shot": "r06_dialog_new_version",
                "caption": "New version: copies the project with its notes and changelog.",
                "fields": [
                    ("New version", "The version number, e.g. 25.01."),
                    ("New installer (optional)", "The new version's installer; adtwrap updates the steps and detection from it. "
                                                 "Installer media is never copied from the old version."),
                ],
            },
            {
                "heading": "Create a new company",
                "shot": "r07_dialog_add_company",
                "caption": "Create a new company: a name and its root folder.",
                "fields": [
                    ("Name", "How the company is shown in the switcher, for every packager who joins it."),
                    ("Root folder", "The folder that holds its packages; created if it does not exist. A shared "
                                    "folder lets a team work from the same packages and templates."),
                    ("Find companies in a folder…", "For a company a colleague has set up: point at the folder the "
                                    "team's companies live in and tick the ones to work with. Nothing is created, "
                                    "and each company comes with its settings and templates."),
                ],
            },
            {
                "heading": "Confirmation",
                "text": ["A change of many things at once asks first and names what changes. Undo takes it back afterwards."],
                "shot": "r09_dialog_confirm",
                "caption": "Asked before every step of a lane is removed.",
            },
            {
                "heading": "Document viewer",
                "text": ["NOTES.md and the generated documents open in a viewer. <b>Open in default app</b> opens the "
                         "file in your Markdown editor; <b>Show in Explorer</b> shows it in its folder."],
                "shot": "r23_dialog_document",
                "caption": "README-DEPLOY.md in the viewer.",
            },
        ],
    },
    {
        "title": "General",
        "intro": ["What is being packaged and how the PSADT session behaves. The command line can still override the deploy mode."],
        "sections": [
            {
                "shot": "r10_general",
                "caption": "General at full height, with More options open.",
                "fields": [
                    ("Template", "The company template the package follows. <b>Apply again</b> copies the template's "
                                 "current settings in again; <b>Save as template…</b> makes a template from this package; "
                                 "<b>Edit templates</b> opens Settings → Templates."),
                    ("Icon", "Shown in the Company Portal and the dialogs. <b>Change…</b> takes a PNG or the icon of an "
                             "EXE or MSI; <b>From the installer</b> takes the installer's own."),
                    ("Vendor, Name, Version", "The application. With architecture, language and revision they form the package name."),
                    ("Architecture, Language, Revision", "x86, x64 or ARM64; the language code; the build revision."),
                    ("Description", "Free text for the deployment tool."),
                    ("Deploy mode", "<b>Auto</b> decides from the session, <b>Interactive</b> shows the dialogs, "
                                    "<b>NonInteractive</b> shows no dialogs that need an answer, <b>Silent</b> shows nothing."),
                    ("Install for", "<b>The computer (SYSTEM)</b>, <b>Every user (Active Setup)</b> or <b>The signed-in user</b>. "
                                    "It sets Intune's Install behavior and SCCM's installation behavior."),
                    ("Require administrator", "Stops the run when it is not elevated."),
                    ("Report 3010 as success", "SuppressRebootPassThru: a pending restart is not reported as a failure."),
                    ("More options", "Author, script version, install name and title, success and restart exit codes, and "
                                     "the session switches: <b>OOBE detection</b> (silent while Windows setup runs), "
                                     "<b>Session detection</b>, <b>Terminal Server mode</b> and <b>Mount WIM</b>. Below them, "
                                     "<b>Toolkit config (config.psd1)</b> holds this package's config.psd1 values (<b>+ Key</b>)."),
                    ("Company Portal", "Information URL, categories and notes for the Intune Company Portal (shown while Intune is on)."),
                ],
            },
        ],
    },
    {
        "title": "Source",
        "intro": ["The installer and everything else the package carries. Files land in the package's Files folder, SupportFiles next to it."],
        "sections": [
            {
                "shot": "r11_source",
                "caption": "Source: the files and what adtwrap read from the installer.",
                "fields": [
                    ("Files", "The files in Files\\. <b>Import installer…</b> reads another installer into this package; "
                              "<b>Open Files folder</b> and <b>Open SupportFiles folder</b> open them, e.g. to add a transform or a configuration file."),
                    ("Installer", "What adtwrap read: file, framework (Windows Installer, Inno Setup, NSIS, …), product "
                                  "and upgrade code, product version and the SHA-256 for the record."),
                ],
            },
        ],
    },
    {
        "title": "Actions",
        "intro": [
            "Each deployment type runs its Pre, Main and Post steps in order. Pick a step to edit it; "
            "the script on the right marks its lines.",
        ],
        "sections": [
            {
                "shot": "r12_actions",
                "caption": "Actions: the Install deployment type with the MSI install in Main.",
                "fields": [
                    ("Install / Uninstall / Repair", "The deployment type to edit; the number counts its steps."),
                    ("Insert snippet…", "Adds a ready-made group of steps, e.g. for a shortcut or a registry setting."),
                    ("Import .reg…", "Turns an exported .reg file into registry steps."),
                    ("Pre, Main, Post", "The phases. Main holds the install itself; Pre and Post run before and after it. "
                                        "<b>+ Step</b> adds a step; <b>Clear</b> (with more than one step) removes every step of the lane."),
                ],
            },
            {
                "heading": "Editing a step",
                "shot": "r13_action_editor",
                "caption": "The MSI install step opened in the step editor.",
                "fields": [
                    ("Description", "Shown on the card and as a comment in the script."),
                    ("Phase", "Moves the step to Pre, Main or Post."),
                    ("Only when (PowerShell condition)", "The step runs only when this condition is true, e.g. a Test-Path."),
                    ("Enabled", "A disabled step stays in the project but is not written."),
                    ("Continue on error", "Logs the failure and carries on."),
                    ("Inline PowerShell", "Write the step yourself instead of picking a command."),
                    ("Command", "A PSADT command; the field completes from the PSADT catalog and shows its synopsis. "
                                "Its parameters follow as fields."),
                    ("Move up / Move down / Delete step", "Reorder or remove the step."),
                ],
            },
            {
                "heading": "The script editor",
                "text": [
                    "With <b>Inline PowerShell</b> on, the step gets a full PowerShell editor (Monaco) with syntax "
                    "colours and completion of PSADT commands from the catalog. With PowerShell Editor Services "
                    "in place it also offers PowerShell completion, hover help and PSScriptAnalyzer warnings.",
                    "Values in command fields are written single-quoted, so nothing in them is expanded. In inline "
                    "PowerShell you write the code yourself.",
                ],
                "shot": "r13b_script_editor",
                "caption": "An inline PowerShell step in Pre-Install, edited in the script editor.",
            },
        ],
    },
    {
        "title": "Detection",
        "intro": [
            "All rules must match for the app to count as installed. They are written to Release\\Detection "
            "as a script and into the manifest.",
        ],
        "sections": [
            {
                "shot": "r14_detection",
                "caption": "Detection with the MSI product rule adtwrap proposed.",
                "fields": [
                    ("MSI product", "Product code, optional version and operator, e.g. greater than or equal to 24.09.00.0."),
                    ("+ MSI / + Registry / + File / + Script", "Add a rule of that kind."),
                    ("Remove", "Removes the rule."),
                ],
            },
            {
                "heading": "All rule types",
                "shot": "r14b_detection_rules",
                "caption": "One rule of each type, still empty, with the warnings validation gives for them.",
                "fields": [
                    ("Registry", "<b>Hive</b>, <b>Key</b>, <b>Value name</b> (empty: the key itself), <b>Check</b> (exists, "
                                 "does not exist, string equals, version or integer compared) and <b>Data</b>. "
                                 "<b>32-bit location</b> looks in the WOW6432Node view."),
                    ("File", "<b>Folder</b>, <b>File</b>, <b>Check</b> (exists, or version, size in MB, modified or created date compared) and <b>Value</b>; also with a 32-bit location."),
                    ("Script", "PowerShell that writes output and exits 0 when the app is installed. Intune cannot combine a script rule with other rules."),
                    ("Suggested by the last test", "<i>Appears after a test.</i> The uninstall entry and the main program's "
                                                   "file version the install added. <b>Use what the test found</b> puts them in place."),
                ],
            },
        ],
    },
    {
        "title": "Upgrade",
        "intro": [
            "Earlier versions removed before installing, after the welcome dialog has closed the "
            "application. Rules run in order, in Pre-Install, with Uninstall-ADTApplication.",
        ],
        "sections": [
            {
                "shot": "r15_upgrade",
                "caption": "A rule removing 7-Zip MSIs older than 24.09.",
                "fields": [
                    ("Display name, Match", "The name in Add/Remove Programs and how it is matched: contains, is exactly, wildcard or regular expression."),
                    ("Installed by", "MSI or EXE; an EXE uninstaller needs its arguments."),
                    ("Only versions older than", "Leaves this and newer versions alone."),
                    ("EXE uninstaller arguments", "Silent switches for an EXE uninstaller."),
                    ("Description", "Shown as a comment in the script."),
                    ("+ Older versions of this app / + By name / + Product code", "Add a rule for this app, for any name, or for one MSI product code."),
                ],
            },
        ],
    },
    {
        "title": "Behaviour",
        "intro": ["The welcome dialog, deferral, progress and the end of the run. Silent deployments skip the dialogs."],
        "sections": [
            {
                "shot": "r16_behaviour",
                "caption": "Behaviour at full height.",
                "fields": [
                    ("Show the welcome dialog", "Asks before installing and closes the apps in the list."),
                    ("Allow deferral, Deferrals allowed, Defer for at most (days)", "Lets the user postpone, how often and for how long."),
                    ("Keep the prompt on top", "PersistPrompt: the dialog comes back if it is moved aside."),
                    ("Check disk space", "Stops when there is not enough room."),
                    ("Minimise other windows", "Minimises other windows while the dialog shows."),
                    ("Block the apps while installing", "BlockExecution: the listed apps cannot start during the install."),
                    ("Close-apps countdown (s)", "Seconds before running apps are closed."),
                    ("Custom message in the dialog", "Your own text in the welcome dialog."),
                    ("Processes to close", "Process names without .exe, as PSADT expects them, with the name shown in the dialog. <b>+ Process</b> adds one."),
                    ("Progress and the end of the run", "<b>Show progress</b>, <b>Show a completion message</b> (with its text) and "
                                                        "<b>Prompt for a restart</b> (with a countdown)."),
                ],
            },
        ],
    },
    {
        "title": "Per user",
        "intro": [
            "What every user gets in their own profile: registry values under HKEY_CURRENT_USER, files "
            "in the profile folders, and an installer that only installs per user.",
        ],
        "sections": [
            {
                "shot": "r17_per_user",
                "caption": "Per user at full height.",
                "fields": [
                    ("How it reaches each user", "A package that installs as SYSTEM cannot write into a profile. What is listed here "
                                                 "goes into a small script that Windows runs through Active Setup: for the signed-in user "
                                                 "during the install, for every other user at their next logon, once per version and revision."),
                    ("Key", "The Active Setup key; empty means vendor and name."),
                    ("Remove from each user at uninstall", "At each user's next logon after the uninstall, what was put in the profile is removed."),
                    ("Registry values", "<b>+ Value</b> adds one; <b>Import .reg…</b> takes them from a file exported from a configured profile."),
                    ("Files", "Put files in SupportFiles\\PerUser and add them with <b>+ File</b>; <b>Refresh the file list</b> after copying."),
                    ("Installer for each user", "<b>+ Run the installer for each user</b>, for installers that only install into a profile."),
                ],
                "note": "The step is dimmed when General → Install for is The signed-in user: then the whole package runs as the user.",
            },
        ],
    },
    {
        "title": "Build",
        "intro": [
            "Building writes Release\\PSADT, the detection script and manifest, and the documents. The "
            "toolkit is taken from the cache, the local module or a verified download.",
        ],
        "sections": [
            {
                "shot": "r18_build",
                "caption": "Build before building.",
                "fields": [
                    ("Validation", "Every problem in the package, or <i>No problems found</i>. A problem links to its field."),
                    ("Changelog line", "A line for CHANGELOG.md, e.g. what changed in this build."),
                    ("Build release", "Builds now (Ctrl+B). <b>Build and test</b> builds and then tests."),
                ],
            },
            {
                "shot": "r19_build_done",
                "caption": "After a build: the log and the release.",
                "fields": [
                    ("Build log", "Which toolkit was used and its signature, and every file written: script, config.psd1, "
                                  "detection script, SCCM script, .intunewin, Workspace ONE zip and the documents."),
                    ("UP TO DATE / Changed since the last build", "Whether the release matches the package as it is now."),
                    ("Release", "Package name, folder, PSADT version, template and warnings. <b>Show in Explorer</b> and <b>Test it</b>."),
                    ("The build failed", "<i>Appears when a build fails:</i> the reason and the log."),
                ],
            },
        ],
    },
    {
        "title": "Test",
        "intro": [
            "Run the built package in Windows Sandbox or on this machine and follow the toolkit's log. "
            "Every run is recorded in PACKAGING-REPORT.md.",
        ],
        "sections": [
            {
                "shot": "r20_test",
                "caption": "Test at full height.",
                "fields": [
                    ("How", "<b>Run the steps in a fresh sandbox</b>, or <b>Step by step in one sandbox (session)</b> to try "
                            "the app by hand between steps."),
                    ("Where", "Windows Sandbox, or this machine (it really installs here)."),
                    ("Steps", "The deployment types in order, e.g. install, then uninstall."),
                    ("Deploy mode", "Silent, or a mode with dialogs to see them."),
                    ("Keep the sandbox open", "Look around after the run; close it before the next test."),
                    ("Check for leftovers", "Records what every step changes; an uninstall that leaves something behind fails."),
                    ("Also check", "Uninstall when nothing is installed, install twice, repair, start the app (with a "
                                   "screenshot) and install while the app runs."),
                    ("Install an earlier version first", "Installs a built earlier version, to see this one replace it."),
                    ("Run test", "Starts the run; its log follows below."),
                    ("Runs", "<i>Appears after a test.</i> Every run with its steps, results, logs and what each step changed."),
                    ("Ignored by this package", "<i>Appears after a test.</i> Footprint entries this package does not count as leftovers."),
                    ("Clean up what the uninstall left", "<i>Appears after a test.</i> Post-Uninstall steps for what the uninstall "
                                                         "left behind that belongs to the package."),
                ],
                "warn": "\"This machine\" installs and uninstalls the package on your own computer.",
            },
        ],
    },
    {
        "title": "Documentation",
        "intro": [
            "What the next packager needs: quirks, decisions, test results and a handover for the next "
            "version. NOTES.md is carried into every new version.",
        ],
        "sections": [
            {
                "shot": "r21_documentation",
                "caption": "Documentation: NOTES.md, the folder and the changelog.",
                "fields": [
                    ("NOTES.md", "Markdown on the left, the result on the right, saved as you type. It starts with the "
                                 "sections Overview, Prerequisites, Installer quirks, Known issues, Test results and Handover to next version."),
                    ("Documentation folder", "CHANGELOG.md, NOTES.md, PACKAGING-REPORT.md and README-DEPLOY.md, plus "
                                             "screenshots and other files you put there. The generated ones are written at every build."),
                    ("Changelog", "The entries of CHANGELOG.md: version, revision, date and packager."),
                ],
            },
        ],
    },
    {
        "title": "Publish",
        "intro": ["Hand the built package to the deployment tools. Build first; publishing uses what is in Release\\."],
        "sections": [
            {
                "shot": "r22b_publish_values",
                "caption": "Publish with Configuration Manager, Intune (values open) and Workspace ONE.",
                "fields": [
                    ("Ready to publish", "A checklist: no errors or warnings, a detection rule, a current build, a sandbox "
                                         "test that installed and uninstalled cleanly, detection confirmed by a test, and notes "
                                         "in NOTES.md. Each open item links to where it is settled. A reminder, not a gate."),
                    ("Configuration Manager", "<b>Dry run (WhatIf)</b> shows what Publish-SCCM.ps1 would do; <b>Publish</b> copies the "
                                              "content, creates the application and distributes it; <b>Show script</b>. Needs the "
                                              "ConfigMgr console on this computer."),
                    ("Intune", "The .intunewin file and <b>Show in Explorer</b>. <b>Values for the admin center</b> lists every field "
                               "of the Win32 app with <b>Copy</b> buttons (<b>Copy all</b> for everything). You upload it in the Intune admin center."),
                    ("Workspace ONE", "The zip and detection script to upload in the UEM console, with the values for each field."),
                ],
                "note": "A deployment tool that is switched off in Settings → Publishing is hidden here and skipped at build.",
            },
        ],
    },
    {
        "title": "Settings",
        "intro": [
            "Settings has six tabs. Yours are kept in settings.toml in your profile; the company's in "
            ".adtwrap\\company.toml in the company folder, saved as each field is left. Passwords and tokens are never stored there.",
        ],
        "sections": [
            {
                "heading": "App",
                "shot": "r30_settings_app",
                "caption": "Settings → App.",
                "fields": [
                    ("Theme", "System, Light or Dark."),
                    ("Open the last package again", "On start, reopens the package that was open on the step it was on."),
                    ("New packages: Author, Language", "Your defaults for packages you create; a template that sets them wins."),
                    ("Package naming: Pattern", "How package names are built, e.g. {vendor}_{name}_{version}_{arch}_{lang}_{rev}, with an example."),
                ],
            },
            {
                "heading": "Company",
                "shot": "r31_settings_company",
                "caption": "Settings → Company.",
                "fields": [
                    ("Companies", "Every registered company with its root folder; <b>Remove</b> forgets one (its folder is left alone), "
                                  "<b>Find companies in a folder…</b> adds those a colleague has set up and "
                                  "<b>Create a new company…</b> sets one up. Without write access to a company's "
                                  ".adtwrap folder its settings and templates are read-only here."),
                    ("Footprint ignore list", "Patterns a test does not count as leftovers for any package of this company, "
                                              "e.g. registry:HKLM\\SOFTWARE\\Microsoft\\Windows Defender\\*. <b>+ Pattern</b> adds one."),
                ],
            },
            {
                "heading": "Test and sandbox",
                "shot": "r34_settings_test",
                "caption": "Settings → Test and sandbox.",
                "fields": [
                    ("Test defaults", "What the Test step and Build and test start with: where, steps, deploy mode, leftover check, "
                                      "keep open and the extra checks, including <b>A new logon gets the per-user part</b>."),
                    ("Work folder", "Where test runs are prepared; a local folder outside AppData."),
                    ("Memory (MB)", "Memory for Windows Sandbox (default 8192)."),
                    ("Network access", "Off by default, so a test proves the package needs nothing from the network."),
                    ("Turn off Smart App Control in Windows Sandbox", "Avoids a two-minute wait per unsigned MSI; only the sandbox is changed."),
                ],
            },
            {
                "heading": "Toolkit",
                "shot": "r35_settings_toolkit",
                "caption": "Settings → Toolkit.",
                "fields": [
                    ("Source", "<b>Auto</b> (cache, local module, then verified download), <b>Local module only (offline)</b> or <b>Verified download</b>."),
                    ("Default version", "The PSADT version new builds use. <b>Fetch the default version now</b> fills the cache."),
                    ("PSADT cache", "Where verified toolkit versions are kept."),
                ],
            },
            {
                "heading": "Publishing",
                "shot": "r36_settings_publishing",
                "caption": "Settings → Publishing.",
                "fields": [
                    ("Deployment tools", "Switch Microsoft Intune, Configuration Manager (SCCM) and Workspace ONE on or off. "
                                         "With all three off the Publish step is hidden."),
                    ("Intune", "Tenant ID and app registration."),
                    ("Configuration Manager", "Site server, site code, content source share and distribution point groups."),
                    ("Code signing", "Signs the generated scripts: <b>Not signed</b>, <b>Certificate thumbprint</b>, <b>PFX file</b> "
                                     "(its password is asked for, never stored) or Azure Trusted Signing (not yet), with a timestamp server."),
                ],
            },
        ],
    },
    {
        "title": "Templates",
        "intro": [
            "A template is a company standard for packages: PSADT settings, config.psd1 values, standard "
            "steps and branding. Templates live in .adtwrap\\templates, one folder each, so they travel with the company folder.",
        ],
        "sections": [
            {
                "shot": "r32_settings_templates",
                "caption": "Settings → Templates before the first template.",
                "fields": [
                    ("+ Empty", "A new template with nothing set."),
                    ("+ Copy", "A copy of the selected template."),
                    ("+ From the open package", "A template with the open package's settings."),
                ],
            },
            {
                "heading": "The template editor",
                "shot": "r33_template_editor",
                "caption": "The template editor for contoso-standard with all its sections.",
                "fields": [
                    ("Header", "<b>Description</b>, <b>Default for new packages</b>, and <b>Rename</b>, <b>Show folder</b> and <b>Delete…</b>."),
                    ("General", "Author, language, script version and the Active Setup key prefix for new packages."),
                    ("Deployment", "Deploy mode, Install for (new packages), administrator rights, 3010, exit codes, "
                                   "OOBE and session detection, Terminal Server mode and Mount WIM."),
                    ("Behaviour", "Every setting of the Behaviour step, and processes every package closes."),
                    ("Company Portal", "Information URL and categories."),
                    ("Toolkit config (config.psd1)", "Section, key and value; the toolkit's own keys, defaults and comments are offered as you type."),
                    ("Standard steps", "Pre and Post steps for Install, Uninstall and Repair: from a snippet, a line of PowerShell "
                                       "(<b>+ PowerShell step</b>) or the open package (<b>Take from the open package</b>)."),
                    ("Branding", "CompanyName in the dialogs, the Fluent accent colour, logo, dark-mode logo and Classic banner."),
                    ("Files", "Anything else in the template folder is laid over Release\\PSADT at build. <b>Customise the "
                              "script…</b> gives the template its own Invoke-AppDeployToolkit.ps1 skeleton."),
                ],
            },
            {
                "heading": "How a template reaches a package",
                "bullets": [
                    "Every field shows what applies when it is not set, e.g. <i>Not set (new: Auto)</i>.",
                    "Choosing a template in General copies its settings, config.psd1 values and steps into the package, "
                    "after a list of what changes; Ctrl+Z takes it back.",
                    "The package then stands on its own: a later change to the template reaches it only with <b>Apply again</b>.",
                    "Branding and template files are read at every build, so a new logo reaches every package at its next build.",
                    "Install for and the Active Setup prefix are only set on new packages. Testing is never part of a template.",
                ],
            },
        ],
    },
    {
        "title": "Files on disk",
        "intro": ["Everything adtwrap keeps is a plain file in the company folder, so it can be backed up, shared and versioned."],
        "sections": [
            {
                "heading": "A package version",
                "text": ["<font face='Courier' size='8.5'>"
                         "&lt;company&gt;\\Igor Pavlov\\7-Zip\\24.09\\<br/>"
                         "+-- Documentation\\  NOTES.md, CHANGELOG.md, PACKAGING-REPORT.md, README-DEPLOY.md, screenshots\\<br/>"
                         "+-- Project\\  adtwrap.toml, Files\\, SupportFiles\\, Assets\\<br/>"
                         "+-- Release\\  PSADT\\, Detection\\, Intune\\, SCCM\\, WorkspaceONE\\</font>"],
                "fields": [
                    ("adtwrap.toml", "Every setting of the package. The window edits it; it can be read and compared like any text file."),
                    ("Release\\PSADT", "The PSADT package: Invoke-AppDeployToolkit.exe and .ps1, the toolkit module, Config, Strings, Assets and Files."),
                    ("Release\\Detection", "The detection script and the manifest."),
                    ("Release\\Intune", "The .intunewin file (while Intune is on)."),
                    ("Release\\SCCM", "Publish-SCCM.ps1 (while Configuration Manager is on)."),
                    ("Release\\WorkspaceONE", "The zip and its detection script (while Workspace ONE is on)."),
                    ("published.json", "In Documentation\\: which versions were published, shown in the Packages view."),
                ],
            },
            {
                "heading": "The company folder",
                "fields": [
                    (".adtwrap\\company.toml", "The company's publishing, signing and default settings."),
                    (".adtwrap\\templates\\&lt;name&gt;", "One folder per template: template.toml, branding\\, an optional script skeleton and files to lay over the release."),
                    (".adtwrap\\footprint-ignore.txt", "The company's footprint ignore list."),
                    ("Index", "The package index the Packages view reads; <b>Rescan</b> rebuilds it from the folders."),
                ],
            },
            {
                "heading": "Your own files",
                "fields": [
                    ("%APPDATA%\\adtwrap\\settings.toml", "Your settings: companies, theme, test defaults, toolkit and paths."),
                    ("%APPDATA%\\adtwrap\\recent.toml", "The open package and the step each package was left on."),
                    ("%LOCALAPPDATA%\\adtwrap-cache", "Verified PSADT versions, checked against their recorded hashes at every build."),
                    ("%USERPROFILE%\\.adtwrap\\sandbox", "Where Windows Sandbox runs are prepared."),
                ],
            },
        ],
    },
    {
        "title": "Keyboard, mouse and drag and drop",
        "sections": [
            {
                "heading": "Keyboard shortcuts",
                "fields": [
                    ("Ctrl+N", "New package"),
                    ("Ctrl+O", "Search the company's packages"),
                    ("Ctrl+B", "Build"),
                    ("Ctrl+Shift+B", "Build and test"),
                    ("Ctrl+T", "Test"),
                    ("Ctrl+1 … Ctrl+9", "Go to step 1 to 9"),
                    ("Ctrl+PgUp / Ctrl+PgDn", "Previous / next step"),
                    ("Ctrl+Z", "Undo a change to the open package"),
                    ("Ctrl+Shift+Z or Ctrl+Y", "Redo"),
                ],
                "note": "Inside a text field or the script editor the keys stay the field's own.",
            },
            {
                "heading": "Dropping files on the window",
                "fields": [
                    ("An installer", "For an app that already has packages: a new version of it; otherwise a new package. With a "
                                     "package open it can also be imported into it."),
                    ("A .reg file", "Imports its settings as registry steps."),
                    ("A .png or .ico", "Becomes the package icon."),
                ],
            },
            {
                "heading": "Right-click",
                "bullets": [
                    "In the package tree: the vendor and version menus (chapter 3).",
                    "On the open package in the title bar: more for the package.",
                    "On the step rail: commands for the steps.",
                ],
            },
        ],
    },
    {
        "title": "The command line",
        "intro": [
            "adtwrap.exe does everything the window does that does not need a screen. Every command "
            "takes <font face='Courier'>--settings &lt;dir&gt;</font>, <font face='Courier'>-c/--company &lt;name&gt;</font> "
            "and <font face='Courier'>--sandbox-memory &lt;MB&gt;</font>; project arguments default to the current folder.",
        ],
        "sections": [
            {
                "commands": [
                    ("company add / list / use / remove", "Register, list, activate or forget a company. remove leaves the folder alone."),
                    ("new [--from file] [--vendor --name --app-version --arch --lang --template]", "Create a package from an installer and/or typed values."),
                    ("import &lt;installer&gt; [project]", "Read an installer into an existing project."),
                    ("inspect &lt;installer&gt;", "Show what adtwrap reads from an installer."),
                    ("validate [project] [--strict]", "Check a project; non-zero on errors (on warnings too with --strict)."),
                    ("build [project] [--psadt-version] [--source] [--note]", "Build Release\\; --note adds a changelog line."),
                    ("test [project] [--place sandbox|local] [--steps] [--previous] [--check] [--apply-findings] [--network] [--keep-open] [--no-footprint]", "Run the built package."),
                    ("new-version &lt;project&gt; &lt;version&gt; [--from file]", "Start a new version from the previous one."),
                    ("sandbox start / step / changes / update / connect / status / end", "One sandbox that stays open between steps."),
                    ("cleanup [project] [--apply]", "Post-Uninstall steps for what the last uninstall left behind."),
                    ("footprint &lt;file.tsv&gt; [--judge] [--builtin]", "What a sandbox difference file leaves after the ignore lists."),
                    ("index [filter] [--rescan]", "List the company's packages."),
                    ("catalog list [filter] / catalog show &lt;name&gt;", "The PSADT command catalog."),
                    ("psadt", "PSAppDeployToolkit versions available locally."),
                    ("features [--intune on|off] [--sccm on|off] [--workspaceone on|off]", "Turn the deployment tools on or off."),
                ],
            },
        ],
    },
]

GLOSSARY = [
    ("PSADT", "PSAppDeployToolkit v4, the PowerShell framework adtwrap packages are built on."),
    ("Active Setup", "A Windows mechanism that runs a command once per user at logon; used for per-user settings."),
    ("Deferral", "The user's choice to postpone an install, a limited number of times."),
    ("Detection rule", "A check (MSI product, registry, file or script) that tells the deployment tool the app is installed."),
    ("Footprint", "What a test step changed: files, registry, services, scheduled tasks, firewall rules, environment."),
    (".intunewin", "The packaged format Intune expects for a Win32 app."),
    ("Leftover", "Something still on the machine after an uninstall that was not there before the install."),
    ("Monaco", "The code editor used for PowerShell in the window."),
    ("Product code", "The GUID that identifies one MSI product version."),
    ("Upgrade code", "The GUID shared by all versions of an MSI product."),
    ("SuppressRebootPassThru", "Reports a pending restart (3010) as success."),
    ("Windows Sandbox", "A throwaway Windows desktop where adtwrap runs tests without touching your computer."),
]

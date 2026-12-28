"""The tutorial's text. Screenshot names refer to the PNGs manual_agent.py saves."""

TITLE = "adtwrap Tutorial"
SUBTITLE = "Packaging 7-Zip for Intune, step by step"

INTRO = [
    "adtwrap is a Windows desktop application (with a matching command line) that wraps MSI, "
    "MSIX and EXE installers in PSAppDeployToolkit (PSADT) v4 packages. It reads the installer, fills "
    "in the install and uninstall steps, the processes to close and a detection rule, writes the "
    "PSADT script and documentation, tests the result in Windows Sandbox and prepares the files "
    "your deployment tool needs.",
    "This tutorial follows one packaging job from start to finish. Every screenshot was taken "
    "automatically from a real adtwrap window, run in an isolated sandbox with a fictional company. "
    "Follow along in your own copy of adtwrap: the screens will look the same.",
]

SCENARIO = {
    "text": [
        "<b>Maria Lindqvist</b> is a packaging engineer at <b>Contoso Ltd.</b>, a fictional "
        "company with 4,000 managed Windows computers. The service desk has asked for "
        "<b>7-Zip 24.09</b> to be available in the Company Portal. Contoso deploys apps with "
        "Microsoft Intune, and every app must be a PSADT package that installs silently, can be "
        "detected reliably and leaves nothing behind when it is removed.",
        "Maria has downloaded the vendor's MSI, <font face='Courier'>7z2409-x64.msi</font>. "
        "Her goal for the afternoon: a tested, documented package and an "
        "<font face='Courier'>.intunewin</font> file ready to upload.",
    ],
    "facts": [
        ("Company", "Contoso Ltd. (fictional)"),
        ("Packager", "Maria Lindqvist, IT Packaging"),
        ("Application", "7-Zip 24.09 by Igor Pavlov, 64-bit, English"),
        ("Installer", "7z2409-x64.msi (Windows Installer)"),
        ("Target", "Microsoft Intune, Win32 app, installed for the whole computer"),
        ("Toolkit", "PSAppDeployToolkit 4.1.8"),
    ],
}

PREREQUISITES = [
    "Windows 10 or 11 with adtwrap installed (MSI or portable zip).",
    "A company folder: a local or shared folder where all packages of the company are kept. "
    "Contoso uses one folder per company; adtwrap keeps Vendor\\App\\Version below it.",
    "The installer you want to package, here the 7-Zip MSI.",
    "For testing: the Windows Sandbox feature turned on (Windows Pro, Enterprise or Education).",
    "PSAppDeployToolkit is taken from the installed module, or downloaded once from its GitHub "
    "release and verified. After that, builds work offline.",
]

CHAPTERS = [
    {
        "title": "The start page",
        "intro": [
            "When adtwrap opens it shows the start page: the company's packages on the left and "
            "the details of the selected version on the right. The company box in the title bar "
            "switches between companies if you package for more than one.",
        ],
        "sections": [
            {
                "shot": "01_start",
                "caption": "The start page with Contoso Ltd. selected and one vendor in the package tree.",
            },
            {
                "heading": "Register the company once",
                "text": ["The first time, adtwrap asks for a company. Maria registers Contoso:"],
                "steps": [
                    "Click <b>Create a new company…</b> on the welcome page (or Settings → Company → <b>Create a new company…</b>).",
                    "Type the name, <i>Contoso Ltd</i>, and choose the company folder.",
                    "Click <b>Create company</b>. The company becomes the active one and its packages are listed.",
                ],
                "note": "Joining a company a colleague has already set up? Use <b>Find companies in a folder…</b> "
                        "instead: it adds the company with its settings and templates and creates nothing.",
                "tip": "The filter chips under the search box (Not built, Test not passed, Has warnings, "
                       "Changed 7 days, Mine) narrow the tree. Ctrl+O jumps to the search box.",
            },
        ],
    },
    {
        "title": "Creating the package",
        "intro": [
            "A package starts from the installer. adtwrap reads it, proposes vendor, name, version, "
            "architecture and the folder the package will live in, and fills in the install and "
            "uninstall steps, the processes to close and a detection rule.",
        ],
        "sections": [
            {
                "heading": "The New package dialog",
                "steps": [
                    "Click <b>New package…</b> in the title bar (Ctrl+N), or simply drop the MSI on the window.",
                    "Click <b>Choose installer…</b> and pick <font face='Courier'>7z2409-x64.msi</font>. "
                    "Vendor <i>Igor Pavlov</i>, Application <i>7-Zip</i> and Version <i>24.09</i> are read from the MSI.",
                    "Check Architecture (x64), Language (EN) and Template. Leave <b>Install for</b> on "
                    "<i>The computer (SYSTEM)</i> for a normal machine-wide app.",
                    "The folder preview shows where Documentation\\, Project\\ and Release\\ will be created. "
                    "Click <b>Create package</b>.",
                ],
                "shot": "02_new_package",
                "caption": "The New package dialog before an installer is chosen.",
                "tip": "<b>From WinGet…</b> in the same dialog finds the app in the winget source instead and "
                       "downloads its installer, checking its SHA-256 against the manifest.",
            },
            {
                "heading": "Find and open the package",
                "text": [
                    "The new version appears in the tree under Igor Pavlov → 7-Zip → 24.09. Selecting it "
                    "shows its status (Not built, rev 01, Not tested), its folders and the handover notes.",
                ],
                "shot": "03_package_selected",
                "caption": "7-Zip 24.09 selected in the tree. Open package starts editing.",
                "steps": ["Type <i>7-Zip</i> in the search box and click version <b>24.09</b>.",
                          "Click <b>Open package</b>."],
                "note": "Only one window can edit a package at a time. If a colleague has it open you can "
                        "open it read-only or take over the lock.",
            },
        ],
    },
    {
        "title": "The editor and the General step",
        "intro": [
            "An open package has three areas: the <b>step rail</b> on the left with eleven numbered "
            "steps in four groups (Package, Logic, Users, Ship), the <b>step panel</b> in the middle, "
            "and the <b>live preview</b> on the right showing the generated "
            "<font face='Courier'>Invoke-AppDeployToolkit.ps1</font>, detection script, "
            "config.psd1, strings.psd1 and README-DEPLOY.md. Lines the current step writes are "
            "highlighted in the preview.",
            "The dot after each step shows its state: green for no problems, amber for warnings, "
            "red for errors. The status bar counts errors and warnings; click them to jump to the field.",
        ],
        "sections": [
            {
                "shot": "04_general",
                "caption": "General: template, icon and application details, with the live script preview.",
            },
            {
                "heading": "What Maria checks in General",
                "bullets": [
                    "<b>Template</b>: the company standard the package follows. <i>Apply again</i> picks up "
                    "later template changes; <i>Save as template…</i> turns this package into one.",
                    "<b>Icon</b>: taken from the installer. <i>Change…</i> accepts a PNG or the icon of an EXE or MSI.",
                    "<b>Vendor, Name, Version, Architecture, Language, Revision</b>: these make up the "
                    "package name, e.g. <font face='Courier'>Igor_Pavlov_7-Zip_24.09_x64_EN_01</font>.",
                    "<b>Description</b> and, further down, the deployment settings (deploy mode, Install for, "
                    "administrator rights, exit codes).",
                ],
                "tip": "Ctrl+1 to Ctrl+9 jump to steps 1 to 9; Ctrl+PgUp / Ctrl+PgDn move to the previous "
                       "or next step. Ctrl+Z undoes any change to the package.",
            },
        ],
    },
    {
        "title": "Source: the installer and its files",
        "intro": [
            "Source lists what the package carries. The installer is copied into the package's "
            "Files folder; anything else the install needs goes in SupportFiles.",
        ],
        "sections": [
            {
                "shot": "05_source",
                "caption": "Source shows the MSI, its product and upgrade codes, its SHA-256 and the shortcuts it creates.",
                "bullets": [
                    "<b>Import installer…</b> reads a different installer into the same package.",
                    "<b>Open Files folder</b> / <b>Open SupportFiles folder</b> open them in Explorer, "
                    "e.g. to add a transform or a configuration file.",
                    "The <b>Installer</b> box shows what adtwrap read: framework, product code, "
                    "upgrade code, product version, who signed it (7-Zip's MSI is not signed, so that row "
                    "is missing) and the file's hash for the record.",
                    "<b>Import installer as variant…</b> adds an installer for another architecture or "
                    "language to the same package. 7-Zip 24.09 for Contoso is x64 only, so Maria needs none.",
                ],
            },
        ],
    },
    {
        "title": "Actions: what the script does",
        "intro": [
            "Each deployment type (Install, Uninstall and Repair) runs its Pre, Main and Post "
            "steps in order. For an MSI adtwrap has already put <b>Start-ADTMsiProcess</b> in Main "
            "for each type; the number on each tab counts its steps.",
        ],
        "sections": [
            {
                "shot": "06_actions",
                "caption": "The Install deployment type with the MSI install in Main.",
                "steps": [
                    "Pick a deployment type: <b>Install</b>, <b>Uninstall</b> or <b>Repair</b>.",
                    "Click a step to edit its parameters; the matching lines are marked in the preview.",
                    "Use <b>+ Step</b> in Pre, Main or Post to add a PSADT command, or <b>Insert snippet…</b> "
                    "for ready-made steps: files, registry, configuration files, file types, services and "
                    "drivers, licences and stubborn uninstalls.",
                    "Opened, the MSI step also shows the MSI's own properties, transforms, patches and log name.",
                    "<b>Import .reg…</b> turns exported registry settings into steps, e.g. to switch "
                    "off 7-Zip's shell integration options company-wide.",
                ],
                "tip": "Values are written single-quoted in the script, so nothing in them is expanded. "
                       "Validation warns when a value contains a $variable.",
                "note": "7-Zip needs nothing else on the computer, so its <b>Prerequisites</b> lane above "
                        "Pre stays empty. An app that needs the Visual C++ runtime, .NET or WebView2 gets "
                        "it there with <b>Add prerequisite…</b> and an offline installer: the package "
                        "installs it first wherever it is missing, and never removes it. For those three, "
                        "adtwrap fills in the silent arguments and the rules that find them.",
            },
        ],
    },
    {
        "title": "Detection: how Intune knows it is installed",
        "intro": [
            "All detection rules must match for the app to count as installed. They are written "
            "to Release\\Detection as a script and into the manifest, and they are what Intune's "
            "custom detection script runs.",
        ],
        "sections": [
            {
                "shot": "07_detection",
                "caption": "An MSI product rule, filled in from the installer.",
                "text": [
                    "For 7-Zip adtwrap proposed an <b>MSI product</b> rule: the product code with "
                    "version <i>24.09.00.0</i> and operator <i>greater than or equal to</i>. Maria keeps "
                    "it. Other rule types are added with <b>+ MSI</b>, <b>+ Registry</b>, <b>+ File</b> "
                    "and <b>+ Script</b>.",
                ],
                "note": "For EXE installers the first rule is a placeholder. After a test run, Detection "
                        "offers what the install really added (the uninstall entry and the main "
                        "program's file version) under \"Use what the test found\".",
            },
        ],
    },
    {
        "title": "Upgrade: removing earlier versions",
        "intro": [
            "Upgrade rules remove earlier versions before the install, after the welcome dialog "
            "has closed the application. They run in Pre-Install with Uninstall-ADTApplication.",
        ],
        "sections": [
            {
                "shot": "08_upgrade",
                "caption": "A rule that removes any 7-Zip MSI older than 24.09.",
                "bullets": [
                    "<b>+ Older versions of this app</b> adds the rule Maria needs: display name "
                    "<i>7-Zip</i>, match <i>contains</i>, installed by <i>MSI</i>, only versions older than <i>24.09</i>.",
                    "<b>+ By name</b> and <b>+ Product code</b> add rules for other products, such as a "
                    "competing archiver Contoso wants gone.",
                    "For EXE uninstallers, <b>EXE uninstaller arguments</b> holds the silent switches.",
                    "<b>Check on this computer</b> lists what each rule would match here and whether the "
                    "toolkit would remove it. Nothing is removed.",
                ],
                "tip": "Test an upgrade with Test → Install an earlier version first, or on the command "
                       "line with <font face='Courier'>adtwrap test --previous 23.01</font>.",
            },
        ],
    },
    {
        "title": "Behaviour: what the user sees",
        "intro": [
            "Behaviour sets the welcome dialog, deferrals, progress and the end of the run. Silent "
            "deployments skip the dialogs, so these matter for interactive installs from the Company Portal.",
        ],
        "sections": [
            {
                "shot": "09_behaviour",
                "caption": "Welcome dialog, deferral settings and the processes to close.",
                "bullets": [
                    "<b>Show the welcome dialog</b> asks before installing and closes the apps in the list.",
                    "<b>Allow deferral</b> lets the user postpone; Contoso allows <i>3</i> deferrals.",
                    "<b>Countdown</b>: 60 seconds before running apps are closed.",
                    "<b>Wait for a pending restart</b> holds the install back with exit code 1618 while "
                    "Windows waits for a restart, so Intune tries again later.",
                    "<b>Processes to close</b>: 7z, 7zFM and 7zG were found in the MSI. Names go "
                    "without .exe, as PSADT expects them; <i>Shown as</i> is the friendly name in the dialog.",
                ],
            },
        ],
    },
    {
        "title": "Per user: settings in every profile",
        "intro": [
            "A package that installs as SYSTEM cannot write into a user's profile. What is listed "
            "in Per user goes into a small script that Windows runs through Active Setup once per "
            "user, at their next logon.",
        ],
        "sections": [
            {
                "shot": "10_per_user",
                "caption": "Per user: Active Setup key, registry values and files for each profile.",
                "bullets": [
                    "<b>Registry values</b>: add HKEY_CURRENT_USER values one by one or import a .reg "
                    "exported from a configured profile.",
                    "<b>Files</b>: put them in SupportFiles\\PerUser and add them here.",
                    "<b>Remove from each user at uninstall</b> cleans the profiles at the next logon after the uninstall.",
                ],
                "note": "7-Zip needs nothing per user, so Maria leaves this step empty. The step is "
                        "dimmed for packages that install as the signed-in user.",
            },
        ],
    },
    {
        "title": "Build: making the release",
        "intro": [
            "Building writes Release\\PSADT, the detection script and manifest, the documents and, "
            "for each deployment tool that is switched on, its output. Validation runs first and "
            "lists anything to fix.",
        ],
        "sections": [
            {
                "shot": "11_build",
                "caption": "The Build step before building: validation found no problems.",
            },
            {
                "heading": "Build the package",
                "steps": [
                    "Optionally type a <b>Changelog line</b>, e.g. <i>First Contoso release</i>.",
                    "Click <b>Build</b> (or <b>Build</b> in the title bar, Ctrl+B).",
                    "Read the log in the pane on the right, which shows it as the build runs: toolkit source "
                    "and signature, script and config written, detection script and manifest, SCCM script, "
                    "the .intunewin and the documents.",
                ],
                "shot": "12_build_done",
                "caption": "A finished build: the release on the left, the build's log in the pane beside it.",
                "tip": "<b>Build and test</b> (Ctrl+Shift+B) builds and then starts a test with the choices on the Test step.",
            },
            {
                "heading": "What the next build changes",
                "text": [
                    "Change something after a build and the pane's <b>Changes</b> tab shows what the next build "
                    "would change in the release, file by file and line by line with the changed words marked, "
                    "so you see exactly what a fix does before you build it.",
                ],
            },
        ],
    },
    {
        "title": "Test: proving it in Windows Sandbox",
        "intro": [
            "A test run starts a fresh Windows Sandbox, maps the release read-only and runs the "
            "steps as SYSTEM, as a real deployment does. Every run is recorded in PACKAGING-REPORT.md.",
        ],
        "sections": [
            {
                "shot": "13_test",
                "caption": "Test settings: Windows Sandbox, install then uninstall, silent, with leftover checks.",
                "steps": [
                    "Keep <b>Where</b> on <i>Windows Sandbox</i> and <b>Steps</b> on <i>Install, then uninstall</i>.",
                    "Leave <b>Check for leftovers</b> on: an uninstall that leaves files, registry "
                    "entries, services or tasks behind fails.",
                    "Add scenarios under <b>Also check</b> if needed: uninstall when nothing is installed, "
                    "install twice, repair, start the app, install while the app runs.",
                    "Click <b>Run test</b>. The pane on the right follows it under <b>Log</b>: the run's steps "
                    "as a timeline, then the toolkit's log.",
                    "Afterwards the pane shows the run under <b>Run details</b>. A failed step's exit code is a "
                    "button: click it for what the code means. The run's logs are zipped to Documentation\\test-logs.",
                ],
                "warn": "\"On this machine\" really installs the package on your computer. Use Windows Sandbox unless you mean to.",
            },
        ],
    },
    {
        "title": "Documentation: the handover",
        "intro": [
            "NOTES.md is for the next packager: quirks, decisions, test results and a handover "
            "for the next version. It is carried into every new version of the package.",
        ],
        "sections": [
            {
                "shot": "14_documentation",
                "caption": "NOTES.md with its sections, and the generated documents.",
                "text": [
                    "Maria writes two lines under <i>Installer quirks</i> (\"MSI installs silently; no "
                    "reboot\") and under <i>Handover</i> (\"Next version: check that the shell "
                    "extension options still apply\"). The editor saves as she types.",
                    "The Documentation folder also holds CHANGELOG.md, PACKAGING-REPORT.md and "
                    "README-DEPLOY.md, which are written again at every build.",
                ],
            },
        ],
    },
    {
        "title": "Publish: handing it to Intune",
        "intro": [
            "Publish hands the build to the deployment tools. It uses what is in Release\\, so build "
            "first. The step opens with a <b>Ready to publish</b> checklist: a reminder, not a gate.",
        ],
        "sections": [
            {
                "shot": "15_publish",
                "caption": "The checklist with two items still open (the sandbox test and a detection confirmed by it), "
                           "then review and approval, requirements and the deployment tools.",
                "steps": [
                    "Work through the open checklist items; each has a link to the step that settles it.",
                    "Have a colleague review the build: under <b>Review and approval</b> they note what they "
                    "checked and click <b>Approve as …</b>. The approval is for this build only, and the "
                    "packaging report records it. A company can require one, signed by a reviewer on its list.",
                    "On the <b>Intune</b> tab, click <b>Publish to Intune</b> once the tenant and app registration "
                    "are set in Settings → Publishing: adtwrap uploads exactly what was built and supersedes the "
                    "previous version it published.",
                    "Or add it by hand: <b>Make upload files</b> checks the build and makes "
                    "<font face='Courier'>Igor_Pavlov_7-Zip_24.09_x64_EN_01.intunewin</font> and the detection "
                    "script in a folder of your own, and the pane's "
                    "<b>Preview</b> has every field to copy into the Win32 app, each with <b>Copy</b>.",
                    "Assign the app to the pilot group in the Intune admin center and you are done.",
                ],
                "note": "Requirements, dependencies and each tool's delivery settings (run time, restart, "
                        "supersedence) are set on the same step. Each tool in use has a tab of its own. "
                        "Configuration Manager's has the console folder, the distribution point groups, the "
                        "deployments to collections, a Dry run (WhatIf) and Publish, which need the ConfigMgr "
                        "console on the same computer. For Workspace ONE, <b>Make upload files</b> makes a "
                        "checked zip and detection script to upload in the UEM console.",
            },
        ],
    },
    {
        "title": "Settings and company templates",
        "intro": [
            "Settings (the gear button at the right of the title bar) has six tabs. Your own preferences are stored in your "
            "settings.toml; everything about the company is in the company folder, so colleagues share it.",
        ],
        "sections": [
            {
                "heading": "App and Company",
                "shot": "16_settings",
                "caption": "App: theme, start-up, defaults for new packages and the naming pattern.",
                "bullets": [
                    "<b>App</b>: theme, whether the last package reopens on start, your author name and "
                    "language for new packages, and the package naming pattern.",
                    "<b>Company</b>: the registered companies and the footprint ignore list, i.e. what "
                    "a test should not count as a leftover for this company.",
                ],
            },
            {
                "shot": "17_settings_company",
                "caption": "Company: Contoso Ltd. is active; its settings live in .adtwrap\\company.toml.",
            },
            {
                "heading": "Templates: Contoso's packaging standard",
                "text": [
                    "A template is a company standard for packages: PSADT settings, config.psd1 values, "
                    "standard Pre and Post steps and branding. Maria creates <i>contoso-standard</i> so "
                    "every new package starts with the same author, deploy mode and dialogs.",
                ],
                "steps": [
                    "Open Settings → <b>Templates</b>.",
                    "Type a name, <i>contoso-standard</i>, and click <b>+ Empty</b> (or <b>+ From the "
                    "open package</b> to start from 7-Zip's settings).",
                    "Fill in what the standard should set. Every field shows what applies when it is left unset.",
                    "Turn on <b>Default for new packages</b> so new packages start with it.",
                ],
                "shot": "18_template_editor",
                "caption": "The template editor: general and deployment defaults of contoso-standard.",
                "tip": "A package copies the template's settings when the template is chosen and then stands on "
                       "its own. Branding and template files are read at every build, so a new logo reaches "
                       "every package at its next build.",
            },
            {
                "heading": "Test and sandbox, Toolkit, Publishing",
                "shot": "19_settings_test_and_sandbox",
                "caption": "Test defaults and Windows Sandbox options: work folder, memory and network.",
                "bullets": [
                    "<b>Test and sandbox</b>: what the Test step starts with, the sandbox work folder "
                    "(outside AppData), memory, network access and Smart App Control.",
                    "<b>Toolkit</b>: where PSADT comes from (cache, local module, then verified download), "
                    "the default version and the cache folder.",
                    "<b>Publishing</b>: switch Intune, Configuration Manager and Workspace ONE on or off, "
                    "their tenant and site settings, whether publishing waits for a signed approval "
                    "and who may give it (<b>Review</b>), and code signing for generated scripts. "
                    "The first time you sign a build or use Configuration Manager, Windows asks you to confirm "
                    "the company's servers and certificate.",
                ],
            },
            {
                "shot": "20_settings_publishing",
                "caption": "Publishing: deployment tools, Intune and ConfigMgr settings, review and code signing.",
            },
        ],
    },
    {
        "title": "Troubleshooting and tips",
        "sections": [
            {
                "heading": "Common situations",
                "bullets": [
                    "<b>A step's dot is red.</b> Click the error count in the status bar; it jumps to the field.",
                    "<b>The preview says the toolkit is not in the cache.</b> Click <i>Fetch the toolkit "
                    "now</i>, or build once. Later builds are offline.",
                    "<b>The test fails with leftovers.</b> Test offers \"Clean up what the uninstall left\": "
                    "Post-Uninstall steps for what belongs to the package. Windows noise can be ignored "
                    "for the package or the whole company.",
                    "<b>An unsigned MSI waits two minutes in the sandbox.</b> Turn off Smart App Control in "
                    "Windows Sandbox under Settings → Test and sandbox.",
                    "<b>A test step fails with an exit code.</b> Click the code on the Test step for what it "
                    "means; the toolkit's and Windows Installer's logs are in Documentation\\test-logs.",
                    "<b>The package is read-only.</b> Someone else holds the lock. Ask them to close it, or take over the lock.",
                    "<b>Next version arrives.</b> Right-click the version in the tree → <i>New version from "
                    "this…</i>. Actions, detection, upgrade rules and NOTES.md are carried over.",
                ],
            },
            {
                "heading": "Keyboard shortcuts",
                "bullets": [
                    "Ctrl+N new package · Ctrl+O search packages",
                    "Ctrl+B build · Ctrl+Shift+B build and test · Ctrl+T test",
                    "Ctrl+1 … Ctrl+9 go to a step · Ctrl+PgUp / Ctrl+PgDn previous / next step",
                    "Ctrl+Z undo · Ctrl+Shift+Z or Ctrl+Y redo",
                ],
            },
            {
                "heading": "The same job from the command line",
                "text": [
                    "<font face='Courier' size='8.5'>adtwrap company add --create \"Contoso Ltd\" D:\\Packaging\\Contoso<br/>"
                    "adtwrap new --from .\\7z2409-x64.msi<br/>"
                    "adtwrap build \"D:\\Packaging\\Contoso\\Igor Pavlov\\7-Zip\\24.09\\Project\"<br/>"
                    "adtwrap test  \"D:\\Packaging\\Contoso\\Igor Pavlov\\7-Zip\\24.09\\Project\"<br/>"
                    "adtwrap approve \"D:\\Packaging\\Contoso\\Igor Pavlov\\7-Zip\\24.09\\Project\" --note \"Script and report read\"</font>",
                ],
            },
        ],
    },
]

GLOSSARY = [
    ("PSADT", "PSAppDeployToolkit, the PowerShell framework adtwrap packages are built on."),
    ("Deployment type", "Install, Uninstall or Repair; each runs Pre, Main and Post steps."),
    ("Detection rule", "A check (MSI product, registry, file or script) that tells the deployment tool the app is installed."),
    ("Upgrade rule", "Removes an earlier version before the new one installs."),
    ("Active Setup", "A Windows mechanism that runs a command once per user at logon; used for per-user settings."),
    ("Footprint", "What a test step changed on the sandbox: files, registry, services, tasks and more."),
    ("Leftover", "Something still on the machine after an uninstall that was not there before the install."),
    (".intunewin", "The packaged format Intune expects for a Win32 app."),
    ("Template", "A company standard for packages: settings, config.psd1 values, steps and branding."),
    ("Release\\", "The built output of a package: PSADT, Detection, Intune, SCCM and Workspace ONE folders."),
    ("Windows Sandbox", "A throwaway Windows desktop where adtwrap runs tests without touching your computer."),
]

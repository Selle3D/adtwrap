# adtwrap

A Windows desktop app (and command line) that wraps MSI, MSIX and EXE installers in
[PSAppDeployToolkit](https://psappdeploytoolkit.com/) v4 packages.

Version 0.8.0. Download the MSI or the portable zip from
[Releases](https://github.com/Selle3D/adtwrap/releases); see [CHANGELOG.md](CHANGELOG.md) for
what changed.

**New here?** The [guide](docs/README.md) goes from the first package to publishing, with pictures:
[getting started](docs/getting-started.md), [testing](docs/testing.md),
[publishing](docs/publishing.md), [new versions](docs/new-versions.md),
[working as a team](docs/team.md) and [troubleshooting](docs/troubleshooting.md).

![The General step of a package, with the script it makes to the right](docs/images/general.png)

**Smart App Control:** adtwrap is not signed yet. On a computer where Smart App Control is on,
the MSI installs, slowly and without an error, but Windows then blocks adtwrap from starting;
the portable zip is blocked too. Check Windows Security → App & browser control → Smart App
Control before you roll it out.

**What works**

- An MSI, MSIX or EXE becomes a verified PSAppDeployToolkit 4.1.8 release with detection, manifest
  and documentation, from the command line or the window.
- Test runs in Windows Sandbox or on this machine, with leftover checks, scenario checks and
  detection suggestions.
- Upgrade rules that remove earlier versions before the install.
- Company templates for packaging standards, and the company's own toolkit functions as steps.
- Settings and installers for each user of a package that installs as SYSTEM, through Active
  Setup.
- Several packagers on the same company folders on a file share: a new packager finds the
  companies in one folder, nothing anyone saves is lost when they work at the same time, and
  each window shows what the others changed (see Working as a team).
- A native `.intunewin` file for Intune and publishing it through Microsoft Graph,
  `Publish-SCCM.ps1` for Configuration Manager, and a zip with a detection script for Omnissa
  Workspace ONE UEM.
- Signing of generated scripts with the company certificate, from the certificate store, a
  PFX file or Keyfactor SignServer (user name and password asked at each build).
- adtwrap itself ships as an MSI and a portable zip.

**What comes later**

- Assigning Intune apps to groups (assign them in the admin center).
- Azure Trusted Signing.
- Code-signed adtwrap binaries.

## Quick start

```powershell
cargo build --release
$a = ".\target\release\adtwrap.exe"

& $a company add --create Contoso D:\Packaging\Contoso   # set up a new company folder
& $a new --from .\7z2409-x64.msi                    # Vendor\App\Version from the MSI
& $a validate "D:\Packaging\Contoso\Igor Pavlov\7-Zip\24.09\Project"
& $a build    "D:\Packaging\Contoso\Igor Pavlov\7-Zip\24.09\Project"
& $a new-version "D:\Packaging\Contoso\Igor Pavlov\7-Zip\24.09\Project" 25.01 --from .\7z2501-x64.msi
& $a test "D:\Packaging\Contoso\Igor Pavlov\7-Zip\24.09\Project"   # install + uninstall in Windows Sandbox
& $a test "D:\Packaging\Contoso\Igor Pavlov\7-Zip\25.01\Project" --previous 24.09   # does 25.01 replace 24.09?
& $a index                                          # every package of the company
```

Each package lives in `<company>\<Vendor>\<App>\<Version>\` with `Documentation\` (NOTES.md for
the next packager, the packaging report, the changelog and deployment notes), `Project\`
(`adtwrap.toml`, `Files`, `SupportFiles`, `Assets`) and `Release\` (`PSADT`, `Intune`, `Detection`,
`SCCM` with `Publish-SCCM.ps1`, and `WorkspaceONE`). `Intune`, `SCCM` and `WorkspaceONE` appear
only while that tool is switched on.

### Commands

Every command takes `--settings <dir>`, `-c/--company <name>` and `--sandbox-memory <MB>`.
Project arguments default to the current folder.

| Command | What it does |
| --- | --- |
| `company add <name> <folder>` / `list` / `use <name>` / `remove <name>` / `trust [name] [--accept]` | Register, list, activate or forget a company. `add` takes a folder that is a company already, and sets up a new one with `--create`. `remove` leaves the folder alone. `trust` lists the SignServer address, the signing certificate, the site server and the content share you have not confirmed, and confirms them with `--accept`; signing and Configuration Manager wait for it. |
| `company find <folder> [--add]` | List the company folders in the folder a team keeps them in; `--add` registers them, each under the name in its own settings. |
| `new [--from file] [--vendor --name --app-version --arch --lang --template]` | Create a package from an installer and/or typed values. |
| `import <installer> [project]` | Read an installer into an existing project. Comments in `adtwrap.toml` are not kept. |
| `prerequisite add <installer> [project] [--variant]` | Copy an offline installer of a runtime the app needs into `Files\Prereqs` and add it as a prerequisite: the package installs it first wherever its detection rules do not find it, and never removes it. Visual C++, .NET and WebView2 get their arguments and rules filled in. The `.appx` or `.msix` of a framework an MSIX needs, such as `Microsoft.UI.Xaml.2.8`, goes into the step that installs the MSIX. |
| `inspect <installer>` | Show what adtwrap reads from an installer. |
| `validate [project] [--strict]` | Check a project; exits non-zero on errors (on warnings too with `--strict`). |
| `build [project] [--psadt-version] [--source auto\|local-module\|download] [--note "text"]` | Build `Release\`. `--note` adds a line to the changelog. |
| `test [project] [--place sandbox\|local] [--steps] [--previous] [--check] [--apply-findings] [--network] [--keep-open] [--no-footprint] [--prerequisites-missing]` | Run the built package. `local` installs on this machine, once the build has been made again and is the same. A sandbox run installs the package's prerequisites before the first step unless `--prerequisites-missing` is given. Exits non-zero when a step or check failed or the uninstall left something behind. |
| `new-version <project> <version> [--from file]` | Start a new version from the previous one. |
| `sandbox start` / `step` / `changes` / `update` / `connect` / `status` / `end` | One sandbox that stays open between steps (see Sessions). |
| `sandbox unpack [project]` / `sandbox record [project]` | Run the package's EXE setup in a sandbox of its own: unpack the MSI it carries into `Files\<setup>-unpacked`, or record an InstallShield `setup.iss` into Files while you go through the setup. |
| `index [filter] [--rescan]` | List the company's packages; `--rescan` rebuilds the index from the folders. |
| `cleanup [project] [--apply]` | What the last sandbox uninstall left behind, as Post-Uninstall steps; `--apply` adds them. |
| `catalog list [filter]` / `catalog show <name>` | The PSADT command catalog. |
| `footprint <file.tsv> [--judge] [--builtin]` | Show what a sandbox difference file leaves after the ignore lists. |
| `psadt` | PSAppDeployToolkit versions available locally. |
| `features [--intune on\|off] [--sccm on\|off] [--workspaceone on\|off]` | Turn the deployment tools on or off. |
| `reviewer certificate` / `reviewer list` / `reviewer add NAME ACCOUNT SHA256` / `reviewer remove SHA256` | The certificate you sign approvals with, and the company's list of reviewers (see Working as a team). |
| `publish intune [project] [--supersede update\|replace\|none]` | Add the built package to Intune as a Win32 app (see Publish). Opens the browser to sign in when needed. |
| `publish intune-files [project]` | Check the built package and make the `.intunewin` file and detection script for adding the app by hand in the Intune admin center (see Publish). |
| `publish workspace-one [project]` | Check the built package and make the zip and detection script to upload in the Workspace ONE UEM console (see Publish). |
| `publish sign-in` / `publish sign-out` | Sign in to Intune for the company, or forget the sign-in on this machine. |

### Upgrade and Publish

The **Upgrade** step lists earlier versions to remove before the install: by MSI product code,
or by display name (with a name match, an "older than" version and, for an EXE uninstaller, its
arguments). They run in Pre-Install, after the welcome dialog, with `Uninstall-ADTApplication`.
Test them with `adtwrap test --previous <version>`.

The **Publish** step hands a build to the deployment tools. Build first; it uses what is in
`Release\`.

- **Configuration Manager.** "Dry run (WhatIf)" shows what `Publish-SCCM.ps1` would do;
  "Publish" copies the content to the company's content share, creates the application and
  its detection script, and distributes it. "Configuration Manager delivery" sets the
  deployment type's run times, visibility, user interaction, restart, minimum requirements
  (disk space, memory, processors), dependencies and the applications it supersedes; the
  script checks that those applications are in the site before it copies anything. The
  window needs the Configuration Manager console
  on the same computer. adtwrap makes the script again from the project and company settings
  and refuses to run the one in `Release\SCCM` if it differs, so build again after any change.
  Its output shows line by line, and Cancel (or closing the window) stops it and everything
  it started.
- **Intune.** adtwrap builds the `.intunewin` file. "Publish to Intune" (or
  `adtwrap publish intune`) adds it as a Windows app (Win32) through Microsoft Graph: name,
  description, publisher, version, information URL, notes, categories, logo, install and
  uninstall commands, install behaviour, return codes, architecture, minimum Windows 10 1607 and
  the detection script, then the content. It supersedes the closest earlier version that was
  published to Intune from adtwrap (Update installs over it, Replace has Intune uninstall it
  first). That app's id comes from the earlier version's `Documentation\published.json` on
  the share, so adtwrap first checks in Intune that it is a Win32 app of the same name in an
  earlier version, and supersedes nothing (with a warning) when it is not. Intune refuses a
  version it already has; when adtwrap has that version on record as published, the window
  asks first, since the app may have been deleted in Intune since. Assign the app in the
  admin center: adtwrap never assigns it to anyone.

  **Intune delivery** (`[intune]` in `adtwrap.toml`, or a template's standard) sets the rest
  of the app as Intune takes it: the maximum installation time, the device restart behaviour,
  minimum free disk space, memory, logical processors and CPU speed, requirement scripts
  (the device qualifies when the script writes `True`), and dependencies. A dependency is
  another package of the company, `Vendor\App` for its newest version published to Intune
  from adtwrap or `Vendor\App\Version`, or an Intune app id; Intune installs it first, or
  with "Install it automatically" off only waits for it. A dependency that names nothing
  published stops the publish before anything is sent. With "Use Intune's own detection
  rules" on, MSI, file and registry rules go to Intune as its own rules, readable in the
  admin center; a script rule, an HKCU rule or a file date keeps the detection script. The Intune app's id, your user
  name and the time are kept in `Documentation\published.json`. "Copy values" lists the same
  values for adding the app by hand. "Make upload files" (or `adtwrap publish intune-files`)
  makes the `.intunewin` and the detection script for that: the build is checked as for a
  publish, with the approval when one is required, and packed from the checked copy in a new
  folder under `%LOCALAPPDATA%\adtwrap\Intune`; folders there older than a day are removed the
  next time. Upload those two, not the ones on the share.

  The content is not the `.intunewin` on the share: adtwrap copies `Release\PSADT` out of the
  share file by file against the SHA-256 list in the build's manifest (as for Configuration
  Manager), refuses a detection script that is not the one it generates, and packs that checked
  copy again in a folder only you can write. The app's information (name, description,
  information URL, notes, categories, logo) is read from `adtwrap.toml` when you publish, not
  from the build. So are the detection rules, requirement scripts, install behaviour, return
  codes, requirements, dependencies and supersedence, but the manifest holds a SHA-256 of
  these: a publish (to Configuration Manager too) and a required approval are refused when they
  changed since the build, so build again after changing them. A package built by an earlier
  adtwrap is built again before it is published. The manifest lies on the same share as the
  release.

  **Signing in.** Each company uses its own app registration in Microsoft Entra ID, set in
  Settings → Publishing (`[intune] tenant_id` and `client_id` in `company.toml`): platform
  "Mobile and desktop applications" with the redirect URI `http://localhost`, and the delegated
  Microsoft Graph permission `DeviceManagementApps.ReadWrite.All` with admin consent. You sign in
  as yourself in your default browser (authorization code with PKCE, answered to a one-off
  listener on the loopback address); your Intune role decides what you may do. adtwrap asks
  for `DeviceManagementApps.ReadWrite.All offline_access openid profile`. The refresh token is
  kept in Windows Credential Manager under `adtwrap:<company>:intune` (split over
  `…:intune:1`, `…:intune:2` when long), for your Windows account on this computer only; the
  access token lives only in memory. Entra renews the refresh token with each use. While it
  is valid, anything running as you can use it to add or change Intune apps, which run as
  SYSTEM on devices, within your Intune role. Limit that with a scoped Intune role and
  Conditional Access (sign-in frequency, compliant device); end it with "Sign out" or by
  revoking your sessions in Entra ID. A company can turn off "Remember the Intune sign-in"
  (Settings → Publishing, `[intune] remember_sign_in = false` in `company.toml`): the refresh
  token then stays in adtwrap's memory only, so packagers sign in each time adtwrap starts
  (on the command line, for each `adtwrap publish intune`), and a sign-in remembered earlier
  is removed from Credential Manager.

  adtwrap contacts, through the system proxy and the Windows certificate store, and nothing
  else for publishing:
  - `login.microsoftonline.com/<tenant>/oauth2/v2.0/token`; the browser opens `…/authorize`
    and answers to a listener on `127.0.0.1` and `::1` on a random port while you sign in
  - `graph.microsoft.com/beta/deviceAppManagement` (`mobileApps`, `mobileAppCategories`,
    content versions and files, commit, `renewUpload`, `updateRelationships`). Win32 apps are
    managed through the `beta` endpoint, as the admin center does; Microsoft may change it.
  - the `<account>.blob.core.windows.net` address Intune hands out for the upload, with its
    signature and without your token. adtwrap refuses any other host and follows no
    redirects.
  - `intune.microsoft.com`, only in the browser, for "Open in Intune"

  What leaves the computer: the encrypted content, its keys (to Intune, at the commit), the
  app's information, logo and detection script. Proxies that want their own Windows sign-in
  (NTLM or Kerberos, HTTP 407) are not supported.
- **Workspace ONE.** adtwrap builds `Release\WorkspaceONE\<package>.zip` (the `PSADT` folder,
  with the signed scripts when signing is on) and `Detect-<App>-WS1.ps1`, a detection script
  that exits 0 when the application is installed and 1 when it is not. "Make upload files" in
  the Publish step (or `adtwrap publish workspace-one`) checks the build as a publish to Intune
  does, with the approval when one is required, and makes the zip and the script from that
  checked copy in a new folder under `%LOCALAPPDATA%\adtwrap\WorkspaceONE`; folders there older
  than a day are removed the next time. Upload those two, not the ones on the share, in the
  Workspace ONE UEM console under Resources > Apps > Native Apps > Internal; `README-DEPLOY.md`
  lists the value for every field. adtwrap does not connect to Workspace ONE.

The step ends with a **Ready to publish** checklist: no validation errors, a detection rule,
a build that is current, a Windows Sandbox test that installed and uninstalled cleanly on that
build, detection that a test confirmed, and notes in `NOTES.md`. It warns and never blocks. For Intune, "Copy
values" lists each field of the Win32 app with a copy button.

Settings → Publishing switches Intune, SCCM and Workspace ONE on or off (also
`adtwrap features`). Intune and SCCM are on by default, Workspace ONE is off. A tool that is off
is hidden in the window and skipped at build; with all three off the Publish step is hidden.
A company can decide this for everyone (see Working as a team).

### Testing in Windows Sandbox

A test run starts a fresh Windows Sandbox, maps the release read-only and runs the steps as
SYSTEM, as a real deployment does. The sandbox folder is `%USERPROFILE%\.adtwrap\sandbox`
unless Settings → Test and sandbox → Work folder names another one; it cannot be under AppData.
Each run gets a folder of its own there; older ones are cleared out, keeping the five newest and
any from the last day.
Network access in the sandbox is off by default; Settings → Test and sandbox turns it on
(`--network` on the command line).

- **Leftovers.** Before the first step and after every step the sandbox records its files
  (Program Files, ProgramData, user profiles), registry (HKLM\SOFTWARE, services, every
  user's hive), services, scheduled tasks, firewall rules and machine environment, which
  takes about 5 seconds. An uninstall is compared with the machine before the first step:
  anything still there fails the test. What Windows changes on its own is left out by a
  built-in list. A company adds its own in `.adtwrap\footprint-ignore.txt` (a list you edit in
  Settings → Company), and a package adds its own under `[test] ignore` in `adtwrap.toml`. The
  window's "Ignore this" writes there. `--no-footprint` turns the recording off.
  An MSIX framework the package brought, such as `Microsoft.UI.Xaml.2.8`, may stay: other apps
  can use it, so the report names it and the test does not fail. What an app that has been
  used leaves of its own still counts, also what Windows only removes at a restart.
- **Noise.** `tools\Measure-SandboxNoise.ps1` (`-Network`, `-Window`) records what an empty
  sandbox changes by itself. `adtwrap footprint <file.tsv> --builtin` shows what the built-in
  list does not cover yet; those patterns go in `crates\adtwrap-runner\src\footprint-ignore.txt`,
  and the measured noise in `crates\adtwrap-runner\testdata\sandbox-noise.tsv` so the tests
  keep it covered. Measure again after a Windows update.
- **Speed.** The sandbox gets 8 GB (Settings → Test and sandbox → Memory, or `--sandbox-memory`).
  Smart App Control makes every unsigned MSI wait about two minutes for a cloud answer that
  never comes without network; Settings → Test and sandbox → "Turn off Smart App Control in Windows Sandbox"
  turns it off in the sandbox only, as on most managed computers.
- **Checks.** `--check` adds scenarios: `uninstall-missing`, `reinstall`, `repair` (removes
  the main program and expects the repair to restore it), `launch` (starts the app on the
  sandbox desktop and saves a screenshot to `Documentation\screenshots`; an MSIX is
  registered for the signed-in user first, as at a logon) and `close-running`
  (installs while the app runs).
- **Detection.** A first install suggests detection rules from what it added: the uninstall
  entry and the main program's file version. The Detection step offers them, and "Use what
  the test found" (or `adtwrap test --apply-findings`) puts the uninstall entry in place of
  the placeholder an EXE package starts with and gives `Uninstall-ADTApplication` the name
  the entry really has. A package that names no processes to close gets the programs the
  install added.
- **Cleanup.** When an uninstall leaves something behind, Test → "Clean up what the
  uninstall left" (or `adtwrap cleanup [--apply]`) offers Post-Uninstall steps for what is
  the package's own: folders and keys named after the vendor or app, values named so,
  services, scheduled tasks, firewall rules and machine variables. Shared places (file
  types, Windows Installer's bookkeeping, `SharedDLLs`), entries still in Add/Remove
  Programs and what the uninstall removed are listed to judge by hand instead.
- **Per-user installers.** General → Install for → "The signed-in user" (Intune's Install
  behavior: User, SCCM's Install for user) runs the toolkit and detection as the user signed
  in to the sandbox, without administrator rights. `adtwrap new` picks it for installers
  that only install per user (VS Code's UserSetup, Squirrel).
- **Unpacking and recording.** For an EXE setup the Actions step lists its framework's
  switches (install folder, log, components and tasks, answer file) under the install step,
  and can run the setup in a sandbox of its own: "Unpack in Windows Sandbox" (Advanced
  Installer `/extract`, InstallShield `/b`, or `/extract_all` for InstallScript ones) brings the MSI it
  carries back into `Files\<setup>-unpacked`, nothing installed; "Record setup.iss in Windows
  Sandbox" opens an InstallShield setup on the sandbox desktop with `/r`, you go through it, and
  `setup.iss` comes back into Files beside the setup, where `/s` alone finds it.
- **Logs.** The sandbox reads where the toolkit logs from the package's own
  `Config\config.psd1`, so a company template that moves the logs is followed: they are
  copied out while the steps run and do not count as leftovers.
- **Sessions.** These commands keep one sandbox open between steps, so you can try the app by
  hand in between:

```powershell
& $a sandbox start "D:\Packaging\Contoso\Igor Pavlov\7-Zip\25.01\Project" --previous 24.09
& $a sandbox step install-previous
& $a sandbox step install
& $a sandbox changes          # what differs from the start now
& $a sandbox step uninstall   # fails if something is left behind
& $a sandbox end              # closes the sandbox
```

  A step ends with exit code 1 when the deployment failed (a restart asked for, 3010 or 1641,
  is a success), its check did not pass or something was left behind, so a script can stop.

### How the script is made

`Invoke-AppDeployToolkit.ps1` is the toolkit's own script with three parts replaced: the
`$adtSession` block, the three `*-ADTDeployment` functions and a few `param()` defaults.
Initialization and Invocation stay exactly as the PSADT version (or a company template) wrote
them. Parameter values are written single-quoted, so nothing in them is expanded; validation
warns when a value contains a `$variable`.

### Where PSAppDeployToolkit comes from

The first build of a version runs `New-ADTTemplate` from the installed module, or downloads
`PSAppDeployToolkit_Template_v4.zip` from the GitHub release and checks it against the SHA256
GitHub publishes. Either way every script and binary in the module folder and the launcher
must carry a valid Authenticode signature, the toolkit's own files by its publisher (Patch My
PC, LLC), before the toolkit is cached in `%LOCALAPPDATA%\adtwrap-cache`. The SHA-256 of
every file is recorded in the packager's own `%LOCALAPPDATA%\adtwrap\verified-toolkits`, not in
the cache, and a build stops when a file has changed since, so a shared or tampered cache is
noticed. A cached toolkit with no record of the packager's own (one a colleague fetched into a
shared cache) is fetched and verified again. Later builds are offline.

## Layout

```text
crates\adtwrap-types      serde types shared by backend and front end
crates\adtwrap-core       domain model, project file, validation
crates\adtwrap-catalog    PSADT command catalog
crates\adtwrap-inspect    MSI/MSIX/EXE inspection
crates\adtwrap-gen        script, config and documentation generation
crates\adtwrap-psadt      toolkit acquisition (local module or verified download)
crates\adtwrap-workspace  companies, templates and the Vendor\App\Version folder structure
crates\adtwrap-runner     local and Windows Sandbox test runs
crates\adtwrap-intune     native .intunewin packages, Entra ID sign-in and the Graph upload
crates\adtwrap-net        HTTP client: Windows certificate store and system proxy
crates\adtwrap-process    starting helper processes (Windows PowerShell by full path)
crates\adtwrap-app        application layer
crates\adtwrap-cli        adtwrap.exe
apps\adtwrap-gui          Tauri 2 + Leptos window (own workspace)
design\                   HTML mockup
```

## The window

`apps\adtwrap-gui` is a Tauri 2 backend (`src-tauri`) and a Leptos front end (`ui`) compiled to
WebAssembly by Trunk. There is no npm and nothing is loaded from the network at run time; the
window's network calls (the toolkit download, Intune) are made by the Rust backend.
The front end can only call adtwrap's own commands, and those accept only paths inside a
registered company folder. Scripts are edited in Monaco, vendored under `ui\vendor\monaco`
(version and hash in `VERSION` there), with completion from the PSADT catalog. With PowerShell
Editor Services in place (`tools\Get-Pses.ps1`, pinned and hash-checked; the release build
bundles it) the editor also gets full PowerShell completion, hover and PSScriptAnalyzer
diagnostics. The build records the SHA-256 of every PSES file in the window's executable; the
window starts PSES only when the folder matches that list exactly and its entry script carries
Microsoft's signature, and keeps the files locked while PSES runs. Fetch PSES before building
the window, or the list is empty and PSES is never started.

**Steps.** The rail on the left groups the eleven steps and numbers them 01 to 11:

| Group | Steps |
| --- | --- |
| Package | General, Source |
| Logic | Actions, Detection, Upgrade |
| Users | Behaviour, Per user |
| Ship | Build, Test, Documentation, Publish |

Build makes `Release\` and lists what to fix; Test runs it in Windows Sandbox or on this
machine. The title bar has Build and "Build and test", which builds and then tests with the
choices on the Test step; "Cancel test" while it builds keeps the build and skips the test.
Anything that reaches outside the window or cannot be undone (publishing, taking over a
package, a test on this computer, leaving while something runs) asks first. A problem in a list jumps to its field. Dots on Build, Test and
Publish show whether the build is current, the last test passed and the package is ready to
publish. The window reopens a package on the step you left it on.

**Settings** has tabs: App (theme, start-up, naming, your own author and language for new
packages), Company, Templates, Test and sandbox, Toolkit and Publishing. A company is added
with "Find companies in a folder…" or set up with "Create a new company…"; the Company tab
lists the companies, the company's name in adtwrap and the footprint ignore list. "Open the last
package again" is on by default. Test and sandbox also holds the default choices for the Test
step.

**Templates** are a company's packaging standards, made in Settings → Templates and chosen in
the Template box at the top of General. A template holds:

- deployment settings (deploy mode, Install for, administrator rights, exit codes, OOBE and
  session detection, Terminal Server mode, Mount WIM) and the welcome, deferral, close-apps,
  progress, completion and restart settings of Behaviour;
- Company Portal information URL and categories, the author, language and script version;
- `config.psd1` values, with the toolkit's own keys, defaults and comments offered as you type;
- standard Pre and Post steps for Install, Uninstall and Repair (from a snippet, a line of
  PowerShell or the open package);
- branding: CompanyName in the dialogs, the Fluent accent colour, logo, dark-mode logo and
  Classic banner;
- the Active Setup key prefix for new packages;
- optionally its own `Invoke-AppDeployToolkit.ps1`, edited in the script editor, and any other
  files to lay over `Release\PSADT` (Strings, Assets, extensions).

Testing is not part of a template. When a package takes a template, its settings, `config.psd1`
values and steps are copied into the package, after a list of what changes; Ctrl+Z takes it
back. The package then stands on its own: a later change to the template reaches it only with
"Apply again". Choosing another template takes the old one's steps out again unless the package
changed them. Branding and the template's files are the exception: they are read at build from
the template the package names, so a new logo reaches every package at its next build. Install
for and the Active Setup prefix are only set on a new package. "Save as template…" in General
makes a template from the open package. A template marked "Default for new packages" is what a
new package (and `adtwrap new`) starts with; the packager's own author and language sit under
it, the built-in values under those.

A template is a folder, `.adtwrap\templates\<name>`, so it travels with the company folder:

```text
.adtwrap\templates\contoso-standard\
├── template.toml                  the settings (not copied into a release)
├── branding\                      logos and banner the build writes into Assets
├── Invoke-AppDeployToolkit.ps1    optional: the script skeleton
├── PSAppDeployToolkit.Extensions\ optional: the template's own functions
└── Strings\, Assets\, ...          optional: laid over Release\PSADT
```

**The company's own functions.** Functions a company adds to the toolkit go in its own
`PSAppDeployToolkit.Extensions.psm1`, kept in the company folder:
`.adtwrap\extensions\PSAppDeployToolkit.Extensions.psm1` (Settings → Templates → Company
functions), or in a template's `PSAppDeployToolkit.Extensions\` folder for the packages that use
that template, which then replaces the company's. Every build lays it over the toolkit's own
example module, so a function one packager adds is in every package built after, whoever builds
it. The functions are read from the file (never run) and become steps like the toolkit's: a
field for each parameter, choices from `ValidateSet`, help from the comment-based help, the
same checks and completion in the editors. Never change the module in the toolkit cache: it is
checked against the toolkit as it was verified, and a build refuses a changed cache.

A folder without `template.toml` is still a template: files only, as before. A `company.toml`
with package defaults, `config.psd1` defaults, CompanyName, branding or an Active Setup prefix
from earlier versions keeps working; Settings → Templates offers to move them into the default
template (or a new `standard`).

**Undo.** Ctrl+Z undoes a change to the open package; Ctrl+Shift+Z or Ctrl+Y does it again
(the arrows in the title bar do the same). Changes that touch many things ask first. Inside a
text field or the script editor the keys stay the field's own.

**Dropping files.** A dropped installer for an app that already has packages offers a new
version of it, otherwise a new package; with a package open it can also be imported into it.
A `.reg` file imports its settings; a `.png` or `.ico` becomes the icon.

| Keys | Does |
| --- | --- |
| Ctrl+N / Ctrl+O | New package / search the company's packages |
| Ctrl+S | Save everything waiting: the package, NOTES.md and any open script or module |
| Ctrl+B / Ctrl+Shift+B | Build / build and test |
| Ctrl+T | Test |
| Ctrl+1 to Ctrl+9 | Go to step 1 to 9 |
| Ctrl+PgUp / Ctrl+PgDn | Previous / next step |

The bell in the status bar lists what the window has told you. The Packages view shows which
versions are tested and published (recorded in `Documentation\published.json`) and can filter
to those whose test has not passed.

Trunk and the Tauri CLI are needed only to build or run the window; the command line builds with
plain `cargo build --release`.

```powershell
cargo install --locked trunk tauri-cli
cargo install --locked wasm-bindgen-cli --version 0.2.129   # must match Cargo.lock
cd apps\adtwrap-gui\src-tauri
cargo tauri dev
```

Set `ADTWRAP_SETTINGS_DIR` to a scratch folder to try the window without touching
`%APPDATA%\adtwrap`.

## Working as a team

Several packagers can work against the same company folders at the same time, each on their
own computer. Put the companies next to each other in one folder on a file share:

```text
\\server\Packaging\
├── Contoso\      .adtwrap\ (settings, templates, index), then Vendor\App\Version\…
└── Fabrikam\
```

**Setting up.** One packager sets up each company: "Create a new company…" in the window, or
`adtwrap company add --create "Contoso" \\server\Packaging\Contoso`. Everything that belongs
to the company lives in its `.adtwrap` folder: `company.toml`, the templates, the footprint
ignore list and the package index. Passwords and sign-ins never do; they stay in each
packager's Windows Credential Manager.

**A new packager** starts adtwrap, chooses "Find companies in a folder…", points at
`\\server\Packaging` and ticks the companies to work with (`adtwrap company find
\\server\Packaging --add` does the same). Nothing is created, and every packager gets the
company under the same name, the one in its settings. The folder is remembered: when a
colleague sets up another company there, Settings → Company says so.

**Who may change what** is decided by the folder's permissions, not by adtwrap. A packager
without write access to a company's `.adtwrap` folder sees its settings and templates
read-only and can still make, build and test packages. Give write access to `.adtwrap` to
those who look after the templates, and to the package folders to everyone who packages. An
`.adtwrap` that is a link is read-only for everyone: adtwrap does not write through links.

**What the company decides for everyone** is set in Settings by someone with write access and
kept in `company.toml`: which deployment tools are used (Intune, Configuration Manager,
Workspace ONE) and which PSAppDeployToolkit version packages are built with. What the company
leaves open is each packager's own choice.

**Four eyes.** With "Require an approval before publishing" (Settings → Publishing → Review,
`require_approval` in `company.toml`) nothing goes to Intune or Configuration Manager, and no
upload files are made for Intune or Workspace ONE, until a reviewer has approved the build:

- The reviewers are listed in `company.toml` with their name, Windows account and the SHA-256
  of a certificate, so those who may write in `.adtwrap` decide who they are. That includes
  whoever looks after the templates. Packagers must not be able to write there, nor to rename
  or replace the `.adtwrap` folder: a company folder without its settings requires nothing.
- The package index, `.adtwrap\index.json`, is in that folder too, so a packager who may not
  write there does not update it. Builds and publishes work all the same, but the package tree
  may show an older status, tests and publications. "Rescan" reads the packages themselves;
  when someone who may write there does it, the index is right for everyone. Do not open the
  folder to packagers for this. The index says nothing about approvals.
- A reviewer gets a certificate with "My certificate" (or `adtwrap reviewer certificate`). It
  is made in their own certificate store with a key that cannot be exported, and lasts two
  years. Someone who keeps the list checks the fingerprint with the reviewer and adds it (or
  `adtwrap reviewer add`). A certificate from the company's own CA or on a smart card works
  too: add its SHA-256.
- Before an approval is signed, adtwrap makes the build again on the reviewer's computer, from
  the project, the company's templates and a toolkit it has verified there, and compares every
  file with the one in the manifest. A file that is changed, added or missing stops the
  approval and is named. A script the company signed may differ in its signature only. The
  reviewer needs the same version of adtwrap as the packager.
- What is signed is the build and the project the reviewer had on the screen; if either was
  changed since, they look again. On the command line, `adtwrap approve --status` shows the
  build and `--build` says which one was reviewed.
- A dependency named by package is what it was when the package was built: its Intune app and
  its Configuration Manager application are in the manifest, shown to the reviewer and used in
  the publish. So publish the dependency first and then build, and build and approve again when
  the dependency has been published anew. Intune must also call the app what the package does;
  one renamed there is given by its app id instead.
- The approval, `Documentation\approval.json`, is signed with that certificate
  (`approval.json.p7s`). It holds the company's id, the package and the SHA-256 of the build's
  manifest. A publish refuses one that is not signed, was changed, is for something else, is
  signed by someone not on the list or with a certificate out of date, or is by the account
  that built the package.
- Taking a reviewer off the list ends the approvals they gave. A renewed certificate is a new
  line in the list; keep the old one until what it approved is published.

What this does not stop: a reviewer who builds a package themselves and writes another account
into its manifest; an earlier build that was approved being put back; and someone with rights
of their own in Intune, Configuration Manager or Workspace ONE publishing without adtwrap.

**Working at the same time.**

- One packager edits a version at a time. The first to open it has it; others open it
  read-only and can take it over, which the first one is told. A package left open for twelve
  hours can be opened by anyone.
- Two packagers who create the same package or version at the same moment: one gets it, the
  other is told it exists.
- A template or template script someone else saved since it was opened is not written over:
  the save is refused and the window offers to reload it.
- Company settings, the ignore list and the index are changed one packager at a time, each
  from what is in the folder at that moment, so two changes to different fields both stay.
- The window brings itself up to date when it gets focus (the package tree, who has a package
  open, templates and company settings), and "Rescan" reads every package again when the
  folders were changed outside adtwrap.

**The company's own toolkit functions** live in the company folder
(`.adtwrap\extensions\PSAppDeployToolkit.Extensions.psm1`), not in anyone's toolkit cache, so
they reach every packager's builds; see Templates above.

**Keep to yourself:** the PSAppDeployToolkit cache (Settings → Toolkit) and the Windows
Sandbox folder are each packager's own. A cache on a share lets one packager's fetch break
another's running build, and Windows Sandbox cannot use a share at all.

**Updating adtwrap.** Update every packager before a company starts using something new in
`company.toml`: an older adtwrap refuses a settings file with fields it does not know.

## Release

```powershell
.\tools\Build-Release.ps1          # -> release\adtwrap_<ver>_x64_en-US.msi, ..._portable.zip, SHA256SUMS.txt
```

The MSI installs per machine (Program Files) with the window and `adtwrap.exe`; the zip holds
the same two executables. The window needs the Microsoft Edge WebView2 runtime, which
Windows 11 includes; the MSI does not download it. Neither file is code-signed yet, so
Windows may warn when you run them. See [CHANGELOG.md](CHANGELOG.md) for each release.

The script needs the pinned tools `trunk` 0.21.14, `tauri-cli` 2.12.3 and `wasm-bindgen-cli`
0.2.129; `.\tools\Get-BuildTools.ps1 -OutputPath <folder>` fetches them ready-made and checks
their checksums, and the folder then goes on `PATH`. The Rust version is pinned in
`rust-toolchain.toml`. The script shortens the source paths in the programs and stops if
one from the build computer is left. A version tag (`v0.8.0`) makes the same build on GitHub
(`.github\workflows\release.yml`) and keeps the files with that run; publishing them is done by
hand.

## Policies

- [Code signing policy](CODE-SIGNING.md)
- [Privacy policy](PRIVACY.md): what adtwrap sends, and to whom.
- [Reporting a security problem](SECURITY.md)

## Development

```powershell
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
```

- `crates\adtwrap-gen\tests\golden\7zip.ps1` is the expected script; after an intentional change
  re-bless with `$env:ADTWRAP_BLESS=1; cargo test -p adtwrap-gen --test golden`.
- `catalog\psadt-4.1.8.json` is regenerated with
  `.\tools\Export-PsadtCatalog.ps1 -Version 4.1.8 -OutputPath .\catalog\psadt-4.1.8.json`.
- `ADTWRAP_TEST_INSTALLERS="a.exe;b.exe"` runs inspection over extra installers;
  `ADTWRAP_TEST_DOWNLOAD=1` exercises the verified download.

Licensed under the GNU General Public License v3.0 only; see LICENSE.

PSAppDeployToolkit is licensed separately (LGPL-3.0) by its authors. adtwrap fetches the
official toolkit, or uses the module installed on the computer, and ships none of its code. The
built-in command catalog (`catalog\psadt-4.1.8.json`) holds the names, parameters and help texts
of its commands; those texts are the PSAppDeployToolkit Team's, under
[LGPL-3.0](catalog/COPYING.LESSER).

The MSI and the zip include `THIRD-PARTY-NOTICES.txt`, with the licences of the libraries in
adtwrap (`tools\Write-ThirdPartyNotices.ps1`). `testdata\7z2409-x64.msi` is 7-Zip 24.09 by Igor
Pavlov, unchanged and used by the tests only; see [its licence](https://www.7-zip.org/license.txt).

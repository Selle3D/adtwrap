# Changelog

All notable changes to adtwrap are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.8.0] - 2026-12-30

A package built by an earlier adtwrap is built again before it can be tested on this computer or
published, and approved again where the company requires approvals. Packager and reviewer need
the same version, so update both.

### Added

- The frameworks an MSIX needs, such as `Microsoft.UI.Xaml.2.8` for Windows Terminal.
  Validation warns when the package does not install one: Windows adds the MSIX without an
  error and the app then does not start. "Add prerequisite…" and `adtwrap prerequisite add`
  take the framework's `.appx` or `.msix` and add it to the step that installs the MSIX.

### Fixed

- Processes to close: an MSI's programs with a shortcut come first. LibreOffice's `soffice`
  was left out, as only eight are proposed and they were taken in alphabetical order. An EXE
  does not tell its programs, so "Use what the test found" and `adtwrap test
  --apply-findings` fill an empty list with those the install added, such as `vlc`.
- The checks `launch` and `close-running` start an MSIX app as the Start menu does, with the
  program its manifest names. They started the largest program in the package before
  (`OpenConsole.exe` for Windows Terminal), which said nothing about the app.
- The check `close-running` says so when the install was deferred or cancelled in its dialog,
  instead of advising to add the app to the processes to close, and its text no longer has a
  garbled arrow.
- The checks no longer take the shortcut that uninstalls an app for the app itself: `launch`
  passed with `msiexec.exe` started, and "Use what the test found" could have added it to the
  processes to close.

### Changed

- An MSIX framework that is still there after the uninstall, such as `Microsoft.UI.Xaml.2.8`,
  is named in the test and the report but no longer counts as left behind: other apps can use
  it.

## [0.7.1] - 2026-12-29

What adtwrap does is the same as in 0.7.0. A package built by an earlier adtwrap is built again
before it can be tested on this computer or published, and approved again where the company
requires approvals. Packager and reviewer need the same version, so update both.

### Added

- The MSI and the zip include the licences of the libraries in adtwrap
  (`THIRD-PARTY-NOTICES.txt`), and the MSI installs adtwrap's own LICENSE.
- `adtwrap.exe` shows its product name and version in the file's properties, as the window does.
- A code signing policy, a privacy policy and how to report a security problem.

### Changed

- The programs no longer contain the source paths of the computer that built them.

### Fixed

- `sha256sum -c SHA256SUMS.txt` works: the file had Windows line endings, which it takes as
  part of the file names.

## [0.7.0] - 2026-12-28

A package built by an earlier adtwrap is built again before it can be published. Where a
company requires approvals, update every packager before adding the first reviewer: an older
adtwrap refuses a `company.toml` with a list of reviewers. Nothing can be published there until
the list has a reviewer, and packages approved before are built and approved again.

A company folder with links in it: a package whose `Project` or version folder is a link is no
longer opened, and settings and templates in a linked `.adtwrap` are read-only. Replace such a
link with the folder itself.

### Added

- Signed approvals: where the company requires an approval, the reviewer signs it with a
  certificate of their own, and only those in the company's list of reviewers count (Settings →
  Publishing → Review, or `adtwrap reviewer`). An approval written by hand in the package
  folder no longer lets a package through. Before it is signed, the build is made again on the
  reviewer's computer and compared with the release, and it must be the one that was shown
  (`adtwrap approve` takes it with `--build`). Dependencies named by package are fixed when
  the package is built.
- Workspace ONE: "Make upload files" in the Publish step, or `adtwrap publish
  workspace-one`, checks the build and a required approval and makes the zip and the
  detection script to upload in a folder of your own. Upload those, not the ones on the
  share, which nothing checks.
- Intune: the same for adding an app by hand, with "Make upload files" or `adtwrap publish
  intune-files`. The window no longer points to the `.intunewin` on the share.
- Each packager confirms the SignServer address, the signing certificate, the Configuration
  Manager site server and the content share in the company's settings, once and again when
  they change. Anyone who can write in the company folder can change them, and they get the
  packager's sign-in or have them sign. The window asks; on the command line it is `adtwrap
  company trust --accept`, also for an account that builds unattended.

### Changed

- Unpacking a setup in Windows Sandbox runs without a network, as recording already did, and
  what comes back has a limit in size and number of files.
- A test on this computer first makes the build again and compares it with the release, as an
  approval does. A release that is not what the project gives is not run.
- The packaging report says that a signature is checked without asking whether its
  certificate has been revoked.

### Fixed

- Links in a package or company folder are not followed when adtwrap writes there, takes
  files into a build, or copies a package to the sandbox. They could lead a write, or a file
  of the packager's own, somewhere else. The message names the link.
- Two builds at the same time that both fetch the toolkit no longer write over each other.
- The SignServer password goes only to the address the dialog showed, for the package it was
  typed for. A build that stopped early left it waiting for the next one.
- What a test brings back from the sandbox is limited: the size of the logs and screenshots,
  only a real PNG as screenshot, and text that cannot change the packaging report's layout.
- An MSI whose tables, or a toolkit archive whose files, are far larger than real ones is
  refused instead of filling memory or the disk.
- A vendor or application name with `\` or `..` stays one folder on the content share, a
  package name does not end with a dot, and a package cannot be made in `.adtwrap`.
- A variant's language with a typographic quote cannot become code in the scripts, and one
  that cannot be a language stops the build.
- Step paths and log folders on another server are not looked up, which signed in there. A
  script with `using module` is not parsed by the build, since
  PowerShell then goes looking for the module.
- An icon or banner that is not a picture stops the build.
- The running sandbox session is kept in `%APPDATA%\adtwrap`, not in the sandbox folder.
- README-DEPLOY.md no longer says to run `Publish-SCCM.ps1` from the share, or to add the
  application to Configuration Manager by hand with files from there, which nothing checks. It
  points to the Publish step, which hands over a checked copy. The Configuration Manager tab
  no longer shows where the script lies on the share, or says to run it on another computer.
- A publish to Intune supersedes only an earlier version. A changed `published.json` could
  point it to a later one, which "Replace" would then have uninstalled.
- The package index no longer says who approved a build: it took that from a file anyone can
  write, without checking the signature.
- A `company.toml` that is there but cannot be read, or a company folder that cannot be
  reached, is an error. The company's settings, a required approval among them, were taken as
  not set.
- Detection rules no longer count an application that is not there as installed: a version
  check with "less than", "less than or equal to" or "not equal to", and a text check with
  "not equal to", need the value to exist, and a comparison with something that is not a
  version never matches. Packages with such rules must be built again.
- A detection rule for a registry value whose name starts with a digit (`7zip`) gave a
  script that did not run, and so did a here-string in a script rule or a wrapped script
  step. The build now also checks that the detection script parses.
- A new version of a package with variants moves the first variant's MSI detection rule to
  the new installer, as it does for a package without variants.
- Edits that could not be saved are kept: closing the package or the window, opening
  another package or switching company tries once more and then asks, and an import does
  not start from an older file. An edit made during a save is no longer shown as saved.
- Letters such as å, ä and ö in names read from the Configuration Manager site, in publish
  logs and in the passwords for a PFX file and SignServer.
- `.reg` files in the older REGEDIT4 format keep their letters and their `hex(2)` and
  `hex(7)` values. Names with other letters than English ones no longer stop the import,
  the completion in the editor or the reading of an MSIX package.
- An MSIX package's icon is its largest logo.
- A restart that the removal of an earlier version asks for is passed on, and so is one an
  EXE's uninstaller asks for in an uninstall.
- Publishing to Intune: a block is sent again when the network or the storage fails for the
  moment, an upload that outlasts the sign-in's token gets a new one, and creating the app
  is not repeated after a gateway error, which could make a second one.
- Windows Sandbox: unpacking and recording show the setup's own exit code, lines written to
  a log while it is copied are not skipped, a session step is no longer given up at the
  same moment the sandbox itself would stop it, and the detection script of an
  application's former name is not used (the build removes it).
- A prerequisite's rule that a registry value must not exist can match.
- Two quick changes to a template are both saved instead of the second being refused as
  someone else's.
- A WinGet search that fails says so, with winget's error code, instead of showing nothing.
- `adtwrap test` and `adtwrap sandbox step` end with exit code 1 when a step failed or was
  stopped; they only said so in their text before, so a script let a broken package through.
- `adtwrap sandbox start` read through a pipe ends when the session has started, not when
  the sandbox window is closed.
- Unpacking an InstallShield setup made around an MSI works: it was started with a switch
  only the other kind of InstallShield setup knows, and waited 45 minutes for a window
  nobody saw. A setup that does not end by itself is now stopped after 10 minutes, and when
  Smart App Control blocks a setup the message says so.
- The PATH snippets keep `%SystemRoot%` and other variables in PATH as they are. A step
  already made from one is not changed.
- Smaller things: a package in a folder that cannot be read for the moment stays in the
  list; a detection rule's `%ProgramFiles%` may be written in any case; the test's findings
  respect an exact name match; `adtwrap cleanup` uses the company's toolkit version; COM5-9
  and LPT4-9 are refused as folder names; a one-number version is not cut out of an
  application's name.

### Security

- A publish to Intune or Configuration Manager, and a required approval, are refused when the
  detection rules, requirement scripts, install account, dependencies or other delivery
  settings have changed since the build. Where the company signs its builds, the detection
  script needs a valid signature too.
- The toolkit's module files must be signed by the toolkit's own publisher, and the bundled
  .NET and Json.NET libraries by theirs; any valid signature was enough before. A file no
  check covers, such as a `.config` that names code to load, is refused.
- The toolkit's scripts beside the module are compared with the signed copies in full. Text
  after a signature block marker or on the `AppScriptDate` line was left out.
- A toolkit version in `company.toml` or a package must be the name of one folder. A path
  could have a build load someone else's PowerShell module.
- winget is started only from the user's own WindowsApps folder, not from beside adtwrap or
  the PATH.
- A small crafted MSIX manifest can no longer use up the memory.
- The MSI is not installed over a newer adtwrap, which would take its fixes away. Uninstall the
  newer one first to go back. The MSI of 0.6.0 and earlier still replaces a newer version.

## [0.6.0] - 2026-12-03

Before a company uses `require_approval`, SignServer signing or a Configuration Manager
console folder (`app_folder`) in its `company.toml`, update every packager: an older adtwrap
refuses a company settings file with fields it does not know. Likewise, a package that uses
something new in this version, such as variants, prerequisites or deployments, cannot be
opened by an older adtwrap.

### Added

- New package from WinGet: search the winget source, pick a package, version and installer
  type, and `winget download` fetches the installer and checks its SHA-256 against the
  manifest. An MSI is preferred, and a machine-wide installer. The package gets the
  manifest's publisher, name, version and architecture; an EXE's silent switches become the
  install step's arguments and its product code the proposed detection rule; NOTES.md
  records the source. On the command line: `adtwrap winget search|versions` and
  `new --winget ID`.
- Publishing to Configuration Manager:
  - The console folder: the application is moved to a folder under Software Library ›
    Applications, the company's default (`app_folder`, such as `Vendors\{vendor}`) or one
    read from the site, and missing folders are made.
  - The distribution point groups ticked for each publish, and the deployment type's
    content options: what a client on a slow network does, the fallback source location
    and BranchCache.
  - Deployments: a package can list collections to deploy to, Available or Required with a
    deadline in days and the maintenance window settings. A collection the site does not
    have can be made, of devices or users, in a console folder, with AD groups as members.
  - The application's status in the site after a publish: whether it is there, its content
    on the distribution points and each deployment as the site last summarized it.
  - Superseded applications and dependencies are picked from the site's applications.
  - The application gets the package's icon in Software Center.
  - Each publish and dry run from the window is logged to
    `Documentation\PublishLogs`, with who ran it and how it ended, and its steps follow in
    the Publish step as they run.
  - A build with Configuration Manager on and no signing warns that the client's default
    AllSigned policy stops the unsigned detection script (0x87d00327).
- A pane beside the Build, Test and Publish steps, with tabs:
  - Build: Changes shows what the next build changes in the release, file by file and line
    by line, with the changed words marked; Log follows the build.
  - Test: Run details of the run picked in the Runs table (exit code and its meaning,
    detection, footprint, logs, screenshot), and Log, which follows a run as a timeline of
    its steps and the toolkit's log.
  - Publish: Preview of the app as the chosen tool gets it, page by page, each value with
    Copy; for Configuration Manager as well as Intune. Log follows a publish or dry run.
  - Script, the live preview, as on the other steps.
- Removing an ignore pattern, a template step, a branding image, a module setting, a
  requirement script or a dependency offers Undo in its message.
- Code signing with Keyfactor SignServer: the company sets the server address and the
  worker; each build asks the packager for their user name and password, which are not
  saved, and posts every script to the server as `curl -F workerName=... -F file=@...
  --user ...` does, over https only and without following redirects.
- Test: "Close the open sandbox…" closes a Windows Sandbox that is still open, such as
  one kept open after a test, after asking; Windows runs one at a time.
- Detection: "+ Uninstall entry" adds a registry rule on the app's entry under
  `SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall` and its `DisplayVersion` (at
  least the package's version), with the product code when the package has one, else
  `{GUID}` to replace, which validation warns about, and the 32-bit view for a 32-bit app.
- A close button (✕) after the open package's name in the title bar: it saves the
  package, releases its lock so others can open it, and goes back to the packages.
- Prerequisites: runtimes the app needs, such as Visual C++, .NET or WebView2, carried in
  the package as offline installers in `Files\Prereqs` and installed at the start of
  Pre-Install (and Pre-Repair), before earlier versions are removed, wherever their
  detection rules do not find them. The rules are checked again afterwards: a
  prerequisite that is still not found stops the install with an error, unless it asked
  for a restart. Exit codes 0 and 1638 count as success, and a restart it asks for is kept
  as the package's. The package never removes a prerequisite. Add one in the Actions step
  ("Add prerequisite…", or drop an installer on the window), or with
  `adtwrap prerequisite add`. For the Visual C++ 2015 and later runtime, the .NET (Desktop,
  ASP.NET Core) runtimes and the WebView2 Evergreen Standalone Installer, the silent
  arguments, the architecture and the rules are filled in, and a rule accepts a newer
  version. Validation stops a prerequisite without a rule, a missing file and known web
  installers (the WebView2 bootstrapper, .NET Framework's web installers), and warns about
  an EXE so small it likely downloads what it installs, and, at build, about a runtime not
  signed by Microsoft. README-DEPLOY and the packaging report list the prerequisites. A
  new version keeps their installers. A sandbox test installs them before its first step,
  so an uninstall is judged without them; turn that off ("Install the prerequisites
  first", `--prerequisites-missing`) to see the package install them itself.
- Review and approval: a build can be approved in the Publish step or with
  `adtwrap approve` (with a note of what was reviewed). The approval holds the SHA-256 of
  the build's manifest, which lists every file of the release, so a new build or a changed
  file is no longer approved. With the company setting "Require an approval before
  publishing" (Settings, `require_approval` in company.toml), publishing to Intune and
  Configuration Manager waits for an approval of the current build by someone other than
  the packager who built it. The packaging report and the package index record who
  approved it.
- Changes since the previous version: the packaging report lists the lines of
  `adtwrap.toml` that differ from the version before.
- Exit codes explained: a test run's exit code other than success says what it means, for
  the toolkit's own codes, Windows Installer's, Inno Setup's, NSIS's and common Windows
  errors, in the Test step (click the code), on the command line and in the packaging
  report.
- A run in Windows Sandbox keeps its logs: the toolkit's and Windows Installer's logs, the
  transcript and the step results are zipped to `Documentation\test-logs`, one file per
  run, so they outlast the sandbox folder. The Test step opens the folder.
- Security review: a build hashes every installer in `Files` and checks its signature. The
  packaging report has a "Security review" section with each installer's SHA-256, signature
  and signer, and the services, scheduled tasks and firewall rules the last tested install
  added or changed, and notes an installer that is not signed. The build warns when an
  installer's signature is not valid, or when it is no longer the file read at import. Importing an installer or
  starting a new version with one says when its signer differs from the previous one's.
- Behaviour: "Wait for a pending restart" stops an install with exit code 1618 (try again
  later) while Windows waits for a restart from servicing, Windows Update or Configuration
  Manager. Also a template setting.
- Ready-made steps for configuration files: set or remove a value in an INI file with the
  toolkit's own INI commands, set an attribute in an XML file by XPath (stops when nothing
  matches), and set a value in a JSON file (written back without a byte order mark).
- Ready-made steps for services and drivers: stop, start, set the start mode of, create
  (with restart on failure) and remove a service, and add or remove a driver with pnputil.
- Ready-made steps for licences: an MSI with a hidden licence key, a licence file for the
  machine, a licence server setting, and a licence for every user, each with its removal.
- Ready-made steps for stubborn uninstalls: remove every version, waiting for EXE
  uninstallers that hand over to a copy of themselves; remove an MSI whose cached copy and
  source are gone by repairing from the package's MSI first; and remove an uninstall entry
  whose uninstaller no longer exists.
- Intune delivery: the maximum installation time, the device restart behaviour and
  requirement scripts are set per package (`[intune]` in `adtwrap.toml`) or as a template's
  standard, and sent when the app is published. Detection can go to Intune as its own MSI,
  file and registry rules. The app is still assigned in the admin center.
- Requirements and dependencies once for every deployment tool (`[requirements]` and
  `[[dependencies]]`, the Publish step's "Requirements and dependencies" card): minimum disk
  space, memory, processors and CPU speed (Intune only), and apps that must be there first.
  A dependency is another package of the company, `Vendor\App` (its newest version) or
  `Vendor\App\Version`, an Intune app id, a Configuration Manager application, or several of
  these. Intune finds a package in its newest version published from adtwrap;
  `Publish-SCCM.ps1` names it by the application that package's own script creates, and a
  build warns about a package it cannot find. Templates fill these.
- Configuration Manager delivery on par with Intune (`[configmgr]`, the Publish step's
  "Configuration Manager delivery" card): maximum and estimated run time, installation
  program visibility, user interaction, restart behaviour, and the applications this one
  supersedes. `Publish-SCCM.ps1` checks that every named application is in the site before
  it copies anything, and README-DEPLOY lists the deployment type's settings.
- Installer variants: one package with an installer for each architecture (x64, x86, Arm64)
  or Windows display language. A step that belongs to a variant runs only there, and a
  variant's own detection rules count only there. "Import installer as variant…" adds a
  second installer with its steps and rules, and makes the first one a variant too.
- MSIX and APPX packages and bundles: read from their manifest (name, publisher, version,
  architectures, applications, logo, package family name) and provisioned for every user,
  removed for every user on uninstall, and detected by the provisioned package and version.
  The device must trust the package's signer; the install says so when it does not.
- MSI options in the Actions step: the MSI's own public properties with their values,
  transforms in order, patches and the log name. Warnings when an MSI does not set
  `ALLUSERS` and would install for SYSTEM, and when a transform changes the ProductCode that
  detection, uninstall and repair still use.
- The shortcuts an MSI creates, in the Source step and the packaging report, with a warning
  for advertised shortcuts (which can start a repair as the user) unless
  `DISABLEADVTSHORTCUTS=1` is set.
- The file types an MSI registers (Extension and Registry tables), in the Source step and the
  packaging report, with a note for advertised ones. New File types snippets: register a file
  type for the app, remove it again (leaving what other apps registered), set default apps
  with a policy file, and remove that policy.
- Installer framework options for EXE setups: install folder, log, components, tasks, answer
  and response files where the framework takes them (Inno Setup, NSIS, InstallShield, WiX
  Burn, Advanced Installer, install4j, InstallBuilder), set in a panel under the install step.
- Unpack an EXE setup's MSI (Advanced Installer, InstallShield) or record an InstallShield
  `setup.iss` in Windows Sandbox, from the Actions step or `adtwrap sandbox unpack` and
  `adtwrap sandbox record`, so the vendor's setup never runs on the packager's computer.
- More welcome dialog options in Behaviour: a last day for deferral, deferral only while the
  apps to close run, a pause before asking again after a deferral, what the countdown does
  when it runs out (close the apps, close them even while deferral is possible, or go on
  installing), asking to save documents, and the disk space the install needs.
- "Hide the arguments" on the steps whose command takes `-SecureArgumentList`: licence keys
  and passwords stay out of the toolkit log and the package documents. Validation warns when
  an argument looks like one and is not hidden, and says that Windows Installer's own log of
  an MSI still shows its properties.
- "Check on this computer" in the Upgrade step: the installed applications each rule
  matches and whether the toolkit would remove them, with the reason when it would not, read
  from the registry as `Uninstall-ADTApplication` reads it. Nothing is removed. Validation
  warns about a name rule that reaches far: a very short name or pattern, a word in many
  applications' names (Microsoft, Update, Runtime, ...), or the vendor's name. A regular
  expression that does not parse (an unclosed bracket or parenthesis, a quantifier with
  nothing to repeat, a lone backslash at the end) is an error, as the deployment would stop on
  it.
- Return codes by type: besides success and restart codes, a package names its hard restart
  codes, retry codes (the install did not run) and failure codes (`hard_reboot_exit_codes`,
  `retry_exit_codes`, `failure_exit_codes`). Intune gets each code with its type, Configuration
  Manager's script names the ones its console needs, the deploy notes list them, and General
  shows every code with its meaning. 1641 stays a hard and 3010 a soft restart, 1618 and 1602
  retries, as before.
- Snippets to add a folder to the machine PATH and remove it, turn off an app's own updater,
  disable a scheduled task, and import a certificate for the machine and remove it.
- Validation warns when a package installed as SYSTEM detects through HKCU or the user's
  profile, which detection running as SYSTEM never finds.

### Changed

- Requirements and dependencies kept under `[intune]` or `[configmgr]` by an earlier adtwrap
  still count, but the shared ones win; validation points them out, and "Move them here" on
  the Publish step moves them, keeping the stricter requirement.
- With deferral allowed, the welcome dialog gets the number of deferrals and the number of
  days together; before, a number of days replaced the number of deferrals.
- "Use what the test found" leaves out the uninstall step's arguments when the installer
  registers a quiet uninstall command, which the toolkit then runs as it is.
- The Publish step has a tab for each deployment tool in use under the shared checks; a
  tool not in use gets no tab. The Intune admin center values moved to the Preview tab of
  the pane beside it.
- A click on a test run in the Runs table shows it in the pane beside the step instead of
  opening it inline.
- Buttons that delete or discard are red, also in the question before; labels name their
  action, icon-only buttons say what they do, and a disabled Build says why. The title
  bar's Build no longer competes with each step's own.
- Removing the PFX password asks first.

### Fixed

- A Configuration Manager dry run could never pass: it skipped making the site drive. It
  also no longer says it created the application.
- A Configuration Manager console installed while adtwrap was running counted as missing
  until the next sign-in.
- A dialog takes the keyboard focus when it opens, so Tab no longer walks the page behind
  it; dialogs, menus and messages open in front of the expanded editor; messages stand
  beside the open Activity panel instead of over it.
- Narrow and short windows: the rail fits every step at 150 % on a laptop, the runs table
  drops its less needed columns, the context menu stays inside the window, and the
  editor's Expand button no longer covers the buttons above it.
- The Markdown preview leaves out `<!-- comments -->`; long problem lists show the first
  five, errors first, with "Show all".

- The editor of a template's script skeleton and of the company's files is taller, can be
  dragged taller, and **Expand** fills the window with it (Esc brings it back).
- A variant's detection rule that compares a version or a number is saved inside its
  variant: the comparison went to the top of `adtwrap.toml` as a table of its own, and the
  file could not be saved.
- The version information of a WiX Burn bundle, such as the Visual C++ redistributable,
  is read: WiX writes its strings as binary values with their length in bytes, and only
  the internal name came through, so a new package from one had no name or version.
- The footprint of a package that installs for the user no longer lists the user's file
  types twice: keys from the user's `_Classes` hive are recorded under
  `HKU\<sid>\Software\Classes`, where a signed-in user's registry shows them, so the same
  key has one name whether the user is signed in or not.
- An upgrade test no longer reports the earlier version as installed after this one is,
  when the earlier version's detection only accepts "that version or later": the result
  says the earlier rule matches as well, which does not mean the earlier one is still there.
- "Changes since" in the packaging report compares the two project files as adtwrap
  writes them, so a rewritten file (quoting, order of keys) no longer shows as changed;
  it is worked out when the report is written, not for every preview.
- The security review of an upgrade test includes the services, scheduled tasks and
  firewall rules the earlier version added and the new one keeps.
- A build reads each installer once for its hash, and the logs of a test run are
  streamed into their zip instead of read whole into memory.
- An approval compares the Windows accounts that built and approved the package, read
  from the process, not the names in %USERNAME%, which anyone can set. A build from before
  this is built again before it can be approved where the company requires approval.
- A restart a step asked for was still lost when a later step ended with a success code
  of its own other than 0 (pnputil's 259); now only a code a script sets after the last
  process is kept instead.
- Two test runs in the same minute no longer write their logs to the same zip.
- A test's footprint keeps every service, scheduled task and firewall rule when it has more
  changes than it lists; files and registry keys are left out first.
- A restart a step asked for (3010 or 1641) was lost when a later step ran a process that
  succeeded: the toolkit keeps only the last exit code. The generated script now remembers
  it and ends with it, unless a later step failed.
- A drop-down list showed the wrong choice after Undo or Redo, and some fields lost focus
  while typing.
- The packaging report ran its Behaviour items together on one line and missed blank lines
  before some headings; README-DEPLOY missed them before its Configuration Manager and Intune
  headings.
- A Windows Sandbox session kept the detection script of its first build after a new build
  was put into it.
- Validation took an Intune app id without braces for a wrong one.
- Reading installers: a version written `v1.18.4` keeps no `v`; "PuTTY release 0.85" gives
  the name PuTTY; a bundle's MSIX takes the version of the packages in it, which Windows
  shows; launcher stubs and interpreters an app carries (`cli`, `gui`, `python`, ...) are no
  longer proposed as processes to close; a per-user setup is detected in HKCU.
- An `Uninstall-ADTApplication` step that removes by a broad name gets the same warning as an
  Upgrade rule.
- An empty package name pattern names packages with the built-in one.
- `adtwrap build .` and other relative project paths work like full ones.
- `adtwrap import` into a package without Upgrade rules adds the installer's, as `new` does.
- `adtwrap company find` lists a company it cannot read, with the reason, instead of leaving
  it out; `adtwrap index` with a filter counts what it listed; a missing vendor, name or
  version names the option that gives it.
- A detection script run in 32-bit PowerShell (Intune's "Run script as 32-bit process") read
  the 32-bit registry and Program Files and missed a 64-bit install; it now runs itself again
  in 64-bit PowerShell.
- The window wrote its own copy of `adtwrap.toml` over changes made outside it meanwhile
  (`adtwrap import`, an edit by hand); now only what changed in the window is written, the
  rest is kept and shown.
- A script step that does not parse stops the build, naming the step and line, instead of
  giving a package that fails on every computer.
- A package with an x86 or Arm64 variant is offered on those Windows architectures in Intune
  and the deploy notes, not only on the app's own.
- The warning that a transform changes the ProductCode also names a variant's MSI rule.
- Validation warns when the success codes leave out 0.
- "Every user" for an MSI installer starts it quietly (`/qn`) with the step's MSI arguments.
- Files added to Files or SupportFiles while a package is open are offered when the window
  gets the focus back.
- The packaging report names each step's variant and has a blank line before Test runs.
- The command line takes the version folder as well as its `Project` folder.
- Importing an installer into a package with variants no longer adds a package-wide detection
  rule that no other variant's computer could match.
- `adtwrap publish sign-in` with no tenant or app registration says so before mentioning a
  browser.
- On the Publish step the values for the admin center follow edits at once; a dependency on a
  package the company does not have is pointed out on the card; the step rail stays in view
  at 960 px; lock times are shown in a readable form.
- Windows Sandbox tests no longer report Windows's own resource-usage counter, or what
  Windows records around any MSIX, as left behind by the uninstall.
- An uninstall that failed is not taken as what to clean up after.
- A new version from an installer for another architecture takes that architecture.
- Where no variant is for the computer, the toolkit log says so.
- A Windows Sandbox step that is still running after 30 minutes (an uninstaller waiting for
  an open app, a dialog nobody answers) is stopped with exit code -2 and says why.
- A new version of a package with variants names the variants whose installer is missing,
  and the next installer for that architecture takes the variant over instead of adding
  another; `adtwrap import --variant` does the same from the command line.
- The New package dialog, given an installer for a version the company already has, offers
  to add it as a variant (another architecture) or import it into that package, and no
  longer preselects a new version that already exists.
- A package installed for the user with no processes to close gets a warning: a per-user
  setup that starts the app when done (VS Code) makes its uninstaller wait or fail unless
  the app is closed first.
- Cleanup suggests each step once, and the empty per-user Programs folder is no longer
  counted as left behind. For a package installed for the user it removes from that user's
  profile and HKCU, which a user without administrator rights can, instead of from every
  profile.
- The firewall steps put the rule in a group of the package's own and remove that group, so
  a rule the vendor or another package made with the same name stays; the updater step says
  that uninstall does not turn the updater back on; NOTES.md says what its Prerequisites
  section is for.
- An EXE without a ProductVersion takes the version in its product name ("Meshmixer 3.5")
  rather than the setup stub's FileVersion.

### Security

From a security review in November 2026:

- adtwrap.exe and the window load DLLs only from System32, not a planted copy in their own
  folder.
- A test on this computer runs a private copy of the release, every file checked against
  the build's manifest, instead of the files on the share, which anyone who can write it
  could change after the build.
- The script editor passes PowerShell Editor Services only the messages an editor needs;
  those that run PowerShell are refused.
- The window reads only files the packager chose or dropped, or files in a company folder,
  so a path such as `\\host\share` cannot make it send the user's NTLM hash.
- The toolkit template's unsigned files must match the signed copies in its module, so a
  changed download cannot reach the release.
- What SignServer returns must be the script that was sent, apart from its signature; an
  action parameter name with anything but letters, digits and `_` is an error, as it was
  written into the script unquoted.
- An installer's file name or an MSIX name with typographic quotes or a line break can no
  longer add code to the generated scripts.
- Reading installers and a sandbox's output is capped, so a zip bomb in an MSIX or a huge
  log or results file from the package under test cannot exhaust memory.
- cookie, url and form_urlencoded updated for RUSTSEC-2026-0594 and RUSTSEC-2026-0592, and
  the yanked pin-project-lite 0.2.17 replaced.

## [0.5.0] - 2026-11-17

Before a company uses the new `name`, `[features]` or `psadt_version` in its `company.toml`,
update every packager: an older adtwrap refuses a company settings file with fields it does
not know.

### Added

- Publish to Intune: the Publish step and `adtwrap publish intune` add the package to Intune
  as a Windows app (Win32) through Microsoft Graph, with its information, logo, categories,
  commands, install behaviour, return codes, requirements and detection script, then upload
  and commit the content. The closest earlier version published to Intune from adtwrap is
  superseded (Update or Replace, or not at all), and a version Intune already has is refused.
  The Intune app's id is kept in `Documentation\published.json`, and the app it names is
  checked in Intune to be this app in another version before it is superseded. Uploading the
  `.intunewin` yourself is no longer needed.
- Signing in to Intune with the company's own app registration (Settings → Publishing): in the
  default browser, with PKCE, as the packager. The sign-in is kept in Credential Manager per
  company; "Sign out" and `adtwrap publish sign-out` forget it. `adtwrap publish sign-in`
  signs in ahead of a publish. A company can turn off "Remember the Intune sign-in"
  (`[intune] remember_sign_in = false`) to keep it in memory only, so packagers sign in each
  time adtwrap starts.
- The Intune admin center values list the minimum operating system (Windows 10 1607).
- Working as a team: a packager new to a team chooses "Find companies in a folder…" (or
  `adtwrap company find <folder> --add`), points at the folder the companies live in and ticks
  the ones to work with. Joining creates nothing and gives everyone the same name for the
  company; setting up a new company is a choice of its own, and `adtwrap company add` needs
  `--create` for a folder that is not a company yet. Settings says when a colleague has set
  up another company in the folder.
- A company's settings and templates are read-only for a packager without write access to its
  `.adtwrap` folder, with the reason shown, and a company folder or templates folder that
  cannot be reached is said rather than shown as empty.
- A company can decide for everyone which deployment tools are used and which
  PSAppDeployToolkit version its packages are built with (`[features]` and `psadt_version` in
  `company.toml`, set in Settings); what it leaves open stays each packager's choice.
- The window brings the package tree, who has a package open, templates and company settings
  up to date when it gets focus.
- The company's own toolkit functions: a `PSAppDeployToolkit.Extensions.psm1` kept in the company
  folder (`.adtwrap\extensions\`, edited under Settings → Templates), or a template's own, is
  laid over the toolkit's in every release, so a function one packager adds reaches every
  package. Its functions are steps like the toolkit's, with a field per parameter, checks and
  completion.

### Changed

- Publishing to Intune does not upload the `.intunewin` on the share: `Release\PSADT` is
  copied out against the build's manifest, as for Configuration Manager, and packed again in a
  private folder, so Intune gets the content and detection script that were built. The app's
  information is read from `adtwrap.toml` when publishing.
- Disabled buttons look disabled.
- The HTTP client (system proxy, Windows certificate store) is its own crate, `adtwrap-net`,
  used for the toolkit download and Intune.
- Files that packagers share are written whole or not at all, and changes to a company's
  settings, templates, ignore list and index are made one packager at a time from what is in
  the folder at that moment. A template or template script someone else saved since it was
  opened is not written over, and saving the ignore list keeps what colleagues changed.
- Of two packagers who make the same package or version at the same moment, one gets it and
  the other is told it exists.
- The package tree is read from the index and checked against the folders by listing them;
  every package is read again only with Rescan. On a share with a thousand versions that is
  the difference between a moment and half a minute at every start. Tests, builds and
  publications keep the index current.
- A test or sandbox step that took long does not record its result into a package a colleague
  took over meanwhile, and the command-line session step, Intune publish and
  `cleanup --apply` hold the package's lock.
- `adtwrap company add` takes a folder that is a company already; `--create` sets up a new one.
- The window asks before what reaches outside it or cannot be undone: publishing, taking over a
  package, removing a company, a test on this computer, and switching away or closing while a
  build, test or publish runs. Failures stay under the step until the next run instead of
  passing as a note.
- Publishing a version adtwrap has on record as published to Intune asks instead of being
  refused: the app may have been deleted in Intune since.
- Configuration Manager publishing shows its output line by line and can be cancelled; the
  script runs in a Windows job, so Cancel and closing the window stop everything it started.
- Build and test can be cancelled before the test starts; the build is kept.
- Earlier Windows Sandbox runs are cleared out of the sandbox folder (the five newest and any
  from the last day stay).
- One log view for build, test and publish; the package tree, menus and tabs work with the
  keyboard; dialogs close on Escape and keep Tab inside.
- Settings → Publishing shows only the fields of the signing method chosen, and checks tenant
  and client IDs. The unused IntuneWinAppUtil.exe setting is gone.
- PowerShell Editor Services starts from the installed window (it did not before), its state is
  shown in the status bar and its logs are kept; links in the editor open in the browser.
- Build, Test and Documentation end with what to do next; Ctrl+S saves everything open.
- chrono is no longer used (it is unmaintained, RUSTSEC-2026-0543); local dates and times come
  from Windows. zip is 9.0.5 (RUSTSEC-2026-0548; adtwrap did not use the affected reader).

### Fixed

- A mandatory parameter given with nothing in it (`-Path ''`) is reported as missing, as one
  left out is.
- A template script or extension module is removed only as it was read here, so a colleague's
  newer one is not deleted.
- "Customise the script…" says why it cannot when the toolkit has not been fetched, instead of
  seeming to do nothing.
- A dialog left open closes when the company in use changes.
- The warnings under the publish checklist are no longer broken one letter per line, and
  "Remember the Intune sign-in" has the full width.
- The toolkit cache is no longer left refused until it is removed by hand when a new toolkit is
  stopped on its way in.
- The script editor uses the window's theme, and contrast and the state marks are readable
  without colour.
- The return codes table in README-DEPLOY.md and the installer table in PACKAGING-REPORT.md have
  one row per line again; they were shown as running text.

## [0.4.0] - 2026-11-09

### Added

- Templates: a company's packaging standards, made in Settings → Templates and chosen in a
  Template box at the top of General. A template holds deployment and Behaviour settings,
  Company Portal metadata, `config.psd1` values, standard Pre and Post steps, branding
  (CompanyName, accent colour, logos, banner), the Active Setup prefix and optionally its
  own script skeleton, edited in the script editor. Its settings are copied into a package
  when it is chosen, after a list of what changes; branding and the template's files are
  read at build. "Save as template…" makes one from the open package, and a default
  template is what new packages start with. Settings live in
  `.adtwrap\templates\<name>\template.toml`; a folder without one still works as before.
- The `config.psd1` tables offer the toolkit's own keys with their defaults and comments.
- Settings and installers for each user of a package that installs as SYSTEM, through
  Active Setup. A new Per user step (`[per_user]` in `adtwrap.toml`) takes HKCU values,
  files for the profile folders and an installer that only installs per user. A script
  in `%ProgramFiles%\adtwrap\PerUser` applies them once for each user at logon, as that
  user and without administrator rights: the signed-in user during the install, everyone
  else at their next logon, again for a new version or revision. Nothing is written into
  other users' profiles directly. The uninstall removes it from each profile at that
  user's next logon, or leaves the users' data, chosen per package.
- Install for has a third choice, Every user (Active Setup), for an installer that only
  installs per user in a package deployed to devices; Detection can use the Active Setup
  entry.
- Importing a `.reg` file sends HKCU to plain calls in a package that installs for the
  user, and asks for one that installs as SYSTEM: the per-user part, or every profile now.
- The Test step and `adtwrap test --check new-logon` run the per-user part again as the
  signed-in user, as at a new logon. After an uninstall the sandbox runs the cleanup as
  at the next logon, and the stub's logs come back with the run.
- The window's steps are grouped in the rail (Package, Logic, Users, Advanced, Ship) and
  numbered 01 to 12. Build & Test is now two steps, Build and Test, and Configuration is
  called Toolkit config. The title bar has "Build and test"; "Test in Windows Sandbox" in
  the menus starts the test at once. A problem in a list jumps to its field. The rail shows
  whether the build is current, the last test passed and the package is ready to publish,
  and a package reopens on the step you left it on.
- Settings has tabs: App, Company, Package defaults, Test and sandbox, Toolkit and
  Publishing. Package defaults (`[package_defaults]` in `company.toml` and `settings.toml`)
  apply to a new package, the company's first, then the personal ones, then the built-in
  values; `adtwrap new` uses the personal ones too. Test and sandbox also sets the default
  choices for the Test step (`[test]`). "Open the last package again" (`[startup]`,
  `recent.toml`) is on by default. The Active Setup key prefix and the footprint ignore list
  are edited in the Company tab. The company dialog is only for adding a company.
- `adtwrap new` and the New package dialog set Install for.
- Undo and redo (Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y, and arrows in the title bar). Changes that
  touch many things ask first.
- A dropped file does what fits: an installer for an app that already has packages offers a
  new version, an installer with a package open can be imported into it, a `.reg` file is
  imported and a `.png` or `.ico` becomes the icon. New version is also in the editor.
- Shortcuts: Ctrl+N, Ctrl+O, Ctrl+B, Ctrl+Shift+B, Ctrl+T, Ctrl+1 to 9, Ctrl+PgUp and
  Ctrl+PgDn.
- General keeps rarely changed fields under "More options". A bell in the status bar lists
  what the window has told you.
- The Packages view shows which versions are tested and published
  (`Documentation\published.json`) and can filter to "Test not passed".
- Publish has a Ready to publish checklist that warns and does not block, and for Intune a
  "Copy values" table. Build, test, sandbox session and publish show elapsed time.

### Changed

- The Toolkit config step is gone: a package's `config.psd1` values are under General → More
  options, and the template sets them. The rail has eleven steps.
- The Package defaults tab is replaced by Templates. CompanyName, branding, the Active Setup
  prefix and the default template moved from the Company tab into templates. Defaults in an
  existing `company.toml` keep working, and Templates offers to move them into a template.
- Network access in the sandbox is set in Settings → Test and sandbox, no longer on the
  Test step.

### Security

- ctutils, rustls-webpki, webpki-root-certs and webpki-roots updated for
  RUSTSEC-2026-0381, -0382, -0383 and -0385.
- The window starts PowerShell Editor Services only when its folder matches the SHA-256
  list the build recorded, and keeps the files locked while it runs.
- Build manifests list the SHA-256 of every `Release\PSADT` file (schema 3). Publishing to
  Configuration Manager copies `Release\PSADT` and the detection script to a private folder,
  checking each file as it is copied, and the script uses only those copies. A list that
  does not name the toolkit's core files is refused, so robocopy can no longer empty the
  content folder. This catches a release changed by accident or in part since the build;
  it does not stop someone who can write to the share from changing a file and the
  manifest together.
- `Publish-SCCM.ps1` checks that the application does not exist yet before it copies
  anything to the content share, so publishing a version again no longer overwrites the
  content of the one in production.
- The Publish step checks the Workspace ONE detection script against the project and warns
  when it differs.
- A new PSAppDeployToolkit is fetched, signature-checked and hashed in the packager's own
  `%LOCALAPPDATA%\adtwrap\verified-toolkits`, and only then copied into the cache, so
  someone who can write to a shared cache cannot change files between the check and the
  record. A build reads each toolkit file once, checks it against the packager's record
  (not the cache's own list) and writes those bytes to `Release\PSADT`; a file changed,
  added or removed since the check stops the build.
- "Customise the script…" for a template copies the toolkit's script only when it matches
  the packager's record, the same check a build makes. A cached toolkit with no such record
  is refused until it is fetched again.
- A Windows Sandbox test takes a screenshot only under the name `run.ps1` gives it, opened
  without following links, so an installer under test can no longer make the host copy
  another file into Documentation or open a network path. A session step finds its folder
  by its own step number.
- A file named `Programs…` directly in a user's `AppData\Local` no longer stops a test
  run before its results and footprint are saved.
- pulldown-cmark updated to 0.13.6 for RUSTSEC-2026-0414 and -0433; adtwrap does not turn
  on wikilinks, which both need.
- An installer whose Authenticode check fails no longer has the name on its certificate
  saved as its signer, so the Source step and PACKAGING-REPORT.md no longer show an
  unverified publisher.
- The `inspect` example shows control characters in an installer's vendor, name and
  version as escapes instead of passing them to the terminal.
- A company's PFX file (`signing.pfx_path` in `company.toml`) must be a path in its
  `.adtwrap` folder or on a drive. A network (`\\host\…`) or device (`\\?\…`) path stops
  the build, so whoever can write the shared `company.toml` can no longer make a build sign
  in to a host they chose.
- A new version stops at a link (symbolic link or junction) in the previous version's
  project, documentation or version folder instead of copying what it points at into the
  new version, and leaves no half-made version behind. A build already refused such links.
- The command line shows control characters as `\u{…}` escapes in everything it prints,
  so text from an installer, a file name, a sandbox run or an earlier test record cannot
  send escape sequences to the terminal.

**Upgrading:** build packages again before publishing them to Configuration Manager; a
manifest from an earlier build is refused.

### Fixed

- The package chip in the title bar returns to the editor; the changelog line is cleared
  after a build and when another package opens; the Test step's choices survive leaving the
  step; read-only locks the Toolkit config fields; detection suggestions refresh after a
  test; the message after a test counts leftovers and failed checks; the documentation
  viewer scrolls.
- A step added or removed in the window no longer moves the whole list to the end of
  `adtwrap.toml` and drops the comments above its entries. A new step goes after the last
  one of its list, and a moved entry moves in the file with its sub-tables.
- Detection scripts compare versions by their numbers: 24.09 equals 24.9.0.0, and
  `24.09 (x64)` reads as 24.9.0.0 instead of 24.964. Before, an "equals" or "at most" version
  rule with fewer parts than the installed version never matched.
- A registry Integer or file size rule whose value is not a number stops the build, and the
  script counts it as not installed instead of comparing with 0.
- An MSI detection rule that checks a different version than the package's is warned about,
  and a new version made without its installer says that detection still names the old one.
- `Publish-SCCM.ps1` copies content to a folder per application
  (`<share>\Vendor\App\<package name>`), so publishing another revision or architecture of the
  same version no longer mirrors over the content of the one already deployed.
- The record of a verified PSAppDeployToolkit is kept in the packager's own
  `%LOCALAPPDATA%\adtwrap\verified-toolkits`, not in the cache, where anyone who could change
  the toolkit could also change the record. A cached toolkit without such a record is fetched
  and verified again.
- The window saves one change at a time, so a slow share cannot write an older version of
  the package over a newer one, and a build stops when the latest changes could not be saved.
- Taking over a package's lock while its window refreshes the lock is no longer undone by
  that refresh.
- A build refuses links (symbolic links, junctions) in the package's or template's files
  instead of copying what they point at.

## [0.3.0] - 2026-10-24

### Added

- Cleanup for what an uninstall leaves behind: Build & Test (now Test) → "Clean up what the uninstall
  left", or `adtwrap cleanup [--apply]`, suggests Post-Uninstall steps (`Remove-ADTFolder`,
  `Remove-ADTFile`, `Remove-ADTRegistryKey`, per user through
  `Invoke-ADTAllUsersRegistryAction`, services, scheduled tasks, firewall rules, machine
  variables) for what is the package's own, and lists shared places, Add/Remove Programs
  entries and what the uninstall removed to judge by hand.

### Security

- The PSAppDeployToolkit toolkit is pinned to its publisher: the module and the launcher
  must be signed by Patch My PC, LLC, and every script and binary in the module folder must
  carry a valid signature. The cache records the SHA-256 of every file and a build stops
  when one has changed, so a cache someone altered (it may be on a share) is not used.
  Caches from before record their hashes on the first build.

### Changed

- `Release\PSADT` leaves out what no client uses: the ADMX template (it belongs in the Group
  Policy Central Store), the `New-ADTTemplate` frontends, the `.pdb` debug symbols in `lib`,
  `!README.txt` and `PSGetModuleInfo.xml`. That is about 4 MB less per package.
  `COPYING.Lesser`, the certificate and the culture folders stay.

### Fixed

- Two packagers can no longer overwrite each other's package. A window checks the package
  lock before every write; when a colleague took the package over (or the lock was
  removed) it turns read-only, says who has it and writes nothing. An open package
  refreshes its lock every five minutes, so after twelve hours it is no longer taken for
  abandoned. Two windows of the same packager tell their locks apart. `adtwrap build`,
  `import` and `test` refuse a package someone else has open.

## [0.2.0] - 2026-10-18

### Added

- Windows Sandbox leftover checks. The sandbox records files, registry, services, scheduled
  tasks, firewall rules and machine environment before the first step and after every step. An
  uninstall that leaves something behind fails the test.
- Noise filtering for those checks: a built-in list of what Windows changes by itself, a
  company list in `.adtwrap\footprint-ignore.txt` and a package list under `[test] ignore` in
  `adtwrap.toml`. The window's "Ignore this" writes to them. `--no-footprint` turns recording
  off. `tools\Measure-SandboxNoise.ps1` and `adtwrap footprint` help keep the built-in list
  current.
- Sandbox sessions: `adtwrap sandbox start`, `step`, `changes`, `update`, `connect`, `status`
  and `end` keep one sandbox open between steps.
- Scenario checks with `adtwrap test --check`: `uninstall-missing`, `reinstall`, `repair`,
  `launch` (with a screenshot) and `close-running`.
- Detection suggestions from a first install, and `--apply-findings` to use them.
- Per-user installers: General → Install for → "The signed-in user" runs the toolkit and
  detection as the signed-in user. `adtwrap new` picks it for installers that only install
  per user.
- A right-click menu in the window in place of WebView2's.
- App icons are read out of MSIs that have no Icon table.
- Omnissa Workspace ONE UEM as a third deployment tool, off by default (Settings → Deployment
  tools, or `adtwrap features --workspaceone on`). A build writes `Release\WorkspaceONE` with
  the package zipped and an exit-code detection script, and README-DEPLOY lists the console
  values. Upload is by hand.

### Changed

- Sandbox runs are faster.
- `SHA256SUMS.txt` lists only the files of the version being released.

### Security

- Quoting and comment injection in generated scripts is closed.
- Icon and template paths must be relative to the project.
- A company template can no longer overwrite verified toolkit files.
- `Publish-SCCM.ps1` is rendered again from the project and company settings before it runs.
  adtwrap refuses a script on the share that differs, and runs a copy from a folder only the
  current user can write.
- Downloads use the system proxy and the Windows certificate store.
- PowerShell Editor Services starts only when it is bundled and signed.

### Fixed

- Arguments for an EXE uninstaller in an upgrade rule no longer reach MSI removals.
- `.reg` default values are named correctly.
- Paths in snippets are expanded.
- The SCCM script and the deployment notes follow per-user installs and the deploy mode.
- Signing covers every changed script file.
- adtwrap.exe and adtwrap-gui.exe start without the Visual C++ Redistributable (the C runtime is
  linked statically).
- `.intunewin` files over 4 GiB are written correctly. Package folders over 8 GiB are refused with a
  message naming the limit.
- The window no longer crashes when you switch steps during a run, and edits are saved before
  the window closes or you switch package.
- The update-check toggle, which did nothing, is hidden.
- The SCCM script, the manifest and README-DEPLOY now give the same command lines; the manifest
  and README-DEPLOY left out the package's deploy mode.

### Upgrading from 0.1.0

- Build packages again to get the corrected scripts, documentation and, if Configuration
  Manager is on, `Publish-SCCM.ps1`. Publishing refuses a script that differs from what
  adtwrap generates now.
- Sandbox tests now compare the machine before and after each step. A package that passed
  before can now fail if it leaves files or registry entries behind; add ignores for noise
  that is not the package's.

### Known limitations

- The adtwrap MSI, zip and executables are not code-signed.
- With Smart App Control on, every unsigned MSI can add about two minutes in Windows Sandbox.
  Settings → "Turn off Smart App Control in Windows Sandbox" turns it off in the sandbox only.
- Uploading to Intune is not available; upload the `.intunewin` yourself.

## [0.1.0]

First release. A core, a command line and a window that turn an MSI or EXE into a verified
PSAppDeployToolkit 4.1.8 package with detection, manifest and documentation, test runs in
Windows Sandbox or locally, and an MSI and a portable zip of adtwrap itself. Also in 0.1.0:
upgrade rules, a native `.intunewin` build, publishing to Configuration Manager, script
signing with the company certificate, snippets and `.reg` import, PowerShell Editor Services
completion, a Sandbox folder setting and `adtwrap test --previous`.

# Privacy policy

adtwrap has no telemetry, no advertising and no update check. Nothing is sent to its author.
It will not transfer any information to other networked systems unless specifically requested
by the user or the person installing or operating it.

These are the connections adtwrap makes, and what starts them:

| When you | adtwrap contacts | and sends |
| --- | --- | --- |
| build, approve or fetch the toolkit, and the PSAppDeployToolkit version is not in the cache or installed as a module | GitHub (`api.github.com`, `github.com` and its download servers) | the version asked for |
| search for or download a package from WinGet | the `winget` source, through Microsoft's own `winget.exe` | the search text or package id |
| publish to Intune, or read from it | Microsoft (`login.microsoftonline.com`, `graph.microsoft.com` and the Azure storage address Intune gives) | your sign-in, the package and its details |
| publish to Configuration Manager, or read from it | your company's site server and content share | the package and its details |
| sign scripts with SignServer | the server your company has set | the scripts, and the user name and password you enter |
| sign scripts with a time stamp | the time stamp server your company has set | the signature's hash |
| work in a company folder on a file share | that share | the packages, with your name and Windows account as packager or reviewer |

Every server also sees your IP address, as with any connection. A proxy set in Windows is used.

A test in Windows Sandbox runs the installer you test. If the network is on in the sandbox, the
installer and Windows there can make connections of their own.

## What is kept on your computer

Settings are in `%APPDATA%\adtwrap` and the toolkit cache in `%LOCALAPPDATA%\adtwrap-cache`. The
PFX password and the Intune sign-in are in Windows Credential Manager; a company can turn off
remembering the sign-in (Settings → Publishing). Packages, with their logs and reports, are in the company folder you choose.

## Other programs

The window is drawn by the Microsoft Edge WebView2 runtime, and scripts are checked by
PowerShell Editor Services, both by Microsoft. adtwrap loads nothing from the network into the
window. What the runtime and Windows themselves send is covered by the
[Microsoft privacy statement](https://privacy.microsoft.com/privacystatement).

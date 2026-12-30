# Getting started

adtwrap takes an MSI, MSIX or EXE installer and makes a
[PSAppDeployToolkit](https://psappdeploytoolkit.com/) package of it, with a script, a detection rule and
documentation.

## What you need

- 64-bit Windows with WebView2, which Windows 11 has.
- Windows Sandbox for the tests: Windows Pro, Enterprise or Education.
- A folder for the packages, on the computer or on a file share.
- Internet the first time you build, unless the PSAppDeployToolkit module is installed. The toolkit is
  downloaded once and its signatures are checked.

The programs are not signed yet. If Smart App Control is on, Windows blocks them; see
[Troubleshooting](troubleshooting.md#the-program-does-not-start) before you install.

To turn on Windows Sandbox, run this in PowerShell as administrator and restart the computer:

```powershell
Enable-WindowsOptionalFeature -Online -FeatureName Containers-DisposableClientVM -All
```

## 1. Install

Download the MSI from the [latest release](https://github.com/Selle3D/adtwrap/releases/latest), run it
and start *adtwrap* from the Start menu. The portable zip needs no installation: unpack it and start
`adtwrap-gui.exe`.

## 2. Set up a company

A company is a folder with packages and the settings and templates they share.

![The welcome page](images/welcome.png)

- **Create a new company…** makes one. Type a name and choose a folder.
- **Find companies in a folder…** is for when a colleague has made one already. Point at the folder
  the companies are in; nothing is created.

## 3. Make a package

1. Click **New package…** (Ctrl+N), or drop the installer on the window.
2. Click **Choose installer…** and pick your file. Or click **From WinGet…**, search, and let winget
   download the installer.
3. Check the vendor, name and version adtwrap has read, and the architecture and language.
4. Leave **Install for** on *The computer (SYSTEM)*, unless the application only installs for one user.
5. Click **Create package**.

![The New package dialog with a WinGet search](images/new-package.png)

The package gets a folder of its own, `Vendor\Application\Version`, and is listed to the left. Click
the version and then **Open package**.

![7-Zip 24.09 picked in the list of packages](images/packages.png)

## 4. Go through the steps

![The General step, with the script to the right](images/general.png)

The steps to the left are numbered 01 to 11. adtwrap has filled in most of them from the installer. A
green tick means there is nothing to fix. The script that will be made is shown to the right and
changes as you do.

| Step | What to look at |
|---|---|
| General | Name, version, icon and the company's template |
| Source | The installer and other files the package brings |
| Actions | What runs at install, uninstall and repair. Add a step with **+ Step** or **Insert snippet…** |
| Detection | How the deployment tool sees that the application is installed |
| Upgrade | Earlier versions to remove first; see [New versions](new-versions.md) |
| Behaviour | What the user sees, and which programs are closed |
| Per user | Settings for each user of the computer |

For an MSI this is often right from the start. For an EXE, check the silent arguments of the install step
under *Actions*. Its detection rule is a placeholder until a [test](testing.md#detection-for-an-exe)
has shown what the installer adds.

Everything is saved as you work, and Ctrl+Z undoes.

## 5. Build

Open **Build** and click **Build** (Ctrl+B). What is wrong is listed first, with a link to the field.

![A finished build with its log](images/build.png)

The result is in the version's `Release` folder:

| Folder | What |
|---|---|
| `PSADT` | The package itself |
| `Detection` | The detection script |
| `Intune`, `SCCM`, `WorkspaceONE` | Files for the deployment tools you use |

Next: [Testing](testing.md)

## From the command line

`adtwrap.exe` does the same. The MSI puts it in the program's folder:

```powershell
cd "$env:ProgramFiles\adtwrap"
.\adtwrap company add --create Contoso D:\Packaging\Contoso
.\adtwrap new --winget 7zip.7zip
.\adtwrap index
```

`index` lists the packages. `build` and `test` take the package's `Project` folder, such as
`"D:\Packaging\Contoso\Igor Pavlov\7-Zip\24.09\Project"`. `.\adtwrap --help` lists every command.

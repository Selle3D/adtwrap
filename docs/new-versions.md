# New versions

## Make the next version

1. Click the version you have and then **New version from this…**, or drop the new installer on the
   window. adtwrap sees that the application has packages already and offers a new version.
2. Type the version and choose the new installer.
3. Go through the steps. Actions, detection, upgrade rules and your notes come from the earlier version.
4. Build and test.

The earlier version stays as it was.

## Remove the old version first

The **Upgrade** step lists earlier versions to remove. For an MSI adtwrap has already added a rule for
older versions of the same application. For an EXE, click **+ Older versions of this app**.

![A rule that removes older versions of 7-Zip](images/upgrade.png)

The older version is removed after the user has closed the application and before the new one is
installed. If it was installed by an EXE, write the uninstaller's silent arguments too, or it may wait for
an answer nobody can give. **Check on this computer** shows what the rules would find here, without
removing anything.

## Test the upgrade

On the **Test** step, choose the earlier version under **Install an earlier version first**. The report
tells whether it is still there after the install. Only versions that are built can be chosen.

```powershell
.\adtwrap test "D:\Packaging\Contoso\Igor Pavlov\7-Zip\25.01\Project" --previous 24.09
```

## Leave a note

Write what the next packager needs to know in `NOTES.md` on the **Documentation** step: how the installer
behaves and what you decided. The notes follow along to every new version.

## Find out that there is a new version

adtwrap does not look for new versions.
[Application Library](https://github.com/Selle3D/ApplicationLibrary), a separate program, keeps installers
from winget and Chocolatey, tells when there are newer ones and can hand an installer to adtwrap.

Next: [Working as a team](team.md)

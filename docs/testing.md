# Testing

A test starts an empty Windows Sandbox, installs the package as SYSTEM, as a real deployment does, and
uninstalls it again. Your own computer is not changed.

## Run a test

1. Build the package.
2. Open **Test** and leave the choices as they are: *Windows Sandbox*, *Install, then uninstall* and
   *Silent*.
3. Click **Run test**.

![A passed test, with each step and what it changed](images/test.png)

The run is followed under *Log*. Afterwards *Run details* shows each step with its exit code, its logs
and what it changed. Click an exit code to see what it means.

**Build and test** (Ctrl+Shift+B) does both.

## More to check

Turn these on under *Also check*:

| Check | What it proves |
|---|---|
| Uninstall when nothing is installed | The uninstall ends well even so |
| Install twice | Installing over itself succeeds and removes nothing |
| Repair | A missing program comes back |
| Start the app | The application starts and keeps running; a picture is saved |
| Install while the app runs | The install closes the application first |

## Leftovers

With **Check for leftovers** on, the test fails when the uninstall leaves files, registry entries, services
or scheduled tasks. For each of them you can:

- remove it: **Clean up what the uninstall left** suggests steps for what is clearly the package's own;
- let it be: ignore it for this package, or for the whole company when Windows itself made it.

## Detection for an EXE

An MSI has a product code to look for. An EXE does not, so its first detection rule is a placeholder. When
a test has installed the application, open **Detection** and use what the test found. Build and test once
more.

## Try it by hand

**Keep the sandbox open** leaves the sandbox as it is after the run. To install, look around and then
uninstall in the same sandbox, choose *Step by step in one sandbox (session)* under **How**.

Windows runs one sandbox at a time, and closing it throws away everything in it.

## Settings

*Settings > Test and sandbox* has the memory, the network and the checks a new test starts with.

- **The network is off** in the sandbox. Turn it on for installers that download something.
- **Unsigned MSI files wait about two minutes** in the sandbox while Smart App Control looks for an
  answer it cannot get without a network. **Turn off Smart App Control in Windows Sandbox** avoids the
  wait. It is turned off in the sandbox only, not on your computer.
- **On this machine** as the place really installs the application on your computer. Use it only on a
  test computer.

From the command line:

```powershell
.\adtwrap test "D:\Packaging\Contoso\Igor Pavlov\7-Zip\24.09\Project" --check reinstall,launch
```

It ends with 0 when the test passed.

Next: [Publishing](publishing.md)

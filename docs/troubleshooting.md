# Troubleshooting

## The program does not start

**Smart App Control** blocks programs that are not signed and not yet well known. The MSI installs, slowly
and without an error, but the window never opens. The portable zip is blocked too.

See *Windows Security > App & browser control > Smart App Control*. While it is on, adtwrap cannot be used
on that computer until it is signed. Turning Smart App Control off lowers the protection for the whole
computer, not only for this program, so think it through first, and ask whoever looks after the computer
if that is not you.

A company's own App Control or AppLocker rules can block it in the same way. Whoever manages them can allow
the program.

## Building

| What you see | What to do |
|---|---|
| Errors in the status bar | Click the number; it takes you to the field |
| The toolkit is not in the cache | Click **Fetch the toolkit now**, or build once with internet. Later builds work without |
| The build stops because a toolkit file has changed | Someone has changed the cache. Delete the folder shown in *Settings > Toolkit* and build again. Put your own functions in *Settings > Templates > Company functions* instead |
| The package is read-only | A colleague has it open, or you may not write in the folder. Ask them to close it, or take it over |

## Testing

**Windows Sandbox cannot be chosen.** It is not turned on; see [Getting started](getting-started.md#what-you-need).
Windows Home does not have it.

**The sandbox does not start.** Windows runs one at a time, so close the one that is open. The sandbox's
work folder must be on the computer's own disk and not under AppData.

**An MSI takes two minutes to install.** Smart App Control in the sandbox is waiting for an answer; see
[Testing](testing.md#settings).

**The install fails.** Click the exit code to see what it means, and read the logs under *Run details*.
They are also saved in the package's `Documentation\test-logs`. For an EXE, the silent arguments are the
usual cause; a setup that shows a window nobody can click waits until the test gives up.

**The installer needs the internet.** Turn on the network in *Settings > Test and sandbox*.

**The application needs something else first**, such as the Visual C++ runtime. Add its offline installer
with **Add prerequisite…** on the *Actions* step.

**The uninstall leaves something.** See [Leftovers](testing.md#leftovers).

**The app does not close when the install runs.** Add its program under *Processes to close* on the
*Behaviour* step, without `.exe`.

## Publishing

| What you see | What to do |
|---|---|
| The build is not current | Something changed after the build. Build again |
| An approval is missing | The company requires a reviewer; see [Four eyes](team.md#four-eyes) |
| Intune says you may not | Your role in Intune decides. Ask for the right to manage applications |
| Intune already has the version | It has been published before. Make a new version, or delete it in Intune first |
| Configuration Manager cannot be used | The console must be installed on the same computer |

## Proxy

adtwrap uses the proxy that Windows is set to use. A proxy that asks for a Windows sign-in of its own
(NTLM or Kerberos) is not supported when publishing to Intune; make the files with **Make upload files**
and add the application by hand.

## Still stuck?

Search the [issues](https://github.com/Selle3D/adtwrap/issues) or open a new one with the version
(`adtwrap --version`), what you did and the whole message. Leave out server names and user names. A security
problem is reported privately instead; see the [security policy](../SECURITY.md).

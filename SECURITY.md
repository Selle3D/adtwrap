# Reporting a security problem

Please do not open a public issue for a security problem. Report it privately on GitHub:
the repository's **Security** tab → **Report a vulnerability**.

Say which version of adtwrap you use, what an attacker needs (for example write access to the
company folder) and what they gain, and how to reproduce it. A small project file or
installer that shows the problem helps. Leave out passwords, certificates and anything of
your company's.

adtwrap is looked after by one person in their spare time. You can expect an answer within a
week or two, and to be told when a fix is released. Fixes are listed in
[CHANGELOG.md](CHANGELOG.md).

## Supported versions

Only the latest release gets fixes.

## What counts

- Code that runs, on the packager's computer or on the clients, because of a crafted
  installer, project file, company folder or Windows Sandbox result.
- A build that is published although it was changed after it was built or approved.
- Passwords or sign-ins that end up in a file, a log or a package.

Someone who may write to a company's `.adtwrap` folder decides that company's settings and
reviewers; that is by design. The README describes what approvals do and do not stop.

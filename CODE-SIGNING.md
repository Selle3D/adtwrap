# Code signing policy

**adtwrap is not signed yet.** The plan is to apply to the
[SignPath Foundation](https://signpath.org/), which signs open source projects free of charge.
This page says how signing will be done; it will say so here when releases are signed.

Until then, compare a download with `SHA256SUMS.txt` in the same release:

```powershell
Get-FileHash .\adtwrap_0.8.0_x64_en-US.msi -Algorithm SHA256
```

## What will be signed

- Only adtwrap's own files: `adtwrap.exe`, `adtwrap-gui.exe` and the MSI. Software from others in
  the package, such as PowerShell Editor Services, keeps its own publisher's signature.
- Only files built on GitHub from a version tag in this repository, by
  `.github/workflows/release.yml`. Files built on someone's own computer are not signed.
- Each release is approved by hand before it is signed.

## Who does what

| Role | Who |
| --- | --- |
| Author: may change the source code | [Selle3D](https://github.com/Selle3D) |
| Reviewer: reads every change proposed by someone else before it is merged | [Selle3D](https://github.com/Selle3D) |
| Approver: approves each release for signing | [Selle3D](https://github.com/Selle3D) |

## Privacy

See the [privacy policy](PRIVACY.md).

## Reporting a problem

If a signed file looks wrong or misused, report it as described in [SECURITY.md](SECURITY.md).

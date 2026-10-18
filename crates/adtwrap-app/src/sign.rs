//! Authenticode signing of the scripts adtwrap writes, with the company's certificate.
//!
//! The toolkit's own files come signed by its authors; adtwrap signs what it generates:
//! `Invoke-AppDeployToolkit.ps1` and the detection script. A certificate is found by
//! thumbprint in the user's or the machine's store, or read from a PFX file whose password is
//! kept in Windows Credential Manager. The password reaches PowerShell on standard input,
//! never on a command line.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use adtwrap_workspace::Company;
use adtwrap_workspace::company::SigningMethod;

use crate::{Error, Log, Result};

/// The Credential Manager entry for a company's PFX password.
pub fn pfx_secret(company: &str) -> String {
    adtwrap_workspace::secret::target(company, "pfx")
}

const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
try {
# Set-AuthenticodeSignature lives here; it is not always loaded on its own.
Import-Module Microsoft.PowerShell.Security
switch ($env:ADTWRAP_SIGN_METHOD) {
    'thumbprint' {
        $t = $env:ADTWRAP_SIGN_THUMBPRINT -replace '[^0-9A-Fa-f]', ''
        $cert = $null
        foreach ($location in 'CurrentUser', 'LocalMachine') {
            $store = New-Object System.Security.Cryptography.X509Certificates.X509Store('My', $location)
            $store.Open('ReadOnly')
            $cert = $store.Certificates | Where-Object { $_.Thumbprint -eq $t } | Select-Object -First 1
            $store.Close()
            if ($cert) { break }
        }
        if (-not $cert) { throw "No certificate with thumbprint $t in CurrentUser\My or LocalMachine\My." }
    }
    'pfx' {
        $pw = [Console]::In.ReadLine()
        $cert = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2(
            $env:ADTWRAP_SIGN_PFX, $pw, [System.Security.Cryptography.X509Certificates.X509KeyStorageFlags]::EphemeralKeySet)
    }
}
if (-not $cert.HasPrivateKey) { throw "The certificate $($cert.Subject) has no private key." }
foreach ($file in ($env:ADTWRAP_SIGN_FILES -split "`n")) {
    $sign = @{ FilePath = $file; Certificate = $cert; HashAlgorithm = 'SHA256' }
    if ($env:ADTWRAP_SIGN_TIMESTAMP) { $sign.TimestampServer = $env:ADTWRAP_SIGN_TIMESTAMP }
    $r = Set-AuthenticodeSignature @sign
    if ($r.Status -ne 'Valid') { throw "${file}: $($r.StatusMessage)" }
    "signed $file by $($cert.Subject)"
}
} catch {
    # Under -EncodedCommand, errors on standard error arrive as CLIXML; say it plainly.
    "adtwrap-error: $($_.Exception.Message)"
    exit 1
}
"#;

/// Whether the company wants builds signed.
pub fn enabled(company: &Company) -> bool {
    company.config.signing.method != SigningMethod::None
}

/// Signs `files` with the company's certificate.
pub fn sign(company: &Company, files: &[PathBuf], log: Log<'_>) -> Result<()> {
    let s = &company.config.signing;
    let mut cmd = adtwrap_process::powershell_command();
    // Started from PowerShell 7, Windows PowerShell would inherit its module path and load
    // PowerShell 7's security module, which it cannot.
    cmd.env_remove("PSModulePath");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &adtwrap_psadt::encode_command(SCRIPT),
    ]);
    let files: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
    cmd.env("ADTWRAP_SIGN_FILES", files.join("\n"));
    if let Some(ts) = s
        .timestamp_server
        .as_deref()
        .filter(|t| !t.trim().is_empty())
    {
        cmd.env("ADTWRAP_SIGN_TIMESTAMP", ts.trim());
    }
    let password = match s.method {
        SigningMethod::None => return Ok(()),
        SigningMethod::TrustedSigning => {
            return Err(Error::Other(
                "Azure Trusted Signing is not supported yet; use a thumbprint or a PFX file".into(),
            ));
        }
        SigningMethod::Thumbprint => {
            let t = s
                .thumbprint
                .as_deref()
                .filter(|t| !t.trim().is_empty())
                .ok_or_else(|| {
                    Error::Other("signing: the company has no certificate thumbprint".into())
                })?;
            cmd.env("ADTWRAP_SIGN_METHOD", "thumbprint")
                .env("ADTWRAP_SIGN_THUMBPRINT", t);
            None
        }
        SigningMethod::Pfx => {
            let pfx = s
                .pfx_path
                .as_deref()
                .filter(|p| !p.trim().is_empty())
                .ok_or_else(|| Error::Other("signing: the company has no PFX file".into()))?;
            let pfx = company_path(company, pfx);
            let pw = adtwrap_workspace::secret::get(&pfx_secret(&company.name))?.ok_or_else(|| {
                Error::Other(format!(
                    "signing: no PFX password for {} in Credential Manager; set it under the company's code signing",
                    company.name
                ))
            })?;
            cmd.env("ADTWRAP_SIGN_METHOD", "pfx")
                .env("ADTWRAP_SIGN_PFX", pfx);
            Some(pw)
        }
    };
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| Error::Other(format!("signing: powershell.exe: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{}", password.unwrap_or_default());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| Error::Other(format!("signing: {e}")))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut error = None;
    for line in stdout.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match line.strip_prefix("adtwrap-error: ") {
            Some(e) => error = Some(e.to_string()),
            None => log(line),
        }
    }
    if !out.status.success() {
        let why = error.unwrap_or_else(|| "Set-AuthenticodeSignature failed".into());
        return Err(Error::Other(format!("signing: {why}")));
    }
    Ok(())
}

/// A path in company settings: absolute, or relative to `<root>\.adtwrap`.
fn company_path(company: &Company, p: &str) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() {
        path.into()
    } else {
        company.meta_dir().join(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn company(method: SigningMethod) -> Company {
        let tmp = std::env::temp_dir();
        let mut c = Company {
            name: "Contoso".into(),
            root: tmp,
            config: Default::default(),
        };
        c.config.signing.method = method;
        c
    }

    #[test]
    fn unsigned_unless_asked() {
        assert!(!enabled(&company(SigningMethod::None)));
        assert!(enabled(&company(SigningMethod::Thumbprint)));
        sign(&company(SigningMethod::None), &[], &mut |_| {}).unwrap();
    }

    #[test]
    fn missing_settings_are_explained() {
        let e = sign(&company(SigningMethod::Thumbprint), &[], &mut |_| {}).unwrap_err();
        assert!(e.to_string().contains("thumbprint"));
        let e = sign(&company(SigningMethod::TrustedSigning), &[], &mut |_| {}).unwrap_err();
        assert!(e.to_string().contains("Trusted Signing"));
    }

    /// An unknown thumbprint reaches PowerShell and comes back as a readable error.
    #[test]
    fn unknown_certificate_is_reported() {
        let mut c = company(SigningMethod::Thumbprint);
        c.config.signing.thumbprint =
            Some("00 11 22 33 44 55 66 77 88 99 AA BB CC DD EE FF 00 11 22 33".into());
        let f = tempfile::NamedTempFile::with_suffix(".ps1").unwrap();
        let e = sign(&c, &[f.path().into()], &mut |_| {}).unwrap_err();
        assert!(e.to_string().contains("No certificate"), "{e}");
    }

    /// Signs with a real certificate when one is named in ADTWRAP_TEST_CERT (a thumbprint
    /// of a code signing certificate in CurrentUser\My).
    #[test]
    fn signs_with_a_real_certificate() {
        let Ok(thumb) = std::env::var("ADTWRAP_TEST_CERT") else {
            return;
        };
        let mut c = company(SigningMethod::Thumbprint);
        c.config.signing.thumbprint = Some(thumb);
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.ps1");
        std::fs::write(&f, "'hello'\r\n").unwrap();
        let mut lines = Vec::new();
        sign(&c, std::slice::from_ref(&f), &mut |l| {
            lines.push(l.to_string())
        })
        .unwrap();
        assert!(
            std::fs::read_to_string(&f)
                .unwrap()
                .contains("SIG # Begin signature block")
        );
    }
}

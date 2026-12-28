//! The company's reviewers: whose approvals count where the company requires one. The list is
//! in `company.toml`, so whoever may write in `.adtwrap` decides it, and it names each
//! reviewer's certificate by its SHA-256. A packager who can write in the package folders
//! but not there can neither add a reviewer nor sign as one.

use adtwrap_workspace::Company;
use adtwrap_workspace::company::Reviewer;
use serde::Serialize;

use crate::{Env, Error, Result};

/// `text` as a SHA-256 fingerprint: 64 hexadecimal digits in lower case. Spaces and colons,
/// as other tools show them, are left out.
pub fn fingerprint(text: &str) -> Result<String> {
    let f: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ':')
        .collect::<String>()
        .to_ascii_lowercase();
    if f.len() == 64 && f.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(f)
    } else {
        Err(Error::Other(
            "give the certificate's SHA-256 fingerprint, 64 hexadecimal digits, as adtwrap shows it to the reviewer (a thumbprint in Windows is SHA-1 and too short)".into(),
        ))
    }
}

/// Adds a reviewer to the company's list, and gives the company as it is then.
pub fn add(company: &Company, name: &str, account: &str, certificate: &str) -> Result<Company> {
    let (name, account) = (name.trim(), account.trim());
    if name.is_empty() {
        return Err(Error::Other("give the reviewer's name".into()));
    }
    if !account
        .split_once('\\')
        .is_some_and(|(d, u)| !d.trim().is_empty() && !u.trim().is_empty() && !u.contains('\\'))
    {
        return Err(Error::Other(format!(
            "{account} is not a Windows account such as CONTOSO\\user"
        )));
    }
    let certificate = fingerprint(certificate)?;
    change(company, |c| {
        if let Some(r) = c
            .config
            .reviewers
            .iter()
            .find(|r| r.certificate_sha256.eq_ignore_ascii_case(&certificate))
        {
            return Err(Error::Other(format!(
                "that certificate is {}'s already",
                r.name
            )));
        }
        if c.config.company_id.is_none() {
            c.config.company_id = Some(crate::random_id()?);
        }
        c.config.reviewers.push(Reviewer {
            name: name.into(),
            account: account.into(),
            certificate_sha256: certificate,
        });
        Ok(())
    })
}

/// Takes the reviewer with this certificate off the list; what they approved with it no
/// longer counts.
pub fn remove(company: &Company, certificate: &str) -> Result<Company> {
    let certificate = fingerprint(certificate)?;
    change(company, |c| {
        let before = c.config.reviewers.len();
        c.config
            .reviewers
            .retain(|r| !r.certificate_sha256.eq_ignore_ascii_case(&certificate));
        if c.config.reviewers.len() == before {
            return Err(Error::Other("no reviewer has that certificate".into()));
        }
        Ok(())
    })
}

/// Reads, changes and writes the settings in the company's turn, so a colleague's change at
/// the same moment stays.
fn change(company: &Company, f: impl FnOnce(&mut Company) -> Result<()>) -> Result<Company> {
    let _turn = adtwrap_workspace::lock::company(&company.root)?;
    let mut c = Company::open(&company.name, &company.root)?;
    f(&mut c)?;
    c.save()?;
    Ok(c)
}

/// The certificate the current user signs approvals with, for whoever keeps the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MyCertificate {
    pub account: String,
    pub sha256: String,
    /// `yyyy-MM-dd`
    pub expires: String,
}

/// Finds the certificate adtwrap made for this user, or makes one: in the user's own store,
/// with a key that cannot be exported. One that ends within a month is replaced by a new
/// one, which must be added to the list too.
const CERTIFICATE: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
try {
$name = 'adtwrap approval'
$store = New-Object System.Security.Cryptography.X509Certificates.X509Store('My', 'CurrentUser')
$store.Open('ReadOnly')
$cert = $store.Certificates |
    Where-Object { $_.FriendlyName -eq $name -and $_.HasPrivateKey -and $_.NotAfter -gt (Get-Date).AddDays(30) } |
    Sort-Object -Property NotAfter -Descending | Select-Object -First 1
$store.Close()
if (-not $cert) {
    $who = $env:ADTWRAP_ACCOUNT -replace '["\r\n]', ''
    $new = @{
        Type = 'Custom'
        Subject = "CN=`"adtwrap approval $who`""
        FriendlyName = $name
        KeyAlgorithm = 'RSA'
        KeyLength = 3072
        HashAlgorithm = 'SHA256'
        KeyUsage = 'DigitalSignature'
        KeyExportPolicy = 'NonExportable'
        CertStoreLocation = 'Cert:\CurrentUser\My'
        NotAfter = (Get-Date).AddYears(2)
    }
    $cert = New-SelfSignedCertificate @new
}
$sha = [System.Security.Cryptography.SHA256]::Create().ComputeHash($cert.RawData)
'adtwrap-certificate: ' + [System.BitConverter]::ToString($sha).Replace('-', '') + ' ' +
    $cert.NotAfter.ToString('yyyy-MM-dd', [System.Globalization.CultureInfo]::InvariantCulture)
} catch {
    "adtwrap-error: $($_.Exception.Message)"
    exit 1
}
"#;

/// The current user's certificate for approvals, made when there is none.
pub fn my_certificate(env: &Env) -> Result<MyCertificate> {
    let out = adtwrap_process::powershell_command()
        // As in `sign`: PowerShell 7's module path would load modules this one cannot.
        .env_remove("PSModulePath")
        .env("ADTWRAP_ACCOUNT", &env.account)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &adtwrap_psadt::encode_command(CERTIFICATE),
        ])
        .output()
        .map_err(|e| Error::Other(format!("powershell.exe: {e}")))?;
    let text = adtwrap_process::text(&out.stdout);
    let line = |prefix: &str| text.lines().find_map(|l| l.trim().strip_prefix(prefix));
    let made = line("adtwrap-certificate: ")
        .and_then(|l| l.split_once(' '))
        .and_then(|(sha, expires)| Some((fingerprint(sha).ok()?, expires.to_string())));
    let Some((sha256, expires)) = made else {
        return Err(Error::Other(format!(
            "the certificate could not be made: {}",
            line("adtwrap-error: ").unwrap_or("PowerShell gave no answer")
        )));
    };
    Ok(MyCertificate {
        account: env.account.clone(),
        sha256,
        expires,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewers_are_added_and_removed_by_certificate() {
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        let shown = "AB:".repeat(31) + "AB";
        assert!(add(&company, "B", r"CONTOSO\b", "abcd").is_err());
        assert!(add(&company, "B", "b", &shown).is_err());
        assert!(add(&company, "B", r"\b", &shown).is_err());
        assert!(add(&company, " ", r"CONTOSO\b", &shown).is_err());
        let c = add(&company, " B. Reviewer ", r"CONTOSO\b", &shown).unwrap();
        assert_eq!(c.config.reviewers[0].name, "B. Reviewer");
        assert_eq!(c.config.reviewers[0].certificate_sha256, "ab".repeat(32));
        let id = c.config.company_id.clone().unwrap();
        // One certificate is one person's.
        assert!(add(&company, "C", r"CONTOSO\c", &shown).is_err());
        let c = add(&company, "C", r"CONTOSO\c", &"cd".repeat(32)).unwrap();
        assert_eq!(c.config.company_id.as_deref(), Some(id.as_str()));

        // Written so that it reads back the same.
        let read = Company::open("Contoso", &company.root).unwrap();
        assert_eq!(read.config, c.config);
        let c = remove(&company, &shown).unwrap();
        assert_eq!(c.config.reviewers.len(), 1);
        assert!(remove(&company, &shown).is_err());
    }
}

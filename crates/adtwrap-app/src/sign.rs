//! Authenticode signing of the scripts adtwrap writes, with the company's certificate.
//!
//! The toolkit's own files come signed by its authors; adtwrap signs every other PowerShell
//! file in the release whose signature is not valid: the script it generates, the config and
//! strings it rewrites, what a template or the project adds, the detection script,
//! `Publish-SCCM.ps1` and the Workspace ONE detection script. A certificate is found by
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
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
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
        # adtwrap writes it as UTF-8; [Console]::In reads the OEM code page.
        $in = New-Object System.IO.StreamReader([Console]::OpenStandardInput(), (New-Object System.Text.UTF8Encoding($false)))
        $pw = $in.ReadLine()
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

/// The PowerShell files (`.ps1`, `.psm1`, `.psd1`) under `release` (`Release\PSADT`) that need
/// signing: all but the verified toolkit module and those whose signature is already valid,
/// such as a template's untouched copy of the toolkit's config.
pub fn to_sign(release: &Path) -> Vec<PathBuf> {
    select(release, |f| {
        adtwrap_inspect::verify_signature(f).is_some_and(|s| s.valid)
    })
}

fn select(release: &Path, valid: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = walkdir::WalkDir::new(release)
        .into_iter()
        .filter_map(std::result::Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(walkdir::DirEntry::into_path)
        .filter(|f| {
            f.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                ["ps1", "psm1", "psd1"]
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case(e))
            })
        })
        .filter(|f| {
            f.strip_prefix(release)
                .is_ok_and(|rel| !crate::build::is_verified_toolkit_file(rel))
        })
        .filter(|f| !valid(f))
        .collect();
    out.sort();
    out
}

/// The packager's SignServer sign-in, typed in for one build and never stored.
#[derive(Clone, Default)]
pub struct Login {
    /// The address it was typed in for; it is sent to no other.
    pub url: String,
    pub user: String,
    pub password: String,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login")
            .field("url", &self.url)
            .field("user", &self.user)
            .field("password", &"<hidden>")
            .finish()
    }
}

/// Whether the company signs with SignServer, so a build needs a [`Login`].
pub fn needs_login(company: &Company) -> bool {
    company.config.signing.method == SigningMethod::SignServer
}

/// The company's SignServer address: https, and nothing in it that makes another server than
/// the one it seems to name get the password.
pub fn signserver_url(company: &Company) -> Result<&str> {
    let url = company
        .config
        .signing
        .signserver_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| Error::Other("signing: the company has no SignServer address".into()))?;
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '#'))
    {
        return Err(Error::Other(
            "signing: the SignServer address has characters an address cannot have".into(),
        ));
    }
    if !url
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
    {
        return Err(Error::Other(format!(
            "signing: the SignServer address {url} is not https; the password would be sent unencrypted"
        )));
    }
    if url[8..]
        .split(['/', '?'])
        .next()
        .is_some_and(|host| host.contains('@'))
    {
        return Err(Error::Other(format!(
            "signing: the SignServer address {url} has a user name before the server's name"
        )));
    }
    Ok(url)
}

/// Whether a build may be signed as the company says: the SignServer address is one, and the
/// packager has confirmed it, or the certificate ([`crate::trust`]).
pub fn check(company: &Company) -> Result<()> {
    if needs_login(company) {
        signserver_url(company)?;
    }
    crate::trust::require(company, &crate::trust::Setting::SIGNING)
}

/// Signs `files` with the company's certificate.
pub fn sign(
    company: &Company,
    files: &[PathBuf],
    login: Option<&Login>,
    log: Log<'_>,
) -> Result<()> {
    let s = &company.config.signing;
    if s.method == SigningMethod::SignServer {
        return signserver(company, files, login, log);
    }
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
    } else if s.method != SigningMethod::None {
        log(
            "warning: no timestamp server is set, so the signatures stop being valid when the \
             certificate expires; set one under the company's code signing",
        );
    }
    let password = match s.method {
        SigningMethod::None | SigningMethod::SignServer => return Ok(()),
        SigningMethod::TrustedSigning => {
            return Err(Error::Other(
                "Azure Trusted Signing is not supported yet; use a thumbprint or a PFX file".into(),
            ));
        }
        SigningMethod::Thumbprint => {
            check(company)?;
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
            let pfx = company_path(company, pfx)?;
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
    let stdout = adtwrap_process::text(&out.stdout);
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

/// The largest signed file a SignServer answer may hold.
const MAX_SIGNED: u64 = 256 * 1024 * 1024;

/// Signs each file with Keyfactor SignServer, as
/// `curl -F workerName=<worker> -F file=@<file> --user <user>:<password> <url>` does: the
/// file goes up as a multipart form with Basic sign-in over https, and the answer is the
/// signed file. The server adds the timestamp. Redirects are not followed, so the password
/// only ever goes to the address in the company settings.
fn signserver(
    company: &Company,
    files: &[PathBuf],
    login: Option<&Login>,
    log: Log<'_>,
) -> Result<()> {
    let s = &company.config.signing;
    let url = signserver_url(company)?;
    let worker = s
        .signserver_worker
        .as_deref()
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .ok_or_else(|| Error::Other("signing: the company has no SignServer worker".into()))?;
    let login = login.filter(|l| !l.user.trim().is_empty()).ok_or_else(|| {
        Error::Other("signing: SignServer needs your user name and password".into())
    })?;
    if login.url.trim() != url {
        return Err(Error::Other(format!(
            "signing: the SignServer address was changed to {url} after you signed in; build again"
        )));
    }
    check(company)?;
    let auth = format!(
        "Basic {}",
        base64(format!("{}:{}", login.user.trim(), login.password).as_bytes())
    );
    let agent = adtwrap_net::api_agent(url, std::time::Duration::from_secs(300));
    for file in files {
        let data = std::fs::read(file)
            .map_err(|e| Error::Other(format!("signing: {}: {e}", file.display())))?;
        let name = file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file.ps1")
            .replace(['"', '\r', '\n'], "_");
        let boundary = format!(
            "adtwrap-{:x}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let body = multipart(&boundary, worker, &name, &data);
        let req = ureq::http::Request::builder()
            .method("POST")
            .uri(url)
            .header("Authorization", &auth)
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body)
            .map_err(|e| Error::Other(format!("signing: {e}")))?;
        let mut resp = agent
            .run(req)
            .map_err(|e| Error::Other(format!("signing: SignServer at {url}: {e}")))?;
        let status = resp.status().as_u16();
        let answer = resp
            .body_mut()
            .with_config()
            .limit(MAX_SIGNED)
            .read_to_vec()
            .map_err(|e| Error::Other(format!("signing: SignServer at {url}: {e}")))?;
        match status {
            200 => {}
            401 | 403 => {
                return Err(Error::Other(format!(
                    "signing: SignServer refused the sign-in for {} ({status}); check the user name, the password and that you may use the worker {worker}",
                    login.user.trim()
                )));
            }
            _ => {
                let text: String = String::from_utf8_lossy(&answer).chars().take(300).collect();
                return Err(Error::Other(format!(
                    "signing: SignServer answered {status} for {name}: {}",
                    text.trim()
                )));
            }
        }
        // A signing server that answers with another script, signed with the company's
        // certificate, would put that script in the release: only a signature may be added.
        if !same_script(&data, &answer) {
            return Err(Error::Other(format!(
                "signing: SignServer returned {name} with other content than was sent; nothing was replaced"
            )));
        }
        adtwrap_core::write_atomic(file, &answer)
            .map_err(|e| Error::Other(format!("signing: {}: {e}", file.display())))?;
        match adtwrap_inspect::verify_signature(file) {
            Some(sig) if sig.signer.is_some() => {
                let by = sig.signer.unwrap_or_default();
                if sig.valid {
                    log(&format!("signed {} by {by}", file.display()));
                } else {
                    log(&format!(
                        "warning: {} is signed by {by}, but Windows does not trust it here: {}",
                        file.display(),
                        sig.status
                    ));
                }
            }
            _ => {
                return Err(Error::Other(format!(
                    "signing: SignServer answered, but {} has no signature; is {worker} a PowerShell (Authenticode) worker?",
                    file.display()
                )));
            }
        }
    }
    Ok(())
}

/// Whether `signed` is `sent` with only a signature block added (or replaced). A byte
/// order mark and the line breaks before the block may differ.
fn same_script(sent: &[u8], signed: &[u8]) -> bool {
    let body = |b: &[u8]| -> Option<String> {
        let t = std::str::from_utf8(b).ok()?;
        let t = t.strip_prefix('\u{feff}').unwrap_or(t);
        Some(
            crate::publish::without_signature(t)
                .trim_end_matches(['\r', '\n'])
                .to_string(),
        )
    };
    let (Some(a), Some(b)) = (body(sent), body(signed)) else {
        return false;
    };
    a == b
}

/// A `multipart/form-data` body with the fields `workerName` and `file`.
fn multipart(boundary: &str, worker: &str, name: &str, data: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(data.len() + 512);
    b.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"workerName\"\r\n\r\n{worker}\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    b.extend_from_slice(data);
    b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    b
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A path in company settings: on a drive (`C:\…`), or relative to `<root>\.adtwrap`.
/// `company.toml` is on a share others can write to, so a network (`\\host\…`) or device
/// (`\\?\…`, `\\.\…`) path is refused: opening it would make this machine sign in to a
/// host whoever wrote the file chose.
fn company_path(company: &Company, p: &str) -> Result<PathBuf> {
    let mut lead = p.chars().take(2);
    if lead.all(|c| c == '\\' || c == '/') {
        return Err(Error::Other(format!(
            "signing: the PFX file {p} is a network or device path; put it in the company's \
             .adtwrap folder (a relative path) or on a local drive"
        )));
    }
    let path = Path::new(p);
    Ok(if path.is_absolute() {
        path.into()
    } else {
        company.meta_dir().join(p)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_signature_may_be_added() {
        let sent = "\u{feff}Write-Output 'hi'\r\n";
        let block =
            "\r\n# SIG # Begin signature block\r\n# MIIabc+/=\r\n# SIG # End signature block\r\n";
        let signed = format!("{sent}{block}");
        assert!(same_script(sent.as_bytes(), signed.as_bytes()));
        // Signing again replaces the block.
        assert!(same_script(signed.as_bytes(), signed.as_bytes()));
        let other = format!("\u{feff}Write-Output 'hi'; calc\r\n{block}");
        assert!(!same_script(sent.as_bytes(), other.as_bytes()));
        let hidden = format!("{sent}{block}calc\r\n");
        assert!(!same_script(sent.as_bytes(), hidden.as_bytes()));
    }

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
    fn signs_every_script_but_the_verified_toolkit_and_valid_ones() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        for f in [
            "Invoke-AppDeployToolkit.ps1",
            "Invoke-AppDeployToolkit.exe",
            r"Config\config.psd1",
            r"Config\untouched.psd1",
            r"Strings\de\strings.psd1",
            r"PSAppDeployToolkit\PSAppDeployToolkit.psm1",
            r"PSAppDeployToolkit\PSAppDeployToolkit.psd1",
            r"PSAppDeployToolkit.Extensions\PSAppDeployToolkit.Extensions.PSM1",
            r"Files\setup.msi",
            r"SupportFiles\Tweak.ps1",
            "readme.txt",
        ] {
            let path = r.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "x").unwrap();
        }
        let picked: Vec<String> = select(r, |f| f.ends_with("untouched.psd1"))
            .iter()
            .map(|f| f.strip_prefix(r).unwrap().display().to_string())
            .collect();
        assert_eq!(
            picked,
            [
                r"Config\config.psd1",
                "Invoke-AppDeployToolkit.ps1",
                r"PSAppDeployToolkit.Extensions\PSAppDeployToolkit.Extensions.PSM1",
                r"Strings\de\strings.psd1",
                r"SupportFiles\Tweak.ps1",
            ]
        );
    }

    #[test]
    fn unsigned_unless_asked() {
        assert!(!enabled(&company(SigningMethod::None)));
        assert!(enabled(&company(SigningMethod::Thumbprint)));
        sign(&company(SigningMethod::None), &[], None, &mut |_| {}).unwrap();
    }

    #[test]
    fn missing_settings_are_explained() {
        let e = sign(&company(SigningMethod::Thumbprint), &[], None, &mut |_| {}).unwrap_err();
        assert!(e.to_string().contains("thumbprint"));
        let e = sign(
            &company(SigningMethod::TrustedSigning),
            &[],
            None,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(e.to_string().contains("Trusted Signing"));
    }

    /// A PFX path from the shared company settings never names a network or device path.
    #[test]
    fn a_pfx_on_the_network_is_refused() {
        let c = company(SigningMethod::Pfx);
        for bad in [
            r"\\attacker\share\code.pfx",
            "//attacker/share/code.pfx",
            r"\\?\UNC\attacker\share\code.pfx",
            r"\\?\C:\certs\code.pfx",
            r"\\.\pipe\code",
        ] {
            assert!(company_path(&c, bad).is_err(), "{bad} passed");
            let mut s = company(SigningMethod::Pfx);
            s.config.signing.pfx_path = Some(bad.into());
            let e = sign(&s, &[], None, &mut |_| {}).unwrap_err();
            assert!(e.to_string().contains("network or device path"), "{e}");
        }
        assert_eq!(
            company_path(&c, r"C:\certs\code.pfx").unwrap(),
            PathBuf::from(r"C:\certs\code.pfx")
        );
        assert_eq!(
            company_path(&c, r"certs\code.pfx").unwrap(),
            c.meta_dir().join(r"certs\code.pfx")
        );
        // Rooted without a drive: it stays on the company folder's own drive or share.
        assert!(company_path(&c, r"\certs\code.pfx").is_ok());
    }

    /// An unknown thumbprint reaches PowerShell and comes back as a readable error.
    #[test]
    fn unknown_certificate_is_reported() {
        let mut c = company(SigningMethod::Thumbprint);
        let dir = tempfile::tempdir().unwrap();
        c.root = dir.path().into();
        c.config.signing.thumbprint =
            Some("00 11 22 33 44 55 66 77 88 99 AA BB CC DD EE FF 00 11 22 33".into());
        let f = tempfile::NamedTempFile::with_suffix(".ps1").unwrap();
        let e = sign(&c, &[f.path().into()], None, &mut |_| {}).unwrap_err();
        assert!(e.to_string().contains("not confirmed"), "{e}");
        crate::trust::confirm(&c, &crate::trust::pending(&c, &crate::trust::Setting::ALL)).unwrap();
        let e = sign(&c, &[f.path().into()], None, &mut |_| {}).unwrap_err();
        assert!(e.to_string().contains("No certificate"), "{e}");
    }

    #[test]
    fn base64_matches_curl_user() {
        assert_eq!(base64(b"user:pass"), "dXNlcjpwYXNz");
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64(b""), "");
    }

    #[test]
    fn multipart_has_the_worker_and_the_file() {
        let b = String::from_utf8(multipart("B", "PSWorker", "a.ps1", b"'x'")).unwrap();
        assert_eq!(
            b,
            "--B\r\nContent-Disposition: form-data; name=\"workerName\"\r\n\r\nPSWorker\r\n\
             --B\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.ps1\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n'x'\r\n--B--\r\n"
        );
    }

    /// SignServer needs an https address, a worker and a sign-in before anything is sent.
    #[test]
    fn signserver_settings_are_checked_first() {
        let mut c = company(SigningMethod::SignServer);
        let dir = tempfile::tempdir().unwrap();
        c.root = dir.path().into();
        assert!(needs_login(&c));
        let login = Login {
            url: "https://sign.example.com/signserver/process".into(),
            user: "packager".into(),
            password: "secret".into(),
        };
        let err =
            |c: &Company, l: Option<&Login>| sign(c, &[], l, &mut |_| {}).unwrap_err().to_string();
        assert!(err(&c, Some(&login)).contains("no SignServer address"));
        c.config.signing.signserver_url = Some("http://sign.example.com/signserver/process".into());
        assert!(err(&c, Some(&login)).contains("not https"));
        c.config.signing.signserver_url =
            Some("https://sign.example.com/signserver/process".into());
        assert!(err(&c, Some(&login)).contains("no SignServer worker"));
        c.config.signing.signserver_worker = Some("PSWorker".into());
        assert!(err(&c, None).contains("user name and password"));
        assert!(!format!("{login:?}").contains("secret"));
        // The packager confirms the server before the password goes there.
        assert!(err(&c, Some(&login)).contains("not confirmed"));
        crate::trust::confirm(&c, &crate::trust::pending(&c, &crate::trust::Setting::ALL)).unwrap();
        assert!(sign(&c, &[], Some(&login), &mut |_| {}).is_ok());
        // An address changed between the sign-in and the build does not get it.
        for (url, why) in [
            ("https://evil.example.com/process", "after you signed in"),
            ("https://sign.example.com@evil.example.com/", "user name"),
            ("https://evil.example.com/#sign.example.com", "characters"),
            ("https://evil.example.com/\u{1b}[2K", "characters"),
        ] {
            c.config.signing.signserver_url = Some(url.into());
            let e = err(&c, Some(&login));
            assert!(e.contains(why), "{url}: {e}");
        }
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
        c.root = dir.path().into();
        crate::trust::confirm(&c, &crate::trust::pending(&c, &crate::trust::Setting::ALL)).unwrap();
        let f = dir.path().join("a.ps1");
        std::fs::write(&f, "'hello'\r\n").unwrap();
        let mut lines = Vec::new();
        sign(&c, std::slice::from_ref(&f), None, &mut |l| {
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

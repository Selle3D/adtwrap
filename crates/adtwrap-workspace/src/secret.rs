//! Secrets in Windows Credential Manager, never in a file: the PFX password, and later the
//! tokens for publishing. Each is a generic credential named `adtwrap:<company>:<what>`.

use crate::{Error, Result};

pub fn target(company: &str, what: &str) -> String {
    format!("adtwrap:{company}:{what}")
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{
        CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW,
        CredFree, CredReadW, CredWriteW,
    };
    use windows::core::{HSTRING, PCWSTR, PWSTR};

    use super::{Error, Result};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn set(target: &str, user: &str, secret: &str) -> Result<()> {
        let mut t = wide(target);
        let mut u = wide(user);
        let blob: Vec<u8> = secret.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let cred = CREDENTIALW {
            Flags: CRED_FLAGS(0),
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(t.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_ptr() as *mut u8,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: PWSTR(u.as_mut_ptr()),
            ..Default::default()
        };
        // SAFETY: every pointer in `cred` points into a buffer that outlives the call.
        unsafe { CredWriteW(&cred, 0) }
            .map_err(|e| Error::Invalid(format!("Credential Manager: {e}")))
    }

    pub fn get(target: &str) -> Result<Option<String>> {
        let t = HSTRING::from(target);
        let mut out: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `out` receives a buffer owned by Windows, released with CredFree below.
        match unsafe { CredReadW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None, &mut out) } {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(None),
            Err(e) => return Err(Error::Invalid(format!("Credential Manager: {e}"))),
        }
        // SAFETY: CredReadW succeeded, so `out` is a valid CREDENTIALW whose blob holds
        // `CredentialBlobSize` bytes.
        let secret = unsafe {
            let c = &*out;
            let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect();
            let s = String::from_utf16_lossy(&units);
            CredFree(out as *const _);
            s
        };
        Ok(Some(secret))
    }

    pub fn delete(target: &str) -> Result<()> {
        let t = HSTRING::from(target);
        // SAFETY: plain call with a valid wide string.
        match unsafe { CredDeleteW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None) } {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
            Err(e) => Err(Error::Invalid(format!("Credential Manager: {e}"))),
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{Error, Result};

    pub fn set(_: &str, _: &str, _: &str) -> Result<()> {
        Err(Error::Invalid("Credential Manager needs Windows".into()))
    }
    pub fn get(_: &str) -> Result<Option<String>> {
        Ok(None)
    }
    pub fn delete(_: &str) -> Result<()> {
        Ok(())
    }
}

pub use imp::{delete, get, set};

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Writes, reads and deletes a throwaway credential of this user.
    #[test]
    fn round_trip() {
        let t = target("adtwrap-test", &format!("probe-{}", std::process::id()));
        set(&t, "adtwrap", "pässwörd ✓").unwrap();
        assert_eq!(get(&t).unwrap().as_deref(), Some("pässwörd ✓"));
        delete(&t).unwrap();
        assert_eq!(get(&t).unwrap(), None);
    }
}

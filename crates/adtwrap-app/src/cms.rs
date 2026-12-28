//! Detached PKCS #7 signatures over a few bytes, with a certificate in the user's own store:
//! what an approval is signed with. Windows does the cryptography, so a key on a smart card
//! or in the TPM works as one kept in Windows does.
//!
//! A signature says only which certificate made it. Whether that one counts is for the
//! caller to say, by its SHA-256: no chain is built and no root is trusted here.

use windows::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, CERT_CONTEXT, CERT_OPEN_STORE_FLAGS,
    CERT_QUERY_ENCODING_TYPE, CERT_STORE_OPEN_EXISTING_FLAG, CERT_STORE_PROV_SYSTEM_W,
    CERT_STORE_READONLY_FLAG, CERT_SYSTEM_STORE_CURRENT_USER, CRYPT_SIGN_MESSAGE_PARA,
    CRYPT_VERIFY_MESSAGE_PARA, CertCloseStore, CertDuplicateCertificateContext,
    CertEnumCertificatesInStore, CertFreeCertificateContext, CertOpenStore, CertVerifyTimeValidity,
    CryptSignMessage, CryptVerifyDetachedMessageSignature, HCERTSTORE, PKCS_7_ASN_ENCODING,
    X509_ASN_ENCODING, szOID_NIST_sha256,
};
use windows::core::{HSTRING, PSTR};

use crate::{Error, Result};

const ENCODING: u32 = X509_ASN_ENCODING.0 | PKCS_7_ASN_ENCODING.0;

/// A certificate Windows gave out, given back when dropped.
struct Cert(*const CERT_CONTEXT);

impl Cert {
    fn sha256(&self) -> String {
        // SAFETY: the context is valid for as long as `self`, and names its encoded bytes
        // and their length.
        let der = unsafe {
            std::slice::from_raw_parts((*self.0).pbCertEncoded, (*self.0).cbCertEncoded as usize)
        };
        crate::sha256(der)
    }

    /// Whether today is within the certificate's own dates.
    fn in_date(&self) -> bool {
        // SAFETY: the context is valid for as long as `self`; no time given means now.
        unsafe { CertVerifyTimeValidity(None, (*self.0).pCertInfo) == 0 }
    }
}

impl Drop for Cert {
    fn drop(&mut self) {
        // SAFETY: `self` owns one reference to the context, released once, here.
        unsafe {
            let _ = CertFreeCertificateContext(Some(self.0));
        }
    }
}

/// The certificates to sign with, the best first. Their store stays open: a key held in
/// memory goes with it.
pub struct Signer {
    certs: Vec<Cert>,
    store: HCERTSTORE,
}

impl Drop for Signer {
    fn drop(&mut self) {
        // SAFETY: opened by whoever made `self`, closed once, here. The certificates keep
        // what they need of the store until they are freed.
        unsafe {
            let _ = CertCloseStore(Some(self.store), 0);
        }
    }
}

impl Signer {
    /// The certificates in the user's personal store with one of these SHA-256 fingerprints,
    /// those in date before those that are not.
    pub fn mine(fingerprints: &[&str]) -> Result<Option<Self>> {
        let my = HSTRING::from("MY");
        // SAFETY: the name outlives the call; the store is closed by `Signer` or by `find_in`.
        let store = unsafe {
            CertOpenStore(
                CERT_STORE_PROV_SYSTEM_W,
                CERT_QUERY_ENCODING_TYPE(0),
                None,
                CERT_OPEN_STORE_FLAGS(CERT_SYSTEM_STORE_CURRENT_USER)
                    | CERT_STORE_READONLY_FLAG
                    | CERT_STORE_OPEN_EXISTING_FLAG,
                Some(my.as_ptr().cast()),
            )
        }
        .map_err(|e| Error::Other(format!("the personal certificate store: {e}")))?;
        Ok(Self::find_in(store, |sha| {
            fingerprints.iter().any(|f| f.eq_ignore_ascii_case(sha))
        }))
    }

    /// Takes over `store`, which is closed when nothing in it is `wanted`.
    fn find_in(store: HCERTSTORE, wanted: impl Fn(&str) -> bool) -> Option<Self> {
        let mut certs: Vec<Cert> = Vec::new();
        let mut at: *mut CERT_CONTEXT = std::ptr::null_mut();
        loop {
            // SAFETY: each context is handed back to the next call, which frees it; one that
            // is kept is duplicated first.
            unsafe {
                at = CertEnumCertificatesInStore(store, (!at.is_null()).then_some(at.cast_const()));
                if at.is_null() {
                    break;
                }
                let cert = Cert(CertDuplicateCertificateContext(Some(at)));
                if wanted(&cert.sha256()) {
                    certs.push(cert);
                }
            }
        }
        certs.sort_by_key(|c| !c.in_date());
        // Closes the store also when nothing was found.
        Some(Self { certs, store }).filter(|s| !s.certs.is_empty())
    }

    #[cfg(test)]
    pub fn sha256(&self) -> String {
        self.certs[0].sha256()
    }

    /// A detached signature over `data`, with the certificate in it: the first of them that
    /// can sign. One may be there without its key.
    pub fn sign(&self, data: &[u8]) -> Result<Vec<u8>> {
        let mut failed = None;
        for cert in &self.certs {
            match cert.sign(data) {
                Ok(signature) => return Ok(signature),
                Err(e) => failed = failed.or(Some(e)),
            }
        }
        Err(failed.unwrap_or_else(|| Error::Other("no certificate to sign with".into())))
    }
}

impl Cert {
    fn sign(&self, data: &[u8]) -> Result<Vec<u8>> {
        let failed = |e: windows::core::Error| {
            Error::Other(format!("signing the approval with your certificate: {e}"))
        };
        let mut certs = [self.0.cast_mut()];
        let mut para = CRYPT_SIGN_MESSAGE_PARA {
            cbSize: size_of::<CRYPT_SIGN_MESSAGE_PARA>() as u32,
            dwMsgEncodingType: ENCODING,
            pSigningCert: self.0,
            cMsgCert: 1,
            rgpMsgCert: certs.as_mut_ptr(),
            ..Default::default()
        };
        para.HashAlgorithm.pszObjId = PSTR(szOID_NIST_sha256.0.cast_mut());
        let datas = [data.as_ptr()];
        let sizes = [data.len() as u32];
        let mut len = 0u32;
        // SAFETY: `para`, the data and the two one-item arrays outlive both calls; the first
        // asks for the size, the second writes at most `len` bytes and sets what it wrote.
        unsafe {
            CryptSignMessage(
                &para,
                true,
                1,
                Some(datas.as_ptr()),
                sizes.as_ptr(),
                None,
                &mut len,
            )
            .map_err(failed)?;
            let mut out = vec![0u8; len as usize];
            CryptSignMessage(
                &para,
                true,
                1,
                Some(datas.as_ptr()),
                sizes.as_ptr(),
                Some(out.as_mut_ptr()),
                &mut len,
            )
            .map_err(failed)?;
            out.truncate(len as usize);
            Ok(out)
        }
    }
}

/// Who made a signature that is intact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedBy {
    pub certificate_sha256: String,
    pub in_date: bool,
}

/// The certificate that signed `data`; `None` when `signature` is not an intact signature
/// over exactly these bytes.
pub fn verify(data: &[u8], signature: &[u8]) -> Option<SignedBy> {
    if signature.is_empty() {
        return None;
    }
    let para = CRYPT_VERIFY_MESSAGE_PARA {
        cbSize: size_of::<CRYPT_VERIFY_MESSAGE_PARA>() as u32,
        dwMsgAndCertEncodingType: ENCODING,
        ..Default::default()
    };
    let datas = [data.as_ptr()];
    let sizes = [data.len() as u32];
    let mut signer: *mut CERT_CONTEXT = std::ptr::null_mut();
    // SAFETY: the buffers outlive the call; the certificate it gives is owned by `Cert`.
    let ok = unsafe {
        CryptVerifyDetachedMessageSignature(
            &para,
            0,
            signature,
            1,
            datas.as_ptr(),
            sizes.as_ptr(),
            Some(&mut signer),
        )
    };
    if signer.is_null() {
        return None;
    }
    let cert = Cert(signer);
    ok.ok()?;
    Some(SignedBy {
        certificate_sha256: cert.sha256(),
        in_date: cert.in_date(),
    })
}

/// 16 random bytes in hexadecimal.
pub fn random_id() -> Result<String> {
    let mut b = [0u8; 16];
    // SAFETY: the buffer is written up to its own length.
    unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
        .ok()
        .map_err(|e| Error::Other(format!("random numbers: {e}")))?;
    Ok(crate::hex(&b))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A certificate that lives only in this process: nothing is put in the user's store.
    pub fn throwaway(from_days: i32, to_days: i32) -> Signer {
        use windows::Win32::Security::Cryptography::{
            CRYPT_INTEGER_BLOB, PFXImportCertStore, PKCS12_NO_PERSIST_KEY,
        };
        let script = format!(
            "$ErrorActionPreference = 'Stop'; \
             $k = New-Object System.Security.Cryptography.RSACng(2048); \
             $r = New-Object System.Security.Cryptography.X509Certificates.CertificateRequest('CN=adtwrap test', $k, [System.Security.Cryptography.HashAlgorithmName]::SHA256, [System.Security.Cryptography.RSASignaturePadding]::Pkcs1); \
             $c = $r.CreateSelfSigned([DateTimeOffset]::Now.AddDays({from_days}), [DateTimeOffset]::Now.AddDays({to_days})); \
             [Convert]::ToBase64String($c.Export('Pfx', 'x'))"
        );
        let out = adtwrap_process::powershell_command()
            .env_remove("PSModulePath")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let mut pfx = base64(String::from_utf8_lossy(&out.stdout).trim());
        let blob = CRYPT_INTEGER_BLOB {
            cbData: pfx.len() as u32,
            pbData: pfx.as_mut_ptr(),
        };
        // SAFETY: the blob and the password outlive the call; `find_in` takes the store.
        let store = unsafe {
            PFXImportCertStore(&blob, windows::core::w!("x"), PKCS12_NO_PERSIST_KEY).unwrap()
        };
        Signer::find_in(store, |_| true).unwrap()
    }

    fn base64(text: &str) -> Vec<u8> {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let (mut out, mut bits, mut n) = (Vec::new(), 0u32, 0);
        for b in text.bytes().filter(|b| *b != b'=') {
            bits = bits << 6 | A.iter().position(|a| *a == b).unwrap() as u32;
            n += 6;
            if n >= 8 {
                n -= 8;
                out.push((bits >> n) as u8);
                bits &= (1 << n) - 1;
            }
        }
        out
    }

    #[test]
    fn a_signature_names_its_certificate_and_covers_every_byte() {
        let me = throwaway(-1, 30);
        let sig = me.sign(b"approved").unwrap();
        let by = verify(b"approved", &sig).unwrap();
        assert_eq!(by.certificate_sha256, me.sha256());
        assert!(by.in_date);
        assert_eq!(verify(b"approved ", &sig), None);
        assert_eq!(verify(b"approved", b""), None);
        assert_eq!(verify(b"approved", b"not a signature"), None);
        let mut broken = sig.clone();
        *broken.last_mut().unwrap() ^= 1;
        assert_eq!(verify(b"approved", &broken), None);

        let old = throwaway(-30, -1);
        let sig = old.sign(b"approved").unwrap();
        assert!(!verify(b"approved", &sig).unwrap().in_date);
    }

    #[test]
    fn a_certificate_without_its_key_is_passed_over() {
        use windows::Win32::Security::Cryptography::CertCreateCertificateContext;
        let (other, mut me) = (throwaway(-1, 30), throwaway(-1, 30));
        // SAFETY: the encoded bytes are read through a context that is still held.
        let bare = unsafe {
            let c = &*other.certs[0].0;
            let der = std::slice::from_raw_parts(c.pbCertEncoded, c.cbCertEncoded as usize);
            Cert(CertCreateCertificateContext(X509_ASN_ENCODING, der))
        };
        let mine = me.sha256();
        assert!(bare.sign(b"x").is_err());
        me.certs.insert(0, bare);
        let sig = me.sign(b"x").unwrap();
        assert_eq!(verify(b"x", &sig).unwrap().certificate_sha256, mine);
        me.certs.pop();
        assert!(me.sign(b"x").is_err());
    }

    #[test]
    fn an_unknown_certificate_is_not_found() {
        assert!(Signer::mine(&["00"]).unwrap().is_none());
        assert_eq!(random_id().unwrap().len(), 32);
        assert_ne!(random_id().unwrap(), random_id().unwrap());
    }
}

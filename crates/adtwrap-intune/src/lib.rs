//! `.intunewin` packages for Intune Win32 apps, built natively and offline, in the layout
//! Microsoft's IntuneWinAppUtil writes:
//!
//! ```text
//! <name>.intunewin (zip)
//! └── IntuneWinPackage\
//!     ├── Contents\IntunePackage.intunewin   HMAC-SHA256 (32) | IV (16) | AES-256-CBC(zip of the source folder)
//!     └── Metadata\Detection.xml             keys, digest and setup file
//! ```
//!
//! The keys are random per package and travel in Detection.xml, which Intune reads when the
//! file is uploaded.

pub mod auth;
pub mod graph;
pub mod http;

use std::io::{Cursor, Seek, Write};
use std::path::{Path, PathBuf};

use aes::Aes256;
use cbc::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}: {1}")]
    Io(String, std::io::Error),
    #[error("zip: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("{0} is not in {1}")]
    NoSetup(String, PathBuf),
    #[error("random numbers: {0}")]
    Random(String),
    #[error(
        "the package folder holds {0} GiB; adtwrap builds .intunewin files in memory and \
         supports up to {1} GiB. Use IntuneWinAppUtil for larger packages"
    )]
    TooLarge(u64, u64),
    #[error("{0} is not an .intunewin file adtwrap can read: {1}")]
    Unreadable(PathBuf, String),
}

/// The largest source folder [`pack`] takes. The package is built in memory, where the
/// zipped and the encrypted copy are held at once.
pub const MAX_SOURCE_GIB: u64 = 8;

fn check_size(bytes: u64) -> Result<()> {
    if bytes > MAX_SOURCE_GIB << 30 {
        Err(Error::TooLarge(bytes.div_ceil(1 << 30), MAX_SOURCE_GIB))
    } else {
        Ok(())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn io(what: impl AsRef<Path>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.as_ref().display().to_string();
    move |e| Error::Io(what, e)
}

/// The version of IntuneWinAppUtil whose output this matches.
pub const TOOL_VERSION: &str = "1.8.6.0";

/// What was written.
#[derive(Debug, Clone)]
pub struct Package {
    pub size: u64,
}

/// The keys of one package, as recorded in Detection.xml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encryption {
    pub key: [u8; 32],
    pub mac_key: [u8; 32],
    pub iv: [u8; 16],
    pub mac: [u8; 32],
    pub digest: [u8; 32],
}

/// Packs `source` (with `setup_file` inside it) into `out`.
pub fn pack(source: &Path, setup_file: &str, out: &Path) -> Result<Package> {
    pack_with(source, setup_file, out, |out| {
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::File::create(out)
    })
}

/// [`pack`] into the file `create` makes for `out`, for a folder others can write to. It is
/// called once the content is packed, right before the file is written.
pub fn pack_with(
    source: &Path,
    setup_file: &str,
    out: &Path,
    create: impl FnOnce(&Path) -> std::io::Result<std::fs::File>,
) -> Result<Package> {
    if !source.join(setup_file).is_file() {
        return Err(Error::NoSetup(setup_file.into(), source.into()));
    }
    let total: u64 = walkdir::WalkDir::new(source)
        .into_iter()
        .filter_map(std::result::Result::ok)
        .filter_map(|e| e.metadata().ok())
        .filter(std::fs::Metadata::is_file)
        .map(|m| m.len())
        .sum();
    check_size(total)?;
    let inner = zip_folder(source)?;
    let mut random = [0u8; 80];
    getrandom::fill(&mut random).map_err(|e| Error::Random(e.to_string()))?;
    let key: [u8; 32] = random[..32].try_into().expect("32 bytes");
    let mac_key: [u8; 32] = random[32..64].try_into().expect("32 bytes");
    let iv: [u8; 16] = random[64..].try_into().expect("16 bytes");
    let (content, enc) = encrypt(&inner, key, mac_key, iv);
    let xml = detection_xml(setup_file, inner.len() as u64, &enc);

    let file = create(out).map_err(io(out))?;
    let mut z = zip::ZipWriter::new(file);
    // The content is encrypted and does not compress; store it as the tool does.
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    z.add_directory("IntuneWinPackage/", stored)?;
    z.add_directory("IntuneWinPackage/Contents/", stored)?;
    // Zip64 only when the content needs it (4 GiB and over), as the tool does.
    z.start_file(
        "IntuneWinPackage/Contents/IntunePackage.intunewin",
        stored.large_file(content.len() as u64 >= u64::from(u32::MAX)),
    )?;
    z.write_all(&content).map_err(io(out))?;
    z.add_directory("IntuneWinPackage/Metadata/", stored)?;
    z.start_file("IntuneWinPackage/Metadata/Detection.xml", deflated)?;
    z.write_all(xml.as_bytes()).map_err(io(out))?;
    let file = z.finish()?;
    Ok(Package {
        size: file.metadata().map_err(io(out))?.len(),
    })
}

/// Zips a folder in memory.
fn zip_folder(source: &Path) -> Result<Vec<u8>> {
    Ok(zip_folder_to(source, Cursor::new(Vec::new()))?.into_inner())
}

/// Zips a folder into `out`, paths relative to it with forward slashes, reading each file
/// as a stream. Returns `out` when the archive is finished.
pub fn zip_folder_to<W: Write + Seek>(source: &Path, out: W) -> Result<W> {
    let mut z = zip::ZipWriter::new(out);
    let opts = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut entries: Vec<_> = walkdir::WalkDir::new(source)
        .min_depth(1)
        .into_iter()
        .collect::<std::result::Result<_, _>>()
        .map_err(|e| Error::Io(source.display().to_string(), e.into()))?;
    entries.sort_by(|a, b| a.path().cmp(b.path()));
    for e in entries {
        let rel = e
            .path()
            .strip_prefix(source)
            .expect("inside the source")
            .to_string_lossy()
            .replace('\\', "/");
        if e.file_type().is_dir() {
            z.add_directory(format!("{rel}/"), opts)?;
        } else {
            z.start_file(rel, opts)?;
            let mut file = std::fs::File::open(e.path()).map_err(io(e.path()))?;
            std::io::copy(&mut file, &mut z).map_err(io(e.path()))?;
        }
    }
    Ok(z.finish()?)
}

/// `HMAC | IV | AES-256-CBC(data)`, the HMAC taken over `IV | ciphertext`.
pub fn encrypt(
    data: &[u8],
    key: [u8; 32],
    mac_key: [u8; 32],
    iv: [u8; 16],
) -> (Vec<u8>, Encryption) {
    let ciphertext =
        cbc::Encryptor::<Aes256>::new(&key.into(), &iv.into()).encrypt_padded_vec::<Pkcs7>(data);
    let mut h = <Hmac<Sha256> as KeyInit>::new_from_slice(&mac_key).expect("any key length");
    h.update(&iv);
    h.update(&ciphertext);
    let mac: [u8; 32] = h.finalize().into_bytes().into();
    let digest: [u8; 32] = Sha256::digest(data).into();
    let mut out = Vec::with_capacity(48 + ciphertext.len());
    out.extend_from_slice(&mac);
    out.extend_from_slice(&iv);
    out.extend_from_slice(&ciphertext);
    (
        out,
        Encryption {
            key,
            mac_key,
            iv,
            mac,
            digest,
        },
    )
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn detection_xml(setup_file: &str, unencrypted_size: u64, e: &Encryption) -> String {
    let name = xml_escape(setup_file);
    format!(
        "<ApplicationInfo xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" ToolVersion=\"{TOOL_VERSION}\">\r\n\
  <Name>{name}</Name>\r\n\
  <UnencryptedContentSize>{unencrypted_size}</UnencryptedContentSize>\r\n\
  <FileName>IntunePackage.intunewin</FileName>\r\n\
  <SetupFile>{name}</SetupFile>\r\n\
  <EncryptionInfo>\r\n\
    <EncryptionKey>{}</EncryptionKey>\r\n\
    <MacKey>{}</MacKey>\r\n\
    <InitializationVector>{}</InitializationVector>\r\n\
    <Mac>{}</Mac>\r\n\
    <ProfileIdentifier>ProfileVersion1</ProfileIdentifier>\r\n\
    <FileDigest>{}</FileDigest>\r\n\
    <FileDigestAlgorithm>SHA256</FileDigestAlgorithm>\r\n\
  </EncryptionInfo>\r\n\
</ApplicationInfo>",
        base64(&e.key),
        base64(&e.mac_key),
        base64(&e.iv),
        base64(&e.mac),
        base64(&e.digest),
    )
}

const CONTENT: &str = "IntuneWinPackage/Contents/IntunePackage.intunewin";
const DETECTION: &str = "IntuneWinPackage/Metadata/Detection.xml";

/// What Intune needs to know about a built `.intunewin` file before its content is uploaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    pub setup_file: String,
    /// Size of the zipped source before encryption: the file's `size` in Graph.
    pub unencrypted_size: u64,
    /// Size of the encrypted content: the file's `sizeEncrypted` and what is uploaded.
    pub encrypted_size: u64,
    pub encryption: Encryption,
}

/// Reads the keys and sizes of a built `.intunewin` file from its Detection.xml.
pub fn read_metadata(path: &Path) -> Result<Metadata> {
    let bad = |why: &str| Error::Unreadable(path.into(), why.into());
    let file = std::fs::File::open(path).map_err(io(path))?;
    let mut z = zip::ZipArchive::new(file)?;
    let encrypted_size = z.by_name(CONTENT).map_err(|_| bad("no content"))?.size();
    let mut xml = String::new();
    std::io::Read::read_to_string(
        &mut z.by_name(DETECTION).map_err(|_| bad("no Detection.xml"))?,
        &mut xml,
    )
    .map_err(io(path))?;
    let field = |tag: &str| -> Result<String> {
        let open = format!("<{tag}>");
        let start = xml.find(&open).ok_or_else(|| bad(&format!("no {tag}")))? + open.len();
        let end = xml[start..]
            .find('<')
            .ok_or_else(|| bad(&format!("no end of {tag}")))?;
        Ok(xml[start..start + end].trim().to_string())
    };
    fn fixed<const N: usize>(v: Option<Vec<u8>>) -> Option<[u8; N]> {
        v?.try_into().ok()
    }
    let key = |tag: &str| -> Result<Vec<u8>> {
        decode_base64(&field(tag)?).ok_or_else(|| bad(&format!("{tag} is not base64")))
    };
    let encryption = Encryption {
        key: fixed(Some(key("EncryptionKey")?)).ok_or_else(|| bad("EncryptionKey length"))?,
        mac_key: fixed(Some(key("MacKey")?)).ok_or_else(|| bad("MacKey length"))?,
        iv: fixed(Some(key("InitializationVector")?))
            .ok_or_else(|| bad("InitializationVector length"))?,
        mac: fixed(Some(key("Mac")?)).ok_or_else(|| bad("Mac length"))?,
        digest: fixed(Some(key("FileDigest")?)).ok_or_else(|| bad("FileDigest length"))?,
    };
    if field("ProfileIdentifier")? != "ProfileVersion1" || field("FileDigestAlgorithm")? != "SHA256"
    {
        return Err(bad("unknown encryption profile"));
    }
    let unencrypted_size = field("UnencryptedContentSize")?
        .parse()
        .map_err(|_| bad("UnencryptedContentSize"))?;
    Ok(Metadata {
        setup_file: xml_unescape(&field("SetupFile")?),
        unencrypted_size,
        encrypted_size,
        encryption,
    })
}

/// The encrypted content of a built `.intunewin` file as a stream, without unpacking it:
/// the entry is stored, so its bytes sit as they are in the outer zip.
pub fn open_content(path: &Path) -> Result<(u64, impl std::io::Read + use<>)> {
    use std::io::{Read, SeekFrom};
    let bad = |why: &str| Error::Unreadable(path.into(), why.into());
    let file = std::fs::File::open(path).map_err(io(path))?;
    let mut z = zip::ZipArchive::new(file)?;
    let (start, size) = {
        let entry = z.by_name(CONTENT).map_err(|_| bad("no content"))?;
        if entry.compression() != zip::CompressionMethod::Stored {
            return Err(bad("the content is compressed"));
        }
        (
            entry.data_start().ok_or_else(|| bad("no data offset"))?,
            entry.size(),
        )
    };
    let mut file = z.into_inner();
    file.seek(SeekFrom::Start(start)).map_err(io(path))?;
    Ok((size, file.take(size)))
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Standard base64 with padding; `None` for anything else.
pub fn decode_base64(s: &str) -> Option<Vec<u8>> {
    const T: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if !s.len().is_multiple_of(4) {
        return None;
    }
    let body = s.trim_end_matches('=');
    if s.len() - body.len() > 2 {
        return None;
    }
    let mut bits = 0u32;
    let mut n = 0;
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    for c in body.chars() {
        bits = (bits << 6) | T.find(c)? as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbc::cipher::BlockModeDecrypt;
    use std::io::Read;

    #[test]
    fn oversized_sources_are_refused_by_name() {
        check_size(MAX_SOURCE_GIB << 30).unwrap();
        let e = check_size((MAX_SOURCE_GIB << 30) + 1)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("up to 8 GiB") && e.contains("holds 9 GiB"),
            "{e}"
        );
    }

    #[test]
    fn base64_matches_reference() {
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    /// AES-256-CBC with PKCS#7 against the NIST SP 800-38A F.2.5 vector (first block).
    #[test]
    fn aes_cbc_matches_nist() {
        let hex = |s: &str| -> Vec<u8> {
            (0..s.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
                .collect()
        };
        let key: [u8; 32] = hex("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4")
            .try_into()
            .unwrap();
        let iv: [u8; 16] = hex("000102030405060708090a0b0c0d0e0f").try_into().unwrap();
        let plain = hex("6bc1bee22e409f96e93d7e117393172a");
        let (out, _) = encrypt(&plain, key, [0; 32], iv);
        assert_eq!(
            &out[48..64],
            hex("f58c4c04d6e5f1ba779eabfb5f7bfbd6").as_slice()
        );
    }

    #[test]
    fn package_round_trips() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("PSADT");
        std::fs::create_dir_all(src.join("Files")).unwrap();
        std::fs::write(src.join("Invoke-AppDeployToolkit.exe"), b"MZ launcher").unwrap();
        std::fs::write(src.join("Files").join("app.msi"), vec![7u8; 100_000]).unwrap();
        let out = tmp.path().join("Intune").join("App.intunewin");
        let p = pack(&src, "Invoke-AppDeployToolkit.exe", &out).unwrap();
        assert!(p.size > 0);

        let mut outer = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let mut xml = String::new();
        outer
            .by_name("IntuneWinPackage/Metadata/Detection.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains("<SetupFile>Invoke-AppDeployToolkit.exe</SetupFile>"));
        let mut content = Vec::new();
        outer
            .by_name("IntuneWinPackage/Contents/IntunePackage.intunewin")
            .unwrap()
            .read_to_end(&mut content)
            .unwrap();

        // Pull the keys back out of the XML, check the MAC and decrypt.
        let field = |tag: &str| -> Vec<u8> {
            let v = xml
                .split(&format!("<{tag}>"))
                .nth(1)
                .unwrap()
                .split('<')
                .next()
                .unwrap();
            decode_base64(v).unwrap()
        };
        let (key, mac_key, iv) = (
            field("EncryptionKey"),
            field("MacKey"),
            field("InitializationVector"),
        );
        assert_eq!(&content[32..48], iv.as_slice());
        let mut h = <Hmac<Sha256> as KeyInit>::new_from_slice(&mac_key).unwrap();
        h.update(&content[32..]);
        assert_eq!(h.finalize().into_bytes().as_slice(), &content[..32]);
        assert_eq!(field("Mac"), content[..32].to_vec());
        let plain = cbc::Decryptor::<Aes256>::new_from_slices(&key, &iv)
            .unwrap()
            .decrypt_padded_vec::<Pkcs7>(&content[48..])
            .unwrap();
        assert_eq!(
            plain.len() as u64,
            read_metadata(&out).unwrap().unencrypted_size
        );
        assert_eq!(field("FileDigest"), Sha256::digest(&plain).to_vec());
        let mut inner = zip::ZipArchive::new(Cursor::new(plain)).unwrap();
        let mut msi = Vec::new();
        inner
            .by_name("Files/app.msi")
            .unwrap()
            .read_to_end(&mut msi)
            .unwrap();
        assert_eq!(msi.len(), 100_000);
    }

    #[test]
    fn metadata_and_content_read_back() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("PSADT");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("Invoke-AppDeployToolkit.exe"), b"MZ launcher").unwrap();
        std::fs::write(src.join("big.bin"), vec![3u8; 300_000]).unwrap();
        let out = tmp.path().join("App.intunewin");
        pack(&src, "Invoke-AppDeployToolkit.exe", &out).unwrap();
        let m = read_metadata(&out).unwrap();
        assert_eq!(m.setup_file, "Invoke-AppDeployToolkit.exe");
        let (size, mut r) = open_content(&out).unwrap();
        assert_eq!(size, m.encrypted_size);
        let mut content = Vec::new();
        r.read_to_end(&mut content).unwrap();
        assert_eq!(content.len() as u64, size);
        // The streamed bytes are the entry's: MAC and IV match the metadata.
        assert_eq!(&content[..32], m.encryption.mac.as_slice());
        assert_eq!(&content[32..48], m.encryption.iv.as_slice());
    }

    #[test]
    fn base64_round_trips_and_refuses_junk() {
        for s in [&b""[..], b"f", b"fo", b"foo", &[0x66, 0xff, 0x00, 0x7f][..]] {
            assert_eq!(decode_base64(&base64(s)).unwrap(), s);
        }
        assert!(decode_base64("Zg=").is_none());
        assert!(decode_base64("Z!==").is_none());
    }

    /// The file is asked for last, and nothing is written where it is refused.
    #[test]
    fn a_refused_output_file_is_not_written() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("setup.exe"), "MZ").unwrap();
        let out = tmp.path().join("out").join("x.intunewin");
        let refuse = |_: &Path| Err(std::io::Error::other("is a link"));
        let e = pack_with(&src, "setup.exe", &out, refuse).unwrap_err();
        assert!(e.to_string().contains("is a link"), "{e}");
        assert!(!out.parent().unwrap().exists());
        let never = |_: &Path| unreachable!("there is nothing to pack");
        assert!(pack_with(&src, "other.exe", &out, never).is_err());
    }

    #[test]
    fn missing_setup_file_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(matches!(
            pack(tmp.path(), "setup.exe", &tmp.path().join("x.intunewin")),
            Err(Error::NoSetup(..))
        ));
    }
}

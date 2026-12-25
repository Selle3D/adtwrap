//! Text in the computer's own code pages.

use windows::Win32::Globalization::{
    CP_ACP, CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar,
};

/// `bytes` read in the OEM code page, what consoles use; `None` when Windows cannot.
pub fn oem(bytes: &[u8]) -> Option<String> {
    decode(CP_OEMCP, bytes)
}

/// `bytes` read in the ANSI code page, what older programs save files in.
pub fn ansi(bytes: &[u8]) -> Option<String> {
    decode(CP_ACP, bytes)
}

fn decode(page: u32, bytes: &[u8]) -> Option<String> {
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    // SAFETY: both calls get whole slices with their lengths; the second writes at most
    // `wide.len()` units.
    let n = unsafe { MultiByteToWideChar(page, flags, bytes, None) };
    let mut wide = vec![0u16; usize::try_from(n).ok().filter(|n| *n > 0)?];
    let n = unsafe { MultiByteToWideChar(page, flags, bytes, Some(&mut wide)) };
    wide.truncate(usize::try_from(n).ok().filter(|n| *n > 0)?);
    Some(String::from_utf16_lossy(&wide))
}

#[cfg(test)]
mod tests {
    /// What Windows PowerShell writes comes back as it was, in its own encoding and in
    /// UTF-8.
    #[test]
    fn what_powershell_writes_keeps_its_letters() {
        for set in [
            "",
            "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); ",
        ] {
            let out = crate::powershell_command()
                .args(["-NoProfile", "-NonInteractive", "-Command"])
                .arg(format!("{set}'Malm' + [char]0xF6"))
                .output()
                .expect("powershell runs");
            let text = crate::text(&out.stdout);
            // A code page without the letter gives its nearest one; that is not ours to mend.
            assert!(
                ["Malmö", "Malmo", "Malm?"].contains(&text.trim()),
                "{text:?}"
            );
            assert!(set.is_empty() || text.trim() == "Malmö", "{text:?}");
        }
    }
}

//! Icons: an `.ico` (or an icon resource set from a PE) to one PNG, the largest image.

use std::io::Cursor;

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The largest image in an `.ico` file, as PNG. MSI Icon table entries are usually ICO
/// files; some are whole EXEs, which [`from_pe`](crate::exe::icon_png) handles.
pub fn from_ico(bytes: &[u8]) -> Option<Vec<u8>> {
    let dir = ico::IconDir::read(Cursor::new(bytes)).ok()?;
    let best = dir
        .entries()
        .iter()
        .max_by_key(|e| (e.width() * e.height(), e.bits_per_pixel()))?;
    let image = best.decode().ok()?;
    let mut png = Vec::new();
    image.write_png(&mut png).ok()?;
    Some(png)
}

/// An ICO, a PNG or a PE file carrying icon resources.
pub fn from_ico_or_exe(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.starts_with(PNG_MAGIC) {
        return Some(bytes.to_vec());
    }
    if bytes.starts_with(b"MZ") {
        return crate::exe::icon_png(bytes);
    }
    from_ico(bytes)
}

/// Builds a one-image ICO around a raw `RT_ICON` resource (a BMP DIB or a PNG), so it can
/// be decoded the same way as a file.
pub fn from_icon_resource(width: u8, height: u8, bit_count: u16, data: &[u8]) -> Option<Vec<u8>> {
    if data.starts_with(PNG_MAGIC) {
        return Some(data.to_vec());
    }
    let mut ico = Vec::with_capacity(22 + data.len());
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico.extend_from_slice(&[width, height, 0, 0]);
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&bit_count.to_le_bytes());
    ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(data);
    from_ico(&ico)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ico_round_trip_to_png() {
        let image = ico::IconImage::from_rgba_data(32, 32, vec![200; 32 * 32 * 4]);
        let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
        dir.add_entry(ico::IconDirEntry::encode(&image).unwrap());
        let image16 = ico::IconImage::from_rgba_data(16, 16, vec![10; 16 * 16 * 4]);
        dir.add_entry(ico::IconDirEntry::encode(&image16).unwrap());
        let mut bytes = Vec::new();
        dir.write(&mut bytes).unwrap();
        let png = from_ico_or_exe(&bytes).unwrap();
        assert!(png.starts_with(PNG_MAGIC));
        let back = ico::IconImage::read_png(Cursor::new(&png)).unwrap();
        assert_eq!(back.width(), 32, "the largest image wins");
    }
}

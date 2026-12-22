//! Minimal zero-dependency deterministic ZIP archive builder (Store method + IEEE CRC32)
//! for multi-floor campaign bundle exports across Desktop and WebAssembly.

/// Builds a standard uncompressed (Store) `.zip` archive from `(filename, bytes)` entries.
///
/// # Errors
/// Returns an error if the archive or any entry exceeds the 4 GiB ZIP32 limit.
pub fn build_zip_store(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let mut count: u16 = 0;

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).map_err(|_| "ZIP filename too long")?;
        let data_len = u32::try_from(data.len()).map_err(|_| "ZIP entry exceeds 4 GiB")?;
        let local_offset = u32::try_from(out.len()).map_err(|_| "ZIP archive exceeds 4 GiB")?;
        let crc = crc32_ieee(data);

        // Local file header (30 bytes + name + data)
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method = Store
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time (deterministic 0)
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date (deterministic 0)
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header (46 bytes + name)
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes()); // flags
        central.extend_from_slice(&0u16.to_le_bytes()); // method = Store
        central.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central.extend_from_slice(&0u16.to_le_bytes()); // mod date
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&data_len.to_le_bytes());
        central.extend_from_slice(&data_len.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central.extend_from_slice(&0u16.to_le_bytes()); // disk number
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name_bytes);

        count = count.checked_add(1).ok_or("too many ZIP entries")?;
    }

    let cd_offset = u32::try_from(out.len()).map_err(|_| "ZIP archive exceeds 4 GiB")?;
    let cd_size = u32::try_from(central.len()).map_err(|_| "ZIP central dir exceeds 4 GiB")?;
    out.extend_from_slice(&central);

    // End of central directory record (22 bytes)
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    Ok(out)
}

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_store_produces_valid_deterministic_archive() {
        assert_eq!(crc32_ieee(b"123456789"), 0xcbf4_3926);
        let z1 = build_zip_store(&[("a.txt", b"hello"), ("sub/b.json", b"{}")]).expect("zip");
        let z2 = build_zip_store(&[("a.txt", b"hello"), ("sub/b.json", b"{}")]).expect("zip");
        assert_eq!(z1, z2);
        assert_eq!(&z1[0..4], b"PK\x03\x04");
        assert_eq!(&z1[z1.len() - 22..z1.len() - 18], b"PK\x05\x06");
    }
}

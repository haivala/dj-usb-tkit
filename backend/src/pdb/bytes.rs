//! Bounds-checked little-endian reads and writes: `None` or `false` past
//! the end of the slice.

// ---------------------------------------------------------------------------
// Byte reads
// ---------------------------------------------------------------------------

/// `bytes` as lowercase hex, two digits per byte.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn read_u8_at(bytes: &[u8], offset: usize) -> Option<u8> {
    bytes.get(offset).copied()
}

pub fn read_u16_le_at(bytes: &[u8], offset: usize) -> Option<u16> {
    bytes
        .get(offset..offset + 2)
        .and_then(|s| <[u8; 2]>::try_from(s).ok())
        .map(u16::from_le_bytes)
}

pub fn read_u32_le_at(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes
        .get(offset..offset + 4)
        .and_then(|s| <[u8; 4]>::try_from(s).ok())
        .map(u32::from_le_bytes)
}

// ---------------------------------------------------------------------------
// Byte writes
// ---------------------------------------------------------------------------

pub fn write_u8_at(bytes: &mut [u8], offset: usize, value: u8) -> bool {
    if let Some(dst) = bytes.get_mut(offset) {
        *dst = value;
        true
    } else {
        false
    }
}

pub fn write_u16_le_at(bytes: &mut [u8], offset: usize, value: u16) -> bool {
    if let Some(dst) = bytes.get_mut(offset..offset + 2) {
        dst.copy_from_slice(&value.to_le_bytes());
        true
    } else {
        false
    }
}

pub fn write_u32_le_at(bytes: &mut [u8], offset: usize, value: u32) -> bool {
    if let Some(dst) = bytes.get_mut(offset..offset + 4) {
        dst.copy_from_slice(&value.to_le_bytes());
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_u8_in_bounds() {
        assert_eq!(read_u8_at(&[0xAB, 0xCD], 0), Some(0xAB));
        assert_eq!(read_u8_at(&[0xAB, 0xCD], 1), Some(0xCD));
    }

    #[test]
    fn read_u8_out_of_bounds() {
        assert_eq!(read_u8_at(&[0xAB], 1), None);
        assert_eq!(read_u8_at(&[], 0), None);
    }

    #[test]
    fn read_u16_le() {
        // 0x0201 little-endian
        assert_eq!(read_u16_le_at(&[0x01, 0x02], 0), Some(0x0201));
        assert_eq!(read_u16_le_at(&[0xFF, 0x01, 0x02], 1), Some(0x0201));
    }

    #[test]
    fn read_u16_le_out_of_bounds() {
        assert_eq!(read_u16_le_at(&[0x01], 0), None);
        assert_eq!(read_u16_le_at(&[0x01, 0x02], 2), None);
    }

    #[test]
    fn read_u32_le() {
        assert_eq!(
            read_u32_le_at(&[0x01, 0x02, 0x03, 0x04], 0),
            Some(0x04030201)
        );
    }

    #[test]
    fn read_u32_le_out_of_bounds() {
        assert_eq!(read_u32_le_at(&[0x01, 0x02, 0x03], 0), None);
    }

    #[test]
    fn write_u8_in_bounds() {
        let mut buf = [0u8; 2];
        assert!(write_u8_at(&mut buf, 1, 0xAB));
        assert_eq!(buf, [0x00, 0xAB]);
    }

    #[test]
    fn write_u8_out_of_bounds() {
        let mut buf = [0u8; 1];
        assert!(!write_u8_at(&mut buf, 1, 0xAB));
    }

    #[test]
    fn write_u16_le() {
        let mut buf = [0u8; 4];
        assert!(write_u16_le_at(&mut buf, 1, 0x0201));
        assert_eq!(buf, [0x00, 0x01, 0x02, 0x00]);
    }

    #[test]
    fn write_u16_le_out_of_bounds() {
        let mut buf = [0u8; 1];
        assert!(!write_u16_le_at(&mut buf, 0, 0x0201));
    }

    #[test]
    fn write_u32_le() {
        let mut buf = [0u8; 4];
        assert!(write_u32_le_at(&mut buf, 0, 0x04030201));
        assert_eq!(buf, [0x01, 0x02, 0x03, 0x04]);
    }

    #[test]
    fn write_u32_le_out_of_bounds() {
        let mut buf = [0u8; 3];
        assert!(!write_u32_le_at(&mut buf, 0, 1));
    }
}

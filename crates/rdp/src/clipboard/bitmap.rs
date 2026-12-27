//! CF_DIB without file headers, palettes, profiles or compression. Only
//! bounded, opaque pixel data crosses the desktop / protocol boundary.
use zeroize::Zeroizing;

const HEADER: usize = 40;
pub(super) const MAX_BITMAP_BYTES: usize = HEADER + ClipboardImage::MAX_PIXELS * 4;

pub struct ClipboardImage {
    width: u32,
    height: u32,
    rgba: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for ClipboardImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClipboardImage([redacted])")
    }
}

impl ClipboardImage {
    pub const MAX_PIXELS: usize = 2_097_152;
    pub const MAX_EDGE: u32 = 4096;

    pub fn dimensions_allowed(width: u32, height: u32) -> bool {
        (1..=Self::MAX_EDGE).contains(&width)
            && (1..=Self::MAX_EDGE).contains(&height)
            && width as usize * height as usize <= Self::MAX_PIXELS
    }

    pub fn from_rgba(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        let rgba = Zeroizing::new(pixels);
        (Self::dimensions_allowed(width, height)
            && rgba.len() == width as usize * height as usize * 4)
            .then_some(Self {
                width,
                height,
                rgba,
            })
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    pub(super) fn dib(&self) -> Vec<u8> {
        let mut bytes = vec![0; HEADER];
        bytes[0..4].copy_from_slice(&(HEADER as u32).to_le_bytes());
        bytes[4..8].copy_from_slice(&self.width.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.height.to_le_bytes());
        bytes[12] = 1;
        bytes[14] = 32;
        bytes[20..24].copy_from_slice(&(self.rgba.len() as u32).to_le_bytes());
        bytes.reserve_exact(self.rgba.len());
        // BI_RGB has no alpha. Composite over white rather than exposing
        // colors of transparent pixels, never forward source metadata.
        for row in self.rgba.rchunks_exact(self.width as usize * 4) {
            for p in row.as_chunks::<4>().0 {
                let opaque = |v: u8| 255 - (((255 - v) as u16 * p[3] as u16 + 127) / 255) as u8;
                bytes.extend_from_slice(&[opaque(p[2]), opaque(p[1]), opaque(p[0]), 0]);
            }
        }
        bytes
    }

    pub(super) fn from_dib(bytes: &[u8]) -> Option<Self> {
        let (header, pixels) = bytes.split_at_checked(HEADER)?;
        let word =
            |i: usize| u32::from_le_bytes([header[i], header[i + 1], header[i + 2], header[i + 3]]);
        let width = word(4);
        let signed_height = word(8) as i32;
        let height = signed_height.unsigned_abs();
        let depth = match word(12) {
            0x0018_0001 => 3,
            0x0020_0001 => 4,
            _ => return None,
        };
        if word(0) != HEADER as u32
            || !Self::dimensions_allowed(width, height)
            || word(16) != 0
            || word(32) != 0
        {
            return None;
        }
        let row_len = width as usize * depth;
        let stride = row_len.next_multiple_of(4);
        if pixels.len() != stride * height as usize
            || (word(20) != 0 && word(20) as usize != pixels.len())
        {
            return None;
        }
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height as usize {
            let origin = if signed_height < 0 {
                y
            } else {
                height as usize - 1 - y
            } * stride;
            for p in pixels[origin..origin + row_len].chunks_exact(depth) {
                rgba.extend_from_slice(&[p[2], p[1], p[0], 255]);
            }
        }
        Self::from_rgba(width, height, rgba)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dib_orientation_padding_and_transparency() {
        let pic = ClipboardImage::from_rgba(1, 2, vec![1, 2, 3, 255, 4, 5, 6, 0]).unwrap();
        let mut bytes = pic.dib();
        assert_eq!(&bytes[HEADER..], &[255, 255, 255, 0, 3, 2, 1, 0]);
        assert_eq!(
            ClipboardImage::from_dib(&bytes).unwrap().rgba(),
            &[1, 2, 3, 255, 255, 255, 255, 255]
        );
        bytes[8..12].copy_from_slice(&(-2_i32).to_le_bytes());
        bytes[14] = 24;
        assert_eq!(
            ClipboardImage::from_dib(&bytes).unwrap().rgba(),
            &[255, 255, 255, 255, 1, 2, 3, 255]
        );
    }

    #[test]
    fn reject_invalid_or_oversized_images_before_allocation() {
        let pic = ClipboardImage::from_rgba(1, 1, vec![0; 4]).unwrap();
        let bytes = pic.dib();
        for end in 0..bytes.len() {
            assert!(ClipboardImage::from_dib(&bytes[..end]).is_none());
        }
        for (i, v) in [
            (0, 108_u32),
            (4, 0),
            (8, 0x80000000),
            (12, 0x100001),
            (16, 1),
            (20, 900),
            (32, 1),
        ] {
            let mut bad = bytes.clone();
            bad[i..i + 4].copy_from_slice(&v.to_le_bytes());
            assert!(ClipboardImage::from_dib(&bad).is_none());
        }
        assert!(!ClipboardImage::dimensions_allowed(4096, 4096));
        assert!(ClipboardImage::dimensions_allowed(1920, 1080));
        assert!(ClipboardImage::from_rgba(1, 1, Vec::new()).is_none());
    }
}

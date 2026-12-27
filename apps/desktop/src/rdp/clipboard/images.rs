//! Decode only the image bytes already present in the clipboard. Neither
//! file paths nor image metadata are forwarded to the remote desktop.
use std::io::Cursor;

use gpui::App;
#[cfg(any(not(target_os = "linux"), test))]
use gpui::ClipboardItem;
use image::{ImageDecoder as _, ImageFormat};
use shellpp_rdp::ClipboardImage;
use zeroize::Zeroizing;

const MAX_SOURCE: usize = 16 * 1024 * 1024;
const MAX_DECODED: u64 = 32 * 1024 * 1024;

pub(super) fn decode(bytes: Zeroizing<Vec<u8>>) -> Option<ClipboardImage> {
    if bytes.len() > MAX_SOURCE {
        return None;
    }
    let format = image::guess_format(&bytes).ok()?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP | ImageFormat::Bmp
    ) {
        return None;
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes.as_slice()), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(ClipboardImage::MAX_EDGE);
    limits.max_image_height = Some(ClipboardImage::MAX_EDGE);
    limits.max_alloc = Some(MAX_DECODED);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if !ClipboardImage::dimensions_allowed(width, height) || decoder.total_bytes() > MAX_DECODED {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut image = image::DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    ClipboardImage::from_rgba(image.width(), image.height(), image.into_rgba8().into_raw())
}

// GPUI can read images on Linux but its native clipboard writer only
// accepts text. Keep the arboard owner alive to serve X11 selection requests.
#[derive(Default)]
pub(super) struct Writer {
    #[cfg(all(target_os = "linux", not(test)))]
    owner: Option<arboard::Clipboard>,
}

#[cfg(all(target_os = "linux", not(test)))]
pub(super) type Prepared = ClipboardImage;

#[cfg(all(target_os = "linux", not(test)))]
pub(super) fn prepare(image: ClipboardImage) -> Option<Prepared> {
    Some(image)
}

#[cfg(all(target_os = "linux", not(test)))]
impl Writer {
    pub(super) fn write(&mut self, image: Prepared, _: &mut App) -> bool {
        if self.owner.is_none() {
            self.owner = arboard::Clipboard::new().ok();
        }
        let (width, height) = image.dimensions();
        self.owner.as_mut().is_some_and(|clipboard| {
            clipboard
                .set_image(arboard::ImageData {
                    width: width as usize,
                    height: height as usize,
                    bytes: image.rgba().into(),
                })
                .is_ok()
        })
    }
}

#[cfg(any(not(target_os = "linux"), test))]
pub(super) type Prepared = ClipboardItem;

#[cfg(any(not(target_os = "linux"), test))]
pub(super) fn prepare(image: ClipboardImage) -> Option<Prepared> {
    use image::ImageEncoder as _;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};

    let (width, height) = image.dimensions();
    let mut bytes = vec![];
    PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::Sub)
        .write_image(image.rgba(), width, height, image::ExtendedColorType::Rgba8)
        .ok()?;
    let png = gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes);
    Some(ClipboardItem {
        entries: vec![gpui::ClipboardEntry::Image(png)],
    })
}

#[cfg(any(not(target_os = "linux"), test))]
impl Writer {
    pub(super) fn write(&mut self, item: Prepared, cx: &mut App) -> bool {
        cx.write_to_clipboard(item);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(format: ImageFormat, width: u32, height: u32) -> Zeroizing<Vec<u8>> {
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(width, height)
            .write_to(&mut bytes, format)
            .unwrap();
        Zeroizing::new(bytes.into_inner())
    }

    #[test]
    fn supported_images_decode_and_malformed_or_oversized_data_is_rejected() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::WebP,
            ImageFormat::Bmp,
        ] {
            let image = decode(encoded(format, 2, 1)).unwrap();
            assert_eq!(image.dimensions(), (2, 1));
            assert_eq!(image.rgba().len(), 8);
        }
        assert!(decode(Zeroizing::new(b"GIF89a".to_vec())).is_none());
        assert!(decode(Zeroizing::new(b"\x89PNG\r\n\x1a\n".to_vec())).is_none());
        assert!(decode(encoded(ImageFormat::Png, 4097, 1)).is_none());
        let mut oversized = encoded(ImageFormat::Bmp, 2, 1);
        oversized[18..22].copy_from_slice(&2049_u32.to_le_bytes());
        oversized[22..26].copy_from_slice(&1024_u32.to_le_bytes());
        assert!(decode(oversized).is_none());
    }
}

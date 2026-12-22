use std::io::Cursor;

use image::{ImageFormat, ImageReader, Limits, RgbaImage};

use crate::protocol::Reason;

pub use pastevia_proto::{MAX_IMAGE_BYTES, Mime};
pub const MAX_PIXELS: u64 = 40_000_000;
const MAX_PROGRESSIVE_PIXELS: u64 = 25_000_000;
const SPARE_ALLOC: u64 = 1 << 20;
const MAX_ROW_PIXELS: u64 = 1 << 22;

fn image_format(mime: Mime) -> Option<(ImageFormat, &'static [u8])> {
    match mime {
        Mime::Png => Some((ImageFormat::Png, b"\x89PNG\r\n\x1a\n")),
        Mime::Jpeg => Some((ImageFormat::Jpeg, &[0xFF, 0xD8, 0xFF])),
        Mime::Rich | Mime::File => None,
    }
}

fn png_row_pixels(format: ImageFormat, bytes: &[u8]) -> u64 {
    match bytes.get(16..20) {
        Some(&[a, b, c, d]) if format == ImageFormat::Png => {
            u64::from(u32::from_be_bytes([a, b, c, d])).min(MAX_ROW_PIXELS)
        }
        _ => 0,
    }
}

fn reader(format: ImageFormat, bytes: &[u8], pixels: u64) -> ImageReader<Cursor<&[u8]>> {
    let pixels = pixels + png_row_pixels(format, bytes);
    let mut limits = Limits::default();
    limits.max_alloc = Some(SPARE_ALLOC + 3 * bytes.len() as u64 + 8 * pixels);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    reader
}

#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub mime: Mime,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picture")
            .field("mime", &self.mime)
            .field("len", &self.bytes.len())
            .field("width", &self.width)
            .field("height", &self.height)
            .finish()
    }
}

fn progressive(jpeg: &[u8]) -> bool {
    let mut rest = &jpeg[2..];
    loop {
        match rest {
            [0xFF, 0xFF, ..] => rest = &rest[1..],
            [0xFF, 0xDA, ..] => return false,
            [0xFF, 0xC2, ..] => return true,
            [0xFF, _, high, low, ..] => {
                let len = usize::from(u16::from_be_bytes([*high, *low]));
                match rest.get(2 + len..) {
                    Some(next) if len >= 2 => rest = next,
                    _ => return true,
                }
            }
            _ => return true,
        }
    }
}

impl Picture {
    pub fn check(mime: &str, bytes: Vec<u8>) -> Result<Picture, Reason> {
        let mime = Mime::parse(mime).ok_or(Reason::UnsupportedMime)?;
        let (format, magic) = image_format(mime).ok_or(Reason::UnsupportedMime)?;
        if bytes.is_empty() {
            return Err(Reason::Malformed);
        }
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(Reason::TooLarge);
        }
        if !bytes.starts_with(magic) {
            return Err(Reason::UnsupportedMime);
        }
        let (width, height) = reader(format, &bytes, 0)
            .into_dimensions()
            .map_err(|_| Reason::Malformed)?;
        let most = if mime == Mime::Jpeg && progressive(&bytes) {
            MAX_PROGRESSIVE_PIXELS
        } else {
            MAX_PIXELS
        };
        if u64::from(width) * u64::from(height) > most {
            return Err(Reason::TooLarge);
        }
        Ok(Picture {
            mime,
            bytes,
            width,
            height,
        })
    }

    pub fn rgba(&self) -> Result<(u32, u32, Vec<u8>), Reason> {
        let (format, _) = image_format(self.mime).ok_or(Reason::UnsupportedMime)?;
        let pixels = u64::from(self.width) * u64::from(self.height);
        let img = reader(format, &self.bytes, pixels)
            .decode()
            .map_err(|_| Reason::Malformed)?
            .to_rgba8();
        Ok((img.width(), img.height(), img.into_raw()))
    }

    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Picture, Reason> {
        let img = RgbaImage::from_raw(width, height, rgba.to_vec()).ok_or(Reason::Malformed)?;
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png)
            .map_err(|_| Reason::Malformed)?;
        Picture::check(Mime::Png.as_str(), out.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Reason;
    use image::{ImageFormat, RgbaImage};
    use std::io::Cursor;

    fn encoded(w: u32, h: u32, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let img = RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        if format == ImageFormat::Jpeg {
            image::DynamicImage::ImageRgba8(img)
                .to_rgb8()
                .write_to(&mut out, format)
                .unwrap();
        } else {
            img.write_to(&mut out, format).unwrap();
        }
        out.into_inner()
    }

    fn png_header(w: u32, h: u32) -> Vec<u8> {
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(b"IHDR");
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(&ihdr);
        out.extend_from_slice(&crc32(&ihdr).to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(b"IDAT");
        out.extend_from_slice(&crc32(b"IDAT").to_be_bytes());
        out
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for b in data {
            crc ^= u32::from(*b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    #[test]
    fn accepts_png_and_jpeg() {
        let p = Picture::check("image/png", encoded(3, 2, ImageFormat::Png)).unwrap();
        assert_eq!((p.mime, p.width, p.height), (Mime::Png, 3, 2));
        let j = Picture::check("image/jpeg", encoded(4, 5, ImageFormat::Jpeg)).unwrap();
        assert_eq!((j.mime, j.width, j.height), (Mime::Jpeg, 4, 5));
        assert_eq!(Mime::Png.as_str(), "image/png");
        assert_eq!(Mime::parse("image/jpeg"), Some(Mime::Jpeg));
        assert_eq!(Mime::parse("image/gif"), None);
    }

    #[test]
    fn rejects_unknown_mime() {
        let r = Picture::check("image/webp", encoded(1, 1, ImageFormat::Png));
        assert_eq!(r, Err(Reason::UnsupportedMime));
    }

    #[test]
    fn rejects_magic_mismatch() {
        let r = Picture::check("image/jpeg", encoded(1, 1, ImageFormat::Png));
        assert_eq!(r, Err(Reason::UnsupportedMime));
    }

    #[test]
    fn rejects_empty() {
        assert_eq!(
            Picture::check("image/png", Vec::new()),
            Err(Reason::Malformed)
        );
    }

    #[test]
    fn size_limit_is_inclusive() {
        let mut bytes = encoded(2, 2, ImageFormat::Png);
        bytes.resize(MAX_IMAGE_BYTES, 0);
        assert!(Picture::check("image/png", bytes.clone()).is_ok());
        bytes.push(0);
        assert_eq!(Picture::check("image/png", bytes), Err(Reason::TooLarge));
    }

    #[test]
    fn rejects_pixel_bomb_from_header() {
        let r = Picture::check("image/png", png_header(8000, 6000));
        assert_eq!(r, Err(Reason::TooLarge));
        assert!(Picture::check("image/png", png_header(4000, 2000)).is_ok());
    }

    fn jpeg_header(marker: u8, w: u16, h: u16) -> Vec<u8> {
        let mut bytes = encoded(8, 8, ImageFormat::Jpeg);
        let sof = bytes.windows(2).position(|b| b == [0xFF, 0xC0]).unwrap();
        bytes[sof + 1] = marker;
        bytes[sof + 5..sof + 7].copy_from_slice(&h.to_be_bytes());
        bytes[sof + 7..sof + 9].copy_from_slice(&w.to_be_bytes());
        bytes
    }

    #[test]
    fn big_progressive_jpeg_is_too_large() {
        let check = |marker, w, h| Picture::check("image/jpeg", jpeg_header(marker, w, h));
        assert_eq!(check(0xC2, 5001, 5000), Err(Reason::TooLarge));
        assert!(check(0xC2, 5000, 5000).is_ok());
        assert!(check(0xC0, 8000, 5000).is_ok());
    }

    #[test]
    fn progressive_marker_is_found_past_other_segments() {
        let plain = jpeg_header(0xC0, 8000, 5000);
        let with = |segment: &[u8]| [&plain[..2], segment, &plain[2..]].concat();
        let exif = [0xFF, 0xE1, 0, 6, 0xFF, 0xC2, 0, 0];
        assert!(Picture::check("image/jpeg", with(&exif)).is_ok());
        let late = jpeg_header(0xC2, 8000, 5000);
        let late = [&late[..2], &exif, &[0xFF], &late[2..]].concat();
        assert_eq!(Picture::check("image/jpeg", late), Err(Reason::TooLarge));
        assert!(progressive(&[0xFF, 0xD8, 0x00]));
        assert!(progressive(&[0xFF, 0xD8, 0xFF, 0xE1, 0xFF, 0xFF]));
    }

    #[test]
    fn very_wide_png_is_accepted() {
        for width in [300_000, 1_000_000] {
            let p = Picture::check("image/png", encoded(width, 1, ImageFormat::Png)).unwrap();
            assert_eq!((p.width, p.height), (width, 1));
            assert_eq!(p.rgba().unwrap().0, width);
        }
    }

    #[test]
    fn garbage_after_magic_is_malformed() {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend_from_slice(b"not a chunk");
        assert_eq!(Picture::check("image/png", bytes), Err(Reason::Malformed));
        assert_eq!(
            Picture::check("image/jpeg", vec![0xFF, 0xD8, 0xFF, 0x00]),
            Err(Reason::Malformed)
        );
    }

    #[test]
    fn rgba_round_trip() {
        let px = [1, 2, 3, 255, 4, 5, 6, 255];
        let p = Picture::from_rgba(2, 1, &px).unwrap();
        assert_eq!(p.mime, Mime::Png);
        assert_eq!(p.rgba().unwrap(), (2, 1, px.to_vec()));
        assert_eq!(Picture::from_rgba(2, 2, &px), Err(Reason::Malformed));
    }

    #[test]
    fn jpeg_decodes_to_rgba() {
        let j = Picture::check("image/jpeg", encoded(4, 5, ImageFormat::Jpeg)).unwrap();
        let (w, h, px) = j.rgba().unwrap();
        assert_eq!((w, h, px.len()), (4, 5, 80));
    }

    #[test]
    fn header_only_picture_fails_full_decode() {
        let p = Picture::check("image/png", png_header(2, 2)).unwrap();
        assert_eq!(p.rgba(), Err(Reason::Malformed));
    }

    #[test]
    fn debug_hides_bytes() {
        let p = Picture::check("image/png", encoded(1, 1, ImageFormat::Png)).unwrap();
        let s = format!("{p:?}");
        assert!(s.contains("len"));
        assert!(!s.contains("bytes"));
        assert!(!s.contains("137"));
    }

    #[test]
    fn mime_serializes_as_string() {
        assert_eq!(
            serde_json::to_string(&Mime::Jpeg).unwrap(),
            "\"image/jpeg\""
        );
    }

    #[test]
    fn rich_mime_is_not_a_picture() {
        let r = Picture::check(Mime::Rich.as_str(), b"{}".to_vec());
        assert_eq!(r, Err(Reason::UnsupportedMime));
    }
}

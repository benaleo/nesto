use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits};

use crate::error::AppError;

const MAX_PIXELS: u64 = 12_500_000;
const MAX_SIDE: u64 = 16383;
const MAX_DECODED: u64 = 100 * 1024 * 1024;
const MAX_LOSSLESS_PIXELS: u64 = 5_000_000;

pub fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::WebP),
        _ => None,
    }
}

fn decode_error(e: ImageError) -> AppError {
    match e {
        ImageError::Limits(_) => AppError::ImageTooLarge,
        _ => AppError::UnsupportedImage,
    }
}

fn check_size(width: u64, height: u64) -> Result<u64, AppError> {
    let pixels = width.saturating_mul(height);
    if width > MAX_SIDE || height > MAX_SIDE || pixels > MAX_PIXELS {
        return Err(AppError::ImageTooLarge);
    }
    Ok(pixels)
}

/// png or jpeg to webp. webp input is stored as is by the caller.
pub fn to_webp(bytes: &[u8]) -> Result<Vec<u8>, AppError> {
    let format = match sniff(bytes) {
        Some(f @ (ImageFormat::Png | ImageFormat::Jpeg)) => f,
        _ => return Err(AppError::UnsupportedImage),
    };
    let size = imagesize::blob_size(bytes).map_err(|_| AppError::UnsupportedImage)?;
    check_size(size.width as u64, size.height as u64)?;

    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODED);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    // the decoder may read another size than the header probe
    let (width, height) = decoder.dimensions();
    let pixels = check_size(width.into(), height.into())?;
    if decoder.total_bytes() > MAX_DECODED {
        return Err(AppError::ImageTooLarge);
    }
    let orientation = decoder.orientation().map_err(decode_error)?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    // by value, so the decoded source is freed before encoding
    img = if img.color().has_alpha() {
        DynamicImage::ImageRgba8(img.into_rgba8())
    } else {
        DynamicImage::ImageRgb8(img.into_rgb8())
    };
    if format == ImageFormat::Jpeg {
        img.apply_orientation(orientation);
    }
    let (lossless, quality) = match format {
        ImageFormat::Jpeg => (false, 85.0),
        _ if pixels <= MAX_LOSSLESS_PIXELS => (true, 75.0),
        _ => (false, 90.0),
    };
    let encoder = if img.color().has_alpha() {
        webp::Encoder::from_rgba(img.as_bytes(), img.width(), img.height())
    } else {
        webp::Encoder::from_rgb(img.as_bytes(), img.width(), img.height())
    };
    let out = encoder
        .encode_simple(lossless, quality)
        .map_err(|_| AppError::Internal)?;
    Ok(out.to_vec())
}

#[cfg(test)]
mod tests {
    use image::RgbImage;

    use super::*;

    fn picture(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(RgbImage::new(width, height))
            .write_to(&mut out, format)
            .unwrap();
        out.into_inner()
    }

    fn dimensions(bytes: &[u8]) -> (usize, usize) {
        let size = imagesize::blob_size(bytes).unwrap();
        (size.width, size.height)
    }

    fn crc32(data: &[u8]) -> u32 {
        !data.iter().fold(!0u32, |crc, &b| {
            (0..8).fold(crc ^ u32::from(b), |c, _| {
                (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())
            })
        })
    }

    fn empty_png(width: u32, height: u32, depth: u8) -> Vec<u8> {
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend(width.to_be_bytes());
        ihdr.extend(height.to_be_bytes());
        ihdr.extend([depth, 6, 0, 0, 0]);
        let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\x0d".to_vec();
        v.extend(&ihdr);
        v.extend(crc32(&ihdr).to_be_bytes());
        v.extend(b"\0\0\0\0IDAT");
        v.extend(crc32(b"IDAT").to_be_bytes());
        v
    }

    #[test]
    fn small_png_is_lossless_and_large_png_is_lossy() {
        let small = to_webp(&picture(8, 8, ImageFormat::Png)).unwrap();
        assert_eq!(&small[12..16], b"VP8L");
        let large = to_webp(&picture(2300, 2200, ImageFormat::Png)).unwrap();
        assert_eq!(&large[12..16], b"VP8 ");
    }

    #[test]
    fn jpeg_orientation_is_applied() {
        let plain = picture(40, 20, ImageFormat::Jpeg);
        assert_eq!(dimensions(&to_webp(&plain).unwrap()), (40, 20));

        // app1 segment holding one tiff entry: orientation = 6
        let mut rotated = plain[..2].to_vec();
        rotated.extend(b"\xff\xe1\x00\x22Exif\0\0MM\x00\x2a\x00\x00\x00\x08\x00\x01");
        rotated.extend(b"\x01\x12\x00\x03\x00\x00\x00\x01\x00\x06\x00\x00\x00\x00\x00\x00");
        rotated.extend(&plain[2..]);
        assert_eq!(dimensions(&to_webp(&rotated).unwrap()), (20, 40));
    }

    #[test]
    fn other_input_is_refused() {
        for bad in [&b"hello"[..], b"GIF89a\x01\0\x01\0\0\0\0", b"\xff\xd8\xff"] {
            assert_eq!(to_webp(bad), Err(AppError::UnsupportedImage));
        }
    }

    #[test]
    fn a_side_over_the_webp_limit_is_refused() {
        assert_eq!(
            to_webp(&empty_png(16384, 1, 8)),
            Err(AppError::ImageTooLarge)
        );
        assert_eq!(
            to_webp(&empty_png(1, 16384, 8)),
            Err(AppError::ImageTooLarge)
        );
    }

    #[test]
    fn the_pixel_cap_is_checked_before_decoding() {
        assert_eq!(
            to_webp(&empty_png(5000, 2501, 8)),
            Err(AppError::ImageTooLarge)
        );
    }
}

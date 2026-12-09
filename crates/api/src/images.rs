//! Decoding pictures the server didn't make (uploads, library artwork) with fixed limits, so
//! a small file that claims a huge size can't take much memory.

use std::io::{BufRead, Cursor, Seek};

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};

/// The widest or tallest picture decoded, in pixels.
const MAX_SIDE: u32 = 12_000;
/// The most memory one decode may allocate.
const MAX_ALLOC: u64 = 256 << 20;

fn limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    limits
}

fn unreadable(e: image::ImageError) -> String {
    format!("not a picture this server can read ({e})")
}

/// Decodes a picture whose format is already known or guessed, within the limits, and turns
/// it upright.
pub(crate) fn decode<R: BufRead + Seek>(
    mut reader: ImageReader<R>,
) -> Result<DynamicImage, String> {
    reader.limits(limits());
    let mut decoder = reader.into_decoder().map_err(unreadable)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// Decodes an uploaded picture: the content decides, never a header or a file name, and it
/// must be a PNG, JPEG or WebP image.
pub(crate) fn decode_upload(data: &[u8]) -> Result<DynamicImage, String> {
    let reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
    ) {
        return Err("use a PNG, JPEG or WebP picture".into());
    }
    decode(reader)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::GrayImage::new(width, height)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn pictures_past_the_size_limit_are_refused() {
        assert!(decode_upload(&png(MAX_SIDE, 1)).is_ok());
        let wide = png(MAX_SIDE + 1, 1);
        assert!(wide.len() < 1024, "a small file");
        assert!(decode_upload(&wide).is_err());
        assert!(decode_upload(&png(1, MAX_SIDE + 1)).is_err());
    }
}

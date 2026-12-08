//! The server's logo (Server → Appearance; docs/decisions.md, Branding): checked, kept in
//! the data folder, held in memory, and served to anyone, the sign-in page included.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use axum::body::Bytes;

/// The largest logo file accepted.
pub const MAX_LOGO_BYTES: usize = 1 << 20;
/// A logo is shown at most ~48 CSS px tall (the signed-out pages); this covers 3x screens
/// with room to spare. Wider ones keep their aspect ratio up to [`MAX_WIDTH`].
const MAX_HEIGHT: u32 = 256;
const MAX_WIDTH: u32 = 1024;
/// The file in the branding folder.
const FILE: &str = "logo.png";

/// The stored logo: always a PNG, and a version token that changes with it.
pub struct Logo {
    pub png: Bytes,
    pub version: String,
}

impl Logo {
    fn new(png: Vec<u8>) -> Self {
        let mut hasher = std::hash::DefaultHasher::new();
        png.hash(&mut hasher);
        Self {
            version: format!("{:016x}", hasher.finish()),
            png: Bytes::from(png),
        }
    }

    /// Where clients fetch it. The version makes it cacheable for good.
    pub fn url(&self) -> String {
        format!("/api/v1/system/logo?v={}", self.version)
    }
}

/// The logo, if there is one. Writes take [`Branding::write_lock`] so the file on disk and
/// the copy in memory change together.
pub struct Branding {
    dir: PathBuf,
    logo: RwLock<Option<Arc<Logo>>>,
    write_lock: tokio::sync::Mutex<()>,
}

impl Branding {
    /// Reads the stored logo from `dir`, if there is one. A file that can't be read is
    /// logged and left alone; the server then shows TruckBed's mark.
    pub async fn load(dir: PathBuf) -> Self {
        let logo = match tokio::fs::read(dir.join(FILE)).await {
            Ok(png) => Some(Arc::new(Logo::new(png))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                tracing::warn!(path = %dir.join(FILE).display(), "can't read the logo: {e}");
                None
            }
        };
        Self {
            dir,
            logo: RwLock::new(logo),
            write_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn logo(&self) -> Option<Arc<Logo>> {
        self.logo.read().map_or(None, |logo| logo.clone())
    }

    fn swap(&self, logo: Option<Arc<Logo>>) {
        match self.logo.write() {
            Ok(mut slot) => *slot = logo,
            Err(poisoned) => *poisoned.into_inner() = logo,
        }
    }

    /// Stores a checked PNG ([`logo_png`]) as the logo. Written under a unique temporary
    /// name, then renamed over the old one.
    pub async fn set(&self, png: Vec<u8>) -> std::io::Result<Arc<Logo>> {
        let _write = self.write_lock.lock().await;
        tokio::fs::create_dir_all(&self.dir).await?;
        let tmp = self
            .dir
            .join(format!(".{FILE}.{:016x}.tmp", rand::random::<u64>()));
        if let Err(e) = tokio::fs::write(&tmp, &png).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
        if let Err(e) = tokio::fs::rename(&tmp, self.dir.join(FILE)).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
        let logo = Arc::new(Logo::new(png));
        self.swap(Some(logo.clone()));
        Ok(logo)
    }

    /// Removes the logo; TruckBed's mark shows again.
    pub async fn remove(&self) -> std::io::Result<()> {
        let _write = self.write_lock.lock().await;
        match tokio::fs::remove_file(self.dir.join(FILE)).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        self.swap(None);
        Ok(())
    }
}

/// Checks an uploaded logo and turns it into the PNG that is stored. The content decides,
/// never a header or a file name: it must be a PNG, JPEG or WebP image that decodes. It is
/// turned upright, made no larger than 1024 × 256 px (keeping its aspect ratio) and written
/// out again as a PNG, so transparency stays and the original's metadata doesn't.
pub fn logo_png(data: &[u8]) -> Result<Vec<u8>, String> {
    use image::ImageDecoder;
    let unreadable = |e: image::ImageError| format!("not a picture this server can read ({e})");
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)
    ) {
        return Err("use a PNG, JPEG or WebP picture".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(unreadable)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    img.apply_orientation(orientation);
    if img.width() == 0 || img.height() == 0 {
        return Err("the picture is empty".into());
    }
    if img.width() > MAX_WIDTH || img.height() > MAX_HEIGHT {
        img = img.resize(MAX_WIDTH, MAX_HEIGHT, image::imageops::FilterType::Lanczos3);
    }
    let mut out = Vec::new();
    img.into_rgba8()
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 128]));
        let mut out = Vec::new();
        let img = if format == image::ImageFormat::Jpeg {
            image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(img).into_rgb8())
        } else {
            image::DynamicImage::ImageRgba8(img)
        };
        img.write_to(&mut std::io::Cursor::new(&mut out), format)
            .unwrap();
        out
    }

    #[test]
    fn a_big_logo_shrinks_into_the_bounds_keeping_its_shape() {
        let png = logo_png(&encoded(2000, 400, image::ImageFormat::Png)).unwrap();
        let img = image::load_from_memory(&png).unwrap();
        assert_eq!((img.width(), img.height()), (1024, 205));
        assert!(img.color().has_alpha(), "transparency stays");
    }

    #[test]
    fn a_small_logo_keeps_its_size() {
        let png = logo_png(&encoded(120, 40, image::ImageFormat::WebP)).unwrap();
        let img = image::load_from_memory(&png).unwrap();
        assert_eq!((img.width(), img.height()), (120, 40));
    }

    #[test]
    fn only_real_pictures_of_the_three_formats() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#;
        assert!(logo_png(svg).is_err());
        assert!(logo_png(b"just some text, named logo.png").is_err());
        assert!(logo_png(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").is_err());
        let mut cut = encoded(64, 64, image::ImageFormat::Png);
        cut.truncate(cut.len() / 2);
        assert!(logo_png(&cut).is_err(), "a PNG that doesn't decode");
    }

    /// The logo is a file in the branding folder: a restart finds it, and no temporary file
    /// is left behind.
    #[tokio::test]
    async fn a_stored_logo_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("branding");
        let branding = Branding::load(folder.clone()).await;
        assert!(branding.logo().is_none());
        let png = logo_png(&encoded(30, 10, image::ImageFormat::Png)).unwrap();
        let stored = branding.set(png.clone()).await.unwrap();
        let again = Branding::load(folder.clone()).await;
        let found = again.logo().expect("found after a restart");
        assert_eq!(found.png.as_ref(), png.as_slice());
        assert_eq!(found.version, stored.version);
        let names: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, [FILE]);
        again.remove().await.unwrap();
        assert!(again.logo().is_none());
        assert!(Branding::load(folder).await.logo().is_none());
    }
}

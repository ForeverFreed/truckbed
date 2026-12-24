//! The server's logo: uploaded and removed with the `appearance` area, checked by its content,
//! served to anyone, named in `GET /system/info`, and announced to open clients.

use crate::common::{Harness, open_events, read_until, role, user};
use axum::body::Body;
use axum::http::{Method, StatusCode, header};
use serde_json::{Value, json};

/// A picture of `width` × `height` in `format` (opaque for JPEG, half transparent otherwise).
fn picture(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
    let rgba = image::RgbaImage::from_pixel(width, height, image::Rgba([30, 120, 200, 128]));
    let img = if format == image::ImageFormat::Jpeg {
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(rgba).into_rgb8())
    } else {
        image::DynamicImage::ImageRgba8(rgba)
    };
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), format)
        .unwrap();
    out
}

async fn upload(
    h: &Harness,
    token: Option<&str>,
    body: Vec<u8>,
    content_type: &str,
) -> crate::common::Resp {
    h.send_body(
        Method::PUT,
        "/api/v1/system/logo",
        token,
        Body::from(body),
        &[("content-type", content_type)],
    )
    .await
}

async fn logo_url(h: &Harness) -> Value {
    h.get("/api/v1/system/info", None).await.json_ok()["logoUrl"].clone()
}

#[tokio::test]
async fn only_settings_managers_change_the_logo() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let users_only = role(
        &h,
        &admin,
        json!({"name": "Helpers", "permissions": ["manage_users"]}),
    )
    .await;
    let (_, helper) = user(&h, &admin, "helper", json!({"roleId": users_only})).await;
    let png = picture(64, 32, image::ImageFormat::Png);

    assert_eq!(
        upload(&h, None, png.clone(), "image/png").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        upload(&h, Some(&helper), png.clone(), "image/png")
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.delete("/api/v1/system/logo", Some(&helper)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(logo_url(&h).await, Value::Null);

    let r = upload(&h, Some(&admin), png, "image/png").await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    assert_eq!(
        h.delete("/api/v1/system/logo", Some(&helper)).await.status,
        StatusCode::FORBIDDEN
    );
    assert!(logo_url(&h).await.is_string(), "still there");
}

#[tokio::test]
async fn the_logo_is_checked_by_its_content() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><script>alert(1)</script></svg>"#;
    for (body, content_type, what) in [
        (svg.to_vec(), "image/svg+xml", "an SVG"),
        (svg.to_vec(), "image/png", "an SVG sent as a PNG"),
        (
            b"plain text in a file named logo.png".to_vec(),
            "image/png",
            "a text file renamed .png",
        ),
        (
            b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec(),
            "image/gif",
            "a GIF",
        ),
        (
            picture(64, 64, image::ImageFormat::Png)[..40].to_vec(),
            "image/png",
            "a cut-off PNG",
        ),
        (Vec::new(), "image/png", "nothing"),
    ] {
        let r = upload(&h, Some(&admin), body, content_type).await;
        assert_eq!(
            r.json_at(StatusCode::BAD_REQUEST)["code"],
            "bad_request",
            "{what}"
        );
    }
    // Over 1 MiB, whatever it is.
    let r = upload(&h, Some(&admin), vec![0x89; (1 << 20) + 1], "image/png").await;
    assert_eq!(
        r.json_at(StatusCode::PAYLOAD_TOO_LARGE)["code"],
        "logo_too_large"
    );
    assert_eq!(logo_url(&h).await, Value::Null, "nothing was stored");

    // A picture of exactly 1 MiB passes the size check (and fails as a picture).
    let mut exactly = picture(8, 8, image::ImageFormat::Png);
    exactly.resize(1 << 20, 0);
    let r = upload(&h, Some(&admin), exactly, "application/octet-stream").await;
    assert_ne!(r.status, StatusCode::PAYLOAD_TOO_LARGE, "{}", r.text());
}

#[tokio::test]
async fn png_jpeg_and_webp_logos_are_served_to_anyone() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let mut urls = Vec::new();
    for (format, width, height) in [
        (image::ImageFormat::Png, 300, 100),
        (image::ImageFormat::Jpeg, 2000, 500),
        (image::ImageFormat::WebP, 90, 30),
    ] {
        // The header says nothing useful: the content decides.
        let r = upload(
            &h,
            Some(&admin),
            picture(width, height, format),
            "application/octet-stream",
        )
        .await;
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{format:?}: {}", r.text());
        let url = logo_url(&h).await.as_str().unwrap().to_owned();
        assert!(url.starts_with("/api/v1/system/logo?v="), "{url}");
        assert!(!urls.contains(&url), "a new logo gets a new URL: {url}");
        urls.push(url.clone());

        // Signed out, as the sign-in page fetches it.
        let r = h.get(&url, None).await;
        assert_eq!(r.status, StatusCode::OK, "{format:?}");
        assert_eq!(r.headers[header::CONTENT_TYPE], "image/png");
        assert_eq!(r.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(
            r.headers[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        let img = image::load_from_memory_with_format(&r.body, image::ImageFormat::Png).unwrap();
        assert!(img.height() <= 256 && img.width() <= 1024, "{format:?}");
        // Shrunk to fit, keeping its shape.
        let expected = if width > 1024 || height > 256 {
            (1024, 256)
        } else {
            (width, height)
        };
        assert_eq!((img.width(), img.height()), expected, "{format:?}");
    }
    // Without the current version (an old URL, or none), it isn't cached for good.
    for stale in ["/api/v1/system/logo", urls[0].as_str()] {
        let r = h.get(stale, None).await;
        assert_eq!(r.status, StatusCode::OK);
        assert_eq!(r.headers[header::CACHE_CONTROL], "no-cache", "{stale}");
    }
}

#[tokio::test]
async fn removing_the_logo_restores_the_default_and_open_clients_hear_of_it() {
    let h = Harness::new().await;
    let admin = h.admin().await;
    let (_, viewer) = user(&h, &admin, "viewer", json!({})).await;
    let announced = json!({"type": "appearance_changed"});
    let count = |seen: &[(String, Value)]| seen.iter().filter(|(_, d)| *d == announced).count();
    let mut events = open_events(&h, &viewer, "").await;

    let r = upload(
        &h,
        Some(&admin),
        picture(40, 40, image::ImageFormat::Png),
        "image/png",
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    read_until(&mut events, |seen| count(seen) == 1).await;
    let url = logo_url(&h).await.as_str().unwrap().to_owned();
    assert_eq!(h.get(&url, None).await.status, StatusCode::OK);

    let r = h.delete("/api/v1/system/logo", Some(&admin)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    read_until(&mut events, |seen| count(seen) == 1).await;
    assert_eq!(logo_url(&h).await, Value::Null);
    let gone = h.get(&url, None).await;
    assert_eq!(gone.json_at(StatusCode::NOT_FOUND)["code"], "not_found");
    // Removing it again is fine.
    assert_eq!(
        h.delete("/api/v1/system/logo", Some(&admin)).await.status,
        StatusCode::NO_CONTENT
    );
}

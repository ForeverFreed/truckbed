//! Two-step sign-in helpers: authenticator-app codes (TOTP, RFC 6238: SHA-1, 6 digits,
//! 30 s steps, one step of clock skew either way), single-use recovery codes, and the QR
//! code that carries the authenticator setup link.

use rand::RngExt;
use sha2::{Digest, Sha256};

/// Bytes of TOTP secret: 160 bits, as RFC 4226 recommends.
pub const TOTP_SECRET_LEN: usize = 20;
/// Recovery codes handed out at a time.
pub const RECOVERY_CODES: usize = 10;

fn totp(secret: &[u8]) -> totp_rs::Totp {
    totp_rs::Builder::new()
        .with_secret(secret.to_vec())
        .build_noncompliant()
}

pub fn new_totp_secret() -> Vec<u8> {
    let mut secret = vec![0u8; TOTP_SECRET_LEN];
    rand::rng().fill(&mut secret[..]);
    secret
}

/// The 6-digit code for a moment (unix seconds). For tests and tools.
pub fn totp_code(secret: &[u8], unix_secs: u64) -> String {
    totp(secret).generate(unix_secs).to_string()
}

/// Checks a typed code (spaces allowed) and returns its time step, which the caller must
/// accept only once (replay protection).
pub fn check_totp(secret: &[u8], code: &str, unix_secs: u64) -> Option<u64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    totp(secret).check(&code, unix_secs)
}

pub fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// RFC 4648 base32 without padding: how authenticator apps take secrets.
pub fn base32(data: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::with_capacity(data.len().div_ceil(5) * 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &byte in data {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buffer >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The `otpauth://` link authenticator apps read from the QR code.
pub fn totp_uri(secret: &[u8], issuer: &str, account: &str) -> String {
    // Colons separate issuer and account in the label, so they can't appear inside either.
    let issuer = issuer.replace(':', " ");
    let account = account.replace(':', " ");
    format!(
        "otpauth://totp/{}:{}?secret={}&issuer={}&algorithm=SHA1&digits=6&period=30",
        percent_encode(&issuer),
        percent_encode(&account),
        base32(secret),
        percent_encode(&issuer)
    )
}

/// New recovery codes, `xxxxx-xxxxx` from an alphabet without look-alikes (50 bits each).
pub fn new_recovery_codes() -> Vec<String> {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut rng = rand::rng();
    (0..RECOVERY_CODES)
        .map(|_| {
            let mut code = String::with_capacity(11);
            for i in 0..10 {
                if i == 5 {
                    code.push('-');
                }
                code.push(ALPHABET[rng.random_range(0..ALPHABET.len())] as char);
            }
            code
        })
        .collect()
}

/// What's stored for a recovery code. Case, spaces and dashes don't matter when typing it.
pub fn hash_recovery_code(code: &str) -> Vec<u8> {
    let normal: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    Sha256::digest(normal.as_bytes()).to_vec()
}

/// Looks like a recovery code rather than an authenticator code.
pub fn is_recovery_code(code: &str) -> bool {
    code.chars().filter(char::is_ascii_alphanumeric).count() == 10
        && code.chars().any(|c| c.is_ascii_alphabetic())
}

/// The text as a QR code, as a self-contained SVG (dark modules on a white, quiet-zoned
/// square; scanners need the contrast whatever the app's theme).
pub fn qr_svg(text: &str) -> Option<String> {
    use qrcodegen::{QrCode, QrCodeEcc};
    let qr = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let border = 4;
    let size = qr.size() + border * 2;
    let mut path = String::new();
    for y in 0..qr.size() {
        for x in 0..qr.size() {
            if qr.get_module(x, y) {
                path.push_str(&format!("M{},{}h1v1h-1z", x + border, y + border));
            }
        }
    }
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" \
         shape-rendering=\"crispEdges\"><rect width=\"100%\" height=\"100%\" fill=\"#fff\"/>\
         <path d=\"{path}\" fill=\"#000\"/></svg>"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_sha1_vectors() {
        // RFC 6238 appendix B, SHA-1 secret; the 8-digit results' last 6 digits.
        let secret = b"12345678901234567890";
        for (time, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
        ] {
            assert_eq!(totp_code(secret, time), code, "t={time}");
            assert_eq!(check_totp(secret, code, time), Some(time / 30));
        }
        // One step of skew either way, not two; spaces are fine; junk isn't.
        assert_eq!(check_totp(secret, "287 082", 59 + 30), Some(1));
        assert_eq!(check_totp(secret, "287082", 59 + 60), None);
        assert_eq!(check_totp(secret, "28708", 59), None);
        assert_eq!(check_totp(secret, "abcdef", 59), None);
    }

    #[test]
    fn base32_and_uri() {
        assert_eq!(base32(b""), "");
        assert_eq!(base32(b"f"), "MY");
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
        assert_eq!(
            base32(b"12345678901234567890"),
            "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
        );
        let uri = totp_uri(b"12345678901234567890", "My TruckBed", "sam@home");
        assert_eq!(
            uri,
            "otpauth://totp/My%20TruckBed:sam%40home?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ\
             &issuer=My%20TruckBed&algorithm=SHA1&digits=6&period=30"
        );
        assert_eq!(new_totp_secret().len(), TOTP_SECRET_LEN);
        let svg = qr_svg(&uri).unwrap();
        assert!(svg.starts_with("<svg") && svg.contains("<path d=\"M"));
    }

    #[test]
    fn recovery_codes() {
        let codes = new_recovery_codes();
        assert_eq!(codes.len(), RECOVERY_CODES);
        let unique: std::collections::HashSet<_> = codes.iter().collect();
        assert_eq!(unique.len(), RECOVERY_CODES);
        for code in &codes {
            assert_eq!(code.len(), 11);
            assert!(is_recovery_code(code));
        }
        assert_eq!(
            hash_recovery_code("abcde-fghjk"),
            hash_recovery_code(" ABCDE FGHJK ")
        );
        assert!(!is_recovery_code("123456"));
    }
}

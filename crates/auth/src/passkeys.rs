//! Passkeys (WebAuthn) through `webauthn-rs`. The relying party is the host the browser is
//! on: credentials are bound to it by the browser, so they only work on the address they
//! were created on. Browsers allow passkeys only in secure contexts (HTTPS, or localhost).

pub use webauthn_rs::prelude;
use webauthn_rs::prelude::{Url, Webauthn, WebauthnBuilder};

/// The WebAuthn verifier for a page origin such as `https://media.example.com`, and its
/// relying-party id (the host name).
pub fn relying_party(origin: &str, name: &str) -> Result<(Webauthn, String), String> {
    let url = Url::parse(origin).map_err(|e| format!("bad origin `{origin}`: {e}"))?;
    let host = url
        .host_str()
        .ok_or_else(|| format!("origin `{origin}` has no host"))?
        .to_owned();
    let webauthn = WebauthnBuilder::new(&host, &url)
        .map_err(|e| e.to_string())?
        .rp_name(name)
        .build()
        .map_err(|e| e.to_string())?;
    Ok((webauthn, host))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relying_party_follows_the_origin() {
        let (rp, id) = relying_party("https://media.example.com", "TruckBed").unwrap();
        assert_eq!(id, "media.example.com");
        let (options, _state) = rp
            .start_passkey_registration(prelude::Uuid::new_v4(), "sam", "Sam", None)
            .unwrap();
        let json = serde_json::to_value(&options).unwrap();
        assert_eq!(json["publicKey"]["rp"]["id"], "media.example.com");
        assert_eq!(json["publicKey"]["rp"]["name"], "TruckBed");
        let (_, id) = relying_party("http://localhost:8420", "TruckBed").unwrap();
        assert_eq!(id, "localhost");
        assert!(relying_party("not a url", "TruckBed").is_err());
    }
}

//! What each kind of destination is sent: pure functions from a destination and a message
//! to the request, so tests check the exact request. Also what a service answered, in
//! words, and how a destination's secret is kept out of those words.

use serde_json::{Value, json};
use truckbed_auth::mail::OutgoingEmail;
use truckbed_core::model::DestinationKind;
use truckbed_db::notifications::Destination;

use crate::message::Message;

/// Where the services are, for the kinds whose address isn't the destination's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// The Telegram Bot API, without a trailing `/`.
    pub telegram: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            telegram: "https://api.telegram.org".into(),
        }
    }
}

/// A JSON `POST`.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpRequest {
    pub url: String,
    /// Besides `Content-Type: application/json` and the user agent.
    pub headers: Vec<(&'static str, String)>,
    pub body: Value,
}

/// One delivery, ready to send.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Http(HttpRequest),
    Email(OutgoingEmail),
}

/// Discord refuses longer messages.
const DISCORD_MAX: usize = 2000;
/// Telegram refuses longer messages.
const TELEGRAM_MAX: usize = 4096;

/// The request that delivers `message` to `destination`. `server`: the server's name, which
/// signs emails. Fails when the destination lacks what its kind needs.
pub fn build(
    destination: &Destination,
    message: &Message,
    endpoints: &Endpoints,
    server: &str,
) -> Result<Request, String> {
    let secret = || {
        destination
            .secret
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| missing(destination.kind))
    };
    match destination.kind {
        DestinationKind::Discord => Ok(Request::Http(HttpRequest {
            url: http_url(secret()?)?,
            headers: vec![],
            body: json!({
                "content": clip(&format!("**{}**\n{}", message.title, message.text), DISCORD_MAX),
                // Names and titles come from users and files: no @everyone.
                "allowed_mentions": { "parse": [] },
            }),
        })),
        DestinationKind::Ntfy => {
            let server_url = destination
                .server_url
                .as_deref()
                .ok_or_else(|| missing(destination.kind))?;
            let topic = destination
                .topic
                .as_deref()
                .filter(|t| !t.is_empty())
                .ok_or_else(|| "an ntfy destination needs a topic".to_owned())?;
            let mut headers = Vec::new();
            if let Some(token) = destination.secret.as_deref().filter(|s| !s.is_empty()) {
                headers.push(("Authorization", format!("Bearer {token}")));
            }
            // JSON publishing: the server's root URL, the topic in the body.
            Ok(Request::Http(HttpRequest {
                url: http_url(server_url)?,
                headers,
                body: json!({
                    "topic": topic,
                    "title": message.title,
                    "message": message.text,
                }),
            }))
        }
        DestinationKind::Telegram => {
            let chat = destination
                .chat_id
                .as_deref()
                .filter(|c| !c.is_empty())
                .ok_or_else(|| "a Telegram destination needs a chat".to_owned())?;
            Ok(Request::Http(HttpRequest {
                url: format!(
                    "{}/bot{}/sendMessage",
                    endpoints.telegram.trim_end_matches('/'),
                    secret()?
                ),
                headers: vec![],
                // Plain text: no parse mode, so nothing in a name needs escaping.
                body: json!({
                    "chat_id": chat,
                    "text": clip(&format!("{}\n{}", message.title, message.text), TELEGRAM_MAX),
                    "disable_web_page_preview": true,
                }),
            }))
        }
        DestinationKind::Email => {
            let to = destination
                .email
                .as_deref()
                .filter(|e| !e.is_empty())
                .ok_or_else(|| missing(destination.kind))?;
            Ok(Request::Email(OutgoingEmail {
                to: to.to_owned(),
                subject: message.title.clone(),
                body: format!("{}\n\n-- \n{server}\n", message.text),
            }))
        }
        DestinationKind::Webhook => Ok(Request::Http(HttpRequest {
            url: http_url(secret()?)?,
            headers: vec![],
            body: webhook_body(message),
        })),
    }
}

/// The generic webhook's body (`docs/settings.md`, "Notification webhooks").
pub fn webhook_body(message: &Message) -> Value {
    json!({
        "type": message.type_name(),
        "title": message.title,
        "text": message.text,
        "time": message.time,
        "fields": message.fields,
    })
}

fn missing(kind: DestinationKind) -> String {
    match kind {
        DestinationKind::Discord => "a Discord destination needs its webhook URL",
        DestinationKind::Ntfy => "an ntfy destination needs its server's URL",
        DestinationKind::Telegram => "a Telegram destination needs its bot token",
        DestinationKind::Email => "an email destination needs an address",
        DestinationKind::Webhook => "a webhook destination needs its URL",
    }
    .into()
}

/// An `http` or `https` URL with a host. Private addresses are fine: the destination was set
/// up by someone who manages the server, and ntfy and webhooks are often on the same network.
pub fn http_url(text: &str) -> Result<String, String> {
    let url = reqwest::Url::parse(text.trim()).map_err(|_| "that isn't a URL".to_owned())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only http and https URLs work here".into());
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err("the URL needs a host".into());
    }
    Ok(url.to_string())
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

/// What a service's error answer says: its own message where it gives one in JSON
/// (`description`, `message`, `error`), else the start of the body.
pub fn service_error(status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            ["description", "message", "error"]
                .iter()
                .find_map(|key| v.get(key).and_then(Value::as_str).map(str::to_owned))
        })
        .unwrap_or_else(|| body.to_owned());
    let detail = crate::message::one_line(&detail, 200);
    if detail.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {detail}")
    }
}

/// Stands for a secret in what's shown and logged.
const REDACTED: &str = "[redacted]";

/// `text` without the destination's secret: the secret itself and its long parts (a URL's
/// path and query, a bot token's halves), which carry the token. A URL's host stays, so the
/// message still says where the delivery went.
pub fn redact(text: &str, secret: Option<&str>) -> String {
    let Some(secret) = secret.map(str::trim).filter(|s| !s.is_empty()) else {
        return text.to_owned();
    };
    let mut out = text.replace(secret, REDACTED);
    let tail = match reqwest::Url::parse(secret) {
        Ok(url) if url.has_host() => {
            let mut tail = url.path().to_owned();
            if let Some(query) = url.query() {
                tail.push('?');
                tail.push_str(query);
            }
            tail
        }
        _ => secret.to_owned(),
    };
    let mut parts: Vec<&str> = tail
        .split(['/', ':', '?', '&', '=', '#'])
        .filter(|p| p.len() >= 10)
        .collect();
    // Longest first, so a part inside another isn't replaced first.
    parts.sort_by_key(|p| std::cmp::Reverse(p.len()));
    for part in parts {
        out = out.replace(part, REDACTED);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;
    use truckbed_core::model::NotificationEvent;

    fn destination(kind: DestinationKind) -> Destination {
        Destination {
            id: 1,
            name: "Den".into(),
            kind,
            enabled: true,
            events: vec![],
            server_url: None,
            topic: None,
            chat_id: None,
            email: None,
            secret: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn message() -> Message {
        let mut fields = Map::new();
        fields.insert("userId".into(), json!(3));
        Message {
            event: Some(NotificationEvent::PlaybackStarted),
            title: "Sam started watching".into(),
            text: "Alien (1979) on TV (web) · direct play".into(),
            time: 1_700_000_000_000,
            fields,
        }
    }

    fn http(d: &Destination) -> HttpRequest {
        match build(d, &message(), &Endpoints::default(), "Home").unwrap() {
            Request::Http(r) => r,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn discord() {
        let mut d = destination(DestinationKind::Discord);
        d.secret = Some("https://discord.com/api/webhooks/123/abcDEF".into());
        assert_eq!(
            http(&d),
            HttpRequest {
                url: "https://discord.com/api/webhooks/123/abcDEF".into(),
                headers: vec![],
                body: json!({
                    "content": "**Sam started watching**\nAlien (1979) on TV (web) · direct play",
                    "allowed_mentions": { "parse": [] },
                }),
            }
        );
        let mut long = message();
        long.text = "x".repeat(3000);
        let Request::Http(r) = build(&d, &long, &Endpoints::default(), "Home").unwrap() else {
            unreachable!()
        };
        assert_eq!(
            r.body["content"].as_str().unwrap().chars().count(),
            DISCORD_MAX
        );
    }

    #[test]
    fn ntfy() {
        let mut d = destination(DestinationKind::Ntfy);
        d.server_url = Some("http://ntfy.lan:8080".into());
        d.topic = Some("truckbed".into());
        assert_eq!(
            http(&d),
            HttpRequest {
                url: "http://ntfy.lan:8080/".into(),
                headers: vec![],
                body: json!({
                    "topic": "truckbed",
                    "title": "Sam started watching",
                    "message": "Alien (1979) on TV (web) · direct play",
                }),
            }
        );
        d.secret = Some("tk_secret".into());
        assert_eq!(
            http(&d).headers,
            [("Authorization", "Bearer tk_secret".to_owned())]
        );
        d.topic = None;
        assert!(build(&d, &message(), &Endpoints::default(), "Home").is_err());
    }

    #[test]
    fn telegram() {
        let mut d = destination(DestinationKind::Telegram);
        d.secret = Some("123456:ABC-token".into());
        d.chat_id = Some("-1001234".into());
        assert_eq!(
            http(&d),
            HttpRequest {
                url: "https://api.telegram.org/bot123456:ABC-token/sendMessage".into(),
                headers: vec![],
                body: json!({
                    "chat_id": "-1001234",
                    "text": "Sam started watching\nAlien (1979) on TV (web) · direct play",
                    "disable_web_page_preview": true,
                }),
            }
        );
        let local = Endpoints {
            telegram: "http://127.0.0.1:9/".into(),
        };
        let Request::Http(r) = build(&d, &message(), &local, "Home").unwrap() else {
            unreachable!()
        };
        assert_eq!(r.url, "http://127.0.0.1:9/bot123456:ABC-token/sendMessage");
    }

    #[test]
    fn email() {
        let mut d = destination(DestinationKind::Email);
        d.email = Some("owner@example.com".into());
        assert_eq!(
            build(&d, &message(), &Endpoints::default(), "Home").unwrap(),
            Request::Email(OutgoingEmail {
                to: "owner@example.com".into(),
                subject: "Sam started watching".into(),
                body: "Alien (1979) on TV (web) · direct play\n\n-- \nHome\n".into(),
            })
        );
    }

    #[test]
    fn webhook() {
        let mut d = destination(DestinationKind::Webhook);
        d.secret = Some("http://192.168.1.5:8123/api/webhook/xyz".into());
        assert_eq!(
            http(&d),
            HttpRequest {
                url: "http://192.168.1.5:8123/api/webhook/xyz".into(),
                headers: vec![],
                body: json!({
                    "type": "playback_started",
                    "title": "Sam started watching",
                    "text": "Alien (1979) on TV (web) · direct play",
                    "time": 1_700_000_000_000_i64,
                    "fields": { "userId": 3 },
                }),
            }
        );
        let test = Message::test("Home", "Den", 5);
        assert_eq!(webhook_body(&test)["type"], "test");
    }

    #[test]
    fn what_a_destination_lacks_is_said() {
        for kind in DestinationKind::ALL {
            let err = build(
                &destination(*kind),
                &message(),
                &Endpoints::default(),
                "Home",
            )
            .unwrap_err();
            assert!(err.contains("needs"), "{kind}: {err}");
        }
        let mut d = destination(DestinationKind::Webhook);
        d.secret = Some("ftp://example.com/x".into());
        assert_eq!(
            build(&d, &message(), &Endpoints::default(), "Home").unwrap_err(),
            "only http and https URLs work here"
        );
    }

    #[test]
    fn urls() {
        assert_eq!(
            http_url(" http://10.0.0.2:80/hook ").unwrap(),
            "http://10.0.0.2/hook"
        );
        assert!(http_url("file:///etc/passwd").is_err());
        assert!(http_url("javascript:alert(1)").is_err());
        assert!(http_url("not a url").is_err());
    }

    #[test]
    fn service_errors() {
        assert_eq!(
            service_error(404, r#"{"message": "Unknown Webhook", "code": 10015}"#),
            "HTTP 404: Unknown Webhook"
        );
        assert_eq!(
            service_error(
                400,
                r#"{"ok":false,"error_code":400,"description":"Bad Request: chat not found"}"#
            ),
            "HTTP 400: Bad Request: chat not found"
        );
        assert_eq!(service_error(502, ""), "HTTP 502");
        assert_eq!(
            service_error(500, "<h1>oops</h1>\n"),
            "HTTP 500: <h1>oops</h1>"
        );
    }

    #[test]
    fn secrets_are_redacted() {
        let discord = "https://discord.com/api/webhooks/1234567890/AbCdEfGhIjKlMnOp";
        assert_eq!(
            redact(
                &format!("error sending request for url ({discord})"),
                Some(discord)
            ),
            "error sending request for url ([redacted])"
        );
        assert_eq!(
            redact(
                "POST /api/webhooks/1234567890/AbCdEfGhIjKlMnOp failed",
                Some(discord)
            ),
            "POST /api/webhooks/[redacted]/[redacted] failed",
            "the path's parts, wherever they show up"
        );
        assert_eq!(
            redact("discord.com refused", Some(discord)),
            "discord.com refused",
            "the host stays"
        );
        let bot = "123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw";
        assert_eq!(
            redact(
                "Unauthorized for bot123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw",
                Some(bot)
            ),
            "Unauthorized for bot[redacted]"
        );
        assert_eq!(
            redact("token AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw", Some(bot)),
            "token [redacted]"
        );
        assert_eq!(redact("nothing secret", None), "nothing secret");
    }
}

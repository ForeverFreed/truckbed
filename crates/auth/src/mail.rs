//! Outgoing email (SMTP via `lettre`): password resets, address confirmation, invitations
//! and the dashboard's test message. Plain text only.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use lettre::message::Mailbox;
use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

/// How the connection to the SMTP server is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpSecurity {
    /// Plain connection upgraded with STARTTLS (usually port 587). Refuses servers without it.
    StartTls,
    /// TLS from the first byte (usually port 465).
    Tls,
    /// No encryption: only for a relay on the same machine or network.
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    pub username: Option<String>,
    pub password: Option<String>,
    /// `Name <address>` or a bare address.
    pub from: String,
}

impl SmtpConfig {
    /// Checks the sender address parses, so a typo shows up when saving, not when sending.
    pub fn validate(&self) -> Result<(), String> {
        if self.host.trim().is_empty() {
            return Err("the mail server name is empty".into());
        }
        self.from
            .parse::<Mailbox>()
            .map(|_| ())
            .map_err(|e| format!("sender address `{}`: {e}", self.from))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingEmail {
    pub to: String,
    pub subject: String,
    pub body: String,
}

#[derive(Debug, thiserror::Error)]
pub enum MailError {
    #[error("email isn't set up on this server")]
    NotConfigured,
    #[error("invalid address: {0}")]
    Address(String),
    /// The mail server didn't answer, or refused for now: a later try may work.
    #[error("couldn't send the email: {0}")]
    Send(String),
    /// The mail server refused for good (a wrong password, an unknown recipient), or the
    /// message can't be made: trying again changes nothing.
    #[error("couldn't send the email: {0}")]
    Refused(String),
}

impl MailError {
    fn from_smtp(e: &lettre::transport::smtp::Error) -> Self {
        if e.is_permanent() {
            Self::Refused(e.to_string())
        } else {
            Self::Send(e.to_string())
        }
    }
}

/// Where mail goes: a real SMTP server (settings can change while running, so the config
/// is passed per message), or a list in memory for tests.
#[derive(Debug, Clone, Default)]
pub enum Mailer {
    #[default]
    Smtp,
    Memory(Arc<Mutex<Vec<OutgoingEmail>>>),
}

impl Mailer {
    /// A mailer that keeps messages in memory, and the list they land in.
    pub fn memory() -> (Self, Arc<Mutex<Vec<OutgoingEmail>>>) {
        let outbox = Arc::new(Mutex::new(Vec::new()));
        (Self::Memory(outbox.clone()), outbox)
    }

    pub async fn send(
        &self,
        config: Option<&SmtpConfig>,
        email: OutgoingEmail,
    ) -> Result<(), MailError> {
        let config = config.ok_or(MailError::NotConfigured)?;
        let message = build_message(config, &email)?;
        match self {
            Self::Memory(outbox) => {
                outbox.lock().expect("outbox lock").push(email);
                Ok(())
            }
            Self::Smtp => {
                let transport = transport(config)?;
                transport
                    .send(message)
                    .await
                    .map(|_| ())
                    .map_err(|e| MailError::from_smtp(&e))
            }
        }
    }
}

fn build_message(config: &SmtpConfig, email: &OutgoingEmail) -> Result<Message, MailError> {
    let from: Mailbox = config
        .from
        .parse()
        .map_err(|e| MailError::Address(format!("{}: {e}", config.from)))?;
    let to: Mailbox = email
        .to
        .parse()
        .map_err(|e| MailError::Address(format!("{}: {e}", email.to)))?;
    Message::builder()
        .from(from)
        .to(to)
        .subject(&email.subject)
        .header(ContentType::TEXT_PLAIN)
        .body(email.body.clone())
        .map_err(|e| MailError::Refused(e.to_string()))
}

fn transport(config: &SmtpConfig) -> Result<AsyncSmtpTransport<Tokio1Executor>, MailError> {
    let builder = match config.security {
        SmtpSecurity::StartTls => {
            AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&config.host)
                .map_err(|e| MailError::Send(e.to_string()))?
        }
        SmtpSecurity::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(&config.host)
            .map_err(|e| MailError::Send(e.to_string()))?,
        SmtpSecurity::None => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&config.host),
    };
    let mut builder = builder
        .port(config.port)
        .timeout(Some(Duration::from_secs(20)));
    if let Some(user) = config.username.as_ref().filter(|u| !u.is_empty()) {
        builder = builder.credentials(Credentials::new(
            user.clone(),
            config.password.clone().unwrap_or_default(),
        ));
    }
    Ok(builder.build())
}

/// Loose check for an email address typed by a person: something@something.tld, no spaces,
/// at most 254 characters. Real validation is the confirmation email.
pub fn check_email(address: &str) -> Result<String, String> {
    let address = address.trim();
    let bad = || "enter an email address like name@example.com".to_owned();
    if address.len() > 254 || address.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad());
    }
    let (local, domain) = address.rsplit_once('@').ok_or_else(bad)?;
    if local.is_empty() || !domain.contains('.') || domain.starts_with('.') || domain.ends_with('.')
    {
        return Err(bad());
    }
    address.parse::<Mailbox>().map_err(|_| bad())?;
    Ok(address.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[test]
    fn email_addresses() {
        assert_eq!(check_email(" sam@example.com ").unwrap(), "sam@example.com");
        for bad in [
            "",
            "sam",
            "sam@",
            "@example.com",
            "sam@example",
            "s am@x.y",
            "a@.com",
        ] {
            assert!(check_email(bad).is_err(), "{bad}");
        }
    }

    /// A tiny SMTP server that accepts one message and hands back what it received.
    async fn fake_smtp() -> (u16, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let (read, mut write) = socket.into_split();
            let mut lines = BufReader::new(read).lines();
            let mut seen = Vec::new();
            write.write_all(b"220 fake ESMTP\r\n").await.unwrap();
            let mut in_data = false;
            while let Some(line) = lines.next_line().await.unwrap() {
                seen.push(line.clone());
                if in_data {
                    if line == "." {
                        in_data = false;
                        write.write_all(b"250 queued\r\n").await.unwrap();
                    }
                    continue;
                }
                let verb = line.split(' ').next().unwrap_or("").to_ascii_uppercase();
                let reply: &[u8] = match verb.as_str() {
                    "EHLO" => b"250-fake\r\n250 AUTH PLAIN\r\n",
                    "AUTH" => b"235 ok\r\n",
                    "DATA" => {
                        in_data = true;
                        b"354 go\r\n"
                    }
                    "QUIT" => {
                        write.write_all(b"221 bye\r\n").await.unwrap();
                        break;
                    }
                    _ => b"250 ok\r\n",
                };
                write.write_all(reply).await.unwrap();
            }
            seen
        });
        (port, task)
    }

    #[tokio::test]
    async fn sends_over_smtp_to_a_fake_server() {
        let (port, server) = fake_smtp().await;
        let config = SmtpConfig {
            host: "127.0.0.1".into(),
            port,
            security: SmtpSecurity::None,
            username: Some("truckbed".into()),
            password: Some("pw".into()),
            from: "TruckBed <truckbed@example.com>".into(),
        };
        config.validate().unwrap();
        Mailer::Smtp
            .send(
                Some(&config),
                OutgoingEmail {
                    to: "sam@example.com".into(),
                    subject: "Reset your password".into(),
                    body: "Open this link".into(),
                },
            )
            .await
            .unwrap();
        let seen = server.await.unwrap().join("\n");
        assert!(seen.contains("MAIL FROM:<truckbed@example.com>"), "{seen}");
        assert!(seen.contains("RCPT TO:<sam@example.com>"), "{seen}");
        assert!(seen.contains("AUTH PLAIN"), "credentials used: {seen}");
        assert!(seen.contains("Subject: Reset your password"), "{seen}");
        assert!(seen.contains("Open this link"), "{seen}");
    }

    #[tokio::test]
    async fn memory_mailer_and_errors() {
        let (mailer, outbox) = Mailer::memory();
        let email = OutgoingEmail {
            to: "sam@example.com".into(),
            subject: "Hi".into(),
            body: "Body".into(),
        };
        assert!(matches!(
            mailer.send(None, email.clone()).await,
            Err(MailError::NotConfigured)
        ));
        let config = SmtpConfig {
            host: "smtp.example.com".into(),
            port: 587,
            security: SmtpSecurity::StartTls,
            username: None,
            password: None,
            from: "not an address".into(),
        };
        assert!(config.validate().is_err());
        assert!(matches!(
            mailer.send(Some(&config), email.clone()).await,
            Err(MailError::Address(_))
        ));
        let config = SmtpConfig {
            from: "truckbed@example.com".into(),
            ..config
        };
        mailer.send(Some(&config), email.clone()).await.unwrap();
        assert_eq!(outbox.lock().unwrap().as_slice(), [email]);
        // Nothing listens on port 1: a connection error, not a hang.
        let refused = SmtpConfig {
            host: "127.0.0.1".into(),
            port: 1,
            security: SmtpSecurity::None,
            ..config
        };
        let err = Mailer::Smtp
            .send(
                Some(&refused),
                OutgoingEmail {
                    to: "sam@example.com".into(),
                    subject: "x".into(),
                    body: "x".into(),
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, MailError::Send(_)), "{err}");
    }
}

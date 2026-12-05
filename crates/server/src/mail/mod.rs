//! Email through the operator's SMTP server (#104): invites and password
//! resets now, removal requests and finished exports later.
//!
//! - Email is optional. It is ready when a mail server and sender are set
//!   and `LEAFSHUTTER_PUBLIC_URL` says where links lead. Without it, every
//!   feature shows its link instead.
//! - Messages are sent by the `send_email` job, so a slow mail server never
//!   holds up a request. The queued message (address and one-time link) is
//!   encrypted with `LEAFSHUTTER_SECRET_KEY`, like secret settings: a database
//!   dump shows neither.
//! - Each message is plain text plus simple HTML, in the recipient's
//!   language ([`templates`]).

use std::time::Duration;

use anyhow::Context;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use lettre::message::{Mailbox, MultiPart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgExecutor;

use crate::jobs::queue::{self, NewJob};
use crate::settings::cipher::Sealed;
use crate::settings::{
    SMTP_ENCRYPTION, SMTP_FROM, SMTP_HOST, SMTP_PASSWORD, SMTP_PORT, SMTP_USERNAME, Settings,
};

pub mod templates;

pub const SEND_EMAIL: &str = "send_email";
/// Binds the encrypted payload to its use.
const SEAL_CONTEXT: &str = "job:send_email";
/// How long one delivery may take before it counts as failed.
const TIMEOUT: Duration = Duration::from_secs(30);

/// One email, ready to send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Email {
    pub to: String,
    pub subject: String,
    pub text: String,
    pub html: String,
}

/// The mail server, as the admin set it up.
pub struct Smtp {
    host: String,
    port: u16,
    encryption: String,
    username: String,
    password: Option<crate::settings::SecretText>,
    from: String,
}

impl Smtp {
    /// The configured server, or `None` when email is off.
    pub async fn load(settings: &Settings) -> anyhow::Result<Option<Self>> {
        let Some((host, from)) = host_and_sender(settings).await? else {
            return Ok(None);
        };
        Ok(Some(Self {
            host,
            port: u16::try_from(settings.get(&SMTP_PORT).await?).unwrap_or(587),
            encryption: settings.get(&SMTP_ENCRYPTION).await?,
            username: settings.get(&SMTP_USERNAME).await?.trim().to_owned(),
            password: settings.get_secret(&SMTP_PASSWORD).await?,
            from,
        }))
    }

    fn transport(&self) -> anyhow::Result<AsyncSmtpTransport<Tokio1Executor>> {
        let builder = match self.encryption.as_str() {
            "tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(&self.host)?,
            "none" => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&self.host),
            _ => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&self.host)?,
        };
        let mut builder = builder.port(self.port).timeout(Some(TIMEOUT));
        if !self.username.is_empty() {
            let password = self
                .password
                .as_ref()
                .map(|p| p.expose().to_owned())
                .unwrap_or_default();
            builder = builder.credentials(Credentials::new(self.username.clone(), password));
        }
        Ok(builder.build())
    }

    /// Sends one email now. The error carries the mail server's answer.
    pub async fn send(&self, email: &Email) -> anyhow::Result<()> {
        let from: Mailbox = self
            .from
            .parse()
            .with_context(|| format!("the sender address {:?} is not valid", self.from))?;
        let to: Mailbox = email
            .to
            .parse()
            .context("the recipient address is not valid")?;
        let message = lettre::Message::builder()
            .from(from)
            .to(to)
            .subject(&email.subject)
            .multipart(MultiPart::alternative_plain_html(
                email.text.clone(),
                email.html.clone(),
            ))?;
        let transport = self.transport()?;
        tokio::time::timeout(TIMEOUT + Duration::from_secs(5), transport.send(message))
            .await
            .context("the mail server didn't answer in time")??;
        Ok(())
    }
}

async fn host_and_sender(settings: &Settings) -> anyhow::Result<Option<(String, String)>> {
    let host = settings.get(&SMTP_HOST).await?.trim().to_owned();
    let from = settings.get(&SMTP_FROM).await?.trim().to_owned();
    Ok((!host.is_empty() && !from.is_empty()).then_some((host, from)))
}

/// A mail server and sender are set up. Reads no secret.
pub async fn configured(settings: &Settings) -> anyhow::Result<bool> {
    Ok(host_and_sender(settings).await?.is_some())
}

/// Where links in emails lead, when email can be sent: `None` without a
/// mail server or without the site's public address.
pub async fn link_base<'a>(
    settings: &Settings,
    public_url: Option<&'a str>,
) -> anyhow::Result<Option<&'a str>> {
    Ok(match public_url {
        Some(url) if configured(settings).await? => Some(url),
        _ => None,
    })
}

/// Queues an email for the worker. The message is stored encrypted.
pub async fn enqueue(
    db: impl PgExecutor<'_>,
    settings: &Settings,
    email: &Email,
) -> anyhow::Result<()> {
    let sealed = settings.seal(SEAL_CONTEXT, &serde_json::to_vec(email)?);
    let payload = json!({
        "nonce": STANDARD.encode(&sealed.nonce),
        "ciphertext": STANDARD.encode(&sealed.ciphertext),
        "key_id": sealed.key_id,
    });
    // Before other work: a person is waiting for this message.
    let mut job = NewJob::new(SEND_EMAIL, payload);
    job.priority = 10;
    queue::enqueue(db, &job).await?;
    Ok(())
}

/// The email in a `send_email` job's payload.
pub(crate) fn unseal(settings: &Settings, payload: &Value) -> anyhow::Result<Email> {
    let field = |name: &str| -> anyhow::Result<&str> {
        payload
            .get(name)
            .and_then(Value::as_str)
            .with_context(|| format!("the job has no {name}"))
    };
    let sealed = Sealed {
        nonce: STANDARD.decode(field("nonce")?)?,
        ciphertext: STANDARD.decode(field("ciphertext")?)?,
        key_id: field("key_id")?.to_owned(),
    };
    let plain = settings.open(SEAL_CONTEXT, &sealed)?;
    Ok(serde_json::from_slice(&plain)?)
}

/// The `send_email` job.
pub async fn process(ctx: crate::jobs::JobContext, settings: Settings) -> anyhow::Result<()> {
    let email = unseal(&settings, &ctx.payload)?;
    let smtp = Smtp::load(&settings)
        .await?
        .context("email is not set up: enter a mail server and sender in the settings")?;
    smtp.send(&email).await?;
    tracing::info!(job = %ctx.id, "email sent");
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;

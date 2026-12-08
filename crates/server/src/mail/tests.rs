//! Templates, the encrypted job payload, and delivery to a fake mail server.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use super::*;

/// A mail server on localhost that keeps what it receives. With `reject`,
/// it refuses every recipient, like a server that doesn't know the address.
pub struct FakeSmtp {
    pub port: u16,
    pub received: Arc<Mutex<Vec<String>>>,
}

impl FakeSmtp {
    pub async fn start(reject: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(Mutex::new(Vec::new()));
        let store = Arc::clone(&received);
        tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    return;
                };
                let store = Arc::clone(&store);
                tokio::spawn(async move {
                    let (read, mut write) = socket.into_split();
                    let mut lines = BufReader::new(read).lines();
                    write.write_all(b"220 fake ESMTP\r\n").await.unwrap();
                    let mut data: Option<String> = None;
                    while let Ok(Some(line)) = lines.next_line().await {
                        if let Some(body) = data.as_mut() {
                            if line == "." {
                                store.lock().unwrap().push(data.take().unwrap());
                                write.write_all(b"250 queued\r\n").await.unwrap();
                            } else {
                                body.push_str(&line);
                                body.push('\n');
                            }
                            continue;
                        }
                        let command = line.to_ascii_uppercase();
                        let answer: &[u8] = if command.starts_with("EHLO") {
                            b"250-fake\r\n250 8BITMIME\r\n"
                        } else if command.starts_with("RCPT") && reject {
                            b"550 5.1.1 No such user here\r\n"
                        } else if command.starts_with("DATA") {
                            data = Some(String::new());
                            b"354 go ahead\r\n"
                        } else if command.starts_with("QUIT") {
                            write.write_all(b"221 bye\r\n").await.unwrap();
                            return;
                        } else {
                            b"250 ok\r\n"
                        };
                        write.write_all(answer).await.unwrap();
                    }
                });
            }
        });
        Self { port, received }
    }

    /// Points the site's settings at this server, without encryption.
    pub async fn configure(&self, settings: &Settings) {
        settings
            .set(&SMTP_HOST, &"127.0.0.1".to_owned(), None)
            .await
            .unwrap();
        settings
            .set(&SMTP_PORT, &u32::from(self.port), None)
            .await
            .unwrap();
        settings
            .set(&SMTP_ENCRYPTION, &"none".to_owned(), None)
            .await
            .unwrap();
        settings
            .set(&SMTP_FROM, &"Photos <photos@example.test>".to_owned(), None)
            .await
            .unwrap();
    }

    pub fn messages(&self) -> Vec<String> {
        self.received.lock().unwrap().clone()
    }
}

#[test]
fn templates_come_in_both_languages_with_the_link_in_full() {
    let link = "https://photos.example.test/reset-password/abc";
    let en = templates::password_reset("en", "a@example.test", "Sunset <Photos>", "Anna", link);
    assert_eq!(en.subject, "New password for Sunset <Photos>");
    assert!(en.text.contains(link) && en.text.contains("one hour"));
    assert!(en.html.contains(&format!("<a href=\"{link}\">{link}</a>")));
    assert!(
        en.html.contains("Sunset &lt;Photos&gt;"),
        "text is escaped in HTML"
    );
    let de = templates::password_reset("de-DE", "a@example.test", "Sonne", "Anna", link);
    assert_eq!(de.subject, "Neues Passwort für Sonne");
    assert!(de.text.contains("eine Stunde"));
    let other = templates::test("fr", "a@example.test", "Site");
    assert_eq!(
        other.subject, "Test email from Site",
        "other languages get English"
    );
}

#[test]
fn the_export_email_says_whose_data_and_until_when() {
    let link = "https://photos.example.test/settings/profile#exports";
    let own = templates::export_ready(
        "en",
        "a@example.test",
        "Sunset",
        "Anna",
        None,
        link,
        "18 December 2026",
    );
    assert_eq!(own.subject, "Your data export from Sunset is ready");
    assert!(own.text.contains("your data") && own.text.contains(link));
    assert!(own.text.contains("until 18 December 2026"));
    let for_admin = templates::export_ready(
        "de",
        "o@example.test",
        "Sonne",
        "Olga",
        Some("Anna"),
        link,
        "18. Dezember 2026",
    );
    assert!(
        for_admin.text.contains("Daten von Anna"),
        "{}",
        for_admin.text
    );
    assert!(for_admin.text.contains("bis zum 18. Dezember 2026"));
}

#[test]
fn dates_read_naturally() {
    let at = time::macros::datetime!(2026-12-18 10:00 UTC);
    assert_eq!(templates::date("en", at), "18 December 2026");
    assert_eq!(templates::date("de", at), "18. Dezember 2026");
}

#[sqlx::test(migrations = "../../migrations")]
async fn queued_emails_are_encrypted_and_delivered(db: sqlx::PgPool) {
    let settings = Settings::new(db.clone(), crate::settings::cipher::test_cipher());
    let smtp = FakeSmtp::start(false).await;
    smtp.configure(&settings).await;
    let email = templates::test("en", "anna@example.test", "Sunset");
    enqueue(&db, &settings, &email).await.unwrap();

    let payload: Value = sqlx::query_scalar("SELECT payload FROM jobs WHERE kind = $1")
        .bind(SEND_EMAIL)
        .fetch_one(&db)
        .await
        .unwrap();
    let stored = payload.to_string();
    assert!(
        !stored.contains("anna@example.test") && !stored.contains("Sunset"),
        "neither address nor text readable: {stored}"
    );

    let ctx = crate::jobs::JobContext::for_tests(db.clone(), payload);
    process(ctx, settings.clone()).await.unwrap();
    let messages = smtp.messages();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains("To: anna@example.test"));
    assert!(messages[0].contains("Subject: Test email from Sunset"));
    assert!(messages[0].contains("multipart/alternative"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_refusing_server_fails_the_job_with_its_answer(db: sqlx::PgPool) {
    let settings = Settings::new(db.clone(), crate::settings::cipher::test_cipher());
    let smtp = FakeSmtp::start(true).await;
    smtp.configure(&settings).await;
    let email = templates::test("en", "nobody@example.test", "Sunset");
    let error = Smtp::load(&settings)
        .await
        .unwrap()
        .unwrap()
        .send(&email)
        .await
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("No such user here"),
        "{error:#}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn without_a_server_or_sender_email_is_off(db: sqlx::PgPool) {
    let settings = Settings::new(db.clone(), crate::settings::cipher::test_cipher());
    assert!(Smtp::load(&settings).await.unwrap().is_none());
    assert!(!configured(&settings).await.unwrap());
    settings
        .set(&SMTP_HOST, &"smtp.example.test".to_owned(), None)
        .await
        .unwrap();
    assert!(
        Smtp::load(&settings).await.unwrap().is_none(),
        "no sender yet"
    );
    settings
        .set(&SMTP_FROM, &"photos@example.test".to_owned(), None)
        .await
        .unwrap();
    let site = Some("https://photos.example.test");
    assert_eq!(link_base(&settings, site).await.unwrap(), site);
    assert_eq!(
        link_base(&settings, None).await.unwrap(),
        None,
        "links need the public address"
    );
}

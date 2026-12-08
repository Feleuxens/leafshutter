//! The emails Leafshutter sends, in English and German. Each one is plain
//! text plus simple HTML with the same words; links appear in full in both.

use super::Email;

/// The languages emails are written in; anything else gets English.
fn german(language: &str) -> bool {
    language.trim().to_ascii_lowercase().starts_with("de")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Builds both parts from paragraphs; `{link}` in a paragraph becomes the
/// link, written out in full.
fn email(to: &str, subject: String, paragraphs: &[String], link: Option<&str>) -> Email {
    let text = paragraphs
        .iter()
        .map(|p| match link {
            Some(link) => p.replace("{link}", link),
            None => p.clone(),
        })
        .collect::<Vec<_>>()
        .join("\n\n")
        + "\n";
    let body: String = paragraphs
        .iter()
        .map(|p| {
            let escaped = escape(p);
            let html = match link {
                Some(link) => {
                    let link = escape(link);
                    escaped.replace("{link}", &format!("<a href=\"{link}\">{link}</a>"))
                }
                None => escaped,
            };
            format!("<p>{}</p>\n", html.replace('\n', "<br>\n"))
        })
        .collect();
    let html = format!(
        "<!DOCTYPE html>\n<html>\n<body style=\"font-family: sans-serif; line-height: 1.5; max-width: 36em;\">\n{body}</body>\n</html>\n"
    );
    Email {
        to: to.to_owned(),
        subject,
        text,
        html,
    }
}

/// A link to set a new password, requested on the sign-in page.
pub fn password_reset(language: &str, to: &str, site: &str, name: &str, link: &str) -> Email {
    if german(language) {
        email(
            to,
            format!("Neues Passwort für {site}"),
            &[
                format!("Hallo {name},"),
                format!("jemand hat für dein Konto bei {site} ein neues Passwort angefordert. Mit diesem Link legst du es fest:"),
                "{link}".into(),
                "Der Link funktioniert eine Stunde lang und nur einmal. Danach bist du auf allen Geräten abgemeldet.".into(),
                "Wenn du das nicht warst, kannst du diese E-Mail ignorieren. Dein Passwort bleibt dann, wie es ist.".into(),
            ],
            Some(link),
        )
    } else {
        email(
            to,
            format!("New password for {site}"),
            &[
                format!("Hello {name},"),
                format!(
                    "someone asked for a new password for your account at {site}. Set it with this link:"
                ),
                "{link}".into(),
                "The link works once, for one hour. Afterwards you are signed out on every device."
                    .into(),
                "If this wasn't you, you can ignore this email. Your password stays as it is."
                    .into(),
            ],
            Some(link),
        )
    }
}

/// An invite to create an account.
pub fn invite(
    language: &str,
    to: &str,
    site: &str,
    inviter: &str,
    link: &str,
    expires: &str,
) -> Email {
    if german(language) {
        email(
            to,
            format!("Einladung zu {site}"),
            &[
                "Hallo,".into(),
                format!(
                    "{inviter} lädt dich zu {site} ein. Mit diesem Link legst du dein Konto an:"
                ),
                "{link}".into(),
                format!("Der Link funktioniert einmal und bis {expires}."),
            ],
            Some(link),
        )
    } else {
        email(
            to,
            format!("Invitation to {site}"),
            &[
                "Hello,".into(),
                format!("{inviter} invites you to {site}. Create your account with this link:"),
                "{link}".into(),
                format!("The link works once, until {expires}."),
            ],
            Some(link),
        )
    }
}

/// A new removal request (#90). It names the album and photo, not the
/// person who asked or their message: those stay in the admin area.
pub fn removal_request(
    language: &str,
    to: &str,
    site: &str,
    album: &str,
    photo: &str,
    link: &str,
) -> Email {
    if german(language) {
        email(
            to,
            format!("Entfernungsanfrage bei {site}"),
            &[
                "Hallo,".into(),
                format!("jemand bittet darum, ein Foto aus dem Album „{album}“ zu entfernen: {photo}."),
                "Du kannst die Anfrage hier ansehen und das Foto löschen, verbergen oder die Anfrage ablehnen:".into(),
                "{link}".into(),
            ],
            Some(link),
        )
    } else {
        email(
            to,
            format!("Removal request at {site}"),
            &[
                "Hello,".into(),
                format!("someone asks for a photo in the album “{album}” to be removed: {photo}."),
                "Read the request and delete the photo, hide it or dismiss the request here:"
                    .into(),
                "{link}".into(),
            ],
            Some(link),
        )
    }
}

/// A data export is ready (#91). `whose` is the person whose data it is,
/// when an admin asked for someone else's.
pub fn export_ready(
    language: &str,
    to: &str,
    site: &str,
    name: &str,
    whose: Option<&str>,
    link: &str,
    expires: &str,
) -> Email {
    if german(language) {
        let what = match whose {
            Some(person) => format!("der Export der Daten von {person} bei {site} ist fertig."),
            None => format!("der Export deiner Daten bei {site} ist fertig."),
        };
        email(
            to,
            format!("Datenexport von {site} ist fertig"),
            &[
                format!("Hallo {name},"),
                what,
                "Lade ihn hier herunter, nachdem du dich angemeldet hast:".into(),
                "{link}".into(),
                format!(
                    "Der Download ist bis zum {expires} verfügbar. Danach wird der Export gelöscht."
                ),
            ],
            Some(link),
        )
    } else {
        let what = match whose {
            Some(person) => format!("the export of {person}'s data at {site} is ready."),
            None => format!("the export of your data at {site} is ready."),
        };
        email(
            to,
            format!("Your data export from {site} is ready"),
            &[
                format!("Hello {name},"),
                what,
                "Sign in and download it here:".into(),
                "{link}".into(),
                format!("You can download it until {expires}. Then the export is deleted."),
            ],
            Some(link),
        )
    }
}

/// The test email from the settings.
pub fn test(language: &str, to: &str, site: &str) -> Email {
    if german(language) {
        email(
            to,
            format!("Test-E-Mail von {site}"),
            &[format!(
                "Diese E-Mail kommt von {site}. Der E-Mail-Versand funktioniert."
            )],
            None,
        )
    } else {
        email(
            to,
            format!("Test email from {site}"),
            &[format!(
                "This email comes from {site}. Sending email works."
            )],
            None,
        )
    }
}

/// A date for an email: "18 December 2026" or "18. Dezember 2026".
pub fn date(language: &str, at: time::OffsetDateTime) -> String {
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const DE: [&str; 12] = [
        "Januar",
        "Februar",
        "März",
        "April",
        "Mai",
        "Juni",
        "Juli",
        "August",
        "September",
        "Oktober",
        "November",
        "Dezember",
    ];
    let month = usize::from(u8::from(at.month())) - 1;
    if german(language) {
        format!("{}. {} {}", at.day(), DE[month], at.year())
    } else {
        format!("{} {} {}", at.day(), EN[month], at.year())
    }
}

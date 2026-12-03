//! Rules for account fields, shared by setup, invites and profile settings.

/// Usernames appear in profile URLs (`/u/{username}`): 2 to 32 characters,
/// lower-case letters, digits, `-` and `_`, starting with a letter or digit.
pub fn check_username(username: &str) -> Result<(), String> {
    let mut chars = username.chars();
    let valid_first = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let valid_rest =
        chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !(2..=32).contains(&username.len()) {
        Err("use 2 to 32 characters".into())
    } else if !(valid_first && valid_rest) {
        Err("use lower-case letters a-z, digits, - and _, starting with a letter or digit".into())
    } else {
        Ok(())
    }
}

/// A plausible email address: something before and after one `@`, a dot in
/// the domain, no spaces. Whether it works only shows when mail arrives.
pub fn check_email(email: &str) -> Result<(), String> {
    let valid = email.len() <= 254
        && !email.chars().any(char::is_whitespace)
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        });
    if valid {
        Ok(())
    } else {
        Err("enter an email address like name@example.com".into())
    }
}

/// The name shown on profiles: 1 to 100 characters, not only spaces.
pub fn check_display_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        Err("enter a name".into())
    } else if trimmed.chars().count() > 100 {
        Err("use at most 100 characters".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames() {
        for ok in ["anna", "a1", "foto-club_2026", "9lives"] {
            assert!(check_username(ok).is_ok(), "{ok}");
        }
        for bad in [
            "a",
            "Anna",
            "-anna",
            "_x",
            "anna smith",
            "jürgen",
            &"a".repeat(33),
        ] {
            assert!(check_username(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn emails() {
        for ok in ["anna@example.com", "a.b+c@sub.example.de"] {
            assert!(check_email(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "anna",
            "anna@",
            "@example.com",
            "anna@example",
            "a b@example.com",
            "a@b@c.de",
            "a@.de",
        ] {
            assert!(check_email(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn display_names() {
        assert!(check_display_name("Anna Schmidt").is_ok());
        assert!(check_display_name("   ").is_err());
        assert!(check_display_name(&"x".repeat(101)).is_err());
    }
}

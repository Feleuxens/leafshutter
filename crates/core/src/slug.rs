//! Readable album URLs (`/a/stadtlauf-2026`).
//!
//! A slug is lower-case ASCII letters and digits, with single hyphens between
//! words. German umlauts are written out (ä → ae, ß → ss); other letters lose
//! their accents (é → e).

use std::fmt;
use std::str::FromStr;

/// Longest slug in characters. Generated slugs are cut at a word boundary.
pub const MAX_LEN: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Slug(String);

/// Why a string is not a valid slug.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlugError {
    Empty,
    TooLong {
        max: usize,
    },
    /// Only `a-z`, `0-9` and single hyphens between them are allowed.
    InvalidCharacters,
}

impl fmt::Display for SlugError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("the slug is empty"),
            Self::TooLong { max } => write!(f, "the slug is longer than {max} characters"),
            Self::InvalidCharacters => f.write_str(
                "use only lower-case letters a-z, digits and single hyphens between words",
            ),
        }
    }
}

impl std::error::Error for SlugError {}

impl Slug {
    /// Checks a slug someone typed in.
    pub fn parse(input: &str) -> Result<Self, SlugError> {
        if input.is_empty() {
            return Err(SlugError::Empty);
        }
        if input.len() > MAX_LEN {
            return Err(SlugError::TooLong { max: MAX_LEN });
        }
        let valid_chars = input
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        let valid_hyphens =
            !input.starts_with('-') && !input.ends_with('-') && !input.contains("--");
        if valid_chars && valid_hyphens {
            Ok(Self(input.to_owned()))
        } else {
            Err(SlugError::InvalidCharacters)
        }
    }

    /// Makes a slug from a title. Returns `None` when the title has no letters
    /// or digits that can be written in ASCII; the caller then picks a fallback.
    pub fn from_title(title: &str) -> Option<Self> {
        let mut ascii = String::with_capacity(title.len());
        for c in title.chars() {
            match c {
                'ä' | 'Ä' => ascii.push_str("ae"),
                'ö' | 'Ö' => ascii.push_str("oe"),
                'ü' | 'Ü' => ascii.push_str("ue"),
                'ß' | 'ẞ' => ascii.push_str("ss"),
                c if c.is_ascii() => ascii.push(c),
                // Letters and digits from other scripts are written in ASCII.
                // Symbols and emoji only separate words: deunicode would spell
                // them out ("🌲" → "evergreen tree").
                c if c.is_alphanumeric() => {
                    ascii.push_str(deunicode::deunicode_char(c).unwrap_or(" "));
                }
                _ => ascii.push(' '),
            }
        }

        let mut slug = String::with_capacity(ascii.len());
        for word in ascii
            .to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
        {
            let needed = word.len() + usize::from(!slug.is_empty());
            if slug.len() + needed > MAX_LEN {
                if slug.is_empty() {
                    // A single word longer than the limit: cut the word.
                    slug.push_str(&word[..MAX_LEN]);
                }
                break;
            }
            if !slug.is_empty() {
                slug.push('-');
            }
            slug.push_str(word);
        }

        if slug.is_empty() {
            None
        } else {
            Some(Self(slug))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Slug {
    type Err = SlugError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for Slug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn slug(title: &str) -> Option<String> {
        Slug::from_title(title).map(|s| s.0)
    }

    #[test]
    fn titles_become_slugs() {
        assert_eq!(slug("Stadtlauf 2026").as_deref(), Some("stadtlauf-2026"));
        assert_eq!(slug("Grüße aus Köln").as_deref(), Some("gruesse-aus-koeln"));
        assert_eq!(slug("ÄRGER über Öl").as_deref(), Some("aerger-ueber-oel"));
        assert_eq!(slug("Straße & Fluß").as_deref(), Some("strasse-fluss"));
        assert_eq!(
            slug("Café Crème, Brûlée").as_deref(),
            Some("cafe-creme-brulee")
        );
        assert_eq!(
            slug("  --Hello -- World--  ").as_deref(),
            Some("hello-world")
        );
        assert_eq!(slug("Łódź Søndre").as_deref(), Some("lodz-sondre"));
    }

    #[test]
    fn titles_without_writable_characters_give_no_slug() {
        assert_eq!(slug(""), None);
        assert_eq!(slug("  !!! — "), None);
        assert_eq!(slug("📷🌲"), None);
        assert_eq!(slug("Wald 🌲 2026").as_deref(), Some("wald-2026"));
    }

    #[test]
    fn long_titles_are_cut_at_a_word_boundary() {
        let title = "word ".repeat(40);
        let s = slug(&title).unwrap();
        assert!(s.len() <= MAX_LEN);
        assert!(!s.ends_with('-'));
        assert!(s.split('-').all(|w| w == "word"));

        let one_word = "a".repeat(200);
        assert_eq!(slug(&one_word).unwrap().len(), MAX_LEN);
    }

    #[test]
    fn typed_slugs_are_validated() {
        assert!(Slug::parse("stadtlauf-2026").is_ok());
        assert_eq!(Slug::parse(""), Err(SlugError::Empty));
        assert_eq!(Slug::parse("Stadtlauf"), Err(SlugError::InvalidCharacters));
        assert_eq!(Slug::parse("-lauf"), Err(SlugError::InvalidCharacters));
        assert_eq!(Slug::parse("lauf-"), Err(SlugError::InvalidCharacters));
        assert_eq!(Slug::parse("a--b"), Err(SlugError::InvalidCharacters));
        assert_eq!(Slug::parse("a~secret"), Err(SlugError::InvalidCharacters));
        assert_eq!(Slug::parse("köln"), Err(SlugError::InvalidCharacters));
        assert_eq!(
            Slug::parse(&"a".repeat(MAX_LEN + 1)),
            Err(SlugError::TooLong { max: MAX_LEN })
        );
    }

    proptest! {
        #[test]
        fn every_generated_slug_is_valid(title in "\\PC{0,200}") {
            if let Some(s) = Slug::from_title(&title) {
                prop_assert_eq!(Slug::parse(s.as_str()), Ok(s.clone()));
            }
        }

        #[test]
        fn valid_slugs_are_their_own_slug(s in "[a-z0-9]{1,10}(-[a-z0-9]{1,10}){0,5}") {
            prop_assert_eq!(slug(&s), Some(s));
        }
    }
}

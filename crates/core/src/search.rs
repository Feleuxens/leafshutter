//! What visitors type into search (#97), cleaned before it becomes a query.
//!
//! The input is split into words of letters and digits; everything else
//! separates words. Words are lower-cased; accents are removed in the
//! database (`search_text`), on both sides, so "Muller" finds "Müller".
//! Words of three or more characters also match as prefixes ("Staffel"
//! finds "Staffellauf"); shorter ones only as whole words, so "a" doesn't
//! match everything.
//!
//! Which albums a viewer's search covers is decided by
//! [`crate::visibility::searchable`].

/// The most characters of input looked at.
pub const MAX_INPUT: usize = 200;
/// The most words in a query; more are ignored.
pub const MAX_WORDS: usize = 8;
/// The longest word; longer ones are cut.
pub const MAX_WORD: usize = 40;
/// Words at least this long also match as prefixes.
pub const PREFIX_FROM: usize = 3;

/// A cleaned search query: at least one word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    words: Vec<String>,
}

impl Query {
    /// Cleans what a visitor typed; `None` when there is nothing to search.
    pub fn parse(input: &str) -> Option<Self> {
        let input: String = input.chars().take(MAX_INPUT).collect();
        let mut words: Vec<String> = Vec::new();
        for word in input.split(|c: char| !c.is_alphanumeric()) {
            if word.is_empty() {
                continue;
            }
            let word: String = word.to_lowercase().chars().take(MAX_WORD).collect();
            if !words.contains(&word) {
                words.push(word);
            }
            if words.len() == MAX_WORDS {
                break;
            }
        }
        (!words.is_empty()).then_some(Self { words })
    }

    /// The words, lower-cased, in the order typed.
    pub fn words(&self) -> &[String] {
        &self.words
    }

    /// For each word: whether it also matches as a prefix.
    pub fn prefixes(&self) -> Vec<bool> {
        self.words
            .iter()
            .map(|w| w.chars().count() >= PREFIX_FROM)
            .collect()
    }

    /// The words as one text, for trigram matching.
    pub fn text(&self) -> String {
        self.words.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_input_is_no_query() {
        assert_eq!(Query::parse(""), None);
        assert_eq!(Query::parse("   "), None);
        assert_eq!(Query::parse("&|!:*()'\"\\ -- ;"), None);
    }

    #[test]
    fn special_characters_only_separate_words() {
        let q = Query::parse("Staffel:* & !Müller | 'drop table'; 3233").unwrap();
        assert_eq!(q.words(), ["staffel", "müller", "drop", "table", "3233"]);
        assert_eq!(q.text(), "staffel müller drop table 3233");
    }

    #[test]
    fn short_words_match_whole_only() {
        let q = Query::parse("TV Ab Staffel").unwrap();
        assert_eq!(q.words(), ["tv", "ab", "staffel"]);
        assert_eq!(q.prefixes(), [false, false, true]);
        // Characters, not bytes.
        assert_eq!(Query::parse("Øre").unwrap().prefixes(), [true]);
    }

    #[test]
    fn long_input_is_cut() {
        let long = "word ".repeat(1000);
        assert_eq!(Query::parse(&long).unwrap().words(), ["word"]);
        let many: String = (0..50).map(|i| format!("w{i} ")).collect();
        assert_eq!(Query::parse(&many).unwrap().words().len(), MAX_WORDS);
        let huge = "x".repeat(10_000);
        assert_eq!(
            Query::parse(&huge).unwrap().words()[0].chars().count(),
            MAX_WORD
        );
    }

    #[test]
    fn repeated_words_count_once() {
        assert_eq!(Query::parse("Lauf lauf LAUF").unwrap().words(), ["lauf"]);
    }
}

use std::collections::BTreeMap;

use super::*;

#[test]
fn names_keep_known_languages_and_drop_empty_values() {
    let input: BTreeMap<String, String> = [
        ("en".to_owned(), "  Running ".to_owned()),
        ("de".to_owned(), "".to_owned()),
    ]
    .into();
    let clean = clean_texts(&input, 60, "names").unwrap();
    assert_eq!(clean, [("en".to_owned(), "Running".to_owned())].into());
    let unknown: BTreeMap<String, String> = [("fr".to_owned(), "Course".to_owned())].into();
    assert!(
        clean_texts(&unknown, 60, "names")
            .unwrap_err()
            .contains("\"fr\"")
    );
    let long: BTreeMap<String, String> = [("en".to_owned(), "x".repeat(61))].into();
    assert!(clean_texts(&long, 60, "names").is_err());
}

#[test]
fn a_name_falls_back_to_english_then_any() {
    let names: BTreeMap<String, String> = [
        ("de".to_owned(), "Laufen".to_owned()),
        ("en".to_owned(), "Running".to_owned()),
    ]
    .into();
    assert_eq!(name_in(&names, "de"), "Laufen");
    assert_eq!(name_in(&names, "fr"), "Running");
    let only_german: BTreeMap<String, String> = [("de".to_owned(), "Laufen".to_owned())].into();
    assert_eq!(name_in(&only_german, "en"), "Laufen");
}

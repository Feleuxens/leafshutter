//! Detection and the gain-map maths. Whole files are processed in the
//! derivative tests.

use serde_json::json;

use super::*;

#[test]
fn apple_headroom_prefers_the_xmp_value() {
    // The iPhone 17 Pro HEIC from the prototype: XMP 2.975176, and the maker
    // notes give the same value through Apple's formula.
    let from_xmp = apple_headroom(Some(2.975176), Some(0.99), Some(0.2789)).unwrap();
    let from_notes = apple_headroom(None, Some(0.99), Some(0.2789)).unwrap();
    assert!((from_xmp - 2.975176).abs() < 1e-9);
    assert!(
        (from_notes - from_xmp).abs() < 0.01,
        "{from_notes} vs {from_xmp}"
    );
}

#[test]
fn apple_headroom_from_maker_notes_covers_every_branch() {
    let h = |m33: f64, m48: f64| apple_headroom(None, Some(m33), Some(m48)).unwrap();
    // Photomator export from the prototype: 1.80 stops.
    assert!((h(1.5, 1.659463048) - 3.48264).abs() < 1e-3);
    assert!((h(1.5, 0.0) - 8.0).abs() < 1e-9, "-70 * 0 + 3 stops");
    assert!((h(0.5, 0.0) - 2f64.powf(1.8)).abs() < 1e-9);
    assert!((h(0.5, 0.5) - 2f64.powf(-0.101 * 0.5 + 1.601)).abs() < 1e-9);
    // Never below 1×.
    assert!((h(1.5, 20.0) - 1.0).abs() < 1e-9);
    assert_eq!(apple_headroom(None, Some(1.5), None), None);
    assert_eq!(apple_headroom(Some(f64::NAN), None, None), None);
}

#[test]
fn candidates_come_from_the_metadata() {
    assert_eq!(
        candidate(
            &json!({ "File:FileType": "JPEG", "MPF:NumberOfImages": 2, "EXIF:Orientation": 6 })
        ),
        Some(Candidate::JpegWithSecondImage { orientation: 6 })
    );
    assert_eq!(
        candidate(
            &json!({ "File:FileType": "JPEG", "MPF:NumberOfImages": 2, "EXIF:Orientation": 42 })
        ),
        Some(Candidate::JpegWithSecondImage { orientation: 1 }),
        "an invalid orientation counts as none"
    );
    assert_eq!(candidate(&json!({ "File:FileType": "JPEG" })), None);
    assert_eq!(
        candidate(&json!({ "File:FileType": "AVIF", "QuickTime:TransferCharacteristics": 16 })),
        Some(Candidate::Transfer(Kind::Pq))
    );
    assert_eq!(
        candidate(&json!({ "File:FileType": "HEIC", "QuickTime:TransferCharacteristics": 18 })),
        Some(Candidate::Transfer(Kind::Hlg))
    );
    assert_eq!(
        candidate(&json!({
            "File:FileType": "HEIC",
            "QuickTime:TransferCharacteristics": 2,
            "XMP:HDRGainMapVersion": 131072,
            "XMP:HDRGainMapHeadroom": 2.975176,
        })),
        Some(Candidate::AppleHeif {
            headroom: Some(2.975176)
        })
    );
    assert_eq!(
        candidate(&json!({ "File:FileType": "HEIC", "QuickTime:TransferCharacteristics": 2 })),
        None,
        "an SDR HEIC"
    );
    assert_eq!(
        candidate(&json!({ "File:FileType": "PNG", "MPF:NumberOfImages": 2 })),
        None
    );
}

#[test]
fn metadata_lines_are_read_and_written() {
    let lines: Vec<String> = iso_metadata(3.5).lines().map(str::to_owned).collect();
    assert_eq!(value_of(&lines, "--maxContentBoost"), Some(3.5));
    assert_eq!(value_of(&lines, "--hdrCapacityMax"), Some(3.5));
    assert_eq!(value_of(&lines, "--useBaseColorSpace"), Some(1.0));
    assert_eq!(value_of(&lines, "--gamma"), Some(1.0));
    // Per-channel values: the largest counts.
    let multi = vec!["--maxContentBoost 2.1 2.3 2.2".to_owned()];
    assert_eq!(value_of(&multi, "--maxContentBoost"), Some(2.3));
    assert_eq!(value_of(&multi, "--max"), None, "whole names only");
}

#[test]
fn numbers_from_vips_parse_in_the_c_locale() {
    assert!((parse_number(b"3.535058\n").unwrap() - 3.535058).abs() < 1e-9);
    assert!(parse_number(b"3,5").is_err());
}

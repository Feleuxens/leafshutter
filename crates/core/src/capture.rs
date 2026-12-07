//! Capture times and time zones.
//!
//! Albums sort by when photos were taken. Cameras store the local time, often
//! without an offset, so the time zone comes from the first that applies: the
//! file's own offset, the time zone chosen for the upload, the album's, the
//! instance default. Without any capture time, the file's modification time
//! is used and the item is marked so the UI can say so.

use jiff::civil::DateTime;
use jiff::tz::{Offset, TimeZone};
use jiff::{Timestamp, ZonedDateTime};

use crate::metadata::TimeFields;

/// Whether `name` is an IANA time zone, such as "Europe/Berlin". Uses the
/// time zone database compiled into this crate, not the system's.
pub fn is_time_zone(name: &str) -> bool {
    !name.is_empty() && TimeZone::get(name).is_ok()
}

/// Where the capture time came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeSource {
    Exif,
    Xmp,
    Video,
    /// No capture time in the file: its modification time, sent by the
    /// uploader.
    FileModified,
}

impl TimeSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exif => "exif",
            Self::Xmp => "xmp",
            Self::Video => "video",
            Self::FileModified => "file_modified",
        }
    }
}

/// Where the time zone came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneSource {
    /// The file stores an offset.
    File,
    /// The time zone chosen for the upload.
    Upload,
    Album,
    /// The instance default.
    Instance,
}

impl ZoneSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Upload => "upload",
            Self::Album => "album",
            Self::Instance => "instance",
        }
    }
}

/// The time zones to try, in order, when the file has no offset.
#[derive(Debug, Clone, Copy)]
pub struct Zones<'a> {
    pub upload: Option<&'a str>,
    pub album: Option<&'a str>,
    pub instance: &'a str,
}

impl Zones<'_> {
    fn pick(&self) -> (TimeZone, ZoneSource) {
        let candidates = [
            (self.upload, ZoneSource::Upload),
            (self.album, ZoneSource::Album),
            (Some(self.instance), ZoneSource::Instance),
        ];
        candidates
            .into_iter()
            .find_map(|(name, source)| Some((TimeZone::get(name?).ok()?, source)))
            .unwrap_or((TimeZone::UTC, ZoneSource::Instance))
    }
}

/// When a photo was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureTime {
    /// The moment, in microseconds since 1970 (UTC). Sorting uses this.
    pub unix_micros: i64,
    /// The offset from UTC at the place it was taken, for display.
    pub offset_seconds: i32,
    pub time_source: TimeSource,
    pub zone_source: ZoneSource,
}

/// A date and time as cameras and exiftool write it:
/// "2026:05:17 14:30:05", optionally with ".123" and an offset ("+02:00",
/// "+0200" or "Z"). Dashes and a "T" are accepted too.
fn parse(text: &str) -> Option<(DateTime, Option<Offset>)> {
    let text = text.trim();
    let head = text.get(..19)?;
    let b = head.as_bytes();
    let field = |range: std::ops::Range<usize>| -> Option<i32> { head.get(range)?.parse().ok() };
    if !matches!(b[4], b':' | b'-') || !matches!(b[7], b':' | b'-') || !matches!(b[10], b' ' | b'T')
    {
        return None;
    }
    let (year, month, day) = (field(0..4)?, field(5..7)?, field(8..10)?);
    let (hour, minute, second) = (field(11..13)?, field(14..16)?, field(17..19)?);
    if year == 0 {
        // "0000:00:00 00:00:00" means "not set".
        return None;
    }

    let mut rest = &text[19..];
    let mut nanos = 0i32;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits: String = fraction.chars().take_while(char::is_ascii_digit).collect();
        rest = &fraction[digits.len()..];
        nanos = fraction_to_nanos(&digits);
    }
    let offset = parse_offset(rest.trim());
    let date_time = DateTime::new(
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
        i8::try_from(hour).ok()?,
        i8::try_from(minute).ok()?,
        i8::try_from(second).ok()?,
        nanos,
    )
    .ok()?;
    Some((date_time, offset))
}

fn fraction_to_nanos(digits: &str) -> i32 {
    let digits: String = digits.chars().take(9).collect();
    if digits.is_empty() {
        return 0;
    }
    let value: i32 = digits.parse().unwrap_or(0);
    value * 10i32.pow(9 - digits.len() as u32)
}

fn parse_offset(text: &str) -> Option<Offset> {
    if text == "Z" {
        return Some(Offset::UTC);
    }
    let sign = match text.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let digits: String = text[1..].chars().filter(char::is_ascii_digit).collect();
    if digits.len() != 4 {
        return None;
    }
    let hours: i32 = digits[..2].parse().ok()?;
    let minutes: i32 = digits[2..].parse().ok()?;
    if hours > 18 || minutes > 59 {
        return None;
    }
    Offset::from_seconds(sign * (hours * 3600 + minutes * 60)).ok()
}

/// Places a local time: with the file's offset if it has one, otherwise in
/// the first time zone that applies. Times that happen twice at the end of
/// summer time get the earlier offset; times skipped at its start move
/// forward.
fn place(
    date_time: DateTime,
    offset: Option<Offset>,
    zones: &Zones<'_>,
    source: TimeSource,
) -> Option<CaptureTime> {
    let (zoned, zone_source): (ZonedDateTime, ZoneSource) = match offset {
        Some(offset) => (
            date_time.to_zoned_datetime(TimeZone::fixed(offset)).ok()?,
            ZoneSource::File,
        ),
        None => {
            let (tz, zone_source) = zones.pick();
            (
                tz.to_ambiguous_zoned_datetime(date_time)
                    .compatible()
                    .ok()?,
                zone_source,
            )
        }
    };
    Some(CaptureTime {
        unix_micros: zoned.timestamp().as_microsecond(),
        offset_seconds: zoned.offset().seconds(),
        time_source: source,
        zone_source,
    })
}

/// A moment in UTC, displayed in the first time zone that applies.
fn instant(timestamp: Timestamp, zones: &Zones<'_>, source: TimeSource) -> CaptureTime {
    let (tz, zone_source) = zones.pick();
    CaptureTime {
        unix_micros: timestamp.as_microsecond(),
        offset_seconds: tz.to_offset(timestamp).seconds(),
        time_source: source,
        zone_source,
    }
}

/// Works out when a photo or video was taken.
///
/// `file_modified_micros` is the file's modification time, sent by the
/// uploader. Returns `None` only when there is no time at all.
pub fn capture_time(
    fields: &TimeFields,
    file_modified_micros: Option<i64>,
    zones: &Zones<'_>,
) -> Option<CaptureTime> {
    // EXIF: DateTimeOriginal, SubSecTimeOriginal, OffsetTimeOriginal.
    if let Some((mut date_time, embedded)) = fields.exif_original.as_deref().and_then(parse) {
        if let Some(subsec) = fields.exif_subsec.as_deref() {
            let digits: String = subsec
                .trim()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            date_time = date_time
                .with()
                .subsec_nanosecond(fraction_to_nanos(&digits))
                .build()
                .ok()?;
        }
        let offset = fields
            .exif_offset
            .as_deref()
            .and_then(|o| parse_offset(o.trim()))
            .or(embedded);
        if let Some(time) = place(date_time, offset, zones, TimeSource::Exif) {
            return Some(time);
        }
    }
    // XMP DateCreated, for example from editors that drop the EXIF time.
    if let Some((date_time, offset)) = fields.xmp_created.as_deref().and_then(parse)
        && let Some(time) = place(date_time, offset, zones, TimeSource::Xmp)
    {
        return Some(time);
    }
    // Videos: Apple's local CreationDate with offset, or CreateDate in UTC.
    if let Some((date_time, Some(offset))) = fields.video_creation_local.as_deref().and_then(parse)
        && let Some(time) = place(date_time, Some(offset), zones, TimeSource::Video)
    {
        return Some(time);
    }
    if let Some((date_time, _)) = fields.video_create_utc.as_deref().and_then(parse)
        && let Ok(zoned) = date_time.to_zoned_datetime(TimeZone::UTC)
    {
        return Some(instant(zoned.timestamp(), zones, TimeSource::Video));
    }
    let modified = Timestamp::from_microsecond(file_modified_micros?).ok()?;
    Some(instant(modified, zones, TimeSource::FileModified))
}

/// The largest time shift, in either direction, that can be applied to a
/// capture time by hand (#34): a year and a day, enough for a camera whose
/// year or time zone was set wrong.
pub const MAX_SHIFT_SECONDS: i32 = 366 * 24 * 60 * 60;

/// Why a time shift can't be applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftError {
    /// A shift of zero changes nothing.
    Zero,
    /// The shift, or the total with earlier shifts, is more than
    /// [`MAX_SHIFT_SECONDS`].
    TooLarge,
}

impl std::fmt::Display for ShiftError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Zero => f.write_str("the shift is zero"),
            Self::TooLarge => write!(
                f,
                "the capture time can be shifted by at most {} days in total",
                MAX_SHIFT_SECONDS / 86_400
            ),
        }
    }
}

/// The total shift after shifting an item that is already shifted by
/// `current` seconds by `by` more. Shifts add up, so undoing restores the
/// time read from the file whatever happened in between.
pub fn shifted_total(current: i32, by: i32) -> Result<i32, ShiftError> {
    if by == 0 {
        return Err(ShiftError::Zero);
    }
    current
        .checked_add(by)
        .filter(|total| total.unsigned_abs() <= MAX_SHIFT_SECONDS.unsigned_abs())
        .ok_or(ShiftError::TooLarge)
}

#[cfg(test)]
mod tests {
    #[test]
    fn shifts_add_up_within_the_limit() {
        use super::{MAX_SHIFT_SECONDS, ShiftError, shifted_total};
        assert_eq!(shifted_total(0, 3600), Ok(3600));
        assert_eq!(shifted_total(3600, -5400), Ok(-1800));
        assert_eq!(shifted_total(0, 0), Err(ShiftError::Zero));
        assert_eq!(shifted_total(0, MAX_SHIFT_SECONDS), Ok(MAX_SHIFT_SECONDS));
        assert_eq!(shifted_total(0, -MAX_SHIFT_SECONDS), Ok(-MAX_SHIFT_SECONDS));
        assert_eq!(
            shifted_total(1, MAX_SHIFT_SECONDS),
            Err(ShiftError::TooLarge)
        );
        assert_eq!(shifted_total(i32::MAX, 1), Err(ShiftError::TooLarge));
    }

    use super::*;

    const BERLIN: Zones<'static> = Zones {
        upload: Some("Europe/Berlin"),
        album: None,
        instance: "UTC",
    };

    fn utc(time: &CaptureTime) -> String {
        Timestamp::from_microsecond(time.unix_micros)
            .unwrap()
            .to_string()
    }

    fn exif(original: &str, subsec: Option<&str>, offset: Option<&str>) -> TimeFields {
        TimeFields {
            exif_original: Some(original.into()),
            exif_subsec: subsec.map(Into::into),
            exif_offset: offset.map(Into::into),
            ..TimeFields::default()
        }
    }

    #[test]
    fn time_zone_names() {
        for ok in ["Europe/Berlin", "America/New_York", "UTC", "Asia/Kolkata"] {
            assert!(is_time_zone(ok), "{ok}");
        }
        for bad in ["", "Mars/Olympus", "Berlin", "../etc/passwd"] {
            assert!(!is_time_zone(bad), "{bad}");
        }
    }

    #[test]
    fn a_photo_with_an_offset_uses_it() {
        let time = capture_time(
            &exif("2026:05:17 14:30:05", Some("12"), Some("+02:00")),
            None,
            &BERLIN,
        )
        .unwrap();
        assert_eq!(utc(&time), "2026-05-17T12:30:05.12Z");
        assert_eq!(time.offset_seconds, 7200);
        assert_eq!(
            (time.time_source, time.zone_source),
            (TimeSource::Exif, ZoneSource::File)
        );

        // An offset that disagrees with the upload's zone still wins.
        let time = capture_time(
            &exif("2026:05:17 14:30:05", None, Some("-04:00")),
            None,
            &BERLIN,
        )
        .unwrap();
        assert_eq!(utc(&time), "2026-05-17T18:30:05Z");
    }

    #[test]
    fn without_an_offset_the_zones_apply_in_order() {
        let fields = exif("2026:05:17 14:30:05", None, None);
        let time = capture_time(&fields, None, &BERLIN).unwrap();
        assert_eq!(utc(&time), "2026-05-17T12:30:05Z");
        assert_eq!(
            (time.offset_seconds, time.zone_source),
            (7200, ZoneSource::Upload)
        );

        let album = Zones {
            upload: None,
            album: Some("America/New_York"),
            instance: "Europe/Berlin",
        };
        let time = capture_time(&fields, None, &album).unwrap();
        assert_eq!(
            (utc(&time).as_str(), time.zone_source),
            ("2026-05-17T18:30:05Z", ZoneSource::Album)
        );

        let instance = Zones {
            upload: None,
            album: None,
            instance: "Asia/Kolkata",
        };
        let time = capture_time(&fields, None, &instance).unwrap();
        assert_eq!(
            (time.offset_seconds, time.zone_source),
            (19800, ZoneSource::Instance)
        );

        // An unknown zone name falls through to the next.
        let broken = Zones {
            upload: Some("Nowhere/Land"),
            album: None,
            instance: "Europe/Berlin",
        };
        assert_eq!(
            capture_time(&fields, None, &broken).unwrap().zone_source,
            ZoneSource::Instance
        );
    }

    #[test]
    fn photomator_exports_with_xmp_date_created_only() {
        // The Canon R6 III export through Photomator: XMP DateCreated without
        // an offset; the time zone comes from the upload.
        let fields = TimeFields {
            xmp_created: Some("2026:11:29 17:45:02".into()),
            ..TimeFields::default()
        };
        let time = capture_time(&fields, None, &BERLIN).unwrap();
        assert_eq!(utc(&time), "2026-11-29T16:45:02Z");
        assert_eq!(
            (time.time_source, time.zone_source, time.offset_seconds),
            (TimeSource::Xmp, ZoneSource::Upload, 3600)
        );

        let with_offset = TimeFields {
            xmp_created: Some("2026-11-29T17:45:02.250+01:00".into()),
            ..TimeFields::default()
        };
        let time = capture_time(
            &with_offset,
            None,
            &Zones {
                upload: None,
                album: None,
                instance: "UTC",
            },
        )
        .unwrap();
        assert_eq!(
            (utc(&time).as_str(), time.zone_source),
            ("2026-11-29T16:45:02.25Z", ZoneSource::File)
        );
    }

    #[test]
    fn exif_wins_over_xmp() {
        let mut fields = exif("2026:05:17 14:30:05", None, Some("+02:00"));
        fields.xmp_created = Some("2020:01:01 00:00:00".into());
        assert_eq!(
            capture_time(&fields, None, &BERLIN).unwrap().time_source,
            TimeSource::Exif
        );
    }

    #[test]
    fn daylight_saving_changes() {
        // 29 March 2026, Berlin: 02:00–03:00 doesn't exist; moved forward.
        let time = capture_time(&exif("2026:03:29 02:30:00", None, None), None, &BERLIN).unwrap();
        assert_eq!(utc(&time), "2026-03-29T01:30:00Z");
        assert_eq!(time.offset_seconds, 7200);
        // 25 October 2026, Berlin: 02:30 happens twice; the earlier one counts.
        let time = capture_time(&exif("2026:10:25 02:30:00", None, None), None, &BERLIN).unwrap();
        assert_eq!(utc(&time), "2026-10-25T00:30:00Z");
        assert_eq!(time.offset_seconds, 7200);
        // Either side of the change keeps its own offset.
        let before = capture_time(&exif("2026:10:24 12:00:00", None, None), None, &BERLIN).unwrap();
        let after = capture_time(&exif("2026:10:26 12:00:00", None, None), None, &BERLIN).unwrap();
        assert_eq!((before.offset_seconds, after.offset_seconds), (7200, 3600));
    }

    #[test]
    fn videos_use_their_creation_time() {
        // Apple: local time with offset.
        let apple = TimeFields {
            video_creation_local: Some("2026:10:10 18:45:31+02:00".into()),
            video_create_utc: Some("2026:10:10 16:45:31".into()),
            ..TimeFields::default()
        };
        let time = capture_time(
            &apple,
            None,
            &Zones {
                upload: None,
                album: None,
                instance: "UTC",
            },
        )
        .unwrap();
        assert_eq!(
            (utc(&time).as_str(), time.offset_seconds),
            ("2026-10-10T16:45:31Z", 7200)
        );
        assert_eq!(
            (time.time_source, time.zone_source),
            (TimeSource::Video, ZoneSource::File)
        );

        // Others: CreateDate is UTC; the zones only decide the displayed offset.
        let other = TimeFields {
            video_create_utc: Some("2026:10:10 16:45:31".into()),
            ..TimeFields::default()
        };
        let time = capture_time(&other, None, &BERLIN).unwrap();
        assert_eq!(
            (utc(&time).as_str(), time.offset_seconds, time.zone_source),
            ("2026-10-10T16:45:31Z", 7200, ZoneSource::Upload)
        );
    }

    #[test]
    fn missing_times_fall_back_to_the_file_time() {
        let empty = TimeFields {
            exif_original: Some("0000:00:00 00:00:00".into()),
            ..TimeFields::default()
        };
        let modified = 1_779_028_205_000_000; // 2026-05-17T14:30:05Z
        let time = capture_time(&empty, Some(modified), &BERLIN).unwrap();
        assert_eq!(time.time_source, TimeSource::FileModified);
        assert_eq!(utc(&time), "2026-05-17T14:30:05Z");
        assert_eq!(time.offset_seconds, 7200);
        assert_eq!(capture_time(&TimeFields::default(), None, &BERLIN), None);
    }

    #[test]
    fn broken_values_never_panic() {
        for text in [
            "",
            "2026",
            "2026:13:40 99:99:99",
            "abcd:ef:gh ij:kl:mn",
            "2026:05:17 14:30:05+99:00",
            "2026:05:17 14:30:05.",
            "😀😀😀😀😀😀😀😀😀😀",
        ] {
            let _ = capture_time(&exif(text, Some("x"), Some(text)), None, &BERLIN);
            let _ = capture_time(
                &TimeFields {
                    xmp_created: Some(text.into()),
                    ..TimeFields::default()
                },
                None,
                &BERLIN,
            );
        }
    }
}

//! What an import would bring over, and what stands in its way: the dry
//! run's report. Pure functions over a [`Snapshot`] and the files found, so
//! the rules are tested without a Chevereto database.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use leafshutter_core::media_type::{Kind, MediaType, Rejection};

use super::read::{Album, Item, Snapshot};

/// What a Chevereto privacy level becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Public,
    Unlisted,
    Private,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Unlisted => "unlisted",
            Self::Private => "private",
        }
    }
}

/// The Leafshutter level of an album; `true` when something is lost on the
/// way (a password, custom sharing), so the report lists the album.
pub fn level(album: &Album) -> (Level, bool) {
    match album.privacy.as_str() {
        "public" => (Level::Public, false),
        // Chevereto keeps a password around after the privacy changes; it
        // only counts for password albums.
        "private_but_link" => (Level::Unlisted, false),
        "private" => (Level::Private, false),
        // Password and custom sharing have no equivalent: private is the
        // safe choice.
        _ => (Level::Private, true),
    }
}

/// Where an item's original lies in the image folder: date folders by the
/// local upload date, the only layout supported (see the import guide).
pub fn original_path(images: &Path, item: &Item) -> PathBuf {
    let date = item.date.date();
    images
        .join(format!("{:04}", date.year()))
        .join(format!("{:02}", u8::from(date.month())))
        .join(format!("{:02}", date.day()))
        .join(format!("{}.{}", item.name, item.extension))
}

/// What was found for one item's original.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileCheck {
    Found(MediaType),
    Missing,
    /// Found, but not a file Leafshutter accepts.
    Unsupported(String),
    /// Stored somewhere else than the date folders.
    OtherLayout(String),
}

/// Checks one item: the layout, that its original exists, and what its first
/// bytes say it is (the same recognition uploads go through).
pub fn check_file(images: &Path, item: &Item) -> FileCheck {
    if item.storage_mode != "datefolder" || item.storage_id.is_some() {
        return FileCheck::OtherLayout(match item.storage_id {
            Some(id) => format!("external storage {id}"),
            None => format!("storage mode {}", item.storage_mode),
        });
    }
    let path = original_path(images, item);
    let mut head = vec![0u8; leafshutter_core::media_type::SNIFF_BYTES];
    let read = std::fs::File::open(&path).and_then(|mut file| {
        let mut total = 0;
        loop {
            let n = std::io::Read::read(&mut file, &mut head[total..])?;
            if n == 0 || total + n == head.len() {
                break Ok(total + n);
            }
            total += n;
        }
    });
    match read {
        Err(_) => FileCheck::Missing,
        Ok(n) => match leafshutter_core::media_type::sniff(&head[..n]) {
            Ok(media_type) => FileCheck::Found(media_type),
            Err(Rejection::Raw(format)) => FileCheck::Unsupported(format!("{format} RAW file")),
            Err(Rejection::Svg) => FileCheck::Unsupported("SVG drawing".into()),
            Err(Rejection::Unknown) => {
                FileCheck::Unsupported(format!("unknown file type ({})", item.extension))
            }
        },
    }
}

/// The dry run's findings.
#[derive(Debug, Default)]
pub struct Report {
    pub users: usize,
    /// Albums by Chevereto privacy, with what they become.
    pub albums: BTreeMap<String, (usize, Level)>,
    pub nested_albums: usize,
    /// Albums that lose a password or custom sharing, by name.
    pub albums_made_private: Vec<String>,
    /// Photos and videos by the level of their album; `None`: in no album.
    pub photos: BTreeMap<Option<Level>, usize>,
    pub videos: BTreeMap<Option<Level>, usize>,
    pub found: usize,
    /// (Chevereto ID, file name, what's wrong)
    pub problems: Vec<(u32, String, String)>,
    pub layout_setting: Option<String>,
    pub categories: u64,
    pub tags: u64,
    pub tagged_items: u64,
    pub private_users: usize,
    pub nsfw: usize,
    pub expiring: usize,
    pub unapproved: usize,
}

impl Report {
    /// Whether an import could run as things are.
    pub fn importable(&self) -> bool {
        self.problems.is_empty() && self.layout_setting.is_none()
    }
}

/// Builds the report; `check` looks at each item's file.
pub fn build(snapshot: &Snapshot, check: impl Fn(&Item) -> FileCheck) -> Report {
    let mut report = Report {
        users: snapshot.users.len(),
        private_users: snapshot.users.iter().filter(|u| u.is_private).count(),
        categories: snapshot.categories.len() as u64,
        tags: snapshot.tags,
        tagged_items: snapshot.tagged_items,
        ..Report::default()
    };
    if let Some(mode) = snapshot.settings.get("upload_storage_mode")
        && mode != "datefolder"
    {
        report.layout_setting = Some(mode.clone());
    }
    let mut levels = BTreeMap::new();
    for album in &snapshot.albums {
        let (level, lossy) = level(album);
        levels.insert(album.id, level);
        report
            .albums
            .entry(album.privacy.clone())
            .or_insert((0, level))
            .0 += 1;
        if album.parent_id.is_some() {
            report.nested_albums += 1;
        }
        if lossy {
            report.albums_made_private.push(album.name.clone());
        }
    }
    for item in &snapshot.items {
        let level = item.album_id.and_then(|id| levels.get(&id).copied());
        let counts = if item.is_video() {
            &mut report.videos
        } else {
            &mut report.photos
        };
        *counts.entry(level).or_default() += 1;
        report.nsfw += usize::from(item.nsfw);
        report.expiring += usize::from(item.expires);
        report.unapproved += usize::from(!item.approved);
        let name = format!("{}.{}", item.name, item.extension);
        match check(item) {
            FileCheck::Found(media_type) => {
                report.found += 1;
                let expected = if item.is_video() {
                    Kind::Video
                } else {
                    Kind::Image
                };
                if media_type.kind() != expected {
                    report.problems.push((
                        item.id,
                        name,
                        format!(
                            "Chevereto lists it as a {expected:?}, but the file is a {:?}",
                            media_type.kind()
                        )
                        .to_lowercase(),
                    ));
                }
            }
            FileCheck::Missing => report.problems.push((item.id, name, "file missing".into())),
            FileCheck::Unsupported(what) => {
                report
                    .problems
                    .push((item.id, name, format!("not supported: {what}")))
            }
            FileCheck::OtherLayout(what) => {
                report
                    .problems
                    .push((item.id, name, format!("not in the date folders: {what}")))
            }
        }
    }
    report
}

fn by_level(counts: &BTreeMap<Option<Level>, usize>) -> String {
    let parts: Vec<String> = counts
        .iter()
        .map(|(level, n)| match level {
            Some(level) => format!("{n} {}", level.name()),
            None => format!("{n} in no album"),
        })
        .collect();
    if parts.is_empty() {
        "none".into()
    } else {
        parts.join(", ")
    }
}

/// The report as text for the terminal.
pub fn render(report: &Report, snapshot: &Snapshot, images: &Path, dry_run: bool) -> String {
    let mut out = String::new();
    let total: usize = report.photos.values().chain(report.videos.values()).sum();
    if dry_run {
        let _ = writeln!(out, "Chevereto import, dry run: nothing was changed.");
    } else {
        let _ = writeln!(out, "Chevereto import");
    }
    let _ = writeln!(
        out,
        "Database server {}, images in {}",
        snapshot.server_version,
        images.display()
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "Users:  {}", report.users);
    let _ = writeln!(
        out,
        "Albums: {}",
        report.albums.values().map(|(n, _)| n).sum::<usize>()
    );
    for (privacy, (n, level)) in &report.albums {
        let _ = writeln!(out, "  {privacy:<18} {n:>5}  becomes {}", level.name());
    }
    if report.nested_albums > 0 {
        let _ = writeln!(
            out,
            "  {} of them inside another album",
            report.nested_albums
        );
    }
    let photos: usize = report.photos.values().sum();
    let videos: usize = report.videos.values().sum();
    let _ = writeln!(out, "Photos: {photos} ({})", by_level(&report.photos));
    let _ = writeln!(out, "Videos: {videos} ({})", by_level(&report.videos));
    let _ = writeln!(
        out,
        "Files:  {} of {total} found and supported",
        report.found
    );
    if report.categories > 0 {
        let _ = writeln!(out, "Categories: {}, brought over", report.categories);
    }
    let _ = writeln!(out);

    let _ = writeln!(out, "Problems");
    if report.importable() {
        let _ = writeln!(out, "  None.");
    }
    if let Some(mode) = &report.layout_setting {
        let _ = writeln!(
            out,
            "  Chevereto stores new uploads with the storage mode {mode:?}. Only date folders \
             (\"datefolder\") are supported; see the import guide."
        );
    }
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, _, what) in &report.problems {
        *kinds.entry(what.as_str()).or_default() += 1;
    }
    for (what, n) in &kinds {
        let _ = writeln!(out, "  {n} × {what}");
    }
    for (id, name, what) in report.problems.iter().take(20) {
        let _ = writeln!(out, "    image {id}, {name}: {what}");
    }
    if report.problems.len() > 20 {
        let _ = writeln!(out, "    … and {} more", report.problems.len() - 20);
    }
    let _ = writeln!(out);

    let _ = writeln!(out, "Not brought over (no equivalent in Leafshutter)");
    let mut note = |line: String| {
        let _ = writeln!(out, "  {line}");
    };
    for name in &report.albums_made_private {
        note(format!(
            "Album {name:?} has a password or custom sharing: it becomes private."
        ));
    }
    if report.tags > 0 {
        note(format!(
            "{} tags on {} files: tags come in a later version.",
            report.tags, report.tagged_items
        ));
    }
    if report.private_users > 0 {
        note(format!(
            "{} users with a private profile.",
            report.private_users
        ));
    }
    if report.nsfw > 0 {
        note(format!(
            "{} files marked as not safe for work.",
            report.nsfw
        ));
    }
    if report.expiring > 0 {
        note(format!(
            "{} files with an expiry date: they won't expire.",
            report.expiring
        ));
    }
    if report.unapproved > 0 {
        note(format!(
            "{} files awaiting approval: they are imported.",
            report.unapproved
        ));
    }
    note("Likes, views, followers and Chevereto's own thumbnails.".into());
    out
}

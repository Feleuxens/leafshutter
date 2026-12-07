//! Copyright metadata in derivatives (#43): creator, copyright notice, usage
//! terms and a copyright URL travel with every file Leafshutter hands out.
//!
//! - Values come from the photo, else its album; the notice falls back to the
//!   site's notice. The URL is the site setting, else the site's public
//!   address; never the photo's own page, which may carry an unlisted secret.
//! - JPEGs get IPTC (IIM) and XMP; WebP and AVIF have no IPTC block and get
//!   the same fields as XMP, which is where the IPTC standard puts them.
//! - exiftool writes them after vips has made the files, in one run for all
//!   files of a photo. It changes only metadata; gain maps stay intact.

use std::path::PathBuf;

use sqlx::PgPool;
use uuid::Uuid;

use super::tools::{self, Limits, Run};
use crate::settings::{COPYRIGHT_NOTICE, COPYRIGHT_URL, Settings};

/// The copyright of one photo, after the fallbacks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Copyright {
    pub creator: Option<String>,
    pub notice: Option<String>,
    pub usage_terms: Option<String>,
    pub url: Option<String>,
}

fn present(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

impl Copyright {
    pub fn is_empty(&self) -> bool {
        self.creator.is_none()
            && self.notice.is_none()
            && self.usage_terms.is_none()
            && self.url.is_none()
    }

    /// exiftool arguments that set every present field and nothing else.
    pub fn exiftool_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        let mut set = |tags: &[&str], value: &Option<String>| {
            if let Some(value) = value {
                // One line each: a line break would end the value early.
                let value = value.replace(['\r', '\n'], " ");
                for tag in tags {
                    args.push(format!("-{tag}={value}"));
                }
            }
        };
        set(&["XMP-dc:Creator", "IPTC:By-line"], &self.creator);
        set(&["XMP-dc:Rights", "IPTC:CopyrightNotice"], &self.notice);
        set(&["XMP-xmpRights:UsageTerms"], &self.usage_terms);
        set(&["XMP-xmpRights:WebStatement"], &self.url);
        if self.notice.is_some() || self.usage_terms.is_some() {
            args.push("-XMP-xmpRights:Marked=True".into());
        }
        args
    }
}

/// The copyright of an item: photo, else album, else the site.
pub async fn for_item(
    db: &PgPool,
    settings: &Settings,
    public_url: Option<&str>,
    item: Uuid,
) -> anyhow::Result<Copyright> {
    let row = sqlx::query!(
        r#"SELECT m.copyright_creator AS photo_creator, m.copyright_notice AS photo_notice,
                  m.copyright_usage_terms AS photo_terms,
                  a.copyright_creator AS album_creator, a.copyright_notice AS album_notice,
                  a.copyright_usage_terms AS album_terms
           FROM media_items m LEFT JOIN albums a ON a.id = m.album_id WHERE m.id = $1"#,
        item
    )
    .fetch_one(db)
    .await?;
    let site_notice = settings.get(&COPYRIGHT_NOTICE).await?;
    let site_url = settings.get(&COPYRIGHT_URL).await?;
    Ok(Copyright {
        creator: present(row.photo_creator).or(present(row.album_creator)),
        notice: present(row.photo_notice)
            .or(present(row.album_notice))
            .or(present(Some(site_notice))),
        usage_terms: present(row.photo_terms).or(present(row.album_terms)),
        url: present(Some(site_url)).or(present(public_url.map(str::to_owned))),
    })
}

/// Writes the copyright into the files, in one exiftool run.
pub async fn write(
    limits: &Limits,
    copyright: &Copyright,
    files: &[PathBuf],
    workdir: &std::path::Path,
) -> anyhow::Result<()> {
    if copyright.is_empty() || files.is_empty() {
        return Ok(());
    }
    let mut args = vec![
        "-q".to_owned(),
        // IPTC (IIM) limits lengths (By-line 32 bytes, notice 128): shorten
        // there instead of skipping the field. XMP keeps the full text.
        "-m".to_owned(),
        "-overwrite_original".to_owned(),
        // IPTC text as UTF-8, and say so in the file.
        "-charset".to_owned(),
        "iptc=UTF8".to_owned(),
        "-IPTC:CodedCharacterSet=UTF8".to_owned(),
    ];
    args.extend(copyright.exiftool_args());
    // Values never start a new option: everything after `--` is a file.
    args.push("--".to_owned());
    args.extend(files.iter().map(|f| f.display().to_string()));
    tools::run(
        limits,
        Run {
            program: "exiftool",
            args,
            read: files.to_vec(),
            write: workdir,
        },
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests;

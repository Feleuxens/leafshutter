//! Reading a Chevereto database (MySQL or MariaDB) through a read-only
//! connection. The tables and columns are the ones observed in a running
//! Chevereto 4.5.9 and documented in `docs/chevereto-import.md`.

use std::collections::HashMap;

use anyhow::Context;
use sqlx::mysql::MySqlConnection;
use sqlx::{Connection, Row};
use time::PrimitiveDateTime;

/// A Chevereto user.
#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub id: u32,
    pub username: String,
    pub name: Option<String>,
    pub is_private: bool,
    /// IANA time zone, such as Europe/Berlin.
    pub timezone: String,
}

/// A Chevereto album.
#[derive(Debug, Clone, PartialEq)]
pub struct Album {
    pub id: u32,
    pub user_id: Option<u32>,
    pub parent_id: Option<u32>,
    pub name: String,
    pub description: Option<String>,
    /// `public`, `private_but_link`, `private`, `password` or `custom`.
    pub privacy: String,
    pub has_password: bool,
    pub date_gmt: PrimitiveDateTime,
    /// The image or video shown as the album's cover (`album_cover_id`);
    /// None when unset or when the instance's table has no such column.
    pub cover_id: Option<u32>,
}

/// A Chevereto image or video.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: u32,
    pub user_id: Option<u32>,
    pub album_id: Option<u32>,
    /// The stored file's name without extension.
    pub name: String,
    pub extension: String,
    pub original_filename: String,
    pub title: Option<String>,
    pub description: Option<String>,
    /// Upload time in the server's local time; the date folders use it.
    pub date: PrimitiveDateTime,
    pub date_gmt: PrimitiveDateTime,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    /// Seconds, for videos.
    pub duration: u32,
    /// 1 for images, 2 for videos (as observed).
    pub kind: Option<u8>,
    /// `datefolder`, `direct`, `old` or `path`.
    pub storage_mode: String,
    pub storage_id: Option<u32>,
    pub nsfw: bool,
    pub expires: bool,
    pub approved: bool,
    pub category_id: Option<u32>,
}

impl Item {
    pub fn is_video(&self) -> bool {
        self.kind == Some(2)
    }
}

/// A Chevereto category.
#[derive(Debug, Clone, PartialEq)]
pub struct Category {
    pub id: u32,
    pub name: String,
    /// Its URL key, such as `running`.
    pub url_key: String,
    pub description: Option<String>,
}

/// Everything the import needs from Chevereto.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub server_version: String,
    pub settings: HashMap<String, String>,
    pub users: Vec<User>,
    pub albums: Vec<Album>,
    pub items: Vec<Item>,
    pub categories: Vec<Category>,
    pub tags: u64,
    pub tagged_items: u64,
}

/// The table prefix, checked: it is part of every query.
pub fn table_prefix(prefix: &str) -> anyhow::Result<&str> {
    anyhow::ensure!(
        prefix.len() <= 32
            && prefix
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
        "--table-prefix may only contain lower-case letters, digits and _"
    );
    Ok(prefix)
}

/// Opens a connection and makes it read-only, so nothing this command does
/// can change the Chevereto database, whatever the user may do.
pub async fn connect(url: &str) -> anyhow::Result<MySqlConnection> {
    let mut connection = MySqlConnection::connect(url)
        .await
        .map_err(|error| explain(error, url))?;
    sqlx::query("SET SESSION TRANSACTION READ ONLY")
        .execute(&mut connection)
        .await
        .context("cannot make the connection read-only")?;
    Ok(connection)
}

/// Connection errors that say what to fix.
fn explain(error: sqlx::Error, url: &str) -> anyhow::Error {
    let database = url.rsplit('/').next().unwrap_or_default();
    let message = match &error {
        sqlx::Error::Configuration(_) => {
            "the Chevereto database URL is not valid; use mysql://user:password@host:3306/database"
                .to_owned()
        }
        sqlx::Error::Io(_) => {
            "cannot reach the Chevereto database server; check the host and port in the URL, and \
             that the server accepts connections from this machine"
                .to_owned()
        }
        sqlx::Error::Database(db) => match db.code().as_deref() {
            Some("28000") => {
                "the Chevereto database refused the user name or password in the URL".to_owned()
            }
            Some("42000") if db.message().contains("Unknown database") => format!(
                "the Chevereto database server has no database named {database:?}; check the \
                 name at the end of the URL"
            ),
            Some("42000") => format!(
                "the database user may not use {database:?}; give it SELECT on that database"
            ),
            _ => format!(
                "the Chevereto database refused the connection: {}",
                db.message()
            ),
        },
        _ => format!("cannot connect to the Chevereto database: {error}"),
    };
    anyhow::anyhow!(message)
}

/// Reads a table, naming the missing permission or table when it fails.
async fn rows(
    connection: &mut MySqlConnection,
    table: &str,
    sql: &str,
) -> anyhow::Result<Vec<sqlx::mysql::MySqlRow>> {
    // The SQL is fixed apart from the table prefix, which `table_prefix`
    // allows only letters, digits and underscores in.
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_all(&mut *connection)
        .await
        .map_err(|error| match &error {
            sqlx::Error::Database(db) if db.code().as_deref() == Some("42S02") => {
                anyhow::anyhow!("the Chevereto database has no table {table}; check --table-prefix")
            }
            sqlx::Error::Database(db) if db.code().as_deref() == Some("42000") => {
                anyhow::anyhow!("the database user may not read {table}; give it SELECT")
            }
            _ => anyhow::Error::new(error).context(format!("cannot read {table}")),
        })
}

async fn count(connection: &mut MySqlConnection, table: &str, sql: &str) -> anyhow::Result<u64> {
    let found = rows(connection, table, sql).await?;
    Ok(found
        .first()
        .map(|row| row.try_get::<i64, _>(0).unwrap_or(0))
        .unwrap_or(0)
        .max(0) as u64)
}

/// Reads users, albums, images and the settings the import looks at.
pub async fn snapshot(connection: &mut MySqlConnection, prefix: &str) -> anyhow::Result<Snapshot> {
    let p = table_prefix(prefix)?;
    let server_version: String = sqlx::query_scalar("SELECT VERSION()")
        .fetch_one(&mut *connection)
        .await?;

    let settings = rows(
        connection,
        &format!("{p}settings"),
        &format!("SELECT setting_name, setting_value FROM {p}settings"),
    )
    .await?
    .into_iter()
    .map(|r| {
        (
            r.get::<String, _>(0),
            r.get::<Option<String>, _>(1).unwrap_or_default(),
        )
    })
    .collect();

    let users = rows(
        connection,
        &format!("{p}users"),
        &format!(
            "SELECT user_id, user_username, user_name, user_is_private, user_timezone FROM {p}users"
        ),
    )
    .await?
    .into_iter()
    .map(|r| User {
        id: r.get(0),
        username: r.get(1),
        name: r.get(2),
        is_private: r.get::<u8, _>(3) != 0,
        timezone: r.get(4),
    })
    .collect();

    // The cover column is read only where the table has it, so an instance
    // without it imports its albums without covers instead of failing.
    let has_cover: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.COLUMNS
         WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND COLUMN_NAME = 'album_cover_id'",
    )
    .bind(format!("{p}albums"))
    .fetch_one(&mut *connection)
    .await?;
    let cover = if has_cover > 0 {
        "album_cover_id"
    } else {
        "CAST(NULL AS UNSIGNED)"
    };
    let albums = rows(
        connection,
        &format!("{p}albums"),
        &format!(
            "SELECT album_id, album_user_id, album_parent_id, album_name, album_description,
                    coalesce(album_privacy, 'public'),
                    album_password IS NOT NULL AND album_password <> '', album_date_gmt,
                    {cover}
             FROM {p}albums ORDER BY album_id"
        ),
    )
    .await?
    .into_iter()
    .map(|r| Album {
        id: r.get(0),
        user_id: r.get(1),
        parent_id: r.get(2),
        name: r.get(3),
        description: r.get(4),
        privacy: r.get(5),
        has_password: r.get::<i64, _>(6) != 0,
        date_gmt: r.get(7),
        cover_id: r.get(8),
    })
    .collect();

    let items = rows(
        connection,
        &format!("{p}images"),
        &format!(
            "SELECT image_id, image_user_id, image_album_id, image_name, image_extension,
                    image_original_filename, image_title, image_description, image_date,
                    image_date_gmt, image_size, image_width, image_height, image_duration,
                    image_type, image_storage_mode, image_storage_id, image_nsfw,
                    image_expiration_date_gmt IS NOT NULL, image_is_approved, image_category_id
             FROM {p}images ORDER BY image_id"
        ),
    )
    .await?
    .into_iter()
    .map(|r| Item {
        id: r.get(0),
        user_id: r.get(1),
        album_id: r.get(2),
        name: r.get(3),
        extension: r.get(4),
        original_filename: r.get(5),
        title: r.get(6),
        description: r.get(7),
        date: r.get(8),
        date_gmt: r.get(9),
        size: r.get(10),
        width: r.get(11),
        height: r.get(12),
        duration: r.get(13),
        kind: r.get(14),
        storage_mode: r.get(15),
        storage_id: r.get(16),
        nsfw: r.get::<u8, _>(17) != 0,
        expires: r.get::<i64, _>(18) != 0,
        approved: r.get::<u8, _>(19) != 0,
        category_id: r.get(20),
    })
    .collect();

    Ok(Snapshot {
        server_version,
        settings,
        users,
        albums,
        items,
        categories: rows(
            connection,
            &format!("{p}categories"),
            &format!(
                "SELECT category_id, category_name, category_url_key, category_description
                 FROM {p}categories ORDER BY category_id"
            ),
        )
        .await?
        .into_iter()
        .map(|r| Category {
            id: r.get(0),
            name: r.get(1),
            url_key: r.get(2),
            description: r.get(3),
        })
        .collect(),
        tags: count(
            connection,
            &format!("{p}tags"),
            &format!("SELECT count(*) FROM {p}tags"),
        )
        .await?,
        tagged_items: count(
            connection,
            &format!("{p}tags_files"),
            &format!("SELECT count(DISTINCT tag_file_file_id) FROM {p}tags_files"),
        )
        .await?,
    })
}

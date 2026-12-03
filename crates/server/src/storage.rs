//! Where originals and derivatives live. Files are stored under random paths,
//! never under names, dates, IDs or media keys, and paths never appear in a
//! URL, so renewing a media key moves no files.

use std::io;
use std::path::{Path, PathBuf};

use rand::Rng;
use uuid::Uuid;

/// The storage target that exists in every database (see the baseline
/// migration).
pub const LOCAL_TARGET: Uuid = uuid::uuid!("019ae4a0-0000-7000-8000-000000000001");

/// Media on the local disk, under `LEAFSHUTTER_MEDIA_DIR`.
#[derive(Debug, Clone)]
pub struct Storage {
    pub root: PathBuf,
}

impl Storage {
    /// Storage under `root`, made absolute: tools run in their own working
    /// directory, where a relative path would point elsewhere.
    pub fn new(root: &Path) -> io::Result<Self> {
        Ok(Self {
            root: std::path::absolute(root)?,
        })
    }

    /// A new random relative path, like `3f/9a1c…e2.jpeg`: 128 random bits in
    /// lower-case hex, so names never differ only in case.
    pub fn random_path(extension: &str) -> String {
        let mut bytes = [0u8; 17];
        rand::rng().fill_bytes(&mut bytes);
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        format!("{}/{}.{extension}", &hex[..2], &hex[2..])
    }

    /// The absolute path of a stored file. Refuses paths that could leave the
    /// storage root.
    pub fn path(&self, relative: &str) -> io::Result<PathBuf> {
        let safe = !relative.is_empty()
            && !relative.starts_with('/')
            && relative
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..");
        if safe {
            Ok(self.root.join(relative))
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unsafe storage path {relative:?}"),
            ))
        }
    }

    /// Puts `source` into storage at `relative`, without overwriting
    /// anything. A hard link when possible (instant, even for large videos),
    /// otherwise a copy.
    pub fn put(&self, source: &Path, relative: &str) -> io::Result<()> {
        let target = self.path(relative)?;
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        match std::fs::hard_link(source, &target) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
            Err(_) => {
                let mut input = std::fs::File::open(source)?;
                let mut output = std::fs::File::create_new(&target)?;
                io::copy(&mut input, &mut output)?;
                output.sync_all()
            }
        }
    }

    /// Deletes a stored file. A file that is already gone is fine.
    pub fn delete(&self, relative: &str) -> io::Result<()> {
        match std::fs::remove_file(self.path(relative)?) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_paths_are_unique_and_safe() {
        let a = Storage::random_path("jpeg");
        let b = Storage::random_path("jpeg");
        assert_ne!(a, b);
        assert_eq!(a.len(), 2 + 1 + 32 + 5);
        assert!(
            a.chars()
                .all(|c| c.is_ascii_hexdigit() || c == '/' || c == '.' || c.is_ascii_lowercase())
        );
    }

    #[test]
    fn a_relative_root_becomes_absolute() {
        let storage = Storage::new(Path::new(".data/media")).unwrap();
        assert!(storage.root.is_absolute());
        assert!(storage.path("ab/cd.jpeg").unwrap().is_absolute());
    }

    #[test]
    fn paths_cannot_leave_the_root() {
        let storage = Storage {
            root: "/media".into(),
        };
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "a//b", "./a"] {
            assert!(storage.path(bad).is_err(), "{bad}");
        }
        assert_eq!(
            storage.path("ab/cd.jpeg").unwrap(),
            PathBuf::from("/media/ab/cd.jpeg")
        );
    }

    #[test]
    fn files_are_stored_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage {
            root: dir.path().join("media"),
        };
        let source = dir.path().join("upload");
        std::fs::write(&source, b"photo").unwrap();
        storage.put(&source, "ab/one.jpeg").unwrap();
        assert_eq!(
            std::fs::read(storage.path("ab/one.jpeg").unwrap()).unwrap(),
            b"photo"
        );
        assert!(
            storage.put(&source, "ab/one.jpeg").is_err(),
            "never overwrites"
        );
        // Removing the upload leaves the stored copy.
        std::fs::remove_file(&source).unwrap();
        assert!(storage.path("ab/one.jpeg").unwrap().exists());
        storage.delete("ab/one.jpeg").unwrap();
        storage.delete("ab/one.jpeg").unwrap();
    }
}

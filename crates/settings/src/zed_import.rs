use std::{
    fs::File,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const FILES: [&str; 2] = ["settings.json", "keymap.json"];

#[derive(Debug, PartialEq, Eq)]
pub enum FileStatus {
    Imported,
    AlreadyExists,
    Missing,
}

pub struct ZedImport<'a> {
    source: PathBuf,
    destination: &'a Path,
}

impl ZedImport<'static> {
    pub fn current() -> Self {
        Self::new(paths::config_dir())
    }
}

impl<'a> ZedImport<'a> {
    fn new(destination: &'a Path) -> Self {
        Self {
            // A custom --user-data-dir must not probe the real roaming profile.
            source: destination.with_file_name(paths::APP_NAME),
            destination,
        }
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    pub fn available(&self) -> io::Result<bool> {
        let mut result = Ok(false);
        for name in FILES {
            match self.source.join(name).try_exists() {
                Ok(true) => return Ok(true),
                Ok(false) => {}
                Err(error) => result = Err(error),
            }
        }
        result
    }

    pub fn import(&self) -> [(&'static str, io::Result<FileStatus>); 2] {
        FILES.map(|name| (name, self.copy(name)))
    }

    fn copy(&self, name: &str) -> io::Result<FileStatus> {
        let destination = self.destination.join(name);
        if destination.try_exists()? {
            return Ok(FileStatus::AlreadyExists);
        }
        let mut source = match File::open(self.source.join(name)) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(FileStatus::Missing),
            Err(error) => return Err(error),
        };

        // The settings watcher must see a complete file. A user edit can
        // create the destination while copying, so the rename must not replace it.
        let mut temporary = NamedTempFile::new_in(self.destination)?;
        io::copy(&mut source, &mut temporary)?;
        temporary.as_file().sync_all()?;
        match temporary.persist_noclobber(destination) {
            Ok(_) => Ok(FileStatus::Imported),
            Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
                Ok(FileStatus::AlreadyExists)
            }
            Err(error) => Err(error.error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::windows::fs::OpenOptionsExt};
    use tempfile::tempdir;

    #[test]
    fn preserves_comments_and_keeps_the_profiles_independent() -> io::Result<()> {
        let root = tempdir()?;
        let source = root.path().join("Zed");
        let destination = root.path().join("Zed Math");
        fs::create_dir(&destination)?;
        let import = ZedImport::new(&destination);
        assert!(!import.available()?);
        fs::create_dir(&source)?;
        let settings = b"// preserve this comment\r\n{\"ui_font_size\": 15}\r\n";
        let keymap =
            b"// custom binding\r\n[{\"bindings\":{\"ctrl-alt-m\":\"markdown::OpenPreview\"}}]";
        fs::write(source.join("settings.json"), settings)?;
        fs::write(source.join("keymap.json"), keymap)?;
        fs::write(source.join("global_settings.json"), "{}")?;
        assert!(import.available()?);
        for (name, result) in import.import() {
            assert_eq!(result?, FileStatus::Imported);
            assert_eq!(
                fs::read(source.join(name))?,
                fs::read(destination.join(name))?
            );
        }
        assert_eq!(fs::read_dir(&destination)?.count(), 2);

        fs::write(destination.join("keymap.json"), "[]")?;
        fs::write(source.join("settings.json"), "{}")?;
        assert_eq!(fs::read(source.join("keymap.json"))?, keymap);
        assert_eq!(fs::read(destination.join("settings.json"))?, settings);
        for (_, result) in import.import() {
            assert_eq!(result?, FileStatus::AlreadyExists);
        }
        assert_eq!(fs::read(destination.join("keymap.json"))?, b"[]");
        Ok(())
    }

    #[test]
    fn missing_source_and_locked_file_can_be_retried_individually() -> io::Result<()> {
        let root = tempdir()?;
        let destination = root.path().join("config");
        fs::create_dir(&destination)?;
        let import = ZedImport::new(&destination);
        fs::create_dir(&import.source)?;
        let settings = import.source.join("settings.json");
        fs::write(&settings, "{}")?;
        let lock = File::options().read(true).share_mode(0).open(&settings)?;
        let [(_, first), (_, second)] = import.import();
        assert!(first.is_err());
        assert_eq!(second?, FileStatus::Missing);
        assert_eq!(fs::read_dir(&destination)?.count(), 0);
        fs::write(import.source.join("keymap.json"), "[]")?;
        let [(_, first), (_, second)] = import.import();
        assert!(first.is_err());
        assert_eq!(second?, FileStatus::Imported);
        drop(lock);
        let [(_, first), (_, second)] = import.import();
        assert_eq!(first?, FileStatus::Imported);
        assert_eq!(second?, FileStatus::AlreadyExists);
        Ok(())
    }

    #[test]
    fn failed_destination_write_leaves_the_source_intact() -> io::Result<()> {
        let root = tempdir()?;
        let destination = root.path().join("config");
        let import = ZedImport::new(&destination);
        fs::create_dir(&import.source)?;
        let keymap = import.source.join("keymap.json");
        fs::write(&keymap, "[]")?;
        let [(_, first), (_, second)] = import.import();
        assert_eq!(first?, FileStatus::Missing);
        assert!(second.is_err());
        assert_eq!(fs::read(keymap)?, b"[]");

        fs::create_dir(&destination)?;
        let [(_, first), (_, second)] = import.import();
        assert_eq!(first?, FileStatus::Missing);
        assert_eq!(second?, FileStatus::Imported);
        assert_eq!(fs::read(destination.join("keymap.json"))?, b"[]");
        Ok(())
    }

    #[test]
    fn concurrent_import_never_replaces_a_destination() -> io::Result<()> {
        let root = tempdir()?;
        let destination = root.path().join("config");
        fs::create_dir(&destination)?;
        let import = ZedImport::new(&destination);
        fs::create_dir(&import.source)?;
        fs::write(import.source.join("settings.json"), "{}")?;
        let [first, second] = std::thread::scope(|scope| {
            let task = scope.spawn(|| import.copy("settings.json"));
            let first = import.copy("settings.json");
            let second = task
                .join()
                .map_err(|_| io::Error::other("import thread panicked"))?;
            io::Result::Ok([first?, second?])
        })?;
        assert!(matches!(
            (first, second),
            (FileStatus::Imported, FileStatus::AlreadyExists)
                | (FileStatus::AlreadyExists, FileStatus::Imported)
        ));
        assert_eq!(fs::read(destination.join("settings.json"))?, b"{}");
        assert_eq!(fs::read_dir(&destination)?.count(), 1);
        Ok(())
    }
}

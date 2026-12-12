use super::{APP_NAME, SanitizedPath, WINDOWS_PROFILE};
use std::{
    io,
    path::{Path, PathBuf, absolute},
};

pub(super) fn validate(directory: &Path) -> io::Result<PathBuf> {
    let roaming = dirs::config_dir().ok_or_else(|| io::Error::other("Missing RoamingAppData"))?;
    let local = dirs::data_local_dir().ok_or_else(|| io::Error::other("Missing LocalAppData"))?;
    validate_against(directory, [&roaming, &local])
}

fn validate_against(directory: &Path, parents: [&Path; 2]) -> io::Result<PathBuf> {
    let directory = absolute(SanitizedPath::new(directory).as_path())?;
    let resolved = resolve_existing_ancestor(&directory)?;
    let fold = |path: &Path| {
        PathBuf::from(
            SanitizedPath::new(path)
                .as_path()
                .as_os_str()
                .to_ascii_lowercase(),
        )
    };
    let mut reserved = Vec::new();
    for parent in parents {
        for profile in [APP_NAME, WINDOWS_PROFILE] {
            let root = parent.join(profile);
            reserved.push(fold(&root));
            reserved.push(fold(&resolve_existing_ancestor(&root)?));
        }
    }

    let check = |path: &Path| {
        let path = fold(path);
        if parents.iter().any(|parent| path == fold(parent))
            || reserved.iter().any(|root| path.starts_with(root))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Choose a separate directory outside the Zed and Zed Math profiles.",
            ));
        }
        Ok(())
    };
    check(&directory)?;
    check(&resolved)?;

    // A portable profile may itself be separate but have junctions for the
    // import source or the directories initialized at startup.
    if resolved.try_exists()? {
        for name in [
            APP_NAME,
            "config",
            "db",
            "logs",
            "extensions",
            "languages",
            "debug_adapters",
            "hang_traces",
        ] {
            let child = resolved.join(name);
            if child.try_exists()? {
                check(&child.canonicalize()?)?;
            }
        }
    }
    Ok(resolved)
}

// Validate before create_dir_all so that a missing descendant below a
// junction never creates even an empty folder inside an existing profile.
fn resolve_existing_ancestor(path: &Path) -> io::Result<PathBuf> {
    let mut missing = Vec::new();
    for ancestor in path.ancestors() {
        match ancestor.canonicalize() {
            Ok(canonical) => {
                let mut result = SanitizedPath::new(&canonical).to_path_buf();
                result.extend(missing.into_iter().rev());
                return Ok(result);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(name) = ancestor.file_name() else {
                    return Err(error);
                };
                if name.to_string_lossy().ends_with(['.', ' ']) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Directory names cannot end with a dot or space.",
                    ));
                }
                missing.push(name);
            }
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("Cannot resolve the profile directory."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_reserved_profiles_before_creating_subdirectories() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("zed-profiles-{}", std::process::id()));
        let roaming = root.join("Roaming");
        let local = root.join("Local");
        let parents = [roaming.as_path(), local.as_path()];
        for parent in parents {
            for name in ["Zed", "zED", "Zed Math", "ZED MATH"] {
                let profile = parent.join(name);
                assert!(validate_against(&profile, parents).is_err());
                assert!(validate_against(&profile.join("nested"), parents).is_err());
            }
            validate_against(&parent.join("Zed Math Test"), parents)?;
        }
        assert!(!root.try_exists()?);
        Ok(())
    }
}

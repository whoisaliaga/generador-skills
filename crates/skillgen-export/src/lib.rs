//! Writes a skill as a Pi `<root>/<name>/SKILL.md`.
use skillgen_core::Skill;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum ExportError {
    AlreadyExists(PathBuf),
    Io(std::io::Error),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::AlreadyExists(p) => write!(f, "{} already exists", p.display()),
            ExportError::Io(e) => write!(f, "io error: {e}"),
        }
    }
}

impl std::error::Error for ExportError {}

pub fn export(skill: &Skill, root: &Path, overwrite: bool) -> Result<PathBuf, ExportError> {
    let path = root.join(&skill.name).join("SKILL.md");
    if path.exists() && !overwrite {
        return Err(ExportError::AlreadyExists(path));
    }
    std::fs::create_dir_all(path.parent().expect("path has a parent")).map_err(ExportError::Io)?;
    std::fs::write(&path, skill.render()).map_err(ExportError::Io)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill() -> Skill {
        Skill::new("rust-cli", "Build Rust CLIs", "# Body").unwrap()
    }

    #[test]
    fn writes_skill_md_in_named_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = export(&skill(), dir.path(), false).unwrap();
        assert_eq!(path, dir.path().join("rust-cli").join("SKILL.md"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), skill().render());
    }

    #[test]
    fn refuses_to_overwrite_and_leaves_file_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = export(&skill(), dir.path(), false).unwrap();
        let other = Skill::new("rust-cli", "Other", "changed").unwrap();
        let err = export(&other, dir.path(), false).unwrap_err();
        assert!(matches!(err, ExportError::AlreadyExists(ref p) if *p == path));
        assert_eq!(std::fs::read_to_string(path).unwrap(), skill().render());
    }

    #[test]
    fn overwrites_when_allowed() {
        let dir = tempfile::tempdir().unwrap();
        export(&skill(), dir.path(), false).unwrap();
        let other = Skill::new("rust-cli", "Other", "changed").unwrap();
        let path = export(&other, dir.path(), true).unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), other.render());
    }
}

//! Writes a skill as a Pi `<root>/<name>/SKILL.md`.
use skillgen_core::Skill;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum ExportError {
    AlreadyExists(PathBuf),
    Parse(PathBuf, String),
    Io(std::io::Error),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::AlreadyExists(p) => write!(f, "{} already exists", p.display()),
            ExportError::Parse(p, why) => write!(f, "{}: {why}", p.display()),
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

/// Paths of every `<root>/<name>/SKILL.md`, sorted by folder name. A missing root is empty.
pub fn list_skills(root: &Path) -> Result<Vec<PathBuf>, ExportError> {
    let entries = match std::fs::read_dir(root) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(ExportError::Io(e)),
    };
    let mut found = Vec::new();
    for entry in entries {
        let file = entry.map_err(ExportError::Io)?.path().join("SKILL.md");
        if file.is_file() {
            found.push(file);
        }
    }
    found.sort();
    Ok(found)
}

/// Read a SKILL.md, returning the parsed skill and the raw text.
pub fn load_skill(path: &Path) -> Result<(Skill, String), ExportError> {
    let raw = std::fs::read_to_string(path).map_err(ExportError::Io)?;
    let skill =
        Skill::parse(&raw).map_err(|e| ExportError::Parse(path.to_path_buf(), e.to_string()))?;
    Ok((skill, raw))
}

/// Replace a file's contents atomically (temp file in the same folder, then rename).
pub fn save_text(path: &Path, text: &str) -> Result<(), ExportError> {
    let tmp = path.with_extension("md.tmp");
    std::fs::write(&tmp, text).map_err(ExportError::Io)?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        ExportError::Io(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_folders_with_a_skill_md_sorted() {
        let d = tempfile::tempdir().unwrap();
        for n in ["zeta", "alpha"] {
            std::fs::create_dir_all(d.path().join(n)).unwrap();
            std::fs::write(d.path().join(n).join("SKILL.md"), "x").unwrap();
        }
        std::fs::create_dir_all(d.path().join("empty")).unwrap();
        std::fs::write(d.path().join("stray.md"), "x").unwrap();
        let got = list_skills(d.path()).unwrap();
        assert_eq!(
            got,
            vec![
                d.path().join("alpha/SKILL.md"),
                d.path().join("zeta/SKILL.md")
            ]
        );
        assert_eq!(
            list_skills(&d.path().join("nope")).unwrap(),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn load_returns_skill_and_raw_text_or_a_parse_error_naming_the_file() {
        let d = tempfile::tempdir().unwrap();
        let s = Skill::new("a", "desc", "body").unwrap();
        let ok = export(&s, d.path(), false).unwrap();
        let (loaded, raw) = load_skill(&ok).unwrap();
        assert_eq!((loaded, raw), (s.clone(), s.render()));
        let bad = d.path().join("bad.md");
        std::fs::write(&bad, "no frontmatter").unwrap();
        assert!(matches!(load_skill(&bad), Err(ExportError::Parse(p, _)) if p == bad));
    }

    #[test]
    fn save_text_replaces_content_and_leaves_no_temp_file() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("SKILL.md");
        std::fs::write(&f, "old").unwrap();
        save_text(&f, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
    }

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

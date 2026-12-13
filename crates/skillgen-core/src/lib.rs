//! Core model for a Pi skill.

pub mod lint;
pub use lint::{estimate_tokens, lint, LintFinding, Severity};

/// Frontmatter metadata written by `Skill::render_with` (Gentle Pi style guide, S9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    pub license: String,
    pub author: String,
    pub version: String,
}

impl Default for Meta {
    fn default() -> Self {
        Self {
            license: "Apache-2.0".into(),
            author: "skillgen".into(),
            version: "1.0".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillError {
    InvalidName(String),
    EmptyDescription,
    Malformed(String),
}

impl std::fmt::Display for SkillError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SkillError::InvalidName(n) => write!(
                f,
                "invalid skill name '{n}': use 1-64 lowercase letters, digits and single hyphens"
            ),
            SkillError::EmptyDescription => write!(f, "description must not be empty"),
            SkillError::Malformed(why) => write!(f, "malformed SKILL.md: {why}"),
        }
    }
}

impl std::error::Error for SkillError {}

pub fn validate_name(name: &str) -> Result<(), SkillError> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err(SkillError::InvalidName(name.to_string()))
    }
}

impl Skill {
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        body: impl Into<String>,
    ) -> Result<Self, SkillError> {
        let name = name.into();
        let description = description.into();
        validate_name(&name)?;
        if description.trim().is_empty() {
            return Err(SkillError::EmptyDescription);
        }
        Ok(Self {
            name,
            description: description.trim().to_string(),
            body: body.into(),
        })
    }

    /// Parse a SKILL.md: YAML frontmatter with `name` and `description`, then the body.
    /// Other frontmatter keys are ignored here; use `splice_body` to edit without losing them.
    pub fn parse(text: &str) -> Result<Self, SkillError> {
        let (front, body) = split_frontmatter(text)?;
        let (mut name, mut description) = (None, None);
        for line in front.lines() {
            if let Some(v) = line.strip_prefix("name:") {
                name = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("description:") {
                description = Some(unquote(v.trim()));
            }
        }
        let name = name.ok_or_else(|| SkillError::Malformed("frontmatter has no `name`".into()))?;
        Skill::new(name, description.unwrap_or_default(), body.trim())
    }

    /// Render as a Pi SKILL.md in the Gentle style with the default `Meta`.
    pub fn render(&self) -> String {
        self.render_with(&Meta::default())
    }

    /// Render as a Pi SKILL.md: Gentle-style frontmatter (`name`, one-line quoted `description`,
    /// `license`, `metadata.author`, quoted `metadata.version`) + markdown body.
    pub fn render_with(&self, meta: &Meta) -> String {
        let desc = self.description.replace('\n', " ").replace('"', "\\\"");
        format!(
            "---\nname: {}\ndescription: \"{}\"\nlicense: {}\nmetadata:\n  author: {}\n  version: {}\n---\n\n{}\n",
            self.name,
            desc,
            yaml_scalar(&meta.license),
            yaml_scalar(&meta.author),
            yaml_quoted(&meta.version),
            self.body.trim()
        )
    }
}

/// Replace only the body of a SKILL.md, keeping the original frontmatter byte for byte.
pub fn splice_body(text: &str, new_body: &str) -> Result<String, SkillError> {
    let normalized = text.replace("\r\n", "\n");
    let (front, _) = split_frontmatter(&normalized)?;
    Ok(format!("---\n{front}\n---\n\n{}\n", new_body.trim()))
}

/// Returns (frontmatter without the fences, body after the closing fence).
fn split_frontmatter(text: &str) -> Result<(String, String), SkillError> {
    let t = text.replace("\r\n", "\n");
    let rest = t
        .strip_prefix("---\n")
        .ok_or_else(|| SkillError::Malformed("must start with `---`".into()))?;
    let end = rest
        .find("\n---\n")
        .map(|i| (i, i + 5))
        .or_else(|| rest.strip_suffix("\n---").map(|r| (r.len(), rest.len())))
        .ok_or_else(|| SkillError::Malformed("frontmatter is not closed with `---`".into()))?;
    Ok((rest[..end.0].to_string(), rest[end.1..].to_string()))
}

/// A YAML-safe single-line scalar: plain when obviously safe, otherwise double-quoted.
fn yaml_scalar(v: &str) -> String {
    let v = v.replace(['\n', '\r'], " ");
    let safe = !v.is_empty()
        && v.trim() == v
        && v.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || " .-_/+()@,".contains(c));
    if safe {
        v
    } else {
        yaml_quoted(&v)
    }
}

fn yaml_quoted(v: &str) -> String {
    let v = v
        .replace(['\n', '\r'], " ")
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!("\"{v}\"")
}

fn unquote(v: &str) -> String {
    match v.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
        Some(inner) => inner.replace("\\\"", "\""),
        None => v.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_roundtrips_render() {
        let s = Skill::new("rust-cli", "Say \"hi\" now", "# T\n\nBody line.").unwrap();
        assert_eq!(Skill::parse(&s.render()).unwrap(), s);
    }

    #[test]
    fn parse_accepts_unquoted_description_extra_keys_and_crlf() {
        let t =
            "---\r\nname: a\r\nlicense: MIT\r\ndescription: Plain text here\r\n---\r\n\r\nBody\r\n";
        let s = Skill::parse(t).unwrap();
        assert_eq!(
            (s.name.as_str(), s.description.as_str(), s.body.as_str()),
            ("a", "Plain text here", "Body")
        );
    }

    #[test]
    fn parse_rejects_malformed_documents() {
        assert!(matches!(
            Skill::parse("# no frontmatter"),
            Err(SkillError::Malformed(_))
        ));
        assert!(matches!(
            Skill::parse("---\nname: a\n"),
            Err(SkillError::Malformed(_))
        ));
        assert!(matches!(
            Skill::parse("---\ndescription: d\n---\nb"),
            Err(SkillError::Malformed(_))
        ));
        assert!(matches!(
            Skill::parse("---\nname: a\n---\nb"),
            Err(SkillError::EmptyDescription)
        ));
        assert!(matches!(
            Skill::parse("---\nname: Bad Name\ndescription: d\n---\nb"),
            Err(SkillError::InvalidName(_))
        ));
    }

    #[test]
    fn splice_body_keeps_frontmatter_untouched() {
        let t = "---\nname: a\nlicense: MIT\ndescription: >-\n  folded text\n---\n\nOld body\n";
        let out = splice_body(t, "New body").unwrap();
        assert_eq!(
            out,
            "---\nname: a\nlicense: MIT\ndescription: >-\n  folded text\n---\n\nNew body\n"
        );
        assert!(matches!(
            splice_body("no frontmatter", "x"),
            Err(SkillError::Malformed(_))
        ));
    }

    // S9 intentionally changed the rendered format: license + metadata are now always written.
    #[test]
    fn renders_frontmatter_and_body() {
        let s = Skill::new("rust-cli", "Build Rust CLIs", "# Rust CLI\n\nUse clap.").unwrap();
        assert_eq!(
            s.render(),
            "---\nname: rust-cli\ndescription: \"Build Rust CLIs\"\nlicense: Apache-2.0\nmetadata:\n  author: skillgen\n  version: \"1.0\"\n---\n\n# Rust CLI\n\nUse clap.\n"
        );
    }

    #[test]
    fn render_with_uses_given_meta_and_quotes_unsafe_values() {
        let s = Skill::new("a", "d", "b").unwrap();
        let meta = Meta {
            license: "MIT".into(),
            author: "Jane: \"JD\" Doe".into(),
            version: "2.1".into(),
        };
        assert_eq!(
            s.render_with(&meta),
            "---\nname: a\ndescription: \"d\"\nlicense: MIT\nmetadata:\n  author: \"Jane: \\\"JD\\\" Doe\"\n  version: \"2.1\"\n---\n\nb\n"
        );
        assert_eq!(Skill::parse(&s.render_with(&meta)).unwrap(), s);
    }

    #[test]
    fn rendered_gentle_skill_passes_lint() {
        let body = "## Activation Contract\n\na\n\n## Hard Rules\n\nb\n\n## Decision Gates\n\nc\n\n## Execution Steps\n\nd\n\n## Output Contract\n\ne\n\n## References\n\nf";
        let s = Skill::new("rust-cli", "Trigger: rust cli. Builds CLIs.", body).unwrap();
        assert_eq!(lint(&s.render(), Some("rust-cli")), vec![]);
    }

    #[test]
    fn rejects_invalid_names() {
        for bad in [
            "",
            "Rust",
            "a--b",
            "-a",
            "a-",
            "a b",
            "a_b",
            &"x".repeat(65),
        ] {
            assert_eq!(
                validate_name(bad),
                Err(SkillError::InvalidName(bad.to_string())),
                "{bad}"
            );
        }
    }

    #[test]
    fn accepts_valid_names() {
        for good in ["a", "rust-cli", "x1-y2", &"x".repeat(64)] {
            assert!(validate_name(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn rejects_blank_description() {
        assert_eq!(
            Skill::new("a", "  \n", "b"),
            Err(SkillError::EmptyDescription)
        );
    }

    #[test]
    fn description_quotes_and_newlines_stay_single_line_yaml() {
        let s = Skill::new("a", "say \"hi\"\nnow", "b").unwrap();
        assert!(s.render().contains("description: \"say \\\"hi\\\" now\"\n"));
    }
}

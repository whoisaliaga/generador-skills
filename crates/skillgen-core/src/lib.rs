//! Core model for a Pi skill.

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
}

impl std::fmt::Display for SkillError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SkillError::InvalidName(n) => write!(
                f,
                "invalid skill name '{n}': use 1-64 lowercase letters, digits and single hyphens"
            ),
            SkillError::EmptyDescription => write!(f, "description must not be empty"),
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
        Ok(Self { name, description: description.trim().to_string(), body: body.into() })
    }

    /// Render as a Pi SKILL.md: YAML frontmatter + markdown body.
    pub fn render(&self) -> String {
        let desc = self.description.replace('\n', " ").replace('"', "\\\"");
        format!(
            "---\nname: {}\ndescription: \"{}\"\n---\n\n{}\n",
            self.name,
            desc,
            self.body.trim()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_frontmatter_and_body() {
        let s = Skill::new("rust-cli", "Build Rust CLIs", "# Rust CLI\n\nUse clap.").unwrap();
        assert_eq!(
            s.render(),
            "---\nname: rust-cli\ndescription: \"Build Rust CLIs\"\n---\n\n# Rust CLI\n\nUse clap.\n"
        );
    }

    #[test]
    fn rejects_invalid_names() {
        for bad in ["", "Rust", "a--b", "-a", "a-", "a b", "a_b", &"x".repeat(65)] {
            assert_eq!(validate_name(bad), Err(SkillError::InvalidName(bad.to_string())), "{bad}");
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
        assert_eq!(Skill::new("a", "  \n", "b"), Err(SkillError::EmptyDescription));
    }

    #[test]
    fn description_quotes_and_newlines_stay_single_line_yaml() {
        let s = Skill::new("a", "say \"hi\"\nnow", "b").unwrap();
        assert!(s.render().contains("description: \"say \\\"hi\\\" now\"\n"));
    }
}

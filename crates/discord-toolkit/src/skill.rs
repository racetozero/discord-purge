//! `discord skill`: the agent skill, so an agent can learn the command from
//! the command itself.
//!
//! The skill lives in `.agents/skills/discord/SKILL.md`, where skill
//! installers find it. `cargo publish` packages only files inside the crate,
//! so `crates/discord-toolkit/skills/discord.md` holds a copy; a test keeps them
//! equal.

use std::path::PathBuf;

use anyhow::Context;
use serde_json::json;

use crate::output::Out;

pub const SKILL: &str = include_str!("../skills/discord.md");

pub fn run(out: &Out, install: Option<PathBuf>) -> anyhow::Result<()> {
    if let Some(dir) = install {
        let folder = dir.join("discord");
        std::fs::create_dir_all(&folder).with_context(|| {
            format!(
                "Cannot create {}. Give a folder you can write to.",
                folder.display()
            )
        })?;
        let path = folder.join("SKILL.md");
        std::fs::write(&path, SKILL).with_context(|| {
            format!(
                "Cannot write {}. Give a folder you can write to.",
                path.display()
            )
        })?;
        return out.item(json!({ "installed": path }), |_| {
            format!("Installed the discord skill at {}", path.display())
        });
    }
    if out.agent {
        return out.item(json!({ "name": "discord", "skill": SKILL }), |_| {
            String::new()
        });
    }
    // Plain Markdown, so `discord skill > SKILL.md` works.
    crate::output::print_line(SKILL.trim_end());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::SKILL;

    /// The embedded copy equals `.agents/skills/discord/SKILL.md`.
    #[test]
    fn embedded_skill_matches_the_agents_skill() {
        let source = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../.agents/skills/discord/SKILL.md"
        ))
        .unwrap();
        assert!(
            source == SKILL,
            "crates/discord-toolkit/skills/discord.md differs from .agents/skills/discord/SKILL.md; copy the second over the first"
        );
        let description = SKILL
            .lines()
            .find_map(|line| line.strip_prefix("description: "))
            .unwrap_or_default();
        assert!(SKILL.starts_with("---\nname: discord\n"));
        // YAML reads `: ` inside a plain value as a mapping.
        assert!(!description.is_empty() && !description.contains(": "));
    }
}

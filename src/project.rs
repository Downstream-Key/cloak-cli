//! `cloak.toml`, which links a folder to a workspace. Nothing in it is private.

use std::fmt;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::ui::Style;

pub const FILE: &str = "cloak.toml";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    #[default]
    #[value(alias = "dev")]
    Development,
    #[value(alias = "stg")]
    Staging,
    #[value(alias = "prod")]
    Production,
}

impl Environment {
    /// Production is red, so nobody picks or changes it without noticing.
    pub fn style(self) -> Style {
        match self {
            Self::Development => Style::Green,
            Self::Staging => Style::Amber,
            Self::Production => Style::Red,
        }
    }

    /// As the website writes it.
    pub fn title(self) -> String {
        format!("{self:?}")
    }
}

impl fmt::Display for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Development => "development",
            Self::Staging => "staging",
            Self::Production => "production",
        })
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub workspace: String,
    #[serde(default)]
    pub environment: Environment,
}

impl Project {
    /// From the nearest `cloak.toml`, here or in a folder above.
    pub fn find(from: &Path) -> Result<Self> {
        for folder in from.ancestors() {
            let path = folder.join(FILE);
            if !path.is_file() {
                continue;
            }
            let text = fs::read_to_string(&path)
                .with_context(|| format!("Could not read {}", path.display()))?;
            let project: Self =
                toml::from_str(&text).with_context(|| format!("{} is invalid", path.display()))?;
            // It becomes part of an address, so it can't be just anything.
            if !is_id(&project.workspace) {
                bail!(
                    "{} is invalid: `workspace` is not a workspace id",
                    path.display()
                );
            }
            return Ok(project);
        }
        bail!("This folder is not linked to a workspace. Run `cloak setup`.")
    }

    pub fn save(&self, folder: &Path) -> Result<()> {
        let text = format!(
            "# Links this folder to a Cloak workspace. Contains nothing private.\n{}",
            toml::to_string(self)?
        );
        fs::write(folder.join(FILE), text).with_context(|| format!("Could not write {FILE}"))
    }
}

/// Which values a command is about: those of an environment, which everyone shares, or a
/// person's own. Programs get those instead of, or on top of, the ones in development.
pub struct Place {
    pub project: Project,
    pub own: bool,
}

impl Place {
    /// As it is in an address.
    pub fn name(&self) -> String {
        if self.own {
            "mine".into()
        } else {
            self.project.environment.to_string()
        }
    }
}

pub fn is_id(text: &str) -> bool {
    text.len() == 36 && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "01a29e6d-76a4-7044-83da-7da3e849b596";

    fn folder(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("cloak-{name}-{}", std::process::id()));
        fs::create_dir_all(path.join("a/b")).unwrap();
        path
    }

    #[test]
    fn found_from_a_folder_inside() {
        let root = folder("inside");
        let project = Project {
            workspace: ID.into(),
            environment: Environment::Staging,
        };
        project.save(&root).unwrap();
        assert_eq!(Project::find(&root.join("a/b")).unwrap(), project);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn starts_on_development() {
        let project: Project = toml::from_str(&format!("workspace = '{ID}'")).unwrap();
        assert_eq!(project.environment, Environment::Development);
    }

    #[test]
    fn an_id_cannot_lead_somewhere_else() {
        let root = folder("id");
        for id in ["", "../../me", "01a29e6d/../../../../computers/current/"] {
            fs::write(root.join(FILE), format!("workspace = '{id}'")).unwrap();
            assert!(Project::find(&root).is_err(), "{id}");
        }
        fs::remove_dir_all(root).unwrap();
    }
}

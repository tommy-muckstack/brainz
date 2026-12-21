use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Pin {
    pub id: String,
    pub name: String,
    pub color: usize,
    pub target: Option<PathBuf>,
}

impl Pin {
    pub fn rgb(&self) -> u32 {
        ui::BRAINZ_TAB_COLORS
            .get(self.color)
            .map_or(0x9aa5b1, |(_, color)| *color)
    }
}

#[derive(Default)]
pub struct Projects {
    file: Option<PathBuf>,
    pub pins: Vec<Pin>,
    pub selected: Option<String>,
    pub editing: bool,
}

impl Projects {
    pub fn load(data: &Path, brain: Option<&Path>) -> Result<Self> {
        let Some(brain) = brain else {
            return Ok(Self::default());
        };
        let root = brain.canonicalize()?;
        let key = Sha256::digest(root.as_os_str().as_encoded_bytes());
        let file = data.join(format!("{key:x}.json"));
        let pins = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::examples(),
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            file: Some(file),
            pins,
            ..Default::default()
        })
    }

    pub fn examples() -> Vec<Pin> {
        [
            ("growth", "Growth", 2),
            ("global-agent", "Global Agent", 3),
            ("brainz", "Brainz", 0),
        ]
        .into_iter()
        .map(|(id, name, color)| Pin {
            id: id.into(),
            name: name.into(),
            color,
            target: None,
        })
        .collect()
    }

    // A bridge must provision its inbox under this Brain's key. Local Codex
    // tasks never share a queue with an external connector.
    pub fn route(&self, root: PathBuf) -> (PathBuf, crate::dot_work::Mode) {
        if let Some(key) = self.file.as_ref().and_then(|path| path.file_stem()) {
            let paired = root.join("workspaces").join(key);
            if paired.join("inbox.json").exists() {
                return (paired, crate::dot_work::Mode::Bridge);
            }
        }
        let key = self
            .file
            .as_ref()
            .and_then(|path| path.file_stem())
            .unwrap_or_else(|| std::ffi::OsStr::new("unassigned"));
        (root.join("codex").join(key), crate::dot_work::Mode::Codex)
    }

    pub(crate) fn recent_path(&self) -> Option<PathBuf> {
        let file = self.file.as_ref()?;
        Some(
            file.parent()?
                .parent()?
                .join("recent-context")
                .join(file.file_stem()?)
                .join("state.json"),
        )
    }

    pub(crate) fn layout_context(&self) -> Option<Vec<u8>> {
        let pin = self.selected_pin()?;
        let file = self.file.as_ref()?;
        let key = file.file_stem()?.to_str()?;
        let directory = file.parent()?.parent()?.join("desktop-layouts");
        serde_json::to_vec(&serde_json::json!({
            "directory": directory,
            "brain": key,
            "projectID": pin.id,
            "name": pin.name
        }))
        .ok()
    }

    pub fn selected_pin(&self) -> Option<&Pin> {
        self.pins
            .iter()
            .find(|pin| Some(&pin.id) == self.selected.as_ref())
    }

    pub fn includes(&self, id: Option<&str>) -> bool {
        self.selected
            .as_deref()
            .is_none_or(|active| Some(active) == id)
    }

    pub fn matches(&self, text: &str) -> bool {
        self.selected.as_ref().is_some_and(|id| {
            text.split_whitespace()
                .any(|token| token.strip_prefix('#') == Some(id.as_str()))
        })
    }

    pub fn suggest_project(
        &self,
        title: &str,
        invite_notes: Option<&str>,
        evidence: &[(PathBuf, String)],
    ) -> Option<String> {
        // A label must stand alone. "Growth" inside "Career growth" isn't a project.
        let mut matches = self.pins.iter().filter(|pin| {
            let tagged = |text: &str| {
                text.split_whitespace().any(|word| {
                    word.trim_end_matches([',', '.', ';'])
                        .strip_prefix('#')
                        .is_some_and(|tag| tag.eq_ignore_ascii_case(&pin.id))
                })
            };
            tagged(title)
                || invite_notes.is_some_and(tagged)
                || title
                    .split(['[', ']', ':', '|', '·', '–', '—'])
                    .any(|part| part.trim().eq_ignore_ascii_case(&pin.name))
                || evidence
                    .iter()
                    .any(|(path, text)| pin.target.as_ref() == Some(path) || tagged(text))
        });
        let first = matches.next()?;
        matches.next().is_none().then(|| first.id.clone())
    }

    pub fn edit(&mut self, change: Change) -> Result<()> {
        let file = self
            .file
            .as_ref()
            .context("Open a Brain to save projects.")?;
        let mut pins = self.pins.clone();
        let mut selected = self.selected.clone();
        if let Change::Pin(target) = change {
            ensure!(pins.len() < 8, "Unpin a project first.");
            ensure!(
                !pins.iter().any(|pin| pin.target.as_ref() == Some(&target)),
                "This file already has a project."
            );
            let id = Uuid::new_v4().to_string();
            let name = target
                .file_stem()
                .context("Choose a named note or canvas.")?
                .to_string_lossy()
                .chars()
                .take(22)
                .collect();
            selected = Some(id.clone());
            pins.push(Pin {
                id,
                name,
                color: pins.len() % ui::BRAINZ_TAB_COLORS.len(),
                target: Some(target),
            });
        } else {
            let index = pins
                .iter()
                .position(|pin| Some(&pin.id) == selected.as_ref())
                .context("Select a project first.")?;
            let pin = pins.get_mut(index).context("Project unavailable")?;
            match change {
                Change::Target(target) => pin.target = Some(target),
                Change::Color => {
                    pin.color = pin.color.wrapping_add(1) % ui::BRAINZ_TAB_COLORS.len()
                }
                Change::First => {
                    let project = pins.remove(index);
                    pins.insert(0, project);
                }
                Change::Remove => {
                    pins.remove(index);
                    selected = None;
                }
                Change::Pin(_) => return Ok(()),
            }
        }
        let directory = file.parent().context("Missing settings folder")?;
        fs::create_dir_all(directory)?;
        let pending = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(pending.as_file(), &pins)?;
        pending.persist(file)?;
        self.pins = pins;
        self.selected = selected;
        Ok(())
    }
}

pub enum Change {
    Pin(PathBuf),
    Target(PathBuf),
    Color,
    First,
    Remove,
}

pub fn checked_target(brain: &Path, relative: &Path) -> Result<PathBuf> {
    ensure!(
        relative
            .components()
            .all(|part| matches!(part, Component::Normal(_))),
        "Choose a file inside this Brain."
    );
    let root = brain.canonicalize()?;
    let file = root.join(relative).canonicalize()?;
    ensure!(
        file.starts_with(root)
            && file.is_file()
            && matches!(
                file.extension().and_then(|extension| extension.to_str()),
                Some("md" | "brainzboard")
            ),
        "Choose a Markdown note or canvas inside this Brain."
    );
    Ok(file)
}

pub fn note_text(brain: &Path, relative: &Path) -> Result<String> {
    use std::io::Read as _;
    let path = checked_target(brain, relative)?;
    ensure!(
        path.extension().is_some_and(|ext| ext == "md"),
        "Save a Markdown note first."
    );
    let mut text = String::new();
    fs::File::open(path)?
        .take(12_001)
        .read_to_string(&mut text)?;
    ensure!(
        !text.trim().is_empty() && text.len() <= 12_000,
        "Choose a nonempty note under 12 KB."
    );
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_layouts_use_the_canonical_pin_key_and_stable_id() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let data = temp.path().join("avatar-projects");
        let context = |root: &Path| -> Result<Vec<u8>> {
            fs::create_dir_all(root)?;
            let mut projects = Projects::load(&data, Some(root))?;
            projects.selected = Some("growth".into());
            let initial = projects.layout_context().context("missing layout scope")?;
            projects.edit(Change::Color)?;
            projects.edit(Change::First)?;
            assert_eq!(projects.layout_context(), Some(initial.clone()));
            projects.edit(Change::Remove)?;
            assert!(projects.layout_context().is_none());
            Ok(initial)
        };
        assert_ne!(
            context(&temp.path().join("one"))?,
            context(&temp.path().join("two"))?
        );
        Ok(())
    }

    #[test]
    fn meeting_projects_require_a_single_explicit_match() {
        let mut projects = Projects {
            pins: Projects::examples(),
            ..Default::default()
        };
        let matched = |title, notes| projects.suggest_project(title, notes, &[]);
        assert_eq!(matched("[Growth] Review", None).as_deref(), Some("growth"));
        assert_eq!(
            matched("Team #global-agent", None).as_deref(),
            Some("global-agent")
        );
        assert_eq!(matched("Team", Some("#brainz")).as_deref(), Some("brainz"));
        assert_eq!(matched("Career growth", None), None);
        assert_eq!(matched("Review #growth-team", None), None);
        assert_eq!(matched("Growth: Review", Some("#brainz")), None);
        let target = PathBuf::from("Weekly.md");
        projects.pins.first_mut().expect("Growth").target = Some(target.clone());
        let evidence = [(target, String::new())];
        assert_eq!(
            projects
                .suggest_project("Weekly", None, &evidence)
                .as_deref(),
            Some("growth")
        );
        assert_eq!(
            projects.suggest_project("[Brainz] Weekly", None, &evidence),
            None
        );
    }

    #[test]
    fn pins_and_scoped_targets_survive_one_brain_only() -> Result<()> {
        let storage = tempfile::tempdir()?;
        let brain = tempfile::tempdir()?;
        let other = tempfile::tempdir()?;
        let mut projects = Projects::load(storage.path(), Some(brain.path()))?;
        let root = storage.path().join("dot-work");
        let paired = root
            .join("workspaces")
            .join(projects.file.as_ref().unwrap().file_stem().unwrap());
        fs::create_dir_all(&paired)?;
        fs::write(paired.join("inbox.json"), "{}")?;
        assert_eq!(projects.route(root.clone()).0, paired);
        let other_route = Projects::load(storage.path(), Some(other.path()))?.route(root.clone());
        assert_eq!(other_route.1, crate::dot_work::Mode::Codex);
        assert!(other_route.0.starts_with(root.join("codex")));
        projects.selected = Some("brainz".into());
        projects.edit(Change::First)?;
        projects.edit(Change::Color)?;
        fs::write(brain.path().join("Agenda.md"), "Sample")?;
        projects.edit(Change::Target("Agenda.md".into()))?;
        assert_eq!(note_text(brain.path(), Path::new("Agenda.md"))?, "Sample");
        assert!(checked_target(brain.path(), Path::new("../Agenda.md")).is_err());
        #[cfg(unix)]
        {
            fs::write(other.path().join("Elsewhere.md"), "Other")?;
            std::os::unix::fs::symlink(
                other.path().join("Elsewhere.md"),
                brain.path().join("Alias.md"),
            )?;
            assert!(checked_target(brain.path(), Path::new("Alias.md")).is_err());
        }
        assert_eq!(
            Projects::load(storage.path(), Some(brain.path()))?.pins,
            projects.pins
        );
        assert_eq!(
            Projects::load(storage.path(), Some(other.path()))?.pins,
            Projects::examples()
        );
        Ok(())
    }
}

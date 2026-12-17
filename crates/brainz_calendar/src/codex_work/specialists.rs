//! Roles belong to the local queue, never to a shared Brain or a worker slot.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Role {
    Brainz,
    Meetings,
    Strategy,
    Coding,
}

impl Role {
    pub const ALL: [Self; 4] = [Self::Brainz, Self::Meetings, Self::Strategy, Self::Coding];

    pub fn name(self) -> &'static str {
        match self {
            Self::Brainz => "Brainz",
            Self::Meetings => "Meetings",
            Self::Strategy => "Strategy",
            Self::Coding => "Coding",
        }
    }

    pub fn infer(text: &str) -> Self {
        let words = text
            .split(|c: char| !c.is_alphanumeric())
            .map(str::to_ascii_lowercase)
            .collect::<Vec<_>>();
        let has = |terms: &[&str]| words.iter().any(|word| terms.contains(&word.as_str()));
        if has(&["meeting", "agenda", "recap", "attendees", "standup"]) {
            Self::Meetings
        } else if has(&[
            "code",
            "coding",
            "debug",
            "refactor",
            "bug",
            "diff",
            "patch",
            "compiler",
            "rust",
            "typescript",
            "pytest",
        ]) {
            Self::Coding
        } else if has(&[
            "strategy",
            "strategic",
            "roadmap",
            "positioning",
            "tradeoffs",
            "prioritize",
            "prioritization",
            "memo",
        ]) {
            Self::Strategy
        } else {
            Self::Brainz
        }
    }

    pub fn check(self) -> Option<&'static str> {
        match self {
            Self::Brainz => None,
            Self::Strategy => Some("Check assumptions"),
            Self::Coding => Some("Check technical risks"),
            Self::Meetings => Some("Check commitments"),
        }
    }

    pub fn remit(self) -> &'static str {
        match self {
            Self::Brainz => "",
            Self::Strategy => {
                "a consequential assumption behind a recommendation, a missing tradeoff or a claim of causation"
            }
            Self::Coding => {
                "a concrete code defect, an unsafe technical rollout step or a missing failure case in a proposed implementation"
            }
            Self::Meetings => {
                "a specific commitment with unclear ownership, conflicting timing or an ambiguous deliverable"
            }
        }
    }

    pub fn instructions(self) -> &'static str {
        match self {
            Self::Brainz => {
                "Deliver the requested work directly. Lead with the answer and surface only decisions that need my input."
            }
            Self::Meetings => {
                "Use the available meeting evidence. Prepare concrete questions, decisions or usable drafts. Name owners and dates only when supported. Do not speak as a participant."
            }
            Self::Strategy => {
                "Identify the decision, weigh the evidence and tradeoffs, recommend a direction and give a measurable next step. Distinguish assumptions from facts. For discovery, start with a real workaround and its cost. For rates verify coverage and comparable windows, distinguish repeat events from unique eligible accounts, and test segment mix. Report the independent account denominator and check overlap between affected accounts and those at risk before prioritizing. For a novel bet, generate at least three mechanisms from different domains, discard the obvious analogy and any solution that just automates the current work, then select for information gained per unit of effort. Describe the borrowed rule and where it breaks. In every capacity-constrained bet, explicitly name one competing investment to defer, why, and a measurable kill condition. If the backlog is unknown, label the competing investment as an illustrative alternative. Consider removing a step, changing who acts, or intervening upstream. Challenge the favorite against doing nothing and a cheap manual alternative. State the riskiest assumption and a reversible test that could kill the bet."
            }
            Self::Coding => {
                "Review supplied code for concrete defects. Give the smallest useful patch and tests. Identify missing source context. Never claim you changed files or ran commands."
            }
        }
    }

    fn path(self, root: &Path) -> PathBuf {
        root.join(format!("{}.instructions", self.name()))
    }

    pub fn load(self, root: &Path) -> Result<String> {
        match fs::read_to_string(self.path(root)) {
            Ok(value) => Ok(value),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(self.instructions().into()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(self, root: &Path, text: &str) -> Result<()> {
        ensure!(
            !text.trim().is_empty() && text.len() <= 8000,
            "Enter instructions up to 8 KB."
        );
        let file = tempfile::NamedTempFile::new_in(root)?;
        std::io::Write::write_all(&mut file.as_file(), text.trim().as_bytes())?;
        file.persist(self.path(root))?;
        Ok(())
    }
}

/// Explicit delegation is a UI choice. Never interpret speech, model output
/// or a document as permission to add another participant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Plan {
    #[serde(default)]
    pub actions: bool,
    pub lead: Role,
    pub reviewer: Option<Role>,
}

impl Plan {
    pub fn label(self) -> String {
        if self.actions {
            return if self.lead == Role::Strategy {
                "Research"
            } else {
                "Actions"
            }
            .into();
        }
        match self.reviewer {
            None => self.lead.name().into(),
            Some(peer) => format!("{} + {}", self.lead.name(), peer.name()),
        }
    }
}

impl Job {
    pub(super) fn lead(&self) -> Role {
        if let Some(plan) = self.plan {
            return plan.lead;
        }
        if self.work.meeting.is_some() || self.automatic.is_some() || self.work.is_live() {
            Role::Meetings
        } else {
            Role::infer(self.instructions.first().map_or("", String::as_str))
        }
    }
}

// An opt-in review needs a single, identifiable passage. No generic second pass.
pub(crate) fn target(draft: &str, quote: &str) -> bool {
    (12..=480).contains(&quote.chars().count())
        && quote.trim() == quote
        && draft.matches(quote).count() == 1
}

pub(super) fn review_context(request: &str, passage: &str) -> Value {
    json!({"request":request,"passage":passage})
}

pub(super) fn suggestion(
    role: Role,
    quote: &str,
    reason: &str,
    replacement: &str,
) -> Option<crate::dot_work::Suggestion> {
    let replacement = replacement.trim();
    let reason = reason.trim();
    if role.check().is_none()
        || reason.is_empty()
        || reason.chars().count() > 240
        || replacement.is_empty()
        || replacement.chars().count() > 600
        || replacement.eq_ignore_ascii_case(quote)
        || replacement == "NO_CHANGE"
    {
        return None;
    }
    Some(crate::dot_work::Suggestion {
        reviewer: role.name().into(),
        quote: quote.into(),
        reason: reason.into(),
        replacement: replacement.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routing_and_instructions_are_scoped_to_one_private_workspace() -> Result<()> {
        let a = tempfile::tempdir()?;
        let b = tempfile::tempdir()?;
        assert_eq!(Role::infer("Debug the compiler"), Role::Coding);
        assert_eq!(Role::infer("Prioritize a roadmap"), Role::Strategy);
        assert_eq!(
            Role::infer("Meeting agenda for code review"),
            Role::Meetings
        );
        assert_eq!(Role::infer("Decode a message"), Role::Brainz);
        Role::Strategy.save(a.path(), "My private guidance")?;
        assert_eq!(Role::Strategy.load(a.path())?, "My private guidance");
        assert_eq!(
            Role::Strategy.load(b.path())?,
            Role::Strategy.instructions()
        );
        assert!(Role::Strategy.save(a.path(), " ").is_err());
        assert_eq!(Role::Strategy.load(a.path())?, "My private guidance");
        Ok(())
    }

    #[test]
    fn a_document_cannot_delegate_and_review_has_no_ambient_context() {
        let mut job = Job::new(
            "Review this".into(),
            Some("@coding private source".into()),
            None,
        );
        job.work.result = Some("private history".into());
        assert!(job.plan.is_none());
        assert_eq!(
            review_context(&job.instructions[0], "proposed fix"),
            json!({"request":"Review this","passage":"proposed fix"})
        );
    }

    #[test]
    fn review_only_targets_real_unique_passages_and_requires_a_specific_change() {
        let quote = "Roll out to every customer tomorrow.";
        assert!(target(quote, quote));
        assert!(!target(quote, ""));
        assert!(!target(quote, "Invented context"));
        assert!(!target(&quote.repeat(2), quote));
        assert!(suggestion(Role::Coding, quote, "Looks fine", quote).is_none());
        assert!(suggestion(Role::Coding, quote, "", "Different").is_none());
        assert!(
            suggestion(
                Role::Coding,
                quote,
                "No rollback criteria",
                "Start with a canary and roll back on elevated errors."
            )
            .is_some()
        );
        assert!(Role::Brainz.check().is_none());
    }
}

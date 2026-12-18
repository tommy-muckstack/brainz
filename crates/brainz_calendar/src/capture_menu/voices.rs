//! "Who was Speaker 2?" after a call. The transcript job leaves Voices.json
//! in a meeting's capture folder for voices it couldn't name from the voice
//! library or the invite; the avatar asks about one at a time, offering the
//! invitees nobody has been matched to yet. An answer teaches Brainz that
//! voice and renames it in the meeting's transcripts.
use super::*;

/// Questions older than this are left alone.
const RECENT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Deserialize)]
struct Pending {
    title: String,
    questions: Vec<Asked>,
}

#[derive(Deserialize)]
struct Asked {
    label: String,
    #[serde(default)]
    quote: String,
    #[serde(default)]
    candidates: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Question {
    pub key: String,
    pub id: Uuid,
    pub title: String,
    pub label: String,
    pub quote: String,
    pub candidates: Vec<String>,
}

/// The newest meeting's first open question, then the rest, newest first.
pub(crate) fn pending(brain: Option<&Path>) -> Vec<Question> {
    let Ok(root) = library(brain) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| Uuid::parse_str(name).ok())
        else {
            continue;
        };
        let path = entry.path().join("Voices.json");
        let Ok(modified) = fs::symlink_metadata(&path).and_then(|meta| meta.modified()) else {
            continue;
        };
        if modified.elapsed().is_ok_and(|age| age > RECENT) {
            continue;
        }
        if let Some(questions) = read_private(&path, 512 * 1024).and_then(|text| parse(id, &text)) {
            found.push((modified, questions));
        }
    }
    found.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    found
        .into_iter()
        .flat_map(|(_, questions)| questions)
        .collect()
}

fn parse(id: Uuid, text: &str) -> Option<Vec<Question>> {
    let pending: Pending = serde_json::from_str(text).ok()?;
    let title = pending.title.trim();
    Some(
        pending
            .questions
            .into_iter()
            .filter(|asked| asked.label.starts_with("Speaker ") && !asked.candidates.is_empty())
            .map(|asked| Question {
                key: format!("voice-{id}-{}", asked.label),
                id,
                title: if title.is_empty() {
                    "Your last call"
                } else {
                    title
                }
                .to_owned(),
                label: asked.label,
                quote: asked.quote.trim().to_owned(),
                candidates: asked.candidates.into_iter().take(3).collect(),
            })
            .collect(),
    )
}

/// Records the answer (None: not sure) and checks for the next question.
pub(crate) fn answer(question: &Question, name: Option<&str>, cx: &mut App) {
    let brain = crate::github_sync::state(cx).and_then(|state| state.read(cx).repo().cloned());
    let (id, label, name) = (
        question.id.to_string(),
        question.label.clone(),
        name.unwrap_or_default().to_owned(),
    );
    cx.spawn(async move |cx| {
        let brain_for_scan = brain.clone();
        cx.background_spawn(async move {
            let executable = std::env::current_exe()?;
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            let mut command = Command::new(executable.with_file_name("brainz-capture"));
            if let Some(brain) = &brain {
                command.arg("--workspace").arg(brain);
            }
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            let status = command
                .args(["name-voice", &id, &label, &name])
                .stdin(std::process::Stdio::null())
                .status()?;
            anyhow::ensure!(status.success(), "Couldn't save the speaker's name");
            anyhow::Ok(())
        })
        .await
        .log_err();
        let questions = cx
            .background_spawn(async move { pending(brain_for_scan.as_deref()) })
            .await;
        cx.update(|cx| {
            cx.default_global::<MenuState>().voices = questions;
            sync_notice(cx);
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_open_questions_with_choices_are_asked() {
        let id = Uuid::new_v4();
        let text = r#"{"title":"  ","questions":[
            {"label":"Speaker 2","embedding":[0.1],"quote":" Thanks all ","candidates":["Ada","Grace","Lin","Mo"]},
            {"label":"Speaker 3","embedding":[0.1],"quote":"","candidates":[]},
            {"label":"Ada","embedding":[0.1],"quote":"","candidates":["Grace"]}]}"#;
        let questions = parse(id, text).expect("parses");
        assert_eq!(questions.len(), 1);
        assert_eq!(questions[0].title, "Your last call");
        assert_eq!(questions[0].quote, "Thanks all");
        assert_eq!(questions[0].candidates, ["Ada", "Grace", "Lin"]);
        assert_eq!(questions[0].key, format!("voice-{id}-Speaker 2"));
        assert!(parse(id, "not json").is_none());
    }
}

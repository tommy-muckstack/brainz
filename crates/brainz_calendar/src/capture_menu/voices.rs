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
    clips: Option<Vec<Clip>>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub(crate) struct Clip {
    pub start: f64,
    pub duration: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Question {
    pub key: String,
    pub id: Uuid,
    pub title: String,
    pub label: String,
    pub quote: String,
    pub candidates: Vec<String>,
    pub clips: Vec<Clip>,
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
        if let Some(questions) =
            read_private(&path, 512 * 1024).and_then(|text| parse(id, &text, &entry.path()))
        {
            found.push((modified, questions));
        }
    }
    found.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    found
        .into_iter()
        .flat_map(|(_, questions)| questions)
        .collect()
}

fn parse(id: Uuid, text: &str, folder: &Path) -> Option<Vec<Question>> {
    let pending: Pending = serde_json::from_str(text).ok()?;
    let title = pending.title.trim();
    let audio =
        fs::symlink_metadata(folder.join(Kind::Meeting.file())).is_ok_and(|file| file.is_file());
    let transcript =
        std::cell::LazyCell::new(|| read_private(&folder.join("Text.md"), 4 * 1024 * 1024));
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
                clips: if audio {
                    match asked.clips {
                        Some(clips) => clips
                            .into_iter()
                            .filter(|clip| clip.start >= 0. && (1.0..=5.0).contains(&clip.duration))
                            .take(2)
                            .collect(),
                        None => transcript
                            .as_deref()
                            .map(|text| transcript_clips(text, &asked.label))
                            .unwrap_or_default(),
                    }
                } else {
                    Vec::new()
                },
                label: asked.label,
                quote: asked.quote.trim().to_owned(),
                candidates: asked.candidates.into_iter().take(4).collect(),
            })
            .collect(),
    )
}

// Older questions have no segment metadata. Transcript times are whole
// seconds, so stop before the next turn and prefer longer passages.
fn transcript_clips(text: &str, label: &str) -> Vec<Clip> {
    let mut turns = text
        .lines()
        .filter_map(|line| {
            let (heading, words) = line.strip_prefix("**")?.split_once("**  ")?;
            let (name, time) = heading.rsplit_once(" · ")?;
            let (minutes, seconds) = time.split_once(':')?;
            let seconds = seconds.parse::<u8>().ok()?;
            if seconds >= 60 {
                return None;
            }
            let start = f64::from(minutes.parse::<u16>().ok()?) * 60. + f64::from(seconds);
            Some((name, start, words))
        })
        .peekable();
    let mut choices = Vec::new();
    while let Some((name, start, words)) = turns.next() {
        if name != label {
            continue;
        }
        let available = turns.peek().map_or(5., |(_, next, _)| next - start);
        let duration = available
            .min(5.)
            .min(words.split_whitespace().count() as f64 * 0.4);
        if duration >= 1. {
            choices.push(Clip { start, duration });
        }
    }
    choices.sort_by(|left, right| right.duration.total_cmp(&left.duration));
    choices.truncate(2);
    choices
}

pub(crate) async fn play(brain: Option<PathBuf>, id: Uuid, clip: Clip) -> Result<()> {
    let executable = std::env::current_exe()?.with_file_name("brainz-capture");
    let mut command = smol::process::Command::new(executable);
    if let Some(brain) = brain {
        command.arg("--workspace").arg(brain);
    }
    let status = command
        .kill_on_drop(true)
        .arg("play-voice")
        .arg(id.to_string())
        .arg(clip.start.to_string())
        .arg(clip.duration.to_string())
        .stdin(std::process::Stdio::null())
        .status()
        .await?;
    anyhow::ensure!(status.success(), "Couldn't play the voice clip");
    Ok(())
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
        let folder = tempfile::tempdir().expect("capture directory");
        let questions = parse(id, text, folder.path()).expect("parses");
        assert_eq!(questions.len(), 1);
        assert_eq!(questions[0].title, "Your last call");
        assert_eq!(questions[0].quote, "Thanks all");
        assert_eq!(questions[0].candidates, ["Ada", "Grace", "Lin", "Mo"]);
        assert!(questions[0].clips.is_empty());
        assert_eq!(questions[0].key, format!("voice-{id}-Speaker 2"));
        assert!(parse(id, "not json", folder.path()).is_none());
    }

    #[test]
    fn new_and_legacy_clips_are_bounded_and_speaker_specific() {
        let folder = tempfile::tempdir().expect("capture directory");
        fs::write(folder.path().join("Meeting.m4a"), b"audio").expect("audio");
        fs::write(folder.path().join("Text.md"), concat!(
            "**Speaker 2 · 00:02**  Can we try this?\n\n",
            "**Me · 00:03**  Yes let's do it\n\n",
            "**Speaker 20 · 00:06**  This is a different speaker entirely\n\n",
            "**Speaker 2 · 101:02**  These are enough words to play the full five seconds of the clip\n\n",
            "**Speaker 2 · 101:15**  These are the last words\n\n"
        )).expect("transcript");
        let text = r#"{"title":"Test","questions":[
            {"label":"Speaker 2","candidates":["A"]},
            {"label":"Speaker 3","candidates":["B"],"clips":[{"start":-1,"duration":4},{"start":3,"duration":6},{"start":9.5,"duration":2.3}]},
            {"label":"Speaker 2","candidates":["A"],"clips":[]}]}"#;
        let path = folder.path().canonicalize().expect("no symlinks");
        let questions = parse(Uuid::new_v4(), text, &path).expect("parses");
        assert_eq!(
            questions[0].clips,
            [
                Clip {
                    start: 6062.,
                    duration: 5.
                },
                Clip {
                    start: 6075.,
                    duration: 2.
                }
            ]
        );
        assert_eq!(
            questions[1].clips,
            [Clip {
                start: 9.5,
                duration: 2.3
            }]
        );
        assert!(questions[2].clips.is_empty());
        assert_eq!(
            transcript_clips(
                "**Speaker 2 · 00:02**  Can we try this?\n**Me · 00:03**  Yes",
                "Speaker 2"
            )[0]
            .duration,
            1.
        );
    }
}

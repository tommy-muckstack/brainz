//! Model output describes the concept. Only Brainz supplies drawing primitives.
use super::*;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Layout {
    Workspace,
    Sidebar,
    Floating,
    Modal,
    Form,
    Dashboard,
    Inline,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(deny_unknown_fields)]
pub(crate) struct Frame {
    pub layout: Layout,
    pub caption: String,
    pub title: String,
    pub detail: String,
    pub primary: String,
    pub secondary: String,
    pub labels: Vec<String>,
    pub callout: String,
}

impl Frame {
    fn valid(&self) -> bool {
        let plain = |s: &str, limit| {
            s.chars().count() <= limit
                && !s.chars().any(char::is_control)
                && !s.contains(['<', '>', '`'])
                && !s.contains("://")
        };
        !self.title.trim().is_empty()
            && plain(&self.title, 50)
            && plain(&self.caption, 54)
            && plain(&self.detail, 80)
            && plain(&self.primary, 32)
            && plain(&self.secondary, 32)
            && plain(&self.callout, 32)
            && self.labels.len() <= 6
            && self.labels.iter().all(|label| plain(label, 28))
    }
}

const MAX_PREVIEWS: usize = 6;

pub(crate) fn decode<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<Frame>, D::Error> {
    Ok(valid_frames(Value::deserialize(input)?, MAX_PREVIEWS))
}

// Inserted images can span multiple replies, so the per-reply limit does not apply.
pub(crate) fn saved<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<Frame>, D::Error> {
    Ok(valid_frames(Value::deserialize(input)?, usize::MAX))
}

fn valid_frames(value: Value, limit: usize) -> Vec<Frame> {
    let Value::Array(items) = value else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| serde_json::from_value::<Frame>(item).ok())
        .filter(Frame::valid)
        .take(limit)
        .collect()
}

// Versions that dropped a whole batch on one invalid frame saved only the
// captions. Recover explicit sketch requests locally, without rerunning a job.
pub(crate) fn recover(request: &str, body: &str) -> Vec<Frame> {
    let request = request.to_lowercase().replace(['-', ' '], "");
    if !["wireframe", "mockup", "uisketch"]
        .iter()
        .any(|term| request.contains(term))
        || [
            "textonly",
            "nowireframe",
            "withoutwireframe",
            "nomockup",
            "donot",
            "don't",
            "noimages",
        ]
        .iter()
        .any(|term| request.contains(term))
    {
        return Vec::new();
    }
    body.lines()
        .filter_map(|line| {
            let line = line.trim().trim_start_matches(|c: char| c.is_ascii_digit());
            let line = line
                .strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))
                .or_else(|| line.strip_prefix("• "))
                .or_else(|| line.strip_prefix(". "))?;
            let (label, description) = line.trim().strip_prefix("**")?.split_once("**")?;
            let title = label.trim().trim_end_matches(':');
            let description = description.trim_start_matches([' ', '—', '–', '-', ':']);
            if description.is_empty() || title.contains(['*', '[', ']']) {
                return None;
            }
            let words = title.to_lowercase();
            let matches = |terms: &[&str]| terms.iter().any(|term| words.contains(term));
            let (layout, primary) = if matches(&["inbox", "approval", "queue", "inline", "list"]) {
                (Layout::Inline, "Review")
            } else if matches(&["floating", "launcher", "bubble"]) {
                (Layout::Floating, "")
            } else if matches(&["sidebar", "side panel", "assistant", "copilot"]) {
                (Layout::Sidebar, "")
            } else if matches(&["dashboard", "metrics", "scorecard"]) {
                (Layout::Dashboard, "")
            } else if matches(&["modal", "prompt", "dialog", "trial"]) {
                (Layout::Modal, "Continue")
            } else if matches(&["form", "login", "sign in", "signup", "sign up"]) {
                (Layout::Form, "Continue")
            } else {
                (Layout::Workspace, "")
            };
            let frame = Frame {
                layout,
                caption: title.into(),
                title: title.into(),
                detail: description.chars().take(80).collect(),
                primary: primary.into(),
                secondary: String::new(),
                labels: Vec::new(),
                callout: String::new(),
            };
            frame.valid().then_some(frame)
        })
        .take(MAX_PREVIEWS)
        .collect()
}

pub(super) fn restore_previews(job: &mut Job) {
    if job.work.meeting.is_some() || job.work.status != Status::Ready || job.automatic.is_some() {
        return;
    }
    if job.work.wireframes.is_empty()
        && let (Some(request), Some(result)) = (job.instructions.last(), job.work.result.as_ref())
    {
        job.work.wireframes = recover(request, result);
    }
    for section in &mut job.work.sections {
        if section.images.is_empty()
            && section.author != "You"
            && (section.key.starts_with("live:question:")
                || section.key.starts_with("live:action:"))
        {
            section.images = recover(&section.title, &section.body);
        }
    }
}

impl Job {
    pub(super) fn allows_wireframes(&self) -> bool {
        if self.automatic.is_some() || self.monitor.is_some() || self.catch_up.is_some() {
            return false;
        }
        if let Some(reference) = &self.work.meeting {
            return meeting::manual(self) && meeting::task_id(reference).is_some();
        }
        self.opportunity()
            || self.market_topic().is_some()
            || self.instructions.iter().any(|request| {
                request
                    .to_ascii_lowercase()
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| {
                        matches!(
                            word,
                            "wireframe"
                                | "image"
                                | "images"
                                | "wireframes"
                                | "wireframing"
                                | "mockup"
                                | "mockups"
                                | "mock"
                                | "sketch"
                                | "visualize"
                                | "visualise"
                                | "visual"
                                | "layout"
                                | "layouts"
                                | "concept"
                                | "concepts"
                                | "ux"
                                | "ui"
                                | "prototype"
                                | "design"
                                | "screen"
                                | "interface"
                                | "flow"
                                | "dashboard"
                                | "modal"
                                | "sidebar"
                                | "panel"
                                | "onboarding"
                                | "paywall"
                                | "redesign"
                                | "checkout"
                                | "signup"
                        )
                    })
            })
    }
}

pub(super) fn schema() -> Value {
    json!({"type":"array","items":{"type":"object","additionalProperties":false,
        "required":["layout","caption","title","detail","primary","secondary","labels","callout"],
        "properties":{
            "layout":{"type":"string","enum":["workspace","sidebar","floating","modal","form","dashboard","inline"]},
            "caption":{"type":"string"},"title":{"type":"string"},"detail":{"type":"string"},
            "primary":{"type":"string"},"secondary":{"type":"string"},
            "labels":{"type":"array","items":{"type":"string"}},"callout":{"type":"string"}
        }
    }})
}

pub(super) const GUIDANCE: &str = r#"
For a UI concept, product interaction proposal, design inspiration or wireframe request, include one abstract wireframe automatically in wireframes. For multiple ideas supply one distinct frame per idea, in bullet order, up to six frames. Honor counts written as digits or words. Three ideas means three entries, a comparison or a couple means two. Never return only a list of descriptions for a wireframe request. Match each caption to the bold name in its bullet. Use the proposed interaction and same copy as the prototype. For follow-ups revise the previous concept if requested. Use [] for unrelated answers, text-only requests, non-UI ideas, tool calls or clarifications. For visual brainstorms, give one short bullet per image with a bold name and a single concrete benefit. Keep the entire explanation under 45 words unless the user requests more. No intro, walkthrough, or recap. The images appear in chat for the user to insert. Never claim they were inserted. Wireframes are proposed sketches, never evidence or screenshots of another product.
Choose a layout and give concise fictional UI copy. All fields required. Use empty strings or [] for unused parts. caption names the concept in 2–5 words. title is the on-screen heading (max 32 characters), detail is supporting text or a placeholder (max 44), primary and secondary are button labels (max 22 each). labels are short (max 16 each). Plain single-line text only, no markup, URLs, real names, identifiers, customer data or measured numbers.
workspace: centered welcome and composer with up to three suggestion labels. sidebar: docked assistant beside selected context. floating: chat above a launcher. Both assistant layouts use title, detail for input placeholder and labels[0] for optional context chip. modal: trial, upsell or prompt with primary button and optional secondary link. For modal only, optional callout (1–3 words) annotates that link or primary button. form: sign-in or onboarding with up to three field labels, optional secondary sign-in option above fields and primary button below. dashboard: title and six metric labels, illustrative charts only. inline: title, detail and primary action in a highlighted list row. Keep supporting areas abstract."#;

#[test]
fn visual_requests_and_invalid_drawings_leave_text_intact() -> Result<()> {
    for request in [
        "Mock up two ways to sign in",
        "Sketch a modal",
        "Compare docked and floating UI concepts",
    ] {
        assert!(Job::new(request.into(), None, None).allows_wireframes());
    }
    assert!(!Job::new("Summarize the weekly report".into(), None, None).allows_wireframes());
    let frame = json!({"title":"Share & invite","detail":"","caption":"","primary":"Continue","secondary":"","labels":[],"callout":"","layout":"form"});
    let mut value =
        json!({"summary":"","result":"Brief","decision":"","reason":"","wireframes":[frame]});
    let answer: Answer = serde_json::from_value(value.clone())?;
    let mut job = Job::new("Design a form".into(), None, None);
    job.work.wireframes = answer.wireframes;
    let saved: Job = serde_json::from_value(serde_json::to_value(&job)?)?;
    assert_eq!(saved.work.wireframes.len(), 1);
    for invalid in [
        json!([{"layout":"script"}]),
        json!(5),
        json!([{ "title":"<image/>", "layout":"form","detail":"","caption":"","primary":"Continue","secondary":"","labels":[],"callout":""}]),
    ] {
        value["wireframes"] = invalid;
        let answer: Answer = serde_json::from_value(value.clone())?;
        assert!(answer.wireframes.is_empty());
        assert_eq!(answer.result, "Brief");
    }
    Ok(())
}

#[test]
fn three_wireframes_survive_decode_reload_and_missing_model_images() -> Result<()> {
    let request = "can you maake me 3 ideas in wireframes ?";
    let body = "- **Task-based home** — Help new users discover actions.\n- **Decision inbox** — Unblock agents across multiple tasks.\n- **Contextual assistant** — Investigate issues alongside a ticket.";
    let frames = recover(request, body);
    assert_eq!(
        frames.iter().map(|frame| frame.layout).collect::<Vec<_>>(),
        [Layout::Workspace, Layout::Inline, Layout::Sidebar]
    );
    let mut reply =
        json!({"summary":"","result":body,"decision":"","reason":"","wireframes":frames});
    let answer: Answer = serde_json::from_value(reply.clone())?;
    assert_eq!(answer.wireframes, frames);
    let batch = reply["wireframes"].as_array_mut().context("frames")?;
    batch.insert(1, json!({"layout":"not-a-layout"}));
    let answer: Answer = serde_json::from_value(reply.clone())?;
    assert_eq!(answer.wireframes, frames);
    reply["wireframes"] = json!(frames.iter().cycle().take(8).collect::<Vec<_>>());
    let answer: Answer = serde_json::from_value(reply)?;
    assert_eq!(answer.wireframes.len(), MAX_PREVIEWS);
    let mut job = Job::new("Improve the home screen".into(), None, None);
    job.work.status = Status::Ready;
    job.work.sections.push(crate::dot_work::Section {
        key: "live:question:example".into(),
        title: request.into(),
        body: body.into(),
        ..Default::default()
    });
    restore_previews(&mut job);
    restore_previews(&mut job);
    let saved: Job = serde_json::from_value(serde_json::to_value(job)?)?;
    assert_eq!(saved.work.sections.first().context("turn")?.images, frames);
    assert!(saved.work.wireframes.is_empty());
    for prompt in [
        "Explain these in text only, no wireframes",
        "Show three options",
        "No mockups",
    ] {
        assert!(recover(prompt, body).is_empty());
    }
    Ok(())
}

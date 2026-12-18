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

// A bad drawing must not invalidate the text answer or the rest of a saved queue.
pub(crate) fn decode<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<Frame>, D::Error> {
    let value = Value::deserialize(input)?;
    if !value
        .as_array()
        .is_some_and(|items| (1..=2).contains(&items.len()))
    {
        return Ok(Vec::new());
    }
    Ok(valid_frames(value))
}

// A saved task can contain selections from more than one pair of concepts.
pub(crate) fn saved<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<Frame>, D::Error> {
    Ok(valid_frames(Value::deserialize(input)?))
}

fn valid_frames(value: Value) -> Vec<Frame> {
    match serde_json::from_value::<Vec<Frame>>(value) {
        Ok(frames) if frames.iter().all(Frame::valid) => frames,
        _ => Vec::new(),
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
For a UI concept, product interaction proposal, design inspiration or wireframe request, include one abstract wireframe automatically in wireframes. For comparisons, a couple of ideas or two alternatives include two, captioned distinctly (e.g. Control and Variant). Use the proposed interaction and same copy as the prototype. For follow-ups revise the previous concept if requested. Use [] for unrelated answers, text-only requests, non-UI ideas, tool calls or clarifications. For visual brainstorms, give one short bullet per image with a bold name and a single concrete benefit. Keep the entire explanation under 45 words unless the user requests more. No intro, walkthrough, or recap. The images appear in chat for the user to insert. Never claim they were inserted. Wireframes are proposed sketches, never evidence or screenshots of another product.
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
        json!([frame, frame, frame]),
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

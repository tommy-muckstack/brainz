use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum CallStatus {
    Recording(u64, bool),
    Interview(u64),
    Completed(u64),
    Highlights,
}

fn elapsed(seconds: u64) -> String {
    let minutes = seconds / 60;
    if minutes >= 60 {
        format!("{}:{:02}:{:02}", minutes / 60, minutes % 60, seconds % 60)
    } else {
        format!("{minutes:02}:{:02}", seconds % 60)
    }
}

fn spoken(key: &str) -> bool {
    matches!(
        key.strip_prefix("live:")
            .and_then(|key| key.split_once(':'))
            .map(|(kind, _)| kind),
        Some("calendar" | "research" | "ticket" | "message" | "review" | "draft")
    )
}

fn from_call(part: &Section) -> bool {
    spoken(&part.key) && part.feedback_pattern.is_none()
}

impl CallStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Interview(_) => "Live scorecard",
            Self::Recording(_, true) => "Listening",
            Self::Recording(_, false) => "Audio only",
            Self::Completed(_) => "Meeting completed",
            Self::Highlights => "Live highlights",
        }
    }
    fn time(self) -> String {
        match self {
            Self::Interview(seconds) | Self::Recording(seconds, _) | Self::Completed(seconds) => {
                elapsed(seconds)
            }
            Self::Highlights => String::new(),
        }
    }
    pub(super) fn button(
        self,
        brief: &AgentArtifact,
        nav: bool,
        cx: &Context<ResultNote>,
    ) -> Stateful<Div> {
        let active = brief.open && brief.panel == Panel::Live;
        let live = matches!(self, Self::Recording(..) | Self::Interview(_));
        let id = if nav {
            "brief-live-tab"
        } else {
            "brief-live-status"
        };
        let label = match self {
            Self::Completed(_) => "Ended",
            Self::Interview(_) => "Scorecard",
            Self::Recording(_, false) if !nav => "Recording",
            Self::Recording(_, true) if !nav => "Listening",
            _ => "Live",
        };
        h_flex()
            .id(id)
            .debug_selector(move || id.into())
            .tab_index(0_isize)
            .tab_stop(true)
            .cursor_pointer()
            .aria_label(format!("Live · {} {}", self.label(), self.time()))
            .tooltip(Tooltip::text(if matches!(self, Self::Interview(_)) {
                "Open live interview scorecard and transcript"
            } else if matches!(self, Self::Recording(_, true)) {
                "Open transcript and highlights"
            } else {
                "Open meeting highlights"
            }))
            .gap_1p5()
            .px_2()
            .py_1p5()
            .when(nav, |button| button.w_full().my_1())
            .rounded_lg()
            .when(active, |button| button.bg(rgb(0xe8eefb)))
            .hover(|s| s.bg(rgb(0xe8eefb)))
            .text_size(px(13.))
            .text_color(rgb(if active { INK } else { MUTED }))
            .when(live, |button| {
                button.child(div().size(px(7.)).rounded_full().bg(rgb(0xd64852)))
            })
            .child(label)
            .child(div().text_size(px(12.)).child(self.time()))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Live, window, cx)))
    }
}

fn caption_turns(
    start: usize,
    lines: Vec<native_capture::Caption>,
    partials: Vec<native_capture::Caption>,
    speakers: &native_capture::SpeakerLabels,
) -> Vec<(usize, native_capture::Caption, String)> {
    let mut turns: Vec<(usize, native_capture::Caption, String)> = Vec::new();
    let count = lines.len();
    for (index, mut caption) in lines.into_iter().chain(partials).enumerate() {
        let pending = index >= count;
        if let Some((_, last, partial)) = turns.last_mut()
            && last.speaker == caption.speaker
            && (last.speaker != "Call"
                || speakers.remote(&last.time) == speakers.remote(&caption.time))
        {
            let text = if pending { partial } else { &mut last.text };
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&caption.text);
        } else {
            let partial = if pending {
                std::mem::take(&mut caption.text)
            } else {
                String::new()
            };
            turns.push((start + index, caption, partial));
        }
    }
    turns
}

fn transcript(
    frame: Option<native_capture::CaptionFrame>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let scroll = window.use_keyed_state("caption-scroll", cx, |_, _| ScrollHandle::new());
    let scroll = scroll.read(cx).clone();
    if scroll.max_offset().y + scroll.offset().y <= px(12.) {
        scroll.scroll_to_bottom();
    }
    let mut lines = v_flex()
        .id("live-transcript")
        .debug_selector(|| "live-transcript".into())
        .track_scroll(&scroll)
        .overflow_y_scroll()
        .flex_1()
        .min_h_0()
        .px_3()
        .pb_3()
        .gap_3();
    let Some(frame) = frame.filter(|frame| !frame.lines.is_empty() || !frame.partials.is_empty())
    else {
        return lines.child(div().text_color(rgb(MUTED)).child("Waiting for speech…"));
    };
    let session = frame.session;
    let speakers = frame.speakers;
    let turns = caption_turns(frame.start, frame.lines, frame.partials, &speakers);
    for (index, caption, partial) in turns {
        let remote = caption.speaker == "Call";
        let name = match caption.speaker.as_str() {
            "Call" => speakers.remote(&caption.time),
            "Me" => "You",
            other => other,
        }
        .to_owned();
        let time = caption.time.clone();
        let mut row = v_flex().min_w_0().flex_none().gap_1().child(
            h_flex()
                .gap_2()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child(
                    h_flex()
                        .id(("speaker", index))
                        .min_w_0()
                        .gap_1()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(div().truncate().child(name))
                        .when(remote, |label| {
                            label
                                .debug_selector(|| "assign-speaker".into())
                                .cursor_pointer()
                                .aria_label("Assign speaker")
                                .tooltip(Tooltip::text("Assign speaker"))
                                .text_color(rgb(0x3855ad))
                                .child(
                                    Icon::new(IconName::ChevronDown)
                                        .size(IconSize::XSmall)
                                        .color(ink(0x3855ad)),
                                )
                                .on_click(move |_, _, cx| {
                                    native_capture::assign_speaker(session, &time, cx)
                                })
                        }),
                )
                .child(caption.time)
                .when(!partial.is_empty(), |label| {
                    label.child(div().size(px(6.)).rounded_full().bg(rgb(0x637dcc)))
                }),
        );
        if !caption.text.is_empty() {
            row = row.child(selectable(
                &format!("caption-{index}"),
                &caption.text,
                false,
                window,
                cx,
            ));
        }
        if !partial.is_empty() {
            row = row.child(
                div()
                    .debug_selector(|| "interim-caption".into())
                    .text_size(px(14.))
                    .line_height(px(23.))
                    .text_color(rgb(0x3855ad))
                    .child(partial),
            );
        }
        lines = lines.child(row);
    }
    lines
}

impl ResultNote {
    pub(super) fn call_status(&self, brief: &AgentArtifact, cx: &App) -> Option<CallStatus> {
        if brief.task() {
            return None;
        }
        if let Some(call) = cx
            .try_global::<MenuState>()
            .and_then(|state| state.recorder.live_for(&self.root, &brief.meeting))
        {
            if let Some(seconds) = call.stopped {
                return Some(CallStatus::Completed(seconds));
            }
            let seconds = (Local::now() - call.started).num_seconds().max(0) as u64;
            if cx
                .global::<MenuState>()
                .recorder
                .scorecard_for(&self.root, &brief.meeting)
                .is_some()
            {
                return Some(CallStatus::Interview(seconds));
            }
            return Some(CallStatus::Recording(seconds, call.listening));
        }
        if let Some(seconds) = brief.meeting.duration_seconds {
            return Some(CallStatus::Completed(seconds));
        }
        (brief.parts.iter().any(from_call)
            || brief.related.iter().any(|job| spoken(&job.key))
            || (brief.open && brief.panel == Panel::Live))
            .then_some(CallStatus::Highlights)
    }

    pub(super) fn live_panel(
        &self,
        brief: &AgentArtifact,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let status = self
            .call_status(brief, cx)
            .unwrap_or(CallStatus::Highlights);
        let draft = cx
            .try_global::<MenuState>()
            .and_then(|state| state.recorder.scorecard_for(&self.root, &brief.meeting));
        let mut next_question = None;
        let mut feed = v_flex()
            .id("live-highlights")
            .debug_selector(|| "live-highlights".into())
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .gap_3()
            .p_3();
        let mut empty = true;
        // Show the same short-lived local hint or review request as the avatar.
        // Completed and pending agent work already has a row in the feed.
        if let Some(state) = cx.try_global::<MenuState>()
            && let Some(call) = state.recorder.live_for(&self.root, &brief.meeting)
            && call.stopped.is_none()
            && let Some(card) = state.calls.current_for(call.session, Instant::now())
            && !(draft.is_some() && card.title.starts_with("Dig deeper · "))
            && matches!(
                card.live,
                None | Some(crate::call_cards::Live::Suggestion { .. })
            )
        {
            empty = false;
            let id = card.id;
            feed = feed.child(
                v_flex()
                    .flex_none()
                    .gap_2()
                    .rounded_lg()
                    .p_3()
                    .bg(gpui::white())
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .text_size(px(12.))
                            .child(card.title),
                    )
                    .child(card.excerpt)
                    .when(card.draft.is_some(), |row| {
                        row.child(
                            Button::new("review-spoken", "Review")
                                .on_click(move |_, _, cx| native_capture::review(id, cx)),
                        )
                    }),
            );
        }
        if let Some(draft) = draft {
            empty = false;
            let mut evidence = v_flex()
                .debug_selector(|| "live-scorecard".into())
                .flex_none()
                .gap_3();
            let frame =
                cx.global::<MenuState>()
                    .recorder
                    .captions_for(&self.root, &brief.meeting, cx);
            if let Some(latest) = draft.followups.first() {
                let count = draft.followups.len();
                let key = format!("{}:{}", latest.time, latest.topic);
                let index = brief
                    .probe_page
                    .as_ref()
                    .filter(|(seen, _)| seen == &key)
                    .map_or(0, |(_, page)| *page % count);
                let probe = &draft.followups[index];
                let name = frame.map_or("Call", |frame| frame.speakers.remote(&probe.time));
                let source = format!("{name} · {}   “{}”", probe.time, probe.excerpt);
                let header = h_flex()
                    .gap_1()
                    .text_size(px(12.))
                    .text_color(rgb(0x3855ad))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(format!("Ask next · {}", probe.topic)),
                    )
                    .when(count > 1, |row| {
                        row.child(format!("{}/{count}", index + 1)).child(
                            div().debug_selector(|| "next-probe".into()).child(
                                icon(
                                    "next-probe",
                                    IconName::ChevronRight,
                                    "Next follow-up",
                                    false,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if let Some(brief) = &mut this.brief {
                                            brief.probe_page =
                                                Some((key.clone(), (index + 1) % count));
                                            cx.notify();
                                        }
                                    },
                                )),
                            ),
                        )
                    });
                next_question = Some(
                    v_flex()
                        .debug_selector(|| "ask-next".into())
                        .flex_none()
                        .mx_3()
                        .mb_2()
                        .p_2()
                        .gap_1()
                        .rounded_lg()
                        .bg(rgb(0xe8eefb))
                        .child(header)
                        .child(
                            div()
                                .debug_selector(move || format!("probe-question-{index}"))
                                .text_size(px(14.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(probe.question.clone()),
                        )
                        .child(
                            div()
                                .id("probe-evidence")
                                .w_full()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .tooltip(Tooltip::text(source.clone()))
                                .child(source),
                        ),
                );
            }
            for (area, (title, question, lines)) in draft.areas().enumerate() {
                let mut group = v_flex()
                    .flex_none()
                    .gap_2()
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title));
                if lines.is_empty() {
                    group = group.child(div().text_color(rgb(MUTED)).child(question));
                } else {
                    for (index, quote) in lines.iter().enumerate() {
                        let time = quote.time.clone();
                        let name = frame
                            .map_or(quote.speaker.as_str(), |frame| frame.speakers.remote(&time));
                        let header = h_flex()
                            .id(("quote-speaker", area * 10 + index))
                            .debug_selector(|| "quote-speaker".into())
                            .gap_1()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(name.to_owned()),
                            )
                            .when_some(frame.map(|frame| frame.session), |header, session| {
                                let time = time.clone();
                                header
                                    .cursor_pointer()
                                    .aria_label("Assign speaker")
                                    .tooltip(Tooltip::text("Assign speaker"))
                                    .text_color(rgb(0x3855ad))
                                    .child(
                                        Icon::new(IconName::ChevronDown)
                                            .size(IconSize::XSmall)
                                            .color(ink(0x3855ad)),
                                    )
                                    .on_click(move |_, _, cx| {
                                        native_capture::assign_speaker(session, &time, cx)
                                    })
                            })
                            .child(
                                div()
                                    .ml_auto()
                                    .flex_none()
                                    .text_color(rgb(MUTED))
                                    .child(time),
                            );
                        group = group.child(
                            v_flex()
                                .debug_selector(|| "scorecard-quote".into())
                                .flex_none()
                                .min_w_0()
                                .gap_1p5()
                                .p_3()
                                .rounded_lg()
                                .bg(gpui::white())
                                .border_1()
                                .border_color(rgb(RULE))
                                .child(header)
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .line_height(px(21.))
                                        .text_color(rgb(INK))
                                        .child(format!("“{}”", quote.excerpt)),
                                ),
                        );
                    }
                    if let Some(best) = lines.first() {
                        group = group.child(
                            div()
                                .debug_selector(|| "evidence-summary".into())
                                .text_size(px(13.))
                                .line_height(px(19.))
                                .text_color(rgb(0x46556c))
                                .child(best.summary),
                        );
                    }
                }
                evidence = evidence.child(group);
            }
            if !draft.attributes().is_empty() {
                evidence = evidence
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Playbook attributes"),
                    )
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .child(draft.attributes().join(" · ")),
                    );
            }
            feed = feed.child(evidence);
        } else if matches!(status, CallStatus::Completed(_))
            && let Some(part) = brief.parts.iter().rfind(|part| part.kind() == "Scorecard")
        {
            empty = false;
            let key = part.key.clone();
            feed = feed.child(
                Button::new("open-scorecard", "Review interview scorecard").on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.select_part(key.clone(), window, cx);
                        if this
                            .brief
                            .as_ref()
                            .is_some_and(|brief| brief.selected == key && brief.open)
                        {
                            this.toggle_panel(Panel::Live, window, cx);
                        }
                    },
                )),
            );
        }
        for job in brief
            .related
            .iter()
            .filter(|job| spoken(&job.key) && job.status.active())
        {
            empty = false;
            feed = feed.child(
                v_flex()
                    .flex_none()
                    .gap_1()
                    .rounded_lg()
                    .bg(rgb(0xe9efff))
                    .p_3()
                    .child(
                        div()
                            .text_color(rgb(0x3855ad))
                            .text_size(px(12.))
                            .child(job.detail.clone()),
                    )
                    .child(job.title.clone()),
            );
        }
        for part in brief.parts.iter().rev().filter(|part| from_call(part)) {
            empty = false;
            let key = part.key.clone();
            let text = brief_format::plain(&part.body);
            feed = feed.child(
                v_flex()
                    .flex_none()
                    .min_w_0()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(RULE))
                    .p_3()
                    .child(
                        h_flex()
                            .justify_between()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(stamp(part.at))
                            .child(
                                icon(
                                    format!("view-{key}"),
                                    IconName::ArrowUpRight,
                                    "Open in document",
                                    false,
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.select_part(key.clone(), window, cx)
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(part.title.clone()),
                    )
                    .child(selectable(
                        &format!("live-{0}", part.key),
                        &text,
                        false,
                        window,
                        cx,
                    )),
            );
        }
        let listening = matches!(
            status,
            CallStatus::Recording(_, true) | CallStatus::Interview(_)
        );
        if empty && !listening {
            feed = feed.child(div().pt_3().text_color(rgb(MUTED)).child(match status {
                CallStatus::Recording(_, false) => {
                    "Live transcription is unavailable. Audio is still recording."
                }
                _ => "No live highlights from this call.",
            }));
        }
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .p_3()
                    .gap_2()
                    .child(
                        Icon::new(IconName::BrainzWork)
                            .size(IconSize::Small)
                            .color(ink(0x3855ad)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(status.label()),
                    )
                    .child(div().text_color(rgb(MUTED)).child(status.time()))
                    .child(
                        icon("close-live", IconName::Close, "Close live panel", false).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.toggle_panel(Panel::Live, window, cx)
                            }),
                        ),
                    ),
            )
            .children(next_question)
            .when(listening, |panel| {
                let frame = cx
                    .try_global::<MenuState>()
                    .and_then(|state| state.recorder.captions_for(&self.root, &brief.meeting, cx))
                    .cloned();
                panel
                    .child(transcript(frame, window, cx))
                    .when(!empty, |panel| {
                        panel.child(
                            div()
                                .border_t_1()
                                .border_color(rgb(RULE))
                                .pt_2()
                                .px_3()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(if matches!(status, CallStatus::Interview(_)) {
                                    "Draft evidence · Verify speakers"
                                } else {
                                    "Highlights"
                                }),
                        )
                    })
            })
            .when(!listening || !empty, |panel| panel.child(feed))
            .into_any_element()
    }
}

#[test]
fn elapsed_time_and_spoken_work_exclude_manual_chat_and_prep() {
    assert_eq!(elapsed(123), "02:03");
    assert_eq!(elapsed(3661), "1:01:01");
    assert!(spoken("live:research:1"));
    assert!(spoken("live:message:2"));
    for key in [
        "live:notes:x",
        "live:question:2",
        "live:action:3",
        "live:prep:y",
    ] {
        assert!(!spoken(key));
    }
}

#[test]
fn consecutive_captions_share_a_header_and_preserve_turns_and_partials() {
    let speakers: native_capture::SpeakerLabels = serde_json::from_value(serde_json::json!({
        "turns": [{"start":439,"end":455,"name":"Ada"}]
    }))
    .expect("speaker labels");
    let caption = |speaker: &str, time: &str, text: &str| native_capture::Caption {
        speaker: speaker.into(),
        time: time.into(),
        text: text.into(),
    };
    let turns = caption_turns(
        42,
        vec![
            caption("Call", "07:19", "First."),
            caption("Call", "07:24", "Second."),
            caption("Me", "07:35", "Why?"),
            caption("Call", "07:42", "Third."),
        ],
        vec![caption("Call", "07:45", "Still talking")],
        &speakers,
    );
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[0].0, 42);
    assert_eq!(turns[0].1.time, "07:19");
    assert_eq!(turns[0].1.text, "First. Second.");
    assert_eq!(speakers.remote("07:24"), "Ada");
    assert_eq!(speakers.remote("07:42"), "Call");
    assert_eq!(turns[1].1.speaker, "Me");
    assert_eq!(turns[2].2, "Still talking");
}

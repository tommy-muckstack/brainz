//! The main avatar chooses a local role independently of execution capacity.
use super::workbench::small;
use super::*;
use codex_work::interview::CoachPreferences;
use codex_work::opportunity::{self, Intent};
use codex_work::specialists::{Plan, Role};
use ui::Tooltip;

#[derive(Default)]
pub(super) struct Composer {
    pub(super) sources: Sources,
    pub(super) avatar: Option<quick_capture::AvatarLook>,
    avatar_choices: Vec<quick_capture::AvatarLook>,
    lead: Option<Role>,
    reviewer: Option<Role>,
    pub(super) quick_chat: bool,
    actions: bool,
    skip_opportunity_review: bool,
    expanded: bool,
    editing: Option<(PromptTarget, Entity<Editor>)>,
}

#[derive(Clone, Copy)]
enum PromptTarget {
    Role(Role),
    Coach { enabled: bool },
}

impl PromptTarget {
    fn save(self, root: &Path, text: &str) -> anyhow::Result<()> {
        match self {
            Self::Role(role) => role.save(root, text),
            Self::Coach { enabled } => CoachPreferences {
                enabled,
                prompt: text.trim().to_owned(),
            }
            .save(root),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AddPage {
    Recent,
    Menu,
    Meetings,
    Brain,
    Selected,
}

const PICKER_WIDTH: Pixels = px(316.);
const ADD_WIDTH: Pixels = px(220.);
const PICKER_GAP: Pixels = px(6.);

#[derive(Clone, Copy)]
pub(super) struct PickerSpace {
    pub(super) left: bool,
    extra: Pixels,
}

impl PickerSpace {
    fn new(bounds: Bounds<Pixels>, screen_width: Pixels) -> Self {
        // Leave room for the composer's inset and the menu shadow.
        let right = ADD_WIDTH + PICKER_GAP + PICKER_WIDTH + px(44.) - MENU_WIDTH;
        let left =
            bounds.right() + right > screen_width && bounds.left() >= PICKER_WIDTH + PICKER_GAP;
        Self {
            left,
            extra: if left {
                PICKER_WIDTH + PICKER_GAP
            } else {
                right
            },
        }
    }
}

struct SourceFilter {
    editor: Entity<Editor>,
    _subscription: gpui::Subscription,
}

#[derive(Default)]
pub(super) struct Sources {
    filter: Option<SourceFilter>,
    pending: Option<(AddPage, gpui::Task<()>)>,
    page: Option<AddPage>,
    auto: bool,
    pub(super) selected: Vec<String>,
    pub(super) scopes: Vec<super::quick_actions::Scope>,
    matches: Vec<String>,
    search: Option<gpui::Task<()>>,
    message: Option<&'static str>,
}

impl Sources {
    pub(super) fn auto(&self) -> bool {
        self.auto
    }

    pub(super) fn attachment(&self) -> Option<String> {
        (!self.selected.is_empty()).then(|| self.selected.join("\n\n"))
    }

    fn query(&self, cx: &App) -> String {
        self.filter
            .as_ref()
            .map(|filter| filter.editor.read(cx).text(cx).trim().to_lowercase())
            .unwrap_or_default()
    }

    pub(super) fn selection_index(&self, text: &str) -> Option<usize> {
        // A search hit and a recent note can show different excerpts of one file.
        let header = text.lines().next();
        self.selected.iter().position(|source| {
            source == text
                || (header.is_some_and(|name| name.ends_with(".md"))
                    && source.lines().next() == header)
        })
    }

    pub(super) fn toggle(&mut self, text: &str) {
        self.auto = false;
        if let Some(index) = self.selection_index(text) {
            let removed = self.selected.remove(index);
            self.scopes.retain(|scope| scope.excerpt != removed);
        } else if self.selected.len() < 3 {
            self.selected.push(text.to_owned());
        }
    }

    fn label(&self) -> Option<&'static str> {
        if !self.scopes.is_empty() {
            return Some(match self.selected.len() {
                1 => "1 source",
                2 => "2 sources",
                _ => "3 sources",
            });
        }
        match self.selected.len() {
            0 => self.auto.then_some("Auto search"),
            1 => Some("1 note"),
            2 => Some("2 notes"),
            _ => Some("3 notes"),
        }
    }
}

fn source_label(header: &str) -> (&str, Option<&str>) {
    if let Some((prefix, time)) = header.rsplit_once(" · ")
        && let Some((title, date)) = prefix.rsplit_once(" · ")
        && date.contains(',')
        && time.contains(':')
    {
        return (title, header.get(title.len() + " · ".len()..));
    }
    (header.rsplit('/').next().unwrap_or(header), None)
}

fn brief_source(work: &dot_work::Work) -> Option<String> {
    let meeting = work.meeting.as_ref()?;
    if work.status != dot_work::Status::Ready {
        return None;
    }
    let mut sections = work
        .sections
        .iter()
        .filter(|section| section.kind() != "Scorecard" && !section.body.trim().is_empty())
        .collect::<Vec<_>>();
    sections.sort_by_key(|section| std::cmp::Reverse((section.author == "You", section.at)));
    if sections.is_empty() {
        return None;
    }
    let mut body = format!(
        "{} · {}\n",
        meeting.title,
        meeting.start.format("%b %-d, %Y · %-I:%M %p")
    );
    for section in sections {
        body.push_str(&format!(
            "\n{}\n{}\n",
            section.kind(),
            section.body.chars().take(850).collect::<String>()
        ));
        if body.len() >= 2000 {
            break;
        }
    }
    body.truncate(body.floor_char_boundary(2000));
    Some(body)
}

impl Role {
    pub(super) fn face(self) -> worker_faces::Face {
        worker_faces::FACES[match self {
            Self::Brainz => 4,
            Self::Meetings => 0,
            Self::Strategy => 1,
            Self::Coding => 3,
        }]
    }
    pub(super) fn badge(self, id: impl Into<gpui::ElementId>, width: f32) -> Stateful<Div> {
        div()
            .id(id)
            .flex_none()
            .aria_label(self.name())
            .tooltip(Tooltip::text(format!(
                "{} · {}",
                self.name(),
                self.detail()
            )))
            .child(
                self.face()
                    .portrait(None)
                    .render(width)
                    .debug_selector(move || format!("specialist-{}", self.name())),
            )
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Brainz => "Questions and drafts",
            Self::Meetings => "Prep, decisions and follow-ups",
            Self::Strategy => "Tradeoffs and recommendations",
            Self::Coding => "Review code and suggest patches",
        }
    }
}

fn requests_research(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    if [
        "no tools",
        "without tools",
        "no external",
        "offline",
        "no connectors",
        "without external",
        "use only",
        "based only",
        "only use",
        "hypothetical",
        "synthetic",
        "fictional",
        "mock data",
        "do not use",
        "don't use",
        "don’t use",
        "never use",
        "only the supplied",
        "only the provided",
        "from this",
        "attached only",
        "these notes",
        "using this",
        "no other sources",
        "do not access",
        "without accessing",
    ]
    .iter()
    .any(|limit| text.contains(limit))
    {
        return false;
    }
    if text.contains("slack.com/archives/") || codex_work::tools::slack::compose_request(&text) {
        return false;
    }
    if codex_work::market::topic(&text).is_some() {
        return true;
    }
    text.split(['.', '!', '?', '\n', ';']).any(|sentence| {
        let words = sentence
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .filter(|word| !matches!(*word, "" | "available" | "the" | "our" | "my" | "paired"))
            .collect::<Vec<_>>();
        if words.iter().any(|word| {
            matches!(
                *word,
                "no" | "never"
                    | "without"
                    | "avoid"
                    | "not"
                    | "don"
                    | "exclude"
                    | "tutorial"
                    | "example"
                    | "hypothetical"
            )
        }) {
            return false;
        }
        let has = |terms: &[&str]| words.iter().any(|word| terms.contains(word));
        let discovery = has(&[
            "research",
            "investigate",
            "find",
            "prioritize",
            "analyze",
            "identify",
        ]) && has(&[
            "adoption",
            "expansion",
            "activation",
            "retention",
            "churn",
            "roadmap",
            "opportunities",
            "opportunity",
        ]) && !has(&[
            "draft",
            "rewrite",
            "brainstorm",
            "template",
            "explain",
            "define",
            "example",
            "examples",
        ]);
        if discovery || codex_work::prompts::growth_update(sentence) {
            return true;
        }
        words.iter().enumerate().any(|(index, verb)| {
            let source = &words[index + 1..];
            let named = matches!(
                source,
                ["mixpanel" | "looker" | "salesforce", ..]
                    | ["google", "docs" | "sheets" | "slides" | "drive", ..]
                    | ["brain", "notes", ..]
            );
            named
                && (matches!(
                    *verb,
                    "use" | "using" | "search" | "query" | "check" | "read"
                ) || matches!(*verb, "from" | "in" | "with" | "via")
                    && words[..index].iter().any(|word| {
                        matches!(
                            *word,
                            "compare" | "pull" | "find" | "get" | "measure" | "analyze" | "look"
                        )
                    }))
        })
    })
}

pub(super) fn requests_action(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    if [
        "slack",
        "no tools",
        "without",
        "offline",
        "no external",
        "don't",
        "don’t",
        "do not",
        "only",
        "example",
        "hypothetical",
        "draft",
    ]
    .iter()
    .any(|term| lower.contains(term))
    {
        return false;
    }
    let request = lower
        .strip_prefix("can you ")
        .or_else(|| lower.strip_prefix("could you "))
        .unwrap_or(&lower);
    let request = request.strip_prefix("please ").unwrap_or(request);
    let words: Vec<_> = request.split(|ch: char| !ch.is_alphanumeric()).collect();
    if matches!(
        words.first(),
        Some(&("move" | "reschedule" | "shift" | "push"))
    ) && words.iter().any(|word| {
        matches!(
            *word,
            "meeting" | "invite" | "event" | "sync" | "appointment" | "standup" | "call"
        )
    }) {
        return true;
    }
    [
        "create a jira ticket",
        "file a jira issue",
        "open a github issue",
        "create a google doc",
        "create a google sheet",
        "schedule a meeting",
        "schedule a follow-up",
        "schedule a follow up",
        "watch this pr",
        "remind me ",
    ]
    .iter()
    .any(|intent| request.starts_with(intent))
}

impl Composer {
    pub(super) fn connected(&self) -> bool {
        self.actions
    }
    pub(super) fn plan(&self, text: &str) -> Plan {
        self.route(text, true)
    }

    fn route(&self, text: &str, paired: bool) -> Plan {
        let automatic = !self.actions && self.lead.is_none();
        let research = self.actions && self.lead == Some(Role::Strategy);
        if paired
            && !self.quick_chat
            && (automatic || research)
            && self.reviewer.is_none()
            && !self.sources.auto
            && self.sources.selected.is_empty()
        {
            match opportunity::intent(text) {
                Intent::Discovery if !requests_action(text) => {
                    return Plan {
                        actions: true,
                        lead: Role::Strategy,
                        reviewer: (!self.skip_opportunity_review
                            && !opportunity::skip_review(text))
                        .then_some(Role::Coding),
                    };
                }
                Intent::Private if automatic => {
                    return Plan {
                        actions: false,
                        lead: Role::infer(text),
                        reviewer: None,
                    };
                }
                _ => {}
            }
        }
        if paired
            && !self.quick_chat
            && !self.actions
            && self.lead.is_none()
            && self.reviewer.is_none()
            && !self.sources.auto
            && self.sources.selected.is_empty()
        {
            let writing = requests_action(text);
            if writing || requests_research(text) {
                return Plan {
                    actions: true,
                    lead: if writing {
                        Role::Brainz
                    } else {
                        Role::Strategy
                    },
                    reviewer: None,
                };
            }
        }
        let lead = self.lead.unwrap_or_else(|| Role::infer(text));
        Plan {
            actions: self.actions,
            lead: if self.actions {
                self.lead.unwrap_or(Role::Brainz)
            } else {
                lead
            },
            reviewer: self.reviewer.filter(|r| *r != lead),
        }
    }
}

impl MenuView {
    fn local_command(&self) -> bool {
        self.dot_inbox
            .as_ref()
            .is_some_and(|inbox| inbox.mode == DotMode::Codex)
    }

    pub(super) fn catch_up(
        &mut self,
        text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use codex_work::catch_up::{REQUEST, project};
        let Some(pin) = project(&self.projects, text.as_deref().unwrap_or(REQUEST)) else {
            self.error =
                Some("Choose a project in Settings or ask “Catch me up on Growth”.".into());
            cx.notify();
            return;
        };
        let id = pin.id.clone();
        self.dot_expanded = true;
        self.submit_dot_command(
            DotMode::Codex,
            DotCommand::Start {
                plan: Some(Plan {
                    lead: Role::Strategy,
                    actions: false,
                    reviewer: None,
                }),
                worker_slot: None,
                meeting: None,
                prep_key: None,
                series_key: None,
                note: None,
                project_id: Some(id),
                instruction: REQUEST.into(),
            },
            None,
            text,
            window,
            cx,
        );
    }

    pub(super) fn send_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sources_current(cx) {
            return;
        }
        if self.dismiss_add_menu(window, cx) {
            return;
        }
        let text = self.editor.read(cx).text(cx).trim().to_owned();
        if self.images.blocked()
            || text.is_empty()
            || self.closing
            || self.command.editing.is_some()
        {
            return;
        }
        if text == opportunity::PREFIX.trim() {
            self.error = Some("Add a goal or describe where people are getting stuck.".into());
            cx.notify();
            return;
        }
        if !self.images.items.is_empty()
            || native_capture::demo_command(&text)
            || self.command.quick_chat
            || self
                .dot_inbox
                .as_ref()
                .is_some_and(|inbox| inbox.mode == DotMode::Bridge)
        {
            self.ask_question(window, cx);
            return;
        }
        if !self.local_command()
            || !self.dot_online
            || !self.same_brain(cx)
            || self.ask.read(cx).provider != brainz_ai::AvatarProvider::current()
        {
            self.error = Some("Reconnect the current Brain and provider before starting.".into());
            cx.notify();
            return;
        }
        if self.command.sources.selected.is_empty()
            && !self.command.actions
            && codex_work::catch_up::requested(&text)
        {
            self.catch_up(Some(text), window, cx);
            return;
        }
        self.dot_expanded = true;
        self.submit_dot_command(
            DotMode::Codex,
            DotCommand::Start {
                plan: Some(self.command.route(&text, self.brain.is_some())),
                worker_slot: None,
                meeting: None,
                prep_key: None,
                series_key: None,
                note: self.command.sources.attachment(),
                project_id: self.projects.selected.clone(),
                instruction: text.clone(),
            },
            None,
            Some(text),
            window,
            cx,
        );
    }

    pub(super) fn update_picker_space(&mut self, window: &Window, cx: &mut Context<Self>) {
        let open = self.brain.is_some()
            && matches!(
                self.command.sources.page,
                Some(AddPage::Menu | AddPage::Recent | AddPage::Meetings | AddPage::Brain)
            );
        if open == self.picker_space.is_some() {
            return;
        }
        let space = if open {
            let width = window
                .display(cx)
                .map_or(MENU_WIDTH, |display| display.bounds().size.width);
            let space = PickerSpace::new(window.bounds(), width);
            self.picker_space = Some(space);
            space
        } else if let Some(space) = self.picker_space.take() {
            space
        } else {
            return;
        };
        let handle = window.window_handle();
        let shift = if !space.left {
            px(0.)
        } else if open {
            -space.extra
        } else {
            space.extra
        };
        let width = if open {
            MENU_WIDTH + space.extra
        } else {
            MENU_WIDTH
        };
        // Resize only the transparent backing window. Keep the visible panel
        // at its original screen position, including on secondary displays.
        cx.defer(move |cx| {
            native::place(
                handle,
                handle,
                point(shift, px(0.)),
                gpui::size(width, MENU_HEIGHT),
                cx,
            )
        });
    }

    fn open_sources(&mut self, target: AddPage, window: &mut Window, cx: &mut Context<Self>) {
        self.command.sources.pending = None;
        if target == AddPage::Recent {
            self.command.sources.page = Some(target);
            self.command.sources.filter = None;
            cx.notify();
            return;
        }
        if self.command.sources.page == Some(target) {
            return;
        }
        let editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text(
                if target == AddPage::Meetings {
                    "Search meeting notes…"
                } else {
                    "Search Brain notes…"
                },
                window,
                cx,
            );
            editor
        });
        let subscription = cx.subscribe(&editor, |this, _, event: &editor::EditorEvent, cx| {
            if matches!(event, editor::EditorEvent::BufferEdited) {
                if this.command.sources.page == Some(AddPage::Brain) {
                    this.find_sources(cx);
                }
                cx.notify();
            }
        });
        window.focus(&editor.focus_handle(cx), cx);
        self.command.sources.filter = Some(SourceFilter {
            editor,
            _subscription: subscription,
        });
        self.command.sources.page = Some(target);
        self.command.sources.search = None;
        if target == AddPage::Brain {
            self.find_sources(cx);
        }
        cx.notify();
    }

    fn hover_sources(
        &mut self,
        target: AddPage,
        over: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sources = &mut self.command.sources;
        if !over {
            if sources
                .pending
                .as_ref()
                .is_some_and(|(page, _)| *page == target)
            {
                sources.pending = None;
            }
            return;
        }
        sources.pending = None;
        if sources.page == Some(target) {
            return;
        }
        // Let the pointer pass over the first row on the way to the second.
        sources.pending = Some((
            target,
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(160))
                    .await;
                this.update_in(cx, |this, window, cx| this.open_sources(target, window, cx))
                    .log_err();
            }),
        ));
    }

    fn find_sources(&mut self, cx: &mut Context<Self>) {
        let Some(brain) = self.brain.clone().filter(|_| self.same_brain(cx)) else {
            return;
        };
        let query = self.command.sources.query(cx);
        let target = self
            .projects
            .selected_pin()
            .and_then(|pin| pin.target.clone());
        self.command.sources.message = None;
        self.command.sources.matches.clear();
        self.command.sources.search = Some(cx.spawn(async move |this, cx| {
            if !query.is_empty() {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
            }
            let result = cx
                .background_spawn(async move {
                    if !query.is_empty() {
                        return proactive::search_picker(&brain, &query);
                    }
                    let mut hits = proactive::recent(&brain)?;
                    if let Some(path) =
                        target.filter(|path| path.extension().is_some_and(|ext| ext == "md"))
                    {
                        let text = crate::avatar_projects::note_text(&brain, &path)?;
                        hits.insert(0, format!("{}\n{}", path.display(), text));
                    }
                    Ok::<_, anyhow::Error>(hits)
                })
                .await;
            this.update(cx, |this, cx| {
                if !this.same_brain(cx) {
                    this.command.sources = Sources::default();
                    cx.notify();
                    return;
                }
                let sources = &mut this.command.sources;
                sources.search = None;
                match result {
                    Ok(mut hits) => {
                        for hit in &mut hits {
                            hit.truncate(hit.floor_char_boundary(2000));
                        }
                        sources.message = hits
                            .is_empty()
                            .then_some("No matching notes. Try a more specific request.");
                        sources.matches = hits;
                    }
                    Err(_) => sources.message = Some("Couldn’t read notes in this Brain."),
                }
                cx.notify();
            })
            .log_err();
        }));
        cx.notify();
    }

    pub(super) fn dismiss_add_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.command.sources.page.take().is_none() && self.command.avatar_choices.is_empty() {
            return false;
        }
        self.command.avatar_choices.clear();
        self.command.sources.filter = None;
        self.command.sources.pending = None;
        self.command.sources.search = None;
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
        true
    }

    fn dismiss_layer(&self, cx: &Context<Self>) -> impl IntoElement {
        gpui::deferred(
            gpui::anchored().position(point(px(0.), px(0.))).child(
                div()
                    .w(MENU_WIDTH + self.picker_space.map_or(px(0.), |space| space.extra))
                    .h(MENU_HEIGHT)
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.dismiss_add_menu(window, cx);
                        }),
                    ),
            ),
        )
        .with_priority(1)
    }

    fn composer_avatar(&self, lead: Role, cx: &Context<Self>) -> impl IntoElement {
        let choices = &self.command.avatar_choices;
        let colors = cx.theme().colors();
        let face = self
            .command
            .avatar
            .or_else(quick_capture::current_look)
            .map(worker_faces::Face::from_look)
            .unwrap_or_else(|| lead.face());
        let trigger = div()
            .id("ask-avatar")
            .debug_selector(|| "ask-avatar".into())
            .aria_label(format!("{} · Choose an avatar for this task", lead.name()))
            .relative()
            .flex_none()
            .cursor_pointer()
            .tab_index(0)
            .tab_stop(true)
            .rounded_md()
            .hover(|style| style.bg(colors.element_hover))
            .child(
                face.portrait(None)
                    .render(24.)
                    .debug_selector(move || format!("specialist-{}", lead.name())),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.command.avatar_choices = quick_capture::AvatarLook::choices();
                cx.notify();
            }));
        if choices.is_empty() {
            return trigger;
        }
        let menu = h_flex()
            .id("avatar-choices")
            .occlude()
            .p_1p5()
            .gap_1()
            .bg(colors.elevated_surface_background)
            .border_1()
            .border_color(colors.border)
            .rounded_xl()
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(choices.iter().copied().enumerate().map(|(index, look)| {
                h_flex()
                    .id(("avatar-choice", index))
                    .debug_selector(move || format!("avatar-choice-{index}"))
                    .size(px(46.))
                    .justify_center()
                    .rounded_lg()
                    .tab_index(0)
                    .tab_stop(true)
                    .aria_label(look.label())
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.element_hover))
                    .child(
                        worker_faces::Face::from_look(look)
                            .portrait(None)
                            .render(38.),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.command.avatar = Some(look);
                        this.dismiss_add_menu(window, cx);
                    }))
            }));
        trigger.child(self.dismiss_layer(cx)).child(
            gpui::deferred(
                gpui::anchored()
                    .offset(point(px(0.), px(28.)))
                    .snap_to_window_with_margin(px(10.))
                    .child(menu),
            )
            .with_priority(2),
        )
    }

    fn add_menu(&self, quick: bool, cx: &Context<Self>) -> impl IntoElement {
        let sources = &self.command.sources;
        let colors = cx.theme().colors();
        let mut trigger = div()
            .relative()
            .flex_none()
            .debug_selector(|| "ask-add".into())
            .child(
                IconButton::new("ask-plus", IconName::Plus)
                    .aria_label("Add images or notes")
                    .tooltip(Tooltip::text("Add images or notes"))
                    .toggle_state(sources.page.is_some())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.command.expanded = false;
                        this.command.sources.page = Some(AddPage::Menu);
                        cx.notify();
                    })),
            );
        let Some(page) = sources.page else {
            return trigger;
        };
        let left = self.picker_space.is_some_and(|space| space.left);
        let mut menu = v_flex()
            .id("ask-add-menu")
            .debug_selector(|| "ask-add-menu".into())
            .occlude()
            .flex_none()
            .w(if page == AddPage::Selected {
                PICKER_WIDTH
            } else {
                ADD_WIDTH
            })
            .p_1p5()
            .gap_0p5()
            .rounded_xl()
            .border_1()
            .border_color(colors.border)
            .bg(colors.elevated_surface_background)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if page != AddPage::Selected {
            let item = |id: &'static str, icon, title: &'static str| {
                h_flex()
                    .id(id)
                    .debug_selector(move || id.into())
                    .aria_label(title)
                    .w_full()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|row| row.bg(colors.element_hover))
                    .child(Icon::new(icon).size(IconSize::Small).color(Color::Muted))
                    .child(div().flex_1().child(Label::new(title)))
            };
            menu = menu.child(
                item("use-selection", IconName::Copy, "Use selected text").on_click(cx.listener(
                    |this, _, window, cx| {
                        let text = this.editor.update(cx, |editor, cx| {
                            let range = editor
                                .selections
                                .newest::<editor::MultiBufferOffset>(&editor.display_snapshot(cx))
                                .range();
                            editor
                                .text(cx)
                                .get(range.start.0..range.end.0)
                                .unwrap_or_default()
                                .to_owned()
                        });
                        this.dismiss_add_menu(window, cx);
                        this.preview_selection(text, false, window, cx);
                    },
                )),
            );
            menu = menu.child(
                item(
                    "paste-selection",
                    IconName::Copy,
                    "Paste into Quick Actions",
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.dismiss_add_menu(window, cx);
                    let text = cx
                        .read_from_clipboard()
                        .and_then(|item| item.text())
                        .unwrap_or_default();
                    this.preview_selection(text, false, window, cx);
                })),
            );
            menu = menu.child(
                item("ask-upload", IconName::Image, "Add images…")
                    .tooltip(Tooltip::text("Opens Quick chat · Paste ⌘V or drop images"))
                    .when(!self.images.can_add(), |row| row.opacity(0.5))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dismiss_add_menu(window, cx);
                        chat_images::choose_images(this, window, cx);
                    })),
            );
            if self.brain.is_some() {
                for (id, icon, title, target) in [
                    (
                        "add-recent",
                        IconName::HistoryRerun,
                        "Recent",
                        AddPage::Recent,
                    ),
                    (
                        "add-meeting",
                        IconName::BrainzCalendar,
                        "Meeting notes",
                        AddPage::Meetings,
                    ),
                    (
                        "add-brain",
                        IconName::FileMarkdown,
                        "Brain notes",
                        AddPage::Brain,
                    ),
                ] {
                    menu = menu.child(
                        item(id, icon, title)
                            .when(page == target, |row| row.bg(colors.element_selected))
                            .child(
                                Icon::new(if left {
                                    IconName::ChevronLeft
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(IconSize::XSmall)
                                .color(Color::Muted),
                            )
                            .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                                this.hover_sources(target, *over, window, cx);
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_sources(target, window, cx);
                            })),
                    );
                }
                if quick && sources.selected.is_empty() {
                    menu = menu
                        .child(div().h_px().bg(colors.border_variant).mx_2().my_1())
                        .child(
                            item("auto-search", IconName::MagnifyingGlass, "Auto search")
                                .when(sources.auto, |row| {
                                    row.child(Icon::new(IconName::Check).size(IconSize::Small))
                                })
                                .tooltip(Tooltip::text(
                                    "Include matching Brain notes with each Quick chat question",
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.command.sources.auto = !this.command.sources.auto;
                                    this.dismiss_add_menu(window, cx);
                                })),
                        );
                }
            }
        } else {
            menu = menu.child(self.source_picker(page, quick, cx));
        }
        let picking = matches!(page, AddPage::Recent | AddPage::Meetings | AddPage::Brain);
        let menus = h_flex()
            .items_start()
            .gap(PICKER_GAP)
            .when(left, |row| row.flex_row_reverse())
            .child(menu)
            .when(picking, |row| {
                row.child(
                    div()
                        .id("source-picker")
                        .debug_selector(|| "source-picker".into())
                        .occlude()
                        .flex_none()
                        .w(PICKER_WIDTH)
                        .p_1p5()
                        .rounded_xl()
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.elevated_surface_background)
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(self.source_picker(page, quick, cx)),
                )
            });
        let offset = if left && picking {
            -(PICKER_WIDTH + PICKER_GAP)
        } else {
            px(0.)
        };
        // Draw above Work without resizing the pinned composer. The dismiss
        // layer keeps an outside click from activating a task beneath the menu.
        trigger = trigger.child(self.dismiss_layer(cx));
        trigger.child(
            gpui::deferred(
                gpui::anchored()
                    .offset(point(offset, px(32.)))
                    .snap_to_window_with_margin(px(10.))
                    .child(menus),
            )
            .with_priority(2),
        )
    }

    fn source_picker(&self, page: AddPage, quick: bool, cx: &Context<Self>) -> AnyElement {
        let sources = &self.command.sources;
        let query = sources.query(cx);
        let (title, choices) = match page {
            AddPage::Recent => {
                return self
                    .recent_panel(true, cx)
                    .unwrap_or_else(|| div().into_any_element());
            }
            AddPage::Meetings => (
                "Meeting notes",
                self.dot_inbox
                    .iter()
                    .flat_map(|inbox| inbox.items.iter())
                    .filter(|work| self.projects.includes(work.project_id.as_deref()))
                    .filter_map(brief_source)
                    .filter(|source| {
                        let text = source.to_lowercase();
                        query.split_whitespace().all(|word| text.contains(word))
                    })
                    .take(if query.is_empty() { 12 } else { 32 })
                    .collect::<Vec<_>>(),
            ),
            AddPage::Brain => ("Brain notes", sources.matches.clone()),
            AddPage::Selected => ("Attached sources", sources.selected.clone()),
            AddPage::Menu => return div().into_any_element(),
        };
        let mut panel = v_flex().gap_1().child(
            h_flex()
                .gap_1()
                .child(Label::new(title))
                .child(div().flex_1())
                .child(Button::new("sources-done", "Done").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.dismiss_add_menu(window, cx);
                    },
                ))),
        );
        if let Some(filter) = &sources.filter {
            let colors = cx.theme().colors();
            panel = panel.child(
                h_flex()
                    .debug_selector(|| "note-search".into())
                    .rounded_md()
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.element_background)
                    .gap_1()
                    .p_1p5()
                    .child(
                        Icon::new(IconName::MagnifyingGlass)
                            .size(IconSize::Small)
                            .color(Color::Muted),
                    )
                    .child(div().flex_1().min_w_0().child(filter.editor.clone()))
                    .when(!query.is_empty(), |row| {
                        row.child(
                            IconButton::new("clear-search", IconName::Close)
                                .aria_label("Clear search")
                                .icon_size(IconSize::XSmall)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(filter) = &this.command.sources.filter {
                                        filter.editor.update(cx, |editor, cx| {
                                            editor.set_text("", window, cx)
                                        });
                                        window.focus(&filter.editor.focus_handle(cx), cx);
                                    }
                                })),
                        )
                    }),
            );
        }
        if choices.is_empty() {
            let message = match page {
                AddPage::Brain if sources.search.is_some() => "Searching…",
                AddPage::Brain => sources.message.unwrap_or("No matching notes."),
                AddPage::Meetings if !query.is_empty() => "No matching meeting notes.",
                AddPage::Meetings => "No recent meeting notes in this project.",
                _ => "No notes attached.",
            };
            return panel
                .child(div().p_2().child(small(message)))
                .into_any_element();
        }
        let mut items = v_flex()
            .id("source-list")
            .max_h(px(228.))
            .overflow_y_scroll()
            .gap_1();
        for (index, text) in choices.into_iter().enumerate() {
            let selection = sources.selection_index(&text);
            let selected = selection.is_some();
            let text = selection
                .and_then(|index| sources.selected.get(index))
                .cloned()
                .unwrap_or(text);
            let disabled = !selected && sources.selected.len() >= 3;
            let (header, body) = text.split_once('\n').unwrap_or((&text, ""));
            let (title, detail) = source_label(header);
            let colors = cx.theme().colors();
            items = items.child(
                h_flex()
                    .id(("source", index))
                    .debug_selector(move || format!("note-choice-{index}"))
                    .flex_none()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .when(disabled, |row| row.opacity(0.5))
                    .when(!disabled, |row| {
                        row.cursor_pointer()
                            .hover(|row| row.bg(colors.element_hover))
                    })
                    .aria_label(header.to_owned())
                    .child(
                        Icon::new(if selected {
                            IconName::Check
                        } else {
                            IconName::Plus
                        })
                        .size(IconSize::Small)
                        .color(if selected {
                            Color::Accent
                        } else {
                            Color::Muted
                        }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(Label::new(title.to_owned()).color(Color::Default).map(
                                |label| {
                                    if title.ends_with(".md") {
                                        label.truncate_middle()
                                    } else {
                                        label.truncate()
                                    }
                                },
                            ))
                            .when_some(detail, |row, date| row.child(small(date.to_owned())))
                            .when(selected, |row| {
                                row.child(
                                    small(body.to_owned())
                                        .when(page != AddPage::Selected, |label| {
                                            label.line_clamp(3)
                                        }),
                                )
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if page == AddPage::Brain
                            && !selected
                            && !disabled
                            && let Some(header) = text.lines().next()
                        {
                            this.note_activity(Path::new(header), true, cx);
                        }
                        this.command.sources.toggle(&text);
                        cx.notify();
                    })),
            );
        }
        panel = panel.child(items);
        let message = if sources.selected.len() >= 3 {
            "3 notes attached. Remove one to add another."
        } else if quick {
            "Selected excerpts go to your chat provider."
        } else {
            "Selected excerpts stay with this task."
        };
        panel
            .child(div().p_1().child(small(message)))
            .into_any_element()
    }

    fn edit_prompt(&mut self, target: PromptTarget, window: &mut Window, cx: &mut Context<Self>) {
        let loaded = match target {
            PromptTarget::Role(role) => role.load(&self.dot_root).map(|text| (target, text)),
            PromptTarget::Coach { .. } => CoachPreferences::load(&self.dot_root).map(|settings| {
                (
                    PromptTarget::Coach {
                        enabled: settings.enabled,
                    },
                    settings.prompt,
                )
            }),
        };
        match loaded {
            Ok((target, text)) => {
                let editor = cx.new(|cx| {
                    let mut ed = Editor::auto_height(3, 8, window, cx);
                    ed.set_text(text, window, cx);
                    ed
                });
                window.focus(&editor.focus_handle(cx), cx);
                self.command.editing = Some((target, editor));
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    fn role_editor(
        &self,
        target: PromptTarget,
        editor: &Entity<Editor>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (role, title) = match target {
            PromptTarget::Role(role) => (role, format!("{} instructions", role.name())),
            PromptTarget::Coach { .. } => (Role::Meetings, "Live Interview Coach".into()),
        };
        let field = editor.clone();
        let reset = editor.clone();
        v_flex()
            .gap_2()
            .p_2()
            .rounded_xl()
            .bg(cx.theme().colors().element_background)
            .child(
                h_flex()
                    .gap_2()
                    .child(role.face().portrait(None).render(30.))
                    .child(
                        Label::new(title)
                            .weight(gpui::FontWeight::SEMIBOLD),
                    ),
            )
            .when_some(match target {
                PromptTarget::Coach { enabled } => Some(enabled),
                _ => None,
            }, |panel, enabled| {
                panel.child(h_flex().gap_2()
                    .child(Label::new("AI follow-ups").size(LabelSize::Small))
                    .child(ui::Switch::new("coach-enabled", enabled.into())
                        .aria_label("AI interview follow-ups")
                        .on_click(cx.listener(|this, state: &ui::ToggleState, _, cx| {
                            if let Some((PromptTarget::Coach { enabled }, _)) = &mut this.command.editing {
                                *enabled = *state == ui::ToggleState::Selected;
                                cx.notify();
                            }
                        }))))
                    .child(small("With Auto-prep, sends interview details and short transcript excerpts to your selected AI. Off keeps questions on this Mac."))
            })
            .child(editor.clone())
            .child(
                Label::new("Saved on this Mac for this Brain.")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(Button::new("reset-role", "Default").on_click(cx.listener(
                        move |_, _, window, cx| {
                            let text = match target {
                                PromptTarget::Role(role) => role.instructions().to_owned(),
                                PromptTarget::Coach { .. } => CoachPreferences::default().prompt,
                            };
                            reset.update(cx, |ed, cx| ed.set_text(text, window, cx));
                        },
                    )))
                    .child(div().flex_1())
                    .child(Button::new("cancel-role", "Cancel").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.command.editing = None;
                            cx.notify();
                        },
                    )))
                    .child(
                        Button::new("save-role", "Save")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.same_brain(cx) || !this.local_command() {
                                    this.error = Some("Reopen this Brain before saving.".into());
                                } else if let Err(e) =
                                    target.save(&this.dot_root, &field.read(cx).text(cx))
                                {
                                    this.error = Some(e.to_string());
                                } else {
                                    this.command.editing = None;
                                    this.error = None;
                                }
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn command_center(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let local = self.local_command();
        if local && let Some((role, ed)) = &self.command.editing {
            return self.role_editor(*role, ed, cx);
        }
        let text = self.editor.read(cx).text(cx);
        let plan = self.command.route(&text, self.brain.is_some());
        let colors = cx.theme().colors();
        let attached = !self.images.items.is_empty();
        let quick = attached || !local || self.command.quick_chat;
        let lead = if quick { Role::Brainz } else { plan.lead };
        let send_disabled = self.dot_submitting
            || self.images.blocked()
            || text.trim().is_empty()
            || ((attached || !native_capture::demo_command(&text))
                && if quick {
                    !self.ask.read(cx).configured()
                } else {
                    !self.dot_online
                });
        let mut panel = v_flex()
            .gap_2()
            .p_2()
            .rounded(px(18.))
            .border_1()
            .border_color(if self.editor.focus_handle(cx).is_focused(window) {
                gpui::rgb(0xf6d779).into()
            } else {
                colors.border_variant
            })
            .bg(colors.element_background)
            .id("quick-chat-composer")
            .capture_action(cx.listener(chat_images::paste))
            .on_drop(cx.listener(chat_images::drop_files))
            .on_drop(cx.listener(chat_images::drop_text))
            .child(
                div().px_1().pt_1().w_full().child(
                    div()
                        .debug_selector(|| "ask-prompt".into())
                        .w_full()
                        .child(self.editor.clone()),
                ),
            )
            .children(self.images.row(cx))
            .child(
                h_flex()
                    .gap_1()
                    .child(self.add_menu(quick, cx))
                    .child(self.composer_avatar(lead, cx))
                    .when(
                        local
                            && !attached
                            && (self.command.quick_chat
                                || self.command.actions
                                || self.command.lead.is_some()),
                        |row| {
                            row.child(
                                Button::new(
                                    "clear-override",
                                    if quick {
                                        "Quick chat".to_owned()
                                    } else {
                                        plan.label()
                                    },
                                )
                                .size(ButtonSize::Compact)
                                .end_icon(Icon::new(IconName::Close).size(IconSize::XSmall))
                                .tooltip(Tooltip::text("Return to automatic routing"))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let sources = std::mem::take(&mut this.command.sources);
                                        this.command = Composer {
                                            sources,
                                            ..Default::default()
                                        };
                                        cx.notify();
                                    },
                                )),
                            )
                        },
                    )
                    .child(div().flex_1())
                    .when_some(self.command.sources.label(), |row, label| {
                        row.child(
                            Button::new("attached-context", label)
                                .size(ButtonSize::Compact)
                                .label_size(LabelSize::Small)
                                .tooltip(Tooltip::text(if self.command.sources.auto {
                                    "Turn off automatic Brain search"
                                } else {
                                    "Review attached notes"
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.command.sources.auto {
                                        this.command.sources.auto = false;
                                    } else {
                                        this.command.sources.page = Some(AddPage::Selected);
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .debug_selector(|| "ask-send".into())
                            .flex_none()
                            .rounded_full()
                            .bg(if send_disabled {
                                colors.element_hover
                            } else {
                                gpui::rgb(0xf6d779).into()
                            })
                            .child(
                                IconButton::new("ask-submit", IconName::ArrowUp)
                                    .when(!send_disabled, |button| {
                                        button
                                            .hover_background(gpui::rgb(0xffe699).into())
                                            .active_background(gpui::rgb(0xecc663).into())
                                    })
                                    .icon_color(if send_disabled {
                                        Color::Muted
                                    } else {
                                        Color::Custom(gpui::rgb(0x292620).into())
                                    })
                                    .aria_label("Send request")
                                    .tooltip(Tooltip::text("Send  ↵"))
                                    .disabled(send_disabled)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.send_command(window, cx)
                                    })),
                            ),
                    ),
            );
        if plan.actions
            && !quick
            && plan.lead == Role::Strategy
            && opportunity::intent(&text) == Intent::Discovery
        {
            panel = panel.child(
                h_flex()
                    .gap_1()
                    .child(
                        Label::new("Opportunity · Read only")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .when(!opportunity::skip_review(&text), |row| {
                        row.child(
                            Button::new("opportunity-review", "Coding review")
                                .toggle_state(plan.reviewer.is_some())
                                .tooltip(Tooltip::text(
                                    "Use a second run to check feasibility and evidence. No tools.",
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.command.skip_opportunity_review =
                                        !this.command.skip_opportunity_review;
                                    cx.notify();
                                })),
                        )
                    }),
            );
        } else if plan.actions && !quick {
            panel = panel.child(
                Label::new(if plan.lead == Role::Strategy {
                    if codex_work::market::topic(&text).is_some() {
                        "Market intelligence · Read only"
                    } else {
                        "Connected research · Read only"
                    }
                } else {
                    "Connected tools · Review before sharing"
                })
                .size(LabelSize::Small)
                .color(Color::Muted),
            );
        }
        panel.into_any_element()
    }

    pub(super) fn agent_settings(&self, cx: &Context<Self>) -> AnyElement {
        let mut panel = v_flex().gap_1().child(
            Button::new("agent-settings", "Agents and prompts")
                .end_icon(
                    Icon::new(if self.command.expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(IconSize::XSmall),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.command.expanded = !this.command.expanded;
                    cx.notify();
                })),
        );
        if !self.command.expanded {
            return panel.into_any_element();
        }
        let colors = cx.theme().colors();
        if self.brain.is_some()
            && self.local_command()
            && self.images.items.is_empty()
            && self.command.sources.selected.is_empty()
        {
            panel = panel.child(Button::new("discover-opportunity", "Find a product opportunity")
                .tooltip(Tooltip::text("Research a product change and try a prototype. Edit your request before sending."))
                .on_click(cx.listener(|this, _, window, cx| {
                    let text = this.editor.read(cx).text(cx);
                    if !text.starts_with(opportunity::PREFIX) {
                        this.editor.update(cx, |editor,cx| editor.set_text(format!("{}{text}",opportunity::PREFIX),window,cx));
                    }
                    this.command = Composer::default();
                    window.focus(&this.editor.focus_handle(cx),cx);
                    cx.notify();
                })));
        }
        let quick = self.command.quick_chat;
        let plan = self.command.plan(&self.editor.read(cx).text(cx));
        panel = panel.child(
            h_flex()
                .gap_1()
                .border_t_1()
                .border_color(colors.border_variant)
                .pt_1()
                .child(
                    Button::new("auto", "Auto")
                        .toggle_state(!quick && !plan.actions && self.command.lead.is_none())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.command.lead = None;
                            this.command.reviewer = None;
                            this.command.quick_chat = false;
                            this.command.actions = false;
                            this.command.expanded = false;
                            this.command.sources.auto = false;
                            window.focus(&this.editor.focus_handle(cx), cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("connected-actions", "Actions")
                        .toggle_state(self.command.actions && self.command.lead.is_none())
                        .tooltip(Tooltip::text("Use connected tools, watch for changes or schedule follow-ups. Review before sharing."))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.command = Composer { actions: true, ..Default::default() };
                            window.focus(&this.editor.focus_handle(cx), cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("research", "Research")
                        .toggle_state(plan.actions && plan.lead==Role::Strategy)
                        .tooltip(Tooltip::text("Compare customer feedback, usage and backlog evidence. Read only."))
                        .on_click(cx.listener(|this,_,window,cx|{
                            this.command=Composer {actions:true,lead:Some(Role::Strategy),..Default::default()};
                            window.focus(&this.editor.focus_handle(cx),cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("quick-chat", "Quick chat")
                        .toggle_state(quick)
                        .tooltip(Tooltip::text(
                            "Search connected Brains with each question",
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.command.quick_chat = true;
                            this.command.sources.auto = this.command.sources.selected.is_empty();
                            this.command.expanded = false;
                            this.command.reviewer = None;
                            window.focus(&this.editor.focus_handle(cx), cx);
                            cx.notify();
                        })),
                ),
        );
        if self.editor.read(cx).text(cx).trim().is_empty()
            && self.images.items.is_empty()
            && self.command.sources.selected.is_empty()
            && self.brain.is_some()
            && self.local_command()
        {
            let mut examples = h_flex().gap_1();
            for (id, label, prompt) in [
                (
                    "market-onboarding",
                    "Onboarding flows",
                    "Find me great onboarding flow inspiration",
                ),
                (
                    "market-pls",
                    "PLS triggers",
                    "Find me great product-led sales triggers",
                ),
            ] {
                examples = examples.child(Button::new(id, label).aria_label(prompt).on_click(
                    cx.listener(move |this, _, window, cx| {
                        if !this.editor.read(cx).text(cx).trim().is_empty() {
                            return;
                        }
                        // Route the final text on send, including any privacy
                        // constraints added after choosing this example.
                        this.command = Composer::default();
                        this.editor
                            .update(cx, |editor, cx| editor.set_text(prompt, window, cx));
                        window.focus(&this.editor.focus_handle(cx), cx);
                        cx.notify();
                    }),
                ));
            }
            panel = panel.child(small("Market intelligence")).child(examples);
        }
        let mut roles = v_flex().gap_1();
        if self.brain.is_some() && self.local_command() {
            roles = roles.child(
                Button::new("edit-live-interview-coach", "Live Interview Coach")
                    .start_icon(Icon::new(IconName::Pencil).size(IconSize::XSmall))
                    .tooltip(Tooltip::text(
                        "Customize live interview questions and AI access",
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.edit_prompt(PromptTarget::Coach { enabled: false }, window, cx)
                    })),
            );
        }
        for role in Role::ALL {
            let selected = plan.lead == role && !quick && !plan.actions;
            roles = roles.child(
                h_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .id(role.name())
                            .debug_selector(move || format!("agent-{}", role.name()))
                            .flex_1()
                            .min_w_0()
                            .p_1()
                            .rounded_lg()
                            .gap_2()
                            .cursor_pointer()
                            .when(selected, |row| row.bg(colors.element_selected))
                            .hover(|s| s.bg(colors.element_hover))
                            .child(role.face().portrait(None).render(32.))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        Label::new(role.name()).weight(gpui::FontWeight::SEMIBOLD),
                                    )
                                    .child(
                                        Label::new(if plan.reviewer == Some(role) {
                                            role.check().unwrap_or_default()
                                        } else {
                                            role.detail()
                                        })
                                        .size(LabelSize::Small)
                                        .color(Color::Muted)
                                        .truncate(),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.command.lead = Some(role);
                                this.command.actions = false;
                                this.command.quick_chat = false;
                                this.command.sources.auto = false;
                                this.command.reviewer = None;
                                this.command.expanded = false;
                                window.focus(&this.editor.focus_handle(cx), cx);
                                cx.notify();
                            })),
                    )
                    .when(
                        !selected && !quick && !plan.actions && role.check().is_some(),
                        |row| {
                            row.child(
                                IconButton::new(
                                    SharedString::from(format!("review-{}", role.name())),
                                    if plan.reviewer == Some(role) {
                                        IconName::Check
                                    } else {
                                        IconName::Plus
                                    },
                                )
                                .aria_label(format!("Toggle {} review", role.name()))
                                .tooltip(Tooltip::text(format!(
                                    "{} · one extra run if needed",
                                    role.check().unwrap_or_default()
                                )))
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.command.lead = Some(plan.lead);
                                        this.command.reviewer =
                                            (plan.reviewer != Some(role)).then_some(role);
                                        window.focus(&this.editor.focus_handle(cx), cx);
                                        cx.notify();
                                    },
                                )),
                            )
                        },
                    )
                    .child(
                        IconButton::new(
                            SharedString::from(format!("edit-{}", role.name())),
                            IconName::Pencil,
                        )
                        .aria_label(format!("Edit {} instructions", role.name()))
                        .tooltip(Tooltip::text("Edit private instructions"))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.edit_prompt(PromptTarget::Role(role), window, cx)
                            },
                        )),
                    ),
            );
        }
        panel
            .child(
                div()
                    .id("avatar-roles")
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .child(roles),
            )
            .child(
                Label::new(if plan.actions {
                    "Manage connected sources in Crew settings."
                } else if quick {
                    "Choose sources or enable Auto search for this chat."
                } else if plan.reviewer.is_some() {
                    "If needed, a second run checks one passage against your request."
                } else {
                    "Only your request, role instructions and selected sources."
                })
                .size(LabelSize::Small)
                .color(Color::Muted),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opportunities_accept_different_goals_symptoms_and_constraints() {
        for request in [
            "Find me a high-impact opportunity to increase two-way texting adoption that doesn't require backend work.",
            "Front-end only. What could we change to reduce churn?",
            "How might we get more shops to try two-way texting?",
            "Our activation has stalled. Where should we focus?",
            "Customers aren’t using saved replies. What would you change?",
            "Any quick wins for retention without touching the API?",
            "How can we lift free-to-paid conversion with just copy changes?",
            "Where are new users getting stuck during onboarding? What should we try?",
            "Opportunity discovery · Help my team find value sooner",
            "Increase adoption. No backend changes.",
            "Get more technicians to attach inspection photos",
            "What would get more shops texting?",
            "Help more designers to publish their first library",
            "Find an opportunity in appointment scheduling",
            "We're losing people during signup. What's our best move?",
        ] {
            let plan = Composer::default().route(request, true);
            assert_eq!(
                plan,
                Plan {
                    lead: Role::Strategy,
                    actions: true,
                    reviewer: Some(Role::Coding)
                },
                "{request}"
            );
            assert!(!Composer::default().route(request, false).actions);
            let manual = Composer {
                lead: Some(Role::Brainz),
                ..Default::default()
            };
            assert!(!manual.plan(request).actions);
        }
    }

    #[test]
    fn opportunity_routing_respects_opt_outs_and_unrelated_requests() {
        for request in [
            "Rewrite this proposal to improve activation",
            "How might we improve conversion? Don’t use tools.",
            "Improve activation based only on these notes.",
            "Opportunity discovery · Reduce churn offline",
            "Brainstorm privately about improving retention",
            "How do I use this feature?",
            "Translate this onboarding experiment",
            "What was activation last week?",
            "Find opportunities with no external data",
            "Get more people to use it using only these numbers",
            "Help me get more data on yesterday's meeting",
        ] {
            assert!(
                !Composer::default().route(request, true).actions,
                "{request}"
            );
        }
        assert!(
            Composer::default()
                .plan("Boost retention, skip the review")
                .reviewer
                .is_none()
        );
        let skip = Composer {
            skip_opportunity_review: true,
            ..Default::default()
        };
        let plan = skip.plan("What should we try to improve retention?");
        assert!(plan.actions && plan.reviewer.is_none());
        let mut attached = Composer::default();
        attached.sources.toggle("Private notes");
        assert!(!attached.plan("How can we improve conversion?").actions);
    }

    #[test]
    fn calendar_moves_use_actions_only_on_direct_requests() {
        for text in [
            "Move my calendar invite to Friday",
            "Please reschedule our team sync",
        ] {
            assert!(Composer::default().route(text, true).actions);
            assert!(!Composer::default().route(text, false).actions);
        }
        for text in [
            "Draft a message to move my meeting",
            "Don't move the meeting",
            "Move this file",
        ] {
            assert!(!requests_action(text));
        }
    }

    #[test]
    fn action_requests_require_a_paired_brain_and_respect_private_work() {
        let composer = Composer::default();
        for prompt in [
            "Please create a Jira ticket for login",
            "Can you schedule a follow-up with Alex?",
        ] {
            assert_eq!(composer.route(prompt, true).label(), "Actions");
            assert!(!composer.route(prompt, false).actions);
        }
        for prompt in [
            "Explain how to create a Jira ticket",
            "Draft a Slack message",
            "Schedule a meeting without tools",
            "Create a Google doc offline",
        ] {
            assert!(!composer.route(prompt, true).actions);
        }
    }

    #[test]
    fn market_examples_route_to_read_only_research() {
        for request in [
            "find me great onboarding flow inspriration",
            "great PLS triggers",
            "Find me great product-led sales triggers",
            "Show checkout UX inspiration",
            "Are you able to use Mobbin for some research?",
            "Search Mobbin for account screens",
        ] {
            let plan = Composer::default().route(request, true);
            assert_eq!(plan.label(), "Research");
            assert!(!Composer::default().route(request, false).actions);
        }
        for request in [
            "no tools, find me onboarding inspiration",
            "Do not use Mobbin for research",
            "rewrite this onboarding flow",
            "Explain PLS triggers",
            "PLS triggers from these notes only",
        ] {
            assert!(!Composer::default().route(request, true).actions);
        }
    }

    #[test]
    fn explicit_source_requests_route_to_read_only_research() {
        for prompt in [
            "Find the biggest opportunity to grow add-on adoption",
            "Investigate churn across existing shops",
            "Give me my growth metrics update",
            "Use Mixpanel Get_Projects",
            "Find expansion opportunities. Use available Mixpanel reports.",
            "Compare trials in Looker.",
            "Use Mixpanel. Don’t guess.",
            "Read my Google Sheets file.",
            "Search Salesforce for the product",
            "Search my paired Brain notes",
        ] {
            assert_eq!(Composer::default().plan(prompt).label(), "Research");
        }
        for prompt in [
            "Analyze adoption using synthetic numbers",
            "Find an opportunity based only on this table",
            "Brainstorm a roadmap",
            "Define growth metrics",
            "Explain Mixpanel",
            "Do not use Looker",
            "Write a Mixpanel tutorial",
            "Write a tutorial in Mixpanel",
            "Don't use Mixpanel. Query Looker",
            "Use Salesforce. No external tools.",
            "Explain Google Sheets",
        ] {
            assert!(!Composer::default().plan(prompt).actions);
        }
        let manual = Composer {
            lead: Some(Role::Brainz),
            ..Default::default()
        };
        assert!(!manual.plan("Use Mixpanel").actions);
    }

    #[test]
    fn picker_uses_the_right_side_until_the_display_edge() {
        let panel = |x| Bounds::new(point(px(x), px(0.)), gpui::size(MENU_WIDTH, MENU_HEIGHT));
        assert!(!PickerSpace::new(panel(500.), px(1440.)).left);
        assert!(PickerSpace::new(panel(1036.), px(1440.)).left);
    }

    #[gpui::test]
    fn add_menu_floats_and_attaches_only_requested_notes(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_reduce_motion(true);
        });
        let directory = tempfile::tempdir().expect("test folder");
        let (menu, cx) = cx.add_window_view(|window, cx| {
            MenuView::new(
                Some(directory.path().into()),
                vec![],
                vec![],
                vec![],
                directory.path().into(),
                false,
                false,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(MENU_WIDTH, MENU_HEIGHT));
        menu.update(cx, |menu, cx| {
            menu.dot_inbox = Some(serde_json::from_value(serde_json::json!({
                "version":1,"mode":"codex","items":[{
                    "id":uuid::Uuid::new_v4(),"title":"Project sync","status":"ready","milestone":"Done","updated_at":"2026-12-15T12:00:00Z",
                    "meeting":{"title":"Project sync","key":"test","start":"2026-12-15T11:00:00Z","calendar":"Demo"},
                    "sections":[{"key":"live:notes:2","title":"Notes","body":"Approved date","done":false}]
                }]
            })).expect("inbox"));
            cx.notify();
        });
        cx.run_until_parked();
        let avatar = cx.debug_bounds("ask-avatar").expect("avatar");
        cx.simulate_click(avatar.center(), Default::default());
        cx.run_until_parked();
        for selector in [
            "avatar-choice-0",
            "avatar-choice-1",
            "avatar-choice-2",
            "avatar-choice-3",
            "avatar-choice-4",
        ] {
            assert!(cx.debug_bounds(selector).is_some());
        }
        assert!(cx.debug_bounds("avatar-choice-5").is_none());
        menu.read_with(cx, |menu, _| {
            let choices = &menu.command.avatar_choices;
            assert_eq!(
                choices
                    .iter()
                    .map(|choice| choice.artwork().0)
                    .collect::<HashSet<_>>()
                    .len(),
                5
            );
            assert_eq!(
                choices
                    .iter()
                    .map(|choice| choice.artwork().1)
                    .collect::<HashSet<_>>()
                    .len(),
                5
            );
        });
        let previous = quick_capture::current_look().map(|look| look.artwork());
        let choice = menu.read_with(cx, |menu, _| menu.command.avatar_choices[0].artwork());
        let target = cx.debug_bounds("avatar-choice-0").expect("task avatar");
        cx.simulate_click(target.center(), Default::default());
        cx.run_until_parked();
        assert_eq!(
            menu.read_with(cx, |menu, _| menu.command.avatar.map(|look| look.artwork())),
            Some(choice)
        );
        assert_eq!(
            quick_capture::current_look().map(|look| look.artwork()),
            previous
        );
        assert!(cx.debug_bounds("avatar-choice-0").is_none());
        let trigger = cx.debug_bounds("ask-add").expect("plus");
        let composer = cx.debug_bounds("avatar-composer").expect("composer");
        cx.simulate_click(trigger.center(), Default::default());
        cx.run_until_parked();
        let panel = cx.debug_bounds("ask-add-menu").expect("menu");
        assert!(panel.top() >= trigger.bottom() && panel.right() <= MENU_WIDTH);
        assert!(cx.debug_bounds("ask-upload").is_some());
        assert!(cx.debug_bounds("note-choice-0").is_none());
        assert_eq!(cx.debug_bounds("avatar-composer"), Some(composer));
        let space = menu.read_with(cx, |menu, _| menu.picker_space.expect("side space"));
        cx.simulate_resize(gpui::size(MENU_WIDTH + space.extra, MENU_HEIGHT));
        let meeting = cx.debug_bounds("add-meeting").expect("meeting choice");
        cx.simulate_mouse_move(meeting.center(), None, Default::default());
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(180));
        cx.run_until_parked();
        let parent = cx
            .debug_bounds("ask-add-menu")
            .expect("parent stays visible");
        let picker = cx.debug_bounds("source-picker").expect("hover picker");
        assert!(
            picker.left() >= parent.right() || picker.right() <= parent.left(),
            "{parent:?} {picker:?}"
        );
        assert!(
            cx.debug_bounds("note-search").expect("search").bottom()
                <= cx.debug_bounds("note-choice-0").expect("choice").top()
        );
        cx.simulate_keystrokes("z z z");
        cx.run_until_parked();
        assert!(cx.debug_bounds("note-choice-0").is_none());
        cx.dispatch_action(editor::actions::SelectAll);
        cx.simulate_keystrokes("a p p r");
        cx.run_until_parked();
        menu.read_with(cx, |menu, cx| {
            assert_eq!(menu.command.sources.query(cx), "appr");
            assert!(menu.editor.read(cx).text(cx).is_empty());
            assert!(menu.command.sources.attachment().is_none());
        });
        let choice = cx.debug_bounds("note-choice-0").expect("matching note");
        cx.simulate_click(choice.center(), Default::default());
        cx.run_until_parked();
        menu.read_with(cx, |menu, _| {
            let source = menu.command.sources.attachment().expect("attached excerpt");
            assert!(source.contains("Approved date"));
            let (title, date) = source_label(source.lines().next().expect("header"));
            assert_eq!(title, "Project sync");
            assert!(date.is_some());
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("ask-add-menu").is_none());
        menu.read_with(cx, |menu, _| assert!(!menu.closing));
        cx.simulate_resize(gpui::size(MENU_WIDTH, MENU_HEIGHT));
        cx.simulate_click(trigger.center(), Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("ask-add-menu").is_some());
        let left = PickerSpace::new(
            Bounds::new(
                point(px(1036.), px(0.)),
                gpui::size(MENU_WIDTH, MENU_HEIGHT),
            ),
            px(1440.),
        );
        menu.update(cx, |menu, cx| {
            menu.picker_space = Some(left);
            cx.notify();
        });
        cx.simulate_resize(gpui::size(MENU_WIDTH + left.extra, MENU_HEIGHT));
        cx.run_until_parked();
        let brain = cx.debug_bounds("add-brain").expect("Brain notes");
        cx.simulate_mouse_move(brain.center(), None, Default::default());
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(180));
        cx.run_until_parked();
        let parent = cx.debug_bounds("ask-add-menu").expect("parent");
        let picker = cx.debug_bounds("source-picker").expect("Brain picker");
        assert!(picker.left() >= px(0.) && picker.right() <= parent.left());
        assert_eq!(cx.debug_bounds("add-brain"), Some(brain));
        assert!(cx.debug_bounds("note-search").is_some());
        let composer = cx.debug_bounds("avatar-composer").expect("composer");
        cx.simulate_click(composer.center(), Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("ask-add-menu").is_none());
    }

    #[test]
    fn context_is_opt_in_bounded_and_removable() {
        let mut sources = Sources {
            matches: vec!["Not selected".into()],
            ..Default::default()
        };
        assert!(sources.attachment().is_none());
        assert!(sources.label().is_none());
        assert!(!sources.auto());
        sources.auto = true;
        assert_eq!(sources.label(), Some("Auto search"));
        for name in ["First", "Second", "Third", "Fourth"] {
            sources.toggle(name)
        }
        assert!(!sources.auto());
        assert_eq!(
            sources.attachment().as_deref(),
            Some("First\n\nSecond\n\nThird")
        );
        for name in ["Second", "Third", "First"] {
            sources.toggle(name)
        }
        assert!(sources.attachment().is_none());
        sources.toggle("Notes/Roadmap.md\nRecent excerpt");
        sources.toggle("Notes/Roadmap.md\nSearch excerpt");
        assert!(sources.attachment().is_none());
    }
    #[test]
    fn meeting_preview_prefers_current_edits_and_excludes_history() -> Result<()> {
        let work: dot_work::Work = serde_json::from_value(serde_json::json!({
            "id":uuid::Uuid::new_v4(),"title":"Test","status":"ready","milestone":"Done","updated_at":"2026-12-15T12:00:00Z",
            "meeting":{"title":"Pilot sync","key":"test","start":"2026-12-15T11:00:00Z","calendar":"Demo"},
            "sections":[
                {"key":"live:prep:1","title":"Agenda","body":"Old agenda","done":false},
                {"key":"live:scorecard:3","title":"Interview scorecard","body":"Private evidence","done":false},
                {"key":"live:notes:2","title":"Notes","author":"You","body":"Approved date","done":false,
                "history":[{"body":"Private previous version","author":"You","done":false}]}
            ]
        }))?;
        let preview = brief_source(&work).context("expected preview")?;
        assert!(preview.starts_with("Pilot sync"));
        assert!(!preview.contains("Private evidence"));
        assert!(preview.contains("Approved date") && !preview.contains("Private previous version"));
        assert!(preview.find("Approved date") < preview.find("Old agenda"));
        Ok(())
    }
}

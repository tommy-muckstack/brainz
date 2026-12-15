use std::time::{Duration, Instant};

use auto_update::{AutoUpdateStatus, AutoUpdater};
use gpui::{DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Global, Task, WeakEntity};
use semver::Version;
use ui::prelude::*;
use util::ResultExt;
use workspace::notifications::{
    Notification, NotificationId, SuppressEvent, dismiss_app_notification, show_app_notification,
};

const REMINDER_DELAY: Duration = Duration::from_secs(60 * 60);
const TYPING_DELAY: Duration = Duration::from_secs(3);
const MAX_TYPING_DELAY: Duration = Duration::from_secs(60);

struct GlobalUpdateReminder {
    _reminder: Entity<UpdateReminder>,
}

impl Global for GlobalUpdateReminder {}

pub(super) fn init(cx: &mut App) {
    let Some(updater) = AutoUpdater::get(cx) else {
        return;
    };
    let reminder = cx.new(|cx| {
        cx.observe(&updater, |this: &mut UpdateReminder, updater, cx| {
            this.update_status(updater.read(cx).status(), cx);
        })
        .detach();
        cx.observe_keystrokes(|this: &mut UpdateReminder, _, _, cx| {
            this.last_keystroke = Some(cx.background_executor().now());
        })
        .detach();
        UpdateReminder::default()
    });
    reminder.update(cx, |reminder, cx| {
        reminder.update_status(updater.read(cx).status(), cx);
    });
    cx.set_global(GlobalUpdateReminder {
        _reminder: reminder,
    });
}

#[derive(Default)]
struct UpdateReminder {
    version: Option<Version>,
    visible: bool,
    reminder_task: Option<Task<()>>,
    last_keystroke: Option<Instant>,
    deferred_since: Option<Instant>,
}

impl UpdateReminder {
    fn update_status(&mut self, status: AutoUpdateStatus, cx: &mut Context<Self>) {
        let AutoUpdateStatus::Updated { version } = status else {
            return;
        };
        // Polls temporarily switch to Checking and then restore Updated. Only a
        // different installed version should interrupt the user's snooze.
        if self.version.as_ref() == Some(&version) {
            return;
        }
        self.version = Some(version);
        self.reminder_task = None;
        self.show(cx);
    }

    fn show(&mut self, cx: &mut Context<Self>) {
        let Some(version) = self.version.clone() else {
            return;
        };
        let now = cx.background_executor().now();
        let recently_typing = self
            .last_keystroke
            .is_some_and(|last| now.saturating_duration_since(last) < TYPING_DELAY);
        let defer_limit_reached = self
            .deferred_since
            .is_some_and(|start| now.saturating_duration_since(start) >= MAX_TYPING_DELAY);
        if recently_typing && !defer_limit_reached {
            self.deferred_since.get_or_insert(now);
            self.reminder_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TYPING_DELAY).await;
                this.update(cx, |this, cx| {
                    this.reminder_task = None;
                    this.show(cx);
                })
                .log_err();
            }));
            return;
        }
        self.deferred_since = None;
        self.visible = true;
        let reminder = cx.entity().downgrade();
        let current = AutoUpdater::get(cx).map(|updater| updater.read(cx).current_version());
        show_app_notification(
            NotificationId::unique::<UpdateReadyNotification>(),
            cx,
            move |cx| {
                cx.new(|cx| UpdateReadyNotification {
                    current: current.clone(),
                    version: version.clone(),
                    reminder: reminder.clone(),
                    focus_handle: cx.focus_handle(),
                })
            },
        );
    }

    fn snooze(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        dismiss_app_notification(&NotificationId::unique::<UpdateReadyNotification>(), cx);
        self.reminder_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REMINDER_DELAY).await;
            this.update(cx, |this, cx| {
                this.reminder_task = None;
                this.show(cx);
            })
            .log_err();
        }));
    }
}

struct UpdateReadyNotification {
    /// The version running now, shown before the one being installed.
    current: Option<Version>,
    version: Version,
    reminder: WeakEntity<UpdateReminder>,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for UpdateReadyNotification {}
impl EventEmitter<SuppressEvent> for UpdateReadyNotification {}
impl Notification for UpdateReadyNotification {}

impl Focusable for UpdateReadyNotification {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// One plain sentence about what the update brings, from the release notes.
/// Prefers a bullet with no code or file paths; links keep their label and
/// bold marks go. Never shows internals: falls back to a generic line.
fn headline(notes: Option<&str>) -> String {
    const FALLBACK: &str = "Improvements and fixes to make Brainz better.";
    let bullets: Vec<String> = notes
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().strip_prefix("- "))
        .map(|bullet| unlink(bullet).replace("**", "").replace("__", ""))
        .collect();
    let looks_technical = |text: &str| {
        text.contains('`')
            || text
                .split_whitespace()
                .any(|word| word.contains('/') || word.starts_with('~') || word.contains("::"))
    };
    bullets
        .iter()
        .find(|bullet| !looks_technical(bullet) && bullet.len() >= 12)
        .map(|bullet| {
            let mut sentence = bullet.trim().to_owned();
            if !sentence.ends_with(['.', '!', '?']) {
                sentence.push('.');
            }
            sentence
        })
        .unwrap_or_else(|| FALLBACK.to_owned())
}

/// `[label](url)` becomes `label`.
fn unlink(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let tail = &rest[open..];
        let Some(label_end) = tail.find("](") else {
            break;
        };
        let Some(url_len) = tail[label_end..].find(')') else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push_str(&tail[1..label_end]);
        rest = &tail[label_end + url_len + 1..];
    }
    out.push_str(rest);
    out
}

fn short_version(version: &Version) -> String {
    format!("{}.{}.{}", version.major, version.minor, version.patch)
}

impl Render for UpdateReadyNotification {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let updater = AutoUpdater::get(cx);
        let headline = headline(
            updater
                .as_ref()
                .and_then(|updater| updater.read(cx).pending_release_notes()),
        );
        let current = self.current.as_ref().map(short_version);
        let next = short_version(&self.version);
        let colors = cx.theme().colors();
        let accent = colors.text_accent;
        let later = cx.listener(|this, _, _, cx| {
            this.reminder
                .update(cx, |this, cx| this.snooze(cx))
                .log_err();
        });
        let version_chip = |text: String, strong: bool| {
            div()
                .px_1p5()
                .py_0p5()
                .rounded_md()
                .bg(if strong {
                    accent.opacity(0.14)
                } else {
                    colors.element_background
                })
                .child(Label::new(text).size(LabelSize::XSmall).color(if strong {
                    Color::Accent
                } else {
                    Color::Muted
                }))
        };
        v_flex()
            .id("update-ready-notification")
            .occlude()
            .w_full()
            .p_4()
            .gap_3()
            .rounded_xl()
            .elevation_3(cx)
            .child(
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .flex_none()
                            .size(px(36.))
                            .rounded_full()
                            .bg(accent.opacity(0.14))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(IconName::Sparkle)
                                    .size(IconSize::Medium)
                                    .color(Color::Accent),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                Label::new("A new version of Brainz is ready")
                                    .weight(gpui::FontWeight::SEMIBOLD),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .when_some(current, |this, current| {
                                        this.child(version_chip(current, false)).child(
                                            Label::new("→")
                                                .size(LabelSize::Small)
                                                .color(Color::Muted),
                                        )
                                    })
                                    .child(version_chip(next, true)),
                            ),
                    )
                    .child(
                        IconButton::new("update-dismiss", IconName::Close)
                            .icon_size(IconSize::Small)
                            .icon_color(Color::Muted)
                            .tooltip(ui::Tooltip::text("Remind me in an hour"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reminder
                                    .update(cx, |this, cx| this.snooze(cx))
                                    .log_err();
                            })),
                    ),
            )
            .child(
                div()
                    .pl(px(48.))
                    .child(Label::new(headline).color(Color::Muted).line_clamp(2)),
            )
            .child(
                h_flex()
                    .pl(px(48.))
                    .gap_2()
                    .items_center()
                    .child(
                        // The one obvious action: a solid accent pill.
                        h_flex()
                            .id("update-and-restart")
                            .h(px(30.))
                            .px_3()
                            .gap_1p5()
                            .rounded_lg()
                            .bg(accent)
                            .cursor_pointer()
                            .hover(|this| this.opacity(0.88))
                            .child(
                                Icon::new(IconName::ArrowCircle)
                                    .size(IconSize::Small)
                                    .color(Color::Custom(colors.editor_background)),
                            )
                            .child(
                                Label::new("Restart to update")
                                    .weight(gpui::FontWeight::SEMIBOLD)
                                    .color(Color::Custom(colors.editor_background)),
                            )
                            .on_click(|_, _, cx| {
                                // Leave the prompt available if an unsaved-work or
                                // restart confirmation is cancelled.
                                workspace::reload(cx);
                            }),
                    )
                    .child(
                        Button::new("update-later", "Later")
                            .style(ButtonStyle::Subtle)
                            .tooltip(ui::Tooltip::text("Remind me in an hour"))
                            .on_click(later),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[test]
    fn headline_is_one_clean_sentence_without_paths() {
        let notes = "### Added\n\n- Settings moved to `data_dir/stickies.json`\n- Copy a **chat table** into [Google Docs](https://docs.google.com) as a real table\n";
        assert_eq!(
            headline(Some(notes)),
            "Copy a chat table into Google Docs as a real table."
        );
        assert_eq!(
            headline(Some("- Files now live in ~/Library/Brainz")),
            "Improvements and fixes to make Brainz better."
        );
        assert_eq!(
            headline(None),
            "Improvements and fixes to make Brainz better."
        );
        assert_eq!(
            headline(Some("- Sync retries once before it shows an error.")),
            "Sync retries once before it shows an error."
        );
    }

    /// Draws the card to `UPDATE_CARD_PNG` for a visual check:
    /// `UPDATE_CARD_PNG=/tmp/card.png cargo test -p auto_update_ui --lib -- --ignored update_card_preview --test-threads=1`
    #[test]
    #[ignore]
    fn update_card_preview() {
        use gpui::{AppContext as _, HeadlessAppContext, WindowBounds, WindowOptions, point};
        let Ok(path) = std::env::var("UPDATE_CARD_PNG") else {
            return;
        };
        let mut cx = HeadlessAppContext::with_platform(
            std::sync::Arc::new(gpui_wgpu::CosmicTextSystem::new("Helvetica")),
            std::sync::Arc::new(assets::Assets),
            gpui_platform::current_headless_renderer,
        );
        cx.update(|cx| {
            settings::init(cx);
            theme_settings::init(theme::LoadThemes::All(Box::new(assets::Assets)), cx);
            assets::Assets.load_fonts(cx).unwrap();
        });
        let reminder = cx.update(|cx| cx.new(|_| UpdateReminder::default()));
        let window = cx
            .update(|cx| {
                cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(gpui::Bounds {
                            origin: point(px(0.), px(0.)),
                            size: gpui::size(px(400.), px(210.)),
                        })),
                        ..Default::default()
                    },
                    |_, cx| {
                        let card = cx.new(|cx| UpdateReadyNotification {
                            current: Some(Version::new(0, 1, 88)),
                            version: Version::new(0, 1, 90),
                            reminder: reminder.downgrade(),
                            focus_handle: cx.focus_handle(),
                        });
                        cx.new(|_| Preview(card))
                    },
                )
            })
            .unwrap();
        cx.run_until_parked();
        let image = cx.capture_screenshot(window.into()).unwrap();
        image.save(path).unwrap();

        struct Preview(Entity<UpdateReadyNotification>);
        impl Render for Preview {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .p_4()
                    .bg(cx.theme().colors().editor_background)
                    .child(self.0.clone())
            }
        }
    }

    #[test]
    fn versions_drop_build_metadata() {
        let version: Version = "0.1.90+stable.123".parse().unwrap();
        assert_eq!(short_version(&version), "0.1.90");
    }

    #[gpui::test]
    fn update_prompt_waits_until_typing_pauses(cx: &mut TestAppContext) {
        let reminder = cx.new(|_| UpdateReminder::default());
        reminder.update(cx, |this, cx| {
            this.last_keystroke = Some(cx.background_executor().now());
            this.update_status(
                AutoUpdateStatus::Updated {
                    version: Version::new(0, 2, 0),
                },
                cx,
            );
        });
        cx.run_until_parked();
        assert!(!reminder.read_with(cx, |this, _| this.visible));
        cx.executor().advance_clock(TYPING_DELAY);
        cx.run_until_parked();
        assert!(reminder.read_with(cx, |this, _| this.visible));
        cx.update(|cx| {
            dismiss_app_notification(&NotificationId::unique::<UpdateReadyNotification>(), cx)
        });
    }

    #[gpui::test]
    fn update_reminder_waits_for_install_and_survives_regular_checks(cx: &mut TestAppContext) {
        let reminder = cx.new(|_| UpdateReminder::default());
        let version = Version::new(0, 1, 3);
        for status in [
            AutoUpdateStatus::Idle,
            AutoUpdateStatus::Checking,
            AutoUpdateStatus::Downloading {
                version: version.clone(),
                progress: Some(0.5),
            },
            AutoUpdateStatus::Installing {
                version: version.clone(),
            },
        ] {
            reminder.update(cx, |this, cx| this.update_status(status, cx));
            assert!(!reminder.read_with(cx, |this, _| this.visible));
        }
        reminder.update(cx, |this, cx| {
            this.update_status(AutoUpdateStatus::Updated { version }, cx)
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(30));
        cx.run_until_parked();
        assert!(reminder.read_with(cx, |this, _| this.visible));
        reminder.update(cx, |this, cx| {
            this.update_status(AutoUpdateStatus::Checking, cx)
        });
        assert!(reminder.read_with(cx, |this, _| this.visible));
        cx.update(|cx| {
            dismiss_app_notification(&NotificationId::unique::<UpdateReadyNotification>(), cx)
        });
    }

    #[gpui::test]
    fn later_snoozes_for_one_hour_without_poll_reset(cx: &mut TestAppContext) {
        let reminder = cx.new(|_| UpdateReminder::default());
        let status = AutoUpdateStatus::Updated {
            version: Version::new(0, 1, 3),
        };
        reminder.update(cx, |this, cx| {
            this.update_status(status.clone(), cx);
            this.snooze(cx);
        });
        cx.run_until_parked();
        cx.executor()
            .advance_clock(REMINDER_DELAY - Duration::from_secs(1));
        cx.run_until_parked();
        reminder.update(cx, |this, cx| {
            this.update_status(AutoUpdateStatus::Checking, cx);
            this.update_status(status, cx);
        });
        assert!(!reminder.read_with(cx, |this, _| this.visible));
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert!(reminder.read_with(cx, |this, _| this.visible));
        reminder.update(cx, |this, cx| this.snooze(cx));
        cx.run_until_parked();
        assert!(!reminder.read_with(cx, |this, _| this.visible));
        reminder.update(cx, |this, cx| {
            this.update_status(
                AutoUpdateStatus::Updated {
                    version: Version::new(0, 1, 4),
                },
                cx,
            )
        });
        assert!(reminder.read_with(cx, |this, _| this.visible));
        assert!(reminder.read_with(cx, |this, _| this.reminder_task.is_none()));
        cx.update(|cx| {
            dismiss_app_notification(&NotificationId::unique::<UpdateReadyNotification>(), cx)
        });
    }
}

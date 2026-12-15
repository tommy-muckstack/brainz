use crate::SettingsWindow;
use brainz_ai::{AvatarProvider, QuickAsk};
use gpui::ScrollHandle;
use ui::prelude::*;

pub(crate) fn render_ask_brainz_page(
    _settings_window: &SettingsWindow,
    scroll_handle: &ScrollHandle,
    window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let provider = AvatarProvider::current();
    let session = window.use_keyed_state(
        if provider == AvatarProvider::Claude {
            "ask-brainz-claude"
        } else {
            "ask-brainz-account"
        },
        cx,
        |_, cx| QuickAsk::new(cx),
    );
    let failed = window.use_keyed_state("ask-save-error", cx, |_, _| false);
    let state = session.read(cx);
    let mut page = v_flex()
        .id("ask-brainz-settings")
        .size_full()
        .px_8()
        .py_4()
        .gap_3()
        .track_scroll(scroll_handle)
        .overflow_y_scroll()
        .child(Label::new("Avatar provider"))
        .child(h_flex().gap_2().children([AvatarProvider::Codex,AvatarProvider::Claude].into_iter().map(|choice|{
            let failed=failed.clone();
            Button::new(choice.name(),choice.name()).tab_index(0_isize).toggle_state(choice==provider)
                .on_click(cx.listener(move|_,_,_,cx|{
                    let error=choice.select().is_err();
                    failed.update(cx,|failed,_|*failed=error);
                    cx.notify();
                }))
        })))
        .when(*failed.read(cx),|page|page.child(Label::new("Couldn’t save the provider.").color(Color::Error)))
        .child(Label::new("New questions, tasks and enabled background work share relevant Brain excerpts with this provider. Open answers and existing tasks keep their original provider.").size(LabelSize::Small))
        .child(Label::new("Activity keeps submitted questions and task events on this Mac. Open Activity in Crew to review or clear them.").size(LabelSize::Small).color(Color::Muted));
    if provider == AvatarProvider::Claude {
        let check = session.clone();
        return page
            .child(Label::new(if state.connecting {
                "Checking Claude…"
            } else if state.configured() {
                "Claude connected"
            } else {
                "Sign in to Claude in Brainz Chat, then check again."
            }))
            .child(
                h_flex().child(
                    Button::new("claude-check", "Check connection")
                        .tab_index(0_isize)
                        .disabled(state.connecting)
                        .on_click(move |_, _, cx| {
                            check.update(cx, |ask, cx| ask.connect("status", cx))
                        }),
                ),
            )
            .into_any_element();
    }
    page=page.child(Label::new("ChatGPT for Ask Brainz"))
        .child(Label::new("Questions use your ChatGPT plan or credits. Signing out here leaves Codex tasks and optional API keys connected.")
            .color(Color::Muted).size(LabelSize::Small));
    if state.connecting {
        page = page.child(Label::new("Checking ChatGPT connection…"));
    } else if let Some(account) = state.account.clone() {
        let sign_out = session.clone();
        page = page.child(Label::new(account)).child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("ask-usage", "Manage usage")
                        .tab_index(0_isize)
                        .on_click(|_, _, cx| cx.open_url("https://chatgpt.com/settings/usage")),
                )
                .child(
                    Button::new("ask-logout", "Sign out")
                        .tab_index(0_isize)
                        .on_click(move |_, _, cx| {
                            sign_out.update(cx, |ask, cx| ask.connect("logout", cx))
                        }),
                ),
        );
    } else {
        let sign_in = session.clone();
        page = page.child(
            h_flex().child(
                Button::new("ask-connect", "Continue with ChatGPT")
                    .tab_index(0_isize)
                    .on_click(move |_, _, cx| {
                        sign_in.update(cx, |ask, cx| ask.connect("login", cx))
                    }),
            ),
        );
    }
    page.when_some(state.error, |page, error| {
        page.child(Label::new(error).color(Color::Error))
    })
    .into_any_element()
}

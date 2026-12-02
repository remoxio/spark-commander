//! The saved passwords' master password: set, changed or removed in Settings › Profile, typed after a restore.

use crate::dialogs::Role;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Disableable, WindowExt, h_flex, v_flex};
use gpui_kit::*;
use sc_core::remote::secrets::{self, Opened};
use sc_core::t;

/// What the master password is asked for.
#[derive(Clone, Copy, PartialEq)]
pub enum Ask {
    /// To open the saved passwords here; or they are forgotten.
    Unlock,
    /// A new one, typed twice.
    Set,
    /// The current one, then a new one twice.
    Change,
    /// The current one, to go.
    Remove,
    /// Typed again to show a saved password; none asked without one.
    Reveal,
}

type Done = Rc<dyn Fn(&mut Window, &mut App)>;

/// Soon after start: asks the master password of a restored profile, or says the saved passwords are gone.
pub fn init(cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(2)).await;
        // The keyring may wait for its wallet to open.
        let opened = cx.background_spawn(async { secrets::open() }).await;
        cx.update(|cx| match opened {
            Opened::Locked => {
                if let Some(crate::MainWindow(main, _)) = cx.try_global::<crate::MainWindow>().cloned() {
                    let _ = main.update(cx, |_, window, cx| ask(Ask::Unlock, window, cx, |_, _| {}));
                }
            }
            Opened::Reset => crate::notify_main(Notification::warning(t!("passwords.reset_note")).autohide(false), cx),
            Opened::Open => {}
        });
    })
    .detach();
}

/// Keeps it in the background, as the keyring may wait.
pub fn keep(key: String, password: String, _: &mut Window, cx: &mut App) {
    // shortcut: a keyring that cannot keep it means asking again next time.
    cx.background_spawn(async move { secrets::remember(&key, &password) }).detach();
}

/// Asks the master password (a new one twice), does `what` in the background, then `done`.
pub fn ask(what: Ask, window: &mut Window, cx: &mut App, done: impl Fn(&mut Window, &mut App) + 'static) {
    if what == Ask::Reveal && !secrets::has_master() {
        return done(window, cx);
    }
    let done: Done = Rc::new(done);
    let (title, ok_label) = match what {
        Ask::Unlock => (t!("passwords.title.unlock"), t!("button.unlock")),
        Ask::Set => (t!("passwords.title.set"), t!("button.set_password")),
        Ask::Change => (t!("passwords.title.set"), t!("button.change_password")),
        Ask::Remove => (t!("passwords.title.remove"), t!("button.remove_password")),
        Ask::Reveal => (t!("passwords.title.reveal"), t!("button.show")),
    };
    let labels = match what {
        Ask::Set => vec![t!("passwords.field.master"), t!("passwords.field.again")],
        Ask::Change => vec![t!("passwords.field.current"), t!("passwords.field.new"), t!("passwords.field.again")],
        _ => vec![t!("passwords.field.master")],
    };
    let height = 210. + 45. * labels.len() as f32;
    let build = move |main, window: &mut Window, cx: &mut App| {
        let fields: Vec<_> = labels.into_iter().map(|label| (label, cx.new(|cx| InputState::new(window, cx).masked(true)))).collect();
        crate::dialogs::pack_dialog::focus_all(&fields[0].1, window, cx);
        cx.new(|_| MasterDialog { what, ok: ok_label, fields, problem: None, working: false, done, main })
    };
    // It closes itself once the password has worked.
    let ok = |view: &Entity<MasterDialog>, window: &mut Window, cx: &mut App| {
        view.update(cx, |this, cx| this.finish(window, cx));
        false
    };
    crate::dialogs::dialog_window::show(title, size(px(480.), px(height)), window, cx, build, ok);
}

struct MasterDialog {
    what: Ask,
    /// The button's: Unlock, Set Password.
    ok: String,
    /// Labelled; a new one's repeat last.
    fields: Vec<(String, Entity<InputState>)>,
    problem: Option<String>,
    working: bool,
    done: Done,
    main: Option<crate::dialogs::dialog_window::Main>,
}

impl MasterDialog {
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let typed: Vec<String> = self.fields.iter().map(|(_, input)| input.read(cx).value().to_string()).collect();
        let new = matches!(self.what, Ask::Set | Ask::Change).then(|| &typed[typed.len() - 2..]);
        self.problem = match new {
            _ if typed.iter().any(String::is_empty) => Some(t!("passwords.problem.empty")),
            Some([new, _]) if new.chars().count() < secrets::MIN_MASTER => Some(t!("passwords.problem.short")),
            Some([new, again]) if new != again => Some(t!("passwords.problem.differ")),
            _ => None,
        };
        if self.problem.is_some() {
            return cx.notify();
        }
        self.working = true;
        cx.notify();
        let what = self.what;
        // Slow on purpose (Argon2), and the keyring may wait.
        let work = cx.background_spawn(async move {
            let first = typed[0].as_str();
            match what {
                Ask::Unlock | Ask::Reveal => secrets::unlock(first),
                Ask::Set => secrets::set_master(None, Some(first)),
                Ask::Change => secrets::set_master(Some(first), Some(&typed[1])),
                Ask::Remove => secrets::set_master(Some(first), None),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let worked = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.working = false;
                match worked {
                    Ok(()) => {
                        let text = match this.what {
                            Ask::Unlock => Some(t!("passwords.done.unlocked")),
                            Ask::Set | Ask::Change => Some(t!("passwords.done.set")),
                            Ask::Remove => Some(t!("passwords.done.removed")),
                            Ask::Reveal => None,
                        };
                        closed(this.main, this.done.clone(), text, window, cx);
                    }
                    Err(err) => {
                        let text = err.to_string();
                        let mut chars = text.trim_end_matches('.').chars();
                        this.problem = chars.next().map(|first| format!("{}{}.", first.to_uppercase(), chars.as_str()));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// "I forgot it": once confirmed, the saved passwords go; settings and connections stay.
    fn forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (main, done) = (self.main, self.done.clone());
        let (title, text, button) = (t!("passwords.forgot.title"), t!("passwords.forgot.confirm"), t!("passwords.forgot.button"));
        crate::dialogs::dialog_window::question(title, text, button, true, window, cx, move |window, cx| {
            let forgetting = cx.background_spawn(async { secrets::forget_all() });
            let done = done.clone();
            window
                .spawn(cx, async move |cx| {
                    let _ = forgetting.await;
                    let _ = cx.update(|window, cx| closed(main, done, None, window, cx));
                })
                .detach();
        });
    }
}

/// The dialog closed, `text` told and `done` run on the window it came from.
fn closed(main: Option<crate::dialogs::dialog_window::Main>, done: Done, text: Option<String>, window: &mut Window, cx: &mut App) {
    crate::dialogs::dialog_window::close(window, cx);
    crate::dialogs::dialog_window::answer(main, window, cx, move |window, cx| {
        if let Some(text) = text {
            window.push_notification(Notification::success(text), cx);
        }
        done(window, cx);
    });
}

impl Render for MasterDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let about = match self.what {
            Ask::Unlock => t!("passwords.about.unlock"),
            Ask::Set | Ask::Change => t!("passwords.about.master"),
            Ask::Remove => t!("passwords.about.remove"),
            Ask::Reveal => t!("passwords.about.reveal"),
        };
        let field = |label: &String, input: &Entity<InputState>| h_flex().gap_3().child(div().w(px(150.)).flex_none().child(label.clone())).child(div().flex_1().child(Input::new(input)));
        let theme = cx.theme();
        let forget = (self.what == Ask::Unlock).then(|| {
            (Role::Other, Button::new("master-forgot").outline().label(t!("passwords.forgot.ask")).min_w(px(80.)).disabled(self.working).on_click(cx.listener(|this, _, window, cx| this.forget(window, cx))))
        });
        v_flex()
            .w_full()
            .gap_3()
            .text_sm()
            .child(div().whitespace_normal().text_color(theme.muted_foreground).child(about))
            .children(self.fields.iter().map(|(label, input)| field(label, input)))
            .children(self.problem.clone().map(|problem| div().whitespace_normal().text_color(theme.danger).child(problem)))
            .child(crate::dialogs::responses(
                cx,
                [(
                    Role::Main,
                    Button::new("master-ok")
                        .primary()
                        .label(if self.working { t!("passwords.working") } else { self.ok.clone() })
                        .min_w(px(80.))
                        .on_click(cx.listener(|this, _, window, cx| this.finish(window, cx))),
                )]
                .into_iter()
                .chain(forget)
                .chain([(Role::Dismiss, Button::new("master-cancel").outline().label(t!("passwords.cancel")).min_w(px(80.)).on_click(|_, window, cx| crate::dialogs::dialog_window::close(window, cx)))]),
            ))
    }
}

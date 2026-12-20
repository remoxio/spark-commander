//! Help > Terminal Version: scmd, scview and scedit, and putting them on the PATH.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Icon, IconName, StyledExt, h_flex, v_flex};
use gpui_kit::*;
use sc_core::system::user_path;
use sc_core::t;

/// scmd in this system's own terminal, Pastel Night skin.
#[cfg(target_os = "macos")]
const SHOT: &[u8] = include_bytes!("../../assets/terminal/macos.png");
#[cfg(windows)]
const SHOT: &[u8] = include_bytes!("../../assets/terminal/windows.png");
#[cfg(not(any(target_os = "macos", windows)))]
const SHOT: &[u8] = include_bytes!("../../assets/terminal/linux.png");

pub fn open(window: &mut Window, cx: &mut App) {
    let size = size(px(680.), px(720.));
    if crate::dialogs::dialog_window::separate() {
        return crate::dialogs::dialog_window::open_headed(t!("terminal.title"), size, window, cx, |_, _, cx| (cx.new(|_| TerminalVersion::new()), None));
    }
    crate::dialogs::dialog_window::show(t!("terminal.title"), size, window, cx, |_, _, cx| cx.new(|_| TerminalVersion::new()), |_, _, _| false);
}

enum State {
    /// A build with no scmd beside the app.
    Missing,
    Ready,
    Off,
    Adding,
    Added,
    Failed(String),
}

struct TerminalVersion {
    scmd: Option<PathBuf>,
    state: State,
}

impl TerminalVersion {
    fn new() -> Self {
        let scmd = user_path::bundled();
        let state = match &scmd {
            None => State::Missing,
            Some(scmd) if user_path::ready(scmd) => State::Ready,
            Some(_) => State::Off,
        };
        Self { scmd, state }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scmd) = self.scmd.clone() else { return };
        self.state = State::Adding;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let done = cx.background_spawn(async move { user_path::add(&scmd) }).await;
            let _ = this.update(cx, |this, cx| {
                this.state = match done {
                    Ok(()) => State::Added,
                    // The password declined: as it was.
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => State::Off,
                    Err(err) => State::Failed(err.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn status(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (ok, dim) = (theme.success, theme.muted_foreground);
        let done = |text: String| h_flex().gap_2().child(Icon::new(IconName::CircleCheck).text_color(ok)).child(text).into_any_element();
        let hint = match () {
            _ if cfg!(target_os = "macos") => t!("terminal.add_hint_macos"),
            _ if cfg!(windows) => t!("terminal.add_hint_windows"),
            _ => t!("terminal.add_hint_linux"),
        };
        let button = |adding: bool, cx: &mut Context<Self>| {
            Button::new("terminal-add")
                .label(t!("terminal.add"))
                .loading(adding)
                .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)))
        };
        match &self.state {
            State::Missing => div().into_any_element(),
            State::Ready => done(t!("terminal.ready")),
            State::Added => done(t!("terminal.added")),
            State::Off | State::Adding => {
                let adding = matches!(self.state, State::Adding);
                h_flex().gap_3().child(button(adding, cx)).child(div().flex_1().text_color(dim).child(hint)).into_any_element()
            }
            State::Failed(why) => v_flex()
                .gap_2()
                .child(h_flex().gap_3().child(button(false, cx)).child(div().flex_1().text_color(dim).child(hint)))
                .child(div().text_color(cx.theme().danger).child(why.clone()))
                .into_any_element(),
        }
    }
}

/// The screenshot, decoded once.
fn shot() -> Arc<Image> {
    static SHOT_IMAGE: OnceLock<Arc<Image>> = OnceLock::new();
    SHOT_IMAGE.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, SHOT.to_vec()))).clone()
}

impl Render for TerminalVersion {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (dim, mono) = (theme.muted_foreground, theme.mono_font_family.clone());
        let file = t!("terminal.file");
        let command = |name: &str, argument: Option<&str>, what: String| {
            let typed = match argument {
                Some(argument) => format!("{name} {argument}"),
                None => name.to_owned(),
            };
            h_flex()
                .gap_3()
                .child(div().w(px(150.)).flex_none().font_family(mono.clone()).child(typed))
                .child(div().flex_1().text_color(dim).child(what))
        };
        let close = Button::new("terminal-close")
            .primary()
            .label(t!("about.close"))
            .min_w(px(80.))
            .on_click(|_, window, cx| crate::dialogs::dialog_window::close(window, cx));
        let content = v_flex()
            .gap_3()
            .text_sm()
            .child(div().text_lg().font_semibold().child(t!("terminal.heading")))
            .child(t!("terminal.intro"))
            .child(img(shot()).w_full().h(px(360.)).object_fit(ObjectFit::Contain))
            .child(
                v_flex()
                    .gap_1()
                    .child(command("scmd", None, t!("terminal.scmd")))
                    .child(command("scview", Some(&file), t!("terminal.scview")))
                    .child(command("scedit", Some(&file), t!("terminal.scedit"))),
            )
            .child(self.status(cx));
        v_flex().gap_3().child(content).child(crate::dialogs::footer(cx).child(close))
    }
}

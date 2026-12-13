//! Delete's question when other programs keep what it deletes: which to end before it tries again.

use std::rc::Rc;

use crate::dialogs::Role;
use crate::dialogs::dialog_window::Main;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme, Disableable, v_flex};
use gpui_kit::*;
use sc_core::system::in_use::Holder;
use sc_core::t;

pub enum Answer {
    /// Those ticked.
    End(Vec<Holder>),
    Retry,
}

type Done = Rc<dyn Fn(Answer, &mut Window, &mut App)>;

/// `holders` listed, all ticked; `forced` are those that ignored being asked to close.
pub fn open(holders: Vec<Holder>, forced: Vec<u32>, window: &mut Window, cx: &mut App, done: impl Fn(Answer, &mut Window, &mut App) + 'static) {
    let done: Done = Rc::new(done);
    let build = move |main, _: &mut Window, cx: &mut App| {
        let ticked = vec![true; holders.len()];
        cx.new(|_| InUse { holders, forced, ticked, done, main })
    };
    let ok = |view: &Entity<InUse>, window: &mut Window, cx: &mut App| {
        view.update(cx, |this, cx| this.answer(true, window, cx));
        true
    };
    crate::dialogs::dialog_window::show(t!("in_use.title"), size(px(560.), px(390.)), window, cx, build, ok);
}

struct InUse {
    holders: Vec<Holder>,
    forced: Vec<u32>,
    ticked: Vec<bool>,
    done: Done,
    main: Option<Main>,
}

impl InUse {
    fn answer(&mut self, end: bool, window: &mut Window, cx: &mut Context<Self>) {
        let answer = match end {
            true => Answer::End(self.holders.iter().zip(&self.ticked).filter(|(_, on)| **on).map(|(holder, _)| holder.clone()).collect()),
            false => Answer::Retry,
        };
        let done = self.done.clone();
        crate::dialogs::dialog_window::answer(self.main, window, cx, move |window, cx| done(answer, window, cx));
    }
}

impl Render for InUse {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (dim, bad) = (theme.muted_foreground, theme.danger);
        let rows = self.holders.iter().enumerate().map(|(ix, holder)| {
            let held = match holder.count {
                1 => holder.path.display().to_string(),
                count => t!("in_use.more", path = holder.path.display(), count = count - 1),
            };
            let forced = self.forced.contains(&holder.pid).then(|| div().pl_6().text_xs().text_color(bad).whitespace_normal().child(t!("in_use.forced")));
            v_flex()
                .py_1()
                .child(Checkbox::new(("in-use", ix)).label(t!("in_use.program", name = holder.name, pid = holder.pid)).checked(self.ticked[ix]).on_click(cx.listener(
                    move |this, checked: &bool, _, cx| {
                        this.ticked[ix] = *checked;
                        cx.notify();
                    },
                )))
                .child(div().pl_6().text_xs().text_color(dim).whitespace_normal().child(held))
                .children(forced)
        });
        let any = self.ticked.contains(&true);
        v_flex()
            .gap_3()
            .text_sm()
            .child(div().whitespace_normal().child(t!("in_use.text")))
            .child(v_flex().h(px(210.)).child(crate::dialogs::framed_list(div().id("in-use-list").px_2().py_1().children(rows), cx)))
            .child(crate::dialogs::responses(cx, [
                (Role::Main, Button::new("in-use-end").danger().label(t!("in_use.end")).disabled(!any).on_click(cx.listener(|this, _, window, cx| {
                    this.answer(true, window, cx);
                    crate::dialogs::dialog_window::close(window, cx);
                }))),
                (Role::Other, Button::new("in-use-retry").outline().label(t!("in_use.retry")).on_click(cx.listener(|this, _, window, cx| {
                    this.answer(false, window, cx);
                    crate::dialogs::dialog_window::close(window, cx);
                }))),
                (Role::Dismiss, Button::new("in-use-cancel").outline().label(t!("alert.cancel")).on_click(|_, window, cx| crate::dialogs::dialog_window::close(window, cx))),
            ]))
    }
}

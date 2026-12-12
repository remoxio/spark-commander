//! F4's Tag Editor: a song's tags and cover, or a picture's EXIF tags.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Disableable, IconName, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use sc_core::edit::exif::{self, COMMON, Item};
use sc_core::edit::tags::{self, Cover, Field, Tags};
use sc_core::t;
use sc_core::viewer::origin::Upload;

use crate::dialogs::Role;
use crate::dialogs::dialog_window::{self, Main};

/// A song or a picture this edits, by its name.
pub(crate) fn offered(name: &str) -> bool {
    tags::is_audio(Path::new(name)) || exif::is_picture(Path::new(name))
}

/// F4's question: the Tag Editor, or the file as binary in the editor; `tagged` is told which, and
/// whether to ask no more.
pub(crate) fn ask(name: &str, window: &mut Window, cx: &mut App, tagged: impl Fn(bool, bool, &mut Window, &mut App) + 'static) {
    use dialog_window::{Choice, Style};
    use std::rc::Rc;
    let text = match tags::is_audio(Path::new(name)) {
        true => t!("tag_editor.ask_audio", name = name),
        false => t!("tag_editor.ask_picture", name = name),
    };
    let ticked = Rc::new(std::cell::Cell::new(false));
    let tagged = Rc::new(tagged);
    let pick = |tags: bool| {
        let (tagged, ticked) = (tagged.clone(), ticked.clone());
        Rc::new(move |window: &mut Window, cx: &mut App| tagged(tags, ticked.get(), window, cx))
    };
    let choices = vec![
        Choice { label: t!("tag_editor.open"), style: Style::Primary, run: pick(true) },
        Choice { label: t!("tag_editor.as_binary"), style: Style::Outline, run: pick(false) },
        Choice { label: t!("tag_editor.cancel"), style: Style::Outline, run: Rc::new(|_, _| {}) },
    ];
    let check = Some((t!("tag_editor.dont_ask"), ticked));
    dialog_window::choose_with_check(name.to_owned(), None, text, check, choices, px(480.), window, cx);
}

/// The Tag Editor on `file`; a server's copy goes back once saved.
pub(crate) fn open(file: PathBuf, upload: Option<Upload>, window: &mut Window, cx: &mut App) -> std::io::Result<()> {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let title = t!("tag_editor.dialog_title", name = name);
    if tags::is_audio(&file) {
        let old = tags::read(&file)?;
        let build = move |main, window: &mut Window, cx: &mut App| {
            let inputs = Field::ALL.map(|field| {
                let value = old.get(field).to_owned();
                cx.new(|cx| InputState::new(window, cx).default_value(value))
            });
            let image = old.cover.as_ref().and_then(picture);
            cx.new(|_| AudioDialog { saved: Saved { file, upload, main }, cover: old.cover.clone(), old, inputs, image })
        };
        let ok = |view: &Entity<AudioDialog>, window: &mut Window, cx: &mut App| view.update(cx, |this, cx| this.save(window, cx));
        dialog_window::show(title, size(px(640.), px(480.)), window, cx, build, ok);
        return Ok(());
    }
    let old = exif::read(&file)?;
    let build = move |main, window: &mut Window, cx: &mut App| {
        let common = COMMON.map(|place| {
            let value = old.iter().find(|item| item.is(place)).map(|item| item.value.clone()).unwrap_or_default();
            let hint = if place == COMMON[0] { "YYYY:MM:DD HH:MM:SS" } else { "" };
            cx.new(|cx| InputState::new(window, cx).default_value(value).placeholder(hint))
        });
        let others = old
            .iter()
            .filter(|item| !COMMON.iter().any(|place| item.is(*place)))
            .map(|item| (item.clone(), item.editable.then(|| cx.new(|cx| InputState::new(window, cx).default_value(item.value.clone())))))
            .collect();
        let add_name = cx.new(|cx| InputState::new(window, cx).placeholder(t!("tag_editor.tag_name")));
        let add_value = cx.new(|cx| InputState::new(window, cx).placeholder(t!("tag_editor.value")));
        let location = exif::location(&old);
        cx.new(|_| ExifDialog { saved: Saved { file, upload, main }, old, common, others, location, add_name, add_value })
    };
    let ok = |view: &Entity<ExifDialog>, window: &mut Window, cx: &mut App| view.update(cx, |this, cx| this.save(window, cx));
    dialog_window::show(title, size(px(640.), px(640.)), window, cx, build, ok);
    Ok(())
}

/// Where it was saved, and how a server's copy goes back.
struct Saved {
    file: PathBuf,
    upload: Option<Upload>,
    main: Option<Main>,
}

impl Saved {
    /// `write`'s outcome: an error keeps the dialog open; a server's copy is sent, its outcome told on the opener.
    fn done(&self, written: std::io::Result<()>, window: &mut Window, cx: &mut App) -> bool {
        if let Err(err) = written {
            window.push_notification(Notification::error(err.to_string()), cx);
            return false;
        }
        let Some(upload) = self.upload.clone() else {
            return true;
        };
        let file = self.file.clone();
        dialog_window::answer(self.main, window, cx, move |window, cx| {
            window
                .spawn(cx, async move |cx| {
                    let sent = cx.background_executor().spawn(async move { upload(&file) }).await;
                    let _ = cx.update(|window, cx| {
                        let note = match sent {
                            Ok(text) => Notification::success(text),
                            Err(err) => Notification::error(t!("remote.save_back_failed", err = err)).autohide(false),
                        };
                        window.push_notification(note, cx);
                    });
                })
                .detach();
        });
        true
    }
}

/// A cover as GPUI takes it: BGRA, at most 256 pixels.
fn picture(cover: &Cover) -> Option<Arc<RenderImage>> {
    let mut pixels = image::load_from_memory(&cover.data).ok()?.thumbnail(256, 256).into_rgba8();
    pixels.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

/// An input with a list under its button to pick from; `shown` picks the list's entries by what is typed.
fn combo(id: &'static str, input: &Entity<InputState>, shown: impl Fn(&str) -> Vec<String> + 'static) -> Div {
    let state = input.clone();
    let button = Button::new(id).ghost().small().icon(IconName::ChevronDown).dropdown_menu(move |mut menu, _, cx| {
        let typed = state.read(cx).value().to_string();
        for text in shown(&typed) {
            let state = state.clone();
            let item = PopupMenuItem::new(text.clone()).on_click(move |_, window, cx| state.update(cx, |state, cx| state.set_value(text.clone(), window, cx)));
            menu = menu.item(item);
        }
        menu
    });
    h_flex().flex_1().gap_1().child(div().flex_1().child(Input::new(input).small())).child(button)
}

fn labelled(label: String, field: impl IntoElement) -> Div {
    h_flex().gap_2().items_center().child(div().w(px(140.)).flex_none().child(label)).child(field)
}

fn buttons(id: &'static str, cx: &mut Context<impl Saving>) -> AnyElement {
    crate::dialogs::responses(cx, [
        (Role::Main, Button::new(id).primary().label(t!("tag_editor.save")).min_w(px(80.)).on_click(cx.listener(|this: &mut _, _, window, cx| {
            if Saving::save(this, window, cx) {
                dialog_window::close(window, cx);
            }
        }))),
        (Role::Dismiss, Button::new("tags-cancel").outline().label(t!("tag_editor.cancel")).min_w(px(80.)).on_click(|_, window, cx| dialog_window::close(window, cx))),
    ])
}

trait Saving: 'static {
    /// False keeps the dialog open.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool
    where
        Self: Sized;
}

struct AudioDialog {
    saved: Saved,
    old: Tags,
    inputs: [Entity<InputState>; 12],
    cover: Option<Cover>,
    image: Option<Arc<RenderImage>>,
}

impl Saving for AudioDialog {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut new = Tags { cover: self.cover.clone(), ..Tags::default() };
        for (field, input) in Field::ALL.into_iter().zip(&self.inputs) {
            new.set(field, input.read(cx).value().trim().to_owned());
        }
        let written = tags::write(&self.saved.file, &self.old, &new);
        self.saved.done(written, window, cx)
    }
}

impl AudioDialog {
    fn replace_cover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| match paths.first().map(|path| Cover::from_file(path)) {
                Some(Ok(cover)) => {
                    this.image = picture(&cover);
                    this.cover = Some(cover);
                    cx.notify();
                }
                Some(Err(err)) => window.push_notification(Notification::error(err.to_string()), cx),
                None => {}
            });
        })
        .detach();
    }
}

impl Render for AudioDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = |field: Field| Input::new(&self.inputs[field as usize]).small();
        let row = |field: Field| labelled(field.label(), div().flex_1().child(input(field)));
        let number = |field: Field| div().w(px(56.)).child(input(field));
        let pair = |number_field: Field, total: Field| {
            labelled(number_field.label(), h_flex().gap_2().items_center().child(number(number_field)).child(total.label()).child(number(total)))
        };
        let shown = match &self.image {
            Some(image) => img(ImageSource::Render(image.clone())).size(px(128.)).object_fit(ObjectFit::Contain).into_any_element(),
            None => div().size(px(128.)).flex().items_center().justify_center().border_1().border_color(cx.theme().border).child(t!("tag_editor.no_cover")).into_any_element(),
        };
        let cover = v_flex()
            .w(px(140.))
            .flex_none()
            .gap_2()
            .items_center()
            .child(t!("tag_editor.cover"))
            .child(shown)
            .child(Button::new("tags-cover-replace").small().outline().label(t!("tag_editor.replace")).on_click(cx.listener(|this, _, window, cx| this.replace_cover(window, cx))))
            .child(Button::new("tags-cover-remove").small().outline().label(t!("tag_editor.remove")).disabled(self.cover.is_none()).on_click(cx.listener(|this, _, _, cx| {
                (this.cover, this.image) = (None, None);
                cx.notify();
            })));
        let fields = v_flex()
            .flex_1()
            .gap_2()
            .children([Field::Title, Field::Artist, Field::Album, Field::AlbumArtist].map(row))
            .child(labelled(Field::Year.label(), div().w(px(110.)).child(input(Field::Year))))
            .child(pair(Field::Track, Field::TrackTotal))
            .child(pair(Field::Disc, Field::DiscTotal))
            .children([Field::Genre, Field::Composer, Field::Comment].map(row));
        v_flex().w_full().gap_3().text_sm().child(h_flex().gap_4().items_start().child(cover).child(fields)).child(buttons("tags-save", cx))
    }
}

struct ExifDialog {
    saved: Saved,
    old: Vec<Item>,
    common: [Entity<InputState>; 7],
    /// The rest, those with an input editable.
    others: Vec<(Item, Option<Entity<InputState>>)>,
    location: Option<String>,
    add_name: Entity<InputState>,
    add_value: Entity<InputState>,
}

impl Saving for ExifDialog {
    /// An empty value takes its tag out.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let common = COMMON.iter().zip(&self.common).map(|(place, input)| (exif::of(*place), input.read(cx).value().trim().to_owned()));
        let others = self.others.iter().map(|(item, input)| (item.clone(), input.as_ref().map_or_else(|| item.value.clone(), |input| input.read(cx).value().trim().to_owned())));
        let new: Vec<Item> = common.chain(others).filter(|(_, value)| !value.is_empty()).map(|(item, value)| item.with_value(value)).collect();
        let written = exif::write(&self.saved.file, &self.old, &new);
        self.saved.done(written, window, cx)
    }
}

impl ExifDialog {
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.add_name.read(cx).value().trim().to_owned();
        let value = self.add_value.read(cx).value().trim().to_owned();
        let Some(item) = exif::named(&name).filter(|item| item.editable) else {
            return window.push_notification(Notification::error(t!("tag_editor.unknown_tag", name = name)), cx);
        };
        let input = match COMMON.iter().position(|place| item.is(*place)) {
            Some(ix) => self.common[ix].clone(),
            None => match self.others.iter().position(|(other, _)| other.is((item.hex, item.group))) {
                Some(ix) if let Some(input) = &self.others[ix].1 => input.clone(),
                _ => {
                    let input = cx.new(|cx| InputState::new(window, cx));
                    self.others.retain(|(other, _)| !other.is((item.hex, item.group)));
                    self.others.push((item, Some(input.clone())));
                    input
                }
            },
        };
        input.update(cx, |input, cx| input.set_value(value, window, cx));
        for typed in [&self.add_name, &self.add_value] {
            typed.update(cx, |typed, cx| typed.set_value("", window, cx));
        }
        cx.notify();
    }

    fn remove_location(&mut self, cx: &mut Context<Self>) {
        self.others.retain(|(item, _)| item.group != exif::Group::GPS);
        self.location = None;
        cx.notify();
    }

    fn remove_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in &self.common {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        (self.others, self.location) = (Vec::new(), None);
        cx.notify();
    }
}

impl Render for ExifDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let common = COMMON.iter().enumerate().map(|(ix, _)| {
            let field = match ix {
                6 => combo("tags-orientation", &self.common[ix], |_| exif::ORIENTATIONS.map(str::to_owned).to_vec()),
                _ => div().flex_1().child(Input::new(&self.common[ix]).small()),
            };
            labelled(exif::common_label(ix), field)
        });
        let location = self.location.clone().map(|location| {
            let remove = Button::new("tags-unplace").small().outline().label(t!("tag_editor.remove_location")).on_click(cx.listener(|this, _, _, cx| this.remove_location(cx)));
            labelled(t!("tag_editor.location"), h_flex().flex_1().gap_2().items_center().child(div().flex_1().child(location)).child(remove))
        });
        let others = self.others.iter().enumerate().map(|(ix, (item, input))| {
            let value = match input {
                Some(input) => div().flex_1().child(Input::new(input).small()),
                None => div().flex_1().truncate().text_color(cx.theme().muted_foreground).child(item.value.clone()),
            };
            let remove = Button::new(("tags-drop", ix)).ghost().small().icon(IconName::Close).on_click(cx.listener(move |this, _, _, cx| {
                this.others.remove(ix);
                cx.notify();
            }));
            h_flex().gap_2().items_center().child(div().w(px(170.)).flex_none().truncate().child(item.name.clone())).child(value).child(remove)
        });
        let list = div().id("tags-others").child(v_flex().gap_1().p_1().children(others).when(self.others.is_empty(), |list| {
            list.child(div().text_color(cx.theme().muted_foreground).child(t!("tag_editor.no_other_tags")))
        }));
        let names = |typed: &str| {
            let typed = typed.to_lowercase();
            exif::names().filter(|name| name.to_lowercase().contains(&typed)).take(60).map(str::to_owned).collect()
        };
        let add = labelled(
            t!("tag_editor.add_tag"),
            h_flex()
                .flex_1()
                .gap_2()
                .child(combo("tags-names", &self.add_name, names))
                .child(div().w(px(150.)).child(Input::new(&self.add_value).small()))
                .child(Button::new("tags-add").small().outline().label(t!("tag_editor.add")).on_click(cx.listener(|this, _, window, cx| this.add(window, cx)))),
        );
        let remove_all = Button::new("tags-clear").outline().label(t!("tag_editor.remove_all")).on_click(cx.listener(|this, _, window, cx| this.remove_all(window, cx)));
        v_flex()
            .w_full()
            .h(px(560.))
            .gap_2()
            .text_sm()
            .children(common)
            .children(location)
            .child(div().pt_2().child(t!("tag_editor.other_tags")))
            .child(crate::dialogs::framed_list(list, cx))
            .child(add)
            .child(h_flex().gap_2().items_center().child(remove_all).child(div().flex_1()).child(buttons("tags-save", cx)))
    }
}

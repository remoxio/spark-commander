//! F4's question on a song or a picture, and the Tag Editor as a form.

use std::io;
use std::path::{Path, PathBuf};

use sc_core::edit::exif::{self, COMMON, Item};
use sc_core::edit::tags::{self, Cover, Field, Tags};
use sc_core::settings::{Settings, TagsOrBinary};
use sc_core::t;
use sc_core::viewer::origin::Upload;

use super::Asked;
use crate::dialog::Form;
use crate::{App, Purpose};

/// The file F4 opened, waiting on its question or its form.
pub struct Opened {
    path: PathBuf,
    title: Option<String>,
    upload: Option<Upload>,
    tags: Option<Shown>,
}

/// What the form shows, and what each of its fields is.
enum Shown {
    Song(Tags),
    Picture(Vec<Item>, Vec<Role>),
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Common(usize),
    /// An editable one of the file's own, by its place in the list read.
    Other(usize),
    /// Raw bytes, kept while checked.
    Keep(usize),
    Unplace,
    AddName,
    AddValue,
    Clear,
    Note,
}

/// A song or a picture that has something in it.
pub fn offered(path: &Path) -> bool {
    (tags::is_audio(path) || exif::is_picture(path)) && path.metadata().is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

const SONG: [Field; 5] = [Field::Title, Field::Artist, Field::Album, Field::AlbumArtist, Field::Year];
const LATER: [Field; 3] = [Field::Genre, Field::Composer, Field::Comment];

impl App {
    pub fn ask_tags(&mut self, path: PathBuf, title: Option<String>, upload: Option<Upload>) {
        let name = title.clone().unwrap_or_else(|| path.file_name().unwrap_or_default().to_string_lossy().into_owned());
        let text = match tags::is_audio(&path) {
            true => t!("tag_editor.ask_audio", name = name),
            false => t!("tag_editor.ask_picture", name = name),
        };
        let form = Form::new(name)
            .note(&text)
            .check(&t!("tag_editor.dont_ask"), false)
            .buttons(vec![t!("tag_editor.open"), t!("tag_editor.as_binary"), t!("tag_editor.cancel")]);
        let opened = Opened { path, title, upload, tags: None };
        self.form = Some((form, Purpose::Edit(Asked::Tags(Box::new(opened)))));
    }

    /// The Tag Editor on `path`, unasked.
    pub fn open_tags(&mut self, path: PathBuf, title: Option<String>, upload: Option<Upload>) {
        self.tags_form(Opened { path, title, upload, tags: None })
    }

    /// "Don't ask again": F4 opens `path`'s kind as `choice` from now on, in the window too.
    fn keep_tags_or_binary(&mut self, path: &Path, choice: TagsOrBinary) {
        let saved = Settings::load().and_then(|mut fresh| {
            *fresh.editor.tags_or_binary(path) = choice;
            fresh.save()
        });
        match saved {
            Ok(()) => *self.settings.editor.tags_or_binary(path) = choice,
            Err(err) => self.say(t!("main.error.save_settings", err = err), true),
        }
    }

    pub fn tags_answered(&mut self, mut opened: Opened, form: &Form) {
        let Some(shown) = opened.tags.take() else {
            let choice = match form.button() {
                0 => TagsOrBinary::TagEditor,
                1 => TagsOrBinary::Binary,
                _ => return,
            };
            if form.checked(1) {
                self.keep_tags_or_binary(&opened.path, choice);
            }
            return match choice {
                TagsOrBinary::TagEditor => self.tags_form(opened),
                _ => self.open_text_editor(Some(opened.path), opened.title, opened.upload),
            };
        };
        let written = match &shown {
            Shown::Song(old) => song(old, form, &opened.path).and_then(|new| tags::write(&opened.path, old, &new)),
            Shown::Picture(old, roles) => picture(old, roles, form).and_then(|new| exif::write(&opened.path, old, &new)),
        };
        let name = opened.title.clone().unwrap_or_else(|| opened.path.display().to_string());
        if let Err(err) = written {
            return self.say(format!("{name}: {err}"), true);
        }
        let Some(upload) = opened.upload else {
            return self.say(t!("tag_editor.saved", name = name), false);
        };
        self.background(move || {
            let sent = upload(&opened.path);
            Box::new(move |app: &mut App| match sent {
                Ok(text) => app.say(text, false),
                Err(err) => app.say(t!("remote.save_back_failed", err = err), true),
            })
        });
    }

    fn tags_form(&mut self, mut opened: Opened) {
        let name = opened.title.clone().unwrap_or_else(|| opened.path.file_name().unwrap_or_default().to_string_lossy().into_owned());
        let read = match tags::is_audio(&opened.path) {
            true => tags::read(&opened.path).map(|old| (song_form(&old), Shown::Song(old))),
            false => exif::read(&opened.path).map(|old| {
                let (form, roles) = picture_form(&old);
                (form, Shown::Picture(old, roles))
            }),
        };
        match read {
            Ok((mut form, shown)) => {
                form.title = t!("tag_editor.dialog_title", name = name);
                opened.tags = Some(shown);
                self.form = Some((form, Purpose::Edit(Asked::Tags(Box::new(opened)))));
            }
            Err(err) => self.say(format!("{name}: {err}"), true),
        }
    }
}

/// A song's form: its fields, a track and a disc as `3/12`, its cover.
fn song_form(old: &Tags) -> Form {
    let mut form = Form::new("");
    for field in SONG {
        form = form.text(&field.label(), old.get(field), Vec::new());
    }
    for (number, total) in [(Field::Track, Field::TrackTotal), (Field::Disc, Field::DiscTotal)] {
        let pair = [old.get(number), old.get(total)].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("/");
        form = form.text(&number.label(), &pair, Vec::new());
    }
    for field in LATER {
        form = form.text(&field.label(), old.get(field), Vec::new());
    }
    let cover = match &old.cover {
        Some(cover) => t!("tag_editor.cover_is", kind = cover.mime, size = sc_core::human_size(cover.data.len() as u64)),
        None => t!("tag_editor.no_cover"),
    };
    form = form.note(&cover);
    if old.cover.is_some() {
        form = form.check(&t!("tag_editor.remove_cover"), false);
    }
    form.text(&t!("tag_editor.new_cover"), "", Vec::new())
}

/// A picture's form: the common tags, where it was taken, its others, and one to add.
fn picture_form(old: &[Item]) -> (Form, Vec<Role>) {
    let mut form = Form::new("");
    let mut roles = Vec::new();
    for (ix, place) in COMMON.iter().enumerate() {
        let value = old.iter().find(|item| item.is(*place)).map_or("", |item| item.value.as_str());
        let history = if ix == 6 { exif::ORIENTATIONS.map(str::to_owned).to_vec() } else { Vec::new() };
        form = form.text(&exif::common_label(ix), value, history);
        roles.push(Role::Common(ix));
    }
    if let Some(location) = exif::location(old) {
        form = form.note(&format!("{}: {location}", t!("tag_editor.location"))).check(&t!("tag_editor.remove_location"), false);
        roles.extend([Role::Note, Role::Unplace]);
    }
    form = form.note(&t!("tag_editor.clear_removes"));
    roles.push(Role::Note);
    for (ix, item) in old.iter().enumerate().filter(|(_, item)| !COMMON.iter().any(|place| item.is(*place))) {
        form = match item.editable {
            true => form.text(&item.name, &item.value, Vec::new()),
            false => form.check(&t!("tag_editor.keep", tag = item.name), true),
        };
        roles.push(if item.editable { Role::Other(ix) } else { Role::Keep(ix) });
    }
    let names: Vec<String> = exif::names().map(str::to_owned).collect();
    form = form.text(&t!("tag_editor.add_tag"), "", names).text(&t!("tag_editor.value"), "", Vec::new()).check(&t!("tag_editor.remove_all"), false);
    roles.extend([Role::AddName, Role::AddValue, Role::Clear]);
    (form, roles)
}

fn song(old: &Tags, form: &Form, path: &Path) -> io::Result<Tags> {
    let mut new = old.clone();
    let mut ix = 0;
    let mut next = || {
        ix += 1;
        form.value(ix - 1).trim().to_owned()
    };
    for field in SONG {
        new.set(field, next());
    }
    for (number, total) in [(Field::Track, Field::TrackTotal), (Field::Disc, Field::DiscTotal)] {
        let typed = next();
        let (first, second) = typed.split_once('/').unwrap_or((&typed, ""));
        new.set(number, first.trim().to_owned());
        new.set(total, second.trim().to_owned());
    }
    for field in LATER {
        new.set(field, next());
    }
    // The cover's note, then its check where it has one.
    let at = SONG.len() + 2 + LATER.len() + 1;
    let file_at = match old.cover.is_some() {
        true if form.checked(at) => {
            new.cover = None;
            at + 1
        }
        true => at + 1,
        false => at,
    };
    let file = form.value(file_at).trim();
    if !file.is_empty() {
        let folder = path.parent().unwrap_or(Path::new(""));
        new.cover = Some(Cover::from_file(&sc_core::command::resolve(file, folder))?);
    }
    Ok(new)
}

/// An empty value takes its tag out.
fn picture(old: &[Item], roles: &[Role], form: &Form) -> io::Result<Vec<Item>> {
    let at = |wanted: Role| roles.iter().position(|role| *role == wanted);
    if at(Role::Clear).is_some_and(|ix| form.checked(ix)) {
        return Ok(Vec::new());
    }
    let unplace = at(Role::Unplace).is_some_and(|ix| form.checked(ix));
    let mut new = Vec::new();
    for (ix, role) in roles.iter().enumerate() {
        let item = match *role {
            Role::Common(common) => exif::of(COMMON[common]).with_value(form.value(ix).trim().to_owned()),
            Role::Other(other) => old[other].clone().with_value(form.value(ix).trim().to_owned()),
            Role::Keep(other) if form.checked(ix) => old[other].clone(),
            _ => continue,
        };
        if !item.value.is_empty() && !(unplace && item.group == exif::Group::GPS) {
            new.push(item);
        }
    }
    let (name, value) = (at(Role::AddName).map_or("", |ix| form.value(ix).trim()), at(Role::AddValue).map_or("", |ix| form.value(ix).trim()));
    if !name.is_empty() {
        let added = exif::named(name).filter(|item| item.editable).ok_or_else(|| io::Error::other(t!("tag_editor.unknown_tag", name = name)))?;
        new.retain(|item| !item.is((added.hex, added.group)));
        if !value.is_empty() {
            new.push(added.with_value(value.to_owned()));
        }
    }
    Ok(new)
}

//! The Files, Mark, Commands and Help menus' tools, as the window's: Pack,
//! Unpack, Test, checksums, Split and Combine, links, attributes, Properties,
//! occupied space, Download, names onto the clipboard, the selection in a
//! file, the activity log, a terminal, a server's address, About and updates.
//! Their work runs in the queue, as the copies'.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use sc_core::archive::packing::{self, Format, Pack, Unpack};
use sc_core::ops::attributes::{self, BITS, Change};
use sc_core::ops::checksum::{self, Create, Method};
use sc_core::ops::links::{self, Kind as LinkKind};
use sc_core::ops::space::{self, Space};
use sc_core::ops::{download, split};
use sc_core::remote::Address;
use sc_core::system::clipboard;
use sc_core::system::properties::{self, Kind};
use sc_core::{Panel, command, grouped, human_size, t};

use crate::dialog::{Chooser, Form, List};
use crate::{App, Purpose};

/// Pack's levels, 0 stores.
const LEVELS: [(u8, &str); 5] = [(0, "store"), (1, "fastest"), (5, "normal"), (7, "maximum"), (9, "ultra")];
/// Split's part sizes to start from.
const PART: &str = "100 MB";

/// What a tool's dialog asks.
pub enum Asked {
    Pack { folder: PathBuf, names: Vec<OsString> },
    Unpack(Vec<PathBuf>),
    Checksums { folder: PathBuf, names: Vec<OsString> },
    Split(PathBuf, PathBuf),
    Combine(split::Parts, PathBuf),
    Link { folder: PathBuf, names: Vec<OsString>, kinds: Vec<LinkKind> },
    Attributes { side: usize, paths: Vec<PathBuf>, time: String },
    Download(PathBuf),
    /// Save (true) or load the marks.
    Selection(bool, PathBuf),
    Server,
    FindFiles,
    RenameRules,
    Sync,
    Synchronize,
    /// Read and closed.
    Info,
}

fn level_label(id: &str) -> String {
    match id {
        "store" => t!("pack.level.store"),
        "fastest" => t!("pack.level.fastest"),
        "maximum" => t!("pack.level.maximum"),
        "ultra" => t!("pack.level.ultra"),
        _ => t!("pack.level.normal"),
    }
}

impl App {
    /// The other panel's folder where it is this computer's, else this one's.
    fn local_target(&self) -> PathBuf {
        let other = self.sides[1 - self.active].tabs.current();
        match other.remote().is_none() && !other.in_archive() {
            true => other.folder().to_owned(),
            false => self.panel().folder().to_owned(),
        }
    }

    /// The chosen entries on this computer, outside archives; else says why not, `what` naming the work.
    fn local_chosen(&mut self, what: &str) -> Option<(PathBuf, Vec<OsString>)> {
        let panel = self.panel();
        if panel.remote().is_some() || panel.in_archive() {
            self.say(t!("pack.local_only", what = what), true);
            return None;
        }
        let names: Vec<OsString> = panel.chosen().iter().map(|entry| entry.name.clone()).collect();
        Some((panel.folder().to_owned(), names)).filter(|(_, names)| !names.is_empty())
    }

    fn info(&mut self, title: String, text: &str) {
        let form = Form::new(title).note(text).buttons(vec![t!("properties.close")]);
        self.form = Some((form, Purpose::Tool(Asked::Info)));
    }

    /// Alt+F5.
    pub(crate) fn pack(&mut self) {
        let Some((folder, names)) = self.local_chosen("packing") else { return };
        let base = match names.as_slice() {
            [one] => one.to_string_lossy().into_owned(),
            _ => folder.file_name().map_or("archive".into(), |name| name.to_string_lossy().into_owned()),
        };
        let target = self.local_target().join(Format::Zip.rename(&base));
        let formats = Format::ALL.iter().map(|format| format.label().to_owned()).collect();
        let levels = LEVELS.iter().map(|(_, id)| level_label(id)).collect();
        let form = Form::new(t!("pack.dialog_title"))
            .text(&t!("pack.label", count = names.len()), &target.display().to_string(), Vec::new())
            .choice(&t!("pack.format"), formats, 0)
            .choice(&t!("pack.compression"), levels, 2)
            .check(&t!("pack.encrypt"), false)
            .secret(&t!("pack.unpack.password"))
            .check(&t!("pack.split"), false)
            .text(&t!("pack.split_unit"), "100", Vec::new())
            .check(&t!("pack.move_files"), false)
            .check(&t!("pack.separate"), false);
        self.form = Some((form, Purpose::Tool(Asked::Pack { folder, names })));
    }

    /// Alt+F9: the chosen archives into the other panel's folder.
    pub(crate) fn unpack(&mut self) {
        let Some((folder, names)) = self.local_chosen("unpacking") else { return };
        let archives: Vec<PathBuf> = names.iter().filter(|name| sc_core::archive::is_archive(name)).map(|name| folder.join(name)).collect();
        if archives.is_empty() {
            return self.say(t!("pack.unpack.choose"), true);
        }
        let target = self.local_target().display().to_string();
        let form = Form::new(t!("pack.unpack.dialog_title"))
            .text(&t!("pack.unpack.label", count = archives.len()), &target, Vec::new())
            .text(&t!("pack.unpack.mask"), "*", Vec::new())
            .check(&t!("pack.unpack.with_paths"), true)
            .check(&t!("pack.unpack.overwrite"), false)
            .check(&t!("pack.unpack.separate"), false)
            .secret(&t!("pack.unpack.password"));
        self.form = Some((form, Purpose::Tool(Asked::Unpack(archives))));
    }

    pub(crate) fn test_archives(&mut self) {
        let Some((folder, names)) = self.local_chosen("testing") else { return };
        let archives: Vec<PathBuf> = names.iter().filter(|name| sc_core::archive::is_archive(name)).map(|name| folder.join(name)).collect();
        match archives.is_empty() {
            true => self.say(t!("pack.test.choose"), true),
            false => drop(self.transfers.queue.push_task(packing::test(archives, None))),
        }
    }

    pub(crate) fn create_checksums(&mut self) {
        let Some((folder, names)) = self.local_chosen("creating_checksums") else { return };
        let base = match names.as_slice() {
            [one] => one.to_string_lossy().into_owned(),
            _ => folder.file_name().map_or("checksums".into(), |name| name.to_string_lossy().into_owned()),
        };
        let file = folder.join(format!("{base}.{}", Method::Md5.extension()));
        let methods = Method::ALL.iter().map(|method| method.label().to_owned()).collect();
        let at = Method::ALL.iter().position(|method| *method == Method::Md5).unwrap_or(0);
        let form = Form::new(t!("checksum.dialog_title"))
            .text(&t!("checksum.save_as"), &file.display().to_string(), Vec::new())
            .choice(&t!("scmd.checksum.method"), methods, at)
            .check(&t!("checksum.separate"), false);
        self.form = Some((form, Purpose::Tool(Asked::Checksums { folder, names })));
    }

    pub(crate) fn verify_checksums(&mut self) {
        let Some((folder, names)) = self.local_chosen("verifying_checksums") else { return };
        let files: Vec<PathBuf> = names.iter().map(|name| folder.join(name)).filter(|path| Method::of(path).is_some()).collect();
        match files.is_empty() {
            true => self.say(t!("checksum.verify.choose"), true),
            false => drop(self.transfers.queue.push_task(checksum::verify(files))),
        }
    }

    pub(crate) fn split_file(&mut self) {
        if self.local_chosen("splitting").is_none() {
            return;
        }
        let panel = self.panel();
        let Some(entry) = panel.current_entry().filter(|entry| !entry.is_dir) else {
            return self.say(t!("split.choose"), true);
        };
        let (file, base) = (panel.folder().join(&entry.name), panel.folder().to_owned());
        let form = Form::new(t!("split.dialog_title"))
            .text(&t!("split.label", name = entry.display_name()), &self.local_target().display().to_string(), Vec::new())
            .text(&t!("split.part_size"), PART, Vec::new());
        self.form = Some((form, Purpose::Tool(Asked::Split(file, base))));
    }

    pub(crate) fn combine_files(&mut self) {
        if self.local_chosen("combining").is_none() {
            return;
        }
        let panel = self.panel();
        let parts = panel.current_entry().and_then(|entry| split::parts_of(&panel.folder().join(&entry.name)));
        let Some(parts) = parts else {
            return self.say(t!("split.combine.choose"), true);
        };
        let (target, base) = (self.local_target().join(&parts.name), panel.folder().to_owned());
        let form = Form::new(t!("split.combine.dialog_title")).text(&t!("split.combine.label"), &target.display().to_string(), Vec::new());
        self.form = Some((form, Purpose::Tool(Asked::Combine(parts, base))));
    }

    /// Ctrl+Shift+F5: links to the chosen, in the other panel's folder.
    pub(crate) fn create_link(&mut self) {
        let Some((folder, names)) = self.local_chosen("making_links") else { return };
        let chosen = self.panel().chosen();
        let (folders, files) = (chosen.iter().any(|entry| entry.is_dir), chosen.iter().any(|entry| !entry.is_dir));
        let kinds: Vec<LinkKind> = LinkKind::ALL.iter().copied().filter(|kind| kind.fits(folders, files)).collect();
        let into = self.local_target();
        let (label, at) = match names.as_slice() {
            [one] => (t!("ops.link.label_one", name = one.to_string_lossy()), into.join(one)),
            many => (t!("ops.link.label_many", count = many.len()), into),
        };
        let form = Form::new(t!("ops.link.dialog_title"))
            .text(&label, &at.display().to_string(), Vec::new())
            .choice(&t!("scmd.link.kind"), kinds.iter().map(|kind| kind.label()).collect(), 0);
        self.form = Some((form, Purpose::Tool(Asked::Link { folder, names, kinds })));
    }

    /// The permission bits each kept, on or off, and the time.
    pub(crate) fn change_attributes(&mut self) {
        let side = self.active;
        let panel = self.panel();
        if panel.in_archive() {
            return self.say(t!("attributes.in_archive"), true);
        }
        let chosen = panel.chosen();
        if chosen.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = chosen.iter().map(|entry| panel.folder().join(&entry.name)).collect();
        let modes: Vec<u32> = chosen.iter().filter_map(|entry| attributes::mode_of(&entry.attributes)).collect();
        let common = attributes::common_bits(&modes);
        let time = chosen.first().and_then(|entry| entry.modified).map(sc_core::dates::date_time_seconds).unwrap_or_default();
        let title = match chosen.as_slice() {
            [one] => t!("attributes.dialog_title_one", name = one.display_name()),
            many => t!("attributes.dialog_title_many", count = many.len()),
        };
        let states = || vec!["–".to_owned(), "✓".to_owned(), "✗".to_owned()];
        let whose = [t!("attributes.owner"), t!("attributes.group"), t!("attributes.others")];
        let what = [t!("attributes.read"), t!("attributes.write"), t!("attributes.execute")];
        let mut form = Form::new(title);
        for (ix, state) in common.iter().enumerate() {
            let at = match state {
                Some(true) => 1,
                Some(false) => 2,
                None => 0,
            };
            form = form.choice(&format!("{} · {}", whose[ix / 3], what[ix % 3]), states(), at);
        }
        let form = form.text(&t!("attributes.change_time"), &time, Vec::new()).check(&t!("attributes.recurse"), false);
        self.form = Some((form, Purpose::Tool(Asked::Attributes { side, paths, time })));
    }

    /// Alt+Enter: the entry at the cursor; a folder's contents counted first.
    pub(crate) fn properties(&mut self) {
        let panel = self.panel();
        if panel.in_archive() {
            return self.say(t!("properties.in_archive"), true);
        }
        let path = match panel.current_entry() {
            Some(entry) if !entry.is_parent() => panel.folder().join(&entry.name),
            _ => panel.folder().to_owned(),
        };
        let (fs, local) = (panel.fs(), panel.remote().is_none());
        let location = match panel.remote() {
            Some(remote) => format!("{}{}", remote.url(), path.parent().unwrap_or(&path).display()),
            None => crate::ui::tilde(&path.parent().unwrap_or(&path).display().to_string()),
        };
        let name = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
        self.busy = Some(t!("properties.contents_counting"));
        self.background(move || {
            let read = properties::of(&*fs, local, &path);
            let mut space = Space::default();
            let counted = read.as_ref().is_ok_and(|p| p.is_dir).then(|| space::measure(&*fs, &path, &mut space, &AtomicBool::new(false), &mut |_| {}));
            Box::new(move |app: &mut App| {
                app.busy = None;
                let p = match read {
                    Ok(p) => p,
                    Err(err) => return app.say(format!("{name}: {err}"), true),
                };
                let line = |label: String, value: String| format!("{label} {value}");
                let kind = match &p.kind {
                    Kind::File => t!("properties.kind.file"),
                    Kind::Folder => t!("properties.kind.folder"),
                    Kind::Link(target) if target.is_empty() => t!("properties.kind.link"),
                    Kind::Link(target) => t!("properties.kind.link_to", target = target),
                };
                let time = |time: Option<std::time::SystemTime>| time.map(sc_core::dates::date_time_seconds).unwrap_or_default();
                let mut lines = vec![line(t!("properties.name"), name.clone()), line(t!("properties.location"), location), line(t!("properties.type"), kind)];
                match counted {
                    Some(_) => lines.push(line(
                        t!("properties.contents_label"),
                        t!("properties.contents", file_count = space.files, files = grouped(space.files), folder_count = space.dirs, folders = grouped(space.dirs), count = space.bytes, bytes = grouped(space.bytes), size = human_size(space.bytes)),
                    )),
                    None => lines.push(line(t!("properties.size_label"), t!("properties.size", count = p.size, bytes = grouped(p.size), size = human_size(p.size)))),
                }
                lines.push(line(t!("properties.modified"), time(p.modified)));
                if p.accessed.is_some() {
                    lines.push(line(t!("properties.accessed"), time(p.accessed)));
                }
                if p.created.is_some() {
                    lines.push(line(t!("properties.created"), time(p.created)));
                }
                if let Some(mode) = p.mode {
                    let text: String = BITS.iter().map(|(bit, letter)| if mode & bit != 0 { *letter } else { '-' }).collect();
                    lines.push(line(t!("properties.permissions"), format!("{text} ({:03o})", mode & 0o777)));
                }
                if let (Some(owner), Some(group)) = (&p.owner, &p.group) {
                    lines.push(line(t!("properties.owner"), format!("{owner} / {group}")));
                }
                app.info(t!("properties.dialog_title"), &lines.join("\n"));
            })
        });
    }

    /// Ctrl+L: the chosen entries' files, folders and bytes; the folders keep their size in the panel.
    pub(crate) fn occupied_space(&mut self, all_folders: bool) {
        let (side, panel) = (self.active, self.panel());
        if panel.in_archive() {
            return self.say(t!("panel.space.in_archive"), true);
        }
        let entries: Vec<(OsString, bool)> = match all_folders {
            true => panel.entries().iter().filter(|entry| entry.is_dir && !entry.is_parent()).map(|entry| (entry.name.clone(), true)).collect(),
            false => panel.chosen().iter().map(|entry| (entry.name.clone(), entry.is_dir)).collect(),
        };
        if entries.is_empty() {
            return;
        }
        let (fs, folder) = (panel.fs(), panel.folder().to_owned());
        self.busy = Some(t!("panel.space.counting"));
        self.background(move || {
            let (mut total, mut sizes) = (Space::default(), Vec::new());
            for (name, is_dir) in entries {
                let mut space = Space::default();
                let _ = space::measure(&*fs, &folder.join(&name), &mut space, &AtomicBool::new(false), &mut |_| {});
                if is_dir {
                    total.dirs += 1;
                    sizes.push((name, space.bytes));
                }
                (total.files, total.dirs, total.bytes, total.unreadable) = (total.files + space.files, total.dirs + space.dirs, total.bytes + space.bytes, total.unreadable + space.unreadable);
            }
            Box::new(move |app: &mut App| {
                app.busy = None;
                let panel = app.sides[side].tabs.current_mut();
                if panel.folder() == folder {
                    for (name, bytes) in sizes {
                        panel.set_measured(name, bytes);
                    }
                }
                if !all_folders {
                    let bytes = t!("panel.space.bytes", count = total.bytes, size = grouped(total.bytes), human = human_size(total.bytes));
                    let mut text = format!("{} {}\n{} {}\n{} {bytes}", t!("panel.space.files"), grouped(total.files), t!("panel.space.folders"), grouped(total.dirs), t!("panel.space.total"));
                    if total.unreadable > 0 {
                        text = format!("{text}\n{}", t!("panel.space.unreadable", count = total.unreadable));
                    }
                    app.info(t!("panel.space.title"), &text);
                }
            })
        });
    }

    pub(crate) fn download_link(&mut self) {
        let panel = self.panel();
        if panel.remote().is_some() || panel.in_archive() {
            return self.say(t!("download.local_only"), true);
        }
        let folder = panel.folder().to_owned();
        let pasted = clipboard::text().map(|text| text.trim().to_owned()).filter(|text| download::is_link(text)).unwrap_or_default();
        let form = Form::new(t!("download.dialog_title"))
            .text(&t!("download.link"), &pasted, Vec::new())
            .text(&t!("download.save_as"), "", Vec::new())
            .note(&t!("download.into", folder = crate::ui::tilde(&folder.display().to_string())));
        self.form = Some((form, Purpose::Tool(Asked::Download(folder))));
    }

    /// Mark › Copy Names: the chosen names, with their path and details as asked, on the system's clipboard.
    pub(crate) fn copy_names(&mut self, path: bool, details: bool) {
        let text = self.panel().names_text(path, details);
        if !text.is_empty() && !clipboard::set_text(&text) {
            self.say(t!("scmd.clipboard.no_tool"), true);
        }
    }

    pub(crate) fn selection_file(&mut self, save: bool) {
        let panel = self.panel();
        if panel.remote().is_some() || panel.in_archive() {
            return self.say(t!("mark.selection_file.not_local"), true);
        }
        let folder = panel.folder().to_owned();
        let (title, label) = match save {
            true => (t!("mark.save_selection.title"), t!("mark.save_selection.label")),
            false => (t!("mark.load_selection.title"), t!("mark.load_selection.label")),
        };
        let form = Form::new(title).text(&label, &folder.join("selection.txt").display().to_string(), Vec::new());
        self.form = Some((form, Purpose::Tool(Asked::Selection(save, folder))));
    }

    /// Commands › Activity Log: what ran, newest first.
    pub(crate) fn activity_log(&mut self) {
        let entries = sc_core::activity::recent();
        if entries.is_empty() {
            return self.say(t!("activity.empty"), false);
        }
        let items = entries
            .iter()
            .map(|entry| {
                let note = entry.note.as_deref().map(|note| format!(" — {note}")).unwrap_or_default();
                format!("{}  {}{note}", sc_core::dates::date_time(entry.time()), entry.title)
            })
            .collect();
        self.chooser = Some(Chooser { title: t!("activity.title"), items, at: 0, checked: None, keys: t!("scmd.close_key"), list: List::Activity });
    }

    /// The desktop's terminal in the panel's folder.
    pub(crate) fn open_terminal(&mut self) {
        let folder = self.panel().folder().to_owned();
        if self.panel().remote().is_some() {
            return self.say(t!("scmd.command_line.not_on_server"), true);
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        let opened = sc_core::system::desktop::open_terminal(&folder);
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        let opened = sc_core::edit::edit_externally(if cfg!(windows) { "wt.exe -d" } else { "open -a Terminal" }, &folder);
        if let Err(err) = opened {
            self.say(t!("context_menu.terminal_failed", err = err), true);
        }
    }

    /// Commands › Connect to Server: an address, as the panel's path bar takes it.
    pub(crate) fn ask_server(&mut self) {
        let form = Form::new(sc_core::menu::name(sc_core::menu::Command::ConnectToServer)).text(&t!("scmd.server.address"), "sftp://", Vec::new()).note(&t!("scmd.server.hint"));
        self.form = Some((form, Purpose::Tool(Asked::Server)));
    }

    pub(crate) fn about(&mut self) {
        let mut text = format!("{} {}\n{}\n\n{}\n{}", sc_core::about::NAME, sc_core::about::VERSION, t!("about.tagline"), sc_core::about::WEBSITE, sc_core::about::LICENCE.0);
        text += &format!("\n\n{}:", t!("about.libraries"));
        for part in sc_core::about::LIBRARIES {
            text += &format!("\n{} ({})", part.name, part.licence);
        }
        self.info(t!("about.title"), &text);
    }

    /// The project's page in the desktop's browser; its address said too, for a terminal without one.
    pub(crate) fn website(&mut self) {
        let site = sc_core::about::WEBSITE;
        let opener = if cfg!(windows) { "explorer.exe" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        let _ = sc_core::edit::edit_externally(opener, std::path::Path::new(site));
        self.say(site, false);
    }

    pub(crate) fn check_for_updates(&mut self) {
        self.busy = Some(t!("command.check_for_updates"));
        self.background(|| {
            let found = sc_core::update::newer();
            Box::new(move |app: &mut App| {
                app.busy = None;
                let current = env!("CARGO_PKG_VERSION");
                match found {
                    Ok(Some(release)) => app.say(format!("{}\n{}", t!("update.newer", version = release.version, current = current), release.page), false),
                    Ok(None) => app.say(t!("update.latest", current = current), false),
                    Err(err) => app.say(t!("update.failed", err = err), true),
                }
            })
        });
    }

    pub(crate) fn tool_answered(&mut self, asked: Asked, form: &Form, ok: bool) {
        if !ok {
            return;
        }
        let queue = self.transfers.queue.clone();
        match asked {
            Asked::Info => {}
            Asked::FindFiles => self.find_files(form),
            Asked::RenameRules => self.rename_rules_given(form),
            Asked::Sync => self.sync_compare(form),
            Asked::Synchronize => self.synchronize(),
            Asked::Pack { folder, names } => {
                let format = Format::ALL[form.chosen(1).min(Format::ALL.len() - 1)];
                let archive = command::resolve(&format.rename(form.value(0).trim()), &folder);
                let password = form.value(4).to_owned();
                let encrypt = form.checked(3) && format.encrypts();
                if encrypt && password.is_empty() {
                    return self.say(t!("pack.password_missing"), true);
                }
                let volume_mb = match form.checked(5) && !format.compressed_tar() {
                    false => None,
                    true => match form.value(6).trim().parse::<u64>() {
                        Ok(mb) if mb > 0 => Some(mb),
                        _ => return self.say(t!("pack.volume_invalid"), true),
                    },
                };
                let level = LEVELS[form.chosen(2).min(LEVELS.len() - 1)].0;
                let pack = Pack { archive, format, level, folder, names, password: encrypt.then_some(password), volume_mb, move_files: form.checked(7), separate: form.checked(8) };
                queue.push_task(packing::pack(pack));
                self.panel_mut().mark_all(false);
            }
            Asked::Unpack(archives) => {
                let base = self.panel().folder().to_owned();
                let password = Some(form.value(5).to_owned()).filter(|password| !password.is_empty());
                let unpack = Unpack {
                    archives,
                    target: command::resolve(form.value(0).trim(), &base),
                    mask: form.value(1).trim().to_owned(),
                    with_paths: form.checked(2),
                    overwrite: form.checked(3),
                    separate: form.checked(4),
                    password,
                };
                queue.push_task(packing::unpack(unpack));
            }
            Asked::Checksums { folder, names } => {
                let method = Method::ALL[form.chosen(1).min(Method::ALL.len() - 1)];
                let text = form.value(0).trim();
                // The file's extension follows the method.
                let file = command::resolve(text, &folder);
                let file = match Method::of(&file) {
                    Some(_) => file.with_extension(method.extension()),
                    None => PathBuf::from(format!("{}.{}", file.display(), method.extension())),
                };
                queue.push_task(checksum::create(Create { folder, names, method, file, separate: form.checked(2) }));
            }
            Asked::Split(file, base) => {
                let size = form.value(1).to_owned();
                let Some(bytes) = split::parse_size(&size) else {
                    return self.say(t!("split.bad_size", size = size), true);
                };
                queue.push_task(split::split(file, command::resolve(form.value(0).trim(), &base), bytes));
            }
            Asked::Combine(parts, base) => drop(queue.push_task(split::combine(parts, command::resolve(form.value(0).trim(), &base)))),
            Asked::Link { folder, names, kinds } => {
                let Some(&kind) = kinds.get(form.chosen(1)) else { return };
                let at = command::resolve(form.value(0).trim(), &folder);
                let items: Vec<(PathBuf, PathBuf)> = match names.as_slice() {
                    // Into a folder named, as ln's.
                    [one] if at.is_dir() && at != folder.join(one) => vec![(folder.join(one), at.join(one))],
                    [one] => vec![(folder.join(one), at.clone())],
                    many => many.iter().map(|name| (folder.join(name), at.join(name))).collect(),
                };
                match links::create(kind, &items) {
                    Err((err, rest)) if err.kind() == std::io::ErrorKind::PermissionDenied && kind != LinkKind::Shortcut => {
                        let what = t!("ops.link.making", kind = kind.id());
                        let action = sc_core::system::elevate::Action::Link { kind, items: rest };
                        let form = Form::new(t!("main.admin.title")).note(&t!("main.admin.offer", what = what)).buttons(vec![t!("main.admin.button"), t!("alert.cancel")]);
                        self.form = Some((form, Purpose::Ops(crate::ops::Asked::Admin(action))));
                    }
                    Err((err, _)) => self.say(t!("ops.link.failed", err = err), true),
                    Ok(()) => self.panel_mut().mark_all(false),
                }
                for ix in 0..2 {
                    self.navigate_on(ix, Panel::reload);
                }
            }
            Asked::Attributes { side, paths, time } => {
                let mut change = Change { recurse: form.checked(10), ..Change::default() };
                for (ix, (bit, _)) in BITS.iter().enumerate() {
                    match form.chosen(ix) {
                        1 => change.set |= bit,
                        2 => change.clear |= bit,
                        _ => {}
                    }
                }
                let typed = form.value(9).trim();
                if typed != time.trim() && !typed.is_empty() {
                    match attributes::parse_time(typed) {
                        Some(when) => change.modified = Some(when),
                        None => return self.say(t!("attributes.bad_time", text = typed), true),
                    }
                }
                let fs = self.sides[side].tabs.current().fs();
                queue.push_task(attributes::task(fs, paths, change));
            }
            Asked::Download(folder) => {
                let link = form.value(0).trim().to_owned();
                if !download::is_link(&link) {
                    return self.say(t!("download.problem.not_link"), true);
                }
                let name = Some(form.value(1).trim().to_owned()).filter(|name| !name.is_empty());
                if let Some(name) = &name
                    && download::safe_name(name).is_none()
                {
                    return self.say(t!("download.problem.bad_name"), true);
                }
                let (ask, _) = self.asker();
                queue.push_task(download::download(link, folder, name, ask));
            }
            Asked::Selection(save, folder) => {
                let path = command::resolve(form.value(0).trim(), &folder);
                let done = match save {
                    true => sc_core::save_selection(&path, &self.panel().marked_names()).map(|()| self.navigate(Panel::reload)),
                    false => sc_core::load_selection(&path).map(|names| self.panel_mut().mark_names(&names)),
                };
                if let Err(err) = done {
                    self.say(format!("{}: {err}", path.display()), true);
                }
            }
            Asked::Server => match Address::parse(form.value(0)) {
                Some(address) => self.connect(address),
                None => self.say(t!("scmd.server.bad", address = form.value(0).trim()), true),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use sc_core::session::Session;
    use sc_core::settings::Settings;

    #[test]
    fn makes_and_verifies_a_checksum_file() {
        let root = std::env::temp_dir().join(format!("sc-tui-tools-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "hello\n").unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.clone()].into_iter());
        let at = app.panel().entries().iter().position(|entry| entry.name == "a.txt").unwrap();
        app.panel_mut().set_cursor(at);
        app.command(sc_core::menu::Command::CreateChecksumFiles);
        app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        crate::ops::tests::settle(&mut app);
        let made = std::fs::read_to_string(root.join("a.txt.md5")).unwrap();
        assert!(made.starts_with("b1946ac92492d2347c6235b4d2611184"), "{made}");
        let at = app.panel().entries().iter().position(|entry| entry.name == "a.txt.md5").unwrap();
        app.panel_mut().set_cursor(at);
        app.command(sc_core::menu::Command::VerifyChecksums);
        crate::ops::tests::settle(&mut app);
        assert!(app.message.as_ref().is_some_and(|message| !message.error), "verified");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

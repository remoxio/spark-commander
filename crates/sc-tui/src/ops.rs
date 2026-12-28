//! File operations as the window's: the core's queue, its questions as dialogs, the jobs list.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::widgets::{Block, Clear, Padding};
use sc_core::ops::{Answer, JobView, Kind, Operation, Overwrite, Question, Queue, Status, Target, Task};
use sc_core::system::clipboard;
use sc_core::system::elevate::{self, Action};
use sc_core::system::in_use::{self, Holder};
use sc_core::vfs::{Fs, Local, Meta};
use sc_core::{Panel, t};

use crate::dialog::Form;
use crate::skin::skin;
use crate::ui::fit;
use crate::{App, Purpose};

const OVERWRITE: [Overwrite; 5] = [Overwrite::Ask, Overwrite::All, Overwrite::Skip, Overwrite::Older, Overwrite::Rename];

/// The queue, and what scmd last made of it.
#[derive(Default)]
pub struct Transfers {
    pub queue: Queue,
    version: u64,
    seen: HashSet<u64>,
    /// The job whose question is on screen.
    asked: Option<u64>,
    /// Ctrl+C's or Ctrl+X's files, and whether cut.
    clipboard: Option<(Vec<PathBuf>, bool)>,
    /// The operations' list is open, its cursor here.
    pub listed: Option<usize>,
}

/// What an operation's dialog asks.
pub enum Asked {
    Transfer { kind: Kind, batch: Batch, to: Arc<dyn Fs>, server: Option<String>, folder: PathBuf },
    PackInto { kind: Kind, batch: Batch, archive: PathBuf, dir: PathBuf, title: String },
    /// A job's question, its answers in the buttons' order.
    Job(u64, Vec<Answer>),
    NewFolder(usize),
    /// The side, to the trash, and what was asked about (Panel::choice).
    Delete(usize, bool, (String, Vec<OsString>)),
    /// The side, its place then, and the name.
    Rename(usize, String, OsString),
    NewTextFile(usize),
    Admin(Action),
    /// Other programs keep what a delete left: which to end before it tries again.
    InUse(Deleting, Vec<Holder>),
    /// F10 while operations run.
    Quit,
    /// F10 with nothing under way, as Settings' Exit asks (its check: never again).
    Exit,
}

/// A delete under way: its side, folder and cursor, what is left, to the trash, the programs that ignored being asked to close.
pub struct Deleting {
    side: usize,
    folder: PathBuf,
    cursor: usize,
    paths: Vec<PathBuf>,
    to_trash: bool,
    forced: Vec<u32>,
}

/// What goes: a side's chosen entries.
pub struct Batch {
    from: Arc<dyn Fs>,
    /// Their folder, the dialog's text being relative to it.
    folder: PathBuf,
    sources: Vec<PathBuf>,
    /// The one's name, shown name and whether a folder; none for several.
    one: Option<(OsString, String, bool)>,
    /// Inside an archive: the panel takes `names` out first.
    archived: Option<(Panel, Vec<OsString>)>,
    /// Whose marks go once queued; none for the clipboard's.
    side: Option<usize>,
    /// Files, folders, the files' bytes.
    counts: (usize, usize, u64),
}

impl Batch {
    fn of(panel: &Panel, side: usize) -> Option<Self> {
        let entries = panel.chosen();
        let one = match entries.as_slice() {
            [] => return None,
            [one] => Some((one.name.clone(), one.display_name(), one.is_dir)),
            _ => None,
        };
        let folder = panel.folder().to_owned();
        let names: Vec<OsString> = entries.iter().map(|entry| entry.name.clone()).collect();
        let folders = entries.iter().filter(|entry| entry.is_dir).count();
        let bytes = entries.iter().filter(|entry| !entry.is_dir).map(|entry| entry.size).sum();
        Some(Batch {
            from: if panel.in_archive() { Arc::new(Local) } else { panel.fs() },
            sources: names.iter().map(|name| folder.join(name)).collect(),
            archived: panel.in_archive().then(|| (panel.clone(), names)),
            side: Some(side),
            counts: (entries.len() - folders, folders, bytes),
            folder,
            one,
        })
    }

    /// Files of this computer, as the clipboard names them.
    fn paths(paths: Vec<PathBuf>) -> Option<Self> {
        let folder = paths.first()?.parent()?.to_owned();
        let one = match paths.as_slice() {
            [one] => one.file_name().map(|name| (name.to_owned(), name.to_string_lossy().into_owned(), one.is_dir())),
            _ => None,
        };
        let folders = paths.iter().filter(|path| path.is_dir()).count();
        Some(Batch { from: Arc::new(Local), folder, counts: (paths.len() - folders, folders, 0), sources: paths, one, archived: None, side: None })
    }

    /// The dialog's lines: how many, their names, their size.
    fn described(&self, kind: Kind) -> String {
        let names: Vec<String> = self.sources.iter().filter_map(|path| path.file_name()).map(|name| name.to_string_lossy().into_owned()).collect();
        let name = match &self.one {
            Some((_, shown, _)) => shown.clone(),
            None if names.len() > 3 => format!("{}, …", names[..3].join(", ")),
            None => names.join(", "),
        };
        let (files, folders, bytes) = self.counts;
        let files_text = (files > 0).then(|| t!("transfer.count.files", count = files));
        let folders_text = (folders > 0).then(|| t!("transfer.count.folders", count = folders));
        let mut counts = [files_text, folders_text].into_iter().flatten().collect::<Vec<_>>().join(", ");
        if folders == 0 && bytes > 0 {
            counts = format!("{counts} · {}", sc_core::human_size(bytes));
        }
        format!("{}: {name}\n{counts}", t!("transfer.heading", kind = kind_id(kind), count = self.sources.len()))
    }
}

fn kind_id(kind: Kind) -> &'static str {
    match kind {
        Kind::Copy => "copy",
        Kind::Move => "move",
    }
}

fn verb(kind: Kind) -> String {
    match kind {
        Kind::Copy => t!("transfer.title.copy"),
        Kind::Move => t!("transfer.title.move"),
    }
}

fn overwrite_label(overwrite: Overwrite) -> String {
    match overwrite {
        Overwrite::Ask => t!("transfer.overwrite.ask"),
        Overwrite::All => t!("transfer.overwrite.all"),
        Overwrite::Skip => t!("transfer.overwrite.skip"),
        Overwrite::Older => t!("transfer.overwrite.older"),
        Overwrite::Rename => t!("transfer.overwrite.rename"),
    }
}

fn answer_label(answer: Answer) -> String {
    match answer {
        Answer::Overwrite => t!("transfer.answer.overwrite"),
        Answer::OverwriteAll => t!("transfer.answer.overwrite_all"),
        Answer::Skip => t!("transfer.answer.skip"),
        Answer::SkipAll => t!("transfer.answer.skip_all"),
        Answer::Rename => t!("transfer.answer.rename"),
        Answer::Retry => t!("transfer.answer.retry"),
        Answer::Elevate => t!("transfer.answer.elevate"),
        Answer::Cancel => t!("transfer.answer.cancel"),
    }
}

fn folder_text(folder: &Path) -> String {
    let mut text = folder.display().to_string();
    if !text.ends_with(MAIN_SEPARATOR) {
        text.push(MAIN_SEPARATOR);
    }
    text
}

fn describe(meta: &Meta) -> String {
    let time = meta.modified.map(sc_core::dates::date_time_seconds).unwrap_or_default();
    t!("transfer.exists.describe", count = meta.size, size = sc_core::grouped(meta.size), time = time)
}

fn denied(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::PermissionDenied
}

/// How far a job is, by its bytes, else its files; none while counting.
fn percent(job: &JobView) -> Option<u64> {
    let p = &job.progress;
    match (p.total_bytes, p.total_files) {
        _ if p.scanning => None,
        (0, 0) => None,
        (0, files) => Some(p.files * 100 / files),
        (bytes, _) => Some(p.bytes * 100 / bytes),
    }
}

/// A job's state as its line in the list says it.
pub(crate) fn state(job: &JobView) -> String {
    let p = &job.progress;
    match job.status {
        _ if job.question.is_some() => t!("operations.job.answer"),
        Status::Running if job.paused => t!("operations.job.paused"),
        Status::Waiting => t!("operations.job.waiting"),
        Status::Running if p.scanning => t!("operations.job.counting", count = p.total_files),
        Status::Running => match percent(job) {
            Some(percent) => t!("transfer.strip.progress", files = p.files, count = p.total_files, percent = percent),
            None => t!("operations.job.running"),
        },
        Status::Done if p.skipped > 0 => t!("operations.job.done_skipped", count = p.skipped),
        Status::Done => t!("operations.job.done"),
        Status::Cancelled => t!("operations.job.cancelled"),
        Status::Failed => format!("{}: {}", t!("operations.job.failed"), job.note.clone().unwrap_or_default()),
    }
}

impl App {
    /// F5 or F6: the chosen entries into the other panel's folder, asked first.
    pub(crate) fn transfer(&mut self, kind: Kind) {
        let side = self.active;
        let Some(batch) = Batch::of(self.panel(), side) else {
            return;
        };
        let other = self.sides[1 - side].tabs.current();
        self.transfer_to(kind, batch, other.fs(), other.remote().map(|remote| remote.url()), other.folder().to_owned(), other.in_archive().then(|| other.archive_place()));
    }

    fn transfer_to(&mut self, kind: Kind, batch: Batch, to: Arc<dyn Fs>, server: Option<String>, folder: PathBuf, archive: Option<io::Result<(PathBuf, PathBuf)>>) {
        match archive {
            Some(Ok((archive, dir))) => return self.ask_pack_into(kind, batch, archive, dir),
            Some(Err(err)) => return self.say(err.to_string(), true),
            None => {}
        }
        // Moved out: 7-Zip takes them out of the archive after.
        if let (Some((panel, _)), Kind::Move) = (&batch.archived, kind)
            && let Err(err) = panel.archive_place()
        {
            return self.say(err.to_string(), true);
        }
        let target = match &batch.one {
            Some((name, _, false)) => folder.join(name).display().to_string(),
            _ => folder_text(&folder),
        };
        let destination = match &server {
            Some(url) => t!("transfer.destination_server", server = url),
            None => t!("transfer.destination"),
        };
        let options = OVERWRITE.map(overwrite_label).to_vec();
        let form = Form::new(verb(kind)).note(&batch.described(kind)).text(&destination, &target, Vec::new()).choice(&t!("transfer.if_exists"), options, 0).check(&t!("transfer.verify"), self.settings.queue.verify);
        self.form = Some((form, Purpose::Ops(Asked::Transfer { kind, batch, to, server, folder })));
    }

    /// Into an archive: asked, then 7-Zip packs them into `dir`; another archive's unpacked first.
    fn ask_pack_into(&mut self, kind: Kind, batch: Batch, archive: PathBuf, dir: PathBuf) {
        if batch.from.id() != "local" {
            return self.say(t!("transfer.archive.local_only"), true);
        }
        let name = archive.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let into = match dir.as_os_str().is_empty() {
            true => name.clone(),
            false => format!("{name}{MAIN_SEPARATOR}{}", dir.display()),
        };
        let (id, count) = (kind_id(kind), batch.sources.len());
        let (title, text) = match &batch.one {
            Some((_, shown, _)) => (
                t!("transfer.into_archive.title_one", kind = id, name = shown, archive = name),
                t!("transfer.into_archive.question_one", kind = id, name = shown, into = into),
            ),
            None => (
                t!("transfer.into_archive.title_many", kind = id, count = count, archive = name),
                t!("transfer.into_archive.question_many", kind = id, count = count, into = into),
            ),
        };
        let form = Form::new(verb(kind)).note(&text).buttons(vec![verb(kind), t!("alert.cancel")]);
        self.form = Some((form, Purpose::Ops(Asked::PackInto { kind, batch, archive, dir, title })));
    }

    /// A dialog of the operations answered; `ok` false: cancelled.
    pub(crate) fn ops_answered(&mut self, asked: Asked, form: &Form, ok: bool) {
        // A question's last button is its Cancel.
        let yes = ok && (form.button() == 0 || matches!(asked, Asked::Job(..)));
        match asked {
            Asked::Job(id, answers) => {
                let answer = if ok { answers.get(form.button()).copied().unwrap_or(Answer::Cancel) } else { Answer::Cancel };
                self.transfers.queue.answer(id, answer);
                self.transfers.asked = None;
            }
            // End and Delete, or Try Again.
            Asked::InUse(deleting, holders) if ok && form.button() < 2 => {
                let chosen: Vec<Holder> = match form.button() {
                    0 => holders.into_iter().enumerate().filter(|(ix, _)| form.checked(ix + 1)).map(|(_, holder)| holder).collect(),
                    _ => Vec::new(),
                };
                let sender = self.done.0.clone();
                std::thread::spawn(move || {
                    let failed = in_use::end(&chosen, &deleting.forced);
                    let mut deleting = deleting;
                    deleting.forced.extend(chosen.iter().map(|holder| holder.pid));
                    let _ = sender.send(Box::new(move |app: &mut App| {
                        let failed: Vec<String> = failed.into_iter().map(|(holder, err)| t!("in_use.end_failed", name = holder.name, err = err)).collect();
                        if !failed.is_empty() {
                            app.say(failed.join("; "), true);
                        }
                        app.delete_paths(deleting);
                    }));
                });
            }
            _ if !yes => {}
            Asked::Transfer { kind, batch, to, server, folder } => {
                let text = form.value(1);
                // The server's own address typed: its path.
                let text = server.as_deref().and_then(|url| text.strip_prefix(url)).unwrap_or(text);
                let base = if server.is_some() { &folder } else { &batch.folder };
                let target = Target::parse(text, base, batch.sources.len(), &*to);
                // Kept for the next copy, and for those dropped without asking.
                let verify = form.checked(3);
                if self.settings.queue.verify != verify {
                    self.settings.queue.verify = verify;
                    let _ = self.change_settings(|settings| settings.queue.verify = verify);
                }
                self.enqueue(kind, batch, to, target, OVERWRITE[form.chosen(2).min(OVERWRITE.len() - 1)]);
            }
            Asked::PackInto { kind, batch, archive, dir, title } => self.pack_into(kind, batch, archive, dir, title),
            Asked::NewFolder(side) => self.make_folder(side, form.value(0).trim().to_owned()),
            // Only where it was asked: a folder that finished reading meanwhile is not.
            Asked::Delete(side, to_trash, asked) if self.sides[side].tabs.current().choice() == asked => self.delete(side, to_trash),
            Asked::Rename(side, at, name) if self.sides[side].tabs.current().location() == at => self.rename_to(side, name, form.value(0).trim().to_owned()),
            Asked::Delete(..) | Asked::Rename(..) | Asked::InUse(..) => {}
            Asked::NewTextFile(side) => self.make_text_file(side, form.value(0).trim().to_owned()),
            Asked::Admin(action) => self.as_admin(action),
            Asked::Quit => {
                self.transfers.queue.stop_all();
                self.quit = true;
            }
            Asked::Exit => {
                if form.checked(1) {
                    self.settings.confirm_exit = sc_core::settings::ConfirmExit(false);
                    let _ = self.change_settings(|settings| settings.confirm_exit = sc_core::settings::ConfirmExit(false));
                }
                self.quit = true;
            }
        }
    }

    /// Into the queue, an item a job; an archive's are taken out first.
    fn enqueue(&mut self, kind: Kind, batch: Batch, to: Arc<dyn Fs>, target: Target, overwrite: Overwrite) {
        let queue = self.transfers.queue.clone();
        let from = batch.from.clone();
        let verify = self.settings.queue.verify;
        // Moved out of an archive: what was moved goes from it, by 7-Zip, once the move is done.
        let leave = match (&batch.archived, kind) {
            (Some((panel, names)), Kind::Move) => panel.archive_place().ok().map(|(archive, dir)| {
                let inside: Vec<PathBuf> = names.iter().map(|name| dir.join(name)).collect();
                let name = archive.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let queue = queue.clone();
                move |taken: Vec<PathBuf>| {
                    let step = sc_core::archive::moved_out(archive, inside, taken);
                    move || queue.push_task(Task {
                        title: t!("transfer.remove_moved", name = name),
                        run: Box::new(move |_| step().map(|()| String::new())),
                    })
                }
            }),
            _ => None,
        };
        let push = move |sources: Vec<PathBuf>| {
            let leave = leave.map(|leave| leave(sources.clone()));
            queue.push_each(Operation { kind, from, sources, to, target, overwrite }, verify);
            if let Some(leave) = leave {
                leave();
            }
        };
        match batch.archived {
            None => push(batch.sources),
            Some((panel, names)) => self.background(move || {
                let taken = panel.extract(&names);
                Box::new(move |app: &mut App| match taken {
                    Ok(sources) => push(sources),
                    Err(err) => app.say(t!("transfer.extract_failed", err = err), true),
                })
            }),
        }
        if let Some(side) = batch.side {
            self.sides[side].tabs.current_mut().mark_all(false);
        }
    }

    fn pack_into(&mut self, kind: Kind, batch: Batch, archive: PathBuf, dir: PathBuf, title: String) {
        let queue = self.transfers.queue.clone();
        let pack = move |sources: Vec<PathBuf>| {
            queue.push_task(Task {
                title,
                run: Box::new(move |_| {
                    sc_core::archive::add(&archive, &sources, &dir)?;
                    if kind == Kind::Move {
                        sources.iter().try_for_each(|source| sc_core::vfs::remove_all(&Local, source))?;
                    }
                    Ok(String::new())
                }),
            });
        };
        match batch.archived {
            None => pack(batch.sources),
            Some((panel, names)) => self.background(move || {
                let taken = panel.extract(&names);
                Box::new(move |app: &mut App| match taken {
                    Ok(sources) => pack(sources),
                    Err(err) => app.say(t!("transfer.extract_failed", err = err), true),
                })
            }),
        }
        if let Some(side) = batch.side {
            self.sides[side].tabs.current_mut().mark_all(false);
        }
    }

    /// Handles the queue's news (notes, rereads, questions); true when the screen needs drawing.
    pub(crate) fn watch_queue(&mut self) -> bool {
        let version = self.transfers.queue.version();
        if version == self.transfers.version {
            return false;
        }
        self.transfers.version = version;
        let jobs = self.transfers.queue.jobs();
        let finished: HashSet<u64> = jobs.iter().filter(|job| job.status.finished()).map(|job| job.id).collect();
        let newly: Vec<&JobView> = jobs.iter().filter(|job| job.status.finished() && !self.transfers.seen.contains(&job.id)).collect();
        // What a task found, or why it failed.
        let notes: Vec<(String, bool)> = newly
            .iter()
            .filter_map(|job| job.note.as_ref().filter(|note| !note.is_empty()).map(|note| (format!("{}: {note}", job.title), job.status == Status::Failed)))
            .collect();
        if !notes.is_empty() {
            let error = notes.iter().any(|(_, failed)| *failed);
            self.say(notes.into_iter().map(|(text, _)| text).collect::<Vec<_>>().join("\n"), error);
        }
        // Read again once the queue is through, not after each item of a batch; a folder the user is opening is left to land.
        if !newly.is_empty() && jobs.iter().all(|job| job.status.finished()) {
            for ix in 0..2 {
                if self.sides[ix].pending.is_none() {
                    self.navigate_on(ix, Panel::reload);
                }
            }
        }
        self.transfers.seen = finished;
        let asked = self.transfers.asked;
        if asked.is_some_and(|id| !jobs.iter().any(|job| job.id == id && job.question.is_some())) {
            self.transfers.asked = None;
            if matches!(&self.form, Some((_, Purpose::Ops(Asked::Job(id, _)))) if Some(*id) == asked) {
                self.form = None;
            }
        }
        if self.transfers.asked.is_none()
            && self.form.is_none()
            && let Some(job) = jobs.iter().find(|job| job.question.is_some())
        {
            self.ask_job(job);
        }
        // Once taken in above: their notes said, the panels read again.
        let minutes = u64::from(self.settings.queue.clear_after_minutes);
        self.transfers.queue.forget_done(Duration::from_secs(minutes * 60));
        self.transfers.version = self.transfers.queue.version();
        true
    }

    fn ask_job(&mut self, job: &JobView) {
        // Its title repeats the path the question names.
        let Some(question) = &job.question else {
            return;
        };
        let (title, text, answers) = match question {
            Question::Exists { target, source, existing } => (
                t!("transfer.exists.title"),
                format!("{}\n\n{}", crate::ui::tilde(&target.display().to_string()), t!("transfer.exists.text", existing = describe(existing), new = describe(source))),
                vec![Answer::Overwrite, Answer::OverwriteAll, Answer::Skip, Answer::SkipAll, Answer::Rename, Answer::Cancel],
            ),
            // shortcut: no "As administrator", its prompt would cover scmd's screen; the window offers it.
            Question::Failed { path, error, .. } => (
                t!("transfer.error.title"),
                format!("{}\n\n{error}", crate::ui::tilde(&path.display().to_string())),
                vec![Answer::Retry, Answer::Skip, Answer::SkipAll, Answer::Cancel],
            ),
        };
        let labels = answers.iter().map(|&answer| answer_label(answer)).collect();
        let form = Form::new(title).note(&text).buttons(labels);
        self.transfers.asked = Some(job.id);
        self.form = Some((form, Purpose::Ops(Asked::Job(job.id, answers))));
    }

    /// The running job and how far it is, for the command line's row.
    pub(crate) fn transfer_status(&self) -> Option<String> {
        let jobs = self.transfers.queue.jobs();
        let job = jobs.iter().find(|job| job.status == Status::Running)?;
        let waiting = jobs.iter().filter(|job| job.status == Status::Waiting).count();
        let more = if waiting > 0 { format!(" (+{waiting})") } else { String::new() };
        Some(format!("{}{more} · {}", state(job), job.title))
    }

    /// F10 and Quit: asked while operations run, else as the window, unless Settings turns it off.
    pub(crate) fn want_quit(&mut self) {
        let quit = t!("scmd.key_bar.quit");
        let buttons = vec![quit.clone(), t!("alert.cancel")];
        if !self.transfers.queue.jobs().iter().all(|job| job.status.finished()) {
            let form = Form::new(quit).note(&t!("scmd.quit.running")).buttons(buttons);
            self.form = Some((form, Purpose::Ops(Asked::Quit)));
        } else if self.settings.confirm_exit.0 {
            let form = Form::new(quit).note(&t!("exit.question")).check(&t!("exit.dont_ask"), false).buttons(buttons);
            self.form = Some((form, Purpose::Ops(Asked::Exit)));
        } else {
            self.quit = true;
        }
    }

    /// F7.
    pub(crate) fn new_folder(&mut self) {
        let form = Form::new(t!("main.new_folder.title")).text(&t!("main.new_folder.label"), "", Vec::new());
        self.form = Some((form, Purpose::Ops(Asked::NewFolder(self.active))));
    }

    fn make_folder(&mut self, side: usize, name: String) {
        if name.is_empty() {
            return;
        }
        let panel = self.sides[side].tabs.current_mut();
        if panel.remote().is_some() || panel.in_archive() {
            return self.navigate_on(side, move |panel| panel.new_folder(&name));
        }
        let folder = panel.folder().to_owned();
        match panel.new_folder(&name) {
            Err(err) if denied(&err) => self.offer_admin(t!("main.admin.making", name = name), Action::MakeFolder(folder.join(&name)), false),
            Err(err) => self.say(t!("main.error.make_folder", err = err), true),
            Ok(()) => self.reload_folder(&folder),
        }
    }

    /// Every tab on `folder`, on both sides, reads it again.
    fn reload_folder(&mut self, folder: &Path) {
        for side in &mut self.sides {
            side.tabs.reload_folder(folder);
        }
    }

    /// F8, to the trash; Shift+F8, for good: asked first.
    pub(crate) fn ask_delete(&mut self, to_trash: bool) {
        let side = self.active;
        let panel = self.panel();
        let chosen = panel.chosen();
        if chosen.is_empty() {
            return;
        }
        let archive = match panel.in_archive() {
            true => match panel.archive_place() {
                Ok((archive, _)) => Some(archive.file_name().unwrap_or_default().to_string_lossy().into_owned()),
                Err(err) => return self.say(err.to_string(), true),
            },
            false => None,
        };
        let (kind, name, count) = match chosen.as_slice() {
            [one] if one.is_dir => ("folder", one.display_name(), 1),
            [one] => ("file", one.display_name(), 1),
            many => ("other", String::new(), many.len()),
        };
        let server = panel.remote().map(|remote| remote.url());
        let (title, text) = match to_trash {
            _ if let Some(archive) = &archive => (t!("main.delete.title"), t!("main.delete.from_archive", kind = kind, name = name, count = count, archive = archive)),
            _ if let Some(server) = &server => (t!("main.delete.title"), t!("main.delete.on_server", kind = kind, name = name, count = count, server = server)),
            true => (t!("main.delete.title"), t!("main.delete.to_trash", kind = kind, name = name, count = count)),
            false => (t!("main.delete.title_permanently"), t!("main.delete.permanently", kind = kind, name = name, count = count)),
        };
        let form = Form::new(title.clone()).note(&text).buttons(vec![title, t!("alert.cancel")]);
        self.form = Some((form, Purpose::Ops(Asked::Delete(side, to_trash, self.panel().choice()))));
    }

    fn delete(&mut self, side: usize, to_trash: bool) {
        let panel = self.sides[side].tabs.current_mut();
        if panel.remote().is_some() || panel.in_archive() {
            return self.navigate_on(side, |panel| panel.delete(false));
        }
        let (folder, cursor) = (panel.folder().to_owned(), panel.cursor());
        let paths: Vec<PathBuf> = panel.chosen().iter().map(|entry| folder.join(&entry.name)).collect();
        self.delete_paths(Deleting { side, folder, cursor, paths, to_trash, forced: Vec::new() });
    }

    /// In the queue: a big folder takes a while, and may be cancelled.
    fn delete_paths(&mut self, deleting: Deleting) {
        let title = sc_core::ops::delete::title(&deleting.paths, &deleting.folder, deleting.to_trash);
        let sender = self.done.0.clone();
        let (paths, to_trash) = (deleting.paths.clone(), deleting.to_trash);
        let task = sc_core::ops::delete::task(title, paths, to_trash, move |failed| {
            let _ = sender.send(Box::new(move |app: &mut App| app.deleted(deleting, failed)));
        });
        self.transfers.queue.run_now(task);
    }

    fn deleted(&mut self, mut deleting: Deleting, failed: Option<io::ErrorKind>) {
        // The cursor stays where it was: on what came after the deleted.
        let panel = self.sides[deleting.side].tabs.current_mut();
        if panel.remote().is_none() && panel.folder() == deleting.folder && panel.reload().is_ok() {
            panel.set_cursor(deleting.cursor);
        }
        self.reload_folder(&deleting.folder);
        let Some(kind) = failed else {
            return;
        };
        deleting.paths.retain(|path| path.symlink_metadata().is_ok());
        if !in_use::may_be_held(kind) {
            return self.held(deleting, Vec::new(), kind);
        }
        let sender = self.done.0.clone();
        std::thread::spawn(move || {
            let holders = in_use::find(&deleting.paths);
            let _ = sender.send(Box::new(move |app: &mut App| app.held(deleting, holders, kind)));
        });
    }

    /// The programs keeping what is left offered to end; none, what permission kept as administrator.
    fn held(&mut self, deleting: Deleting, holders: Vec<Holder>, kind: io::ErrorKind) {
        if !holders.is_empty() {
            let mut form = Form::new(t!("in_use.title")).note(&t!("in_use.text"));
            for holder in &holders {
                let held = match holder.count {
                    1 => holder.path.display().to_string(),
                    count => t!("in_use.more", path = holder.path.display(), count = count - 1),
                };
                let mut label = format!("{}: {held}", t!("in_use.program", name = holder.name, pid = holder.pid));
                if deleting.forced.contains(&holder.pid) {
                    label = format!("{label} – {}", t!("in_use.forced"));
                }
                form = form.check(&label, true);
            }
            let form = form.buttons(vec![t!("in_use.end"), t!("in_use.retry"), t!("alert.cancel")]);
            self.form = Some((form, Purpose::Ops(Asked::InUse(deleting, holders))));
            return;
        }
        if kind == io::ErrorKind::PermissionDenied {
            let what = t!("main.admin.deleting", count = deleting.paths.len());
            self.offer_admin(what, Action::Delete(deleting.paths), true);
        }
    }

    /// Permission refused `what`: as administrator, the system asking for the password.
    fn offer_admin(&mut self, what: String, action: Action, deleting: bool) {
        let text = match deleting {
            true => t!("main.admin.offer_delete", what = what),
            false => t!("main.admin.offer", what = what),
        };
        let form = Form::new(t!("main.admin.title")).note(&text).buttons(vec![t!("main.admin.button"), t!("alert.cancel")]);
        self.form = Some((form, Purpose::Ops(Asked::Admin(action))));
    }

    /// The terminal is the password prompt's until it is done.
    fn as_admin(&mut self, action: Action) {
        self.foreground = Some(crate::Foreground::Elevated(action));
    }

    /// Run by the loop with the terminal given back: sudo or pkexec ask in it.
    pub(crate) fn run_elevated(&mut self, action: &Action) {
        match elevate::run(action) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => self.say(t!("main.admin.failed", err = err), true),
        }
        for ix in 0..2 {
            self.navigate_on(ix, Panel::reload);
        }
    }

    /// F2 or Shift+F6: the name at the cursor, asked; on `..` nothing.
    pub(crate) fn rename(&mut self) {
        let side = self.active;
        let Some(entry) = self.panel().current_entry().filter(|entry| !entry.is_parent()) else {
            return;
        };
        let name = entry.name.clone();
        // A search result's path keeps its folder.
        let shown = Path::new(&name).file_name().unwrap_or(&name).to_string_lossy().into_owned();
        let form = Form::new(t!("context_menu.rename_dialog.title")).text(&t!("context_menu.rename_dialog.label"), &shown, Vec::new());
        self.form = Some((form, Purpose::Ops(Asked::Rename(side, self.panel().location(), name))));
    }

    fn rename_to(&mut self, side: usize, name: OsString, to: String) {
        let shown = Path::new(&name).file_name().map(|name| name.to_string_lossy().into_owned());
        if to.is_empty() || shown.as_deref() == Some(to.as_str()) {
            return;
        }
        let panel = self.sides[side].tabs.current_mut();
        if panel.remote().is_some() || panel.in_archive() {
            return self.navigate_on(side, move |panel| panel.rename_entry(&name, &to));
        }
        let folder = panel.folder().to_owned();
        match panel.rename_entry(&name, &to) {
            Err(err) if denied(&err) => self.offer_admin(t!("panel.admin.renaming", name = to), Action::Rename(folder.join(&name), folder.join(&to)), false),
            // Taken: asked again, with `name (2)` offered.
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                let free = panel.free_name(&name, &to);
                let form = Form::new(t!("context_menu.rename_dialog.title")).text(&t!("panel.rename_taken", name = to.trim(), free = free), &free, Vec::new());
                self.form = Some((form, Purpose::Ops(Asked::Rename(side, panel.location(), name))));
            }
            Err(err) => self.say(t!("panel.error.rename", err = err), true),
            Ok(()) => self.reload_folder(&folder),
        }
    }

    /// Shift+F4: a file named, made where none is, opened in the editor.
    pub(crate) fn new_text_file(&mut self) {
        let form = Form::new(t!("panel.new_text_file.title")).text(&t!("panel.new_text_file.label"), "", Vec::new());
        self.form = Some((form, Purpose::Ops(Asked::NewTextFile(self.active))));
    }

    fn make_text_file(&mut self, side: usize, name: String) {
        if name.is_empty() {
            return;
        }
        let panel = self.sides[side].tabs.current_mut();
        let path = panel.folder().join(&name);
        let made = match panel.remote().is_none() && path.exists() {
            true => panel.go_to_file(&path, None),
            false => panel.new_file(&name, None),
        };
        if let Err(err) = made {
            return self.say(t!("panel.error.make_file", err = err), true);
        }
        let folder = self.sides[side].tabs.current().folder().to_owned();
        self.reload_folder(&folder);
        self.active = side;
        self.command(sc_core::menu::Command::Edit);
    }

    /// Ctrl+Z, or with `redo` Ctrl+Shift+Z.
    pub(crate) fn undo(&mut self, redo: bool) {
        let (taken, way) = match redo {
            false => (sc_core::ops::undo::take(), "undo"),
            true => (sc_core::ops::undo::take_undone(), "redo"),
        };
        let Some(undo) = taken else {
            return self.say(t!("main.undo.nothing", way = way), false);
        };
        let (title, queue) = (undo.title.clone(), self.transfers.queue.clone());
        // A server no tab keeps open is connected again, its login asked in a dialog.
        let (ask, _) = self.asker();
        self.background(move || {
            let undone = sc_core::ops::undo::run(undo, &queue, redo, ask);
            Box::new(move |app: &mut App| {
                match undone {
                    Ok(true) => app.say(t!("main.undo.done", way = way, title = title), false),
                    Ok(false) => app.say(t!("main.undo.queued", way = way, title = title), false),
                    Err(err) => app.say(t!("main.undo.failed", way = way, title = title, err = err), true),
                }
                for ix in 0..2 {
                    app.navigate_on(ix, Panel::reload);
                }
            })
        });
    }

    /// Ctrl+C/X: the chosen local files for Ctrl+V, their paths on the system clipboard for others.
    pub(crate) fn clip(&mut self, cut: bool) {
        let panel = self.panel();
        if panel.remote().is_some() || panel.in_archive() {
            return self.say(t!("scmd.clipboard.only_local"), true);
        }
        let folder = panel.folder().to_owned();
        let paths: Vec<PathBuf> = panel.chosen().iter().map(|entry| folder.join(&entry.name)).collect();
        if paths.is_empty() {
            return;
        }
        let _ = clipboard::set_text(&clipboard::text_of(&paths));
        self.transfers.clipboard = Some((paths, cut));
    }

    /// Ctrl+V: ours or another program's clipboard files into the active folder; cut ones moved.
    pub(crate) fn paste(&mut self) {
        let system = clipboard::text().and_then(|text| clipboard::paths_in(&text));
        let (paths, cut) = match (&self.transfers.clipboard, system) {
            // Another program's since.
            (Some((ours, _)), Some(theirs)) if *ours != theirs => (theirs, false),
            (Some((ours, cut)), _) => (ours.clone(), *cut),
            (None, Some(theirs)) => (theirs, false),
            (None, None) => return,
        };
        let Some(batch) = Batch::paths(paths) else {
            return;
        };
        if cut {
            self.transfers.clipboard = None;
        }
        let kind = if cut { Kind::Move } else { Kind::Copy };
        let panel = self.panel();
        if panel.in_archive() {
            let place = panel.archive_place();
            return match place {
                Ok((archive, dir)) => self.ask_pack_into(kind, batch, archive, dir),
                Err(err) => self.say(err.to_string(), true),
            };
        }
        let (to, folder) = (panel.fs(), panel.folder().to_owned());
        self.enqueue(kind, batch, to, Target::Into(folder), Overwrite::Ask);
    }

    /// The operations' list: what runs, waits and ended.
    pub(crate) fn list_jobs(&mut self) {
        self.transfers.listed = Some(0);
    }

    /// The list's keys: Del cancels, P pauses or goes on, Ctrl+Up/Down reorder waiting, C clears finished, Esc closes.
    pub(crate) fn jobs_key(&mut self, key: &KeyEvent) {
        let jobs = self.transfers.queue.jobs();
        let Some(at) = self.transfers.listed else {
            return;
        };
        let at = at.min(jobs.len().saturating_sub(1));
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let queue = self.transfers.queue.clone();
        match key.code {
            KeyCode::Esc | KeyCode::F(10) => return self.transfers.listed = None,
            KeyCode::Up if control => {
                if let Some(job) = jobs.get(at) {
                    queue.reorder(job.id, -1);
                }
                self.transfers.listed = Some(at.saturating_sub(1));
            }
            KeyCode::Down if control => {
                if let Some(job) = jobs.get(at) {
                    queue.reorder(job.id, 1);
                }
                self.transfers.listed = Some((at + 1).min(jobs.len().saturating_sub(1)));
            }
            KeyCode::Up => self.transfers.listed = Some(at.saturating_sub(1)),
            KeyCode::Down => self.transfers.listed = Some((at + 1).min(jobs.len().saturating_sub(1))),
            KeyCode::Delete | KeyCode::F(8) => {
                if let Some(job) = jobs.get(at) {
                    queue.cancel(job.id);
                }
            }
            KeyCode::Char('p' | 'P') => {
                if let Some(job) = jobs.get(at) {
                    queue.pause(job.id, !job.paused);
                }
            }
            KeyCode::Char('c' | 'C') => queue.clear_finished(),
            _ => {}
        }
    }
}

/// The operations' list, over the panels.
pub fn draw_jobs(frame: &mut Frame, app: &App) {
    let Some(at) = app.transfers.listed else {
        return;
    };
    let jobs = app.transfers.queue.jobs();
    let area = frame.area();
    let width = area.width.saturating_sub(8).clamp(20, 100);
    let height = (jobs.len().max(1) as u16 * 2 + 4).min(area.height);
    let place = Rect::new(area.x + area.width.saturating_sub(width) / 2, area.y + area.height.saturating_sub(height) / 2, width.min(area.width), height);
    frame.render_widget(Clear, place);
    let block = Block::bordered()
        .border_set(skin().frame)
        .title(format!(" {} ", t!("sidebar.section.operations")))
        .title_style(skin().title)
        .style(skin().dialog)
        .padding(Padding::horizontal(1));
    let inner = block.inner(place);
    frame.render_widget(block, place);
    let room = inner.width as usize;
    let buf = frame.buffer_mut();
    if jobs.is_empty() {
        buf.set_string(inner.x, inner.y, fit(&t!("operations.empty"), room), skin().dialog);
    }
    let at = at.min(jobs.len().saturating_sub(1));
    let shown = (inner.height.saturating_sub(2) / 2) as usize;
    let first = at.saturating_sub(shown.saturating_sub(1));
    for (row, (ix, job)) in jobs.iter().enumerate().skip(first).take(shown).enumerate() {
        let y = inner.y + row as u16 * 2;
        let style = if ix == at { skin().focus } else { skin().dialog };
        buf.set_string(inner.x, y, fit(&job.title, room), style);
        buf.set_string(inner.x, y + 1, fit(&format!("  {}", state(job)), room), skin().dialog);
    }
    buf.set_string(inner.x, inner.bottom().saturating_sub(1), fit(&t!("scmd.jobs.keys"), room), skin().dialog);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sc_core::session::Session;
    use sc_core::settings::Settings;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            app.key(key(KeyCode::Char(c)));
        }
    }

    /// Until the queue has nothing left to do, its news taken in.
    pub(crate) fn settle(app: &mut App) {
        for _ in 0..200 {
            app.watch_queue();
            if app.transfers.queue.jobs().iter().all(|job| job.status.finished()) && app.form.is_none() {
                return;
            }
            if let Some((_, Purpose::Ops(Asked::Job(..)))) = &app.form {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
            while let Ok(done) = app.done.1.try_recv() {
                done(app);
            }
        }
        panic!("the queue did not finish");
    }

    fn cursor_on(app: &mut App, name: &str) {
        let at = app.panel().entries().iter().position(|entry| entry.name == name).unwrap();
        app.panel_mut().set_cursor(at);
    }

    #[test]
    fn copies_asks_before_overwriting_and_makes_renames_deletes() {
        let root = std::env::temp_dir().join(format!("sc-tui-ops-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::write(root.join("a/x.txt"), "new").unwrap();
        let mut app = App::new(Settings::default(), &Session::default(), [root.join("a"), root.join("b")].into_iter());
        cursor_on(&mut app, "x.txt");
        app.key(key(KeyCode::F(5)));
        assert!(matches!(app.form, Some((_, Purpose::Ops(Asked::Transfer { .. })))), "F5 asks where to");
        app.key(key(KeyCode::Enter));
        settle(&mut app);
        assert_eq!(std::fs::read_to_string(root.join("b/x.txt")).unwrap(), "new");
        std::fs::write(root.join("b/x.txt"), "old").unwrap();
        app.key(key(KeyCode::F(5)));
        app.key(key(KeyCode::Enter));
        settle(&mut app);
        assert!(matches!(app.form, Some((_, Purpose::Ops(Asked::Job(..))))), "there already: asked");
        app.key(key(KeyCode::Enter));
        settle(&mut app);
        assert_eq!(std::fs::read_to_string(root.join("b/x.txt")).unwrap(), "new", "Overwrite, the first answer");

        app.key(key(KeyCode::F(7)));
        type_text(&mut app, "made");
        app.key(key(KeyCode::Enter));
        assert!(root.join("a/made").is_dir(), "F7");
        cursor_on(&mut app, "made");
        app.key(key(KeyCode::F(2)));
        for _ in 0.."made".len() {
            app.key(key(KeyCode::Backspace));
        }
        type_text(&mut app, "renamed");
        app.key(key(KeyCode::Enter));
        assert!(root.join("a/renamed").is_dir() && !root.join("a/made").exists(), "F2");
        cursor_on(&mut app, "renamed");
        app.key(KeyEvent::new(KeyCode::F(8), KeyModifiers::SHIFT));
        app.key(key(KeyCode::Enter));
        settle(&mut app);
        assert!(!root.join("a/renamed").exists(), "Shift+F8, for good");
        // The cursor moved while asked, as a folder that finished reading moves it: nothing goes.
        app.key(key(KeyCode::F(7)));
        type_text(&mut app, "kept");
        app.key(key(KeyCode::Enter));
        cursor_on(&mut app, "x.txt");
        app.key(KeyEvent::new(KeyCode::F(8), KeyModifiers::SHIFT));
        cursor_on(&mut app, "kept");
        app.key(key(KeyCode::Enter));
        settle(&mut app);
        assert!(root.join("a/kept").is_dir() && root.join("a/x.txt").exists(), "only what was asked about");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

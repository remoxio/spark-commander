//! Copy, move and other long work, run one at a time from a reorderable, cancellable queue.

pub mod attributes;
pub mod checksum;
pub mod delete;
pub mod download;
pub mod links;
pub mod rename;
pub mod space;
pub mod split;
pub mod sync_dirs;
pub mod undo;

use std::io;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use crate::command;
use crate::ops::undo::Place;
use crate::vfs::{self, Fs, Meta};

/// Bytes a second for reads from servers (Download from Link, FTP and SFTP copies); 0: no limit.
static DOWNLOAD_LIMIT: AtomicU64 = AtomicU64::new(0);

/// Bytes a second for every other copy (this computer's files, and uploads); 0: no limit.
static COPY_LIMIT: AtomicU64 = AtomicU64::new(0);

/// The download limit, in bytes a second (0: none); running transfers follow it at once.
pub fn set_download_limit(bytes: u64) {
    DOWNLOAD_LIMIT.store(bytes, Ordering::Relaxed);
}

/// The limit of copies not from a server, in bytes a second (0: none); running ones follow it at once.
pub fn set_copy_limit(bytes: u64) {
    COPY_LIMIT.store(bytes, Ordering::Relaxed);
}

/// Paces reading to a limit read as it goes: ahead of it, waits.
pub(crate) struct Pace {
    limit: fn() -> u64,
    /// The limit counted with, and from when, and what was read since.
    seen: u64,
    start: std::time::Instant,
    taken: u64,
}

impl Pace {
    pub(crate) fn new(limit: fn() -> u64) -> Self {
        Pace { limit, seen: 0, start: std::time::Instant::now(), taken: 0 }
    }

    /// Paced by the download limit.
    pub(crate) fn download() -> Self {
        Pace::new(|| DOWNLOAD_LIMIT.load(Ordering::Relaxed))
    }

    /// Paced by the copy limit.
    fn copy() -> Self {
        Pace::new(|| COPY_LIMIT.load(Ordering::Relaxed))
    }

    /// Counts from now, as after a pause: no burst to catch up.
    fn restart(&mut self) {
        (self.start, self.taken) = (std::time::Instant::now(), 0);
    }

    /// After `bytes` more: waits in small steps while ahead of the limit; `stop` ends the wait.
    pub(crate) fn after(&mut self, bytes: u64, stop: &mut dyn FnMut() -> io::Result<()>) -> io::Result<()> {
        let limit = (self.limit)();
        // A limit set or changed counts from now.
        if limit != self.seen {
            (self.seen, self.start, self.taken) = (limit, std::time::Instant::now(), 0);
        }
        if limit == 0 {
            return Ok(());
        }
        self.taken += bytes;
        let due = std::time::Duration::from_secs_f64(self.taken as f64 / limit as f64);
        while self.start.elapsed() < due {
            stop()?;
            std::thread::sleep(due.saturating_sub(self.start.elapsed()).min(std::time::Duration::from_millis(100)));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Copy,
    Move,
}

/// What happens to a file the target has already, as Total Commander offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Overwrite {
    #[default]
    Ask,
    All,
    Skip,
    /// Only where the target is older.
    Older,
    /// The copy gets a free name: `a (2).txt`.
    Rename,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Each source goes into the folder.
    Into(PathBuf),
    /// The one source gets this path.
    As(PathBuf),
}

impl Target {
    /// From `base`: a folder if several sources, it exists or ends in a slash; else the new path.
    pub fn parse(text: &str, base: &Path, sources: usize, to: &dyn Fs) -> Self {
        let text = text.trim();
        let path = command::resolve(text, base);
        let slash = text.ends_with(['/', MAIN_SEPARATOR]);
        match sources > 1 || slash || to.metadata(&path).is_ok_and(|meta| meta.is_dir) {
            true => Target::Into(path),
            false => Target::As(path),
        }
    }
}

pub struct Operation {
    pub kind: Kind,
    pub from: Arc<dyn Fs>,
    pub sources: Vec<PathBuf>,
    pub to: Arc<dyn Fs>,
    pub target: Target,
    pub overwrite: Overwrite,
}

impl Operation {
    pub fn title(&self) -> String {
        let kind = match self.kind {
            Kind::Copy => "copy",
            Kind::Move => "move",
        };
        let (Target::Into(target) | Target::As(target)) = &self.target;
        let target = target.display();
        match self.sources.as_slice() {
            [one] => crate::t!("ops.title.one", kind = kind, name = name(one), target = target),
            many => crate::t!("ops.title.many", kind = kind, count = many.len(), target = target),
        }
    }

    fn same_fs(&self) -> bool {
        self.from.id() == self.to.id()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    /// Counting what to copy; the totals grow meanwhile.
    pub scanning: bool,
    pub files: u64,
    pub total_files: u64,
    pub bytes: u64,
    pub total_bytes: u64,
    pub current: PathBuf,
    /// Files left out: by the overwrite choice or after an error.
    pub skipped: u64,
    /// Of `bytes`, broken copies' parts gone on from: not copied now, so not in the speed.
    pub resumed: u64,
}

#[derive(Clone, Debug)]
pub enum Question {
    /// The target has `target` already.
    Exists {
        target: PathBuf,
        source: Meta,
        existing: Meta,
    },
    Failed {
        path: PathBuf,
        error: String,
        /// Permission denied between this computer's folders: an administrator may.
        elevatable: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Overwrite,
    OverwriteAll,
    Skip,
    SkipAll,
    /// This one copy gets a free name.
    Rename,
    Retry,
    /// What is refused for permission is done as administrator, after the rest.
    Elevate,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Waiting,
    Running,
    /// Finished; files skipped are counted in its progress.
    Done,
    Cancelled,
    /// A task's error ended it; its note says which.
    Failed,
}

impl Status {
    pub fn finished(&self) -> bool {
        !matches!(self, Status::Waiting | Status::Running)
    }
}

/// A job as the queue manager shows it.
#[derive(Clone, Debug)]
pub struct JobView {
    pub id: u64,
    pub title: String,
    pub status: Status,
    pub progress: Progress,
    /// Waiting for the user's answer.
    pub question: Option<Question>,
    /// What a finished task found, or why it failed.
    pub note: Option<String>,
    /// When it began running, for its speed.
    pub started: Option<std::time::Instant>,
    /// When it finished: a done one is forgotten some minutes after.
    pub finished: Option<std::time::Instant>,
    /// A copy, which can be paused.
    pub pausable: bool,
    pub paused: bool,
}

/// Work other than copying: fills in its progress, stops once cancelled, says what it found.
pub struct Task {
    pub title: String,
    pub run: TaskFn,
}

/// A task's work; what it gives back is its note.
pub type TaskFn = Box<dyn FnOnce(&mut Report) -> io::Result<String> + Send>;

enum Work {
    /// Remembered for Undo, unless it is one's reversal; its batch's choices shared.
    Copy(Operation, bool, Batch),
    Task(Task),
}

/// One copy's per-item jobs, sharing "all" answers, and a question's Cancel that stops them all.
#[derive(Clone, Default)]
struct Batch(Arc<Mutex<Choices>>);

#[derive(Default)]
struct Choices {
    overwrite: Option<Overwrite>,
    skip_errors: bool,
    stopped: bool,
    /// Each copied file read back and compared before it takes its name.
    verify: bool,
    /// One Undo for them all: its id there and the whole copy's title.
    undo: Option<(u64, String)>,
}

/// A running task's link to the queue.
pub struct Report<'a> {
    queue: &'a Queue,
    id: u64,
    cancel: Arc<AtomicBool>,
    pub progress: Progress,
}

impl Report<'_> {
    /// Shows `progress` in the queue.
    pub fn show(&self) {
        let progress = self.progress.clone();
        self.queue
            .update(self.id, |job| job.view.progress = progress);
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// An error once cancelled, to leave loops with `?`.
    pub fn check(&self) -> io::Result<()> {
        match self.cancelled() {
            true => Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled")),
            false => Ok(()),
        }
    }
}

struct Job {
    view: JobView,
    work: Option<Work>,
    answer: Option<Answer>,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    /// Since when it is paused, to leave out of its speed.
    paused_at: Option<std::time::Instant>,
}

#[derive(Default)]
struct State {
    jobs: Vec<Job>,
    next: u64,
    /// A worker thread runs.
    working: bool,
    /// Changes with anything the queue manager shows.
    version: u64,
}

/// One job runs at a time, in the queue's order.
#[derive(Clone, Default)]
pub struct Queue(Arc<(Mutex<State>, Condvar)>);

impl Queue {
    pub fn push(&self, operation: Operation) -> u64 {
        self.add(operation.title(), Work::Copy(operation, true, Batch::default()))
    }

    /// Each item its own job to cancel or reorder, sharing "all" answers and Cancel as one job would; `verify` reads each copy back.
    pub fn push_each(&self, operation: Operation, verify: bool) -> Vec<u64> {
        let batch = Batch::default();
        batch.0.lock().unwrap().verify = verify;
        let Target::Into(_) = &operation.target else {
            return vec![self.add(operation.title(), Work::Copy(operation, true, batch))];
        };
        static NEXT: AtomicU64 = AtomicU64::new(1);
        batch.0.lock().unwrap().undo = Some((NEXT.fetch_add(1, Ordering::Relaxed), operation.title()));
        let each = |source: &PathBuf| Operation { sources: vec![source.clone()], from: operation.from.clone(), to: operation.to.clone(), target: operation.target.clone(), ..operation };
        operation.sources.iter().map(|source| {
            let one = each(source);
            self.add(one.title(), Work::Copy(one, true, batch.clone()))
        }).collect()
    }

    /// Undo's move back, which Undo does not remember in its turn.
    pub fn push_reversal(&self, operation: Operation) -> u64 {
        self.add(crate::t!("ops.undo.title", what = operation.title()), Work::Copy(operation, false, Batch::default()))
    }

    pub fn push_task(&self, task: Task) -> u64 {
        self.add(task.title.clone(), Work::Task(task))
    }

    /// Starts the task now on its own thread, beside the queue; listed, shown and cancelled as others.
    pub fn run_now(&self, task: Task) -> u64 {
        let (id, cancel) = {
            let mut state = self.lock();
            state.next += 1;
            let (id, cancel) = (state.next, Arc::<AtomicBool>::default());
            state.jobs.push(Job {
                view: JobView {
                    id,
                    title: task.title.clone(),
                    status: Status::Running,
                    progress: Progress::default(),
                    question: None,
                    note: None,
                    started: Some(std::time::Instant::now()),
                    finished: None,
                    pausable: false,
                    paused: false,
                },
                work: None,
                answer: None,
                cancel: cancel.clone(),
                pause: Arc::default(),
                paused_at: None,
            });
            state.version += 1;
            (id, cancel)
        };
        let queue = self.clone();
        std::thread::spawn(move || {
            let (status, note) = queue.run_task(id, task, cancel);
            queue.update(id, |job| (job.view.status, job.view.note) = (status, note));
        });
        id
    }

    fn add(&self, title: String, work: Work) -> u64 {
        let mut state = self.lock();
        state.next += 1;
        let id = state.next;
        state.jobs.push(Job {
            view: JobView {
                id,
                title,
                status: Status::Waiting,
                progress: Progress::default(),
                question: None,
                note: None,
                started: None,
                finished: None,
                pausable: matches!(work, Work::Copy(..)),
                paused: false,
            },
            work: Some(work),
            answer: None,
            cancel: Arc::default(),
            pause: Arc::default(),
            paused_at: None,
        });
        state.version += 1;
        if !state.working {
            state.working = true;
            let queue = self.clone();
            std::thread::spawn(move || queue.work());
        }
        id
    }

    pub fn version(&self) -> u64 {
        self.lock().version
    }

    pub fn jobs(&self) -> Vec<JobView> {
        self.lock()
            .jobs
            .iter()
            .map(|job| job.view.clone())
            .collect()
    }

    /// A waiting job is dropped; a running one stops at its next buffer, leaving no half-written file.
    pub fn cancel(&self, id: u64) {
        self.update(id, |job| match job.view.status {
            Status::Waiting => {
                job.view.status = Status::Cancelled;
                job.work = None;
            }
            Status::Running => job.cancel.store(true, Ordering::Relaxed),
            _ => {}
        });
    }

    /// Moves a waiting job `by` places among the waiting ones.
    pub fn reorder(&self, id: u64, by: isize) {
        let mut state = self.lock();
        let waiting: Vec<usize> = (0..state.jobs.len())
            .filter(|&ix| state.jobs[ix].view.status == Status::Waiting)
            .collect();
        let Some(at) = waiting.iter().position(|&ix| state.jobs[ix].view.id == id) else {
            return;
        };
        let to = at.saturating_add_signed(by).min(waiting.len() - 1);
        if to != at {
            // After the removal, the slot of a later job is where it goes behind it.
            let job = state.jobs.remove(waiting[at]);
            state.jobs.insert(waiting[to], job);
            state.version += 1;
        }
    }

    /// Pauses a running copy at its next buffer, or goes on with it; the time paused is left out of its speed.
    pub fn pause(&self, id: u64, paused: bool) {
        self.update(id, |job| {
            if job.view.status != Status::Running || !job.view.pausable || job.view.paused == paused {
                return;
            }
            job.view.paused = paused;
            job.pause.store(paused, Ordering::Relaxed);
            match paused {
                true => job.paused_at = Some(std::time::Instant::now()),
                false => {
                    let pause = job.paused_at.take().map(|at| at.elapsed()).unwrap_or_default();
                    job.view.started = job.view.started.map(|at| at + pause);
                }
            }
        });
    }

    pub fn answer(&self, id: u64, answer: Answer) {
        self.update(id, |job| {
            job.answer = Some(answer);
            job.view.question = None;
        });
    }

    /// At quit: cancels every job and waits a little for running ones to remove their part files.
    pub fn stop_all(&self) {
        for job in self.jobs().iter().filter(|job| !job.status.finished()) {
            self.cancel(job.id);
        }
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let running = |queue: &Self| queue.lock().jobs.iter().any(|job| job.view.status == Status::Running);
        while running(self) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Forgets cancelled jobs, and done ones over `after` ago; failed ones stay to tell what did not happen.
    pub fn forget_done(&self, after: std::time::Duration) {
        let mut state = self.lock();
        let before = state.jobs.len();
        state.jobs.retain(|job| match job.view.status {
            Status::Cancelled => false,
            Status::Done => job.view.finished.is_none_or(|at| at.elapsed() < after),
            _ => true,
        });
        if state.jobs.len() != before {
            state.version += 1;
        }
    }

    pub fn clear_finished(&self) {
        let mut state = self.lock();
        state.jobs.retain(|job| !job.view.status.finished());
        state.version += 1;
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.0.lock().unwrap()
    }

    fn update(&self, id: u64, change: impl FnOnce(&mut Job)) {
        let mut state = self.lock();
        if let Some(job) = state.jobs.iter_mut().find(|job| job.view.id == id) {
            change(job);
            if job.view.status.finished() && job.view.finished.is_none() {
                job.view.finished = Some(std::time::Instant::now());
            }
        }
        state.version += 1;
        self.0.1.notify_all();
    }

    fn work(self) {
        loop {
            let (id, work, cancel) = {
                let mut state = self.lock();
                let waiting = state
                    .jobs
                    .iter_mut()
                    .find(|job| job.view.status == Status::Waiting);
                let Some(job) = waiting else {
                    state.working = false;
                    return;
                };
                job.view.status = Status::Running;
                job.view.started = Some(std::time::Instant::now());
                let work = job.work.take().expect("a waiting job has its work");
                let found = (job.view.id, work, (job.cancel.clone(), job.pause.clone()));
                state.version += 1;
                found
            };
            // The servers a job may change, their kept listings dropped after it: a copy's sides, else every one's.
            let servers = match &work {
                Work::Copy(operation, ..) => Some([operation.from.id(), operation.to.id()]),
                Work::Task(_) => None,
            };
            let (status, note) = match work {
                Work::Copy(_, _, batch) if batch.0.lock().unwrap().stopped => (Status::Cancelled, None),
                Work::Copy(operation, remembered, batch) => {
                    let at = std::time::SystemTime::now();
                    let (overwrite, skip_errors, verify) = {
                        let choices = batch.0.lock().unwrap();
                        (choices.overwrite.unwrap_or(operation.overwrite), choices.skip_errors, choices.verify)
                    };
                    let (cancel, pause) = cancel;
                    let by_hand = cancel.clone();
                    let mut run = Run {
                        queue: &self,
                        id,
                        cancel,
                        pause,
                        verify,
                        overwrite,
                        skip_errors,
                        progress: Progress::default(),
                        op: &operation,
                        done: Vec::new(),
                        replaced: Vec::new(),
                        inside_new: false,
                        elevate: false,
                        refused_now: false,
                        refused: Vec::new(),
                        elevated: None,
                        pace: Pace::download(),
                        copy_pace: Pace::copy(),
                    };
                    let ran = match run.all() {
                        Ok(()) if let Some(why) = run.elevated.take() => (Status::Failed, Some(why)),
                        Ok(()) => (Status::Done, None),
                        Err(Cancelled) => (Status::Cancelled, None),
                    };
                    {
                        let mut choices = batch.0.lock().unwrap();
                        (choices.overwrite, choices.skip_errors) = (Some(run.overwrite), run.skip_errors);
                        // Cancel answered in a question, not the job's own ×: the rest stop too.
                        choices.stopped = ran.0 == Status::Cancelled && !by_hand.load(Ordering::Relaxed);
                    }
                    // Moved out of an archive: Undo would put it back in the scratch folder, not the archive.
                    let from_archive = operation.kind == Kind::Move
                        && operation.from.id() == "local"
                        && operation.sources.iter().any(|source| source.starts_with(crate::archive::scratch()));
                    // What it did, also before a cancel, for Undo.
                    if remembered && !from_archive && !run.done.is_empty() {
                        let (replaced, done) = (run.replaced, run.done);
                        let step = match operation.kind {
                            Kind::Copy => crate::ops::undo::Step::Copied { fs: Place::of(&operation.to), made: done.into_iter().map(|(_, made)| made).collect(), replaced, at },
                            Kind::Move => crate::ops::undo::Step::Moved { from: Place::of(&operation.from), to: Place::of(&operation.to), moves: done, restore: replaced, replaces: Vec::new(), at },
                        };
                        let (title, undo) = match &batch.0.lock().unwrap().undo {
                            Some((id, title)) => (title.clone(), Some(*id)),
                            None => (operation.title(), None),
                        };
                        crate::ops::undo::remember_in(title, step, undo);
                    }
                    ran
                }
                Work::Task(task) => self.run_task(id, task, cancel.0),
            };
            let title = self.lock().jobs.iter().find(|job| job.view.id == id).map(|job| job.view.title.clone()).unwrap_or_default();
            let outcome = match status {
                Status::Failed => crate::activity::Outcome::Failed,
                Status::Cancelled => crate::activity::Outcome::Cancelled,
                _ => crate::activity::Outcome::Done,
            };
            crate::activity::record(title, outcome, note.clone());
            match servers {
                Some(ids) => ids.iter().filter(|id| *id != "local").for_each(|id| crate::listings::forget(Some(id))),
                None => crate::listings::forget(None),
            }
            self.update(id, |job| (job.view.status, job.view.note) = (status, note));
        }
    }

    fn run_task(&self, id: u64, task: Task, cancel: Arc<AtomicBool>) -> (Status, Option<String>) {
        let mut report = Report {
            queue: self,
            id,
            cancel,
            progress: Progress::default(),
        };
        match (task.run)(&mut report) {
            // Done before the cancel was heard: done.
            Ok(note) => (Status::Done, Some(note).filter(|note| !note.is_empty())),
            Err(_) if report.cancelled() => (Status::Cancelled, None),
            Err(err) => (Status::Failed, Some(err.to_string())),
        }
    }

    /// Waits for the user's answer; a cancel answers too.
    fn ask(&self, id: u64, question: Question) -> Answer {
        let mut state = self.lock();
        let job = state
            .jobs
            .iter_mut()
            .find(|job| job.view.id == id)
            .expect("running");
        job.view.question = Some(question);
        state.version += 1;
        loop {
            let job = state
                .jobs
                .iter_mut()
                .find(|job| job.view.id == id)
                .expect("running");
            if let Some(answer) = job.answer.take() {
                return answer;
            }
            if job.cancel.load(Ordering::Relaxed) {
                job.view.question = None;
                return Answer::Cancel;
            }
            state = self.0.1.wait(state).unwrap();
        }
    }
}

/// The user cancelled; errors are asked about file by file.
struct Cancelled;

/// One operation, running.
struct Run<'a> {
    queue: &'a Queue,
    id: u64,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    /// Each copied file read back and compared before it takes its name.
    verify: bool,
    op: &'a Operation,
    /// Ask until the user picks one for all.
    overwrite: Overwrite,
    skip_errors: bool,
    progress: Progress,
    /// Items done and their targets, onto nothing or a trashed file; each item inside kept folders.
    done: Vec<(PathBuf, PathBuf)>,
    /// The files gone over, now in the trash.
    replaced: Vec<PathBuf>,
    /// In a folder this made: what is in it is not noted one by one.
    inside_new: bool,
    /// "As administrator" was answered: what permission refuses is left for it.
    elevate: bool,
    /// The item at hand had something refused.
    refused_now: bool,
    /// Items with something refused, `(source, target)`: done whole as administrator at the end.
    refused: Vec<(PathBuf, PathBuf)>,
    /// Why that failed.
    elevated: Option<String>,
    /// Reading from a server, kept to the download limit.
    pace: Pace,
    /// Any other copy, kept to the copy limit.
    copy_pace: Pace,
}

impl Run<'_> {
    fn all(&mut self) -> Result<(), Cancelled> {
        let op = self.op;
        self.progress.scanning = true;
        let mut totals = Vec::new();
        for source in &op.sources {
            let before = (self.progress.total_files, self.progress.total_bytes);
            self.scan(source)?;
            let (files, bytes) = (self.progress.total_files, self.progress.total_bytes);
            totals.push((files - before.0, bytes - before.1));
        }
        self.progress.scanning = false;
        self.report();
        for (source, (files, bytes)) in op.sources.iter().zip(totals) {
            let target = match &op.target {
                Target::Into(dir) => dir.join(source.file_name().unwrap_or_default()),
                Target::As(path) => path.clone(),
            };
            let new = op.to.metadata(&target).is_err();
            self.refused_now = false;
            // Within one file system a move is a rename, if nothing is in the way.
            let renamed = op.kind == Kind::Move && op.same_fs() && new && op.from.rename(source, &target).is_ok();
            if renamed {
                self.progress.files += files;
                self.progress.bytes += bytes;
                self.report();
                self.done.push((source.clone(), target.clone()));
            } else {
                self.item(source, &target)?;
            }
            if self.refused_now {
                self.refused.push((source.clone(), target));
            }
        }
        // One password for all that was refused.
        if !self.refused.is_empty() {
            self.progress.current = PathBuf::from(crate::t!("ops.as_administrator.progress"));
            self.report();
            let action = crate::system::elevate::Action::Copy { items: std::mem::take(&mut self.refused), remove: op.kind == Kind::Move };
            if let Err(err) = crate::system::elevate::run(&action) {
                self.elevated = Some(crate::t!("ops.as_administrator.failed", err = err));
            }
        }
        Ok(())
    }

    /// Counts the files and bytes under `path`; what cannot be read counts later, as it fails.
    fn scan(&mut self, path: &Path) -> Result<(), Cancelled> {
        self.check()?;
        let Ok(meta) = self.op.from.metadata(path) else {
            return Ok(());
        };
        if meta.is_dir && !meta.is_link {
            for name in self.op.from.list(path).unwrap_or_default() {
                self.scan(&path.join(name))?;
            }
        } else {
            self.progress.total_files += 1;
            self.progress.total_bytes += meta.size;
        }
        self.progress.current = path.to_owned();
        self.report();
        Ok(())
    }

    fn item(&mut self, source: &Path, target: &Path) -> Result<(), Cancelled> {
        self.check()?;
        let (from, to) = (self.op.from.clone(), self.op.to.clone());
        self.progress.current = source.to_owned();
        let Some(meta) = self.attempt(source, |_| from.metadata(source))? else {
            return Ok(());
        };
        let folder = meta.is_dir && !meta.is_link;
        let into_itself = match to.id() == "local" {
            // On this computer through links too: a file reached by its folder's alias is the file.
            true => resolved(target).starts_with(resolved(source)),
            false => target == source || folder && target.starts_with(source),
        };
        if self.op.same_fs() && into_itself {
            let into_itself =
                |_: &mut Self| Err::<(), _>(io::Error::other(crate::t!("ops.error.into_itself")));
            return self.attempt(source, into_itself).map(drop);
        }
        if meta.is_dir && !meta.is_link {
            return self.folder(source, target, &meta);
        }
        let Some(target) = self.resolve(target, &meta)? else {
            self.progress.skipped += 1;
            self.progress.files += 1;
            self.progress.bytes += meta.size;
            self.report();
            return Ok(());
        };
        let replaced = self.replaced.len();
        let new = to.metadata(&target).is_err();
        // Only its case differs, on macOS and Windows itself: not gone over. A case-sensitive folder lists both, another file.
        let itself = self.op.same_fs()
            && source.parent() == target.parent()
            && source.file_name().zip(target.file_name()).is_some_and(|(a, b)| a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase())
            && target.parent().zip(target.file_name()).is_some_and(|(dir, name)| to.list(dir).is_ok_and(|names| !names.iter().any(|n| n == name)));
        // Across this computer's disks a rename cannot go: copied then, nothing put in the trash for it.
        let renamed = self.op.kind == Kind::Move
            && self.op.same_fs()
            && (to.id() != "local" || one_disk(source, &target))
            && match itself {
                true => from.rename(source, &target).is_ok(),
                false => match place(&*to, source, &target) {
                    Ok(trashed) => {
                        if trashed {
                            self.replaced.push(target.clone());
                        }
                        true
                    }
                    Err(_) => false,
                },
            };
        if renamed {
            self.progress.files += 1;
            self.progress.bytes += meta.size;
            self.report();
            self.note(source, &target, new || self.replaced.len() > replaced);
            return Ok(());
        }
        let copied = match meta.is_link && self.op.same_fs() {
            true => self.attempt(source, |run| vfs::link_over(&*from, source, &target, |target| run.clear(target)))?,
            false => self.attempt(source, |run| run.copy_file(source, &target, &meta))?,
        };
        self.progress.files += 1;
        if copied.is_none() {
            self.progress.skipped += 1;
        } else if self.op.kind == Kind::Move {
            self.attempt(source, |_| from.remove(source, false))?;
        }
        self.report();
        if copied.is_some() {
            self.note(source, &target, new || self.replaced.len() > replaced);
        }
        Ok(())
    }

    /// Notes `source` for Undo when undoable: `fresh` (nothing was there or it is trashed), or moved.
    fn note(&mut self, source: &Path, target: &Path, fresh: bool) {
        let went = self.op.kind == Kind::Copy || self.op.from.metadata(source).is_err();
        if fresh && went && !self.inside_new && self.op.to.metadata(target).is_ok() {
            self.done.push((source.to_owned(), target.to_owned()));
        }
    }

    /// Clears `target`: locally to the trash where it can (else for good), noted for Undo.
    fn clear(&mut self, target: &Path) -> io::Result<()> {
        let to = self.op.to.clone();
        if to.metadata(target).is_err() {
            return Ok(());
        }
        if to.id() == "local" && crate::ops::undo::to_trash(target).is_ok() {
            self.replaced.push(target.to_owned());
            return Ok(());
        }
        to.remove(target, false)
    }

    fn folder(&mut self, source: &Path, target: &Path, meta: &Meta) -> Result<(), Cancelled> {
        let (from, to) = (self.op.from.clone(), self.op.to.clone());
        let new = to.metadata(target).is_err();
        let made = self.attempt(target, |_| match to.metadata(target) {
            Ok(existing) if existing.is_dir => Ok(()),
            Ok(_) => Err(io::Error::other(crate::t!("ops.error.file_in_the_way"))),
            Err(_) => to.mkdir(target),
        })?;
        if made.is_none() {
            return Ok(());
        }
        let names = self
            .attempt(source, |_| from.list(source))?
            .unwrap_or_default();
        // In a new one, it stands for all in it; in one there already, each is noted.
        let outer = self.inside_new;
        self.inside_new = outer || new;
        let mut items = Ok(());
        for name in names {
            items = self.item(&source.join(&name), &target.join(&name));
            if items.is_err() {
                break;
            }
        }
        self.inside_new = outer;
        items?;
        let _ = to.set_meta(target, meta);
        if self.op.kind == Kind::Move {
            // Fails, and so stays, where something was skipped.
            let _ = from.remove(source, true);
        }
        if new {
            self.note(source, target, true);
        }
        Ok(())
    }

    /// Where the file goes, by the overwrite choice; none to skip it.
    fn resolve(&mut self, target: &Path, source: &Meta) -> Result<Option<PathBuf>, Cancelled> {
        let Ok(existing) = self.op.to.metadata(target) else {
            return Ok(Some(target.to_owned()));
        };
        let choice = match self.overwrite {
            Overwrite::Ask => {
                let question = Question::Exists {
                    target: target.to_owned(),
                    source: source.clone(),
                    existing: existing.clone(),
                };
                match self.queue.ask(self.id, question) {
                    Answer::Overwrite => Overwrite::All,
                    Answer::OverwriteAll => {
                        self.overwrite = Overwrite::All;
                        Overwrite::All
                    }
                    Answer::Skip => Overwrite::Skip,
                    Answer::SkipAll => {
                        self.overwrite = Overwrite::Skip;
                        Overwrite::Skip
                    }
                    Answer::Rename => Overwrite::Rename,
                    Answer::Retry | Answer::Elevate | Answer::Cancel => return Err(Cancelled),
                }
            }
            choice => choice,
        };
        Ok(match choice {
            Overwrite::All => Some(target.to_owned()),
            Overwrite::Older => (existing.modified < source.modified).then(|| target.to_owned()),
            Overwrite::Rename => Some(free_name(target, |path| self.op.to.metadata(path).is_ok())),
            Overwrite::Skip | Overwrite::Ask => None,
        })
    }

    /// Written to a part file, renamed when whole, so failures keep the target; a broken one resumes.
    fn copy_file(&mut self, source: &Path, target: &Path, meta: &Meta) -> io::Result<()> {
        let (from, to) = (self.op.from.clone(), self.op.to.clone());
        let before = (self.progress.bytes, self.progress.resumed);
        let mut trashed = false;
        let (verify, cancel) = (self.verify, self.cancel.clone());
        let mut put = |part: &Path, target: &Path| {
            if verify && !vfs::same_content(&*from, source, &*to, part, &mut || stopped(&cancel))? {
                // Not resumed from: its bytes are wrong somewhere.
                let _ = to.remove(part, false);
                return Err(io::Error::other(crate::t!("ops.error.verify_failed")));
            }
            place(&*to, part, target).map(|went| trashed = went)
        };
        let server = from.id() != "local";
        let written = vfs::copy_file_with(&*from, source, &*to, target, meta, &mut put, &mut |bytes, resumed| {
            let (cancel, pause) = (self.cancel.clone(), self.pause.clone());
            let mut stop = || stopped(&cancel);
            stop()?;
            if pause.load(Ordering::Relaxed) {
                while pause.load(Ordering::Relaxed) {
                    stop()?;
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                self.pace.restart();
                self.copy_pace.restart();
            }
            self.progress.bytes += bytes;
            if resumed {
                self.progress.resumed += bytes;
            }
            self.report();
            // What a server sends is a download: as fast as its limit lets it; the rest by the copy limit.
            match (resumed, server) {
                (true, _) => {}
                (false, true) => self.pace.after(bytes, &mut stop)?,
                (false, false) => self.copy_pace.after(bytes, &mut stop)?,
            }
            Ok(())
        });
        if written.is_err() {
            (self.progress.bytes, self.progress.resumed) = before;
        } else if trashed {
            self.replaced.push(target.to_owned());
        }
        if written.is_ok() && !server && self.op.to.id() == "local" {
            crate::system::tags::copy(source, target);
        }
        written
    }

    /// Runs `step`; on an error asks Retry, Skip, Skip all or Cancel.
    fn attempt<T>(
        &mut self,
        path: &Path,
        mut step: impl FnMut(&mut Self) -> io::Result<T>,
    ) -> Result<Option<T>, Cancelled> {
        loop {
            let error = match step(self) {
                Ok(value) => return Ok(Some(value)),
                Err(error) => error,
            };
            self.check()?;
            let denied = error.kind() == io::ErrorKind::PermissionDenied && self.op.from.id() == "local" && self.op.to.id() == "local";
            if denied && self.elevate {
                self.refused_now = true;
                return Ok(None);
            }
            if self.skip_errors {
                return Ok(None);
            }
            let question = Question::Failed {
                path: path.to_owned(),
                error: error.to_string(),
                elevatable: denied,
            };
            match self.queue.ask(self.id, question) {
                Answer::Retry => continue,
                Answer::Elevate => {
                    (self.elevate, self.refused_now) = (true, true);
                    return Ok(None);
                }
                Answer::Skip => return Ok(None),
                Answer::SkipAll => {
                    self.skip_errors = true;
                    return Ok(None);
                }
                _ => return Err(Cancelled),
            }
        }
    }

    /// Cancelled, else on once not paused.
    fn check(&self) -> Result<(), Cancelled> {
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(Cancelled);
            }
            if !self.pause.load(Ordering::Relaxed) {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    fn report(&self) {
        let progress = self.progress.clone();
        self.queue
            .update(self.id, |job| job.view.progress = progress);
    }
}

/// An error once `cancel` is set, to leave a copy's loops.
fn stopped(cancel: &AtomicBool) -> io::Result<()> {
    match cancel.load(Ordering::Relaxed) {
        true => Err(io::Error::from(io::ErrorKind::Interrupted)),
        false => Ok(()),
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Whether a local rename can do it: one disk as the system tells; else true, to try.
fn one_disk(source: &Path, target: &Path) -> bool {
    let dir = target.parent().unwrap_or(target);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(from), Ok(to)) = (std::fs::symlink_metadata(source), std::fs::metadata(dir)) {
            return from.dev() == to.dev();
        }
    }
    #[cfg(windows)]
    return source.components().next() == dir.components().next();
    #[allow(unreachable_code)]
    true
}

/// `path` with its parent links resolved, as far as they exist; its own name not followed.
fn resolved(path: &Path) -> PathBuf {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return path.to_owned();
    };
    let parent = match std::fs::canonicalize(parent) {
        Ok(real) => real,
        Err(_) if parent.as_os_str().is_empty() => return path.to_owned(),
        Err(_) => resolved(parent),
    };
    parent.join(name)
}

/// Renames `from` over `target`; locally the old one goes to trash (true), back if that fails.
fn place(fs: &dyn Fs, from: &Path, target: &Path) -> io::Result<bool> {
    if fs.id() == "local" && fs.metadata(target).is_ok_and(|meta| !meta.is_dir || meta.is_link) {
        let at = std::time::SystemTime::now();
        if crate::ops::undo::to_trash(target).is_ok() {
            if let Err(err) = fs.rename(from, target) {
                let _ = crate::ops::undo::take_back(target, at);
                return Err(err);
            }
            return Ok(true);
        }
    }
    vfs::replace(fs, from, target).map(|()| false)
}

/// `a (2).txt`, `a (3).txt`, … the first not `taken`.
pub(crate) fn free_name(target: &Path, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let stem = target.file_stem().unwrap_or_default().to_string_lossy();
    let extension = target.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|n| target.with_file_name(format!("{stem} ({n}){extension}"))).find(|path| !taken(path)).expect("some number is free")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, SystemTime};

    use super::*;

    #[test]
    fn paces_to_the_limit() {
        let mut pace = Pace::new(|| 1_000_000);
        let started = std::time::Instant::now();
        for _ in 0..20 {
            pace.after(10_000, &mut || Ok(())).unwrap();
        }
        assert!(started.elapsed() >= std::time::Duration::from_millis(180), "{:?}", started.elapsed());
        let mut free = Pace::new(|| 0);
        let started = std::time::Instant::now();
        free.after(100_000_000, &mut || Ok(())).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_millis(50));
        // A cancel ends the wait.
        let mut slow = Pace::new(|| 1);
        assert!(slow.after(100, &mut || Err(io::ErrorKind::Interrupted.into())).is_err());
    }

    #[test]
    fn forgets_done_and_cancelled_jobs() {
        let queue = Queue::default();
        let task = |title: &str, ok: bool| Task {
            title: title.into(),
            run: Box::new(move |_| if ok { Ok(String::new()) } else { Err(io::Error::other("no")) }),
        };
        queue.run_now(task("ok", true));
        let bad = queue.run_now(task("bad", false));
        let stopped = queue.run_now(Task {
            title: "stopped".into(),
            run: Box::new(|report| {
                while !report.cancelled() {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Err(io::Error::other("stopped"))
            }),
        });
        queue.cancel(stopped);
        while queue.jobs().iter().any(|job| !job.status.finished()) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(queue.jobs().iter().all(|job| job.started.is_some() && job.finished.is_some()));
        queue.forget_done(std::time::Duration::from_secs(60));
        assert_eq!(queue.jobs().len(), 2, "the done one not yet, the cancelled one at once");
        queue.forget_done(std::time::Duration::ZERO);
        assert_eq!(queue.jobs().iter().map(|job| job.id).collect::<Vec<_>>(), [bad], "the failed one stays");
    }
    use crate::vfs::Local;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sc-ops-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn operation(
        kind: Kind,
        sources: &[PathBuf],
        target: Target,
        overwrite: Overwrite,
    ) -> Operation {
        Operation {
            kind,
            from: Arc::new(Local),
            sources: sources.to_vec(),
            to: Arc::new(Local),
            target,
            overwrite,
        }
    }

    /// Runs `op`, answering its questions with `answer`, until it finishes.
    fn run(op: Operation, answer: impl Fn(&Question) -> Answer) -> JobView {
        let queue = Queue::default();
        let id = queue.push(op);
        loop {
            let job = queue.jobs().into_iter().find(|job| job.id == id).unwrap();
            if job.status.finished() {
                return job;
            }
            if let Some(question) = &job.question {
                queue.answer(id, answer(question));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    /// Each item its own job: "all" answers hold for the next, a question's Cancel stops the rest.
    #[test]
    fn splits_a_copy_into_jobs() {
        let dir = temp("each");
        let (src, dst) = (dir.join("src"), dir.join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(src.join(name), "new").unwrap();
            fs::write(dst.join(name), "old").unwrap();
        }
        let sources = [src.join("a"), src.join("b"), src.join("c")];
        let finish = |answer: Answer| {
            let queue = Queue::default();
            let ids = queue.push_each(operation(Kind::Copy, &sources, Target::Into(dst.clone()), Overwrite::Ask), false);
            let mut asked = 0;
            loop {
                let jobs: Vec<JobView> = queue.jobs().into_iter().filter(|job| ids.contains(&job.id)).collect();
                if jobs.iter().all(|job| job.status.finished()) {
                    return (jobs.into_iter().map(|job| job.status).collect::<Vec<_>>(), asked);
                }
                for job in jobs.iter().filter(|job| job.question.is_some()) {
                    asked += 1;
                    queue.answer(job.id, answer);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let (statuses, asked) = finish(Answer::SkipAll);
        assert_eq!((statuses, asked), (vec![Status::Done; 3], 1));
        assert_eq!(read(&dst.join("c")), "old");
        let (statuses, asked) = finish(Answer::Cancel);
        assert_eq!((statuses, asked), (vec![Status::Cancelled; 3], 1));
        let (statuses, _) = finish(Answer::OverwriteAll);
        assert_eq!(statuses, vec![Status::Done; 3]);
        assert_eq!(read(&dst.join("c")), "new");
        fs::remove_dir_all(dir).unwrap();
    }

    /// Paused, a copy writes nothing more until it goes on; verified, the copies match.
    #[test]
    fn pauses_and_verifies_a_copy() {
        let dir = temp("pause");
        let (src, dst) = (dir.join("src"), dir.join("dst"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("a"), "a new").unwrap();
        // Held at its question, so it is running when paused.
        fs::write(dst.join("a"), "old").unwrap();
        let queue = Queue::default();
        let id = queue.push_each(operation(Kind::Copy, &[src.join("a")], Target::As(dst.join("a")), Overwrite::Ask), true)[0];
        let job = |queue: &Queue| queue.jobs().into_iter().find(|job| job.id == id).unwrap();
        while job(&queue).question.is_none() {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(job(&queue).pausable);
        queue.pause(id, true);
        queue.answer(id, Answer::Overwrite);
        std::thread::sleep(Duration::from_millis(300));
        let paused = job(&queue);
        assert_eq!((paused.status, paused.paused, paused.progress.bytes), (Status::Running, true, 0));
        assert_eq!(read(&dst.join("a")), "old");
        queue.pause(id, false);
        while !job(&queue).status.finished() {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(job(&queue).status, Status::Done);
        assert_eq!(read(&dst.join("a")), "a new");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn same_content_tells_a_wrong_copy() {
        let dir = temp("same");
        let same = |a: &[u8], b: &[u8]| {
            fs::write(dir.join("a"), a).unwrap();
            fs::write(dir.join("b"), b).unwrap();
            vfs::same_content(&Local, &dir.join("a"), &Local, &dir.join("b"), &mut || Ok(())).unwrap()
        };
        let big: Vec<u8> = (0..3_000_000u32).map(|n| n as u8).collect();
        let mut flipped = big.clone();
        flipped[2_500_000] ^= 1;
        assert!(same(&big, &big));
        assert!(same(b"", b""));
        assert!(!same(&big, &flipped));
        assert!(!same(&big, &big[..big.len() - 1]));
        assert!(!same(b"abc", b"abcd"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn copies_and_asks_what_to_overwrite() {
        let dir = temp("copy");
        let (src, dst) = (dir.join("src"), dir.join("dst"));
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("a.txt"), "a").unwrap();
        fs::write(src.join("sub/b.txt"), "bb").unwrap();
        fs::write(dst.join("a.txt"), "old").unwrap();
        let sources = [src.join("a.txt"), src.join("sub")];
        let into = Target::Into(dst.clone());

        let job = run(
            operation(Kind::Copy, &sources, into.clone(), Overwrite::Ask),
            |question| {
                assert!(matches!(question, Question::Exists { .. }));
                Answer::Skip
            },
        );
        assert_eq!(job.status, Status::Done);
        assert_eq!(
            (read(&dst.join("a.txt")), read(&dst.join("sub/b.txt"))),
            ("old".into(), "bb".into())
        );
        let p = &job.progress;
        assert_eq!(
            (p.files, p.total_files, p.skipped, p.total_bytes),
            (2, 2, 1, 3)
        );

        run(
            operation(Kind::Copy, &sources, into.clone(), Overwrite::Ask),
            |_| Answer::OverwriteAll,
        );
        assert_eq!(read(&dst.join("a.txt")), "a");
        run(
            operation(Kind::Copy, &sources[..1], into.clone(), Overwrite::Rename),
            |_| unreachable!(),
        );
        assert_eq!(read(&dst.join("a (2).txt")), "a");

        // Older: only a target older than the source is replaced.
        fs::write(dst.join("a.txt"), "newer").unwrap();
        let later = SystemTime::now() + Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(dst.join("a.txt"))
            .unwrap()
            .set_modified(later)
            .unwrap();
        run(
            operation(Kind::Copy, &sources[..1], into, Overwrite::Older),
            |_| unreachable!(),
        );
        assert_eq!(read(&dst.join("a.txt")), "newer");

        let parts = fs::read_dir(&dst).unwrap().filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(vfs::PART)
        });
        assert_eq!(parts.count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn moves_by_renaming_or_copying() {
        let dir = temp("move");
        let (src, dst) = (dir.join("src"), dir.join("dst"));
        fs::create_dir_all(src.join("tree/sub")).unwrap();
        fs::create_dir_all(dst.join("tree")).unwrap();
        fs::write(src.join("m.txt"), "m").unwrap();
        fs::write(src.join("tree/sub/c.txt"), "c").unwrap();
        fs::write(dst.join("tree/kept.txt"), "k").unwrap();

        let renamed = dir.join("renamed.txt");
        run(
            operation(
                Kind::Move,
                &[src.join("m.txt")],
                Target::As(renamed.clone()),
                Overwrite::Ask,
            ),
            |_| unreachable!(),
        );
        assert!(!src.join("m.txt").exists());
        assert_eq!(read(&renamed), "m");

        // The target has the folder: its contents merge, the source goes.
        let job = run(
            operation(
                Kind::Move,
                &[src.join("tree")],
                Target::Into(dst.clone()),
                Overwrite::Ask,
            ),
            |_| unreachable!(),
        );
        assert_eq!(job.progress.files, 1);
        assert_eq!(read(&dst.join("tree/sub/c.txt")), "c");
        assert!(dst.join("tree/kept.txt").exists());
        assert!(!src.join("tree").exists());

        // Another file, only its case differing, is replaced as any: to the trash, not gone over.
        fs::write(dir.join("case.txt"), "lower").unwrap();
        fs::write(dir.join("CASE.txt"), "upper").unwrap();
        run(operation(Kind::Move, &[dir.join("case.txt")], Target::As(dir.join("CASE.txt")), Overwrite::All), |_| unreachable!());
        assert_eq!(read(&dir.join("CASE.txt")), "lower");
        let trashed = crate::ops::undo::TRASHED.lock().unwrap().iter().any(|(from, ..)| *from == dir.join("CASE.txt"));
        assert!(!dir.join("case.txt").exists() && trashed, "the other file in the trash");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_to_copy_a_folder_into_itself() {
        crate::l10n::set_language(Some("en"));
        let dir = temp("itself");
        fs::create_dir_all(dir.join("a/b")).unwrap();
        let op = operation(
            Kind::Copy,
            &[dir.join("a")],
            Target::Into(dir.join("a/b")),
            Overwrite::Ask,
        );
        let job = run(op, |question| match question {
            Question::Failed { error, .. } if error.contains("into itself") => Answer::Skip,
            other => panic!("{other:?}"),
        });
        assert_eq!(job.status, Status::Done);
        assert!(!dir.join("a/b/a").exists());
        // Nor into itself by another way there, a link to it.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("a"), dir.join("alias")).unwrap();
            let op = operation(Kind::Copy, &[dir.join("a")], Target::Into(dir.join("alias/b")), Overwrite::Ask);
            let job = run(op, |question| match question {
                Question::Failed { error, .. } if error.contains("into itself") => Answer::Skip,
                other => panic!("{other:?}"),
            });
            assert_eq!(job.status, Status::Done);
            assert!(!dir.join("a/b/a").exists());
            // A file moved into its own folder's alias stays, not trashed for itself.
            fs::write(dir.join("a/f"), "keep").unwrap();
            let op = operation(Kind::Move, &[dir.join("a/f")], Target::Into(dir.join("alias")), Overwrite::All);
            let job = run(op, |question| match question {
                Question::Failed { error, .. } if error.contains("into itself") => Answer::Skip,
                other => panic!("{other:?}"),
            });
            assert_eq!(job.status, Status::Done);
            assert_eq!(fs::read_to_string(dir.join("a/f")).unwrap(), "keep");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn runs_jobs_one_at_a_time_in_the_users_order() {
        let dir = temp("queue");
        fs::write(dir.join("x"), "new").unwrap();
        fs::create_dir(dir.join("to")).unwrap();
        fs::write(dir.join("to/x"), "old").unwrap();
        let queue = Queue::default();
        let copy = |to: &str| {
            operation(
                Kind::Copy,
                &[dir.join("x")],
                Target::Into(dir.join(to)),
                Overwrite::Ask,
            )
        };
        let first = queue.push(copy("to"));
        // The first waits for an answer meanwhile.
        while queue.jobs()[0].question.is_none() {
            std::thread::sleep(Duration::from_millis(2));
        }
        fs::create_dir(dir.join("second")).unwrap();
        fs::create_dir(dir.join("third")).unwrap();
        let second = queue.push(copy("second"));
        let third = queue.push(copy("third"));
        queue.reorder(third, -1);
        let order: Vec<u64> = queue.jobs().iter().map(|job| job.id).collect();
        assert_eq!(order, [first, third, second]);
        queue.cancel(second);
        queue.answer(first, Answer::Overwrite);
        while !queue.jobs().iter().all(|job| job.status.finished()) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let status: Vec<Status> = queue.jobs().iter().map(|job| job.status.clone()).collect();
        assert_eq!(status, [Status::Done, Status::Done, Status::Cancelled]);
        assert_eq!(read(&dir.join("to/x")), "new");
        assert!(dir.join("third/x").exists() && !dir.join("second/x").exists());

        // A running job stops, even while it asks.
        let running = queue.push(copy("to"));
        while queue.jobs().last().unwrap().question.is_none() {
            std::thread::sleep(Duration::from_millis(2));
        }
        queue.cancel(running);
        while !queue.jobs().last().unwrap().status.finished() {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(queue.jobs().last().unwrap().status, Status::Cancelled);
        queue.clear_finished();
        assert!(queue.jobs().is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_the_target_as_total_commander() {
        let dir = temp("target");
        fs::create_dir(dir.join("folder")).unwrap();
        let parse = |text: &str, sources| Target::parse(text, &dir, sources, &Local);
        assert_eq!(parse("folder", 1), Target::Into(dir.join("folder")));
        assert_eq!(parse("new/", 1), Target::Into(dir.join("new")));
        assert_eq!(parse("new.txt", 1), Target::As(dir.join("new.txt")));
        assert_eq!(parse("new", 2), Target::Into(dir.join("new")));
        fs::remove_dir_all(&dir).unwrap();
    }
}

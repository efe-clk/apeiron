//! Running jobs (DAEMON.md §2, §4, §6).

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use apeiron::{
    BackupRequest, ErrorKind, GcRequest, MirrorReport, RemoteRequest, Repository,
    RestoreTestRequest, SyncAction, SyncRequest, TransferRequest,
};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::Serialize;

use crate::jobs::{Action, Job, Scope, load_scoped};
use crate::notify;
use crate::schedule::next_run;
use crate::state::{JobState, RunResult, State};
use crate::watch::Watches;
use crate::webhook::{self, Event, Message};
use crate::{Error, IoContext, Result};

/// The daemon wakes at least this often to notice a changed jobs file or a
/// clock that jumped.
const MAX_SLEEP: SignedDuration = SignedDuration::from_mins(1);
const LOG_LIMIT: u64 = 1024 * 1024;

/// Where the jobs file and the state live.
#[derive(Clone, Debug)]
pub struct Paths {
    pub jobs: PathBuf,
    pub state_dir: PathBuf,
    /// For the jobs of a tenant: what they may reach (DAEMON.md §3.1).
    pub scope: Option<Scope>,
}

impl Paths {
    /// The usual folders of the system (DAEMON.md §3, §6).
    pub fn system() -> Result<Self> {
        let config = dirs::config_dir().ok_or(Error::NoFolder("configuration"))?;
        let state = dirs::state_dir()
            .or_else(dirs::data_local_dir)
            .ok_or(Error::NoFolder("state"))?;
        Ok(Paths {
            jobs: config.join("apeiron").join("jobs.toml"),
            state_dir: state.join("apeiron"),
            scope: None,
        })
    }

    pub fn state_file(&self) -> PathBuf {
        self.state_dir.join("state.json")
    }

    pub fn log_file(&self) -> PathBuf {
        self.state_dir.join("daemon.log")
    }

    /// The webhooks file beside the jobs file: `jobs.webhooks.toml` for
    /// `jobs.toml` (DAEMON.md §8).
    pub fn webhooks(&self) -> PathBuf {
        self.jobs.with_extension("webhooks.toml")
    }
}

/// What `apeiron daemon test-webhooks` reports for a webhook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WebhookTest {
    pub name: String,
    /// Why it was not accepted; `None` when it was.
    pub error: Option<String>,
}

/// Sends a test message to every webhook of `paths` (DAEMON.md §8).
pub fn test_webhooks(paths: &Paths) -> Result<Vec<WebhookTest>> {
    let host = webhook::host();
    Ok(webhook::load_webhooks(&paths.webhooks())?
        .into_iter()
        .map(|hook| {
            let message = Message {
                event: Event::Test,
                job: "test",
                action: "test",
                run: None,
                host: &host,
            };
            WebhookTest {
                error: hook.send(&message).err(),
                name: hook.name,
            }
        })
        .collect())
}

/// A job that ran.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RunRecord {
    pub job: String,
    pub run: JobState,
}

/// What `apeiron daemon status` shows for a job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct JobStatus {
    pub name: String,
    #[serde(rename = "do")]
    pub action: String,
    pub last: Option<JobState>,
    pub next_run: Timestamp,
}

/// Every job with its last run and its next run.
pub fn status(paths: &Paths) -> Result<Vec<JobStatus>> {
    let jobs = load_scoped(&paths.jobs, paths.scope.as_ref())?;
    let state = State::load(&paths.state_file());
    let (now, tz) = (Timestamp::now(), TimeZone::system());
    Ok(jobs
        .into_iter()
        .map(|job| {
            let last = state.jobs.get(&job.name).cloned();
            JobStatus {
                next_run: next_run(&job, last.as_ref(), now, &tz),
                action: job.action.name().to_owned(),
                name: job.name,
                last,
            }
        })
        .collect())
}

/// The running daemon; only one per state folder.
#[derive(Debug)]
pub struct Daemon {
    paths: Paths,
    _lock: File,
    /// Shows a desktop notification when a job starts failing.
    notify: bool,
}

impl Daemon {
    /// Takes the daemon lock, or fails with [`Error::Locked`].
    pub fn start(paths: Paths) -> Result<Self> {
        fs::create_dir_all(&paths.state_dir).at(&paths.state_dir)?;
        let lock_path = paths.state_dir.join("daemon.lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .at(&lock_path)?;
        match fs4::FileExt::try_lock(&lock) {
            Ok(()) => {}
            Err(fs4::TryLockError::WouldBlock) => return Err(Error::Locked(lock_path)),
            Err(fs4::TryLockError::Error(e)) => return Err(e).at(&lock_path),
        }
        Ok(Daemon {
            paths,
            _lock: lock,
            notify: false,
        })
    }

    /// Shows a desktop notification when a job fails after a run that did
    /// not (DAEMON.md §4); off unless turned on.
    pub fn notify_failures(mut self, on: bool) -> Self {
        self.notify = on;
        self
    }

    /// Runs every job that is due now, one after another, and records each
    /// run. Stops early once `stop` is set.
    pub fn run_due(&self, jobs: &[Job], stop: &AtomicBool) -> Result<Vec<RunRecord>> {
        let tz = TimeZone::system();
        let mut records = Vec::new();
        for job in jobs {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let mut state = State::load(&self.paths.state_file());
            let start = Timestamp::now();
            if next_run(job, state.jobs.get(&job.name), start, &tz) > start {
                continue;
            }
            records.push(self.run_one(job, &mut state, start, stop)?);
        }
        Ok(records)
    }

    /// Runs one job now and records the run.
    fn run_one(
        &self,
        job: &Job,
        state: &mut State,
        start: Timestamp,
        stop: &AtomicBool,
    ) -> Result<RunRecord> {
        PHASES.with(|p| p.borrow_mut().clear());
        let (result, message) = run_job(job, stop);
        let end = Timestamp::now();
        let succeeded = matches!(result, RunResult::Ok | RunResult::Warnings);
        let run = JobState {
            last_start: start,
            last_end: end,
            result,
            message,
            last_success: if succeeded {
                Some(end)
            } else {
                state.jobs.get(&job.name).and_then(|p| p.last_success)
            },
        };
        self.log(&format!(
            "{} {}: {}",
            job.name,
            run.result.name(),
            run.message
        ));
        let previous = state.jobs.insert(job.name.clone(), run.clone());
        state.save(&self.paths.state_file())?;
        if self.notify && notify::worth_telling(previous.as_ref(), &run) {
            notify::show(&format!("Apeiron: {} failed", job.name), &run.message);
        }
        self.tell_webhooks(job, previous.as_ref(), &run);
        // The job is in the trace of whoever started this program, if any,
        // and its phases are spans under it (DAEMON.md §9).
        let context =
            crate::otel::Context::from_env().unwrap_or_else(crate::otel::Context::new_trace);
        let id = crate::otel::new_span_id();
        let under = crate::otel::Context {
            trace_id: context.trace_id.clone(),
            span_id: Some(id.clone()),
        };
        let mut phases = PHASES
            .with(|p| std::mem::take(&mut *p.borrow_mut()))
            .into_iter()
            .peekable();
        while let Some((phase, from)) = phases.next() {
            let to = phases.peek().map_or_else(|| end.into(), |(_, t)| *t);
            if matches!(phase, apeiron::Phase::Done | apeiron::Phase::Starting) {
                continue;
            }
            crate::otel::record(crate::otel::Span {
                name: format!("{phase:?}").to_lowercase(),
                start: from,
                end: to,
                error: None,
                attributes: vec![("apeiron.job".to_owned(), job.name.clone().into())],
                parent: Some(under.clone()),
                id: None,
            });
        }
        crate::otel::record(crate::otel::Span {
            name: format!("{} {}", job.action.name(), job.name),
            start: start.into(),
            end: end.into(),
            error: (!succeeded).then(|| run.message.clone()),
            parent: Some(context)
                .filter(|c| c.span_id.is_some())
                .or(Some(crate::otel::Context {
                    trace_id: under.trace_id.clone(),
                    span_id: None,
                })),
            id: Some(id),
            attributes: vec![
                ("apeiron.job".to_owned(), job.name.clone().into()),
                ("apeiron.action".to_owned(), job.action.name().into()),
                ("apeiron.result".to_owned(), run.result.name().into()),
                (
                    "apeiron.repository".to_owned(),
                    job.repo.display().to_string().into(),
                ),
            ],
        });
        Ok(RunRecord {
            job: job.name.clone(),
            run,
        })
    }

    /// Runs the jobs whose folder changed and then stayed quiet (DAEMON.md §4).
    fn run_changed(&self, jobs: &[Job], watches: &Watches, stop: &AtomicBool) -> Result<()> {
        for name in watches.take_ready(Instant::now()) {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if let Some(job) = jobs.iter().find(|j| j.name == name) {
                self.log(&format!("{name}: its folder changed"));
                let mut state = State::load(&self.paths.state_file());
                self.run_one(job, &mut state, Timestamp::now(), stop)?;
            }
        }
        Ok(())
    }

    /// Sends a run's events to the webhooks that want them; a webhook that
    /// fails is noted in the log and never fails the job (DAEMON.md §8).
    fn tell_webhooks(&self, job: &Job, previous: Option<&JobState>, run: &JobState) {
        let hooks = match webhook::load_webhooks(&self.paths.webhooks()) {
            Ok(hooks) => hooks,
            Err(e) => {
                self.log(&format!("webhooks: {e}"));
                return;
            }
        };
        if hooks.is_empty() {
            return;
        }
        let host = webhook::host();
        for event in webhook::events(previous, run) {
            for hook in hooks.iter().filter(|h| h.wants(event, &job.name)) {
                let message = Message {
                    event,
                    job: &job.name,
                    action: job.action.name(),
                    run: Some(run),
                    host: &host,
                };
                if let Err(e) = hook.send(&message) {
                    self.log(&format!("webhook {}: {e}", hook.name));
                }
            }
        }
    }

    fn watch(&self, jobs: &[Job]) -> Watches {
        let (watches, failed) = Watches::new(jobs);
        for (name, reason) in failed {
            self.log(&format!("{name}: cannot watch its folder: {reason}"));
        }
        watches
    }

    /// Runs jobs as they become due until `stop` is set. A changed jobs file
    /// is read again; if it is invalid, the previous jobs are kept.
    pub fn run(&self, stop: &AtomicBool) -> Result<()> {
        let mut jobs = load_scoped(&self.paths.jobs, self.paths.scope.as_ref())?;
        let mut watches = self.watch(&jobs);
        let mut seen = modified(&self.paths.jobs);
        self.log(&format!("started with {} jobs", jobs.len()));
        while !stop.load(Ordering::Relaxed) {
            let current = modified(&self.paths.jobs);
            if current != seen {
                seen = current;
                match load_scoped(&self.paths.jobs, self.paths.scope.as_ref()) {
                    Ok(new) => {
                        jobs = new;
                        watches = self.watch(&jobs);
                        self.log(&format!("read the jobs file again: {} jobs", jobs.len()));
                    }
                    Err(e) => self.log(&format!("keeping the previous jobs: {e}")),
                }
            }
            self.run_due(&jobs, stop)?;
            self.run_changed(&jobs, &watches, stop)?;

            let state = State::load(&self.paths.state_file());
            let (now, tz) = (Timestamp::now(), TimeZone::system());
            let next = jobs
                .iter()
                .map(|job| next_run(job, state.jobs.get(&job.name), now, &tz))
                .min()
                .unwrap_or(Timestamp::MAX);
            let wake = next.min(now.saturating_add(MAX_SLEEP).unwrap_or(now));
            while !stop.load(Ordering::Relaxed)
                && Timestamp::now() < wake
                && !watches.any_ready(Instant::now())
            {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        self.log("stopped");
        Ok(())
    }

    /// Appends a line to the log; at the size limit the log starts anew and
    /// the previous one becomes `daemon.log.1`. Logging never fails a job.
    fn log(&self, line: &str) {
        let path = self.paths.log_file();
        if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
            let _ = fs::rename(&path, path.with_extension("log.1"));
        }
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
            let now = Timestamp::now()
                .round(jiff::Unit::Second)
                .unwrap_or_default();
            let _ = writeln!(file, "{now} {line}");
        }
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Runs one job; an error becomes a failed (or locked) result.
fn run_job(job: &Job, stop: &AtomicBool) -> (RunResult, String) {
    match try_run(job, stop) {
        Ok(outcome) => outcome,
        Err(e) if e.kind == ErrorKind::Locked => (RunResult::Locked, e.message),
        Err(e) => (RunResult::Failed, e.message),
    }
}

fn open(job: &Job) -> apeiron::Result<Repository> {
    match Repository::open(&job.repo) {
        Err(e) if e.kind == ErrorKind::Key => {
            let Some(file) = &job.password_file else {
                // A key held by a key management service needs no file
                // (KEYS.md §2).
                let (repo, tried) = open_external(&job.repo);
                return repo.ok_or_else(|| {
                    apeiron::Error::new(
                        ErrorKind::Key,
                        format!(
                            "the repository is encrypted; set `password_file` for this job{tried}"
                        ),
                    )
                });
            };
            let text = fs::read_to_string(file).map_err(|e| {
                apeiron::Error::new(ErrorKind::Io, format!("{}: {e}", file.display()))
            })?;
            Repository::unlock(&job.repo, text.lines().next().unwrap_or_default())
        }
        result => result,
    }
}

/// Opens an encrypted repository with the first of its external keys whose
/// service unwraps it; else `None` and why each one failed.
pub fn open_external(path: &std::path::Path) -> (Option<Repository>, String) {
    let mut tried = String::new();
    for key in Repository::external_keys(path).unwrap_or_default() {
        match apeiron_kms::unwrap(&key.provider, &key.key, &key.wrapped) {
            Ok(kek) => match Repository::unlock_external(path, &key.id, kek) {
                Ok(repo) => return (Some(repo), tried),
                Err(e) => tried.push_str(&format!("; {}: {}", key.provider, e.message)),
            },
            Err(e) => tried.push_str(&format!("; {e}")),
        }
    }
    (None, tried)
}

thread_local! {
    /// The phases of the operations of the job running on this thread, for
    /// its trace.
    static PHASES: std::cell::RefCell<Vec<(apeiron::Phase, std::time::SystemTime)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Waits for a job, cancelling it once `stop` is set.
fn wait<T>(mut job: apeiron::Job<T>, stop: &AtomicBool) -> apeiron::Result<T> {
    let mut cancelled = false;
    loop {
        if let Some(result) = job.wait_timeout(Duration::from_millis(200)) {
            let phases = job.phases();
            PHASES.with(|p| p.borrow_mut().extend(phases));
            return result;
        }
        if !cancelled && stop.load(Ordering::Relaxed) {
            job.cancel();
            cancelled = true;
        }
    }
}

fn short(id: &apeiron::ObjectId) -> String {
    id.to_hex()[..12].to_owned()
}

fn try_run(job: &Job, stop: &AtomicBool) -> apeiron::Result<(RunResult, String)> {
    let repo = open(job)?;
    Ok(match &job.action {
        Action::Backup {
            folder,
            ref_name,
            message,
            push,
            exclude,
            alarm_percent,
            hold_on_alarm,
            source,
            pause,
        } => {
            // The snapshot, dump or helper is removed when this is dropped.
            let prepared = match source {
                Some(spec) => {
                    let source = crate::sources::Source::parse(spec)
                        .map_err(|e| apeiron::Error::new(apeiron::ErrorKind::InvalidInput, e))?;
                    Some(
                        crate::sources::prepare(&source, &repo.path().join("tmp"), *pause)
                            .map_err(|e| {
                                apeiron::Error::new(apeiron::ErrorKind::Io, e.to_string())
                            })?,
                    )
                }
                None => None,
            };
            if let Some(p) = prepared.as_ref().filter(|p| p.tar) {
                let mut request = apeiron::ImportRequest::new(&p.path, ref_name.clone());
                request.format = Some(apeiron::ImportFormat::Tar);
                request.message = message.clone();
                let report = wait(repo.import_archive(request)?, stop)?;
                let mut text = format!(
                    "snapshot {}: {} files, {} new bytes",
                    short(&report.snapshot),
                    report.files,
                    report.new_bytes
                );
                let mut result = RunResult::Ok;
                match push_to(&repo, Some(ref_name), push, job.rate, stop) {
                    Ok((_, pushed)) => text.push_str(&pushed),
                    Err(e) => {
                        text.push_str(&format!("; push failed: {}", e.message));
                        result = RunResult::Failed;
                    }
                }
                return Ok((result, text));
            }
            let folder = prepared
                .as_ref()
                .map_or_else(|| folder.clone(), |p| p.path.clone());
            let mut request = BackupRequest::new(folder, ref_name.clone());
            request.message = message.clone();
            request.exclude = exclude.clone();
            request.alarm_percent = *alarm_percent;
            let report = wait(repo.backup(request)?, stop)?;
            // The copies elsewhere keep what they had: nothing is pushed,
            // and the job fails so that its webhooks tell (CLI.md §4.3).
            if let Some(alarm) = &report.alarm {
                let mut text = format!(
                    "snapshot {}: {}; not pushed",
                    short(&report.snapshot),
                    alarm.message
                );
                if *hold_on_alarm {
                    match repo.add_legal_hold(ref_name, &alarm.message) {
                        Ok(_) => text.push_str(&format!("; {ref_name} is held")),
                        Err(e) => text.push_str(&format!("; the hold failed: {}", e.message)),
                    }
                }
                return Ok((RunResult::Failed, text));
            }
            let mut text = format!(
                "snapshot {}: {} files, {} new bytes",
                short(&report.snapshot),
                report.files,
                report.new_bytes
            );
            let mut result = RunResult::Ok;
            if !report.warnings.is_empty() {
                result = RunResult::Warnings;
                text.push_str(&format!("; {} files skipped", report.warnings.len()));
            }
            match push_to(&repo, Some(ref_name), push, job.rate, stop) {
                Ok((_, pushed)) => text.push_str(&pushed),
                Err(e) => {
                    text.push_str(&format!("; push failed: {}", e.message));
                    result = RunResult::Failed;
                }
            }
            (result, text)
        }
        Action::Push { ref_name, remotes } => {
            let (result, pushed) = push_to(&repo, ref_name.as_deref(), remotes, job.rate, stop)?;
            (result, pushed.trim_start_matches("; ").to_owned())
        }
        Action::Pull { remote, ref_name } => match ref_name {
            Some(name) => {
                let report = wait(
                    repo.pull(TransferRequest {
                        rate: job.rate,
                        ..TransferRequest::new(remote, name)
                    })?,
                    stop,
                )?;
                (
                    RunResult::Ok,
                    format!("pulled from {remote}: {} objects", report.objects),
                )
            }
            None => {
                let request = RemoteRequest {
                    remote: remote.clone(),
                    rate: job.rate,
                };
                let report = wait(repo.pull_all(request)?, stop)?;
                mirrored("pulled from", remote, &report)
            }
        },
        Action::Verify => {
            let report = wait(repo.verify()?, stop)?;
            if report.is_ok() {
                (
                    RunResult::Ok,
                    format!("{} objects checked", report.objects_checked),
                )
            } else {
                (
                    RunResult::Failed,
                    format!(
                        "{} damaged files and {} damaged objects; run `apeiron verify`",
                        report.damaged_files.len(),
                        report.damaged_objects.len()
                    ),
                )
            }
        }
        Action::RestoreTest {
            ref_name,
            sample_bytes,
        } => {
            let mut request = RestoreTestRequest::new(ref_name.clone());
            request.sample_bytes = *sample_bytes;
            let report = wait(repo.restore_test(request)?, stop)?;
            match report.problems.first() {
                None => (
                    RunResult::Ok,
                    format!(
                        "restored and checked {} files, {} bytes",
                        report.files, report.bytes
                    ),
                ),
                Some(first) => (
                    RunResult::Failed,
                    format!(
                        "{} of {} restored files are damaged, for example {}: {}",
                        report.problems.len(),
                        report.files,
                        first.path,
                        first.message
                    ),
                ),
            }
        }
        Action::Sync {
            folder,
            remote,
            ref_name,
            mode,
            exclude,
        } => {
            let mut request = SyncRequest::new(folder.clone(), remote.clone());
            request.exclude = exclude.clone();
            request.ref_name = ref_name.clone();
            request.mode = *mode;
            request.rate = job.rate;
            let report = wait(repo.sync(request)?, stop)?;
            let action = match report.action {
                SyncAction::UpToDate => "up to date",
                SyncAction::Sent => "sent",
                SyncAction::Received => "received",
                SyncAction::Merged => "merged",
            };
            let mut text = format!(
                "{} {action}: {} changes",
                report.ref_name,
                report.changes.len()
            );
            let attention = report.conflicts.len() + report.skipped.len() + report.warnings.len();
            if !report.conflicts.is_empty() {
                text.push_str(&format!("; {} conflicts", report.conflicts.len()));
            }
            if !report.skipped.is_empty() {
                text.push_str(&format!(
                    "; {} left for the next round",
                    report.skipped.len()
                ));
            }
            if !report.warnings.is_empty() {
                text.push_str(&format!("; {} files skipped", report.warnings.len()));
            }
            let result = if attention > 0 {
                RunResult::Warnings
            } else {
                RunResult::Ok
            };
            (result, text)
        }
        Action::Prune { rules, push } => {
            let report = repo.prune(rules)?;
            let mut text = format!(
                "{}: {} snapshots removed, {} kept",
                report.ref_name,
                report.removed.len(),
                report.kept.len()
            );
            for remote in push {
                let pushed = wait(
                    repo.push(TransferRequest {
                        rate: job.rate,
                        replace: true,
                        ..TransferRequest::new(remote, &report.ref_name)
                    })?,
                    stop,
                )?;
                text.push_str(&format!("; pushed to {remote}: {} objects", pushed.objects));
            }
            (RunResult::Ok, text)
        }
        Action::Repair { remote } => {
            let request = RemoteRequest {
                remote: remote.clone(),
                rate: job.rate,
            };
            let report = wait(repo.repair_from(request)?, stop)?;
            let message = format!(
                "{} damaged packs; {} objects kept, {} copied from {remote}, {} not held whole by any copy",
                report.damaged_packs,
                report.salvaged_objects,
                report.copied_objects,
                report.unrecoverable.len()
            );
            let result = if report.is_ok() {
                RunResult::Ok
            } else {
                RunResult::Failed
            };
            (result, message)
        }
        Action::Gc => {
            let report = wait(repo.gc(GcRequest::default())?, stop)?;
            (
                RunResult::Ok,
                format!(
                    "removed {} objects ({} bytes)",
                    report.removed_objects, report.removed_bytes
                ),
            )
        }
    })
}

/// Pushes the ref, or every ref for `None`, to each remote; returns
/// `; pushed to …` per remote, with a warning when a ref was left because
/// the remote has moved past it.
fn push_to(
    repo: &Repository,
    ref_name: Option<&str>,
    remotes: &[String],
    rate: Option<u64>,
    stop: &AtomicBool,
) -> apeiron::Result<(RunResult, String)> {
    let mut text = String::new();
    let mut result = RunResult::Ok;
    for remote in remotes {
        let (r, line) = match ref_name {
            Some(name) => {
                let report = wait(
                    repo.push(TransferRequest {
                        rate,
                        ..TransferRequest::new(remote, name)
                    })?,
                    stop,
                )?;
                (
                    RunResult::Ok,
                    format!("pushed to {remote}: {} objects", report.objects),
                )
            }
            None => {
                let request = RemoteRequest {
                    remote: remote.clone(),
                    rate,
                };
                let report = wait(repo.push_all(request)?, stop)?;
                mirrored("pushed to", remote, &report)
            }
        };
        if r != RunResult::Ok {
            result = r;
        }
        text.push_str("; ");
        text.push_str(&line);
    }
    Ok((result, text))
}

/// What pushing or pulling every ref did, in one line; a warning when a
/// ref was left because of a conflict.
fn mirrored(verb: &str, remote: &str, report: &MirrorReport) -> (RunResult, String) {
    let objects: u64 = report
        .refs
        .iter()
        .filter_map(|r| r.report.as_ref())
        .map(|r| r.objects)
        .sum();
    let mut text = format!(
        "{verb} {remote}: {} refs, {objects} objects",
        report.refs.len()
    );
    let left: Vec<&str> = report.conflicts().map(|r| r.name.as_str()).collect();
    if left.is_empty() {
        return (RunResult::Ok, text);
    }
    text.push_str(&format!("; conflict on {}", left.join(", ")));
    (RunResult::Warnings, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::load_jobs;

    struct Setup {
        dir: tempfile::TempDir,
        paths: Paths,
    }

    fn setup(jobs: &str) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/a.txt"), b"hello").unwrap();
        Repository::init(root.join("repo")).unwrap();
        let jobs = jobs.replace("ROOT", &root.to_string_lossy().replace('\\', "/"));
        fs::write(root.join("jobs.toml"), jobs).unwrap();
        let paths = Paths {
            jobs: root.join("jobs.toml"),
            state_dir: root.join("state"),
            scope: None,
        };
        Setup { dir, paths }
    }

    const JOBS: &str = r#"
        [job.a-backup]
        repo = "ROOT/repo"
        do = "backup"
        folder = "ROOT/src"
        every = "day"
        push = ["disk"]

        [job.b-test]
        repo = "ROOT/repo"
        do = "restore-test"
        every = "week"

        [job.c-check]
        repo = "ROOT/repo"
        do = "verify"
        every = "week"
    "#;

    #[test]
    fn due_jobs_run_once_and_their_results_are_kept() {
        let s = setup(JOBS);
        let repo = Repository::open(s.dir.path().join("repo")).unwrap();
        let disk = s.dir.path().join("disk");
        repo.add_remote("disk", disk.to_str().unwrap()).unwrap();
        let daemon = Daemon::start(s.paths.clone()).unwrap();
        assert!(matches!(
            Daemon::start(s.paths.clone()),
            Err(Error::Locked(_))
        ));

        let jobs = load_jobs(&s.paths.jobs).unwrap();
        let stop = AtomicBool::new(false);
        let runs = daemon.run_due(&jobs, &stop).unwrap();
        let results: Vec<_> = runs
            .iter()
            .map(|r| (r.job.as_str(), r.run.result))
            .collect();
        assert_eq!(
            results,
            [
                ("a-backup", RunResult::Ok),
                ("b-test", RunResult::Ok),
                ("c-check", RunResult::Ok)
            ],
            "{runs:?}"
        );
        assert!(runs[0].run.message.contains("pushed to disk"));
        assert!(Repository::open(&disk).unwrap().resolve("main").is_ok());
        assert!(runs[1].run.message.contains("restored and checked 1 files"));

        // Nothing is due any more, and the state survives a restart.
        assert!(daemon.run_due(&jobs, &stop).unwrap().is_empty());
        let status = status(&s.paths).unwrap();
        assert_eq!(status.len(), 3);
        assert!(status.iter().all(|j| j.next_run > Timestamp::now()));
        assert_eq!(status[0].last.as_ref().unwrap().result, RunResult::Ok);
        let log = fs::read_to_string(s.paths.log_file()).unwrap();
        assert_eq!(log.lines().count(), 3, "{log}");
    }

    #[test]
    fn failures_are_recorded_and_encrypted_repositories_need_a_password_file() {
        let s = setup(
            r#"
            [job.missing]
            repo = "ROOT/repo"
            do = "backup"
            folder = "ROOT/nothing"
            every = "day"

            [job.secret]
            repo = "ROOT/secret"
            do = "verify"
            every = "day"

            [job.unlocked]
            repo = "ROOT/secret"
            password_file = "ROOT/pw"
            do = "verify"
            every = "day"
            "#,
        );
        let root = s.dir.path();
        Repository::init_encrypted(root.join("secret"), "pass word").unwrap();
        fs::write(root.join("pw"), "pass word\n").unwrap();
        let daemon = Daemon::start(s.paths.clone()).unwrap();
        let jobs = load_jobs(&s.paths.jobs).unwrap();
        let runs = daemon.run_due(&jobs, &AtomicBool::new(false)).unwrap();
        let results: Vec<_> = runs.iter().map(|r| r.run.result).collect();
        assert_eq!(
            results,
            [RunResult::Failed, RunResult::Failed, RunResult::Ok],
            "{runs:?}"
        );
        assert!(runs[1].run.message.contains("password_file"));

        // A failed job is tried again after an hour, not before.
        let status = status(&s.paths).unwrap();
        let last_end = status[0].last.as_ref().unwrap().last_end;
        assert_eq!(status[0].next_run.duration_since(last_end).as_secs(), 3600);
    }

    #[test]
    fn every_ref_is_pushed_to_a_replica_and_pulled_into_a_standby() {
        let s = setup(
            r#"
            [job.a]
            repo = "ROOT/repo"
            do = "backup"
            folder = "ROOT/src"
            every = "day"

            [job.b]
            repo = "ROOT/repo"
            do = "backup"
            folder = "ROOT/src"
            ref = "backup/src"
            every = "day"

            [job.c]
            repo = "ROOT/repo"
            do = "push"
            ref = "*"
            push = ["replica"]
            every = "15m"

            [job.d]
            repo = "ROOT/standby"
            do = "pull"
            remote = "origin"
            ref = "*"
            every = "15m"
            "#,
        );
        let root = s.dir.path();
        let replica = root.join("replica");
        Repository::open(root.join("repo"))
            .unwrap()
            .add_remote("replica", replica.to_str().unwrap())
            .unwrap();
        let daemon = Daemon::start(s.paths.clone()).unwrap();
        let jobs = load_jobs(&s.paths.jobs).unwrap();
        let stop = AtomicBool::new(false);
        let runs = daemon.run_due(&jobs[..3], &stop).unwrap();
        assert!(
            runs.iter().all(|r| r.run.result == RunResult::Ok),
            "{runs:?}"
        );
        assert!(
            runs[2]
                .run
                .message
                .starts_with("pushed to replica: 2 refs, "),
            "{}",
            runs[2].run.message
        );
        let copy = Repository::open(&replica).unwrap();
        assert_eq!(copy.refs().unwrap().len(), 2);

        // The standby starts as a clone of the replica and then follows it.
        wait(
            Repository::clone_from(apeiron::CloneRequest {
                url: replica.to_string_lossy().into_owned(),
                path: root.join("standby"),
                secret: None,
                rate: None,
            })
            .unwrap(),
            &stop,
        )
        .unwrap();
        fs::write(root.join("src/b.txt"), b"more").unwrap();
        let repo = Repository::open(root.join("repo")).unwrap();
        let later = wait(
            repo.backup(BackupRequest::new(root.join("src"), "main"))
                .unwrap(),
            &stop,
        )
        .unwrap();
        wait(
            repo.push_all(RemoteRequest {
                remote: "replica".to_owned(),
                rate: None,
            })
            .unwrap(),
            &stop,
        )
        .unwrap();
        let runs = daemon.run_due(&jobs[3..], &stop).unwrap();
        assert_eq!(runs[0].run.result, RunResult::Ok, "{runs:?}");
        assert!(
            runs[0]
                .run
                .message
                .starts_with("pulled from origin: 2 refs")
        );
        let standby = Repository::open(root.join("standby")).unwrap();
        assert_eq!(standby.resolve("main").unwrap(), later.snapshot);
    }

    #[test]
    fn sync_jobs_keep_two_folders_equal() {
        let s = setup(
            r#"
            [job.a]
            repo = "ROOT/repo"
            do = "sync"
            folder = "ROOT/src"
            remote = "hub"
            every = "15m"

            [job.b]
            repo = "ROOT/copy"
            do = "sync"
            folder = "ROOT/other"
            ref = "sync/src"
            remote = "origin"
            mode = "receive"
            every = "15m"
            "#,
        );
        let root = s.dir.path();
        let repo = Repository::open(root.join("repo")).unwrap();
        repo.add_remote("hub", root.join("hub").to_str().unwrap())
            .unwrap();
        // The hub must exist before the second device can clone it.
        repo.sync(apeiron::SyncRequest::new(root.join("src"), "hub"))
            .unwrap()
            .wait()
            .unwrap();
        let request = apeiron::CloneRequest {
            url: root.join("hub").to_str().unwrap().to_owned(),
            path: root.join("copy"),
            secret: None,
            rate: None,
        };
        Repository::clone_from(request).unwrap().wait().unwrap();
        fs::create_dir(root.join("other")).unwrap();

        let daemon = Daemon::start(s.paths.clone()).unwrap();
        let jobs = load_jobs(&s.paths.jobs).unwrap();
        let runs = daemon.run_due(&jobs, &AtomicBool::new(false)).unwrap();
        let results: Vec<_> = runs.iter().map(|r| r.run.result).collect();
        assert_eq!(results, [RunResult::Ok, RunResult::Ok], "{runs:?}");
        assert!(runs[0].run.message.contains("sync/src up to date"));
        assert!(runs[1].run.message.contains("received: 1 changes"));
        assert_eq!(fs::read(root.join("other/a.txt")).unwrap(), b"hello");
        let status = status(&s.paths).unwrap();
        let last = status[0].last.as_ref().unwrap().last_start;
        assert_eq!(status[0].next_run.duration_since(last).as_secs(), 900);
    }

    #[test]
    fn run_stops_when_asked() {
        let s = setup(JOBS);
        let daemon = Daemon::start(s.paths.clone()).unwrap();
        let stop = AtomicBool::new(true);
        daemon.run(&stop).unwrap();
        let log = fs::read_to_string(s.paths.log_file()).unwrap();
        assert!(log.contains("started with 3 jobs") && log.contains("stopped"));
    }

    /// Accepts `count` requests on a free port of this computer and returns
    /// their bodies.
    fn listen(count: usize) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Read};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/hook", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut bodies = Vec::new();
            for stream in listener.incoming().take(count) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                bodies.push(String::from_utf8(body).unwrap());
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                    .unwrap();
            }
            bodies
        });
        (url, handle)
    }

    #[test]
    fn webhooks_hear_of_a_failure_once_and_metrics_show_it() {
        let s = setup(
            r#"
            [job.docs]
            repo = "ROOT/repo"
            do = "backup"
            folder = "ROOT/missing"
            every = "15m"
        "#,
        );
        // Failed, failed again (not told), then recovered: two messages.
        let (url, server) = listen(2);
        fs::write(
            s.paths.webhooks(),
            format!("[webhook.chat]\nurl = \"{url}\"\nformat = \"slack\"\n"),
        )
        .unwrap();
        let daemon = Daemon::start(s.paths.clone()).unwrap();
        let jobs = load_jobs(&s.paths.jobs).unwrap();
        let stop = AtomicBool::new(false);
        let mut state = State::load(&s.paths.state_file());
        for _ in 0..2 {
            let run = daemon
                .run_one(&jobs[0], &mut state, Timestamp::now(), &stop)
                .unwrap();
            assert_eq!(run.run.result, RunResult::Failed);
        }
        let failing = crate::metrics(&s.paths).unwrap();
        assert!(
            failing.contains("apeiron_job_failing{job=\"docs\",do=\"backup\"} 1"),
            "{failing}"
        );
        assert!(
            !failing.contains("apeiron_job_last_success_timestamp_seconds"),
            "{failing}"
        );

        fs::create_dir(s.dir.path().join("missing")).unwrap();
        let ok = daemon
            .run_one(&jobs[0], &mut state, Timestamp::now(), &stop)
            .unwrap();
        assert_eq!(ok.run.result, RunResult::Ok);
        let bodies = server.join().unwrap();
        assert!(bodies[0].contains("job docs failed"), "{bodies:?}");
        assert!(bodies[1].contains("job docs succeeds again"), "{bodies:?}");

        let text = crate::metrics(&s.paths).unwrap();
        assert!(
            text.contains("apeiron_job_failing{job=\"docs\",do=\"backup\"} 0"),
            "{text}"
        );
        assert!(
            text.contains("apeiron_job_last_result{job=\"docs\",do=\"backup\",result=\"ok\"} 1"),
            "{text}"
        );
        assert!(
            text.contains("apeiron_job_last_success_timestamp_seconds{job=\"docs\""),
            "{text}"
        );
        assert!(
            text.contains("# TYPE apeiron_jobs gauge\napeiron_jobs 1\n"),
            "{text}"
        );

        // The same text over HTTP, as Prometheus reads it.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        crate::serve_metrics(listener, s.paths.clone()).unwrap();
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream
            .write_all(b"GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        let mut answer = String::new();
        std::io::Read::read_to_string(&mut stream, &mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
        assert!(
            answer.contains("apeiron_job_failing{job=\"docs\",do=\"backup\"} 0"),
            "{answer}"
        );
    }
}

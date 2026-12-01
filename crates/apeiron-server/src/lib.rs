//! The server of Apeiron's pages and JSON API, the C ABI over HTTP. In local
//! mode (DESKTOP.md) it listens only on `127.0.0.1` for holders of a token;
//! in web mode (WEB.md) it serves one repository to the network, over TLS,
//! to a signed-in browser, or one for each tenant at its own address
//! (TENANTS.md).

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod accounts;
mod audit;
mod client;
pub mod discover;
mod git;
mod git_ssh;
mod oidc;
mod operator;
mod peer;
mod replicate;
mod saml;
mod scim;
mod shares;
mod tenants;
mod tokens;
mod totp;
mod users;
mod web;

use std::collections::HashMap;
use std::fs;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

pub use audit::{Actor, Audit, Event, Syslog, Verified};
pub use client::{Client, RemoteJob};
pub use git_ssh::{GitSsh, serve_git_ssh};
pub use oidc::{GroupRule, OidcConfig, Provider, check_provider};
pub use operator::Manage;
pub use peer::{PAIRING, PeerIdentity, PeerOptions, serve_peer};
pub use saml::SamlConfig;
pub use shares::{DEFAULT_DAYS, LinkOptions, MAX_DAYS, MAX_DOWNLOADS, Share, Shares};
pub use tenants::{Tenant, Tenants};
pub use tokens::{Token, Tokens};
pub use totp::{code as totp_code, new_secret as new_totp_secret, uri as totp_uri};
pub use users::{MIN_PASSWORD, Role, User, Users, hash_password};
pub use web::{Acme, LETS_ENCRYPT, Limits, TenantOptions, Tls, Web, WebOptions};
use web::{WebState, Who};

use apeiron::json::{self, JsonJob};
use apeiron::{Error, ErrorKind, ListRequest, Repository};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as UrlPath, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;

/// The pages, compiled into the program (DESKTOP.md §1).
const PAGES: &[(&str, &str, &str)] = &[
    (
        "/",
        "text/html; charset=utf-8",
        include_str!("../web/index.html"),
    ),
    (
        "/app.js",
        "text/javascript; charset=utf-8",
        include_str!("../web/app.js"),
    ),
    (
        "/i18n.js",
        "text/javascript; charset=utf-8",
        include_str!("../web/i18n.js"),
    ),
    (
        "/style.css",
        "text/css; charset=utf-8",
        include_str!("../web/style.css"),
    ),
];

/// The pages load nothing from elsewhere (DESKTOP.md §4).
const CSP: &str = "default-src 'self'; img-src 'self' data:; style-src 'self'; \
                   script-src 'self'; frame-ancestors 'none'; base-uri 'none'";

/// Who may call the server and what they may reach.
enum Mode {
    Local {
        token: String,
        /// `127.0.0.1:<port>`, the only `Host` accepted.
        host: String,
    },
    Web(Box<WebState>),
}

/// A running job, with the user who started it in web mode.
struct JobEntry {
    owner: Option<String>,
    operation: String,
    job: Box<dyn JsonJob>,
}

type Jobs = HashMap<u64, JobEntry>;

struct App {
    mode: Mode,
    repo: Mutex<Option<Repository>>,
    jobs: Mutex<Jobs>,
    next_job: AtomicU64,
    /// Where the last repository opened is remembered.
    memory: Option<PathBuf>,
    /// The background service's jobs file and state, in local mode.
    schedule: Option<apeiron_daemon::Paths>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the server remembers between runs.
#[derive(Default, Serialize, Deserialize)]
struct Memory {
    last: Option<PathBuf>,
}

impl App {
    fn remembered(&self) -> Memory {
        self.memory
            .as_ref()
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn remember(&self, path: &Path) {
        if let Some(file) = &self.memory {
            let memory = Memory {
                last: Some(path.to_path_buf()),
            };
            // Forgetting the last repository is not worth failing for.
            if let (Some(dir), Ok(data)) = (file.parent(), serde_json::to_vec(&memory)) {
                let _ = fs::create_dir_all(dir).and_then(|()| fs::write(file, data));
            }
        }
    }

    fn repo(&self) -> Result<Repository, Error> {
        lock(&self.repo)
            .clone()
            .ok_or_else(|| Error::new(ErrorKind::NotFound, "no repository is open; open one first"))
    }
}

/// An error as JSON with an HTTP status (DESKTOP.md §3).
struct Failure(StatusCode, Value);

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        let status = match e.kind {
            ErrorKind::InvalidInput | ErrorKind::Ambiguous | ErrorKind::Unsupported => {
                StatusCode::BAD_REQUEST
            }
            ErrorKind::NotFound => StatusCode::NOT_FOUND,
            ErrorKind::Conflict | ErrorKind::AlreadyExists | ErrorKind::Locked => {
                StatusCode::CONFLICT
            }
            ErrorKind::Key => StatusCode::UNAUTHORIZED,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Failure(status, serde_json::to_value(&e).unwrap_or(Value::Null))
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, axum::Json(self.1)).into_response()
    }
}

type Answer = Result<axum::Json<Value>, Failure>;

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidInput, message)
}

fn body(bytes: &Bytes) -> Result<Value, Error> {
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(bytes).map_err(|e| invalid(format!("request: {e}")))
}

/// Runs blocking work of the API off the server's threads.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| Err(Error::new(ErrorKind::Internal, e.to_string())))
}

fn refused(status: StatusCode, message: &str) -> Response {
    Failure(
        status,
        json!({"code": 4, "kind": "invalid_input", "message": message}),
    )
    .into_response()
}

/// Refuses requests from elsewhere than the pages (DESKTOP.md §4, WEB.md §5).
async fn guard(State(app): State<Arc<App>>, mut request: Request, next: Next) -> Response {
    let headers = request.headers();
    let header = |name| headers.get(name).and_then(|v| v.to_str().ok());
    let api = request.uri().path().starts_with("/api/");
    match &app.mode {
        Mode::Local { token, host } => {
            let origin = format!("http://{host}");
            if header(header::HOST) != Some(host)
                || header(header::ORIGIN).is_some_and(|o| o != origin)
            {
                return refused(StatusCode::FORBIDDEN, "request from another site");
            }
            if api && header(header::AUTHORIZATION) != Some(&format!("Bearer {token}")) {
                return refused(
                    StatusCode::UNAUTHORIZED,
                    "missing or wrong token; open the interface again",
                );
            }
        }
        Mode::Web(web) => {
            if let Some(origin) = header(header::ORIGIN) {
                let host = origin
                    .strip_prefix("https://")
                    .or_else(|| origin.strip_prefix("http://"));
                if host.is_none() || host != header(header::HOST) {
                    return refused(StatusCode::FORBIDDEN, "request from another site");
                }
            }
            // A share link is used without signing in (SHARE.md §4).
            let open = matches!(
                request.uri().path(),
                "/api/session"
                    | "/api/login"
                    | "/api/oidc/start"
                    | "/api/oidc/callback"
                    | "/api/saml/start"
                    | "/api/saml/acs"
                    | "/api/saml/slo"
                    | "/api/saml/metadata"
                    | "/api/health"
            ) || request.uri().path().starts_with("/api/shared/");
            // A program shows a token instead of a session (API.md §2.1).
            let bearer = header(header::AUTHORIZATION).and_then(|v| v.strip_prefix("Bearer "));
            let found = match bearer {
                Some(secret) => match web.token_user(secret) {
                    Some((user, name)) => Some((user, Some(name))),
                    None => {
                        return refused(StatusCode::UNAUTHORIZED, "unknown or removed token");
                    }
                },
                None => web.current(headers).map(|user| (user, None)),
            };
            match found {
                Some((user, token)) => {
                    let from = match (peer(&request), token) {
                        (Some(peer), Some(token)) => Some(format!("{peer} token {token}")),
                        (None, Some(token)) => Some(format!("token {token}")),
                        (peer, None) => peer,
                    };
                    request.extensions_mut().insert(Who {
                        user: Arc::new(user),
                        from,
                    });
                }
                None if api && !open => {
                    return Failure(
                        StatusCode::UNAUTHORIZED,
                        json!({"code": 4, "kind": "invalid_input", "message": "sign in first", "sign_in": true}),
                    )
                    .into_response();
                }
                None => {}
            }
        }
    }
    let mut response = next.run(request).await;
    let h = response.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    // A share link in the address must not leave with a request elsewhere.
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    response
}

/// The address of the connection, as `address:port`.
fn peer(request: &Request) -> Option<String> {
    request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.to_string())
}

async fn page(request: Request) -> Response {
    // A share link shows the same pages (SHARE.md §4).
    let path = match request.uri().path() {
        p if p.starts_with("/s/") => "/",
        p => p,
    };
    match PAGES.iter().find(|(p, ..)| *p == path) {
        Some((_, kind, text)) => ([(header::CONTENT_TYPE, *kind)], *text).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
struct Open {
    path: PathBuf,
    #[serde(default)]
    password: Option<String>,
}

fn not_in_web(app: &App, what: &str) -> Result<(), Error> {
    match app.mode {
        Mode::Local { .. } => Ok(()),
        Mode::Web(_) => Err(Error::new(
            ErrorKind::Unsupported,
            format!("{what} is not available in the web interface"),
        )),
    }
}

async fn open(State(app): State<Arc<App>>, bytes: Bytes) -> Answer {
    not_in_web(&app, "opening another repository")?;
    let r: Open = serde_json::from_value(body(&bytes)?).map_err(|e| invalid(e.to_string()))?;
    let path = r.path.clone();
    let repo = blocking(move || match &r.password {
        Some(p) if !p.is_empty() => Repository::unlock(&r.path, p),
        _ => Repository::open(&r.path),
    })
    .await?;
    let info = repo.info();
    *lock(&app.repo) = Some(repo);
    app.remember(&path);
    Ok(axum::Json(
        serde_json::to_value(info).unwrap_or(Value::Null),
    ))
}

async fn init(State(app): State<Arc<App>>, bytes: Bytes) -> Answer {
    not_in_web(&app, "creating a repository")?;
    let r: Open = serde_json::from_value(body(&bytes)?).map_err(|e| invalid(e.to_string()))?;
    let path = r.path.clone();
    let (repo, recovery_key) = blocking(move || match &r.password {
        Some(p) if !p.is_empty() => {
            Repository::init_encrypted(&r.path, p).map(|(repo, key)| (repo, Some(key)))
        }
        _ => Repository::init(&r.path).map(|repo| (repo, None)),
    })
    .await?;
    let info = repo.info();
    *lock(&app.repo) = Some(repo);
    app.remember(&path);
    Ok(axum::Json(
        json!({"info": info, "recovery_key": recovery_key}),
    ))
}

#[derive(Deserialize)]
struct ScheduleText {
    text: String,
}

/// The background service's jobs file, its jobs and their last and next
/// runs (DESKTOP.md §3); an invalid file comes with its error.
fn schedule_view(paths: &apeiron_daemon::Paths) -> Result<Value, Error> {
    let text = match fs::read_to_string(&paths.jobs) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(Error::new(ErrorKind::Io, e.to_string())),
    };
    let (jobs, error) = match apeiron_daemon::status(paths) {
        Ok(jobs) => (jobs, None),
        Err(e) => (Vec::new(), Some(e.to_string())),
    };
    Ok(json!({
        "file": paths.jobs, "text": text, "jobs": jobs, "error": error,
        "tenant": paths.scope.is_some(),
    }))
}

/// The jobs of the background service: the user's in local mode, and in
/// web mode a tenant's, for its `admin` (DAEMON.md §3.1).
fn schedule_paths(app: &App, who: Option<&Who>) -> Result<apeiron_daemon::Paths, Error> {
    if let Mode::Web(_) = app.mode
        && who.is_none_or(|w| w.user.role != users::Role::Admin)
    {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "only an admin edits the background service's jobs",
        ));
    }
    app.schedule.clone().ok_or_else(|| {
        Error::new(
            ErrorKind::Unsupported,
            "the background service's folders are not known",
        )
    })
}

async fn schedule(State(app): State<Arc<App>>, who_: Option<Extension<Who>>) -> Answer {
    let who = who(&app, who_)?;
    let paths = schedule_paths(&app, who.as_ref())?;
    Ok(axum::Json(blocking(move || schedule_view(&paths)).await?))
}

/// Saves a new jobs file once it is valid; the running service reads it
/// again within a minute (DAEMON.md §3).
async fn schedule_save(
    State(app): State<Arc<App>>,
    who_: Option<Extension<Who>>,
    bytes: Bytes,
) -> Answer {
    let who = who(&app, who_)?;
    let paths = schedule_paths(&app, who.as_ref())?;
    let r: ScheduleText =
        serde_json::from_value(body(&bytes)?).map_err(|e| invalid(e.to_string()))?;
    let view = blocking(move || {
        let saved = apeiron_daemon::save_scoped(&paths.jobs, &r.text, paths.scope.as_ref())
            .map(|jobs| jobs.into_iter().map(|j| j.name).collect::<Vec<_>>())
            .map_err(|e| match e {
                apeiron_daemon::Error::Jobs { .. } => invalid(e.to_string()),
                e => Error::new(ErrorKind::Io, e.to_string()),
            });
        if let (Mode::Web(web), Some(who)) = (&app.mode, &who) {
            web.audit.record(
                &who.actor(),
                "schedule_save",
                json!({ "jobs": saved.as_ref().ok() }),
                &outcome(saved.as_ref().map(drop)),
            )?;
        }
        saved?;
        schedule_view(&paths)
    })
    .await?;
    Ok(axum::Json(view))
}

async fn state(State(app): State<Arc<App>>) -> Answer {
    let open = lock(&app.repo).as_ref().map(Repository::info);
    Ok(axum::Json(
        json!({"open": open, "last": app.remembered().last}),
    ))
}

/// The signed-in user in web mode, `None` in local mode.
fn who(app: &App, who: Option<Extension<Who>>) -> Result<Option<Who>, Error> {
    match (&app.mode, who) {
        (Mode::Local { .. }, _) => Ok(None),
        (Mode::Web(_), Some(Extension(who))) => Ok(Some(who)),
        (Mode::Web(_), None) => Err(invalid("sign in first")),
    }
}

/// Runs `f` with the repository and, in web mode, the request after the
/// user's checks (USERS.md §4), recorded in the audit log (AUDIT.md §1): a
/// short operation once it has run, so no result leaves unrecorded, and a
/// long one before it starts.
async fn checked<T: Send + 'static>(
    app: &Arc<App>,
    who: Option<Who>,
    long: bool,
    operation: String,
    request: Value,
    f: impl FnOnce(&Repository, &str, Value) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let repo = app.repo()?;
    let app = app.clone();
    blocking(move || {
        let (Mode::Web(web), Some(who)) = (&app.mode, &who) else {
            return f(&repo, &operation, request);
        };
        let event = format!("{}:{operation}", if long { "start" } else { "call" });
        let checked = web.check(&repo, &who.user, long, &operation, request.clone());
        let mut detail = checked.as_ref().map_or(request, Value::clone);
        // A new password of the repository is never written down.
        if let Some(password) = detail.get_mut("password") {
            *password = Value::Null;
        }
        let checked = match checked {
            Err(e) => {
                web.audit
                    .record(&who.actor(), &event, detail, &outcome(Err(&e)))?;
                return Err(e);
            }
            Ok(checked) => checked,
        };
        if long {
            web.audit.record(&who.actor(), &event, detail, "ok")?;
            let result = f(&repo, &operation, checked);
            if let Err(e) = &result {
                web.audit
                    .record(&who.actor(), &event, Value::Null, &outcome(Err(e)))?;
            }
            result
        } else {
            let result = f(&repo, &operation, checked);
            web.audit.record(
                &who.actor(),
                &event,
                detail,
                &outcome(result.as_ref().map(|_| ())),
            )?;
            result
        }
    })
    .await
}

/// `ok` or the kind of the error, for the audit log.
fn outcome(result: Result<(), &Error>) -> String {
    match result {
        Ok(()) => "ok".to_owned(),
        Err(e) => serde_json::to_value(e.kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "error".to_owned()),
    }
}

async fn call(
    State(app): State<Arc<App>>,
    UrlPath(operation): UrlPath<String>,
    who_: Option<Extension<Who>>,
    headers: axum::http::HeaderMap,
    bytes: Bytes,
) -> Answer {
    let request = body(&bytes)?;
    let who = who(&app, who_)?;
    let begun = std::time::SystemTime::now();
    // A caller that traces itself puts the operation in its trace.
    let traceparent = headers
        .get("traceparent")
        .and_then(|v| v.to_str().ok())
        .and_then(apeiron_daemon::otel::Context::from_traceparent);
    let result = checked(
        &app,
        who.clone(),
        false,
        operation.clone(),
        request,
        json::call,
    )
    .await;
    if apeiron_daemon::otel::enabled() {
        let mut attributes = vec![("apeiron.operation".to_owned(), operation.clone().into())];
        if let Some(who) = &who {
            attributes.push(("enduser.id".to_owned(), who.user.name.clone().into()));
        }
        apeiron_daemon::otel::record(apeiron_daemon::otel::Span {
            name: operation.clone(),
            start: begun,
            end: std::time::SystemTime::now(),
            error: result.as_ref().err().map(|e| e.message.clone()),
            attributes,
            parent: traceparent,
            id: None,
        });
    }
    let result = result?;
    Ok(axum::Json(match (&app.mode, &who) {
        (Mode::Web(web), Some(who)) => web.filter(&who.user, &operation, result),
        _ => result,
    }))
}

async fn start(
    State(app): State<Arc<App>>,
    UrlPath(operation): UrlPath<String>,
    who_: Option<Extension<Who>>,
    bytes: Bytes,
) -> Answer {
    let request = body(&bytes)?;
    let who = who(&app, who_)?;
    if let (Mode::Web(web), Some(who)) = (&app.mode, &who)
        && let Some(max) = web.limits().max_jobs
    {
        let running = lock(&app.jobs)
            .values_mut()
            .map(|entry| !entry.job.is_finished())
            .filter(|running| *running)
            .count();
        if running >= max as usize {
            let e = Error::new(
                ErrorKind::Locked,
                format!(
                    "{running} jobs run, the most this server takes at once; wait for one to end"
                ),
            );
            web.audit.record(
                &who.actor(),
                &format!("start:{operation}"),
                request,
                &outcome(Err(&e)),
            )?;
            return Err(e.into());
        }
    }
    let owner = who.as_ref().map(|w| w.user.name.clone());
    let job = checked(&app, who, true, operation.clone(), request, json::start).await?;
    let id = app.next_job.fetch_add(1, Ordering::Relaxed);
    lock(&app.jobs).insert(
        id,
        JobEntry {
            owner,
            operation,
            job,
        },
    );
    Ok(axum::Json(json!({ "job": id })))
}

/// A job of the user, or of anyone in local mode.
fn own_job<'a>(jobs: &'a mut Jobs, id: u64, who: Option<&Who>) -> Result<&'a mut JobEntry, Error> {
    match jobs.get_mut(&id) {
        Some(entry) if entry.owner.as_deref() == who.map(|w| w.user.name.as_str()) => Ok(entry),
        _ => Err(Error::new(ErrorKind::NotFound, format!("job {id}"))),
    }
}

async fn job(
    State(app): State<Arc<App>>,
    UrlPath(id): UrlPath<u64>,
    who_: Option<Extension<Who>>,
) -> Answer {
    let who = who(&app, who_)?;
    let mut jobs = lock(&app.jobs);
    let entry = own_job(&mut jobs, id, who.as_ref())?;
    let progress = entry.job.progress();
    let answer = match entry.job.wait(Some(Duration::ZERO)) {
        None => json!({"progress": progress, "done": false}),
        Some(result) => {
            if let (Mode::Web(web), Some(who)) = (&app.mode, &who) {
                // An unrecorded result stays with the job, to be fetched again.
                let recorded = web.audit.record(
                    &who.actor(),
                    &format!("done:{}", entry.operation),
                    json!({ "job": id }),
                    &outcome(result.as_ref().map(|_| ())),
                );
                if let Err(e) = recorded {
                    return Err(e.into());
                }
            }
            if let (Mode::Web(web), "backup", Ok(_)) =
                (&app.mode, entry.operation.as_str(), &result)
            {
                web.replicate_now();
            }
            jobs.remove(&id);
            match result {
                Ok(result) => json!({"progress": progress, "done": true, "result": result}),
                Err(e) => json!({"progress": progress, "done": true, "error": e}),
            }
        }
    };
    Ok(axum::Json(answer))
}

async fn cancel(
    State(app): State<Arc<App>>,
    UrlPath(id): UrlPath<u64>,
    who_: Option<Extension<Who>>,
) -> Answer {
    let who = who(&app, who_)?;
    let mut jobs = lock(&app.jobs);
    let entry = own_job(&mut jobs, id, who.as_ref())?;
    if let (Mode::Web(web), Some(who)) = (&app.mode, &who) {
        web.audit
            .record(&who.actor(), "cancel", json!({ "job": id }), "ok")?;
    }
    entry.job.cancel();
    Ok(axum::Json(json!({})))
}

#[derive(Deserialize)]
struct AuditQuery {
    #[serde(default = "default_audit_limit")]
    limit: usize,
}

fn default_audit_limit() -> usize {
    200
}

/// The newest events of the audit log, newest first, for an `admin`
/// (AUDIT.md §4).
async fn audit(
    State(app): State<Arc<App>>,
    who_: Option<Extension<Who>>,
    Query(q): Query<AuditQuery>,
) -> Answer {
    let who = who(&app, who_)?;
    let events = blocking(move || match (&app.mode, &who) {
        (Mode::Web(web), Some(who)) if who.user.role == Role::Admin => {
            let mut events = web.audit.read(q.limit.min(1000), None)?;
            events.reverse();
            Ok(events)
        }
        _ => Err(Error::new(
            ErrorKind::Unsupported,
            "only an admin of the web interface reads the audit log",
        )),
    })
    .await?;
    Ok(axum::Json(
        serde_json::to_value(events).unwrap_or(Value::Null),
    ))
}

#[derive(Deserialize)]
struct FolderQuery {
    #[serde(default)]
    path: Option<PathBuf>,
}

/// The folders inside a folder, for choosing one (DESKTOP.md §3); in web
/// mode only inside the allowed folders (WEB.md §4).
async fn folders(
    State(app): State<Arc<App>>,
    who_: Option<Extension<Who>>,
    Query(q): Query<FolderQuery>,
) -> Answer {
    let who = who(&app, who_)?;
    let answer = blocking(move || {
        let roots = match (&app.mode, &who) {
            (Mode::Web(web), Some(who)) => Some(web.folders(&who.user)),
            _ => None,
        };
        let path = match (q.path.filter(|p| !p.as_os_str().is_empty()), &roots) {
            (Some(p), None) => p,
            (Some(p), Some(roots)) => web::inside(roots, &p)?,
            (None, Some(roots)) => roots
                .first()
                .cloned()
                .ok_or_else(|| invalid("you have no folders of this server"))?,
            (None, None) => dirs::home_dir().ok_or_else(|| invalid("no home folder"))?,
        };
        let parent = match &roots {
            Some(roots) if roots.contains(&path) => None,
            _ => path.parent().map(Path::to_path_buf),
        };
        let entries = fs::read_dir(&path).map_err(|e| {
            let kind = if e.kind() == io::ErrorKind::NotFound {
                ErrorKind::NotFound
            } else {
                ErrorKind::Io
            };
            Error::new(kind, format!("{}: {e}", path.display()))
        })?;
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| !n.starts_with('.'))
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        Ok(json!({
            "path": path,
            "parent": parent,
            "folders": names,
        }))
    })
    .await?;
    Ok(axum::Json(answer))
}

/// What a server is started with.
#[derive(Default)]
pub struct Options {
    /// A repository open from the start.
    pub repo: Option<Repository>,
    /// Where the last repository opened is remembered; `None` remembers
    /// nothing.
    pub memory: Option<PathBuf>,
    /// The background service's jobs file and state (DAEMON.md §3, §6);
    /// `None` hides them.
    pub schedule: Option<apeiron_daemon::Paths>,
}

impl Options {
    /// Remembers the last repository in the user's configuration folder.
    pub fn with_memory() -> Self {
        Options {
            repo: None,
            memory: dirs::config_dir().map(|d| d.join("apeiron").join("desktop.json")),
            schedule: apeiron_daemon::Paths::system().ok(),
        }
    }
}

async fn session(State(app): State<Arc<App>>, user: Option<Extension<Who>>) -> Answer {
    Ok(axum::Json(match (&app.mode, user) {
        (Mode::Local { .. }, _) => json!({"mode": "local", "signed_in": true}),
        (Mode::Web(web), None) => json!({
            "mode": "web",
            "signed_in": false,
            "oidc": web.oidc_config().is_some() || web.saml_config().is_some(),
            "provider": match (web.oidc_config(), web.saml_config()) {
                (_, Some(_)) => Some("saml"),
                (Some(_), None) => Some("oidc"),
                (None, None) => None,
            },
        }),
        (Mode::Web(web), Some(Extension(who))) => json!({
            "mode": "web",
            "signed_in": true,
            "user": {"name": who.user.name, "role": who.user.role},
            "operator": who.user.role == users::Role::Admin
                && web.registry().is_some_and(|r| r.manage.is_some()),
            "schedule": who.user.role == users::Role::Admin && app.schedule.is_some(),
        }),
    }))
}

async fn login(State(app): State<Arc<App>>, request: Request) -> Response {
    let from = peer(&request);
    let bytes = match axum::body::to_bytes(request.into_body(), 1 << 16).await {
        Ok(bytes) => bytes,
        Err(e) => return Failure::from(invalid(format!("request: {e}"))).into_response(),
    };
    match &app.mode {
        Mode::Local { .. } => Failure::from(Error::new(
            ErrorKind::Unsupported,
            "the local interface needs no sign-in",
        ))
        .into_response(),
        Mode::Web(web) => web.login(bytes, from).await,
    }
}

async fn logout(State(app): State<Arc<App>>, request: Request) -> Response {
    match &app.mode {
        Mode::Local { .. } => axum::Json(json!({})).into_response(),
        Mode::Web(web) => {
            let who = request.extensions().get::<Who>().cloned();
            web.logout(request.headers(), who.as_ref()).await
        }
    }
}

/// The web state and the signed-in user; sharing is only for the web
/// interface (SHARE.md §5).
fn web_user(app: &App, who: Option<Extension<Who>>) -> Result<(&WebState, Who), Error> {
    match (&app.mode, who) {
        (Mode::Web(web), Some(Extension(who))) => Ok((web, who)),
        (Mode::Web(_), None) => Err(invalid("sign in first")),
        (Mode::Local { .. }, _) => Err(Error::new(
            ErrorKind::Unsupported,
            "sharing is only for the web interface",
        )),
    }
}

#[derive(Deserialize)]
struct NewShare {
    #[serde(default)]
    snapshot: String,
    /// For a link that takes files: the ref they go into (SHARE.md §7).
    #[serde(default)]
    upload: Option<String>,
    #[serde(default)]
    path: String,
    #[serde(default = "default_days")]
    days: u32,
    /// Asked of whoever opens the link; none when absent or empty.
    #[serde(default)]
    password: Option<String>,
    /// Downloads after which the link ends; none for no limit.
    #[serde(default)]
    downloads: Option<u32>,
}

fn default_days() -> u32 {
    DEFAULT_DAYS
}

/// Makes a share link; its secret is in the answer only (SHARE.md §5).
async fn share_add(
    State(app): State<Arc<App>>,
    who_: Option<Extension<Who>>,
    bytes: Bytes,
) -> Answer {
    let r: NewShare = serde_json::from_value(body(&bytes)?).map_err(|e| invalid(e.to_string()))?;
    let repo = app.repo()?;
    let answer = blocking(move || {
        let (web, who) = web_user(&app, who_)?;
        let options = LinkOptions {
            days: r.days,
            password: r.password.clone(),
            downloads: r.downloads,
            upload: r.upload.clone(),
        };
        match web.share(&repo, &who.user, &r.snapshot, &r.path, &options) {
            Ok((share, secret)) => {
                let detail = json!({
                    "id": share.id,
                    "snapshot": share.snapshot,
                    "path": share.path,
                    "expires": share.expires,
                    "protected": share.protected,
                    "max_downloads": share.max_downloads,
                    "upload": share.upload,
                });
                // A link that cannot be recorded does not stay.
                if let Err(e) = web.audit.record(&who.actor(), "share_add", detail, "ok") {
                    let _ = web.shares.remove(&share.id, |_| true);
                    return Err(e);
                }
                // The standby gets the link with the next copy (REPLICATION.md §6.1).
                web.replicate_now();
                Ok(json!({"share": share.public(), "secret": secret}))
            }
            Err(e) => {
                let detail = json!({"snapshot": r.snapshot, "upload": r.upload, "path": r.path, "days": r.days});
                web.audit
                    .record(&who.actor(), "share_add", detail, &outcome(Err(&e)))?;
                Err(e)
            }
        }
    })
    .await?;
    Ok(axum::Json(answer))
}

/// The user's live links; an `admin` sees everyone's.
async fn share_list(State(app): State<Arc<App>>, who_: Option<Extension<Who>>) -> Answer {
    let shares = blocking(move || {
        let (web, who) = web_user(&app, who_)?;
        Ok(web
            .shares
            .list()?
            .into_iter()
            .filter(|s| who.user.role == Role::Admin || s.owner == who.user.name)
            .map(|s| s.public())
            .collect::<Vec<_>>())
    })
    .await?;
    Ok(axum::Json(
        serde_json::to_value(shares).unwrap_or(Value::Null),
    ))
}

/// Removes a link of the user; an `admin` may remove anyone's.
async fn share_remove(
    State(app): State<Arc<App>>,
    UrlPath(id): UrlPath<String>,
    who_: Option<Extension<Who>>,
) -> Answer {
    blocking(move || {
        let (web, who) = web_user(&app, who_)?;
        let user = &who.user;
        let removed = web
            .shares
            .remove(&id, |s| user.role == Role::Admin || s.owner == user.name);
        web.audit.record(
            &who.actor(),
            "share_remove",
            json!({ "id": id }),
            &outcome(removed.as_ref().map(|_| ())),
        )?;
        web.replicate_now();
        removed.map(|_| ())
    })
    .await?;
    Ok(axum::Json(json!({})))
}

#[derive(Deserialize)]
struct SharedQuery {
    #[serde(default)]
    path: String,
}

/// Runs `f` for a request through a share link, recorded with the link's
/// id and the path asked for, without a user (SHARE.md §6). A link with a
/// password needs the cookie its password gave (SHARE.md §2).
async fn through_link<T: Send + 'static>(
    app: Arc<App>,
    secret: String,
    unlocked: Option<String>,
    from: Option<Extension<ConnectInfo<SocketAddr>>>,
    event: &'static str,
    sub: String,
    f: impl FnOnce(&WebState, &Repository, &Share) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let actor = Actor {
        user: None,
        from: from.map(|c| c.0.0.to_string()),
    };
    blocking(move || {
        let Mode::Web(web) = &app.mode else {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "sharing is only for the web interface",
            ));
        };
        let repo = app.repo()?;
        let (share, result) = match web.shared(&repo, &secret) {
            Ok(share) if share.protected && unlocked != Some(share.unlock_token(&secret)) => (
                Some(share),
                Err(Error::new(ErrorKind::Key, "this link needs its password")),
            ),
            Ok(share) => {
                let result = f(web, &repo, &share);
                (Some(share), result)
            }
            Err(e) => (None, Err(e)),
        };
        let detail = json!({"id": share.map(|s| s.id), "path": sub});
        web.audit
            .record(&actor, event, detail, &outcome(result.as_ref().map(|_| ())))?;
        result
    })
    .await
}

/// What a share link shows at a path below it (SHARE.md §4).
async fn shared_list(
    State(app): State<Arc<App>>,
    UrlPath(secret): UrlPath<String>,
    from: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Query(q): Query<SharedQuery>,
) -> Answer {
    let sub = q.path.clone();
    let answer = through_link(
        app,
        secret,
        web::share_cookie(&headers),
        from,
        "shared:list",
        q.path,
        move |web, repo, share| web.shared_list(repo, share, &sub),
    )
    .await?;
    Ok(axum::Json(answer))
}

/// Gives a link's password; the answer sets the cookie that opens it.
async fn shared_unlock(
    State(app): State<Arc<App>>,
    UrlPath(secret): UrlPath<String>,
    from: Option<Extension<ConnectInfo<SocketAddr>>>,
    bytes: Bytes,
) -> Result<Response, Failure> {
    let Mode::Web(web) = &app.mode else {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "sharing is only for the web interface",
        )
        .into());
    };
    let actor = Actor {
        user: None,
        from: from.map(|c| c.0.0.to_string()),
    };
    let repo = app.repo()?;
    web.unlock_share(&repo, &secret, bytes, &actor).await
}

#[derive(Deserialize)]
struct UploadQuery {
    name: String,
}

/// Takes one file through an upload link, read as it arrives, into the
/// link's backup as a new version (SHARE.md §7).
async fn shared_upload(
    State(app): State<Arc<App>>,
    UrlPath(secret): UrlPath<String>,
    from: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Query(q): Query<UploadQuery>,
    body: axum::body::Body,
) -> Answer {
    let (sender, receiver) = tokio::sync::mpsc::channel::<io::Result<Bytes>>(4);
    tokio::spawn(async move {
        use futures_util::StreamExt as _;
        let mut stream = body.into_data_stream();
        while let Some(piece) = stream.next().await {
            let piece = piece.map_err(io::Error::other);
            if sender.send(piece).await.is_err() {
                break;
            }
        }
    });
    let mut reader = FromChannel {
        receiver,
        piece: Bytes::new(),
        total: 0,
    };
    let name = q.name.clone();
    let added = through_link(
        app.clone(),
        secret,
        web::share_cookie(&headers),
        from,
        "shared:upload",
        q.name,
        move |web, repo, share| web.shared_upload(repo, share, &name, &mut reader),
    )
    .await?;
    if let Mode::Web(web) = &app.mode {
        web.replicate_now();
    }
    Ok(axum::Json(json!({"path": added.path, "size": added.size})))
}

/// Reads a request body that arrives through a channel; refuses more than
/// [`shares::MAX_UPLOAD`] bytes.
struct FromChannel {
    receiver: tokio::sync::mpsc::Receiver<io::Result<Bytes>>,
    piece: Bytes,
    total: u64,
}

impl io::Read for FromChannel {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.piece.is_empty() {
            match self.receiver.blocking_recv() {
                None => return Ok(0),
                Some(piece) => self.piece = piece?,
            }
        }
        let n = buf.len().min(self.piece.len());
        buf[..n].copy_from_slice(&self.piece[..n]);
        self.piece = self.piece.slice(n..);
        self.total += n as u64;
        if self.total > shares::MAX_UPLOAD {
            return Err(io::Error::other("the file is larger than 1 GiB"));
        }
        Ok(n)
    }
}

/// Writes into a channel, for a body read as it is written.
struct ToChannel(tokio::sync::mpsc::Sender<Result<Bytes, io::Error>>);

impl io::Write for ToChannel {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .blocking_send(Ok(Bytes::copy_from_slice(buf)))
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A file below a share link, sent as it is read (SHARE.md §4).
async fn shared_file(
    State(app): State<Arc<App>>,
    UrlPath(secret): UrlPath<String>,
    from: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Query(q): Query<SharedQuery>,
) -> Result<Response, Failure> {
    let sub = q.path.clone();
    let (repo, snapshot, path, size) = through_link(
        app,
        secret,
        web::share_cookie(&headers),
        from,
        "shared:read",
        q.path,
        move |web, repo, share| {
            let (path, size) = web.shared_file(repo, share, &sub)?;
            Ok((repo.clone(), share.snapshot, path, size))
        },
    )
    .await?;
    let name = path.rsplit('/').next().unwrap_or("file").to_owned();
    let request = ListRequest {
        snapshot: snapshot.to_string(),
        path: path.as_str().into(),
    };
    let body = download(move |out| repo.read_file(&request, out).map(drop));
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_LENGTH, size.to_string()),
            (header::CONTENT_DISPOSITION, attachment(&name)),
        ],
        body,
    )
        .into_response())
}

/// A body written by `write` on a thread of its own as it is read; an error
/// after the first bytes can only cut the download short.
fn download(
    write: impl FnOnce(&mut dyn io::Write) -> Result<(), Error> + Send + 'static,
) -> axum::body::Body {
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    tokio::task::spawn_blocking(move || {
        let mut out = io::BufWriter::with_capacity(1 << 18, ToChannel(tx.clone()));
        let result = write(&mut out).and_then(|()| {
            io::Write::flush(&mut out).map_err(|e| Error::new(ErrorKind::Io, e.to_string()))
        });
        if let Err(e) = result {
            let _ = tx.blocking_send(Err(io::Error::other(e.message)));
        }
    });
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    axum::body::Body::from_stream(stream)
}

fn attachment(name: &str) -> String {
    format!("attachment; filename*=UTF-8''{}", percent(name))
}

/// A folder below a share link as one zip archive, sent as it is made
/// (SHARE.md §4).
async fn shared_zip(
    State(app): State<Arc<App>>,
    UrlPath(secret): UrlPath<String>,
    from: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Query(q): Query<SharedQuery>,
) -> Result<Response, Failure> {
    let sub = q.path.clone();
    let (repo, snapshot, path) = through_link(
        app,
        secret,
        web::share_cookie(&headers),
        from,
        "shared:read",
        q.path,
        move |web, repo, share| {
            let path = web.shared_folder(repo, share, &sub)?;
            Ok((repo.clone(), share.snapshot, path))
        },
    )
    .await?;
    let name = match path.rsplit('/').next() {
        Some(last) if !last.is_empty() => format!("{last}.zip"),
        _ => format!("{}.zip", &snapshot.to_string()[..12]),
    };
    let request = ListRequest {
        snapshot: snapshot.to_string(),
        path: path.as_str().into(),
    };
    let body = download(move |out| repo.export_zip_to(&request, out).map(drop));
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip".to_owned()),
            (header::CONTENT_DISPOSITION, attachment(&name)),
        ],
        body,
    )
        .into_response())
}

/// `text` with every byte but letters, digits and `-._~` as `%XX`.
fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Sends the browser to the identity provider (IDENTITY.md §3).
async fn oidc_start(
    State(app): State<Arc<App>>,
    from: Option<Extension<ConnectInfo<SocketAddr>>>,
) -> Response {
    let from = from.map(|c| c.0.0.to_string());
    match &app.mode {
        Mode::Web(web) => web.oidc_start(from).await,
        Mode::Local { .. } => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Where the identity provider sends the browser back.
async fn oidc_callback(
    State(app): State<Arc<App>>,
    Query(query): Query<HashMap<String, String>>,
    from: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: axum::http::HeaderMap,
) -> Response {
    let from = from.map(|c| c.0.0.to_string());
    match &app.mode {
        Mode::Web(web) => web.oidc_callback(&headers, &query, from).await,
        Mode::Local { .. } => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Sends the browser to the SAML identity provider (IDENTITY.md §6).
async fn saml_start(
    State(app): State<Arc<App>>,
    from: Option<Extension<ConnectInfo<SocketAddr>>>,
) -> Response {
    let from = from.map(|c| c.0.0.to_string());
    match &app.mode {
        Mode::Web(web) => web.saml_start(from),
        Mode::Local { .. } => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Where the SAML provider sends logout requests and answers.
async fn saml_slo(
    State(app): State<Arc<App>>,
    from: Option<Extension<ConnectInfo<SocketAddr>>>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
) -> Response {
    let from = from.map(|c| c.0.0.to_string());
    match &app.mode {
        Mode::Web(web) => web.saml_slo(query.as_deref().unwrap_or(""), from),
        Mode::Local { .. } => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Where the SAML provider posts its response.
async fn saml_acs(
    State(app): State<Arc<App>>,
    from: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: axum::http::HeaderMap,
    bytes: Bytes,
) -> Response {
    let from = from.map(|c| c.0.0.to_string());
    let form: Vec<(String, String)> = url::form_urlencoded::parse(&bytes)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    match &app.mode {
        Mode::Web(web) => web.saml_acs(&headers, form, from),
        Mode::Local { .. } => StatusCode::NOT_FOUND.into_response(),
    }
}

/// This server's SAML metadata, for the identity provider.
async fn saml_metadata(State(app): State<Arc<App>>) -> Response {
    let config = match &app.mode {
        Mode::Web(web) => web.saml_config(),
        Mode::Local { .. } => None,
    };
    match config.map(|c| c.metadata()) {
        Some(Ok(xml)) => (
            [(header::CONTENT_TYPE, "application/samlmetadata+xml")],
            xml,
        )
            .into_response(),
        Some(Err(e)) => Failure::from(e).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// For a load balancer or a monitor: whether the repository can be read
/// and whether this is a standby, without signing in (REPLICATION.md §5).
/// Metrics for Prometheus, for an `admin` of a web server (WEB.md §4):
/// the scheduled jobs (DAEMON.md §7) and the newest snapshot of each ref.
async fn metrics(State(app): State<Arc<App>>, who: Option<Extension<Who>>) -> Response {
    let Mode::Web(web) = &app.mode else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match who {
        Some(Extension(who)) if who.user.role == Role::Admin => {}
        Some(_) => return (StatusCode::FORBIDDEN, "only an admin reads metrics\n").into_response(),
        None => return (StatusCode::UNAUTHORIZED, "sign in first\n").into_response(),
    }
    let standby = web.standby();
    let app = app.clone();
    let text = blocking(move || {
        let mut m = match &app.schedule {
            Some(paths) => apeiron_daemon::job_metrics(paths)
                .map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?,
            None => apeiron_daemon::Metrics::default(),
        };
        m.gauge(
            "apeiron_server_standby",
            "1 on a standby server, 0 on a primary.",
            [(vec![], if standby { 1.0 } else { 0.0 })],
        );
        let repo = app.repo()?;
        // Refs under `apeiron/` belong to Apeiron itself, not to backups.
        let refs: Vec<_> = repo
            .refs()?
            .into_iter()
            .filter(|r| !r.name.starts_with("apeiron/"))
            .collect();
        m.gauge(
            "apeiron_refs",
            "Refs of the repository, without those of Apeiron itself.",
            [(vec![], refs.len() as f64)],
        );
        let mut times = Vec::new();
        for r in refs {
            let page = repo.log(&apeiron::LogRequest {
                start: r.name.clone(),
                limit: 1,
                grep: None,
            })?;
            if let Some(newest) = page.snapshots.first() {
                let t = newest.time.seconds as f64 + f64::from(newest.time.nanos) / 1e9;
                times.push((vec![("ref", r.name)], t));
            }
        }
        m.gauge(
            "apeiron_ref_snapshot_timestamp_seconds",
            "The time of the snapshot each ref points to.",
            times,
        );
        Ok(m.into_text())
    })
    .await;
    match text {
        Ok(text) => ([(header::CONTENT_TYPE, apeiron_daemon::CONTENT_TYPE)], text).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, format!("{e}\n")).into_response(),
    }
}

async fn health(State(app): State<Arc<App>>) -> Response {
    let standby = match &app.mode {
        Mode::Web(web) => web.standby(),
        Mode::Local { .. } => false,
    };
    let role = if standby { "standby" } else { "primary" };
    let app = app.clone();
    match blocking(move || app.repo()?.refs()).await {
        Ok(_) => axum::Json(json!({"ok": true, "role": role})).into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(json!({"ok": false, "role": role})),
        )
            .into_response(),
    }
}

fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/session", get(session))
        .route("/api/health", get(health))
        .route("/metrics", get(metrics))
        .route("/scim/v2/ServiceProviderConfig", get(scim::config))
        .route("/scim/v2/Users", get(scim::list).post(scim::add))
        .route(
            "/scim/v2/Users/{id}",
            get(scim::get)
                .put(scim::put)
                .patch(scim::patch)
                .delete(scim::remove),
        )
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/oidc/start", get(oidc_start))
        .route("/api/oidc/callback", get(oidc_callback))
        .route("/api/saml/start", get(saml_start))
        .route("/api/saml/acs", post(saml_acs))
        .route("/api/saml/slo", get(saml_slo))
        .route("/api/saml/metadata", get(saml_metadata))
        .route("/api/state", get(state))
        .route("/api/open", post(open))
        .route("/api/init", post(init))
        .route("/api/call/{operation}", post(call))
        .route("/api/start/{operation}", post(start))
        .route("/api/jobs/{id}", get(job))
        .route("/api/jobs/{id}/cancel", post(cancel))
        .route("/api/folders", get(folders))
        .route("/api/schedule", get(schedule).post(schedule_save))
        .route("/api/audit", get(audit))
        .route("/api/users", get(accounts::list).post(accounts::add))
        .route("/api/users/{name}", post(accounts::change))
        .route("/api/users/{name}/remove", post(accounts::remove))
        .route("/api/tenants", get(operator::list).post(operator::add))
        .route("/api/tenants/{name}/limits", post(operator::limit))
        .route("/api/tenants/{name}/remove", post(operator::remove))
        .route("/api/shares", get(share_list).post(share_add))
        .route("/api/shares/{id}/remove", post(share_remove))
        .route("/api/shared/{secret}", get(shared_list))
        .route("/api/shared/{secret}/file", get(shared_file))
        .route("/api/shared/{secret}/zip", get(shared_zip))
        .route("/api/shared/{secret}/unlock", post(shared_unlock))
        .route("/api/shared/{secret}/upload", post(shared_upload))
        .route("/git/{prefix}/info/refs", get(git::info_refs))
        .route("/git/{prefix}/git-upload-pack", post(git::upload_pack))
        .route("/git/{prefix}/git-receive-pack", post(git::receive_pack))
        .fallback(page)
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

/// The host name a `Host` header names, without the port, lowercase.
fn host_name(host: &str) -> String {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    name.trim_end_matches('.').to_ascii_lowercase()
}

/// Sends each request to the site of the host its `Host` header names; no
/// site answers for other hosts (TENANTS.md §3).
fn by_host(registry: Arc<operator::Registry>) -> Router {
    Router::new().fallback(move |request: Request| {
        let registry = registry.clone();
        async move {
            let site = request
                .headers()
                .get(header::HOST)
                .and_then(|v| v.to_str().ok())
                .and_then(|h| registry.router(h));
            match site {
                Some(site) => match site.oneshot(request).await {
                    Ok(response) => response,
                    Err(never) => match never {},
                },
                None => refused(
                    StatusCode::MISDIRECTED_REQUEST,
                    "this server has no site at this address",
                ),
            }
        }
    })
}

/// A server running on a thread of its own.
struct Running {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Running {
    /// Serves `router` on `listener`, over TLS when `tls` is given.
    fn start(
        listener: TcpListener,
        router: Router,
        tls: Option<Arc<rustls::ServerConfig>>,
        background: Option<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>>,
    ) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_io()
            .enable_time()
            .thread_name("apeiron-server")
            .build()?;
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let listener = runtime.block_on(async { tokio::net::TcpListener::from_std(listener) })?;
        let thread = std::thread::Builder::new()
            .name("apeiron-server".to_owned())
            .spawn(move || {
                runtime.block_on(async move {
                    if let Some(work) = background {
                        tokio::spawn(work);
                    }
                    match tls {
                        None => {
                            let serve = axum::serve(
                                listener,
                                router.into_make_service_with_connect_info::<SocketAddr>(),
                            )
                            .with_graceful_shutdown(async {
                                let _ = stopped.await;
                            });
                            // The server ends only when stopped or when its socket fails.
                            let _ = serve.await;
                        }
                        Some(config) => {
                            tokio::select! {
                                () = serve_tls(listener, router, config) => {}
                                _ = stopped => {}
                            }
                        }
                    }
                });
            })?;
        Ok(Running {
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    fn wait(mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What a certificate service asks for when it tests a server (RFC 8737).
pub(crate) const ACME_ALPN: &[u8] = b"acme-tls/1";

/// How long a client may take to finish the TLS handshake.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// Accepts TLS connections and serves each on a task of its own.
async fn serve_tls(
    listener: tokio::net::TcpListener,
    router: Router,
    config: Arc<rustls::ServerConfig>,
) {
    let acceptor = tokio_rustls::TlsAcceptor::from(config);
    loop {
        let Ok((tcp, address)) = listener.accept().await else {
            // Running out of file handles passes; wait instead of spinning.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let acceptor = acceptor.clone();
        let service = hyper_util::service::TowerToHyperService::new(
            router.clone().layer(Extension(ConnectInfo(address))),
        );
        tokio::spawn(async move {
            let Ok(Ok(stream)) = tokio::time::timeout(HANDSHAKE, acceptor.accept(tcp)).await else {
                return;
            };
            // The handshake was the certificate service's test; it asks no more.
            if stream.get_ref().1.alpn_protocol() == Some(ACME_ALPN) {
                return;
            }
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), service)
                .await;
        });
    }
}

/// A running local server.
pub struct Local {
    url: String,
    running: Running,
}

impl Local {
    /// Starts a server on a free port of `127.0.0.1` with a new token, on a
    /// thread of its own.
    pub fn start(options: Options) -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        listener.set_nonblocking(true)?;
        let host = listener.local_addr()?.to_string();
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).map_err(|e| io::Error::other(e.to_string()))?;
        let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let url = format!("http://{host}/#token={token}");
        let app = Arc::new(App {
            mode: Mode::Local { token, host },
            repo: Mutex::new(options.repo),
            jobs: Mutex::new(HashMap::new()),
            next_job: AtomicU64::new(1),
            memory: options.memory,
            schedule: options.schedule,
        });
        let running = Running::start(listener, router(app), None, None)?;
        Ok(Local { url, running })
    }

    /// The address of the pages, with the token in the fragment.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Blocks until the server ends.
    pub fn wait(self) {
        self.running.wait();
    }
}

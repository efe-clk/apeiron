//! Web mode (WEB.md): one repository served to the network over TLS, to
//! signed-in users, with only the operations, backups and folders their
//! role and rights allow (USERS.md); or one for each tenant (TENANTS.md).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use apeiron::{EntryInfo, Error, ErrorKind, ListRequest, LogRequest, ObjectId, Repository};
use argon2::Argon2;
use argon2::password_hash::PasswordVerifier;
use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::audit::{Actor, Audit};
use crate::oidc::{Oidc, OidcConfig};
use crate::replicate::Replicator;
use crate::shares::{LinkOptions, Share, Shares, gone};
use crate::totp;
use crate::users::{Role, User, Users, hash_password};
use crate::{App, Failure, Mode, Running, blocking, body, invalid, lock};

const COOKIE: &str = "apeiron_session";
/// Kept once a link's password was given (SHARE.md §2).
const SHARE_COOKIE: &str = "apeiron_share";
/// A session ends after this long without a request (WEB.md §5).
const IDLE: Duration = Duration::from_secs(12 * 60 * 60);
/// A session ends after this long in any case.
const LIFETIME: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Wrong passwords in a row before sign-ins pause.
const TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_secs(60);

/// The operations the pages use (WEB.md §4).
const CALLS: &[&str] = &[
    "info",
    "resolve",
    "log",
    "list",
    "diff",
    "diff_text",
    "refs",
    "reflog",
    "retention",
    "add_retention",
    "holds",
    "add_hold",
    "lift_hold",
    "remotes",
    "add_remote",
    "remove_remote",
    "keys",
    "add_password",
    "add_recovery_key",
    "remove_key",
    "plugins",
    "plugin_add",
    "plugin_remove",
    "conflicts",
    "resolve_conflict",
    "reviews",
    "review",
    "open_review",
    "note_review",
    "merge_review",
];
const STARTS: &[&str] = &["backup", "restore", "verify", "search", "report", "sync"];
/// Operations only an `admin` may use: they reach the whole repository,
/// its keys and the server's disk and network (WEB.md §4).
const ADMIN_ONLY: &[&str] = &[
    "verify",
    "report",
    "retention",
    "add_retention",
    "holds",
    "add_hold",
    "lift_hold",
    "remotes",
    "add_remote",
    "remove_remote",
    "keys",
    "add_password",
    "add_recovery_key",
    "remove_key",
    "plugins",
    "plugin_add",
    "plugin_remove",
    "conflicts",
    "resolve_conflict",
    "sync",
];

/// A certificate chain and its private key, as PEM.
#[derive(Clone)]
pub struct Tls {
    pub cert_pem: Vec<u8>,
    pub key_pem: Vec<u8>,
    /// Gets the certificate from an ACME service instead; the two above are
    /// then empty (WEB.md §2.1).
    pub acme: Option<Acme>,
}

/// Where a certificate comes from automatically, such as Let's Encrypt.
#[derive(Clone, Debug)]
pub struct Acme {
    /// The names on the certificate; each must lead to this server.
    pub domains: Vec<String>,
    /// An e-mail address the service may write to about the certificate.
    pub contact: String,
    /// The service's directory address.
    pub directory: String,
    /// Certificates, PEM, of a private service; none trusts the public ones.
    pub ca_pem: Option<Vec<u8>>,
    /// Holds the certificate and the account key; made readable by its owner
    /// only.
    pub cache: PathBuf,
}

/// The directory address of Let's Encrypt.
pub const LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";

/// Background work a TLS configuration needs, such as renewing a certificate.
type Background = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

impl Acme {
    fn config(&self) -> Result<(Arc<rustls::ServerConfig>, Background), Error> {
        use futures_util::StreamExt;

        if self.domains.is_empty() {
            return Err(invalid("name at least one domain for the certificate"));
        }
        if self.contact.is_empty() || self.contact.contains(char::is_whitespace) {
            return Err(invalid(format!(
                "{:?} is not an e-mail address",
                self.contact
            )));
        }
        make_private_dir(&self.cache)
            .map_err(|e| Error::new(ErrorKind::Io, format!("{}: {e}", self.cache.display())))?;
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let domains = self.domains.clone();
        let acme = match &self.ca_pem {
            None => rustls_acme::AcmeConfig::new_with_provider(domains, provider.clone()),
            Some(pem) => {
                let mut roots = rustls::RootCertStore::empty();
                for certificate in CertificateDer::pem_slice_iter(pem) {
                    let certificate =
                        certificate.map_err(|e| invalid(format!("service certificate: {e}")))?;
                    roots
                        .add(certificate)
                        .map_err(|e| invalid(format!("service certificate: {e}")))?;
                }
                let client = rustls::ClientConfig::builder_with_provider(provider.clone())
                    .with_safe_default_protocol_versions()
                    .map_err(|e| invalid(format!("service certificate: {e}")))?
                    .with_root_certificates(roots)
                    .with_no_client_auth();
                rustls_acme::AcmeConfig::new_with_client_config(domains, Arc::new(client))
            }
        };
        let mut state = acme
            .contact_push(format!("mailto:{}", self.contact))
            .directory(&self.directory)
            .cache(rustls_acme::caches::DirCache::new(self.cache.clone()))
            .state();
        let mut config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| invalid(format!("certificate: {e}")))?
            .with_no_client_auth()
            .with_cert_resolver(state.resolver());
        config.alpn_protocols = vec![b"http/1.1".to_vec(), crate::ACME_ALPN.to_vec()];
        // Asks for the certificate, and for a new one before it ends.
        let background = Box::pin(async move {
            while let Some(event) = state.next().await {
                match event {
                    Ok(rustls_acme::EventOk::DeployedNewCert) => {
                        eprintln!("Certificate: a new one is in use");
                    }
                    Ok(_) => {}
                    Err(e) => eprintln!("warning: certificate: {e}"),
                }
            }
        });
        Ok((Arc::new(config), background))
    }
}

/// Makes a folder only its owner can enter, as what it holds is secret.
fn make_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

impl Tls {
    /// A certificate from an ACME service, such as Let's Encrypt.
    pub fn acme(acme: Acme) -> Tls {
        Tls {
            cert_pem: Vec::new(),
            key_pem: Vec::new(),
            acme: Some(acme),
        }
    }

    /// A new self-signed certificate for `names` (host names or addresses).
    pub fn self_signed(names: Vec<String>) -> Result<Tls, Error> {
        let made = rcgen::generate_simple_self_signed(names)
            .map_err(|e| Error::new(ErrorKind::Internal, format!("certificate: {e}")))?;
        Ok(Tls {
            cert_pem: made.cert.pem().into_bytes(),
            key_pem: made.signing_key.serialize_pem().into_bytes(),
            acme: None,
        })
    }

    /// The certificate kept in `dir` (`web-cert.pem`, `web-key.pem`), made
    /// for `names` the first time, and again when a name it was not made
    /// for is added, such as the host of a new tenant (WEB.md §2,
    /// TENANTS.md §3).
    pub fn kept_in(dir: &Path, names: Vec<String>) -> Result<Tls, Error> {
        let (cert, key) = (dir.join("web-cert.pem"), dir.join("web-key.pem"));
        // The names the kept certificate was made for, one per line.
        let made_for = dir.join("web-cert.names");
        let io_error = |path: &Path, e: io::Error| {
            Error::new(ErrorKind::Io, format!("{}: {e}", path.display()))
        };
        let listed = names.join("\n") + "\n";
        if cert.exists() && key.exists() {
            let covered = match fs::read_to_string(&made_for) {
                Ok(known) => names.iter().all(|n| known.lines().any(|k| k == n)),
                // Kept before the names were: taken to cover them.
                Err(_) => {
                    let _ = fs::write(&made_for, &listed);
                    true
                }
            };
            if covered {
                return Ok(Tls {
                    cert_pem: fs::read(&cert).map_err(|e| io_error(&cert, e))?,
                    key_pem: fs::read(&key).map_err(|e| io_error(&key, e))?,
                    acme: None,
                });
            }
        }
        let tls = Tls::self_signed(names)?;
        fs::create_dir_all(dir).map_err(|e| io_error(dir, e))?;
        write_private(&key, &tls.key_pem).map_err(|e| io_error(&key, e))?;
        fs::write(&cert, &tls.cert_pem).map_err(|e| io_error(&cert, e))?;
        fs::write(&made_for, &listed).map_err(|e| io_error(&made_for, e))?;
        Ok(tls)
    }

    /// The SHA-256 fingerprint of the first certificate, as browsers show
    /// it: uppercase hex pairs joined by colons.
    pub fn fingerprint(&self) -> Result<String, Error> {
        let cert =
            self.certificates()?.into_iter().next().ok_or_else(|| {
                Error::new(ErrorKind::InvalidInput, "no certificate in the PEM file")
            })?;
        let digest = Sha256::digest(cert.as_ref());
        Ok(digest
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":"))
    }

    fn certificates(&self) -> Result<Vec<CertificateDer<'static>>, Error> {
        CertificateDer::pem_slice_iter(&self.cert_pem)
            .collect::<Result<_, _>>()
            .map_err(|e| invalid(format!("certificate: {e}")))
    }

    fn config(&self) -> Result<(Arc<rustls::ServerConfig>, Option<Background>), Error> {
        if let Some(acme) = &self.acme {
            let (config, background) = acme.config()?;
            return Ok((config, Some(background)));
        }
        let key = PrivateKeyDer::from_pem_slice(&self.key_pem)
            .map_err(|e| invalid(format!("private key: {e}")))?;
        let certificates = self.certificates()?;
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .and_then(|b| b.with_no_client_auth().with_single_cert(certificates, key))
            .map_err(|e| invalid(format!("certificate: {e}")))?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok((Arc::new(config), None))
    }
}

/// Writes a file only its owner can read.
pub(crate) fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    io::Write::write_all(&mut options.open(path)?, data)
}

/// What a web server is started with (WEB.md §2, USERS.md).
pub struct WebOptions {
    /// The repository served.
    pub repo: Repository,
    pub listen: SocketAddr,
    /// `None` serves plain HTTP, for use behind a TLS proxy.
    pub tls: Option<Tls>,
    /// The users file, read again whenever it changes.
    pub users: PathBuf,
    /// The folders users may be given.
    pub folders: Vec<PathBuf>,
    /// Where every request is recorded (AUDIT.md).
    pub audit: Audit,
    /// The share links (SHARE.md).
    pub shares: Shares,
    /// Remotes every ref is pushed to after changes (REPLICATION.md §4).
    pub replicas: Vec<String>,
    /// Serves a standby copy: everything but backups (REPLICATION.md §5).
    pub standby: bool,
    /// Runs these scheduled jobs inside the server, and lets an `admin`
    /// edit them on the Schedule page (DAEMON.md §3.2). Their scope should
    /// be the served repository and `folders`.
    pub jobs: Option<apeiron_daemon::Paths>,
}

/// One tenant of a web server (TENANTS.md).
pub struct TenantOptions {
    pub name: String,
    /// The host name browsers reach the tenant at.
    pub host: String,
    pub repo: Repository,
    pub users: PathBuf,
    pub folders: Vec<PathBuf>,
    pub audit: Audit,
    pub shares: Shares,
    pub replicas: Vec<String>,
    pub standby: bool,
    pub limits: Limits,
    /// Its admins manage the tenants in the pages (TENANTS.md §4.1).
    pub operator: bool,
    /// Its background service's jobs, which its admins edit in the pages
    /// (DAEMON.md §3.1).
    pub jobs: Option<apeiron_daemon::Paths>,
}

/// What a tenant may use at most (TENANTS.md §2); `None` is no limit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    pub max_bytes: Option<u64>,
    pub max_jobs: Option<u32>,
    pub max_rate: Option<u64>,
}

/// A name for a user made from the identity `value`: the part before `@`,
/// in lowercase letters, digits, `-` and `_`, with `-2`, `-3` … when taken.
pub(crate) fn free_name(users: &Users, value: &str) -> String {
    let local = value
        .split('@')
        .next()
        .unwrap_or(value)
        .to_ascii_lowercase();
    let base: String = local
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '_' | '-' => c,
            _ => '-',
        })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(28)
        .collect();
    let base = if base.is_empty() {
        "user".to_owned()
    } else {
        base
    };
    let taken = |n: &str| users.users.iter().any(|u| u.name == n);
    if !taken(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|n| !taken(n))
        .unwrap_or(base)
}

/// The bytes of every file in `dir` and below it.
fn folder_size(dir: &Path) -> io::Result<u64> {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                total += entry.metadata()?.len();
            }
        }
    }
    Ok(total)
}

struct Session {
    user: String,
    /// The user's password hash and identity at sign-in; a change to
    /// either ends the session.
    stamp: String,
    made: Instant,
    used: Instant,
    /// The ID token of a sign-in through the identity provider.
    id_token: Option<String>,
    /// Who signed in through a SAML provider, to sign out there too.
    saml: Option<saml_rs::LogoutSubject>,
}

#[derive(Default)]
struct Attempts {
    wrong: u32,
    paused_until: Option<Instant>,
}

/// What a session of `user` stays valid with.
fn stamp(user: &User) -> String {
    format!(
        "{}\n{}\n{}",
        user.password,
        user.oidc.as_deref().unwrap_or(""),
        user.totp.as_deref().unwrap_or("")
    )
}

/// The cookie that ties a sign-in through the identity provider to the
/// browser that started it (IDENTITY.md §3).
const OIDC_COOKIE: &str = "apeiron_oidc";
/// Ties a SAML sign-in to the browser that started it.
const SAML_COOKIE: &str = "apeiron_saml";

/// The users file as last read.
struct Loaded {
    /// Its modification time and size; two writes close together can get
    /// the same time, on Windows in particular.
    modified: Option<(SystemTime, u64)>,
    users: Users,
}

/// The signed-in user of a request and the address of the connection.
#[derive(Clone)]
pub(crate) struct Who {
    pub(crate) user: Arc<User>,
    pub(crate) from: Option<String>,
}

impl Who {
    pub(crate) fn actor(&self) -> Actor {
        Actor {
            user: Some(self.user.name.clone()),
            from: self.from.clone(),
        }
    }
}

/// Ref heads whose reachable snapshots are kept, at most.
const KEPT_HEADS: usize = 256;

pub(crate) struct WebState {
    pub(crate) audit: Audit,
    pub(crate) shares: Shares,
    users_file: PathBuf,
    users: Mutex<Loaded>,
    /// Canonical `--folder` paths.
    roots: Vec<PathBuf>,
    sessions: Mutex<HashMap<String, Session>>,
    /// Held while a password is checked, so guesses go one at a time.
    attempts: tokio::sync::Mutex<Attempts>,
    /// The time step of the last authenticator code each user signed in
    /// with; a code is used once.
    used_codes: Mutex<HashMap<String, u64>>,
    /// The same for the passwords of share links.
    share_attempts: tokio::sync::Mutex<Attempts>,
    /// The snapshots reachable from a ref head, by head.
    reachable: Mutex<HashMap<ObjectId, Arc<HashSet<ObjectId>>>>,
    /// Checked when the name is unknown, so that takes as long as a wrong
    /// password.
    decoy: String,
    oidc: Oidc,
    saml: crate::saml::Saml,
    /// Pushes to the replicas, if there are any.
    replicator: Option<Replicator>,
    standby: bool,
    limits: Mutex<Limits>,
    /// The tenants being served, for an operator tenant (TENANTS.md §4.1).
    registry: std::sync::OnceLock<std::sync::Weak<crate::operator::Registry>>,
}

/// The cookie a link's password gave, if any.
pub(crate) fn share_cookie(headers: &HeaderMap) -> Option<String> {
    named_cookie(headers, SHARE_COOKIE).map(str::to_owned)
}

fn cookie_value(headers: &HeaderMap) -> Option<&str> {
    named_cookie(headers, COOKIE)
}

fn named_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(name)?.strip_prefix('='))
}

fn no_provider() -> Error {
    Error::new(
        ErrorKind::Unsupported,
        "no identity provider is set up; see `apeiron web oidc set`",
    )
}

/// The kind of an error as its JSON name, such as `key`.
fn kind_name(e: &Error) -> String {
    serde_json::to_value(e.kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "internal".to_owned())
}

/// A redirect to `to` that sets `cookies`.
fn redirect(to: &str, cookies: &[String]) -> Response {
    let mut response = (StatusCode::FOUND, [(header::LOCATION, to.to_owned())]).into_response();
    for cookie in cookies {
        if let Ok(v) = HeaderValue::from_str(cookie) {
            response.headers_mut().append(header::SET_COOKIE, v);
        }
    }
    response
}

pub(crate) fn random_hex() -> Result<String, Error> {
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|e| Error::new(ErrorKind::Internal, e.to_string()))?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

fn with_cookie(value: Value, cookie: &str) -> Response {
    let mut response = axum::Json(value).into_response();
    if let Ok(v) = HeaderValue::from_str(cookie) {
        response.headers_mut().insert(header::SET_COOKIE, v);
    }
    response
}

#[derive(Deserialize)]
struct Login {
    name: String,
    password: String,
    /// The code of the authenticator app, for users who have one.
    #[serde(default)]
    code: Option<String>,
}

/// The fields of a request that name a snapshot (USERS.md §4).
const SNAPSHOT_FIELDS: &[&str] = &["spec", "start", "snapshot", "from", "to"];

fn hidden() -> Error {
    Error::new(ErrorKind::NotFound, "no such snapshot among your backups")
}

impl WebState {
    /// Pushes to the replicas now, as after a backup.
    pub(crate) fn replicate_now(&self) {
        if let Some(r) = &self.replicator {
            r.nudge();
        }
    }

    /// The users file.
    pub(crate) fn users_path(&self) -> &Path {
        &self.users_file
    }

    /// The canonical `--folder` paths users may be given folders inside.
    pub(crate) fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Whether this server serves a standby copy (REPLICATION.md §5).
    pub(crate) fn standby(&self) -> bool {
        self.standby
    }

    /// The users file as it is now.
    fn users(&self) -> std::sync::MutexGuard<'_, Loaded> {
        let modified = fs::metadata(&self.users_file)
            .and_then(|m| Ok((m.modified()?, m.len())))
            .ok();
        let mut loaded = lock(&self.users);
        if modified != loaded.modified {
            // A file being written may not parse; the last good one stays.
            if let Ok(users) = Users::load(&self.users_file) {
                *loaded = Loaded { modified, users };
            }
        }
        loaded
    }

    /// The user named `name` in the users file as it is now.
    fn user(&self, name: &str) -> Option<User> {
        self.users()
            .users
            .get(name)
            .filter(|u| !u.disabled)
            .cloned()
    }

    /// The identity provider's settings, if sign-ins through one are on.
    pub(crate) fn oidc_config(&self) -> Option<OidcConfig> {
        self.users().users.oidc.clone()
    }

    pub(crate) fn saml_config(&self) -> Option<crate::SamlConfig> {
        self.users().users.saml.clone()
    }

    /// The user a program's token acts as, with the token's name.
    pub(crate) fn token_user(&self, secret: &str) -> Option<(User, String)> {
        let token = crate::Tokens::beside(&self.users_file).find(secret)?;
        Some((self.user(&token.user)?, token.name))
    }

    /// The user of the request's live session; using it keeps it alive.
    pub(crate) fn current(&self, headers: &HeaderMap) -> Option<User> {
        let id = cookie_value(headers)?;
        let (name, kept) = {
            let mut sessions = lock(&self.sessions);
            let now = Instant::now();
            match sessions.get_mut(id) {
                Some(s) if now - s.used < IDLE && now - s.made < LIFETIME => {
                    s.used = now;
                    (s.user.clone(), s.stamp.clone())
                }
                Some(_) => {
                    sessions.remove(id);
                    return None;
                }
                None => return None,
            }
        };
        match self.user(&name) {
            Some(user) if stamp(&user) == kept => Some(user),
            _ => {
                lock(&self.sessions).remove(id);
                None
            }
        }
    }

    pub(crate) async fn login(&self, bytes: Bytes, from: Option<String>) -> Response {
        match self.try_login(bytes, from).await {
            Ok(response) => response,
            Err(f) => f.into_response(),
        }
    }

    async fn try_login(&self, bytes: Bytes, from: Option<String>) -> Result<Response, Failure> {
        let r: Login = serde_json::from_value(body(&bytes)?).map_err(|e| invalid(e.to_string()))?;
        let name = r.name.clone();
        // Only a sign-in that worked names the user; a failed one keeps the
        // name given in `detail` (AUDIT.md §2).
        let record = |user: Option<&str>, outcome: &str| {
            let actor = Actor {
                user: user.map(str::to_owned),
                from: from.clone(),
            };
            self.audit
                .record(&actor, "sign_in", json!({ "name": name }), outcome)
        };
        let mut attempts = self.attempts.lock().await;
        let now = Instant::now();
        if attempts.paused_until.is_some_and(|until| now < until) {
            record(None, "locked")?;
            return Err(Failure(
                StatusCode::TOO_MANY_REQUESTS,
                json!({"code": 7, "kind": "locked", "message": "too many wrong passwords; try again in a minute"}),
            ));
        }
        let user = self.user(&r.name);
        let decoy = self.decoy.clone();
        let code = r.code.clone();
        let user = blocking(move || {
            Ok(match user {
                Some(user) if user.verify(&r.password) => Some(user),
                // A user without a password takes as long as anyone.
                Some(user) if !user.password.is_empty() => None,
                _ => {
                    let _ =
                        Argon2::default().verify_password(r.password.as_bytes(), decoy.as_str());
                    None
                }
            })
        })
        .await?;
        let mut wrong = |message: &str| -> Result<Response, Failure> {
            attempts.wrong += 1;
            if attempts.wrong >= TRIES {
                attempts.wrong = 0;
                attempts.paused_until = Some(Instant::now() + PAUSE);
            }
            Err(Error::new(ErrorKind::Key, message).into())
        };
        let Some(user) = user else {
            record(None, "key")?;
            return wrong("wrong name or password");
        };
        // The second step (IDENTITY.md §4): the right password alone only
        // asks for the code.
        if let Some(secret) = &user.totp {
            let Some(code) = code.filter(|c| !c.trim().is_empty()) else {
                record(None, "code_needed")?;
                return Err(Failure(
                    StatusCode::UNAUTHORIZED,
                    json!({"code": 12, "kind": "key", "second_factor": true,
                           "message": "enter the code from your authenticator app"}),
                ));
            };
            let now = jiff::Timestamp::now().as_second().max(0) as u64;
            let step = totp::check(secret, &code, now);
            let mut used = lock(&self.used_codes);
            let last = used.get(&user.name).copied();
            match step {
                Some(step) if last.is_none_or(|l| step > l) => {
                    used.insert(user.name.clone(), step);
                }
                _ => {
                    drop(used);
                    record(None, "key")?;
                    return wrong("wrong code");
                }
            }
        }
        record(Some(&user.name), "ok")?;
        *attempts = Attempts::default();
        Ok(with_cookie(
            json!({}),
            &self.new_session(&user, None, None)?,
        ))
    }

    /// The user an `Authorization: Basic` header names, when the password
    /// is right (GIT.md §7); `None` when there is no such header or the
    /// name or password is wrong. Wrong passwords pause as at sign-in. A
    /// user with a second factor is refused, as Git cannot send its code.
    pub(crate) async fn basic_user(
        &self,
        headers: &HeaderMap,
        from: Option<String>,
    ) -> Result<Option<User>, Failure> {
        use base64::Engine as _;
        let Some((name, password)) = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Basic "))
            .and_then(|v| {
                base64::engine::general_purpose::STANDARD
                    .decode(v.trim())
                    .ok()
            })
            .and_then(|v| String::from_utf8(v).ok())
            .and_then(|v| v.split_once(':').map(|(n, p)| (n.to_owned(), p.to_owned())))
        else {
            return Ok(None);
        };
        let record = |outcome: &str| {
            let actor = Actor {
                user: None,
                from: from.clone(),
            };
            self.audit.record(
                &actor,
                "sign_in",
                json!({ "name": name, "via": "git" }),
                outcome,
            )
        };
        let mut attempts = self.attempts.lock().await;
        if attempts
            .paused_until
            .is_some_and(|until| Instant::now() < until)
        {
            record("locked")?;
            return Err(Failure(
                StatusCode::TOO_MANY_REQUESTS,
                json!({"code": 7, "kind": "locked", "message": "too many wrong passwords; try again in a minute"}),
            ));
        }
        let user = self.user(&name);
        let decoy = self.decoy.clone();
        let user = blocking(move || {
            Ok(match user {
                Some(user) if user.verify(&password) => Some(user),
                Some(user) if !user.password.is_empty() => None,
                _ => {
                    let _ = Argon2::default().verify_password(password.as_bytes(), decoy.as_str());
                    None
                }
            })
        })
        .await?;
        match user {
            Some(user) if user.totp.is_none() => {
                *attempts = Attempts::default();
                Ok(Some(user))
            }
            Some(_) => {
                record("code_needed")?;
                Err(Failure(
                    StatusCode::FORBIDDEN,
                    json!({"code": 12, "kind": "key",
                           "message": "Git cannot send the code of a second factor; use a user without one"}),
                ))
            }
            None => {
                record("key")?;
                attempts.wrong += 1;
                if attempts.wrong >= TRIES {
                    attempts.wrong = 0;
                    attempts.paused_until = Some(Instant::now() + PAUSE);
                }
                Ok(None)
            }
        }
    }

    /// Checks the password of the link with `secret`; once it is right the
    /// browser keeps a cookie that opens the link (SHARE.md §2). Wrong
    /// passwords pause like wrong sign-ins.
    pub(crate) async fn unlock_share(
        &self,
        repo: &Repository,
        secret: &str,
        bytes: Bytes,
        actor: &Actor,
    ) -> Result<Response, Failure> {
        #[derive(Deserialize)]
        struct Unlock {
            password: String,
        }
        let r: Unlock =
            serde_json::from_value(body(&bytes)?).map_err(|e| invalid(e.to_string()))?;
        let share = self.shared(repo, secret);
        let id = share.as_ref().ok().map(|s| s.id.clone());
        let record = |outcome: &str| {
            self.audit
                .record(actor, "shared:unlock", json!({ "id": id }), outcome)
        };
        let share = match share {
            Ok(share) if share.protected => share,
            Ok(_) => {
                record("invalid_input")?;
                return Err(invalid("this link has no password").into());
            }
            Err(e) => {
                record("not_found")?;
                return Err(e.into());
            }
        };
        let mut attempts = self.share_attempts.lock().await;
        if attempts
            .paused_until
            .is_some_and(|until| Instant::now() < until)
        {
            record("locked")?;
            return Err(Failure(
                StatusCode::TOO_MANY_REQUESTS,
                json!({"code": 7, "kind": "locked", "message": "too many wrong passwords; try again in a minute"}),
            ));
        }
        let checked = share.clone();
        if !blocking(move || Ok(checked.verify(&r.password))).await? {
            record("key")?;
            attempts.wrong += 1;
            if attempts.wrong >= TRIES {
                attempts.wrong = 0;
                attempts.paused_until = Some(Instant::now() + PAUSE);
            }
            return Err(Error::new(ErrorKind::Key, "wrong password").into());
        }
        record("ok")?;
        *attempts = Attempts::default();
        let token = share.unlock_token(secret);
        Ok(with_cookie(
            json!({}),
            &format!(
                "{SHARE_COOKIE}={token}; HttpOnly; Secure; SameSite=Strict; Path=/api/shared/{secret}"
            ),
        ))
    }

    /// Starts a session of `user`; returns its cookie.
    fn new_session(
        &self,
        user: &User,
        id_token: Option<String>,
        saml: Option<saml_rs::LogoutSubject>,
    ) -> Result<String, Error> {
        let id = random_hex()?;
        let now = Instant::now();
        let mut sessions = lock(&self.sessions);
        sessions.retain(|_, s| now - s.used < IDLE && now - s.made < LIFETIME);
        sessions.insert(
            id.clone(),
            Session {
                user: user.name.clone(),
                stamp: stamp(user),
                made: now,
                used: now,
                id_token,
                saml,
            },
        );
        Ok(format!(
            "{COOKIE}={id}; HttpOnly; Secure; SameSite=Strict; Path=/"
        ))
    }

    /// Sends the browser to the identity provider (IDENTITY.md §3).
    pub(crate) async fn oidc_start(&self, from: Option<String>) -> Response {
        let result = async {
            let config = self.oidc_config().ok_or_else(no_provider)?;
            self.oidc.start(&config).await
        }
        .await;
        match result {
            Ok((url, state)) => redirect(
                &url,
                &[format!(
                    "{OIDC_COOKIE}={state}; HttpOnly; Secure; SameSite=Lax; Path=/api/oidc; Max-Age=600"
                )],
            ),
            Err(e) => {
                // A provider that cannot be reached is recorded like any
                // failed sign-in (AUDIT.md §1).
                let actor = Actor { user: None, from };
                let detail = json!({"via": "oidc", "error": e.message});
                if let Err(e) = self.audit.record(&actor, "sign_in", detail, &kind_name(&e)) {
                    return Failure::from(e).into_response();
                }
                redirect(&format!("/#oidc_error={}", kind_name(&e)), &[])
            }
        }
    }

    /// Where the identity provider sends the browser back: checks the sign-in,
    /// starts a session and goes to the pages (IDENTITY.md §3).
    pub(crate) async fn oidc_callback(
        &self,
        headers: &HeaderMap,
        query: &HashMap<String, String>,
        from: Option<String>,
    ) -> Response {
        let clear =
            format!("{OIDC_COOKIE}=; HttpOnly; Secure; SameSite=Lax; Path=/api/oidc; Max-Age=0");
        let result = async {
            let config = self.oidc_config().ok_or_else(|| (None, no_provider()))?;
            if let Some(error) = query.get("error") {
                return Err((
                    None,
                    Error::new(
                        ErrorKind::Key,
                        format!("the identity provider said {error}"),
                    ),
                ));
            }
            let state = query.get("state").map(String::as_str).unwrap_or("");
            // The state must come back to the browser that started the sign-in.
            if state.is_empty() || named_cookie(headers, OIDC_COOKIE) != Some(state) {
                return Err((
                    None,
                    Error::new(
                        ErrorKind::Key,
                        "this sign-in was started in another browser",
                    ),
                ));
            }
            let code = query.get("code").map(String::as_str).unwrap_or("");
            let signed = self
                .oidc
                .finish(&config, code, state)
                .await
                .map_err(|e| (None, e))?;
            let value = signed.value;
            let user = self
                .provider_user(&config.groups, &value, &signed.groups, from.clone())
                .map_err(|e| (Some(value.clone()), e))?;
            Ok((value, user, signed.id_token))
        }
        .await;
        let actor = |user: Option<&str>| Actor {
            user: user.map(str::to_owned),
            from: from.clone(),
        };
        match result {
            Ok((value, user, id_token)) => {
                let recorded = self.audit.record(
                    &actor(Some(&user.name)),
                    "sign_in",
                    json!({"via": "oidc", "identity": value}),
                    "ok",
                );
                match recorded.and_then(|()| self.new_session(&user, Some(id_token), None)) {
                    Ok(cookie) => redirect("/", &[cookie, clear]),
                    Err(e) => Failure::from(e).into_response(),
                }
            }
            Err((value, e)) => {
                let detail = json!({"via": "oidc", "identity": value, "error": e.message});
                if let Err(e) = self
                    .audit
                    .record(&actor(None), "sign_in", detail, &kind_name(&e))
                {
                    return Failure::from(e).into_response();
                }
                redirect(&format!("/#oidc_error={}", kind_name(&e)), &[clear])
            }
        }
    }

    /// Sends the browser to the SAML identity provider (IDENTITY.md §6).
    pub(crate) fn saml_start(&self, from: Option<String>) -> Response {
        let result = (|| {
            let config = self.saml_config().ok_or_else(no_provider)?;
            let state = random_hex()?;
            let url = self.saml.start(&config, state.clone())?;
            Ok::<_, Error>((url, state))
        })();
        match result {
            // The provider posts back from its own site, so the cookie must
            // go with a request from another site: `SameSite=None`.
            Ok((url, state)) => redirect(
                &url,
                &[format!(
                    "{SAML_COOKIE}={state}; HttpOnly; Secure; SameSite=None; Path=/api/saml; Max-Age=600"
                )],
            ),
            Err(e) => {
                let actor = Actor { user: None, from };
                let detail = json!({"via": "saml", "error": e.message});
                if let Err(e) = self.audit.record(&actor, "sign_in", detail, &kind_name(&e)) {
                    return Failure::from(e).into_response();
                }
                redirect(&format!("/#oidc_error={}", kind_name(&e)), &[])
            }
        }
    }

    /// Where the SAML provider posts its response: checks it, starts a
    /// session and goes to the pages (IDENTITY.md §6).
    pub(crate) fn saml_acs(
        &self,
        headers: &HeaderMap,
        form: Vec<(String, String)>,
        from: Option<String>,
    ) -> Response {
        let clear =
            format!("{SAML_COOKIE}=; HttpOnly; Secure; SameSite=None; Path=/api/saml; Max-Age=0");
        let result = (|| {
            let config = self.saml_config().ok_or_else(|| (None, no_provider()))?;
            let state = named_cookie(headers, SAML_COOKIE).unwrap_or("");
            let relay = form
                .iter()
                .find(|(k, _)| k == "RelayState")
                .map_or("", |(_, v)| v.as_str());
            // The response must come back to the browser that started it.
            if state.is_empty() || relay != state {
                return Err((
                    None,
                    Error::new(
                        ErrorKind::Key,
                        "this sign-in was started in another browser",
                    ),
                ));
            }
            let signed = self
                .saml
                .finish(&config, state, form)
                .map_err(|e| (None, e))?;
            let user = self
                .provider_user(&config.groups, &signed.value, &signed.groups, from.clone())
                .map_err(|e| (Some(signed.value.clone()), e))?;
            Ok((signed.value, signed.subject, user))
        })();
        let actor = |user: Option<&str>| Actor {
            user: user.map(str::to_owned),
            from: from.clone(),
        };
        match result {
            Ok((value, subject, user)) => {
                let recorded = self.audit.record(
                    &actor(Some(&user.name)),
                    "sign_in",
                    json!({"via": "saml", "identity": value}),
                    "ok",
                );
                match recorded.and_then(|()| self.new_session(&user, None, subject)) {
                    Ok(cookie) => redirect("/", &[cookie, clear]),
                    Err(e) => Failure::from(e).into_response(),
                }
            }
            Err((value, e)) => {
                let detail = json!({"via": "saml", "identity": value, "error": e.message});
                if let Err(e) = self
                    .audit
                    .record(&actor(None), "sign_in", detail, &kind_name(&e))
                {
                    return Failure::from(e).into_response();
                }
                redirect(&format!("/#oidc_error={}", kind_name(&e)), &[clear])
            }
        }
    }

    /// Where the SAML provider sends logout messages (IDENTITY.md §6): its
    /// answer to a sign-out this server asked for, or its own request to end
    /// a user's sessions, which it answers.
    pub(crate) fn saml_slo(&self, raw_query: &str, from: Option<String>) -> Response {
        let Some(config) = self.saml_config() else {
            return Failure::from(no_provider()).into_response();
        };
        let asks =
            url::form_urlencoded::parse(raw_query.as_bytes()).any(|(k, _)| k == "SAMLRequest");
        if !asks {
            // The session here ended already; a bad answer changes nothing.
            return match self.saml.finish_logout(&config, raw_query) {
                Ok(()) => redirect("/", &[]),
                Err(e) => redirect(&format!("/#oidc_error={}", kind_name(&e)), &[]),
            };
        }
        let asked = match self.saml.receive_logout(&config, raw_query) {
            Ok(asked) => asked,
            Err(e) => return Failure::from(e).into_response(),
        };
        let ended: Vec<String> = {
            let mut sessions = lock(&self.sessions);
            let mut ended = Vec::new();
            sessions.retain(|_, s| {
                let matches = s.saml.as_ref().is_some_and(|subject| {
                    subject.name_id().value() == asked.name_id
                        && (asked.session_indexes.is_empty()
                            || subject
                                .session_indexes()
                                .iter()
                                .any(|i| asked.session_indexes.iter().any(|a| a == i.as_str())))
                });
                if matches {
                    ended.push(s.user.clone());
                }
                !matches
            });
            ended
        };
        for user in ended {
            let actor = Actor {
                user: Some(user),
                from: from.clone(),
            };
            let detail = json!({"via": "saml", "identity": asked.name_id});
            if let Err(e) = self.audit.record(&actor, "sign_out", detail, "ok") {
                return Failure::from(e).into_response();
            }
        }
        redirect(&asked.answer, &[])
    }

    /// Ends the session; after a sign-in through the identity provider the
    /// reply also says where to sign out there (IDENTITY.md §4).
    pub(crate) async fn logout(&self, headers: &HeaderMap, who: Option<&Who>) -> Response {
        if let Some(who) = who
            && let Err(e) = self
                .audit
                .record(&who.actor(), "sign_out", Value::Null, "ok")
        {
            return Failure::from(e).into_response();
        }
        let session = cookie_value(headers).and_then(|id| lock(&self.sessions).remove(id));
        let (id_token, subject) = session.map_or((None, None), |s| (s.id_token, s.saml));
        let mut reply = json!({});
        if let (Some(token), Some(config)) = (id_token, self.oidc_config()) {
            // Signing out here has worked; a provider that cannot be reached
            // only leaves the user signed in there.
            if let Ok(Some(url)) = self.oidc.sign_out_url(&config, &token).await {
                reply["provider_sign_out"] = Value::String(url);
            }
        }
        if let (Some(subject), Some(config)) = (subject, self.saml_config())
            && let Ok(Some(url)) = self.saml.start_logout(&config, subject)
        {
            reply["provider_sign_out"] = Value::String(url);
        }
        with_cookie(
            reply,
            &format!("{COOKIE}=; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age=0"),
        )
    }

    /// The folders `user` may use, canonical (USERS.md §1).
    pub(crate) fn folders(&self, user: &User) -> Vec<PathBuf> {
        if user.folders.is_empty() {
            return match user.role {
                Role::Admin => self.roots.clone(),
                _ => Vec::new(),
            };
        }
        user.folders
            .iter()
            .filter_map(|f| f.canonicalize().ok())
            .filter(|f| self.roots.iter().any(|r| f.starts_with(r)))
            .collect()
    }

    /// Checks an operation and its request for `user` (WEB.md §4, USERS.md
    /// §4). Snapshots and paths are replaced by what they resolve to, so
    /// what was checked is what is used.
    pub(crate) fn check(
        &self,
        repo: &Repository,
        user: &User,
        long: bool,
        operation: &str,
        mut request: Value,
    ) -> Result<Value, Error> {
        let known = if long { STARTS } else { CALLS };
        if !known.contains(&operation) {
            return Err(not_here(operation));
        }
        if self.standby && matches!(operation, "backup" | "sync") {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "this server is a standby and takes no backups; back up to the primary",
            ));
        }
        if matches!(operation, "backup" | "sync") {
            self.room(repo)?;
            user_room(repo, user)?;
        }
        // A tenant's speed limit holds for its syncs (TENANTS.md §2.1).
        if let (Some(max), "sync") = (self.limits().max_rate, operation) {
            let asked = request.get("rate").and_then(Value::as_u64);
            request["rate"] = json!(asked.map_or(max, |r| r.min(max)));
        }
        let allowed = match operation {
            "backup" | "restore" | "open_review" | "merge_review" => user.role != Role::Reader,
            _ if ADMIN_ONLY.contains(&operation) => user.role == Role::Admin,
            _ => true,
        };
        // Plugins live in the folder of the user that runs the server.
        if request.get("dir").is_some_and(|d| !d.is_null()) {
            return Err(invalid("dir cannot be given here"));
        }
        if !allowed {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "{operation} is not allowed for the role {}",
                    user.role.name()
                ),
            ));
        }
        let text = |request: &Value, field: &str| {
            request
                .get(field)
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        // A step of a review is always the signed-in user's (REVIEW.md §5).
        if matches!(operation, "open_review" | "note_review" | "merge_review") {
            request["author"] = json!(user.name);
        }
        if operation == "open_review" {
            for field in ["from", "into"] {
                let name = text(&request, field).unwrap_or_else(|| "main".to_owned());
                if !user.owns(&name) {
                    return Err(hidden());
                }
            }
        }
        if matches!(operation, "review" | "note_review" | "merge_review") {
            let id = text(&request, "id").ok_or_else(|| invalid("id is missing"))?;
            let review = repo.review(&id).map_err(|e| match e.kind {
                ErrorKind::Ambiguous => hidden(),
                _ => e,
            })?;
            if !(user.owns(&review.from) && user.owns(&review.into)) {
                return Err(hidden());
            }
            request["id"] = json!(review.id);
        }
        if user.role != Role::Admin {
            for field in SNAPSHOT_FIELDS {
                if let Some(spec) = text(&request, field) {
                    let id = repo.resolve(&spec).map_err(|e| match e.kind {
                        ErrorKind::NotFound => hidden(),
                        _ => e,
                    })?;
                    self.visible(repo, user, id)?;
                    request[*field] = json!(id);
                }
            }
            if operation == "search" && text(&request, "snapshot").is_none() {
                return Err(invalid("name the snapshot to search"));
            }
            if operation == "reflog" && !text(&request, "name").is_some_and(|n| user.owns(&n)) {
                return Err(hidden());
            }
            if operation == "backup" && !text(&request, "ref").is_some_and(|n| user.owns(&n)) {
                return Err(invalid(format!(
                    "you may back up only into {}",
                    user.backups.join(", ")
                )));
            }
        }
        // A remote that is a folder of the server is a folder like any other.
        if operation == "add_remote" {
            let url = text(&request, "url").ok_or_else(|| invalid("url is missing"))?;
            let local = match url.strip_prefix("file://") {
                Some(path) => Some(path.to_owned()),
                None if !url.contains("://") => Some(url),
                None => None,
            };
            if let Some(path) = local {
                let resolved = inside(&self.folders(user), Path::new(&path))?;
                request["url"] = json!(resolved);
            }
            return Ok(request);
        }
        let field = match operation {
            "backup" => "source",
            "restore" => "target",
            "sync" | "conflicts" | "resolve_conflict" => "folder",
            "plugin_add" => "file",
            _ => return Ok(request),
        };
        let path = text(&request, field).ok_or_else(|| invalid(format!("{field} is missing")))?;
        let resolved = inside(&self.folders(user), Path::new(&path))?;
        request[field] = json!(resolved);
        Ok(request)
    }

    /// Leaves out of a result what `user` may not see.
    pub(crate) fn filter(&self, user: &User, operation: &str, result: Value) -> Value {
        match (operation, result) {
            ("refs", Value::Array(refs)) => Value::Array(
                refs.into_iter()
                    .filter(|r| r["name"].as_str().is_some_and(|n| user.owns(n)))
                    .collect(),
            ),
            ("reviews", Value::Array(reviews)) => Value::Array(
                reviews
                    .into_iter()
                    .filter(|r| {
                        ["from", "into"]
                            .iter()
                            .all(|f| r[*f].as_str().is_some_and(|n| user.owns(n)))
                    })
                    .collect(),
            ),
            (_, result) => result,
        }
    }

    /// Whether a snapshot can be reached from one of `user`'s backups
    /// through its parents (USERS.md §1).
    fn visible(&self, repo: &Repository, user: &User, id: ObjectId) -> Result<(), Error> {
        for r in repo.refs()? {
            if user.owns(&r.name) && self.reachable(repo, r.snapshot)?.contains(&id) {
                return Ok(());
            }
        }
        Err(hidden())
    }

    fn reachable(
        &self,
        repo: &Repository,
        head: ObjectId,
    ) -> Result<Arc<HashSet<ObjectId>>, Error> {
        if let Some(known) = lock(&self.reachable).get(&head) {
            return Ok(known.clone());
        }
        let mut seen = HashSet::new();
        let mut todo = vec![head];
        while let Some(start) = todo.pop() {
            let mut next = Some(start);
            'chain: while let Some(from) = next.take() {
                let page = repo.log(&LogRequest {
                    start: from.to_string(),
                    limit: 256,
                    grep: None,
                })?;
                for s in page.snapshots {
                    if !seen.insert(s.id) {
                        break 'chain;
                    }
                    todo.extend(s.parents.iter().skip(1).copied());
                }
                next = page.next;
            }
        }
        let seen = Arc::new(seen);
        let mut kept = lock(&self.reachable);
        if kept.len() >= KEPT_HEADS {
            kept.clear();
        }
        kept.insert(head, seen.clone());
        Ok(seen)
    }
}

/// The entry at `path` in `snapshot`; `None` for the root.
fn entry_at(repo: &Repository, snapshot: ObjectId, path: &str) -> Result<Option<EntryInfo>, Error> {
    if path.is_empty() {
        return Ok(None);
    }
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    repo.list(&ListRequest {
        snapshot: snapshot.to_string(),
        path: parent.into(),
    })?
    .into_iter()
    .find(|e| e.name.to_string() == name)
    .map(Some)
    .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("path {path}")))
}

/// A link's path joined with `sub`, a path below it; `.` and `..` are
/// refused, so nothing outside the shared path is reached (SHARE.md §4).
pub(crate) fn below(share: &Share, sub: &str) -> Result<String, Error> {
    let mut parts: Vec<&str> = share.path.split('/').filter(|p| !p.is_empty()).collect();
    for part in sub.split('/').filter(|p| !p.is_empty()) {
        if part == "." || part == ".." {
            return Err(gone());
        }
        parts.push(part);
    }
    Ok(parts.join("/"))
}

impl WebState {
    /// Makes a link to `path` in the snapshot `spec` for `user` (SHARE.md
    /// §1); the answer holds the secret, shown only now.
    pub(crate) fn share(
        &self,
        repo: &Repository,
        user: &User,
        spec: &str,
        path: &str,
        options: &LinkOptions,
    ) -> Result<(Share, String), Error> {
        if user.role == Role::Reader {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "sharing is not allowed for the role reader",
            ));
        }
        let path = path.trim_matches('/');
        if path.split('/').any(|p| p == "." || p == "..") {
            return Err(invalid(format!("{path} is not a path inside a backup")));
        }
        // An upload link names a backup of the user, which must exist.
        if let Some(target) = &options.upload {
            if !user.owns(target) {
                return Err(hidden());
            }
            let snapshot = repo.resolve(target).map_err(|_| hidden())?;
            return self.shares.add(&user.name, snapshot, path, options);
        }
        let snapshot = repo.resolve(spec).map_err(|e| match e.kind {
            ErrorKind::NotFound if user.role != Role::Admin => hidden(),
            _ => e,
        })?;
        if user.role != Role::Admin {
            self.visible(repo, user, snapshot)?;
        }
        entry_at(repo, snapshot, path)?;
        self.shares.add(&user.name, snapshot, path, options)
    }

    /// The link whose secret is `secret`, while its owner may still share
    /// what it names (SHARE.md §2).
    pub(crate) fn shared(&self, repo: &Repository, secret: &str) -> Result<Share, Error> {
        let share = self.shares.find(secret)?;
        let owner = self.user(&share.owner).ok_or_else(gone)?;
        if let Some(target) = &share.upload {
            return match owner.role {
                Role::Reader => Err(gone()),
                _ if owner.owns(target) => Ok(share),
                _ => Err(gone()),
            };
        }
        match owner.role {
            Role::Admin => {}
            Role::Member => self
                .visible(repo, &owner, share.snapshot)
                .map_err(|_| gone())?,
            Role::Reader => return Err(gone()),
        }
        Ok(share)
    }

    /// What a link shows at `sub` below its path: the entry there and, for
    /// a folder, what it holds (SHARE.md §4).
    pub(crate) fn shared_list(
        &self,
        repo: &Repository,
        share: &Share,
        sub: &str,
    ) -> Result<Value, Error> {
        // An upload link shows nothing of the backup it fills.
        if share.upload.is_some() {
            return Ok(json!({
                "upload": true,
                "expires": share.expires,
                "uploads_left": share.max_downloads.map(|max| max.saturating_sub(share.downloads)),
                "max_size": crate::shares::MAX_UPLOAD,
            }));
        }
        let path = below(share, sub)?;
        let entry = entry_at(repo, share.snapshot, &path).map_err(|_| gone())?;
        let entries = match &entry {
            Some(e) if e.kind != apeiron::Kind::Dir => Vec::new(),
            _ => repo.list(&ListRequest {
                snapshot: share.snapshot.to_string(),
                path: path.as_str().into(),
            })?,
        };
        let time = repo
            .log(&LogRequest {
                start: share.snapshot.to_string(),
                limit: 1,
                grep: None,
            })?
            .snapshots
            .first()
            .map(|s| s.time);
        Ok(json!({
            "name": share.path.rsplit('/').next().unwrap_or_default(),
            "path": sub.trim_matches('/'),
            "entry": entry,
            "entries": entries,
            "time": time,
            "expires": share.expires,
            "downloads_left": share.max_downloads.map(|max| max.saturating_sub(share.downloads)),
        }))
    }

    /// The file at `sub` below a link's path and its size, before it is
    /// read (SHARE.md §4).
    pub(crate) fn shared_file(
        &self,
        repo: &Repository,
        share: &Share,
        sub: &str,
    ) -> Result<(String, u64), Error> {
        if share.upload.is_some() {
            return Err(gone());
        }
        let path = below(share, sub)?;
        match entry_at(repo, share.snapshot, &path).map_err(|_| gone())? {
            Some(e) if e.kind == apeiron::Kind::File => {
                self.shares.take_download(&share.id)?;
                Ok((path, e.size.unwrap_or(0)))
            }
            _ => Err(invalid("only files can be downloaded")),
        }
    }

    /// The folder at `sub` below a link, to download as one zip archive
    /// (SHARE.md §4).
    pub(crate) fn shared_folder(
        &self,
        repo: &Repository,
        share: &Share,
        sub: &str,
    ) -> Result<String, Error> {
        if share.upload.is_some() {
            return Err(gone());
        }
        let path = below(share, sub)?;
        match entry_at(repo, share.snapshot, &path).map_err(|_| gone())? {
            None => {}
            Some(e) if e.kind == apeiron::Kind::Dir => {}
            _ => return Err(invalid("only folders are downloaded as an archive")),
        }
        self.shares.take_download(&share.id)?;
        Ok(path)
    }

    /// Adds a file through an upload link to the folder of its backup, as a
    /// new version; the file counts against the link's limit once it starts
    /// (SHARE.md §7).
    pub(crate) fn shared_upload(
        &self,
        repo: &Repository,
        share: &Share,
        name: &str,
        reader: &mut dyn std::io::Read,
    ) -> Result<apeiron::AddFileReport, Error> {
        let Some(target) = &share.upload else {
            return Err(gone());
        };
        // A name that can never be stored does not use up the link.
        if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
            return Err(invalid(format!("{name:?} cannot be a file name")));
        }
        self.room(repo)?;
        self.shares.take_download(&share.id)?;
        repo.add_file(
            &apeiron::AddFileRequest {
                ref_name: target.clone(),
                folder: share.path.as_str().into(),
                name: name.to_owned(),
                message: Some(format!("upload {name} through link {}", share.id)),
                host: None,
            },
            reader,
        )
    }
}

impl WebState {
    /// The user the identity provider signed in as `value`, a member of
    /// `groups` (IDENTITY.md §2.1): one listed by hand, or one made from the
    /// first group rule that names one of its groups, whose role, backups
    /// and folders follow the rule at every sign-in.
    fn provider_user(
        &self,
        rules: &[crate::GroupRule],
        value: &str,
        groups: &[String],
        from: Option<String>,
    ) -> Result<User, Error> {
        let known = self.users().users.by_identity(value).cloned();
        if known.as_ref().is_some_and(|u| u.disabled) {
            return Err(Error::new(
                ErrorKind::Key,
                format!("{value} is turned off on this server"),
            ));
        }
        if let Some(user) = &known
            && !user.from_groups
        {
            return Ok(user.clone());
        }
        let rule = rules
            .iter()
            .find(|r| groups.iter().any(|g| g == &r.group))
            .ok_or_else(|| {
                let why = match known {
                    Some(_) => format!("{value} is in no group that may use this server"),
                    None => format!("no user of this server is {value}"),
                };
                Error::new(ErrorKind::Key, why)
            })?;
        let actor = Actor { user: None, from };
        let user = Users::update(&self.users_file, |users| {
            let index = users.users.iter().position(|u| {
                u.oidc
                    .as_deref()
                    .is_some_and(|known| users.same_identity(known, value))
            });
            match index {
                Some(i) => {
                    let user = &mut users.users[i];
                    let (backups, folders) = rule.for_user(&user.name);
                    let changed = (user.role, &user.backups, &user.folders)
                        != (rule.role, &backups, &folders);
                    if changed {
                        user.role = rule.role;
                        user.backups = backups;
                        user.folders = folders;
                    }
                    Ok((user.clone(), changed.then_some("user_change")))
                }
                None => {
                    let name = free_name(users, value);
                    let (backups, folders) = rule.for_user(&name);
                    let user = User {
                        name,
                        password: String::new(),
                        role: rule.role,
                        backups,
                        folders,
                        oidc: Some(value.to_owned()),
                        totp: None,
                        from_groups: true,
                        max_bytes: None,
                        disabled: false,
                    };
                    users.add(user.clone())?;
                    Ok((user, Some("user_add")))
                }
            }
        });
        let (user, event) = user?;
        if let Some(event) = event {
            self.audit.record(
                &actor,
                event,
                json!({
                    "name": user.name, "role": user.role, "backups": user.backups,
                    "folders": user.folders, "oidc": user.oidc, "group": rule.group,
                }),
                "ok",
            )?;
        }
        Ok(user)
    }

    pub(crate) fn limits(&self) -> Limits {
        *self
            .limits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn set_limits(&self, limits: Limits) {
        *self
            .limits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = limits;
    }

    /// The tenants being served, when this is an operator tenant.
    pub(crate) fn registry(&self) -> Option<Arc<crate::operator::Registry>> {
        self.registry.get().and_then(std::sync::Weak::upgrade)
    }

    /// Fails when the repository holds `max_bytes` or more (TENANTS.md
    /// §2.1): nothing new is stored until space is freed.
    pub(crate) fn room(&self, repo: &Repository) -> Result<(), Error> {
        let Some(max) = self.limits().max_bytes else {
            return Ok(());
        };
        let path = repo.info().path;
        let used = folder_size(&path)
            .map_err(|e| Error::new(ErrorKind::Io, format!("{}: {e}", path.display())))?;
        if used >= max {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "the repository holds {used} bytes, its limit is {max}; \
                     remove old versions or ask for a higher limit"
                ),
            ));
        }
        Ok(())
    }
}

/// Fails when the newest snapshots of the backups `user` may use hold its
/// `max_bytes` or more together (USERS.md §2.1).
fn user_room(repo: &Repository, user: &User) -> Result<(), Error> {
    let Some(max) = user.max_bytes else {
        return Ok(());
    };
    // Refs under `apeiron/` belong to Apeiron itself, not to backups.
    let names: Vec<String> = repo
        .refs()?
        .into_iter()
        .map(|r| r.name)
        .filter(|n| !n.starts_with("apeiron/") && (user.role == Role::Admin || user.owns(n)))
        .collect();
    let used: u64 = repo.sizes(&names)?.iter().sum();
    if used >= max {
        return Err(Error::new(
            ErrorKind::Unsupported,
            format!(
                "your backups hold {used} bytes, your limit is {max}; \
                 remove old backups or ask an admin for a higher limit"
            ),
        ));
    }
    Ok(())
}

fn not_here(operation: &str) -> Error {
    Error::new(
        ErrorKind::Unsupported,
        format!("{operation} is not available in the web interface"),
    )
}

/// `path` resolved, if it is inside one of `folders` (canonical paths); a
/// path that does not exist yet is resolved through its nearest existing
/// parent (WEB.md §5).
pub(crate) fn inside(folders: &[PathBuf], path: &Path) -> Result<PathBuf, Error> {
    if !path.is_absolute() {
        return Err(invalid(format!("{} is not a full path", path.display())));
    }
    let mut existing = path;
    let mut rest = Vec::new();
    let resolved = loop {
        match existing.canonicalize() {
            Ok(p) => break p,
            Err(_) => {
                // A missing `..` has no file name, so nothing is resolved
                // after the check.
                let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
                    return Err(invalid(format!("{} cannot be resolved", path.display())));
                };
                rest.push(name.to_owned());
                existing = parent;
            }
        }
    };
    let full = rest.iter().rev().fold(resolved, |p, name| p.join(name));
    if folders.iter().any(|f| full.starts_with(f)) {
        Ok(full)
    } else {
        Err(Error::new(
            ErrorKind::InvalidInput,
            format!(
                "{} is outside the folders this server may use",
                path.display()
            ),
        ))
    }
}

/// What one site of a web server is made of: a single server's options, or
/// a tenant's.
pub(crate) struct Site {
    pub(crate) repo: Repository,
    pub(crate) users: PathBuf,
    pub(crate) folders: Vec<PathBuf>,
    pub(crate) audit: Audit,
    pub(crate) shares: Shares,
    pub(crate) replicas: Vec<String>,
    pub(crate) standby: bool,
    pub(crate) limits: Limits,
    pub(crate) jobs: Option<apeiron_daemon::Paths>,
}

/// The server of one repository and its users, files and folders.
pub(crate) fn site(site: Site) -> Result<Arc<App>, Error> {
    let mut roots = Vec::new();
    for folder in &site.folders {
        roots.push(
            folder.canonicalize().map_err(|e| {
                Error::new(ErrorKind::NotFound, format!("{}: {e}", folder.display()))
            })?,
        );
    }
    Users::load(&site.users)?.need_admin()?;
    let remotes = site.repo.remotes()?;
    if let Some(missing) = site
        .replicas
        .iter()
        .find(|r| !remotes.iter().any(|known| &known.name == *r))
    {
        return Err(Error::new(
            ErrorKind::NotFound,
            format!("no remote named {missing}; add it with `apeiron remote add`"),
        ));
    }
    let decoy = hash_password("not the password of anyone")?;
    let oidc = Oidc::new()?;
    let app = Arc::new_cyclic(|app| App {
        mode: Mode::Web(Box::new(WebState {
            audit: site.audit,
            shares: site.shares,
            users_file: site.users,
            users: Mutex::new(Loaded {
                modified: None,
                users: Users::default(),
            }),
            roots,
            sessions: Mutex::new(HashMap::new()),
            attempts: tokio::sync::Mutex::new(Attempts::default()),
            used_codes: Mutex::default(),
            share_attempts: tokio::sync::Mutex::new(Attempts::default()),
            reachable: Mutex::new(HashMap::new()),
            decoy,
            oidc,
            saml: crate::saml::Saml::new(),
            replicator: Replicator::start(site.replicas, app.clone()),
            standby: site.standby,
            limits: Mutex::new(site.limits),
            registry: std::sync::OnceLock::new(),
        })),
        repo: Mutex::new(Some(site.repo)),
        jobs: Mutex::new(HashMap::new()),
        next_job: AtomicU64::new(1),
        memory: None,
        schedule: site.jobs,
    });
    if let Mode::Web(web) = &app.mode {
        web.replicate_now();
        if web.standby() {
            crate::replicate::follow(Arc::downgrade(&app));
        }
    }
    Ok(app)
}

/// A running web server.
pub struct Web {
    address: SocketAddr,
    running: Running,
    scheduler: Option<Scheduler>,
}

/// The scheduled jobs a web server runs on a thread of its own; they stop
/// when it is dropped.
struct Scheduler {
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Scheduler {
    /// Takes the daemon lock of `paths`, so no second service runs the same
    /// jobs, and starts running them.
    fn start(paths: apeiron_daemon::Paths) -> Result<Self, Error> {
        let daemon = apeiron_daemon::Daemon::start(paths).map_err(|e| {
            let kind = match e {
                apeiron_daemon::Error::Locked(_) => ErrorKind::Locked,
                _ => ErrorKind::Io,
            };
            Error::new(kind, format!("scheduled jobs: {e}"))
        })?;
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::Builder::new()
            .name("apeiron-schedule".to_owned())
            .spawn(move || {
                // A jobs file that cannot be read stops a run; it is tried
                // again each minute, so an admin can mend it on the
                // Schedule page while the lock stays held.
                while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                    if daemon.run(&flag).is_ok() {
                        return;
                    }
                    for _ in 0..60 {
                        if flag.load(std::sync::atomic::Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                }
            })
            .map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?;
        Ok(Scheduler { stop })
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Web {
    /// Starts a web server for one repository on a thread of its own.
    pub fn start(options: WebOptions) -> Result<Self, Error> {
        let app = site(Site {
            repo: options.repo,
            users: options.users,
            folders: options.folders,
            audit: options.audit,
            shares: options.shares,
            replicas: options.replicas,
            standby: options.standby,
            limits: Limits::default(),
            jobs: options.jobs.clone(),
        })?;
        let daemon = match options.jobs {
            Some(paths) => Some(Scheduler::start(paths)?),
            None => None,
        };
        let mut web = Web::serve(options.listen, options.tls, crate::router(app))?;
        web.scheduler = daemon;
        Ok(web)
    }

    /// Starts a web server for several tenants, each answering at its own
    /// host (TENANTS.md §3).
    /// Serves every tenant at its host; with `manage`, the admins of an
    /// operator tenant add, limit and remove tenants while it runs.
    pub fn start_tenants(
        listen: SocketAddr,
        tls: Option<Tls>,
        tenants: Vec<TenantOptions>,
        manage: Option<crate::Manage>,
    ) -> Result<Self, Error> {
        if tenants.is_empty() {
            return Err(invalid(
                "there are no tenants; add one with `apeiron web tenant add`",
            ));
        }
        let registry = Arc::new(crate::operator::Registry {
            manage,
            sites: std::sync::RwLock::new(HashMap::new()),
        });
        let mut sites = HashMap::new();
        for t in tenants {
            let app = site(Site {
                repo: t.repo,
                users: t.users,
                folders: t.folders,
                audit: t.audit,
                shares: t.shares,
                replicas: t.replicas,
                standby: t.standby,
                limits: t.limits,
                jobs: t.jobs,
            })
            .map_err(|e| Error::new(e.kind, format!("tenant {}: {}", t.name, e.message)))?;
            if t.operator
                && let Mode::Web(web) = &app.mode
            {
                let _ = web.registry.set(Arc::downgrade(&registry));
            }
            let hosted = crate::operator::Hosted {
                name: t.name,
                router: crate::router(app.clone()),
                app,
            };
            if sites.insert(crate::host_name(&t.host), hosted).is_some() {
                return Err(invalid(format!("two tenants have the host {}", t.host)));
            }
        }
        *registry
            .sites
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = sites;
        Web::serve(listen, tls, crate::by_host(registry))
    }

    pub(crate) fn serve(
        listen: SocketAddr,
        tls: Option<Tls>,
        router: axum::Router,
    ) -> Result<Self, Error> {
        let io_error = |e: io::Error| Error::new(ErrorKind::Io, e.to_string());
        let (tls, background) = match tls.as_ref().map(Tls::config).transpose()? {
            Some((config, background)) => (Some(config), background),
            None => (None, None),
        };
        let listener = std::net::TcpListener::bind(listen)
            .map_err(|e| Error::new(ErrorKind::Io, format!("cannot listen on {listen}: {e}")))?;
        listener.set_nonblocking(true).map_err(io_error)?;
        let address = listener.local_addr().map_err(io_error)?;
        let running = Running::start(listener, router, tls, background).map_err(io_error)?;
        Ok(Web {
            address,
            running,
            scheduler: None,
        })
    }

    /// The address the server listens on.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Blocks until the server ends.
    pub fn wait(self) {
        self.running.wait();
    }
}

//! Remote copies of a repository: the `remotes` file and the stores they
//! live in (FORMAT.md §15.1, §15.2). Push and pull are in `repo::transfer`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, IoContext, Result};
use crate::fsutil;
use crate::id::ObjectId;
use crate::lock::RepoLock;
use crate::refs::{RefStore, validate_ref_name};

/// A named remote copy of the repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Remote {
    pub name: String,
    pub url: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRemotes {
    #[serde(default)]
    remote: BTreeMap<String, RawRemote>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRemote {
    url: String,
}

/// Remote names follow the ref name rules, without `/`.
pub(crate) fn validate_remote_name(name: &str) -> Result<()> {
    if name.contains('/') || validate_ref_name(name).is_err() {
        return Err(Error::InvalidRemote(format!(
            "invalid remote name {name:?}"
        )));
    }
    Ok(())
}

/// Where a remote is (FORMAT.md §15.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteUrl {
    /// A folder, given as an absolute path.
    Folder(PathBuf),
    Sftp(SftpUrl),
    S3(S3Url),
    /// Another device running `apeiron peer serve` (SYNC.md §7).
    Peer(PeerUrl),
    /// `plugin://<name>/<config>`: a storage backend plugin (PLUGIN.md
    /// §2.3), given the text after the name.
    Plugin {
        name: String,
        config: String,
    },
    /// `rclone:<remote>:<path>`: a place rclone reaches, served by
    /// `rclone serve sftp` on this computer (FORMAT.md §15.1).
    Rclone(String),
}

/// `peer://host[:port]#<SHA-256 of the device's certificate, hex>`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerUrl {
    pub host: String,
    pub port: u16,
    /// The fingerprint the device's certificate must have: 64 hex
    /// characters, lowercase.
    pub fingerprint: String,
}

/// The port of `apeiron peer serve` when none is given.
pub const PEER_PORT: u16 = 7865;

/// `sftp://[user@]host[:port]/path`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SftpUrl {
    pub user: Option<String>,
    pub host: String,
    pub port: u16,
    /// The repository folder on the server, starting with `/`.
    pub path: String,
}

/// `s3://bucket[/prefix][?endpoint=URL][&region=NAME]`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct S3Url {
    pub bucket: String,
    /// The folder inside the bucket, without `/` at either end; may be empty.
    pub prefix: String,
    /// The service address for S3-compatible storage other than Amazon's.
    pub endpoint: Option<String>,
    pub region: Option<String>,
}

impl RemoteUrl {
    pub fn parse(url: &str) -> Result<Self> {
        let invalid = |reason: &str| Error::InvalidRemote(format!("{url:?}: {reason}"));
        if let Some(rest) = url.strip_prefix("sftp://") {
            let (authority, path) = match rest.find('/') {
                Some(i) => rest.split_at(i),
                None => return Err(invalid("the URL has no folder path")),
            };
            let (user, host_port) = match authority.rsplit_once('@') {
                Some((user, host_port)) if !user.is_empty() => (Some(user.to_owned()), host_port),
                Some(_) => return Err(invalid("the user name is empty")),
                None => (None, authority),
            };
            // An IPv6 address is written in brackets: [::1]:22
            let (host, port) = match host_port.strip_prefix('[') {
                Some(v6) => {
                    let (host, after) = v6.split_once(']').ok_or_else(|| invalid("missing `]`"))?;
                    (host, after.strip_prefix(':'))
                }
                None => match host_port.split_once(':') {
                    Some((host, port)) => (host, Some(port)),
                    None => (host_port, None),
                },
            };
            if host.is_empty() {
                return Err(invalid("the host name is empty"));
            }
            let port = match port {
                Some(port) => port.parse().map_err(|_| invalid("bad port number"))?,
                None => 22,
            };
            return Ok(RemoteUrl::Sftp(SftpUrl {
                user,
                host: host.to_owned(),
                port,
                path: path.to_owned(),
            }));
        }
        if let Some(rest) = url.strip_prefix("rclone:") {
            if !rest.contains(':') || rest.starts_with(':') {
                return Err(invalid("write rclone:<remote>:<path>, as rclone names it"));
            }
            return Ok(RemoteUrl::Rclone(rest.to_owned()));
        }
        if let Some(rest) = url.strip_prefix("plugin://") {
            let (name, config) = rest.split_once('/').unwrap_or((rest, ""));
            let valid = !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !valid {
                return Err(invalid(
                    "the plugin name is not lowercase letters, digits and -",
                ));
            }
            return Ok(RemoteUrl::Plugin {
                name: name.to_owned(),
                config: config.to_owned(),
            });
        }
        if let Some(rest) = url.strip_prefix("peer://") {
            let (authority, fingerprint) = rest
                .split_once('#')
                .ok_or_else(|| invalid("the URL has no #fingerprint of the device"))?;
            let authority = authority.trim_end_matches('/');
            let fingerprint = fingerprint.to_ascii_lowercase();
            if fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid("the fingerprint is not 64 hex characters"));
            }
            let (host, port) = match authority.strip_prefix('[') {
                Some(v6) => {
                    let (host, after) = v6.split_once(']').ok_or_else(|| invalid("missing `]`"))?;
                    (host, after.strip_prefix(':'))
                }
                None => match authority.rsplit_once(':') {
                    Some((host, port)) => (host, Some(port)),
                    None => (authority, None),
                },
            };
            if host.is_empty() || host.contains('/') {
                return Err(invalid("the host name is empty or has a path"));
            }
            let port = match port {
                Some(port) => port.parse().map_err(|_| invalid("bad port number"))?,
                None => PEER_PORT,
            };
            return Ok(RemoteUrl::Peer(PeerUrl {
                host: host.to_owned(),
                port,
                fingerprint,
            }));
        }
        if let Some(rest) = url.strip_prefix("s3://") {
            let (location, query) = rest.split_once('?').unwrap_or((rest, ""));
            let (bucket, prefix) = location.split_once('/').unwrap_or((location, ""));
            if bucket.is_empty() {
                return Err(invalid("the bucket name is empty"));
            }
            let mut s3 = S3Url {
                bucket: bucket.to_owned(),
                prefix: prefix.trim_matches('/').to_owned(),
                endpoint: None,
                region: None,
            };
            for pair in query.split('&').filter(|p| !p.is_empty()) {
                match pair.split_once('=') {
                    Some(("endpoint", value)) if !value.is_empty() => {
                        s3.endpoint = Some(value.to_owned());
                    }
                    Some(("region", value)) if !value.is_empty() => {
                        s3.region = Some(value.to_owned());
                    }
                    _ => return Err(invalid(&format!("unknown setting {pair:?}"))),
                }
            }
            return Ok(RemoteUrl::S3(s3));
        }
        if url.contains("://") {
            return Err(Error::UnsupportedRemote(url.to_owned()));
        }
        if !Path::new(url).is_absolute() {
            return Err(Error::InvalidRemote(format!(
                "the folder {url:?} is not an absolute path"
            )));
        }
        Ok(RemoteUrl::Folder(PathBuf::from(url)))
    }
}

pub(crate) fn validate_url(url: &str) -> Result<()> {
    RemoteUrl::parse(url).map(drop)
}

/// Reads the `remotes` file; a missing file has no remotes.
pub(crate) fn read_remotes(path: &Path) -> Result<Vec<Remote>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).at(path),
    };
    let raw: RawRemotes = toml::from_str(&text).map_err(|e| Error::InvalidRepository {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })?;
    Ok(raw
        .remote
        .into_iter()
        .map(|(name, r)| Remote { name, url: r.url })
        .collect())
}

/// Replaces the `remotes` file durably.
pub(crate) fn write_remotes(tmp_dir: &Path, path: &Path, remotes: &[Remote]) -> Result<()> {
    let raw = RawRemotes {
        remote: remotes
            .iter()
            .map(|r| (r.name.clone(), RawRemote { url: r.url.clone() }))
            .collect(),
    };
    // Serializing plain strings cannot fail.
    let text = toml::to_string(&raw).unwrap_or_default();
    fsutil::write_durable(tmp_dir, path, text.as_bytes())
}

/// The operations every kind of remote offers (FORMAT.md §15.2). Paths are
/// relative to the repository root and separated by `/`.
pub trait Store: Send {
    /// Where `path` is, for messages.
    fn location(&self, path: &str) -> PathBuf;

    /// Reads a whole file; `None` if it does not exist.
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>>;

    /// Reads `len` bytes of a file starting at `offset`.
    fn read_range(&self, path: &str, offset: u64, len: u64) -> Result<Vec<u8>>;

    /// The names of the entries directly in a folder; empty if it does not
    /// exist.
    fn list(&self, dir: &str) -> Result<Vec<String>>;

    /// Writes a new file atomically. A file already there is left as it is:
    /// every file written this way is named by its content or id.
    fn write_new(&self, path: &str, bytes: &[u8]) -> Result<()>;

    /// Creates the folders of a new copy; a store without folders does
    /// nothing.
    fn create_dirs(&self, dirs: &[&str]) -> Result<()>;

    /// Deletes a file; one that does not exist is not an error.
    fn delete(&self, path: &str) -> Result<()>;

    fn read_ref(&self, name: &str) -> Result<Option<ObjectId>>;

    /// The names of all refs, sorted; lock files and invalid names are
    /// left out.
    fn list_refs(&self) -> Result<Vec<String>>;

    /// Points the ref `name` at `new` only if it points at `expected`.
    fn swap_ref(&self, name: &str, expected: Option<ObjectId>, new: ObjectId) -> Result<()>;
}

/// A store that keeps the average speed of the file contents it reads and
/// writes under `rate` bytes per second (SYNC.md §2): after each read or
/// write it waits until the bytes so far fit the rate. One large file still
/// moves at full speed; the wait comes after it.
pub struct Limited {
    inner: Box<dyn Store>,
    rate: u64,
    /// When the first byte moved, and the bytes moved since.
    moved: std::sync::Mutex<Option<(std::time::Instant, u64)>>,
}

impl Limited {
    /// `rate` is in bytes per second and must not be zero.
    pub fn new(inner: Box<dyn Store>, rate: u64) -> Result<Self> {
        if rate == 0 {
            return Err(Error::InvalidRemote("a speed limit of zero".to_owned()));
        }
        Ok(Limited {
            inner,
            rate,
            moved: std::sync::Mutex::new(None),
        })
    }

    fn pace(&self, bytes: u64) {
        let wait = {
            let mut moved = self
                .moved
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let (start, total) = moved.get_or_insert_with(|| (std::time::Instant::now(), 0));
            *total = total.saturating_add(bytes);
            let due = std::time::Duration::from_secs_f64(*total as f64 / self.rate as f64);
            due.saturating_sub(start.elapsed())
        };
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }
}

impl Store for Limited {
    fn location(&self, path: &str) -> PathBuf {
        self.inner.location(path)
    }

    fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let data = self.inner.read(path)?;
        self.pace(data.as_ref().map_or(0, |d| d.len() as u64));
        Ok(data)
    }

    fn read_range(&self, path: &str, offset: u64, len: u64) -> Result<Vec<u8>> {
        let data = self.inner.read_range(path, offset, len)?;
        self.pace(data.len() as u64);
        Ok(data)
    }

    fn list(&self, dir: &str) -> Result<Vec<String>> {
        self.inner.list(dir)
    }

    fn write_new(&self, path: &str, bytes: &[u8]) -> Result<()> {
        self.inner.write_new(path, bytes)?;
        self.pace(bytes.len() as u64);
        Ok(())
    }

    fn create_dirs(&self, dirs: &[&str]) -> Result<()> {
        self.inner.create_dirs(dirs)
    }

    fn delete(&self, path: &str) -> Result<()> {
        self.inner.delete(path)
    }

    fn read_ref(&self, name: &str) -> Result<Option<ObjectId>> {
        self.inner.read_ref(name)
    }

    fn list_refs(&self) -> Result<Vec<String>> {
        self.inner.list_refs()
    }

    fn swap_ref(&self, name: &str, expected: Option<ObjectId>, new: ObjectId) -> Result<()> {
        self.inner.swap_ref(name, expected, new)
    }
}

/// A remote in a folder, such as one on an external disk. It is a complete
/// repository that also keeps reflogs.
#[derive(Debug)]
pub struct FolderStore {
    root: PathBuf,
    refs: RefStore,
    /// Held shared while the folder already holds a repository, so that
    /// garbage collection run on it directly waits (FORMAT.md §12).
    _lock: Option<RepoLock>,
}

impl FolderStore {
    pub fn open(root: &Path) -> Result<Self> {
        let lock = if root.join("config").is_file() {
            Some(RepoLock::shared(root)?)
        } else {
            None
        };
        Ok(FolderStore {
            root: root.to_path_buf(),
            refs: RefStore::new(root.join("refs"), root.join("logs"), root.join("tmp")),
            _lock: lock,
        })
    }
}

impl Store for FolderStore {
    fn location(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let path = self.location(path);
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).at(&path),
        }
    }

    fn read_range(&self, path: &str, offset: u64, len: u64) -> Result<Vec<u8>> {
        let path = self.location(path);
        let mut file = File::open(&path).at(&path)?;
        file.seek(SeekFrom::Start(offset)).at(&path)?;
        let mut bytes = vec![0u8; len as usize];
        file.read_exact(&mut bytes).at(&path)?;
        Ok(bytes)
    }

    fn list(&self, dir: &str) -> Result<Vec<String>> {
        let dir = self.location(dir);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).at(&dir),
        };
        let mut names = Vec::new();
        for entry in entries {
            names.push(entry.at(&dir)?.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        Ok(names)
    }

    fn write_new(&self, path: &str, bytes: &[u8]) -> Result<()> {
        let tmp = self.root.join("tmp");
        fsutil::ensure_dir(&tmp)?;
        fsutil::write_durable_new(&tmp, &self.location(path), bytes)
    }

    fn create_dirs(&self, dirs: &[&str]) -> Result<()> {
        dirs.iter()
            .try_for_each(|dir| fsutil::ensure_dir(&self.location(dir)))
    }

    fn delete(&self, path: &str) -> Result<()> {
        let path = self.location(path);
        match fsutil::checkpoint().and_then(|()| fs::remove_file(&path)) {
            Ok(()) => fsutil::sync_dir(fsutil::parent_of(&path)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).at(&path),
        }
    }

    fn read_ref(&self, name: &str) -> Result<Option<ObjectId>> {
        self.refs.read(name)
    }

    fn list_refs(&self) -> Result<Vec<String>> {
        Ok(self
            .refs
            .list()?
            .into_iter()
            .map(|(name, _)| name)
            .collect())
    }

    fn swap_ref(&self, name: &str, expected: Option<ObjectId>, new: ObjectId) -> Result<()> {
        self.refs.update(name, expected, Some(new))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store in memory, for the speed limit.
    #[derive(Default)]
    struct Memory(std::sync::Mutex<BTreeMap<String, Vec<u8>>>);

    impl Store for Memory {
        fn location(&self, path: &str) -> PathBuf {
            PathBuf::from(path)
        }
        fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
            Ok(self.0.lock().unwrap().get(path).cloned())
        }
        fn read_range(&self, path: &str, offset: u64, len: u64) -> Result<Vec<u8>> {
            let data = self
                .0
                .lock()
                .unwrap()
                .get(path)
                .cloned()
                .unwrap_or_default();
            Ok(data[offset as usize..(offset + len) as usize].to_vec())
        }
        fn list(&self, _: &str) -> Result<Vec<String>> {
            Ok(self.0.lock().unwrap().keys().cloned().collect())
        }
        fn write_new(&self, path: &str, bytes: &[u8]) -> Result<()> {
            self.0
                .lock()
                .unwrap()
                .insert(path.to_owned(), bytes.to_vec());
            Ok(())
        }
        fn create_dirs(&self, _: &[&str]) -> Result<()> {
            Ok(())
        }
        fn delete(&self, path: &str) -> Result<()> {
            self.0.lock().unwrap().remove(path);
            Ok(())
        }
        fn read_ref(&self, _: &str) -> Result<Option<ObjectId>> {
            Ok(None)
        }
        fn list_refs(&self) -> Result<Vec<String>> {
            Ok(Vec::new())
        }
        fn swap_ref(&self, _: &str, _: Option<ObjectId>, _: ObjectId) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_speed_limit_slows_reads_and_writes_down() {
        assert!(Limited::new(Box::new(Memory::default()), 0).is_err());
        // 40 KiB at 100 KiB/s take at least 0.4 s.
        let store = Limited::new(Box::new(Memory::default()), 100 << 10).unwrap();
        let start = std::time::Instant::now();
        store.write_new("a", &[1; 10 << 10]).unwrap();
        store.write_new("b", &[2; 10 << 10]).unwrap();
        assert_eq!(store.read("a").unwrap().unwrap().len(), 10 << 10);
        assert_eq!(store.read_range("b", 0, 10 << 10).unwrap().len(), 10 << 10);
        let took = start.elapsed();
        assert!(took >= std::time::Duration::from_millis(390), "{took:?}");
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
        // Listing and refs move no file contents and do not wait.
        let start = std::time::Instant::now();
        assert_eq!(store.list("").unwrap().len(), 2);
        assert!(store.read("missing").unwrap().is_none());
        assert!(start.elapsed() < std::time::Duration::from_millis(100));
    }

    #[test]
    fn remotes_file_round_trips_and_names_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remotes");
        assert!(read_remotes(&path).unwrap().is_empty());
        let remotes = vec![
            Remote {
                name: "disk".into(),
                url: "/mnt/disk/apeiron".into(),
            },
            Remote {
                name: "nas".into(),
                url: "/srv/apeiron".into(),
            },
        ];
        let absolute = dir.path().to_str().unwrap();
        assert!(validate_url(absolute).is_ok());
        write_remotes(dir.path(), &path, &remotes).unwrap();
        assert_eq!(read_remotes(&path).unwrap(), remotes);
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("[remote.disk]\nurl = \"/mnt/disk/apeiron\"")
        );

        assert!(validate_remote_name("disk-2").is_ok());
        for bad in ["", "a/b", ".x", "a b", "Disk"] {
            assert!(validate_remote_name(bad).is_err(), "{bad:?}");
        }
        assert!(matches!(
            validate_url("ftp://host/apeiron"),
            Err(Error::UnsupportedRemote(_))
        ));
        assert_eq!(
            RemoteUrl::parse("s3://b/x/y/?endpoint=http://h:9000&region=eu-1").unwrap(),
            RemoteUrl::S3(S3Url {
                bucket: "b".to_owned(),
                prefix: "x/y".to_owned(),
                endpoint: Some("http://h:9000".to_owned()),
                region: Some("eu-1".to_owned()),
            })
        );
        assert!(matches!(
            RemoteUrl::parse("s3://b").unwrap(),
            RemoteUrl::S3(S3Url { prefix, endpoint: None, .. }) if prefix.is_empty()
        ));
        for bad in ["s3:///x", "s3://b/x?colour=red", "s3://b?region="] {
            assert!(
                matches!(RemoteUrl::parse(bad), Err(Error::InvalidRemote(_))),
                "{bad}"
            );
        }
        let sftp = |user: Option<&str>, host: &str, port, path: &str| {
            RemoteUrl::Sftp(SftpUrl {
                user: user.map(str::to_owned),
                host: host.to_owned(),
                port,
                path: path.to_owned(),
            })
        };
        let cases = [
            (
                "sftp://nas/srv/apeiron",
                sftp(None, "nas", 22, "/srv/apeiron"),
            ),
            (
                "sftp://me@nas.local:2222/x",
                sftp(Some("me"), "nas.local", 2222, "/x"),
            ),
            ("sftp://[::1]:23/", sftp(None, "::1", 23, "/")),
        ];
        for (url, expected) in cases {
            assert_eq!(RemoteUrl::parse(url).unwrap(), expected, "{url}");
        }
        for bad in [
            "sftp://nas",
            "sftp://@nas/x",
            "sftp://:22/x",
            "sftp://nas:x/y",
        ] {
            assert!(
                matches!(RemoteUrl::parse(bad), Err(Error::InvalidRemote(_))),
                "{bad}"
            );
        }
        assert!(matches!(
            validate_url("relative/dir"),
            Err(Error::InvalidRemote(_))
        ));
    }
}

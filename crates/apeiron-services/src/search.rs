//! Finding files in snapshots and their history (SEARCH.md).

use std::collections::{HashMap, HashSet};

use apeiron_core::{EntryKind, ObjectId, Repository, Time, TreeEntry};
use serde::{Deserialize, Serialize};

use crate::control::{Control, Phase};
use crate::error::{Error, Result};
use crate::list::EntryInfo;
use crate::name::Name;

/// Files larger than this are not read for text (SEARCH.md §3).
const TEXT_LIMIT: u64 = 16 << 20;
/// Files larger than this are not given to a plugin for text (PLUGIN.md §3).
const DOCUMENT_LIMIT: u64 = 64 << 20;
/// Longest line shown for a text match, in characters.
const LINE_CHARS: usize = 200;

/// What an entry must match; every criterion given must hold (SEARCH.md §1).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Query {
    /// A name, or with `/` a whole path; `*` and `?` as wildcards, ignoring case.
    #[serde(default)]
    pub pattern: Option<String>,
    /// Text a text file must hold, ignoring case.
    #[serde(default)]
    pub text: Option<String>,
    /// Smallest size of a file, in bytes.
    #[serde(default)]
    pub larger: Option<u64>,
    /// A file must be smaller than this, in bytes.
    #[serde(default)]
    pub smaller: Option<u64>,
    /// Modified at or after this time.
    #[serde(default)]
    pub after: Option<Time>,
    /// Modified before this time.
    #[serde(default)]
    pub before: Option<Time>,
    /// Tags a file must all have, ignoring case (FORMAT.md §6.3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

impl Query {
    fn is_empty(&self) -> bool {
        self.pattern.is_none()
            && self.text.is_none()
            && self.larger.is_none()
            && self.smaller.is_none()
            && self.after.is_none()
            && self.before.is_none()
            && self.tags.is_empty()
    }

    /// Only files can match text, size and tag criteria.
    fn files_only(&self) -> bool {
        self.text.is_some()
            || self.larger.is_some()
            || self.smaller.is_some()
            || !self.tags.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchOptions {
    /// The snapshots searched.
    pub starts: Vec<ObjectId>,
    /// Also search every ancestor of `starts`.
    pub history: bool,
    pub query: Query,
    /// Most results returned.
    pub limit: usize,
    /// Results left out before the first one returned, to read the next
    /// page: the offset of the last one plus its number of results.
    pub offset: usize,
}

/// The first line of a file holding the text searched for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TextLine {
    /// Counted from 1.
    pub number: u64,
    pub text: String,
}

/// One version of a path that matched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SearchHit {
    pub path: Name,
    pub entry: EntryInfo,
    /// The newest snapshot searched that holds this version.
    pub snapshot: ObjectId,
    pub time: Time,
    pub line: Option<TextLine>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SearchOutcome {
    /// Newest snapshot first, then by path.
    pub hits: Vec<SearchHit>,
    /// More results exist than the limit allowed.
    pub truncated: bool,
    /// Number of snapshots searched.
    pub snapshots: u64,
    /// Files not read for text because they are too large.
    pub skipped: u64,
    /// Files a plugin could not read for text.
    #[serde(default)]
    pub unreadable: u64,
}

/// Reads the text inside files of some formats, such as PDF (SEARCH.md §3).
/// Implemented by the plugin host.
pub trait TextExtractor {
    /// Whether a plugin reads the text of files named `name`.
    fn reads_text(&self, name: &[u8]) -> bool;

    /// The text of the file; `None` when it holds none; a message when the
    /// plugin failed.
    fn extract(&self, name: &[u8], content: &[u8]) -> std::result::Result<Option<String>, String>;
}

/// Searches snapshots newest first, walking each folder version only once
/// per path and reporting each version of a path once (SEARCH.md §2).
pub fn search(repo: &Repository, options: &SearchOptions, ctl: &Control) -> Result<SearchOutcome> {
    search_with(repo, options, None, ctl)
}

/// [`search`] that also finds text in the files `extractor` reads.
pub fn search_with(
    repo: &Repository,
    options: &SearchOptions,
    extractor: Option<&dyn TextExtractor>,
    ctl: &Control,
) -> Result<SearchOutcome> {
    if options.query.is_empty() {
        return Err(Error::InvalidInput(
            "a search needs at least one criterion".to_owned(),
        ));
    }
    ctl.set_phase(Phase::Scanning);
    let snapshots = snapshots(repo, options, ctl)?;
    ctl.update(|p| p.items_total = Some(snapshots.len() as u64));

    let pattern = options.query.pattern.as_deref().map(|p| {
        let lower = p.to_lowercase();
        (lower.contains('/'), lower.chars().collect::<Vec<_>>())
    });
    let mut s = Searcher {
        repo,
        query: &options.query,
        pattern,
        text: options.query.text.as_deref().map(str::to_lowercase),
        extractor,
        limit: options.limit,
        skip: options.offset,
        walked: HashSet::new(),
        reported: HashSet::new(),
        texts: HashMap::new(),
        out: SearchOutcome {
            hits: Vec::new(),
            truncated: false,
            snapshots: 0,
            skipped: 0,
            unreadable: 0,
        },
        ctl,
    };
    for (id, tree, time) in snapshots {
        s.walk(&tree, &Name::default(), id, time)?;
        s.out.snapshots += 1;
        ctl.update(|p| p.items_done += 1);
        if s.out.truncated {
            break;
        }
    }
    ctl.set_phase(Phase::Done);
    Ok(s.out)
}

/// Paths in one snapshot that hold the same content (SEARCH.md §5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Duplicate {
    /// The size of each copy, in bytes.
    pub size: u64,
    /// Two or more paths, sorted.
    pub paths: Vec<Name>,
}

/// Lists the files of a snapshot whose content is at more than one path,
/// leaving out files smaller than `smallest` and empty files; the groups
/// that take the most room by their extra copies come first.
pub fn duplicates(
    repo: &Repository,
    snapshot: &ObjectId,
    smallest: u64,
    ctl: &Control,
) -> Result<Vec<Duplicate>> {
    fn walk(
        repo: &Repository,
        tree: &ObjectId,
        prefix: &Name,
        smallest: u64,
        groups: &mut HashMap<ObjectId, Duplicate>,
        ctl: &Control,
    ) -> Result<()> {
        ctl.check()?;
        for entry in repo.read_tree(tree)?.entries {
            let path = prefix.join(&entry.name);
            match &entry.kind {
                EntryKind::File {
                    size,
                    blob: Some(blob),
                } if *size >= smallest => {
                    groups
                        .entry(*blob)
                        .or_insert_with(|| Duplicate {
                            size: *size,
                            paths: Vec::new(),
                        })
                        .paths
                        .push(path);
                }
                EntryKind::Directory { tree } => walk(repo, tree, &path, smallest, groups, ctl)?,
                _ => {}
            }
        }
        Ok(())
    }
    ctl.set_phase(Phase::Scanning);
    let tree = repo.read_snapshot(snapshot)?.tree;
    let mut groups = HashMap::new();
    walk(repo, &tree, &Name::default(), smallest, &mut groups, ctl)?;
    let mut out: Vec<Duplicate> = groups
        .into_values()
        .filter(|d| d.paths.len() > 1)
        .map(|mut d| {
            d.paths.sort();
            d
        })
        .collect();
    let extra = |d: &Duplicate| d.size.saturating_mul(d.paths.len() as u64 - 1);
    out.sort_by(|a, b| extra(b).cmp(&extra(a)).then_with(|| a.paths.cmp(&b.paths)));
    ctl.set_phase(Phase::Done);
    Ok(out)
}

/// The snapshots to search with their trees and times, newest first.
fn snapshots(
    repo: &Repository,
    options: &SearchOptions,
    ctl: &Control,
) -> Result<Vec<(ObjectId, ObjectId, Time)>> {
    let mut seen = HashSet::new();
    let mut queue: Vec<ObjectId> = options.starts.clone();
    let mut out = Vec::new();
    while let Some(id) = queue.pop() {
        if !seen.insert(id) {
            continue;
        }
        ctl.check()?;
        let snapshot = repo.read_snapshot(&id)?;
        if options.history {
            queue.extend(snapshot.parents.iter().copied());
        }
        out.push((id, snapshot.tree, snapshot.time));
    }
    out.sort_by_key(|a| std::cmp::Reverse((a.2.seconds, a.2.nanos, a.0)));
    Ok(out)
}

/// What makes two entries at one path the same version.
#[derive(PartialEq, Eq, Hash)]
enum Version {
    File(Option<ObjectId>),
    /// A folder is reported once per path, whatever it holds.
    Dir,
    Link(Vec<u8>),
}

/// What reading a file for text found.
#[derive(Clone)]
enum Text {
    Found(Option<TextLine>),
    TooLarge,
}

struct Searcher<'a> {
    repo: &'a Repository,
    query: &'a Query,
    /// Whether the pattern matches whole paths, and its lowercase characters.
    pattern: Option<(bool, Vec<char>)>,
    /// Lowercase text searched for.
    text: Option<String>,
    extractor: Option<&'a dyn TextExtractor>,
    limit: usize,
    /// Results still to leave out before the page starts.
    skip: usize,
    /// Folders already walked, by path and tree.
    walked: HashSet<(Name, ObjectId)>,
    /// Versions already reported, by path.
    reported: HashSet<(Name, Version)>,
    /// What each file content holds, by blob.
    texts: HashMap<ObjectId, Text>,
    out: SearchOutcome,
    ctl: &'a Control,
}

impl Searcher<'_> {
    fn walk(
        &mut self,
        tree: &ObjectId,
        prefix: &Name,
        snapshot: ObjectId,
        time: Time,
    ) -> Result<()> {
        if !self.walked.insert((prefix.clone(), *tree)) {
            return Ok(());
        }
        self.ctl.check()?;
        for entry in self.repo.read_tree(tree)?.entries {
            let path = prefix.join(&entry.name);
            if let Some(line) = self.matches(&entry, &path)? {
                let version = match &entry.kind {
                    EntryKind::File { blob, .. } => Version::File(*blob),
                    EntryKind::Directory { .. } => Version::Dir,
                    EntryKind::Symlink { target } => Version::Link(target.clone()),
                };
                if self.reported.insert((path.clone(), version)) {
                    if self.skip > 0 {
                        // Before the page that is asked for.
                        self.skip -= 1;
                    } else {
                        if self.out.hits.len() == self.limit {
                            self.out.truncated = true;
                            return Ok(());
                        }
                        self.out.hits.push(SearchHit {
                            path: path.clone(),
                            entry: EntryInfo::from(&entry),
                            snapshot,
                            time,
                            line,
                        });
                    }
                }
            }
            if let EntryKind::Directory { tree } = &entry.kind {
                self.walk(tree, &path, snapshot, time)?;
                if self.out.truncated {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// `Some` when the entry matches, with the line holding the text if text
    /// was searched for.
    fn matches(&mut self, entry: &TreeEntry, path: &Name) -> Result<Option<Option<TextLine>>> {
        let q = self.query;
        if let Some((whole, pattern)) = &self.pattern {
            let subject = if *whole { path.as_bytes() } else { &entry.name };
            let subject: Vec<char> = String::from_utf8_lossy(subject)
                .to_lowercase()
                .chars()
                .collect();
            if !wildcard(pattern, &subject) {
                return Ok(None);
            }
        }
        if q.after.is_some() || q.before.is_some() {
            let Some(mtime) = entry.mtime else {
                return Ok(None);
            };
            let t = (mtime.seconds, mtime.nanos);
            if q.after.is_some_and(|a| t < (a.seconds, a.nanos))
                || q.before.is_some_and(|b| t >= (b.seconds, b.nanos))
            {
                return Ok(None);
            }
        }
        let (size, blob) = match &entry.kind {
            EntryKind::File { size, blob } => (*size, *blob),
            _ if q.files_only() => return Ok(None),
            _ => return Ok(Some(None)),
        };
        if q.larger.is_some_and(|l| size < l) || q.smaller.is_some_and(|s| size >= s) {
            return Ok(None);
        }
        if !q.tags.is_empty() {
            let has: Vec<String> = crate::tags::entry_tags(entry)
                .iter()
                .map(|t| t.to_lowercase())
                .collect();
            if !q
                .tags
                .iter()
                .all(|want| has.contains(&want.trim().to_lowercase()))
            {
                return Ok(None);
            }
        }
        let Some(needle) = &self.text else {
            return Ok(Some(None));
        };
        // An empty file holds no text.
        let Some(blob) = blob else {
            return Ok(None);
        };
        if !self.texts.contains_key(&blob) {
            let extractor = self.extractor.filter(|e| e.reads_text(&entry.name));
            let limit = if extractor.is_some() {
                DOCUMENT_LIMIT
            } else {
                TEXT_LIMIT
            };
            let text = if size > limit {
                self.out.skipped += 1;
                Text::TooLarge
            } else {
                let mut data = Vec::new();
                self.repo.read_file(&blob, &mut data)?;
                match extractor {
                    None => Text::Found(find_line(&data, needle)),
                    Some(e) => match e.extract(&entry.name, &data) {
                        Ok(Some(text)) => Text::Found(find_line(text.as_bytes(), needle)),
                        Ok(None) => Text::Found(None),
                        Err(_) => {
                            self.out.unreadable += 1;
                            Text::Found(None)
                        }
                    },
                }
            };
            self.texts.insert(blob, text);
        }
        Ok(match self.texts.get(&blob) {
            Some(Text::Found(Some(line))) => Some(Some(line.clone())),
            _ => None,
        })
    }
}

/// The first line of a text file holding `needle` (lowercase); `None` for a
/// file that is not text (SEARCH.md §3).
fn find_line(data: &[u8], needle: &str) -> Option<TextLine> {
    if data.contains(&0) {
        return None;
    }
    let text = std::str::from_utf8(data).ok()?;
    text.lines().enumerate().find_map(|(i, line)| {
        line.to_lowercase().contains(needle).then(|| TextLine {
            number: i as u64 + 1,
            text: line.trim_end().chars().take(LINE_CHARS).collect(),
        })
    })
}

/// Whether a file name matches a pattern such as `*.txt`, ignoring case
/// (SEARCH.md §1).
pub fn name_matches(pattern: &str, name: &[u8]) -> bool {
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let name: Vec<char> = String::from_utf8_lossy(name)
        .to_lowercase()
        .chars()
        .collect();
    wildcard(&pattern, &name)
}

/// Whether `subject` matches `pattern`, where `*` stands for any characters
/// and `?` for one.
pub(crate) fn wildcard(pattern: &[char], subject: &[char]) -> bool {
    let (mut p, mut s) = (0, 0);
    // Where the last `*` was, and the subject position it was tried at.
    let mut star: Option<(usize, usize)> = None;
    while s < subject.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, s));
                p += 1;
            }
            Some(&c) if c == '?' || c == subject[s] => {
                p += 1;
                s += 1;
            }
            _ => match star {
                Some((sp, ss)) => {
                    p = sp + 1;
                    s = ss + 1;
                    star = Some((sp, ss + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// The total size of the files below `tree`; `known` keeps the sizes of
/// trees already counted.
pub fn tree_size(
    repo: &Repository,
    tree: &ObjectId,
    known: &mut HashMap<ObjectId, u64>,
) -> Result<u64> {
    if let Some(&size) = known.get(tree) {
        return Ok(size);
    }
    let mut size = 0;
    for entry in repo.read_tree(tree)?.entries {
        size += match entry.kind {
            EntryKind::File { size, .. } => size,
            EntryKind::Directory { tree } => tree_size(repo, &tree, known)?,
            EntryKind::Symlink { .. } => 0,
        };
    }
    known.insert(*tree, size);
    Ok(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pattern: &str, subject: &str) -> bool {
        let p: Vec<char> = pattern.chars().collect();
        let s: Vec<char> = subject.chars().collect();
        wildcard(&p, &s)
    }

    #[test]
    fn wildcards() {
        assert!(m("*.txt", "a.txt"));
        assert!(m("*.txt", ".txt"));
        assert!(!m("*.txt", "a.txt.bak"));
        assert!(m("a?c", "abc"));
        assert!(!m("a?c", "ac"));
        assert!(m("*a*b*", "xxaxxbxx"));
        assert!(!m("*a*b", "xxbxxa"));
        assert!(m("docs/*.md", "docs/sub/x.md"));
        assert!(m("*", ""));
        assert!(!m("a", ""));
    }

    #[test]
    fn text_lines() {
        let line = find_line(b"first\nSecond Line\r\nsecond again\n", "second");
        assert_eq!(
            line,
            Some(TextLine {
                number: 2,
                text: "Second Line".to_owned()
            })
        );
        assert_eq!(find_line(b"bin\0ary second", "second"), None);
        assert_eq!(find_line(&[0xff, b's'], "s"), None);
    }
}

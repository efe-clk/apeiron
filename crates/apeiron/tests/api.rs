//! The public API used the way an application would use it.

use std::fs;
use std::path::PathBuf;

use apeiron::{
    BackupRequest, ChangeKind, CloneRequest, DeleteRefRequest, DiffRequest, ErrorKind, KeyKind,
    ListRequest, LogRequest, Phase, Query, Repository, RestoreRequest, SearchRequest, SyncAction,
    SyncMode, SyncRequest, TransferRequest,
};

struct Setup {
    _dir: tempfile::TempDir,
    root: PathBuf,
    repo: Repository,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let repo = Repository::init(root.join("repo")).unwrap();
    fs::create_dir_all(root.join("src/sub")).unwrap();
    fs::write(root.join("src/a.txt"), b"first").unwrap();
    fs::write(root.join("src/sub/b.txt"), b"second").unwrap();
    Setup {
        _dir: dir,
        root,
        repo,
    }
}

fn backup(s: &Setup, message: &str) -> apeiron::BackupReport {
    let mut request = BackupRequest::new(s.root.join("src"), "main");
    request.message = Some(message.to_owned());
    let job = s.repo.backup(request).unwrap();
    let report = job.wait().unwrap();
    assert!(report.warnings.is_empty());
    report
}

#[test]
fn backup_log_list_diff_restore_verify() {
    let s = setup();
    let first = backup(&s, "one");
    fs::write(s.root.join("src/a.txt"), b"changed").unwrap();
    let second = backup(&s, "two");
    assert_eq!(second.parent, Some(first.snapshot));

    let page = s
        .repo
        .log(&LogRequest {
            start: "main".into(),
            limit: 1,
            grep: None,
        })
        .unwrap();
    assert_eq!(page.snapshots[0].id, second.snapshot);
    assert_eq!(page.snapshots[0].message.as_deref(), Some("two"));
    assert_eq!(page.next, Some(first.snapshot));
    let all = s
        .repo
        .log(&LogRequest {
            start: "main".into(),
            limit: 10,
            grep: None,
        })
        .unwrap();
    assert_eq!(all.snapshots.len(), 2);
    assert_eq!(all.next, None);
    let found = s
        .repo
        .log(&LogRequest {
            start: "main".into(),
            limit: 10,
            grep: Some("ONE".into()),
        })
        .unwrap();
    assert_eq!(found.snapshots.len(), 1);
    assert_eq!(found.snapshots[0].id, first.snapshot);

    let entries = s
        .repo
        .list(&ListRequest {
            snapshot: "main~1".into(),
            path: "sub".into(),
        })
        .unwrap();
    assert_eq!(entries[0].name.to_string(), "b.txt");

    let changes = s
        .repo
        .diff(&DiffRequest {
            from: "main~1".into(),
            to: "main".into(),
        })
        .unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        (changes[0].path.to_string(), changes[0].kind),
        ("a.txt".into(), ChangeKind::Modified)
    );

    let target = s.root.join("restored");
    let job = s
        .repo
        .restore(RestoreRequest {
            snapshot: "main~1".into(),
            target: target.clone(),
            path: Default::default(),
            overwrite: false,
        })
        .unwrap();
    let report = job.wait().unwrap();
    assert_eq!(report.files, 2);
    assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"first");

    let job = s
        .repo
        .export(apeiron::ExportRequest {
            snapshot: "main".into(),
            output: s.root.join("out.7z"),
            format: None,
            path: Default::default(),
            split: None,
        })
        .unwrap();
    assert_eq!(job.wait().unwrap().files, 2);
    let err = s
        .repo
        .export(apeiron::ExportRequest {
            snapshot: "main".into(),
            output: s.root.join("out.rar"),
            format: None,
            path: Default::default(),
            split: None,
        })
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::InvalidInput);

    let job = s.repo.verify().unwrap();
    assert!(job.wait().unwrap().is_ok());
    let test = s
        .repo
        .restore_test(apeiron::RestoreTestRequest::new("main"))
        .unwrap()
        .wait()
        .unwrap();
    assert!(test.is_ok());
    assert_eq!(test.files, 2);

    let reopened = Repository::open(s.repo.path()).unwrap();
    assert_eq!(reopened.refs().unwrap()[0].snapshot, second.snapshot);
    assert_eq!(reopened.reflog("main").unwrap().len(), 2);
}

#[test]
fn snapshot_specs() {
    let s = setup();
    let first = backup(&s, "one");
    let hex = first.snapshot.to_hex();
    assert_eq!(s.repo.resolve("main").unwrap(), first.snapshot);
    assert_eq!(s.repo.resolve(&hex).unwrap(), first.snapshot);
    assert_eq!(s.repo.resolve(&hex[..8]).unwrap(), first.snapshot);
    assert_eq!(
        s.repo.resolve(&format!("{}~0", &hex[..10])).unwrap(),
        first.snapshot
    );

    let kind = |spec: &str| s.repo.resolve(spec).unwrap_err().kind;
    assert_eq!(kind("main~1"), ErrorKind::NotFound);
    assert_eq!(kind("other"), ErrorKind::NotFound);
    assert_eq!(kind("Main!"), ErrorKind::InvalidInput);
    assert_eq!(kind("main~x"), ErrorKind::InvalidInput);
    let wrong_prefix = if hex.starts_with('0') {
        "11111111"
    } else {
        "00000000"
    };
    assert_eq!(kind(wrong_prefix), ErrorKind::NotFound);
}

#[test]
fn progress_reaches_done_and_errors_are_typed() {
    let s = setup();
    let job = s
        .repo
        .backup(BackupRequest::new(s.root.join("src"), "main"))
        .unwrap();
    let mut job = job;
    while !job.is_finished() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let progress = job.progress();
    assert_eq!(progress.phase, Phase::Done);
    assert_eq!(progress.items_total, Some(2));
    let report = job.wait().unwrap();

    let err = s
        .repo
        .restore(RestoreRequest {
            snapshot: "main".into(),
            target: s.root.join("src"),
            path: Default::default(),
            overwrite: false,
        })
        .unwrap()
        .wait()
        .unwrap_err();
    assert_eq!((err.kind, err.code), (ErrorKind::AlreadyExists, 3));
    let json = serde_json::to_value(&err).unwrap();
    assert_eq!(json["code"], 3);
    assert_eq!(json["kind"], "already_exists");

    let stale = apeiron::ObjectId::from_bytes([1; 32]);
    let err = s
        .repo
        .delete_ref(&DeleteRefRequest {
            name: "main".into(),
            expected: stale,
        })
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Conflict);
    s.repo
        .delete_ref(&DeleteRefRequest {
            name: "main".into(),
            expected: report.snapshot,
        })
        .unwrap();
    assert!(s.repo.refs().unwrap().is_empty());

    // The deleted ref's snapshot stays while its reflog line is recent.
    let keep = s
        .repo
        .gc(apeiron::GcRequest::default())
        .unwrap()
        .wait()
        .unwrap();
    assert_eq!(keep.removed_objects, 0);
    {
        let _reader = apeiron_core::RepoLock::shared(s.repo.path()).unwrap();
        let err = s
            .repo
            .gc(apeiron::GcRequest::default())
            .unwrap()
            .wait()
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::Locked);
    }
    let request = apeiron::GcRequest {
        keep_reflog_days: 0,
        dry_run: false,
    };
    let gone = s.repo.gc(request).unwrap().wait().unwrap();
    assert!(gone.removed_objects > 0);
    assert_eq!(
        s.repo.resolve(&report.snapshot.to_hex()).unwrap_err().kind,
        ErrorKind::NotFound
    );
    assert!(s.repo.repair().unwrap().removed_locks.is_empty());

    assert_eq!(
        Repository::open(s.root.join("nothing")).unwrap_err().kind,
        ErrorKind::InvalidInput
    );
}

#[test]
fn requests_and_results_round_trip_as_json() {
    let s = setup();
    let report = backup(&s, "one");
    let json = serde_json::to_string(&report).unwrap();
    assert!(json.contains(&report.snapshot.to_hex()));
    assert_eq!(
        serde_json::from_str::<apeiron::BackupReport>(&json).unwrap(),
        report
    );

    let request: BackupRequest =
        serde_json::from_str(r#"{"source": "/data", "ref": "backup/home"}"#).unwrap();
    assert_eq!(request.ref_name, "backup/home");
    let request: RestoreRequest =
        serde_json::from_str(r#"{"snapshot": "main", "target": "/tmp/x"}"#).unwrap();
    assert!(request.path.as_bytes().is_empty());
}

#[test]
fn encrypted_repository_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/a.txt"), b"private").unwrap();
    let err = Repository::init_encrypted(root.join("empty-pw"), "").unwrap_err();
    assert_eq!(err.kind, ErrorKind::InvalidInput);
    let (repo, recovery) = Repository::init_encrypted(root.join("repo"), "pw").unwrap();
    assert!(repo.info().encrypted);
    let job = repo
        .backup(BackupRequest::new(root.join("src"), "main"))
        .unwrap();
    job.wait().unwrap();

    let err = Repository::open(root.join("repo")).unwrap_err();
    assert_eq!((err.kind, err.code), (ErrorKind::Key, 12));
    let err = Repository::unlock(root.join("repo"), "nope").unwrap_err();
    assert_eq!(err.kind, ErrorKind::Key);

    let repo = Repository::unlock(root.join("repo"), &recovery).unwrap();
    let target = root.join("out");
    let job = repo
        .restore(RestoreRequest {
            snapshot: "main".into(),
            target: target.clone(),
            path: Default::default(),
            overwrite: false,
        })
        .unwrap();
    job.wait().unwrap();
    assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"private");
    assert!(repo.verify().unwrap().wait().unwrap().is_ok());
}

#[test]
fn change_the_password_of_an_encrypted_repository() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("repo");
    let (repo, _) = Repository::init_encrypted(&path, "old").unwrap();
    let keys = repo.keys().unwrap();
    assert_eq!(keys.len(), 2);
    let old = keys.iter().find(|k| k.current).unwrap();
    assert_eq!(old.kind, KeyKind::Password);

    assert_eq!(
        repo.add_password("").unwrap_err().kind,
        ErrorKind::InvalidInput
    );
    let added = repo.add_password("new").unwrap();
    assert_eq!(added.recovery_key, None);
    repo.remove_key(&old.id[..6]).unwrap();
    assert_eq!(
        Repository::unlock(&path, "old").unwrap_err().kind,
        ErrorKind::Key
    );
    let repo = Repository::unlock(&path, "new").unwrap();
    assert!(
        repo.keys()
            .unwrap()
            .iter()
            .any(|k| k.current && k.id == added.id)
    );

    let recovery = repo.add_recovery_key().unwrap();
    Repository::unlock(&path, &recovery.recovery_key.unwrap()).unwrap();
    assert_eq!(repo.remove_key("").unwrap_err().kind, ErrorKind::NotFound);
    assert_eq!(repo.remove_key("zz").unwrap_err().kind, ErrorKind::NotFound);

    let plain = Repository::init(dir.path().join("plain")).unwrap();
    assert_eq!(plain.keys().unwrap_err().kind, ErrorKind::InvalidInput);
}

#[test]
fn push_and_pull_through_a_folder_remote() {
    let s = setup();
    let first = backup(&s, "one");
    let disk = s.root.join("disk");
    assert_eq!(
        s.repo.add_remote("Disk", "x").unwrap_err().kind,
        ErrorKind::InvalidInput
    );
    assert_eq!(
        s.repo.add_remote("cloud", "ftp://host/x").unwrap_err().kind,
        ErrorKind::Unsupported
    );
    // Only encrypted data goes over the network.
    s.repo.add_remote("nas", "sftp://nas.invalid/srv").unwrap();
    let err = s
        .repo
        .push(TransferRequest::new("nas", "main"))
        .unwrap()
        .wait()
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::InvalidInput);
    s.repo.remove_remote("nas").unwrap();
    s.repo.add_remote("cloud", "s3://bucket/x").unwrap();
    let err = s
        .repo
        .push(TransferRequest::new("cloud", "main"))
        .unwrap()
        .wait()
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::InvalidInput);
    s.repo.remove_remote("cloud").unwrap();
    let remote = s.repo.add_remote("disk", disk.to_str().unwrap()).unwrap();
    assert_eq!(s.repo.remotes().unwrap(), vec![remote]);
    assert_eq!(
        s.repo.add_remote("disk", "y").unwrap_err().kind,
        ErrorKind::AlreadyExists
    );

    let request = || TransferRequest::new("disk", "main");
    let report = s.repo.push(request()).unwrap().wait().unwrap();
    assert_eq!((report.snapshot, report.previous), (first.snapshot, None));

    // A second copy made from the disk pulls what the first one pushes.
    fs::write(s.root.join("src/a.txt"), b"changed").unwrap();
    let second = backup(&s, "two");
    s.repo.push(request()).unwrap().wait().unwrap();
    let copy = s.root.join("copy");
    copy_dir(&disk, &copy);
    let copy = Repository::open(&copy).unwrap();
    copy.add_remote("disk", disk.to_str().unwrap()).unwrap();
    let report = copy.pull(request()).unwrap().wait().unwrap();
    assert_eq!(report.objects, 0);
    assert_eq!(copy.resolve("main").unwrap(), second.snapshot);

    fs::write(s.root.join("src/a.txt"), b"again").unwrap();
    let third = backup(&s, "three");
    s.repo.push(request()).unwrap().wait().unwrap();
    let report = copy.pull(request()).unwrap().wait().unwrap();
    assert_eq!(report.snapshot, third.snapshot);
    assert!(report.objects > 0);
    assert_eq!(copy.resolve("main").unwrap(), third.snapshot);

    let err = copy
        .pull(TransferRequest::new("nowhere", "main"))
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::NotFound);
    s.repo.remove_remote("disk").unwrap();
    assert!(s.repo.remotes().unwrap().is_empty());
}

#[test]
fn clone_makes_a_second_copy_that_knows_its_origin() {
    let s = setup();
    let first = backup(&s, "one");
    let disk = s.root.join("disk");
    s.repo.add_remote("disk", disk.to_str().unwrap()).unwrap();
    s.repo
        .push(TransferRequest::new("disk", "main"))
        .unwrap()
        .wait()
        .unwrap();

    let path = s.root.join("copy");
    let request = CloneRequest {
        url: disk.to_str().unwrap().to_owned(),
        path: path.clone(),
        secret: None,
        rate: None,
    };
    let job = Repository::clone_from(request.clone()).unwrap();
    let report = job.wait().unwrap();
    assert_eq!(report.refs.len(), 1);
    assert_eq!(report.refs[0].name, "main");
    assert_eq!(report.refs[0].report.snapshot, first.snapshot);
    assert!(report.refs[0].report.objects > 0);
    let copy = Repository::open(&path).unwrap();
    assert_eq!(copy.resolve("main").unwrap(), first.snapshot);
    let origin = &copy.remotes().unwrap()[0];
    assert_eq!(
        (origin.name.as_str(), origin.url.as_str()),
        ("origin", disk.to_str().unwrap())
    );
    let report = copy
        .pull(TransferRequest::new("origin", "main"))
        .unwrap()
        .wait()
        .unwrap();
    assert_eq!(report.objects, 0);

    let err = Repository::clone_from(request).unwrap().wait().unwrap_err();
    assert_eq!(err.kind, ErrorKind::InvalidInput);
}

#[test]
fn sync_names_its_ref_after_the_folder() {
    let s = setup();
    let folder = s.root.join("My Docs");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a.txt"), b"a").unwrap();
    s.repo
        .add_remote("hub", s.root.join("hub").to_str().unwrap())
        .unwrap();
    let report = s
        .repo
        .sync(SyncRequest::new(&folder, "hub"))
        .unwrap()
        .wait()
        .unwrap();
    assert_eq!(report.ref_name, "sync/my-docs");
    assert_eq!(report.action, SyncAction::Sent);
    assert!(report.pushed.is_some());
    assert_eq!(
        s.repo.resolve("sync/my-docs").unwrap(),
        report.snapshot.unwrap()
    );

    let mut request = SyncRequest::new(&folder, "hub");
    request.mode = SyncMode::Receive;
    let report = s.repo.sync(request).unwrap().wait().unwrap();
    assert_eq!(report.action, SyncAction::UpToDate);
    let err = s
        .repo
        .sync(SyncRequest::new(&folder, "nowhere"))
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::NotFound);
}

fn copy_dir(src: &std::path::Path, dest: &std::path::Path) {
    fs::create_dir_all(dest).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &dest.join(entry.file_name()));
        } else {
            fs::copy(entry.path(), dest.join(entry.file_name())).unwrap();
        }
    }
}

#[test]
fn search_a_snapshot_and_the_history_of_every_ref() {
    let s = setup();
    backup(&s, "one");
    fs::remove_file(s.root.join("src/a.txt")).unwrap();
    backup(&s, "two");
    s.repo
        .create_ref(&apeiron::CreateRefRequest {
            name: "old".to_owned(),
            snapshot: "main~1".to_owned(),
        })
        .unwrap();

    let request: SearchRequest = serde_json::from_str(r#"{"pattern": "*.TXT"}"#).unwrap();
    assert_eq!(request.limit, 1000);
    let report = s.repo.search(request.clone()).unwrap().wait().unwrap();
    let found: Vec<String> = report.hits.iter().map(|h| h.path.to_string()).collect();
    assert_eq!(found, ["sub/b.txt"]);

    let old = SearchRequest {
        snapshot: Some("old".to_owned()),
        ..request.clone()
    };
    assert_eq!(s.repo.search(old).unwrap().wait().unwrap().hits.len(), 2);

    let history = SearchRequest {
        history: true,
        query: Query {
            text: Some("FIRST".to_owned()),
            ..Query::default()
        },
        ..request
    };
    let report = s.repo.search(history).unwrap().wait().unwrap();
    assert_eq!(report.hits.len(), 1);
    assert_eq!(report.hits[0].path.to_string(), "a.txt");
    assert_eq!(report.snapshots, 2);

    let err = s
        .repo
        .search(SearchRequest::new(Query::default()))
        .unwrap()
        .wait()
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::InvalidInput);
}

#[test]
fn a_compliance_report_shows_what_is_kept_and_what_needs_attention() {
    use apeiron::{CopyKind, Level, RemoteRequest, ReportRequest};
    let s = setup();
    let first = backup(&s, "one");
    s.repo
        .create_ref(&apeiron::CreateRefRequest {
            name: "archive/a".to_owned(),
            snapshot: "main".to_owned(),
        })
        .unwrap();
    s.repo.add_retention("archive/*", 365).unwrap();

    // One copy, not encrypted: two warnings, no problem.
    let report = s
        .repo
        .report(ReportRequest::default())
        .unwrap()
        .wait()
        .unwrap();
    let texts: Vec<&str> = report.findings.iter().map(|f| f.text.as_str()).collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(report.findings.iter().all(|f| f.level == Level::Warning));
    assert!(!report.has_problems());
    assert_eq!(report.refs.len(), 2);
    let archive = &report.refs[0];
    assert_eq!(
        (archive.name.as_str(), archive.snapshot, archive.snapshots),
        ("archive/a", first.snapshot, 1)
    );
    assert_eq!(archive.retention_days, Some(365));
    assert_eq!(report.refs[1].retention_days, None);
    assert!(!archive.stale && report.verify.is_none());

    // A remote that has `main` only, one snapshot behind.
    let disk = s.root.join("disk");
    s.repo.add_remote("disk", disk.to_str().unwrap()).unwrap();
    s.repo
        .push(TransferRequest::new("disk", "main"))
        .unwrap()
        .wait()
        .unwrap();
    fs::write(s.root.join("src/a.txt"), b"changed").unwrap();
    backup(&s, "two");
    let request = ReportRequest {
        verify: true,
        remotes: true,
        stale_days: 7,
    };
    let report = s.repo.report(request.clone()).unwrap().wait().unwrap();
    let states: Vec<CopyKind> = report.refs.iter().map(|r| r.copies[0].state).collect();
    assert_eq!(states, [CopyKind::Missing, CopyKind::Behind]);
    assert!(report.verify.as_ref().unwrap().is_ok());
    assert!(report.has_problems());
    assert_eq!(report.findings[0].level, Level::Problem);
    assert_eq!(report.refs[1].snapshots, 2);

    // Once every ref is pushed, the copies are current.
    s.repo
        .push_all(RemoteRequest {
            remote: "disk".to_owned(),
            rate: None,
        })
        .unwrap()
        .wait()
        .unwrap();
    let report = s.repo.report(request).unwrap().wait().unwrap();
    assert!(
        report
            .refs
            .iter()
            .all(|r| r.copies[0].state == CopyKind::Current)
    );
    assert!(!report.has_problems(), "{:?}", report.findings);

    // A remote that does not answer is a problem of its own.
    s.repo.add_remote("lost", "sftp://nas.invalid/srv").unwrap();
    let report = s
        .repo
        .report(ReportRequest {
            remotes: true,
            ..ReportRequest::default()
        })
        .unwrap()
        .wait()
        .unwrap();
    assert!(report.remotes[1].error.is_some());
    assert!(report.has_problems());
}

/// A review is opened, commented on, approved by someone else and merged;
/// a new snapshot on the branch asks for a new approval (REVIEW.md §2).
#[test]
fn a_review_is_approved_and_merged() {
    use apeiron::{
        MergeReviewRequest, OpenReviewRequest, ReviewAction, ReviewNoteRequest, ReviewState,
        ReviewsRequest,
    };
    let s = setup();
    backup(&s, "first");
    s.repo
        .create_ref(&apeiron::CreateRefRequest {
            name: "draft".to_owned(),
            snapshot: "main".to_owned(),
        })
        .unwrap();
    fs::write(s.root.join("src/a.txt"), b"changed").unwrap();
    let mut request = BackupRequest::new(s.root.join("src"), "draft");
    request.message = Some("change a".to_owned());
    s.repo.backup(request.clone()).unwrap().wait().unwrap();

    let opened = s
        .repo
        .open_review(&OpenReviewRequest {
            from: "draft".to_owned(),
            into: "main".to_owned(),
            title: "Change a".to_owned(),
            text: Some("Please look".to_owned()),
            author: Some("ayse".to_owned()),
        })
        .unwrap();
    assert_eq!(opened.state, ReviewState::Open);
    assert!(!opened.ready);
    let note = |action, author: &str, text: Option<&str>| ReviewNoteRequest {
        id: opened.id[..4].to_owned(),
        action,
        text: text.map(str::to_owned),
        path: None,
        line: None,
        author: Some(author.to_owned()),
    };
    let own = s
        .repo
        .note_review(&note(ReviewAction::Approve, "ayse", None));
    assert_eq!(own.unwrap_err().kind, ErrorKind::InvalidInput);
    let merge = MergeReviewRequest {
        id: opened.id.clone(),
        message: None,
        author: Some("ayse".to_owned()),
    };
    assert_eq!(
        s.repo.merge_review(&merge).unwrap_err().kind,
        ErrorKind::Conflict
    );

    s.repo
        .note_review(&note(ReviewAction::RequestChanges, "mehmet", Some("b too")))
        .unwrap();
    fs::write(s.root.join("src/sub/b.txt"), b"changed too").unwrap();
    s.repo.backup(request).unwrap().wait().unwrap();
    let review = s
        .repo
        .note_review(&note(ReviewAction::Approve, "mehmet", None))
        .unwrap();
    assert_eq!(review.approvals, ["mehmet"]);
    assert!(review.ready);

    // A new snapshot on the branch needs a new approval.
    fs::write(s.root.join("src/c.txt"), b"late").unwrap();
    let mut late = BackupRequest::new(s.root.join("src"), "draft");
    late.message = Some("late".to_owned());
    s.repo.backup(late).unwrap().wait().unwrap();
    assert!(!s.repo.review(&opened.id).unwrap().ready);
    s.repo
        .note_review(&note(ReviewAction::Approve, "mehmet", None))
        .unwrap();

    let merged = s.repo.merge_review(&merge).unwrap();
    assert_eq!(merged.review.state, ReviewState::Merged);
    assert_eq!(
        s.repo.resolve("main").unwrap(),
        s.repo.resolve("draft").unwrap()
    );
    assert!(
        s.repo
            .reviews(&ReviewsRequest::default())
            .unwrap()
            .is_empty()
    );
    let all = s.repo.reviews(&ReviewsRequest { all: true }).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].events.len(), 5);
    let again = s
        .repo
        .note_review(&note(ReviewAction::Close, "mehmet", None));
    assert_eq!(again.unwrap_err().kind, ErrorKind::Conflict);
    s.repo
        .note_review(&note(ReviewAction::Comment, "mehmet", Some("thanks")))
        .unwrap();
}

/// A rule lets `main` change only by merging a review with two approvals,
/// and a comment names a line of a file (REVIEW.md §2.1).
#[test]
fn a_rule_asks_for_approvals_before_a_ref_changes() {
    use apeiron::{
        MergeReviewRequest, OpenReviewRequest, RequireReviewRequest, ReviewAction,
        ReviewNoteRequest,
    };
    let s = setup();
    backup(&s, "first");
    s.repo
        .create_ref(&apeiron::CreateRefRequest {
            name: "draft".to_owned(),
            snapshot: "main".to_owned(),
        })
        .unwrap();
    let require = |refs: &str, approvals| RequireReviewRequest {
        refs: refs.to_owned(),
        approvals,
        author: Some("admin".to_owned()),
    };
    let rules = s.repo.require_review(&require("ma*", 2)).unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(
        s.repo
            .require_review(&require("apeiron/*", 1))
            .unwrap_err()
            .kind,
        ErrorKind::InvalidInput
    );

    // Backups, merges and ref changes of main are refused.
    fs::write(s.root.join("src/a.txt"), b"changed").unwrap();
    let refused = s
        .repo
        .backup(BackupRequest::new(s.root.join("src"), "main"));
    assert_eq!(refused.err().unwrap().kind, ErrorKind::Conflict);
    s.repo
        .backup(BackupRequest::new(s.root.join("src"), "draft"))
        .unwrap()
        .wait()
        .unwrap();
    let direct = apeiron::MergeRequest {
        from: "draft".to_owned(),
        into: "main".to_owned(),
        message: None,
        author: None,
        dry_run: false,
    };
    assert_eq!(s.repo.merge(&direct).unwrap_err().kind, ErrorKind::Conflict);
    // A dry run only looks.
    s.repo
        .merge(&apeiron::MergeRequest {
            dry_run: true,
            ..direct.clone()
        })
        .unwrap();
    let main = s.repo.resolve("main").unwrap();
    let delete = s.repo.delete_ref(&apeiron::DeleteRefRequest {
        name: "main".to_owned(),
        expected: main,
    });
    assert_eq!(delete.unwrap_err().kind, ErrorKind::Conflict);

    let opened = s
        .repo
        .open_review(&OpenReviewRequest {
            from: "draft".to_owned(),
            into: "main".to_owned(),
            title: "Change a".to_owned(),
            text: None,
            author: Some("ayse".to_owned()),
        })
        .unwrap();
    assert_eq!(opened.required, 2);
    let note = |action, author: &str, path: Option<&str>, line| ReviewNoteRequest {
        id: opened.id.clone(),
        action,
        text: Some("ok".to_owned()),
        path: path.map(str::to_owned),
        line,
        author: Some(author.to_owned()),
    };
    let lined = s
        .repo
        .note_review(&note(
            ReviewAction::Comment,
            "mehmet",
            Some("a.txt"),
            Some(3),
        ))
        .unwrap();
    assert_eq!(lined.events[1].line, Some(3));
    for (path, line) in [(None, Some(3)), (Some("a.txt"), Some(0))] {
        let bad = s
            .repo
            .note_review(&note(ReviewAction::Comment, "mehmet", path, line));
        assert_eq!(bad.unwrap_err().kind, ErrorKind::InvalidInput);
    }
    let one = s
        .repo
        .note_review(&note(ReviewAction::Approve, "mehmet", None, None))
        .unwrap();
    assert!(!one.ready, "one approval of two");
    let merge = MergeReviewRequest {
        id: opened.id.clone(),
        message: None,
        author: Some("ayse".to_owned()),
    };
    assert_eq!(
        s.repo.merge_review(&merge).unwrap_err().kind,
        ErrorKind::Conflict
    );
    let two = s
        .repo
        .note_review(&note(ReviewAction::Approve, "zeynep", None, None))
        .unwrap();
    assert!(two.ready);
    s.repo.merge_review(&merge).unwrap();
    assert_eq!(
        s.repo.resolve("main").unwrap(),
        s.repo.resolve("draft").unwrap()
    );

    // With the rule removed, main changes as before.
    assert!(
        s.repo
            .require_review(&require("ma*", 0))
            .unwrap()
            .is_empty()
    );
    s.repo
        .backup(BackupRequest::new(s.root.join("src"), "main"))
        .unwrap()
        .wait()
        .unwrap();
}

#[test]
fn a_file_is_read_from_any_offset() {
    let s = setup();
    // Several chunks: pseudo-random bytes do not shrink and cut at their own
    // boundaries.
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let data: Vec<u8> = (0..6 << 20)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect();
    fs::write(s.root.join("src/big.bin"), &data).unwrap();
    backup(&s, "big");
    let mut reader = s
        .repo
        .open_file(&ListRequest {
            snapshot: "main".to_owned(),
            path: "big.bin".into(),
        })
        .unwrap();
    assert_eq!(reader.size(), data.len() as u64);
    for (offset, len) in [
        (0, 10),
        (1_500_000, 3_000_000),
        (data.len() - 5, 100),
        (data.len(), 10),
    ] {
        let mut buf = vec![0; len];
        let n = reader.read_at(offset as u64, &mut buf).unwrap();
        let end = (offset + len).min(data.len());
        assert_eq!(n, end - offset);
        assert_eq!(&buf[..n], &data[offset..end]);
    }
}

/// A remote is read in place: its cache holds no pack, files come from the
/// remote, and a later backup there shows at the next opening (MOUNT.md
/// §2.1).
#[test]
fn a_remote_is_read_without_a_copy() {
    use apeiron::OpenRemoteRequest;
    let s = setup();
    backup(&s, "first");
    let cache = s.root.join("cache");
    let request = OpenRemoteRequest {
        url: s.root.join("repo").to_string_lossy().into_owned(),
        cache: cache.clone(),
        secret: None,
        rate: None,
    };
    let remote = Repository::open_remote(request.clone()).unwrap();
    assert_eq!(
        remote.resolve("main").unwrap(),
        s.repo.resolve("main").unwrap()
    );
    let mut data = Vec::new();
    remote
        .read_file(
            &ListRequest {
                snapshot: "main".to_owned(),
                path: "sub/b.txt".into(),
            },
            &mut data,
        )
        .unwrap();
    assert_eq!(data, b"second");
    let packs = walk(&cache.join("packs"));
    assert!(packs.is_empty(), "no pack is copied: {packs:?}");

    fs::write(s.root.join("src/a.txt"), b"later").unwrap();
    backup(&s, "second");
    let again = Repository::open_remote(request).unwrap();
    assert_eq!(
        again.resolve("main").unwrap(),
        s.repo.resolve("main").unwrap()
    );
    assert_eq!(
        again
            .log(&LogRequest {
                start: "main".to_owned(),
                limit: 10,
                grep: None,
            })
            .unwrap()
            .snapshots
            .len(),
        2
    );

    // Another repository at the same cache replaces it.
    let other = Repository::init(s.root.join("other")).unwrap();
    other
        .backup(BackupRequest::new(s.root.join("src/sub"), "elsewhere"))
        .unwrap()
        .wait()
        .unwrap();
    let replaced = Repository::open_remote(OpenRemoteRequest {
        url: s.root.join("other").to_string_lossy().into_owned(),
        cache: cache.clone(),
        secret: None,
        rate: None,
    })
    .unwrap();
    let refs: Vec<String> = replaced
        .refs()
        .unwrap()
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert_eq!(refs, ["elsewhere"]);
}

/// The files under a folder, at any depth.
fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}

/// A folder's entries and search results come page by page (API.md §4).
#[test]
fn listings_and_search_results_come_in_pages() {
    use apeiron::{ListPageRequest, Query};
    let s = setup();
    for i in 0..5 {
        fs::write(s.root.join(format!("src/f{i}.txt")), format!("note {i}")).unwrap();
    }
    backup(&s, "many");
    let mut names = Vec::new();
    let mut after = None;
    loop {
        let page = s
            .repo
            .list_page(&ListPageRequest {
                snapshot: "main".to_owned(),
                path: Default::default(),
                after: after.clone(),
                limit: 2,
            })
            .unwrap();
        assert!(page.entries.len() <= 2);
        names.extend(page.entries.iter().map(|e| e.name.to_string()));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(
        names,
        [
            "a.txt", "f0.txt", "f1.txt", "f2.txt", "f3.txt", "f4.txt", "sub"
        ]
    );

    let query = Query {
        text: Some("note".to_owned()),
        ..Query::default()
    };
    let all = s
        .repo
        .search(SearchRequest::new(query.clone()))
        .unwrap()
        .wait()
        .unwrap();
    assert_eq!(all.hits.len(), 5);
    let mut paged = Vec::new();
    let mut offset = 0;
    loop {
        let mut request = SearchRequest::new(query.clone());
        request.limit = 2;
        request.offset = offset;
        let page = s.repo.search(request).unwrap().wait().unwrap();
        offset += page.hits.len();
        paged.extend(page.hits.into_iter().map(|h| h.path));
        if !page.truncated {
            break;
        }
    }
    assert_eq!(
        paged,
        all.hits.into_iter().map(|h| h.path).collect::<Vec<_>>()
    );
}

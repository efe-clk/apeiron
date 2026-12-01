//! `apeiron mcp` (AGENTS.md §4): a Model Context Protocol server on
//! standard input and output, so an AI agent can read the history of a
//! repository: refs, snapshots, files, differences and search. With
//! `--write` it may also record and undo checkpoints, make a branch and
//! restore files; the tools go through `apeiron::json` and the public API,
//! as every interface does.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use apeiron::{ListRequest, Repository};
use serde_json::{Value, json};

/// The protocol versions this server speaks, newest first.
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// At most this much of a file is given to the agent.
const FILE_LIMIT: u64 = 256 * 1024;

fn tools(write: bool) -> Value {
    let text = |d: &str| json!({"type": "string", "description": d});
    let snapshot =
        text("A snapshot: a ref such as backup/documents, ref~1 for the one before, or an id");
    let folder = text("A folder on this computer; relative to where the server runs");
    let reading = json!({"readOnlyHint": true, "openWorldHint": false});
    let mut tools = json!([
        {"name": "refs", "description": "The refs of the repository: backups, branches, checkpoints, each with the snapshot it points to.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "log", "description": "The snapshots of a ref, newest first, with time, message and id.",
         "inputSchema": {"type": "object", "properties": {
            "start": snapshot,
            "limit": {"type": "integer", "description": "How many, 20 by default"},
            "grep": text("Only snapshots whose message, author, host or metadata hold this text")},
            "required": ["start"]}},
        {"name": "list", "description": "The files and folders inside a snapshot at a path.",
         "inputSchema": {"type": "object", "properties": {
            "snapshot": snapshot, "path": text("A path inside the snapshot; empty for its root")},
            "required": ["snapshot"]}},
        {"name": "read_file", "description": "The content of a file in a snapshot, as text; at most 256 KiB.",
         "inputSchema": {"type": "object", "properties": {
            "snapshot": snapshot, "path": text("The file's path inside the snapshot")},
            "required": ["snapshot", "path"]}},
        {"name": "diff", "description": "The paths added, removed and changed from one snapshot to another.",
         "inputSchema": {"type": "object", "properties": {"from": snapshot, "to": snapshot},
            "required": ["from", "to"]}},
        {"name": "diff_text", "description": "The changed lines of text files from one snapshot to another.",
         "inputSchema": {"type": "object", "properties": {"from": snapshot, "to": snapshot},
            "required": ["from", "to"]}},
        {"name": "search", "description": "Files by name and text in a snapshot, or in its whole history.",
         "inputSchema": {"type": "object", "properties": {
            "snapshot": snapshot,
            "pattern": text("A name with * and ?, or with / a whole path"),
            "text": text("Text a text file must hold, ignoring case"),
            "history": {"type": "boolean", "description": "Search every snapshot of its history"},
            "limit": {"type": "integer", "description": "At most this many hits, 100 by default"}},
            "required": ["snapshot"]}},
    ]);
    if let Some(list) = tools.as_array_mut() {
        for tool in list.iter_mut() {
            tool["annotations"] = reading.clone();
        }
        if write {
            list.extend(writing_tools(&snapshot, &folder));
        }
    }
    tools
}

/// The tools of `--write`: each records what it replaces, so it can be
/// undone.
fn writing_tools(snapshot: &Value, folder: &Value) -> Vec<Value> {
    let text = |d: &str| json!({"type": "string", "description": d});
    let adds = json!({"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false});
    let replaces = json!({"readOnlyHint": false, "destructiveHint": true, "openWorldHint": false});
    vec![
        json!({"name": "checkpoint", "description": "Record a folder as a checkpoint now, if it changed since its last one; `apeiron checkpoint list` and `undo` see it.",
         "inputSchema": {"type": "object", "properties": {
            "folder": folder, "message": text("What the checkpoint holds")},
            "required": ["folder"]},
         "annotations": adds}),
        json!({"name": "undo", "description": "Make a folder hold what it held before the agent's last turn, or a given checkpoint of it. What it holds now is recorded first, so the undo can be undone.",
         "inputSchema": {"type": "object", "properties": {
            "folder": folder,
            "to": text("A checkpoint of the folder to go back to, by id; the start of the last turn when absent")},
            "required": ["folder"]},
         "annotations": replaces}),
        json!({"name": "create_branch", "description": "Make a new ref pointing to a snapshot, such as a branch to try something on.",
         "inputSchema": {"type": "object", "properties": {
            "name": text("The new ref, such as try/idea"), "snapshot": snapshot},
            "required": ["name", "snapshot"]},
         "annotations": adds}),
        json!({"name": "restore", "description": "Write a snapshot, or one file or folder of it, into a folder. Files already there are replaced only with overwrite, and files the snapshot lacks stay.",
         "inputSchema": {"type": "object", "properties": {
            "snapshot": snapshot,
            "path": text("A file or folder inside the snapshot; empty for all of it"),
            "target": folder,
            "overwrite": {"type": "boolean", "description": "Replace files already in the folder"}},
            "required": ["snapshot", "target"]},
         "annotations": replaces}),
    ]
}

/// A folder the agent named, made absolute.
fn folder_arg(args: &Value, key: &str) -> Result<PathBuf, String> {
    let given = args[key].as_str().unwrap_or_default();
    if given.is_empty() {
        return Err(format!("give {key}"));
    }
    std::path::absolute(given).map_err(|e| format!("{given}: {e}"))
}

/// Waits for a job without showing its progress: standard output carries
/// the protocol.
fn finish<T>(job: apeiron::Result<apeiron::Job<T>>) -> Result<T, String> {
    job.and_then(apeiron::Job::wait).map_err(|e| e.to_string())
}

/// Runs a tool of `--write`; `None` when `name` is not one.
fn call_writing(repo: &Repository, name: &str, args: &Value) -> Option<Result<String, String>> {
    let s = |k: &str| args[k].as_str().unwrap_or_default().to_owned();
    let done = |v: Value| serde_json::to_string_pretty(&v).unwrap_or_default();
    Some(match name {
        "checkpoint" => folder_arg(args, "folder").and_then(|folder| {
            let message = args["message"].as_str().map(str::to_owned);
            let request = crate::agents::save_request(&folder, Some("mcp"), Some("mcp"), message);
            finish(repo.backup(request))
                .map(|r| done(json!({"checkpoint": r.snapshot.to_hex(), "new": !r.same})))
        }),
        "undo" => folder_arg(args, "folder").and_then(|folder| {
            let checkpoints = match repo.log(&apeiron::LogRequest {
                start: crate::agents::ref_of(&folder),
                limit: usize::MAX,
                grep: None,
            }) {
                Ok(page) => page.snapshots,
                Err(e) if e.kind == apeiron::ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(e.to_string()),
            };
            let target = match args["to"].as_str().filter(|t| !t.is_empty()) {
                Some(spec) => {
                    let id = repo.resolve(spec).map_err(|e| e.to_string())?;
                    checkpoints
                        .into_iter()
                        .find(|c| c.id == id)
                        .ok_or_else(|| {
                            format!("{spec} is not a checkpoint of {}", folder.display())
                        })?
                }
                None => crate::agents::undo_target(&checkpoints, None, false).ok_or_else(|| {
                    format!("no checkpoint of an agent's turn for {}", folder.display())
                })?,
            };
            let save = |event| {
                finish(repo.backup(crate::agents::save_request(
                    &folder,
                    Some("undo"),
                    Some(event),
                    None,
                )))
            };
            save("undo")?;
            let report =
                finish(repo.switch(crate::agents::switch_request(&folder, &target, false)))?;
            save("undone")?;
            Ok(done(json!({"to": target.id.to_hex(), "changes": report})))
        }),
        "create_branch" => apeiron::json::call(
            repo,
            "create_ref",
            json!({"name": s("name"), "snapshot": s("snapshot")}),
        )
        .map(|v| done(json!({"name": s("name"), "snapshot": v})))
        .map_err(|e| e.to_string()),
        "restore" => folder_arg(args, "target").and_then(|target| {
            let request = apeiron::RestoreRequest {
                snapshot: s("snapshot"),
                path: apeiron::Name::from(s("path").as_str()),
                target,
                overwrite: args["overwrite"].as_bool().unwrap_or(false),
            };
            finish(repo.restore(request)).map(|r| done(json!(r)))
        }),
        _ => return None,
    })
}

/// Runs a tool; the text the agent gets, or why it failed.
fn call(repo: &Repository, write: bool, name: &str, args: &Value) -> Result<String, String> {
    if write && let Some(result) = call_writing(repo, name, args) {
        return result;
    }
    let s = |k: &str| args[k].as_str().unwrap_or_default().to_owned();
    let value = match name {
        "refs" => apeiron::json::call(repo, "refs", json!({})),
        "log" => apeiron::json::call(
            repo,
            "log",
            json!({"start": s("start"), "limit": args["limit"].as_u64().unwrap_or(20), "grep": args.get("grep")}),
        ),
        "list" => apeiron::json::call(
            repo,
            "list",
            json!({"snapshot": s("snapshot"), "path": s("path")}),
        ),
        "diff" | "diff_text" => {
            apeiron::json::call(repo, name, json!({"from": s("from"), "to": s("to")}))
        }
        "read_file" => return read_file(repo, &s("snapshot"), &s("path")),
        "search" => {
            let request = json!({
                "snapshot": s("snapshot"),
                "history": args["history"].as_bool().unwrap_or(false),
                "pattern": args.get("pattern"),
                "text": args.get("text"),
                "limit": args["limit"].as_u64().unwrap_or(100),
            });
            apeiron::json::start(repo, "search", request).and_then(|mut job| {
                job.wait(None).unwrap_or_else(|| {
                    Err(apeiron::Error::new(
                        apeiron::ErrorKind::Internal,
                        "no result",
                    ))
                })
            })
        }
        _ => return Err(format!("unknown tool {name}")),
    };
    value
        .map(|v| serde_json::to_string_pretty(&v).unwrap_or_default())
        .map_err(|e| e.to_string())
}

fn read_file(repo: &Repository, snapshot: &str, path: &str) -> Result<String, String> {
    let mut reader = repo
        .open_file(&ListRequest {
            snapshot: snapshot.to_owned(),
            path: path.into(),
        })
        .map_err(|e| e.to_string())?;
    let size = reader.size();
    let mut buf = vec![0; size.min(FILE_LIMIT) as usize];
    let n = reader.read_at(0, &mut buf).map_err(|e| e.to_string())?;
    buf.truncate(n);
    let mut text = match String::from_utf8(buf) {
        Ok(text) => text,
        Err(_) => return Ok(format!("{path} is not text ({size} bytes)")),
    };
    if size > FILE_LIMIT {
        text.push_str(&format!("\n… {} more bytes not shown", size - FILE_LIMIT));
    }
    Ok(text)
}

/// The answer to one message, or `None` for a notification.
fn answer(repo: &Repository, write: bool, message: &Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    let params = &message["params"];
    let result = match message["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = VERSIONS
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "apeiron", "version": env!("CARGO_PKG_VERSION")},
                "instructions": if write {
                    "Access to an Apeiron repository: its refs, the history of each, the files of any snapshot, differences and search, and tools that record a checkpoint of a folder, undo the agent's last turn in it, make a branch and restore files. Checkpoints of folders an agent works in are under checkpoint/."
                } else {
                    "Read-only access to an Apeiron repository: its refs, the history of each, the files of any snapshot, differences and search. Checkpoints of folders an agent works in are under checkpoint/."
                },
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools(write)}),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match call(repo, write, name, &args) {
                Ok(text) => json!({"content": [{"type": "text", "text": text}]}),
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            }
        }
        method => {
            return Some(json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": format!("unknown method {method}")}}));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// Serves the protocol on standard input and output until input ends.
pub(crate) fn serve(repo: &Repository, write: bool) -> std::io::Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => answer(repo, write, &message),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null,
                "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(reply) = reply {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

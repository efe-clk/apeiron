> **Türkçe:** [CLI.tr.md](CLI.tr.md)

# Apeiron Command-Line Interface

> **Status: In progress.** This is the reference of the `apeiron` command. The parts marked Done work today.

The CLI is the first interface of Apeiron. Like every other interface it uses only the public API ([API.md](API.md)); it has no access to the core that a third-party program would not have.

## 1. Principles

| Principle | Rule | Status |
| --- | --- | --- |
| API only | The CLI calls only the public `apeiron` crate; `apeiron daemon`, `web` and `ui` start the crates `apeiron-daemon` and `apeiron-server`, which use it as well | Done |
| Never destroy data silently | No command overwrites or deletes existing files unless an explicit flag asks for it | Done |
| Machine-readable output | Every command accepts `--json` and then prints one JSON document to standard output | Done |
| Progress | Long commands show progress on standard error when it is a terminal | Done |
| Safe cancellation | Ctrl+C stops a command; the repository stays in its previous state (old or new, never half) | Done |
| Continue past unreadable files | A file that cannot be read is reported and skipped; the backup continues | Done |
| Clear exit codes | Each outcome has its own exit code (section 5) | Done |
| Short name | `ape` is the same command: it runs the `apeiron` beside it with the same arguments, and every package and `cargo install` install both | Done |

## 2. Choosing the repository

| Source | Example | Priority |
| --- | --- | --- |
| `--repo` option | `apeiron --repo /mnt/backup/apeiron log` | 1 |
| `APEIRON_REPO` environment variable | `export APEIRON_REPO=/mnt/backup/apeiron` | 2 |

If neither is given, the command stops with a usage error. A repository on an external disk is just a repository at a path on that disk.

### 2.1 Encrypted repositories

`apeiron init --encrypt <path>` asks for a new password twice and prints the recovery key once ([FORMAT.md](FORMAT.md) §14). Every other command on an encrypted repository needs the password or the recovery key:

| Source | Example | Priority |
| --- | --- | --- |
| `--password-file` option | `apeiron --password-file ~/.config/apeiron/password log` | 1 |
| `APEIRON_PASSWORD_FILE` environment variable | `export APEIRON_PASSWORD_FILE=~/.config/apeiron/password` | 2 |
| Asked on the terminal, without showing it | `Password or recovery key:` | 3 |

The first line of the file is the password; `init --encrypt` also reads the new password from it. A wrong password or recovery key ends the command with exit code 1 and the error kind `key`. With `--json`, `init` adds the field `recovery_key`.

To change a password, add the new one with `apeiron key add`, find the old one in `apeiron key list` (it is marked `(in use)` when it opened the repository) and remove it with `apeiron key remove <id>`. The first 8 characters of an id are enough. The last key cannot be removed, and `key remove`, like `gc`, needs the repository to itself.

### 2.2 Remotes

A remote is a complete copy of the repository in another place ([FORMAT.md](FORMAT.md) §15). `apeiron remote add disk /run/media/user/disk/apeiron` names a folder; `apeiron push disk` copies only what the folder does not have yet, and the folder can then be opened like any repository, with the same password. `apeiron pull disk` brings snapshots back. A ref only moves forward: if both copies have snapshots the other lacks, the command stops with a conflict and changes nothing.

A home server is reached with SFTP: `apeiron remote add nas sftp://user@nas.local/srv/apeiron`. Apeiron logs in like `ssh` does, with the keys of the SSH agent or `~/.ssh/id_ed25519`, `id_ecdsa` or `id_rsa` without a passphrase, and checks the server against `~/.ssh/known_hosts`; a server that is not there is refused, so connect once with `ssh` first. Only an encrypted repository can use an SFTP remote.

Cloud storage is reached with S3: `apeiron remote add cloud 's3://bucket/apeiron?endpoint=https://s3.example.com&region=eu-1'`. The `endpoint` is needed for S3-compatible services other than Amazon's. The keys come from `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`; they are never stored. The service must support conditional writes, and only an encrypted repository can use an S3 remote.

Google Drive, OneDrive, Backblaze B2, Dropbox and the other services rclone reaches are used through rclone: `apeiron remote add drive rclone:gdrive:backups/apeiron`, where `gdrive` is a remote of `rclone config`. rclone must be installed; Apeiron starts it for each push, pull or clone on this computer only and stops it after ([FORMAT.md](FORMAT.md) §15.1). Only an encrypted repository can use an rclone remote.

## 3. Commands

| Command | What it does | Status |
| --- | --- | --- |
| `apeiron init <path> [--encrypt]` | Creates an empty repository; `--encrypt` encrypts it with a password (section 2.1) | Done |
| `apeiron backup <folder>\|--source <kind>:<target> [--pause] [--ref <name>] [--message <text>] [--author <text>] [--host <text>] [--exclude <pattern>]... [--gitignore] [--reread] [--alarm-percent <n>] [--hold-on-alarm]` | Stores the folder as a new snapshot and moves the ref to it (default ref: `main`); warns of ransomware (§4.3); `--source` backs up a database dump, a file system snapshot or a volume instead ([CONSISTENT.md](CONSISTENT.md)) | Done |
| `apeiron log [<ref>] [--grep <text>]` | Lists the snapshots of a ref, newest first; `--grep` keeps those whose message, author, host or metadata hold the text, ignoring case | Done |
| `apeiron ls <snapshot> [<path>]` | Lists the files and folders inside a snapshot | Done |
| `apeiron diff <snapshot> <snapshot> [--text]` | Lists files added, removed and changed between two snapshots; `--text` also shows the changed lines of files a plugin handles ([TEXT.md](TEXT.md)) | Done |
| `apeiron restore <snapshot> <target> [--path <path>] [--overwrite]` | Writes a snapshot (or one path in it) into a new or empty folder; with `--overwrite` into any folder, where the snapshot's files replace those at the same paths (each written beside the old one and renamed over it), other files stay, and a path of another kind, such as a folder where the snapshot has a file, stays with a warning | Done |
| `apeiron export <snapshot> <file> [--format <format>] [--path <path>] [--split <size>]` | Writes a snapshot (or one path in it) into a new `.tar`, `.zip` or `.7z` file; the extension chooses the format unless `--format` is given. `--split` then cuts it into `<file>.001`, `<file>.002` … of that size, for a disk or a service with a limit; for a moment it needs the room of both, and joining them in order gives the file back (`cat file.0* > file` on Linux and macOS, `copy /b` on Windows) | Done |
| `apeiron import <file> [--ref <name>] [--format tar\|tar.gz\|zip\|7z\|rar] [--message <text>]` | Stores a `.tar`, `.tar.gz`, `.tgz`, `.zip`, `.7z` or `.rar` archive, or another format an importer plugin reads, as a new snapshot of a ref (default `main`), section 4.2 | Done |
| `apeiron plugin search [<text>] [--store <url>]`, `apeiron plugin install <name> [--store <url>]`, `apeiron plugin index <file.wasm>...` | Lists the plugins of a store, installs one after checking its SHA-256 against the store's index, or prints an index ([PLUGIN.md](PLUGIN.md) §6) | Done |
| `apeiron plugin add <file.wasm> --allow net:<host>`, `apeiron plugin settings <name> [<text>]` | Installs a plugin that reaches the network, granting the hosts it asks for, and shows or sets the settings a hook gets ([PLUGIN.md](PLUGIN.md) §2.2, §3.1) | Done |
| `apeiron restore-test [<snapshot>] [--sample-mb <n>]` | Restores a random sample (default 100 MiB) of a snapshot into a temporary folder, checks every file and removes the folder; exit code 4 if a file is damaged | Done |
| `apeiron daemon run\|once\|status\|metrics\|test-webhooks [--priority low\|normal] [--tenant <name>]` | Runs scheduled jobs, at low CPU and disk priority unless `--priority normal`; `run` shows a desktop notification when a job starts failing, unless `--no-notify` ([DAEMON.md](DAEMON.md) §2), and answers Prometheus with `--metrics <address>` (§7); `metrics` prints the metrics and `test-webhooks` tries the webhooks (§8); `--tenant` runs the jobs of a web server's tenant (§3.1) | Done |
| `apeiron refs` | Lists all refs and the snapshots they point to | Done |
| `apeiron oplog [-n <count>]` | Lists the operations that changed the repository, newest first: time, outcome, user, operation and what it worked on ([FORMAT.md](FORMAT.md) §9.5) | Done |
| `apeiron verify` | Reads and checks every pack, index and object | Done |
| `apeiron repair [--from <remote> [--rate <speed>]]` | Removes stale ref locks, adds lost reflog lines and replaces damaged index files; `--from` also replaces damaged or missing data from a whole copy ([FORMAT.md](FORMAT.md) §8.3), with exit code 4 when no copy holds some of it whole | Done |
| `apeiron prune <ref> [--keep-last <n>] [--keep-daily <n>] [--keep-weekly <n>] [--keep-monthly <n>] [--keep-yearly <n>] [--dry-run]` | Keeps the snapshots the rules name and moves the ref to a copy of that shorter history ([FORMAT.md](FORMAT.md) §13.4); `gc` frees the room later. A ref of sync, or one under a retention rule or a legal hold, is refused | Done |
| `apeiron gc [--keep-days <days>] [--dry-run]` | Deletes data no ref and no reflog line of the last 90 days (or `--keep-days`) can reach; `--dry-run` only reports | Done |
| `apeiron gc --remote <remote> [--dry-run]` | Deletes from a remote the data its refs cannot reach, such as on a replica; only for a remote this repository alone writes to ([FORMAT.md](FORMAT.md) §15.8) | Done |
| `apeiron key list` | Lists the passwords and recovery keys of an encrypted repository | Done |
| `apeiron key add [--recovery] [--new-password-file <file>] [--external <provider>:<key>]` | Adds a password (asked twice, or read from the file), or with `--recovery` a new recovery key, printed once, or with `--external` a key held by a key management service ([KEYS.md](KEYS.md)) | Done |
| `apeiron key rotate <id> [--to <provider>:<key>]`, `key split [--shares <n>] [--threshold <k>]`, `key join <share>...` | Replaces an external key with a new one; shows a new recovery key as shares of which the threshold give it back, and puts them together ([KEYS.md](KEYS.md)) | Done |
| `apeiron remote add <name> <url>` | Adds a remote: a folder, such as one on an external disk, `sftp://[user@]host[:port]/path` or `s3://bucket/path?endpoint=…&region=…` (section 2.2) | Done |
| `apeiron remote list` | Lists the remotes | Done |
| `apeiron remote remove <name>` | Forgets a remote; the copy itself is not touched | Done |
| `apeiron clone <url> <path> [--rate <speed>]` | Makes a new repository from a remote copy, with the same password, pulls every ref and names the remote `origin`; the way to set up a second device | Done |
| `apeiron peer serve [--listen <address>] [--pair] [--no-announce]`, `apeiron peer find [--wait <seconds>]` | Offers an encrypted repository to the user's other devices, which use it as the remote `peer://<host>:<port>#<fingerprint>`; `--pair` lets a new device clone it for ten minutes. It is announced on the local network unless `--no-announce`, and `peer find` lists the devices serving the same repository there ([SYNC.md](SYNC.md) §7) | Done |
| `apeiron sync <folder> <remote> [--ref <name>] [--mode two-way\|send\|receive] [--dry-run] [--rate <speed>] [--exclude <pattern>]... [--gitignore]` | Keeps a folder equal on several devices through a remote: backs it up, pulls, merges, changes the folder and pushes ([SYNC.md](SYNC.md)); prints `+`, `-` and `~` for added, removed and changed files and one line per conflict | Done |
| `apeiron dotfiles add\|remove <path>...`, `dotfiles list`, `dotfiles sync <remote> [--mode two-way\|send\|receive] [--dry-run]` | Keeps chosen files of the home folder, such as `.bashrc` and `.config/nvim`, equal on several devices ([SYNC.md](SYNC.md) §8) | Done |
| `apeiron ref create <name> [<snapshot>]` | Creates a ref, such as a branch, at a snapshot (default `main`) ([BRANCH.md](BRANCH.md)) | Done |
| `apeiron ref delete <name>` | Deletes a ref; `apeiron reflog <name>` still shows where it pointed | Done |
| `apeiron merge <from> [--into <ref>] [--message <text>] [--dry-run]` | Merges a snapshot, usually a branch, into a ref (default `main`); exit code 3 when there are conflicts | Done |
| `apeiron review open <from> [--into <ref>] --title <text> [--text <text>] [--author <name>]`, `review list [--all]`, `review show <id>`, `review comment <id> <text> [--path <file> [--line <n>]]`, `review approve <id>`, `review request-changes <id> --text <text>`, `review close <id>`, `review merge <id> [--message <text>]`, `review require <refs> [--approvals <n>]`, `review rules` | Asks for a branch to be merged, comments, approves and merges the approved version; `require` lets refs change only by merging a review with enough approvals ([REVIEW.md](REVIEW.md)) | Done |
| `apeiron cherry-pick <snapshot> [--into <ref>] [--message <text>] [--dry-run]` | Copies the changes one snapshot made into a ref (default `main`) as a new snapshot; exit code 3 when there are conflicts ([BRANCH.md](BRANCH.md) §4) | Done |
| `apeiron rebase <branch> [--onto <snapshot>] [--dry-run]` | Copies the snapshots of a branch that `--onto` (default `main`) lacks on top of it and moves the branch there; exit code 3 when there are conflicts ([BRANCH.md](BRANCH.md) §5) | Done |
| `apeiron switch <snapshot> <folder> [--dry-run]` | Makes a working folder hold a snapshot, usually a branch, recording what it held first ([BRANCH.md](BRANCH.md) §6); writes `+`, `-` and `~` for added, removed and changed files | Done |
| `apeiron search [<pattern>] [--text <text>] [--larger <size>] [--smaller <size>] [--after <date>] [--before <date>] [--tag <tag>]... [--in <snapshot>] [--history] [--limit <n>]` | Finds files, folders and links by name, size, modification day and text in a snapshot (default `main`) or, with `--history`, in every earlier snapshot too; prints `path:line: text` for text matches and the snapshot and its time before each result with `--history` ([SEARCH.md](SEARCH.md)); `--save <name>`, `--saved <name>`, `--list-saved` and `--forget <name>` keep searches under a name ([SEARCH.md](SEARCH.md) §6) | Done |
| `apeiron duplicates [<snapshot>] [--smallest <size>]` | Lists the files of a snapshot whose content is at more than one path, the groups taking the most room first ([SEARCH.md](SEARCH.md) §5) | Done |
| `apeiron web [--listen <address>] [--cert <file> --key <file> \| --plain \| --acme <email> --acme-domain <name>...] [--folder <path>]...` | Serves the interface for the repository of `--repo` to other computers, over TLS with a self-signed certificate unless `--cert` and `--key` are given, to users signed in with a name and password; only folders inside `--folder` (default the home folder) can be given to users ([WEB.md](WEB.md)) | Done |
| `apeiron web user add <name> --role <admin\|member\|reader> [--backup <ref>]... [--folder <path>]... [--oidc <identity>] [--max-bytes <size>]` | Adds a user of the web interface with the backups and folders it may use and its quota; asks for the password unless it signs in through the identity provider; `user change`, `user password`, `user second-factor`, `user remove` and `user list` manage users ([USERS.md](USERS.md)) | Done |
| `apeiron web audit show [--user <name>] [--limit <n>]`, `apeiron web audit verify` | Shows the newest events of the web interface's audit log, or checks its chain of hashes and prints the hash of the last event; exit code 4 when a line was changed, removed or reordered ([AUDIT.md](AUDIT.md)) | Done |
| `apeiron web oidc set --issuer <url> --client-id <id> --address <url>`, `oidc group <group> --role <role>`, `oidc ungroup <group>`, `oidc show`, `oidc check`, `oidc remove` | Sets up, shows, tries or turns off signing in through an OpenID Connect identity provider, and makes users from its groups ([IDENTITY.md](IDENTITY.md)) | Done |
| `apeiron web saml set --metadata <file> --address <url>`, `saml group <group> --role <role>`, `saml ungroup <group>`, `saml show`, `saml remove` | The same through a SAML 2.0 identity provider; `show` prints this server's metadata for the provider ([IDENTITY.md](IDENTITY.md) §6) | Done |
| `apeiron web token add <user> --name <name>`, `web token list [<user>]`, `web token remove <user> <name>` | Access tokens that let a program use the web server's API as a user; a new one is shown once ([API.md](API.md) §2.1) | Done |
| `apeiron call <operation> [<request>] [--server <url> --token-file <file> [--ca <pem>]]` | Runs any operation of the API with a JSON request (`-` reads it from standard input) and prints the result as JSON, on `--repo` or on a web server ([API.md](API.md) §2.1) | Done |
| `apeiron web share list`, `apeiron web share remove <id>` | Lists the share links of the web interface that still work, or removes one so it stops at once ([SHARE.md](SHARE.md)) | Done |
| `apeiron web tenant add <name> --host <host> --repo <path> [--folder <path>]... [--password-file <path>]`, `tenant limit <name> [--max-bytes <size>] [--max-jobs <n>]`, `tenant list`, `tenant remove <name>` | Manages the organizations one server serves, each at its own host with its own repository, users, audit log, links and limits; `apeiron web --tenants` serves them all, and `--tenant <name>` makes `user`, `audit`, `share` and `oidc` work on one of them ([TENANTS.md](TENANTS.md)) | Done |
| `apeiron checkpoint save\|list\|undo`, `apeiron mcp [--write]` | Checkpoints of a folder an AI agent works in, undoing its turn or session, and the repository's history through the Model Context Protocol ([AGENTS.md](AGENTS.md)) | Done |
| `apeiron mount <folder> [--remote <url>]` | Shows every snapshot as a read-only folder at an empty folder until Ctrl+C or until it is unmounted; with `--remote`, of a remote that has no copy here; Linux ([MOUNT.md](MOUNT.md)) | Done |
| `apeiron tui` | Shows the screens of the desktop interface inside the terminal, with the repository of `--repo` open if given ([TUI.md](TUI.md)) | Done |
| `apeiron ui [--no-browser]` | Opens the desktop interface in the default browser, with the repository of `--repo` open if given; `--no-browser` prints the address instead ([DESKTOP.md](DESKTOP.md)) | Done |
| `apeiron plugin add <file.wasm>` | Checks a plugin and installs it for the user; a merge or sync then lets it merge the files it handles instead of making conflict copies ([PLUGIN.md](PLUGIN.md)) | Done |
| `apeiron plugin list` | Lists the installed plugins | Done |
| `apeiron plugin remove <name>` | Removes a plugin | Done |
| `apeiron restic import <repository> [--ref <name>]`, `apeiron borg import <repository> [--ref <name>]` | Imports every snapshot of restic or archive of Borg not imported yet, each with its own time (§4.4) | Done |
| `apeiron git import <git-repo> [--prefix <name>]` | Stores every branch, tag and remote-tracking branch of a Git repository, with its history, under `git/` ([GIT.md](GIT.md)) | Done |
| `apeiron git export <git-repo> [--prefix <name>]` | Writes them back into a Git repository with the same commit ids; exit code 3 if one could not be reproduced | Done |
| `apeiron git ssh --user <name> [--tenant <name>]`, `apeiron git ssh-key <user> <key.pub> [--tenant <name>]` | Serves `git clone`, `fetch` and `push` over SSH as a user of the web server, run by the SSH server for a key; `ssh-key` prints the `authorized_keys` line for it ([GIT.md](GIT.md) §7.2) | Done |
| `apeiron push <remote> [<ref>] [--rate <speed>] [--replace]` | Copies the snapshots of a ref (default `main`) to a remote and moves the ref there; after a `prune`, `--replace` has the remote follow ([FORMAT.md](FORMAT.md) §13.4) | Done |
| `apeiron pull <remote> [<ref>] [--rate <speed>]` | Copies the snapshots of a ref from a remote and moves the local ref forward | Done |
| `apeiron report [--verify] [--remotes] [--stale-days <n>] [--all-tenants] [--web [--tenant <name>] [--since <date>]] [--standard iso27001\|soc2\|gdpr\|nis2] [--out <file> [--sign <key>]]`, `report key <file>`, `report check <file>` | Prints a compliance report as Markdown (or JSON with `--json`): backups, integrity, copies, protection, retention and legal holds, with `--web` users and the audit log, with `--standard` the facts mapped to its controls; signed with `--sign` and checked with `report check` (§5.1 of REPORTS.md); exit code 3 with a problem, 4 with damaged data ([REPORTS.md](REPORTS.md)) | Done |
| `apeiron retention add <refs> --days <n>`, `apeiron retention list` | Keeps the refs a name or a prefix followed by `*` matches as an archive: they only move forward and are not deleted until the days have passed since their last change; a rule can never be removed ([ARCHIVE.md](ARCHIVE.md)) | Done |
| `apeiron plugin share <name>`, `plugin unshare <name>`, `plugin list --shared`, `plugin add --from-repo <name>` | Carries plugins in the repository and installs them from it ([PLUGIN.md](PLUGIN.md) §5) | Done |
| `apeiron tag <file>... [--add <tag>]... [--remove <tag>]...` | Shows or changes the tags of files on disk, which backups keep and `search --tag` finds; Linux and macOS ([SEARCH.md](SEARCH.md) §1.1) | Done |
| `apeiron hold add <refs> --reason <text>`, `hold list`, `hold lift <id> --reason <text>` | Places a legal hold, which keeps refs with every version they had until it is lifted; lifting is recorded for good ([ARCHIVE.md](ARCHIVE.md) §2.1) | Done |
| `apeiron push --all <remote> [--rate <speed>]`, `apeiron pull --all <remote> [--rate <speed>]` | Pushes or pulls every ref, to keep a replica or a standby; a ref with a conflict is left and named, the others are copied; exit code 3 then ([REPLICATION.md](REPLICATION.md)) | Done |
| `apeiron web … [--replicate <remote>]... [--standby]` | Pushes every ref to each replica after each backup, or serves a standby copy that takes no backups ([REPLICATION.md](REPLICATION.md)) | Done |
| `apeiron web … --schedule` | Runs scheduled jobs inside the server, on its repository and folders; an admin edits them on the Schedule page from any computer ([DAEMON.md](DAEMON.md) §3.2) | Done |
| `apeiron web … --audit-syslog <target>` | Also sends each audit event to a syslog server (`udp://host:port`) or a local socket such as `/dev/log` ([AUDIT.md](AUDIT.md) §5) | Done |
| `apeiron key remove <id>` | Removes a password or recovery key; the last one cannot be removed | Done |

A `<snapshot>` can be written as a ref name (`main`), a full snapshot id, or the first 8 or more characters of an id if they match exactly one snapshot. A `~N` suffix goes N steps back through first parents: `main~1` is the snapshot before `main`.

## 4. What a backup stores

| Item | Stored | Status |
| --- | --- | --- |
| Files, folders, symbolic links | Yes | Done |
| Permission bits and modification time | Yes | Done |
| Owner (uid/gid) on Linux and macOS | Yes | Done |
| Extended attributes | Only the tags of files on Linux and macOS, `user.xdg.tags` ([SEARCH.md](SEARCH.md) §1.1); others not yet | In progress |
| Hard links | As separate files; the link between them is not kept ([FORMAT.md](FORMAT.md) §6.3) | Done |
| Device files, sockets, pipes | No; skipped and reported | Done |

A file with the size and time the last snapshot of the ref recorded, and a time at least 2 seconds older than that snapshot, is taken as unchanged and not read, which makes a backup of unchanged files fast ([PERFORMANCE.md](PERFORMANCE.md)). A program that changes a file and sets its old time back goes unseen; `--reread` reads every file. A sync does the same. A file that changes while it is being read is stored as read and reported as a warning. Restore recreates permissions and times; owners only when run with permission to set them.

### 4.1 Leaving things out

`--exclude <pattern>`, and each line of a file `.apeironignore` in the folder backed up, name what a backup does not read. A file or folder that matches is left out with everything in it, and the `excluded` field of `--json` counts them.

| Pattern | Matches |
| --- | --- |
| `*.tmp`, `node_modules`, `build/` | That name at any depth, ignoring case; `*` stands for any characters, `?` for one |
| `docs/old`, `/notes.txt` | That path from the root of the folder; there `*` also crosses `/` |
| `@node`, `@python`, `@rust`, `@java`, `@cache`, `@os`, `@editors` | A ready set: `node_modules`, `.next` …; `__pycache__`, `.venv`, `*.pyc` …; `target`; `.gradle`; `.cache`; `.DS_Store`, `Thumbs.db` …; `*.swp`, `*~` |
| `@dev` | `@rust`, `@node`, `@python`, `@java`, `@os` and `@editors` together |
| `@gitignore` | What the folder's `.gitignore` files name, as Git reads them, with `!` and the deepest file deciding; `--gitignore` gives the same |
| `+.bashrc`, `+/.config/nvim` | Only these paths from the root and what is inside them; everything else is left out |
| `# text`, an empty line | Nothing, in the file |

`.apeironignore` is an ordinary file: it is backed up, restored and synced like any other. A path left out of a new backup is still in the older ones. A sync leaves such paths alone instead of removing them ([SYNC.md](SYNC.md) §5.1).

### 4.2 Importing an archive

`apeiron import` reads an archive as it stands, without unpacking it to the disk, and stores it as a new snapshot; content already in the repository is not stored again. An archive may come from anyone, so:

| In the archive | What happens |
| --- | --- |
| A path with `..`, a zero byte, or more than 256 levels | Left out with a warning; exit code 3 |
| A path from the root (`/etc/x`) | Stored inside the snapshot (`etc/x`) |
| A symbolic link | Kept as a link, whatever it points to; it is not followed |
| A hard link | The content of its file, if that came earlier; otherwise a warning |
| Device files, pipes, or an entry of a zip file with a password | Left out with a warning |
| The same path twice | The later entry counts, as when unpacking |
| Truncated or damaged data | The command fails and the ref does not move; what was stored is removed by `gc` |

A 7z archive must use LZMA, LZMA2 or no compression and no password; others stop with an error. A RAR archive of any version, from RAR 1.3 to RAR 7, solid or not, is read when it has no password and is in one volume; a Windows link, hard link or file copy inside it is left out with a warning. Another format is read by an importer plugin whose pattern matches the file's name ([PLUGIN.md](PLUGIN.md) §2.1).

### 4.3 Ransomware alarm

Ransomware encrypts files in place, or writes encrypted copies and deletes the originals, and then looks for the backups. Each backup with an earlier snapshot of its ref is compared with it:

| Sign | Alarm when |
| --- | --- |
| Many files touched | At least 20 files of the earlier snapshot changed or were removed, and they are at least `--alarm-percent` of its files (50 by default) |
| Content turned random | Of up to 100 changed files, at least 10, and at least half of those read, look random now (more than 7.8 bits per byte in their first 64 KiB) and did not before (less than 7.0) |

The snapshot is stored all the same, since it is evidence and the earlier ones stay in the history. `backup` then writes `warning: possible ransomware: …`, the `alarm` field of `--json` holds the counts, and the exit code is 3. `--hold-on-alarm` also places a legal hold on the ref ([ARCHIVE.md](ARCHIVE.md) §2.1): it then only moves forward, cannot be deleted or pruned, and garbage collection keeps every version, until an admin lifts the hold. A job of the background service fails instead, pushes nothing, so the copies elsewhere keep what they had, and its webhooks tell ([DAEMON.md](DAEMON.md) §3, §8). `--alarm-percent 0` turns the alarm off, for instance for a planned reorganization.

### 4.4 Importing restic and Borg backups

`apeiron restic import <repository> [--ref <name>]` and `apeiron borg import <repository> [--ref <name>]` bring the backups of those programs into Apeiron, so that their history is not lost when moving. The program itself must be installed: for each snapshot of restic and each archive of Borg, Apeiron has it write a tar archive (`restic dump --archive tar <id> /`, `borg export-tar`) into the repository's `tmp/` folder, imports it as in §4.2 and removes it. The password is read the way the program reads it: `RESTIC_PASSWORD` or `RESTIC_PASSWORD_FILE`, `BORG_PASSPHRASE` or `BORG_PASSCOMMAND`.

| | restic | Borg |
| --- | --- | --- |
| Ref | `import/restic/<host>/<folder>` per computer and first folder of the snapshot; `--ref` replaces `import/restic` | `import/borg`, or `--ref` |
| Time of the snapshot | The snapshot's | The archive's, a local time of the computer that made it |
| Message, host | `restic snapshot <short id>`; the snapshot's host | `borg archive <name>` |
| Order | Oldest first, so the newest is the ref's | The same |

Each imported snapshot keeps `import.restic` or `import.borg` in its `meta` with the id it came from, and a second run imports only what is new. The paths inside are those the program stored, from the root of its snapshot.

## 5. Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success |
| 1 | Error; nothing was changed in the repository |
| 2 | Usage error (wrong command or option) |
| 3 | Finished with warnings (for example skipped files), or `sync` or `merge` found conflicts, or `sync` left files for the next round |
| 4 | Damage found by `verify`, `restore-test` or `report --verify`; data `repair --from` could not replace; a changed report or audit log (`report check`, `web audit verify`); a failed job in `daemon once` or `daemon status`; a webhook that was not accepted in `daemon test-webhooks` |
| 130 | Cancelled with Ctrl+C |

## 6. Example session

```bash
apeiron init /mnt/backup/apeiron
export APEIRON_REPO=/mnt/backup/apeiron
apeiron backup ~/Documents --message "first backup"
apeiron backup ~/Documents
apeiron log
apeiron diff main~1 main
apeiron restore main /tmp/documents-restored
apeiron verify
```

## 7. Crates and libraries

| Crate | Role | Status |
| --- | --- | --- |
| `apeiron` | Public Rust API ([API.md](API.md) §8) | In progress |
| `apeiron-services` | Folder ↔ snapshot, diff and export logic used by the API | In progress |
| `apeiron-cli` | The `apeiron` program and its short name `ape` | In progress |
| `apeiron-remote` | SFTP and S3 remotes (ADR-018) | Done |

| Need | Proposed library | Reason |
| --- | --- | --- |
| Command-line parsing | `clap` | The most widely used Rust parser; generates help and checks options |
| JSON output | `serde_json` | Standard JSON library for `serde`, already used for configuration |
| Ctrl+C | `ctrlc` | Small, widely used; the same code on Linux, macOS and Windows |
| Hidden password prompt | `rpassword` | Small, widely used; reads from the terminal without echo on Linux, macOS and Windows |
| SFTP | `russh`, `russh-sftp` | Pure Rust SSH and SFTP, also on Windows (ADR-018) |
| S3 | `object_store` | Maintained by Apache Arrow; conditional writes on S3 (ADR-018) |
| tar, zip and 7z export | `tar`, `zip`, `sevenz-rust2` | Pure Rust; the archives open with the standard `tar`, `unzip` and `7z` tools, keeping permissions and symbolic links |
| RAR import | `rars` | Pure Rust, Apache-2.0; reads every RAR version, only its reading part is built in |
| Finding devices on the local network | `mdns-sd` | Pure Rust multicast DNS, MIT or Apache-2.0, widely used; no system service needed |

## 8. Open questions

| Question | Proposal |
| --- | --- |
| Default ref for `backup` | `main`; several folders use `--ref backup/<name>` |
| May `restore` write into a non-empty folder? | Decided: only with `--overwrite`, which never removes a file the snapshot does not have |
| Can `export` write RAR files? | No. RAR is RARLAB's own format, and the free unRAR code may not be used to create archives; Apeiron writes only open formats. `import` reads RAR files (section 4.2) |
| Concurrent commands on one repository | Decided: commands may run side by side; `gc` runs only alone and otherwise stops with a "locked" error ([FORMAT.md](FORMAT.md) §12) |

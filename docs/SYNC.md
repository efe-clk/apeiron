> **Türkçe:** [SYNC.tr.md](SYNC.tr.md)

# Apeiron Sync

> **Status: Done.** This is the design of Stage 2 work item 4 ([ROADMAP.md](ROADMAP.md) §4): one- and two-way sync of a folder between devices, with conflict detection. The decision behind it is ADR-020 ([DECISIONS.md](DECISIONS.md)).

Sync keeps the same folder, such as `~/Documents`, equal on several devices. It is built from what exists: a backup records the folder as a snapshot, push and pull move snapshots through a remote ([FORMAT.md](FORMAT.md) §15), and a merge joins changes made on two devices.

## 1. Principles

| Principle | Rule | Status |
| --- | --- | --- |
| Through a remote | Devices meet at a remote (a disk, an SFTP server or S3); they never need to be online at the same time | Done |
| Sync is not backup | Every sync is a snapshot in the history of each device; a deletion or damage that spreads can be undone from that history | Done |
| No silent loss | When both devices changed the same file, both versions are kept; nothing is overwritten that was not seen | Done |
| Preview | `--dry-run` shows what would change on this device and on the remote | Done |
| Safe to interrupt | A sync stopped at any point is simply run again | Done |

## 2. Commands

| Command | What it does | Status |
| --- | --- | --- |
| `apeiron clone <url> <path>` | Creates a local repository that is a copy of a remote one: the same config and keys, then pulls every ref; the remote is then named `origin` | Done |
| `apeiron sync <folder> <remote> [--ref <name>] [--mode two-way\|send\|receive] [--dry-run] [--exclude <pattern>]... [--gitignore]` | Runs one sync round (section 3); the default ref is `sync/<folder name>`, lowercased, with other characters than `a-z 0-9 . _ -` replaced by `-`; exit code 3 when there are conflicts or files left for the next round | Done |

The background service runs sync as a job (`do = "sync"`, [DAEMON.md](DAEMON.md)), for example every 15 minutes. A second device starts with `apeiron clone`, then `apeiron sync`. `--dry-run` stores the folder's new content in the repository, where garbage collection removes it, but moves no ref and changes neither the folder nor the remote.

`--rate <speed>`, such as `500K` or `2M` bytes per second, limits how fast `sync`, `clone`, `push` and `pull` read from and write to the remote, so that a transfer leaves room on a slow line; a job of the background service sets it with `rate_kb` ([DAEMON.md](DAEMON.md) §3). The limit holds on average: after each file the transfer waits until the bytes so far fit the speed, so one large file still moves at full speed and the wait comes after it. Listing files and reading refs are not counted.

## 3. One sync round

Two local refs belong to a synced folder. The folder ref `folder/<ref>` (for example `folder/sync/documents`) points to the snapshot that equals the folder as of the last finished round; only sync moves it. The shared ref (`sync/documents`) is the one pushed and pulled; it may also arrive by `clone` or `pull`, before the folder holds its files, so it never stands for the folder. A device without a folder ref, such as a new clone, syncs as if its folder were new: nothing in it is deleted, and files that differ from the remote become conflicts.

```mermaid
flowchart TB
    S["1. Back up the folder<br/>local snapshot L"] --> P["2. Read the remote ref R<br/>and pull its objects"]
    P --> C{"3. Compare L and R"}
    C -- "same, or R is older" --> PU["Push L"]
    C -- "L is older" --> AP["Apply R to the folder"]
    C -- "both changed" --> M["Merge into M<br/>(parents L and R)"]
    M --> AM["Apply M to the folder"] --> PM["Push M"]
    AP --> D["4. Move the refs"]
    PU --> D
    PM --> D
```

1. Back up the folder as snapshot L, with the snapshot of the folder ref as parent, and move the folder ref to it. Nothing changed: L is the previous snapshot. A change of times alone (a folder's time changes whenever a file in it is replaced) is recorded in L but counts as no change below, so two devices never send each other such snapshots.
2. Read the remote ref R and pull the objects it reaches, without moving any local ref.
3. Compare L and R by their history:
   - Same snapshot, or R is an ancestor of L: push L.
   - L is an ancestor of R: apply R to the folder (section 5) and move the local ref to R.
   - Otherwise both devices changed something since their last common snapshot B: merge (section 4) into a new snapshot M with parents L and R, apply M, push M. A merge equal to R in content is applied as R.

   The folder ref and the shared ref then point to the result.
4. A push that loses against a device that pushed in the meantime (FORMAT.md §15.5) starts the round again, at most three times.

| Mode | What it does |
| --- | --- |
| `two-way` | All of the above |
| `send` | Backs up and pushes; the folder is never changed. If the remote has snapshots this device does not have, the round stops with a conflict (exit code 1, error kind `conflict`) |
| `receive` | Pulls and applies; this device's snapshots are never pushed. A file changed here is kept, and the remote version is written as a conflict copy (section 4) |

## 4. Merge

The merge compares the base B, L and R path by path, recursing into folders that are folders on every side.

| B → L | B → R | Result |
| --- | --- | --- |
| unchanged | changed or deleted | R's version |
| changed or deleted | unchanged | L's version |
| changed | changed the same way | That version |
| changed | changed differently | **Conflict:** L's version stays at the path; R's version is added as `name (conflict HOST YYYY-MM-DD HH-MM).ext` |
| deleted | changed | **Conflict:** the changed file is kept |
| changed | deleted | **Conflict:** the changed file is kept |
| added | added differently | **Conflict:** as "changed differently" |

Two entries are the same when their kind, content and permission bits are equal; a different modification time alone is not a change. `HOST` is the host of the snapshot that brought the other version and the time is that snapshot's, in UTC; when the name is taken, a number is added before the closing parenthesis. Every conflict is listed in the result of the round and in the message of M, so it can be found in `apeiron log` later.

A conflict is resolved by keeping one version: deleting the copy keeps the file at the path, and moving the copy onto the path keeps the other version. The Sync page of the desktop interface does either with one button (DESKTOP.md §2), and the API's `conflicts` and `resolve_conflict` do the same for programs (API.md §8). The next round takes the choice to the other devices like any other change.

## 5. Applying a snapshot to the folder

The folder may change while a round runs. Every step is checked against L, the snapshot that recorded the folder in step 1:

- A file is replaced or deleted only if its size and modification time are still those in L; otherwise it is left alone and reported as "changed during sync", and the next round picks it up. A version that could not replace it, or that would be written where a file appeared meanwhile, is written beside it as a conflict copy.
- A new or replaced file is written to a temporary file `.apeiron-sync-…` in the same folder and renamed over the target, so a file is either old or new, never half. Sync never stores such files and removes those older than an hour, left by an interrupted round.
- A folder is removed only when it is empty after its files were removed; a file that appeared in it meanwhile keeps it.
- Permissions and modification times are set as in `restore`; owners are not.

The folder ref moves only after the folder has been applied. An interrupted apply leaves some files new and some old; the next round backs that up as a new L, and the merge finds that those files changed the same way on both sides.

### 5.1 Paths left alone

`--exclude <pattern>` and the folder's `.apeironignore` ([CLI.md](CLI.md) §4.1) name paths this device leaves alone, which also gives selective sync: other devices keep such a file, and this one neither receives it nor removes it.

- L takes the entry of a left-out path from the snapshot of the folder ref instead of from the disk, so leaving it out is not a deletion and spreads to nobody. A folder gone from the disk keeps only its left-out paths in L. A path no earlier snapshot holds stays only on this device.
- A path this device left out in its last round, which a changed rule no longer leaves out, is not a deletion either: while it is missing from the disk, L keeps its entry, and once the round ends it is written to the disk from the new snapshot. The rules of the last round are kept in this copy of the repository only (FORMAT.md §2).
- Applying a snapshot skips left-out paths: what is on the disk there is neither replaced nor removed, and nothing is written there. A folder another device removed stays while a left-out file is in it, and is reported as left for the next round.
- `.apeironignore` is synced as any file, so a rule added on one device reaches the others in the next round; `--exclude` holds for the device that gives it, which is the way to choose per device.
- `apeiron switch` leaves alone what the folder's `.apeironignore` names in the same way.

## 6. Clone

`apeiron clone` creates a new local repository from a remote (FORMAT.md §15.6): it copies `config` and `keys/`, creates the folders of a repository, then pulls every ref of the remote and names it `origin`. The password of the remote repository opens the clone. This is the only operation that copies keys from a remote.

## 7. Without a remote

Two devices can sync without a disk or server between them: one offers its own repository, and the other uses it as its remote. Both need the same encrypted repository; the key is what lets them in.

```text
# On the desktop, which holds the repository:
$ apeiron peer serve --pair
On your other devices, with the same repository's key:
  apeiron remote add desktop 'peer://desktop:7865#3f9a…e1'
For ten minutes a new device may also copy it: apeiron clone 'peer://desktop:7865#3f9a…e1' <folder>
# On the laptop, the first time:
$ apeiron clone 'peer://desktop:7865#3f9a…e1' ~/apeiron
$ apeiron sync ~/Documents origin
```

| Rule | Detail |
| --- | --- |
| Address | `peer://<host>[:<port>]#<fingerprint>`, port 7865 by default; the fingerprint is the SHA-256 of the device's self-signed certificate, made once per repository folder and kept in the state folder (`peer/`), so the address stays the same |
| Connection | HTTPS; the certificate must be exactly the one the address names, so no one in between can pose as the device |
| Access | Every request shows a token that only a holder of the repository's data key can make (FORMAT.md §15.9); a device without it is refused. The address holds no secret, so it can be written down or shown in reports |
| Pairing | `--pair` also lets a device read without the token for ten minutes, so a new device can clone before it has the key. Reading gives the encrypted data and the key files, which are protected by the password (FORMAT.md §14.2); use it on a network you trust |
| Sync | The device that serves is a remote like any other: sync, push, pull and `gc --remote` work through it. It does not sync its own folder by serving; it runs `apeiron sync` against the other device, or the other device's rounds bring its changes when it syncs with a remote of its own |

Both devices must be reachable on the network.

### 7.1 Finding a device on the local network

`apeiron peer serve` also announces itself on the local network with multicast DNS, as the service `_apeiron._tcp`, unless `--no-announce` is given or it listens only on this computer. `apeiron peer find` listens for three seconds (`--wait <seconds>`) and lists the devices that serve the same repository, each with the address to add as a remote:

```text
$ apeiron peer find
desktop 88a29239  peer://192.168.1.20:7865#88a29239…19
Use one with: apeiron remote add <name> 'peer://192.168.1.20:7865#88a29239…19'
```

The announcement names no repository: it holds the device's fingerprint, a random value and a tag made from that value with the repository's data key, so only a device holding the key recognizes it, and announcements on two networks cannot be tied to one repository. Finding a device changes nothing about trust: the connection still checks the fingerprint, and every request still shows the token (§7). A network that drops multicast, as many guest and company networks do, only loses finding; the address still works when typed.

## 8. Dotfiles

`apeiron dotfiles` keeps chosen files of the home folder, such as `.bashrc`, `.gitconfig` and `.config/nvim`, equal on several devices, without syncing the rest of the home folder.

| Command | What it does |
| --- | --- |
| `apeiron dotfiles add <path>...` | Adds files or folders inside the home folder to the list `~/.apeiron-dotfiles`: one path from the home folder per line |
| `apeiron dotfiles remove <path>...` | Takes them off the list; nothing is deleted, here or elsewhere |
| `apeiron dotfiles list` | Shows the list |
| `apeiron dotfiles sync <remote>` | Syncs the home folder with the ref `sync/dotfiles`, leaving out everything but the list and the paths on it (`+` patterns, CLI.md §4.1) |

The list is synced too, so a new device needs only `apeiron clone` and `apeiron dotfiles sync origin`: the first round brings the list, and a second round in the same command brings what it names. Taking a path off the list leaves it alone, as any path left out (section 5.1). A file that differs on both devices at the first round becomes a conflict copy; `--mode receive` on a new device takes the other device's versions without sending its own.

## 9. Not part of this work item

| Item | Where |
| --- | --- |
| Finding devices beyond the local network | Not planned: multicast stays on one network; a device elsewhere is named by its address (section 7) |
| Choosing per device with a file that does not sync | `--exclude` covers it for now |

## 10. Crates

| Crate | Role | Status |
| --- | --- | --- |
| `apeiron-services` | The round, merge and applying a snapshot to a folder | Done |
| `apeiron` | `clone` (API.md §8.2) | Done |
| `apeiron` | `sync` operation (API.md §8.3) | Done |
| `apeiron-cli` | `apeiron clone` | Done |
| `apeiron-cli`, `apeiron-daemon` | `apeiron sync`, `do = "sync"` | Done |
| `apeiron-remote`, `apeiron-server`, `apeiron-cli` | `peer://` remotes, `apeiron peer serve`, `apeiron peer find` (section 7) | Done |

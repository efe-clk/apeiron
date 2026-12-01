> **Türkçe:** [ROADMAP.tr.md](ROADMAP.tr.md)

# Apeiron Roadmap

The expensive decisions (format, object model, API and plugin boundary) are made in Stage 0; everything else is built on top of that foundation. Every stage leaves a product that is usable on its own. The stages and exit criteria come from [VISION.md](VISION.md).

**Current stage: Stage 5 — Enterprise (In progress).** Stage 0 and Stage 1 were completed on 2026-10-28, Stage 2 and Stage 3 on 2026-10-29, Stage 4 on 2026-10-30; the one-month tests of Stage 1 and Stage 2 were skipped by the owner's decision.

## 1. Overview

```mermaid
flowchart LR
    S0["Stage 0<br/>Format and core<br/>Done"]
    S1["Stage 1<br/>Local MVP<br/>Done"]
    S2["Stage 2<br/>Remote and sync<br/>Done"]
    S3["Stage 3<br/>Developer and ecosystem<br/>Done"]
    S4["Stage 4<br/>Interfaces and multi-user<br/>Done"]
    S5["Stage 5<br/>Enterprise<br/>In progress"]
    S0 --> S1 --> S2 --> S3 --> S4 --> S5
```

| Stage | Scope | Exit criterion | Status |
| --- | --- | --- | --- |
| 0. Format and core | Object model and format specification, storage engine, integrity verification, Rust API draft | Specification written; no data loss in power-failure tests | Done |
| 1. Local MVP | CLI; taking snapshots, history, file-level diff, restore, verification; local and external disk backup targets; tar, zip and 7z export | Backing up and restoring your own data with nothing but Apeiron for one month | Done (one-month test skipped) |
| 2. Remote and sync | Background service, scheduled backup, encryption, SFTP and S3 targets, one-/two-way sync, conflict detection, restore test | One month of trouble-free sync between two devices and a remote server | Done (one-month test skipped) |
| 3. Developer and ecosystem | Branching and merging, Git import/export (goal: Git network protocol), C ABI and Python SDK, WebAssembly plugin system, text diff plugin, search | A real Git repository can be moved into Apeiron and back | Done |
| 4. Interfaces and multi-user | Desktop and web interface, users and permissions, audit log, sharing | A non-technical user can back up and restore without the CLI | Done (installers since the first release, 0.1.0) |
| 5. Enterprise | Central identity, multi-tenant use, replication, high availability, immutable archive, compliance reports | First enterprise pilot installation | In progress |

## 2. Stage 0 — Format and core

**Exit criterion:** Specification written; no data loss in power-failure tests.

| # | Work item | Status | Notes |
| --- | --- | --- | --- |
| 1 | Storage format specification ([FORMAT.md](FORMAT.md)) | Done | Version 1 approved on 2026-10-27 |
| 2 | Cargo workspace skeleton and CI (fmt, clippy, test) | Done | Linux x86_64/aarch64, macOS, Windows |
| 3 | Storage engine: chunk write/read, BLAKE3 verification, atomic ref update | Done | Packs, indexes, refs and reflogs in `apeiron-core` |
| 4 | Canonical CBOR encoding of blob, tree and snapshot ([FORMAT.md](FORMAT.md) §6) | Done | With `minicbor`; non-canonical objects are rejected |
| 5 | Power-failure and corruption tests ([FORMAT.md](FORMAT.md) §10) | Done | A crash and a full disk are simulated at every change to the disk; a bit flip is tested at every byte of a pack |
| 6 | Rust API draft | Done | [API.md](API.md) §8, implemented in `apeiron-core`; the separate `apeiron` crate followed with the CLI in Stage 1 |

On Windows, renames use `MOVEFILE_WRITE_THROUGH` ([FORMAT.md](FORMAT.md) §9.1) through the small `apeiron-sys` crate ([ADR-014](DECISIONS.md#adr-014-a-small-system-crate-for-unsafe-os-calls)).

## 3. Stage 1 — Local MVP

**Exit criterion:** Backing up and restoring your own data with nothing but Apeiron for one month.

| Work item | Status |
| --- | --- |
| CLI (all operations, JSON output, progress, cancellation) | Done |
| Taking snapshots, history, file-level diff | Done |
| Restore and verification (scrub) | Done |
| Local and external disk backup targets | Done |
| tar, zip and 7z export | Done |
| Garbage collection, repository locks, pack merging | Done |
| Opening a repository with a damaged index by rebuilding it from the packs | Done |

## 4. Stage 2 — Remote and sync

**Exit criterion:** One month of trouble-free sync between two devices and a remote server.

The work items are done in this order, because each builds on the one before: remote targets must only ever receive encrypted data, and the background service schedules what the earlier items provide.

| # | Work item | Status |
| --- | --- | --- |
| 1 | Client-side encryption ([FORMAT.md](FORMAT.md) §14) | Done |
| 2 | Remote targets (folder, SFTP, S3) with push and pull ([FORMAT.md](FORMAT.md) §15) | Done |
| 3 | Background service (daemon), scheduled backup, restore test ([DAEMON.md](DAEMON.md)) | Done |
| 4 | One-way and two-way sync, conflict detection ([SYNC.md](SYNC.md)) | Done |

## 5. Stage 3 — Developer and ecosystem

**Exit criterion:** A real Git repository can be moved into Apeiron and back.

The exit criterion came first; it was met on 2026-10-29 with item 1, and the stage was completed the same day with the other items. The plugin system comes before the text diff plugin, which is its first user.

| # | Work item | Status |
| --- | --- | --- |
| 1 | Git import/export ([GIT.md](GIT.md); clone, fetch and push over HTTP from `apeiron web` in §7 there; SSH remains a goal) | Done |
| 2 | Branching and merging ([BRANCH.md](BRANCH.md)) | Done |
| 3 | Search ([SEARCH.md](SEARCH.md)) | Done |
| 4 | C ABI and Python SDK ([SDK.md](SDK.md)) | Done |
| 5 | WebAssembly plugin system ([PLUGIN.md](PLUGIN.md)) | Done |
| 6 | Text diff plugin ([TEXT.md](TEXT.md)) | Done |

## 6. Stage 4 — Interfaces and multi-user

**Exit criterion:** A non-technical user can back up and restore without the CLI.

The desktop interface comes first, because it alone meets the exit criterion; the web interface reuses its pages; users and permissions come before the audit log and sharing, which record and use them.

| # | Work item | Status |
| --- | --- | --- |
| 1 | Desktop interface ([DESKTOP.md](DESKTOP.md)) | Done |
| 2 | Web interface ([WEB.md](WEB.md)) | Done |
| 3 | Users and permissions ([USERS.md](USERS.md)) | Done |
| 4 | Audit log ([AUDIT.md](AUDIT.md)) | Done |
| 5 | Sharing ([SHARE.md](SHARE.md)) | Done |
| 6 | Terminal interface ([TUI.md](TUI.md)), added after the first release | Done |

## 7. Stage 5 — Enterprise

**Exit criterion:** First enterprise pilot installation.

Central identity comes first, because a pilot organization signs its people in through its own identity provider before anything else.

| # | Work item | Status |
| --- | --- | --- |
| 1 | Central identity ([IDENTITY.md](IDENTITY.md)) | Done |
| 2 | Multi-tenant use ([TENANTS.md](TENANTS.md)) | Done |
| 3 | Replication and high availability ([REPLICATION.md](REPLICATION.md)) | Done |
| 4 | Immutable archive ([ARCHIVE.md](ARCHIVE.md)) | Done |
| 5 | Compliance reports ([REPORTS.md](REPORTS.md)) | Done |

Every work item is done (2026-10-30); the stage ends with its exit criterion, the first enterprise pilot installation.

## 8. Not written yet

[VISION.md](VISION.md) and the other documents ask for these, and no stage above delivered them. Their order is the owner's decision; none of them is scheduled.

| Need | Asked for in | What happens today |
| --- | --- | --- |
| Measuring the performance targets on a Raspberry Pi 4 | [VISION.md](VISION.md), [API.md](API.md) §4 | Measured on a stronger computer ([PERFORMANCE.md](PERFORMANCE.md)); it needs the device |
| More standards in reports | [REPORTS.md](REPORTS.md) §6 | ISO/IEC 27001, SOC 2, the GDPR and NIS2 |
| Format upgrade tool | [FORMAT.md](FORMAT.md) §18 | The format is at version 1 |

## 9. After the first release

The owner asked on 2026-11-20 for these features, for personal developers and organizations alike, and for a release after each one. They are written in this order, each as the next minor version.

| Release | Work item | Status |
| --- | --- | --- |
| `0.2.0` | Observability: Prometheus `/metrics` and webhooks when a job ends or fails (Slack, Teams, PagerDuty) ([DAEMON.md](DAEMON.md) §7, §8) | Done |
| `0.3.0` | Developer presets: ready exclusion rules (`target/`, `node_modules/`, `.venv` …), `.gitignore` files on request (`--gitignore`, ADR-039 stays the default), dotfiles synced between devices with one command (ADR-054) | Done |
| `0.4.0` | Ransomware early warning: an alarm when the share of changed files or their entropy jumps, and on request an immutable lock of the target ([CLI.md](CLI.md) §4.3) | Done |
| `0.5.0` | Quotas per tenant and user, bandwidth limits ([VISION.md](VISION.md)), users made and closed through SCIM ([USERS.md](USERS.md) §2.1, §4.1, [TENANTS.md](TENANTS.md) §2.1) | Done |
| `0.6.0` | Trust in releases: fuzzing of the format, reproducible builds, releases signed with Sigstore ([SECURITY.md](../SECURITY.md) §4) | Done, except that `apeiron` is not yet byte-identical between builds: Wasmtime's generated code differs |
| `0.7.0` | Packages: Homebrew, AUR, winget, Chocolatey, Flathub, RPM and Nix, beside the `.deb` and `cargo install --git` ([GUIDE.md](GUIDE.md) §2.4) | Done for RPM, Homebrew and Nix; the AUR, Chocolatey and winget files are written for each release and wait for the owner's accounts; Flathub is not prepared |
| `0.8.0` | `apeiron mount`: every snapshot as a read-only folder through FUSE (Linux, macOS) and ProjFS (Windows) ([MOUNT.md](MOUNT.md)) | Done for Linux; macOS and Windows are not built |
| `0.9.0` | Importing restic and Borg repositories, and the large files of Git LFS ([CLI.md](CLI.md) §4.4, [GIT.md](GIT.md) §2.3) | Done |
| `0.10.0` | Checkpoints for AI agents, undoing an agent's work, and an MCP server for history, diff and search ([AGENTS.md](AGENTS.md)) | Done |
| `0.11.0` | Application-consistent backups: PostgreSQL and MySQL dumps, Windows VSS, btrfs, ZFS and LVM snapshots, Docker volumes, Kubernetes volumes ([CONSISTENT.md](CONSISTENT.md)) | Done; PostgreSQL, btrfs and Docker were tried, the others not yet |
| `0.12.0` | Key management: AWS and GCP KMS, HashiCorp Vault, PKCS#11 HSMs, key rotation, a recovery key split K of N with Shamir's scheme ([KEYS.md](KEYS.md)) | Done; Vault, AWS KMS and PKCS#11 were tried, Google Cloud KMS not yet |
| `0.13.0` | An rclone backend, for the storage services rclone reaches ([CLI.md](CLI.md) §2.2) | Done |
| `0.14.0` | OpenTelemetry traces ([DAEMON.md](DAEMON.md) §9) | Done; tried with Jaeger 2.11 |

Not in this list: an external security audit, which needs a third party the owner chooses, and the format upgrade tool, which waits for format version 2 (§8). Releases are signed with Sigstore only, so macOS and Windows still warn about them; publishing to crates.io stays postponed.

## 10. Deferred work items

The owner asked on 2026-12-01 for the work items the documents leave for later, in this order, from small to large. Making and publishing packages waits, and so do the items that need a device, an account or a third party: measuring on a Raspberry Pi 4, the AUR, Chocolatey, winget and Flathub packages, trying Google Cloud KMS, the enterprise pilot and the external security audit. The format upgrade tool still waits for format version 2. No version is tagged for these items.

| # | Work item | Status |
| --- | --- | --- |
| 1 | `restore --overwrite` ([CLI.md](CLI.md) §8) | Done |
| 2 | Legal holds on the Retention page ([ARCHIVE.md](ARCHIVE.md) §6) | Done |
| 3 | Importing RAR archives ([CLI.md](CLI.md) §4.2) | Done |
| 4 | Hooks of more events ([PLUGIN.md](PLUGIN.md) §7) | Done: `import` and `merge` |
| 5 | AWS profiles, single sign-on and instance roles; Google Cloud service account files ([KEYS.md](KEYS.md) §4) | Done |
| 6 | Single Logout of SAML ([IDENTITY.md](IDENTITY.md) §7) | Done; not tried with Keycloak yet |
| 7 | Required approvals and comments on one line ([REVIEW.md](REVIEW.md) §5) | Done |
| 8 | Spans inside a job and trace context from a caller ([DAEMON.md](DAEMON.md) §10) | Done; tried with Jaeger 2.11 |
| 9 | MCP tools that change the repository ([AGENTS.md](AGENTS.md) §5) | Done |
| 10 | Finding devices on the local network ([SYNC.md](SYNC.md) §9) | Done |
| 11 | Mounting a remote without a local repository ([MOUNT.md](MOUNT.md) §5) | Done |
| 12 | MongoDB dumps ([CONSISTENT.md](CONSISTENT.md) §3) | Done; tried with MongoDB 8.0 |
| 13 | NIS2 in reports ([REPORTS.md](REPORTS.md) §6) | Done |
| 14 | A plugin that merges XML ([TEXT.md](TEXT.md) §5) | Done, in the text plugin |
| 15 | Trees and search results in pages ([API.md](API.md) §4) | Waiting |
| 16 | Sync and verification rules as policy ([ARCHITECTURE.md](ARCHITECTURE.md)) | Waiting |
| 17 | Exporter plugins and previews of type drivers ([ARCHITECTURE.md](ARCHITECTURE.md)) | Waiting |
| 18 | A written versioning policy ([API.md](API.md) §6) | Waiting |
| 19 | A byte-identical `apeiron` binary (§9, `0.6.0`) | Waiting |
| 20 | `apeiron mount` on macOS and Windows ([MOUNT.md](MOUNT.md) §5) | Waiting |
| 21 | SDKs for Go, C#, Java/Kotlin, Swift, JavaScript/TypeScript and Zig ([SDK.md](SDK.md)) | Waiting |
| 22 | Trying MySQL, ZFS, LVM and Kubernetes where this computer can ([CONSISTENT.md](CONSISTENT.md)) | Waiting |

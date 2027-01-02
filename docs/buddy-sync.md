# `buddy sync` behavior

Run `buddy init --path DIR` once per device, adding `--new` on the first one.
Use a trusted private folder. Your file provider replicates it between machines.
Wait for replication before switching devices. Buddy does not contact the
provider or push Git repositories.

```sh
buddy sync --dry-run  # preview all changes without writes or installers
buddy sync            # sync skills and tasks, archive history
buddy sync --skills   # skills only
buddy sync --history  # archive only
```

## Scheduled tasks

Default sync includes [registered systemd user tasks](tasks.md). Only the
owner publishes definitions, selected records and timer results. Other
devices restore standby files. Neither `--skills` nor `--history` changes tasks.

## Skills

Sync scans the six native [skill locations](agent-home.md#duplicate-installations).
New portable custom skills go into the shared profile. Machine-local Skills CLI
entries and gstack are excluded. New candidates rejected by snapshot checks
are reported as skipped. Review the preview for private material before sharing.
The filters cannot detect every secret.

On Unix, edit the installed skill directly. Sync converts old store links to
an editable working directory with aliases for other clients. It compares the
local and shared versions with the last successful version for this profile in
`~/.local/state/buddy`. A change on one side updates the other. Replaced
working directories are backed up under `~/.local/state/buddy/backups`.
If both differ, or no common version is known, sync keeps both versions and
exits nonzero. Compare them, merge into the working copy, then explicitly
select it with `buddy import --only --from /path/to/skill --write` and sync again.
Independent installations require manual comparison. Deleting a local skill
does not remove its pin. Sync restores missing pinned skills. Removing a pin
never deletes local files.

Skills CLI registrations share sources, not installed contents. Sync can run
`npx --yes skills add` to restore missing skills from a trusted profile.
It records local source changes when the shared source still matches the
previous version. A conflicting existing installation requires manual review
and reinstall with Skills CLI. Upstream package upgrades remain explicit.
Sync leaves global instructions and gstack setup alone.

An archive-only setup continues to work without a profile. An initialized
profile alone can sync skills without an archive. Weekly reports and manual
runs with `--home` only archive history.

## History

Buddy incrementally copies local conversations and Codex memory documents
into the archive. It never imports archived sessions into live agent homes.

## Configuration and usage

Configure the same archive path and a different device name on every device in `~/.config/buddy/config.toml`:

```toml
[sync]
path = "/path/to/cloud-synced-folder/buddy-history"
device = "work-laptop"
```

Run a manual sync:

```sh
buddy sync
buddy sync --agents codex,claude
```

`--path`, `--device`, and `--home` override configuration values. `--agents` limits history sources only.

## Synced content

buddy does not copy the entire HOME directory. It archives the following files.

| Source | Synced content |
| --- | --- |
| ChatGPT web | Written directly by the browser receiver; not scanned or migrated by `buddy sync` |
| Codex | JSONL files under `.codex/sessions` and Markdown documents under `.codex/memories` and `.codex/memories_v2` |
| Cursor | JSONL files under `agent-transcripts` in `.cursor/projects` |
| Claude | JSONL files under `.claude/projects` |
| Gemini | Classic session JSON, `.project_root`, Antigravity transcripts, and `history.jsonl` |

Default sync and `--agents codex` archive non-hidden `.md` files recursively under
`devices/<device>/home/.codex/{memories,memories_v2}/`. Symlinks, hidden state
and databases are excluded. Each Codex installation maintains its own memory.
Search archived summaries across devices for leads, then verify decisions against
the original sessions. Deleted memories may remain in the archive. Weekly reports
use conversation messages only. A configured `wr run` also archives memories
during its usual sync step.

Coding history is namespaced by device. ChatGPT keeps one latest complete file
per account/conversation in `chatgpt/<account>/YYYY/MM/DD/<conversation-id>.json` instead.
The browser receiver writes there directly when `[sync].path` is configured.
`buddy sync` does not scan or migrate local or archived ChatGPT snapshots.
Receiver startup retains compatibility migration for legacy archives. Provider
`update_time` orders versions; `captured_at` breaks ties. Older versions cannot
replace newer ones through buddy on the same machine. External cloud clients
can still introduce conflicts between independently writing devices; use one
writing device when strict ordering is required.

The archive layout is:

```text
<sync.path>/
|-- chatgpt/<account>/YYYY/MM/DD/<conversation-id>.json
`-- devices/
    |-- work-laptop/
    |   |-- .buddy-sync-manifest.json
    |   `-- home/.codex|.cursor|.claude|.gemini/...
    `-- home-pc/
        |-- .buddy-sync-manifest.json
        `-- home/...
```

Every run scans supported files and computes a content digest:

- New files are copied into the current device archive and counted as `created`.
- Files whose content changed are safely replaced and counted as `updated`.
- Files with the same digest and size are not rewritten and are counted as `skipped`.
- Deleting local history does not delete its archived copy.
- Symbolic links are not followed.
- A destination inside a source history directory is rejected to prevent recursive copies.
- One file failure does not stop the remaining files, but the command ultimately fails and lists the errors.

Both history files and the manifest are written to a temporary file in the destination directory before replacing the live file. If replacement fails, buddy attempts to restore the previous file so readers do not observe a partially written file.

## Weekly-report integration

With a complete `[sync]` configuration:

- `buddy wr run` synchronizes the current device first, then reads every `devices/*/home` plus the current HOME. A sync failure stops report generation to avoid producing an incomplete report.
- `buddy wr run --no-sync` does not write to the archive, but still reads the existing archive and current HOME.
- `buddy wr collect` does not perform a sync, but reads the existing archive and current HOME.
- `buddy wr report` summarizes previously generated daily Markdown and does not read raw history again.
- Without `[sync]`, all `wr` commands retain their original local-only behavior.

The archive and current HOME can contain copies of the same session. Collection deduplicates coding histories by agent, session ID, project, and message content.
ChatGPT web histories select the newest complete snapshot per account and conversation
before reading the current branch and filtering message dates. See [ChatGPT sync](chatgpt-sync.md).
`buddy sync` archives coding histories and Codex memories. It does not contact ChatGPT or trigger the extension.

## History sequence diagram

```mermaid
sequenceDiagram
    actor User
    participant Buddy as buddy CLI
    participant Local as Current device HOME
    participant Archive as Shared archive
    participant Provider as External sync provider
    participant Collect as Weekly report collector
    participant LLM as AI CLI / API

    User->>Buddy: buddy sync --history
    Buddy->>Local: Scan chats and Codex memories
    Buddy->>Archive: Read the device manifest
    Buddy->>Local: Compute content digests
    Buddy->>Archive: Update chats and Codex memories
    Buddy->>Archive: Atomically update the manifest
    Archive-->>Provider: External product replicates the folder
    Buddy-->>User: Print created / updated / skipped / failed

    Note over Buddy: With [sync] configured, wr run archives history first
    User->>Buddy: buddy wr run
    Buddy->>Collect: Read HOME, device archives, and shared ChatGPT files
    Collect->>Collect: Read latest ChatGPT conversations; deduplicate coding messages
    Collect-->>Buddy: Create daily Markdown for the date range
    Buddy->>LLM: Submit the weekly-report prompt
    LLM-->>Buddy: Return the weekly report
    Buddy-->>User: Write report.md
```

The editable draw.io version is [`buddy-sync-sequence.drawio`](buddy-sync-sequence.drawio). Its generator input is [`buddy-sync-sequence.json`](buddy-sync-sequence.json).

> Raw conversations may contain source code, filesystem paths, prompts, and secrets. buddy does not encrypt the archive, so use only a trusted synchronization directory.

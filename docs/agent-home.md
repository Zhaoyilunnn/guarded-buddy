# Agent home

A private folder holds reviewed skill snapshots and optional instructions.
Your file sync provider replicates it. Git is optional. Keep it separate from the application and raw archive.
Only restore repositories you trust. Skills can include programs and instructions
that agents may execute.

## Shared storage

Pass a trusted sync folder to `buddy init --path DIR`. Both supported layouts
keep the conversation archive separate from the agent profile.

```text
DIR/
├── history/    devices/ and chatgpt/
└── home/       buddy.toml, buddy-lock.toml, store/, optional skills-cli.toml and AGENTS.md
```

When DIR already contains `buddy-history/` or `buddy-home/`, buddy uses those
two sibling names instead. Pass their parent. Never put an agent profile in
the archive. Buddy records the resolved folders as `sync.path` and
`profile.path` in this machine's config. Existing settings must match.
With no sync settings, buddy generates a stable device ID on first setup.
`buddy sync` populates the archive. Wait for the provider to finish downloading
files before opening a profile on another device. Run `buddy init` after
changes to refresh links. Clients need access to the mounted folders.

To migrate a local profile, close clients, copy the contents of
`~/.agents/buddy` excluding Git metadata into the shared profile, and verify
the copy. On Unix, move the old directory to a local backup and replace it
with a symlink to the shared profile to keep existing links working.
Run `buddy init --path DIR` followed by `buddy init --check`.

Use one writer at a time and wait for sync between machines. Each pin saves
the previous lock under `lock-history/<sha256>.toml`. To roll back, preserve
the current lock, copy the desired version over `buddy-lock.toml`, and run
`buddy init`. Review installed entries that no longer have pins. A local
writer guard and change checks cannot serialize offline machines. Resolve
provider conflict copies manually. Only remove a stale `.buddy-writing`
directory after confirming that all writers have stopped.

## First machine

```sh
buddy init --new --path "$HOME/Cloud/buddy"
buddy import
buddy import --from ~/dotfiles --from /mnt/c/Users/example
buddy import --write
buddy capture --only --from ~/.codex/skills/my-skill --write
buddy capture --instructions ~/portable-instructions.md --write
buddy init --check
buddy init
```

Choose the roots you need. Repeat the preview with the same options and
`--write` to persist it. `--new` creates an empty profile without
network access. `import` and `capture` share the same scanner. Use either
after third-party installs, local edits or upgrades. Both default to preview.
`--skill NAME` limits the skill scan. Instructions are imported only when
specified. Review absolute paths, private information and host-specific
instructions first. Existing different profile instructions are preserved.

The scanner reads direct skill directories under `.agents`, `.codex`,
`.claude`, `.cursor`, `.gemini` and `.gemini/config`, plus
`.local/share/chezmoi/dot_codex/skills` and `dot_codex/skills`.
`--from` accepts another home, a local checkout, a skills directory or an
individual skill. `--only` excludes the default home. A directory with
`SKILL.md` is a single skill. Review plugins and tools separately.

* The directory name identifies a skill. Matching content collapses to one
  snapshot. Conflicts and changed pins require an explicit selection with
  `--only --from /path/to/skill`. Missing skills remain pinned.
* Review stderr. Writes keep successful pins and return nonzero on unresolved
  entries. Snapshots include scripts and assets. Nested links, special files,
  likely secrets and skills over 64 MiB are rejected. Git metadata, node_modules,
  .venv, __pycache__, target and .DS_Store are excluded. Secret detection is
  heuristic. Check binary files, licenses and the full staged diff before sharing.
* `buddy-lock.toml` maps each name to its origin hint and SHA-256 snapshot identifier.
  The digest covers relative paths and file bytes. Git tracks executable bits.
  Sources include local, chezmoi, learned and Skills CLI origin names.
  Remote registrations in `~/.agents/.skill-lock.json` go into
  `skills-cli.toml` instead. Buddy leaves the Skills CLI lockfile to its owner.
* Keep `store/<hash>` immutable, including through symlinks. Edit a separate
  checkout and pin the result. Old objects stay available. If a snapshot was
  edited in place, preserve the edits separately before restoring it from Git.

### Optional Git workflow

Use `buddy init --new` without a path on an unconfigured machine for a local
profile at `~/.agents/buddy`. To version that profile separately, run

```sh
cd ~/.agents/buddy
git init
echo 'store/** -text' > .gitattributes
git status --ignored
git add buddy.toml buddy-lock.toml .gitattributes
git add -f store
# Stage skills-cli.toml, AGENTS.md, gstack.rev and other reviewed profile files if present.
git diff --cached --stat
git diff --cached
git commit -m "Capture agent environment"
gh repo create buddy-home --private --source=. --remote=origin --push
```

Force-add only the reviewed snapshot tree to include assets ignored by upstream
rules. Keep account credentials, learned evidence and conversation logs off Git.

### Portable paths

Use a runtime lookup or a per-machine environment variable such as
`OBSIDIAN_VAULT` for local directories. Verify the selected root exists and
ask which one to use when discovery finds several. Keep actual paths out of
the shared profile. New imports, updates and accepted proposals screen skill
entry files and instructions for common WSL drive mounts and named home
directories on Linux, macOS and Windows. This heuristic can flag examples
and does not check every possible path or auxiliary script. Existing pins
remain readable. To migrate one, edit a separate copy, pin it with
`buddy update NAME --from DIR --write`, then run `buddy init`.

## New machine

Install the desired clients and wait for file sync. Choose the local path on this device.

```sh
git clone https://github.com/Zhaoyilunnn/guarded-buddy
cd guarded-buddy
cargo install --path .
buddy init --path "$HOME/Cloud/buddy"
buddy init --check
```

With a configured profile, subsequent runs only need `buddy init`.
For optional Git restore on an unconfigured machine, omit `--path`. The first clone uses `--from URL_OR_LOCAL_GIT_REPO`, then `BUDDY_REPO`,
then the authenticated GitHub user's `buddy-home`. Later runs use the local
profile. To refresh a checkout, run `git -C ~/.agents/buddy pull --ff-only`
and then `buddy init`. Git publication stays explicit.

Edit `buddy.toml` in the active profile to select deployment paths.

```toml
agents = ["codex", "claude", "cursor", "gemini", "agy"]
```

| Client | Skills | Optional profile AGENTS.md |
| --- | --- | --- |
| Codex | ~/.agents/skills | ~/.codex/AGENTS.md |
| Cursor | ~/.agents/skills | Configure user rules in Cursor |
| Gemini CLI and agy | ~/.agents/skills | ~/.gemini/GEMINI.md |
| Claude Code | ~/.claude/skills | ~/.claude/CLAUDE.md |

Shared directories are visible to every client that reads them. The list
selects paths and provides no access isolation. Unix uses individual links.
Other platforms and `buddy init --target /mnt/c/Users/example` use copies.
Buddy preserves conflicting files and reports stale copies. Only links pointing
directly into the profile store can be retargeted. Removing a pin does not
delete installed files. Use `--check` for a read-only path and integrity
check. Restart clients after changes. File checks cannot guarantee model
behavior, cloud client access, login state or external runtime dependencies.

Linked gstack installations are grouped by checkout. Only the Git revision
is saved in `gstack.rev`. Local changes are excluded. Missing gstack reports
an unresolved dependency while other skills still install. After reviewing
the pinned upstream code, install Bun and run `buddy init --setup-gstack`
to clone garrytan/gstack and execute its Claude setup script. The script may
install dependencies and change client configuration. Existing checkouts
are preserved. Repair incomplete installations with upstream tooling.

## Global Skills CLI installations

Use Skills CLI to install and update global skills. Run capture after
installing a skill or changing its source. Review the preview before writing.

```sh
npx skills add mattpocock/skills -g -a codex claude-code --skill tdd
buddy capture --npx
buddy capture --npx --write
```

The `--npx` flag reads the current user's global `~/.agents/.skill-lock.json`
and checks for `~/.agents/skills/<name>/SKILL.md`. It skips unregistered
directories and missing installations. It never scans other agent roots,
captures instructions, or creates snapshots. Use `--skill NAME` to select
one registration. The flag conflicts with `--from`, `--only`, and
`--instructions`. Plain capture also records remote sources.

Buddy stores GitHub repository names, other remote Git URLs, and well-known
base URLs in `skills-cli.toml`. Older well-known entries derive the base from
the URL before `/.well-known/`. Machine-local paths and project dependencies
are excluded from this portable manifest. URLs containing passwords or query
parameters are rejected. Review sources before sharing. Restoring a name
requires the provider to still offer it at the recorded source.

A pinned commit keeps the old name
available if upstream renames a skill. To follow a different ref, reinstall
with Skills CLI and capture the new source. Remove obsolete entries from the
manifest explicitly. Capture keeps missing entries for recovery.

```toml
tdd = "mattpocock/skills"
lark-doc = "https://open.feishu.cn"
decision-mapping = "mattpocock/skills#5d78bd0903420f97c791f834201e550c765699f8"
```

On a new machine, review the sources and install Node.js with npx. Plain
`buddy init` reports missing registrations. Run `buddy init --setup-skills`
to invoke `npx --yes skills add` globally for missing names grouped by
source and ref. This requires network access and runs third-party code.
It targets the shared skills directory through Codex and adds Claude Code
when configured. Existing conflicting paths block installation. Use
`buddy init --check` to verify registrations and skill files offline.
The setup flag cannot be combined with `--check`, `--new` or `--target`.

For older profiles, back up the profile and check local edits before
migrating. Replace Buddy links with Skills CLI installations and remove the
corresponding entries from `buddy-lock.toml` before capturing their sources.
Keep historical objects for rollback. A name cannot appear in both manifests.

## Updating Buddy snapshots

```sh
buddy update example
buddy update example --from ~/src/example
buddy update example --from ~/src/example --write
buddy init
```

A recorded owner/repo hint defaults to GitHub. Explicit sources accept a
trusted Git URL or local checkout. Preview prints old and new hashes.
Inspect changes in the source checkout before writing. An unrelated source
override becomes a local pin. Restoring from the snapshot requires no upstream
access. Review and commit new objects and the lockfile together.

## Learning

```sh
buddy learn --days 30
buddy learn review
buddy learn accept ID
buddy learn reject ID
buddy learn log
buddy init
buddy recall "review"
buddy recall "experiment" --history --days 90
```

Learning reads user messages from live sources and the configured sync
archive. Local mode proposes short explicit instructions beginning with
phrases such as "Always" or "I prefer". Results are candidates for global
use. Reject project-specific directions, pasted text and sensitive details.
Review includes source agent, session and timestamp. Identical proposals
merge evidence. Local decisions and processed IDs live in
`~/.local/state/buddy/learn.json`. Protect that file as private data.

For workflow discovery, explicitly configure an OpenAI-compatible endpoint
in `~/.config/buddy/config.toml` and run `buddy learn --api --days 7`.

```toml
[llm]
api_base_url = "https://example.org/v1"
api_model = "your-model"
api_key_env = "BUDDY_API_KEY"
timeout_secs = 120
```

This sends batches of up to 12 user excerpts (first 1,200 characters each)
to that provider. Redaction cannot catch every secret. Use a trusted endpoint.
The model proposes preferences or Markdown skills with evidence indices.
No tools are exposed. Accepted preferences append to AGENTS.md and may
immediately affect linked clients. Accepted skills create a new pin.
Existing names are protected. Rejected proposals remain local.
Recall searches profile AGENTS.md, PROFILE.md, memory Markdown and pinned
SKILL.md files by case-insensitive substring. History search is opt-in.

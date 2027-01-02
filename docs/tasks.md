# User timers

`buddy sync` publishes explicitly registered systemd user tasks alongside skills
in the trusted private profile. Run `buddy init --path DIR` on another Linux or
WSL device after the provider finishes copying the profile. It restores task files
without starting or enabling timers. Later syncs refresh unchanged standby files.
`buddy init --target` skips tasks. Each device needs its own `sync.device`.

```text
owner's user timers and scripts  →  buddy sync  →  profile/tasks/<name>.json
private profile                  →  buddy init  →  disabled standby files
private profile                  →  buddy sync  →  refreshed standby files
```

## Register a task on its owner

Create `~/.config/buddy/tasks/digest.toml`. The filename selects the working
directory `~/.local/share/digest/`. Specify exact filenames. Timer names are
stems of paired .timer and .service files under `~/.config/systemd/user/`.

```toml
timers = ["digest-prepare", "digest-send"]
dropins = ["digest-prepare.service.d/proxy.conf"]
files = ["generate", "weekly.py", "prompt", "schema.json"]
records = [".md", ".sent", ".pending.log"]
commands = ["codex", "python3"]
requires = [".config/example/login.json"]
```

Only `timers` and `files` are required. Drop-ins are relative to the user
unit directory. Records are named YYYY-MM-DD plus one of the listed suffixes.
Only suffixes ending in .md, .json, .log or .sent are supported. Buddy retains
previous dated records within the configured suffixes and rejects conflicting
delivery receipts. Logs include only warning and error lines with best-effort
secret redaction. Status is the last owner observation, not a full journal.
Each bundle is limited to 16 MiB of UTF-8 JSON. Review the selected files and
the private storage location. Reports, destinations and even error lines may
be sensitive. Never register credentials or raw chat history.

`commands` lists executables to check on PATH. For a first command installed
under HOME, Buddy maps its directory in service files to the destination's
installation directory. Install tools before restore. The fallback is
~/.local/bin. Buddy also maps HOME and the configured history root. Check
proxy addresses, interpreter paths and dependencies locally. Paths in
`requires` are checked relative to HOME and are never read or copied by this
setting. Buddy does not verify login validity.

```sh
buddy sync --dry-run
buddy sync
buddy tasks
buddy init --check
```

`buddy tasks` queries the owner's local systemd user manager when available
and labels saved observations. `buddy doctor` checks installed files, not
delivery. A successful sync does not mean the last scheduled job succeeded.
A local conflict stops that task's restore. Preserve edits and compare against
the trusted profile before retrying. Removing a registration or a file does
not remove the task on other devices. Only enroll trusted, independent units.
Cron, system services, Windows Task Scheduler and cloud automations are outside
this workflow.

## Move execution to another computer

Use one writer at a time. A replicated folder cannot coordinate offline hosts.

1. On the old machine, run `systemctl --user disable --now digest-prepare.timer digest-send.timer`.
   Wait for running services to finish, run `buddy sync`, and verify the
   disabled, inactive timers with `buddy tasks`. Wait for replication.
2. On the new machine run `buddy init --path DIR` or `buddy sync`. Review the
   restored scripts and units. Configure local credentials and dependencies.
3. Run `buddy tasks --take-over digest`. It requires saved stopped timers,
   idle services and matching files. This transfers publication rights only.
   Once the change replicates, move the old machine's registration outside
   `~/.config/buddy/tasks/` before syncing there again.
4. On the new owner run `systemctl --user daemon-reload`, then
   `systemctl --user enable --now digest-prepare.timer digest-send.timer`.
   Check `buddy tasks` and run `buddy sync` to publish the new state.

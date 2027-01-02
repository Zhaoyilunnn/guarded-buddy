# guarded-buddy

`buddy` archives AI chats, writes weekly reports and restores your agent environment.

```text
history  →  buddy wr     →  report.md
history  →  buddy learn  →  review patch  →  profile or project
profile  →  buddy init   →  local agents
profile  ↔  buddy sync   ↔  local skills
profile  ←  buddy sync   ←  registered user timers
profile  →  buddy init   →  standby task files
archive  ←  buddy sync   ←  local chats and Codex memories
```

```sh
cargo install --path .
buddy init --path "$HOME/Cloud/buddy"  # add --new on the first machine
buddy sync --dry-run  # review skills, tasks and history counts
buddy sync         # repeat on each machine after the shared folder settles
buddy doctor       # read-only checks
buddy wr sources   # inspect inputs
buddy wr run       # collect the last 7 days, then summarize in the background
```

First machine? [Sync your skills and create a private profile](docs/agent-home.md).

`buddy learn` and `buddy wr run` share the `[llm]` configuration and default to
Codex CLI. Learning can send redacted conversation and policy excerpts to
the model. Run `buddy learn --offline` for local rule matching or
`buddy learn --pending-only` to analyze saved candidates without scanning history.
Choose another CLI or an OpenAI-compatible
API in [`~/.config/buddy/config.toml`](docs/configuration.md).
To inspect the Markdown before sending it to a model, run `buddy wr collect` first,
then `buddy wr report`.

| Command | What it does |
| --- | --- |
| [`buddy import`](docs/agent-home.md) | Review a specific checkout, registration or instructions file. |
| [`buddy init` / `update`](docs/agent-home.md) | Restore a profile, run Skills CLI with `init --setup-skills`, or change a snapshot pin. |
| [`buddy learn` / `recall`](docs/agent-home.md#learning) | Review, edit and roll back instruction and skill patches, or search local knowledge. |
| [`buddy wr`](docs/wr-run.md) | Collect, summarize, or mail a report via mutt. |
| [`buddy sync`](docs/buddy-sync.md) | Reconcile skills, sync registered tasks and archive chats and Codex memories. Missing registrations can run npx. Deletions never propagate. |
| [`buddy tasks`](docs/tasks.md) | Inspect registered timers, ownership, receipts and last results. |
| [`buddy web serve`](docs/chatgpt-sync.md) | Receive chats saved manually from the [ChatGPT extension](extension/chatgpt). |
| [`buddy doctor`](docs/doctor.md) | Check configuration without network requests or file changes. |
| `buddy completions bash` | Print shell completions for Bash, Zsh (`zsh`), or Fish (`fish`). |

With `[sync]` configured, `buddy wr run` archives this device first, then reads
local history and all archived devices. Your sync service handles replication.

**Privacy** — Archives are unencrypted. Raw chats and CLI logs can contain secrets.

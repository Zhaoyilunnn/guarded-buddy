# guarded-buddy

`buddy` turns AI chat history into a weekly Markdown report.

```text
Codex · Cursor · Claude Code · Gemini · ChatGPT
    └── buddy wr collect  →  daily Markdown
        └── buddy wr report  →  out/<date-range>/report.md
```

```sh
cargo install --path .
buddy doctor       # read-only checks
buddy wr sources   # inspect inputs
buddy wr run       # collect the last 7 days, then summarize in the background
```

`buddy wr run` uses `claude` by default. Choose another CLI or an OpenAI-compatible
API in [`~/.config/buddy/config.toml`](docs/configuration.md).
To inspect the Markdown before sending it to a model, run `buddy wr collect` first,
then `buddy wr report`.

| Command | What it does |
| --- | --- |
| [`buddy wr`](docs/wr-run.md) | Collect, summarize, or mail a report via mutt. |
| [`buddy sync`](docs/buddy-sync.md) | Copy new and changed chats to a per-device archive. Never propagate deletions. |
| [`buddy web serve`](docs/chatgpt-sync.md) | Receive chats saved manually from the [ChatGPT extension](extension/chatgpt). |
| [`buddy doctor`](docs/doctor.md) | Check configuration without network requests or file changes. |
| `buddy completions bash` | Print shell completions for Bash, Zsh (`zsh`), or Fish (`fish`). |

With `[sync]` configured, `buddy wr run` archives this device first, then reads
local history and all archived devices. Your sync service handles replication.

**Privacy** — Archives are unencrypted. Raw chats and CLI logs can contain secrets.

# Configuration

Example `~/.config/buddy/config.toml`. All sections are optional. This example switches the default CLI from `claude` to `codex` and enables sync and email.

```toml
out_dir = "out"

[llm]
backend = "cli"                # cli | api
cli_name = "codex"             # codex | claude | agy | gemini
timeout_secs = 600

[wr]
days = 7
mail_to = ["weekly@example.com"]

[sync]
path = "/path/to/cloud-synced-folder/buddy-history"
device = "work-laptop"          # unique and stable on every device

[web]
max_body_mib = 100             # maximum browser upload request size in MiB
```

Priority: **CLI flag > config > defaults**.

The [agent profile](agent-home.md) uses a separate `~/.agents/buddy/buddy.toml`.
`buddy init` reads `BUDDY_REPO` for an initial clone when `--from` is absent.
`buddy learn --api` requires explicit `llm.api_base_url`, `llm.api_key_env` and
`llm.api_model` even if weekly reports use the CLI.

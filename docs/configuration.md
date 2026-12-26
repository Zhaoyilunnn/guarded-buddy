# Configuration

Example `~/.config/buddy/config.toml`. All sections are optional. This example uses the default Codex CLI and enables sync and email.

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

The [agent profile](agent-home.md) uses a separate `buddy.toml` in the
profile directory. Use `buddy init --path DIR` to configure the local
paths. A typical pair of sections is

```toml
[sync]
path = "/path/to/cloud/buddy/history"
device = "work-laptop"

[profile]
path = "/path/to/cloud/buddy/home"
```

Without `profile.path` the local default is `~/.agents/buddy`.
`buddy init` reads `BUDDY_REPO` for an initial clone when `--from` is absent.
`buddy learn` and weekly reports share the `[llm]` settings. A configured
`cli_cmd` takes precedence over a CLI preset. Learning uses its own prompt
and does not use report templates or mail options. The built-in Codex
learning preset uses the existing login. Use `buddy learn --offline` for
local discovery without a model. See [learning](agent-home.md#learning)
for the data sent to the selected provider.

`buddy learn --api` selects the API for one run. To make it the default
for both workflows, replace the example `[llm]` section with the following
and set the named environment variable.

```toml
[llm]
backend = "api"
api_base_url = "https://api.openai.com/v1"
api_key_env = "OPENAI_API_KEY"
api_model = "gpt-4o-mini"
timeout_secs = 600
```

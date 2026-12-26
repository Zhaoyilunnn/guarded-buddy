//! Application orchestration: thin glue layer wiring cli/config/sources/collect/report.
//! Business logic lives in each module (unit-testable); this layer only sequences steps and converts types.

use std::path::Path;
use std::time::Duration;

use crate::cli::{BackendKind, EffectiveBackend, EffectiveCommon};
use crate::collect::{CollectOutcome, collect};
use crate::domain::{AgentKind, DateRange};
use crate::report::api_backend::{ApiSummarizer, ReqwestClient};
use crate::report::cli_backend::{CliSummarizer, parse_custom_cmd, preset};
use crate::report::{PromptMode, ReportError, Summarizer, assemble_prompt, load_collected_dir};
use crate::sources::{self, HistorySource};
use crate::template::{TemplateContext, TemplateEngine};

/// Build the data-source registry with optional agent filtering.
pub fn build_sources(
    home: &Path,
    agents: &Option<Vec<AgentKind>>,
    include_prompt_history: bool,
) -> Vec<Box<dyn HistorySource>> {
    sources::default_sources_opts(home, include_prompt_history)
        .into_iter()
        .filter(|s| agents.as_ref().is_none_or(|a| a.contains(&s.kind())))
        .collect()
}

/// Build sources for the live home plus every device home in the sync archive.
pub fn build_aggregate_sources(
    home: &Path,
    archive_root: Option<&Path>,
    agents: &Option<Vec<AgentKind>>,
    include_prompt_history: bool,
) -> Vec<Box<dyn HistorySource>> {
    let mut homes = archive_root
        .map(crate::sync::archive_homes)
        .unwrap_or_default();
    homes.push(home.to_path_buf());
    homes.sort();
    homes.dedup();
    let mut result: Vec<Box<dyn HistorySource>> = homes
        .iter()
        .flat_map(|root| build_sources(root, agents, include_prompt_history))
        .filter(|source| source.kind() != AgentKind::Chatgpt)
        .collect();
    if agents
        .as_ref()
        .is_none_or(|a| a.contains(&AgentKind::Chatgpt))
    {
        result.push(Box::new(
            sources::chatgpt::ChatgptSource::from_homes(&homes).with_archive(archive_root),
        ));
    }
    result
}

/// Collect and write files under `out_dir/<range.dir_name()>/`.
pub fn collect_into(
    common: &EffectiveCommon,
    archive_root: Option<&Path>,
) -> std::io::Result<CollectOutcome> {
    let sources = build_aggregate_sources(
        &common.home,
        archive_root,
        &common.agents,
        common.include_prompt_history,
    );
    collect(&sources, &common.range, &common.out_dir)
}

/// Generate weekly report text from a collected range directory.
pub fn summarize_range_dir(
    backend: &EffectiveBackend,
    range_dir: &Path,
    range: &DateRange,
) -> Result<String, ReportError> {
    let summary = load_collected_dir(range_dir)?;
    let engine = match &backend.template {
        Some(path) => {
            TemplateEngine::from_file(path).map_err(|e| ReportError::ApiParse(e.to_string()))?
        }
        None => TemplateEngine::default_template(),
    };
    let mode = match backend.kind {
        BackendKind::Cli => PromptMode::FilesManifest,
        BackendKind::Api => PromptMode::Inline,
    };
    let daily_notes_marker = match mode {
        PromptMode::FilesManifest => "（对话记录为当前工作目录下的日文件，请逐一阅读）",
        PromptMode::Inline => "（对话记录全文见下文）",
    };
    let ctx = TemplateContext {
        start_date: range.start.to_string(),
        end_date: range.end.to_string(),
        stats: summary.stats.clone(),
        daily_notes: daily_notes_marker.to_string(),
    };
    let rendered = engine.render(&ctx);
    let prompt = assemble_prompt(&rendered, mode, range_dir, &summary.files);
    summarizer(backend, Purpose::Report(range_dir))?.summarize(&prompt)
}

pub(crate) enum Purpose<'a> {
    Report(&'a Path),
    Learn,
}

/// Both workflows resolve the same backend. Only reports persist an agent log.
pub(crate) fn summarizer(
    backend: &EffectiveBackend,
    purpose: Purpose<'_>,
) -> Result<Box<dyn Summarizer>, ReportError> {
    let timeout = Duration::from_secs(backend.timeout_secs);
    match backend.kind {
        BackendKind::Cli => {
            let mut spec = match &backend.cli_cmd {
                Some(cmd) => parse_custom_cmd(cmd)?,
                None => preset(&backend.cli_name)
                    .ok_or_else(|| ReportError::UnknownCliPreset(backend.cli_name.clone()))?,
            };
            if matches!(purpose, Purpose::Learn)
                && backend.cli_cmd.is_none()
                && backend.cli_name == "codex"
            {
                spec.args.splice(
                    1..1,
                    [
                        "--ephemeral",
                        "--sandbox",
                        "read-only",
                        "--no-subagents",
                        "--ignore-user-config",
                        "--output-schema",
                        "suggestions.schema.json",
                    ]
                    .map(String::from),
                );
            }
            let cli = CliSummarizer::new(spec, timeout);
            Ok(Box::new(match purpose {
                Purpose::Report(dir) => cli.with_log(dir)?,
                Purpose::Learn => cli,
            }))
        }
        BackendKind::Api => Ok(Box::new(ApiSummarizer::new(
            ReqwestClient::with_timeout(timeout),
            backend.api_base_url.clone(),
            backend.api_key_env.clone(),
            backend.api_model.clone(),
        ))),
    }
}

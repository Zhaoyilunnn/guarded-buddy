//! Keep raw evidence and decisions outside the Git profile.
use crate::{
    app::{Purpose, summarizer},
    cli::{BackendArgs, BackendKind, resolve_backend},
    config::Config,
    domain::{DateRange, Role},
    home,
    report::{Prompt, Summarizer},
    secrets::redact_secrets,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
mod extract;
mod patches;
use patches::{Catalog, Undo};

#[derive(Debug, clap::Args)]
#[command(
    about = "Analyze redacted conversation windows and policy excerpts via [llm] (default: Codex CLI). Use --offline to keep discovery local."
)]
pub struct Learn {
    #[command(subcommand)]
    action: Option<Action>,
    #[arg(long,default_value_t=30,value_parser=clap::value_parser!(u32).range(1..=36500))]
    days: u32,
    /// Use local rules only. No model calls or network access
    #[arg(long, conflicts_with_all = ["api","pending_only"])]
    offline: bool,
    /// Analyze only unedited pending candidates with saved context in this scope
    #[arg(long, conflicts_with = "days")]
    pending_only: bool,
    /// Override the shared [llm] backend and use its API settings
    #[arg(long)]
    api: bool,
    /// Restrict discovery to this working tree and target its AGENTS.md or BUDDY-MEMORY.md
    #[arg(long)]
    project: Option<PathBuf>,
}
#[derive(Debug, clap::Subcommand)]
enum Action {
    /// List pending changes
    Review {
        id: Option<String>,
    },
    /// Show the proposed Markdown changes
    Diff {
        id: String,
    },
    /// Show redacted context with provenance
    Evidence {
        id: String,
    },
    /// Replace the suggested action or full new SKILL.md and refresh the base
    Edit {
        id: String,
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        trigger: Option<String>,
        /// Replace this exact Markdown bullet instead of appending
        #[arg(long)]
        before: Option<String>,
        /// Redirect a profile proposal to a Buddy skill
        #[arg(long)]
        skill: Option<String>,
    },
    /// Apply one reviewed change
    Accept {
        id: String,
    },
    Reject {
        id: String,
    },
    /// Reverse an accepted patch if the target has not changed
    Rollback {
        id: String,
    },
    /// Show decisions
    Log,
}
#[derive(Debug, clap::Args)]
pub struct Recall {
    query: String,
    /// Include archived and live user messages
    #[arg(long)]
    history: bool,
    #[arg(long,default_value_t=90,value_parser=clap::value_parser!(u32).range(1..=36500))]
    days: u32,
}
#[derive(Serialize, Deserialize, Default)]
struct State {
    processed: BTreeSet<String>,
    proposals: BTreeMap<String, Proposal>,
    #[serde(default)]
    contexts: BTreeMap<String, Window>,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Proposal {
    skill: Option<String>,
    text: String,
    evidence: BTreeSet<String>,
    decision: String,
    trigger: String,
    reason: String,
    before: String,
    memory: bool,
    project: Option<PathBuf>,
    base: Option<String>,
    undo: Option<Undo>,
    edited: bool,
    inferred: bool,
    applied_dir: Option<PathBuf>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Window {
    session: String,
    previous: String,
    user: String,
    next: String,
    feedback: String,
}
fn id(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))[..20].into()
}
fn model(c: &Config, api: bool) -> Result<Box<dyn Summarizer>> {
    let args = BackendArgs {
        backend: api.then(|| "api".into()),
        ..Default::default()
    };
    let backend = resolve_backend(&args, c, None)?;
    let label = match backend.kind {
        BackendKind::Api => "API",
        BackendKind::Cli if backend.cli_cmd.is_some() => "custom CLI",
        BackendKind::Cli => &backend.cli_name,
    };
    eprintln!("Learning via {label} with redacted context. Use --offline for rules only.");
    Ok(summarizer(&backend, Purpose::Learn)?)
}

fn session_count(p: &Proposal, s: &State) -> usize {
    let sessions: BTreeSet<_> = p
        .evidence
        .iter()
        .map(|i| s.contexts.get(i).map(|w| w.session.as_str()).unwrap_or(i))
        .collect();
    sessions.len()
}
fn provisional(p: &Proposal, s: &State) -> bool {
    p.inferred && !p.edited && session_count(p, s) < 2
}
fn display(key: &str, p: &Proposal, s: &State) {
    let kind = if p.skill.is_some() {
        "skill"
    } else if p.memory {
        "memory"
    } else {
        "preference"
    };
    println!(
        "{key} {} {kind}",
        if p.decision.is_empty() {
            "pending"
        } else {
            &p.decision
        }
    );
    println!(
        "Scope: {}\nTarget: {}\nTrigger: {}\nAction: {}\nWhy: {}\nEvidence: {} messages, {} sessions",
        p.project
            .as_ref()
            .map(|d| d.display().to_string())
            .unwrap_or_else(|| "profile".into()),
        p.target(),
        p.trigger,
        p.text,
        p.reason,
        p.evidence.len(),
        session_count(p, s)
    );
    if !p.before.is_empty() {
        println!("Replaces: {}", p.before);
    }
    if p.edited {
        println!("Edited locally.");
    }
    if provisional(p, s) {
        println!("Single-session inference: await corroboration or edit before accepting.");
    }
    if p.base.is_none() && p.decision.is_empty() {
        println!("Legacy proposal: edit before accepting.");
    }
}
pub fn learn(h: &Path, c: &Config, a: Learn) -> Result<()> {
    let dir = h.join(".local/state/buddy");
    fs::create_dir_all(&dir)?;
    let guard = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("learn.lock"))?;
    guard
        .try_lock()
        .context("another learn command is running")?;
    let file = dir.join("learn.json");
    let mut s: State = if file.try_exists()? {
        serde_json::from_slice(&fs::read(&file)?)?
    } else {
        State::default()
    };
    let save = |s: &State| home::atomic(&file, &serde_json::to_vec_pretty(s)?);
    let root = home::root(h)?;
    match a.action {
        Some(Action::Review { id: None } | Action::Log) => {
            for (key, p) in &s.proposals {
                if p.decision.is_empty() != matches!(a.action, Some(Action::Log)) {
                    display(key, p, &s);
                }
            }
        }
        Some(action) => {
            let key = match &action {
                Action::Review { id: Some(id) }
                | Action::Diff { id }
                | Action::Evidence { id }
                | Action::Edit { id, .. }
                | Action::Accept { id }
                | Action::Reject { id }
                | Action::Rollback { id } => id,
                _ => unreachable!(),
            };
            let p = s.proposals.get(key).context("unknown proposal")?;
            match &action {
                Action::Evidence { .. } => {
                    for k in &p.evidence {
                        println!("{k}");
                        if let Some(w) = s.contexts.get(k) {
                            println!(
                                "Previous: {}\nUser: {}\nNext: {}\nFeedback: {}",
                                w.previous, w.user, w.next, w.feedback
                            );
                        }
                    }
                    return Ok(());
                }
                Action::Review { .. } => {
                    display(key, p, &s);
                    return Ok(());
                }
                Action::Diff { .. } => {
                    ensure!(p.decision.is_empty(), "already decided");
                    return p.diff(&root);
                }
                _ => {}
            }
            if matches!(action, Action::Accept { .. }) {
                ensure!(p.base.is_some(), "edit legacy proposal before accepting");
                ensure!(
                    !provisional(p, &s),
                    "single-session inference: await corroboration or edit first"
                );
            }
            let p = s.proposals.get_mut(key).unwrap();
            if matches!(action, Action::Rollback { .. }) {
                ensure!(p.decision == "accepted", "not accepted");
                p.rollback(&root)?;
                p.decision = "rolled back".into();
                println!("Reverted. Run buddy init and check for stale client links.");
            } else {
                ensure!(p.decision.is_empty(), "already decided");
                match &action {
                    Action::Edit {
                        file,
                        trigger,
                        before,
                        skill,
                        ..
                    } => {
                        if let Some(line) = before {
                            p.before = line.clone();
                        }
                        if let Some(n) = skill {
                            p.skill = Some(n.clone());
                        }
                        p.text = fs::read_to_string(file)?.trim().into();
                        if let Some(t) = trigger {
                            p.trigger = t.clone();
                        }
                        if p.trigger.is_empty() {
                            p.trigger = "Explicit user instruction".into();
                        }
                        p.edited = true;
                        if p.reason.is_empty() {
                            p.reason = "User revision of a legacy proposal".into();
                        }
                        p.prepare(&root)?;
                        p.diff(&root)?;
                    }
                    Action::Accept { .. } => {
                        p.apply(&root)?;
                        p.decision = "accepted".into();
                        println!("Applied. Run buddy init to connect profile changes.");
                    }
                    Action::Reject { .. } => p.decision = "rejected".into(),
                    _ => unreachable!(),
                }
            }
            save(&s)?;
        }
        None => {
            let project = a.project.map(fs::canonicalize).transpose()?;
            if let Some(d) = &project {
                ensure!(
                    d.is_dir() && d != h && d != &root,
                    "choose a project directory"
                );
            }
            let engine = (!a.offline).then(|| model(c, a.api)).transpose()?;
            let catalog = Catalog::read(&root, project.as_deref())?;
            if a.pending_only {
                extract::reanalyze(
                    engine
                        .as_deref()
                        .context("pending review requires a model")?,
                    &catalog,
                    &mut s,
                )?;
                save(&s)?;
            } else {
                extract::discover(h, c, a.days, engine.as_deref(), &catalog, &mut s, save)?;
            }
            println!(
                "{} pending; buddy learn review",
                s.proposals
                    .values()
                    .filter(|p| p.decision.is_empty())
                    .count()
            );
        }
    }
    Ok(())
}
fn messages(
    h: &Path,
    c: &Config,
    days: u32,
    project: Option<&Path>,
    mut handle: impl FnMut(String, String, &[crate::domain::Message], usize, &str) -> Result<()>,
) -> Result<()> {
    let range = DateRange::last_n_days(days, chrono::Local::now().date_naive());
    let archive = crate::cli::configured_sync(c, h, None)?.map(|s| s.path);
    let mut warnings = vec![];
    let mut seen = BTreeSet::new();
    for src in crate::app::build_aggregate_sources(h, archive.as_deref(), &None, false) {
        for session in src.collect(&range, &mut warnings) {
            if let Some(d) = project {
                let path = Path::new(&session.project);
                if !path.is_absolute() || !path.canonicalize().is_ok_and(|p| p.starts_with(d)) {
                    continue;
                }
            }
            let sid = format!("{} {}", session.agent.slug(), session.id);
            let scoped = &session.messages[session
                .messages
                .partition_point(|m| m.timestamp.date_naive() < range.start)
                ..session
                    .messages
                    .partition_point(|m| m.timestamp.date_naive() <= range.end)];
            for (i, m) in scoped.iter().enumerate() {
                if m.role != Role::User
                    || !(range.start..=range.end).contains(&m.timestamp.date_naive())
                {
                    continue;
                }
                if let Some(text) = m.content.text() {
                    let key = format!(
                        "{} {} {}",
                        session.agent.slug(),
                        session.id,
                        m.timestamp.to_rfc3339()
                    );
                    if seen.insert(id(&format!("{key} {text}"))) {
                        handle(key, redact_secrets(text.trim()), scoped, i, &sid)?;
                    }
                }
            }
        }
    }
    if !warnings.is_empty() {
        eprintln!("{} history warnings", warnings.len());
    }
    Ok(())
}
pub fn recall(h: &Path, c: &Config, a: Recall) -> Result<()> {
    let p = home::root(h)?;
    let q = a.query.to_lowercase();
    let show = |name: &str, text: &str| {
        for line in text.lines().filter(|l| l.to_lowercase().contains(&q)) {
            println!("{name}: {}", redact_secrets(line));
        }
    };
    if p.exists() {
        for file in ["AGENTS.md", "PROFILE.md"] {
            if p.join(file).is_file() {
                show(file, &fs::read_to_string(p.join(file))?);
            }
        }
        for (n, e) in home::lock(&p)? {
            show(
                &n,
                &fs::read_to_string(home::object(&p, &e).join("SKILL.md"))?,
            );
        }
        for f in walkdir::WalkDir::new(p.join("memory"))
            .into_iter()
            .flatten()
        {
            if f.file_type().is_file() && f.path().extension().is_some_and(|x| x == "md") {
                show(
                    &f.path().display().to_string(),
                    &fs::read_to_string(f.path())?,
                )
            }
        }
    }
    if a.history {
        messages(h, c, a.days, None, |key, text, _, _, _| {
            show(&key, &text);
            Ok(())
        })?;
    }
    Ok(())
}

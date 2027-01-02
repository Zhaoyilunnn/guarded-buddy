//! Global Skills CLI registrations. The profile stores only restore inputs.
use super::{Lock, LockWriter, atomic, valid};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, fs, path::Path, process::Command};

pub(super) type Sources = BTreeMap<String, String>;
pub(super) const FILE: &str = "skills-cli.toml";

fn validate(name: &str, source: &str) -> Result<()> {
    let (repo, reference) = source.split_once('#').unwrap_or((source, "HEAD"));
    let remote = if repo.contains("://") {
        let url = reqwest::Url::parse(repo).context("invalid Skills CLI URL")?;
        matches!(url.scheme(), "https" | "http" | "ssh" | "git")
            && url.host().is_some()
            && (url.username().is_empty() || (url.scheme() == "ssh" && url.username() == "git"))
            && url.password().is_none()
            && url.query().is_none()
    } else if let Some(ssh) = repo.strip_prefix("git@") {
        ssh.split_once(':')
            .is_some_and(|(host, path)| valid(host) && path.split('/').all(valid))
    } else {
        repo.split('/').count() == 2 && repo.split('/').all(valid)
    };
    ensure!(
        valid(name)
            && !name.starts_with('-')
            && remote
            && reference.split('/').all(valid)
            && !reference.starts_with('-'),
        "invalid Skills CLI source for {name}"
    );
    Ok(())
}

pub(super) fn profile(p: &Path) -> Result<Sources> {
    let path = p.join(FILE);
    if !path.try_exists()? {
        return Ok(Sources::new());
    }
    let sources: Sources = toml::from_str(&fs::read_to_string(path)?)?;
    for (name, source) in &sources {
        validate(name, source)?;
    }
    Ok(sources)
}

fn registered(h: &Path) -> Result<Sources> {
    registrations(h, &mut Default::default())
}

pub(super) fn registrations(
    h: &Path,
    local: &mut std::collections::BTreeSet<String>,
) -> Result<Sources> {
    let file = h.join(".agents/.skill-lock.json");
    let mut sources = Sources::new();
    if file.try_exists()? {
        let lock: serde_json::Value = serde_json::from_slice(&fs::read(file)?)?;
        if let Some(entries) = lock["skills"].as_object() {
            for (name, e) in entries {
                let Some(kind) = e["sourceType"].as_str() else {
                    continue;
                };
                let url = e["sourceUrl"].as_str().unwrap_or_default();
                let mut source = match kind {
                    "github" => e["source"].as_str().unwrap_or_default(),
                    "well-known" => e["sourceBaseUrl"]
                        .as_str()
                        .or_else(|| url.split_once("/.well-known/").map(|(base, _)| base))
                        .context("missing well-known base URL")?
                        .trim_end_matches('/'),
                    "local" | "node_modules" => {
                        local.insert(name.clone());
                        eprintln!("skip machine-local Skills CLI source: {name}");
                        continue;
                    }
                    _ => url,
                }
                .to_owned();
                if let Some(r) = e["ref"].as_str() {
                    source.push('#');
                    source.push_str(r);
                }
                validate(name, &source)?;
                sources.insert(name.clone(), source);
            }
        }
    }
    Ok(sources)
}

pub(super) fn capture(
    h: &Path,
    p: &Path,
    l: &Lock,
    skill: Option<&str>,
    write: bool,
    sources: &mut Sources,
) -> Result<(usize, usize)> {
    let _guard = if write {
        Some(LockWriter::acquire(p)?)
    } else {
        None
    };
    if write {
        ensure!(profile(p)? == *sources, "Skills CLI sources changed; retry");
    }
    let mut changed = 0;
    let mut installed = 0;
    for (name, source) in registered(h)? {
        if skill.is_some_and(|s| s != name)
            || !h
                .join(".agents/skills")
                .join(&name)
                .join("SKILL.md")
                .is_file()
        {
            continue;
        }
        ensure!(
            !l.contains_key(&name),
            "{name} still has a Buddy snapshot; migrate it before recording its Skills CLI source"
        );
        installed += 1;
        if sources.get(&name) != Some(&source) {
            println!("Skills CLI {name} {source}");
            sources.insert(name, source);
            changed += 1;
        }
    }
    if write && changed > 0 {
        atomic(&p.join(FILE), toml::to_string_pretty(sources)?.as_bytes())?;
    }
    Ok((installed, changed))
}

pub(super) fn restore(
    h: &Path,
    sources: &Sources,
    agents: &[String],
    setup: bool,
    check: bool,
) -> Result<()> {
    if sources.is_empty() {
        return Ok(());
    }
    let installed = registered(h)?;
    let mut missing = BTreeMap::<&str, Vec<&str>>::new();
    for (name, source) in sources {
        let dir = h.join(".agents/skills").join(name);
        if installed.get(name) == Some(source) && dir.join("SKILL.md").is_file() {
            continue;
        }
        println!("Skills CLI: {name} from {source} missing or mismatched");
        if setup {
            for root in [".agents/skills", ".claude/skills"] {
                let path = h.join(root).join(name);
                ensure!(
                    !path.is_symlink() && !path.try_exists()?,
                    "existing skill: {}",
                    path.display()
                );
            }
        }
        missing.entry(source).or_default().push(name);
    }
    if missing.is_empty() {
        return Ok(());
    }
    ensure!(!check, "missing Skills CLI skills");
    if !setup {
        println!("Run buddy init --setup-skills to restore missing Skills CLI skills");
        return Ok(());
    }
    for (source, names) in missing {
        let mut cmd = Command::new("npx");
        // Skills CLI recognizes Git's missing-branch diagnostic in English for SHA fallback.
        cmd.env("LC_ALL", "C")
            .args(["--yes", "skills", "add"])
            .arg(if source.contains("://") || source.starts_with("git@") {
                source.to_owned()
            } else {
                format!("https://github.com/{source}").replace('#', ".git#")
            })
            .args(["-g", "-y", "-a"]);
        if agents.iter().any(|a| a != "claude") {
            cmd.arg("codex");
        }
        if agents.iter().any(|a| a == "claude") {
            cmd.arg("claude-code");
        }
        ensure!(
            cmd.arg("--skill").args(&names).status()?.success(),
            "Skills CLI failed for {source}"
        );
        let lock = registered(h)?;
        for name in names {
            ensure!(
                lock.get(name).map(String::as_str) == Some(source)
                    && h.join(".agents/skills")
                        .join(name)
                        .join("SKILL.md")
                        .is_file(),
                "Skills CLI did not restore {name}"
            );
        }
    }
    Ok(())
}

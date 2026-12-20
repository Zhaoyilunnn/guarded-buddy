//! GitHub skills belong to Skills CLI. The profile stores only restore inputs.
use super::{Lock, LockWriter, atomic, valid};
use anyhow::{Result, ensure};
use std::{collections::BTreeMap, fs, path::Path, process::Command};

pub(super) type Sources = BTreeMap<String, String>;
const FILE: &str = "skills-cli.toml";

fn validate(name: &str, source: &str) -> Result<()> {
    let (repo, reference) = source.split_once('#').unwrap_or((source, "HEAD"));
    ensure!(
        valid(name)
            && !name.starts_with('-')
            && repo.split('/').count() == 2
            && repo.split('/').all(valid)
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
    let file = h.join(".agents/.skill-lock.json");
    let mut sources = Sources::new();
    if file.try_exists()? {
        let lock: serde_json::Value = serde_json::from_slice(&fs::read(file)?)?;
        if let Some(entries) = lock["skills"].as_object() {
            for (name, e) in entries {
                if e["sourceType"] != "github" {
                    continue;
                }
                let mut source = e["source"].as_str().unwrap_or_default().to_owned();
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
) -> Result<()> {
    let _guard = if write {
        Some(LockWriter::acquire(p)?)
    } else {
        None
    };
    if write {
        ensure!(profile(p)? == *sources, "Skills CLI sources changed; retry");
    }
    let mut changed = false;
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
        if sources.get(&name) != Some(&source) {
            println!("Skills CLI {name} {source}");
            sources.insert(name, source);
            changed = true;
        }
    }
    if write && changed {
        atomic(&p.join(FILE), toml::to_string_pretty(sources)?.as_bytes())?;
    }
    Ok(())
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
        println!("Run buddy init --setup-skills to restore missing GitHub skills");
        return Ok(());
    }
    for (source, names) in missing {
        let mut cmd = Command::new("npx");
        // Skills CLI recognizes Git's missing-branch diagnostic in English for SHA fallback.
        cmd.env("LC_ALL", "C")
            .args(["--yes", "skills", "add"])
            .arg(format!("https://github.com/{source}").replace('#', ".git#"))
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

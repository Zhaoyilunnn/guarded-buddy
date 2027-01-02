//! Explicitly enrolled user timers. Only the designated device publishes.
//! Installing files never enables a timer or executes a task.
use crate::{
    config::Config,
    home::{self, LockWriter},
    secrets::redact_secrets,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const UNITS: &str = ".config/systemd/user";
const REG: &str = ".config/buddy/tasks";
const LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
struct Spec {
    timers: Vec<String>,
    files: Vec<String>,
    #[serde(default)]
    dropins: Vec<String>,
    #[serde(default)]
    records: Vec<String>,
    #[serde(default)]
    commands: Vec<String>,
    #[serde(default)]
    requires: Vec<String>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
struct File {
    text: String,
    executable: bool,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Bundle {
    owner: String,
    spec: Spec,
    files: BTreeMap<String, File>,
    status: BTreeMap<String, String>,
}

fn safe(s: &str) -> bool {
    home::valid(s) && !s.starts_with('-')
}
fn work(name: &str) -> String {
    format!(".local/share/{name}")
}
fn dated(file: &str, spec: &Spec) -> bool {
    let Some((date, rest)) = file.split_at_checked(10) else {
        return false;
    };
    safe(file)
        && chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
        && spec.records.iter().any(|s| rest == s)
}

impl Spec {
    fn paths(&self, name: &str) -> Result<BTreeSet<String>> {
        ensure!(
            safe(name) && !self.timers.is_empty(),
            "invalid task registration"
        );
        let mut paths = BTreeSet::new();
        for timer in &self.timers {
            ensure!(safe(timer), "invalid timer name");
            for suffix in ["service", "timer"] {
                paths.insert(format!("{UNITS}/{timer}.{suffix}"));
            }
        }
        for item in &self.dropins {
            let (dir, file) = item.split_once('/').context("expected unit.d/file.conf")?;
            ensure!(
                safe(file)
                    && file.ends_with(".conf")
                    && self
                        .timers
                        .iter()
                        .any(|t| dir == format!("{t}.service.d") || dir == format!("{t}.timer.d")),
                "invalid drop-in"
            );
            paths.insert(format!("{UNITS}/{item}"));
        }
        for file in &self.files {
            ensure!(
                safe(file)
                    && !file.ends_with(".key")
                    && !file.ends_with(".pem")
                    && !matches!(
                        file.as_str(),
                        "credentials.json" | "secrets.toml" | "id_rsa" | "id_ed25519"
                    ),
                "invalid task filename"
            );
            paths.insert(format!("{}/{file}", work(name)));
        }
        ensure!(
            self.commands.iter().all(|c| safe(c))
                && self.requires.iter().all(|s| !s.is_empty()
                    && Path::new(s)
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_)))),
            "invalid task dependency"
        );
        ensure!(
            self.records.iter().all(|s| s.starts_with(['.', '-'])
                && [".md", ".json", ".sent", ".log"]
                    .iter()
                    .any(|ext| s.ends_with(ext))),
            "invalid record suffix"
        );
        Ok(paths)
    }
}

// Inspect each existing component before reading or installing files.
fn local(h: &Path, rel: &str) -> Result<PathBuf> {
    let mut path = h.to_owned();
    for part in Path::new(rel).components() {
        ensure!(
            matches!(part, std::path::Component::Normal(_)),
            "invalid relative path"
        );
        path.push(part);
        ensure!(!path.is_symlink(), "linked task path: {}", path.display());
    }
    Ok(path)
}

fn read(path: &Path) -> Result<String> {
    let meta = path
        .symlink_metadata()
        .with_context(|| path.display().to_string())?;
    ensure!(
        meta.is_file() && meta.len() <= LIMIT,
        "unsafe or oversized task file: {}",
        path.display()
    );
    Ok(fs::read_to_string(path)?)
}

fn executable(path: &Path) -> Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(path.metadata()?.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        Ok(path.is_file())
    }
}
fn bin(cmd: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).find(|dir| {
        let p = dir.join(cmd);
        dir.is_absolute() && p.is_file() && executable(&p).unwrap_or(false)
    })
}
fn substitutions(h: &Path, cfg: &Config, spec: &Spec) -> Vec<(&'static str, String)> {
    let mut pairs = vec![];
    if let Some(dir) = spec.commands.first().and_then(|c| bin(c)) {
        pairs.push(("{{BUDDY_BIN}}", dir.display().to_string()));
    }
    if let Some(dir) = &cfg.sync.path
        && dir.is_absolute()
        && dir.parent().is_some()
    {
        pairs.push(("{{BUDDY_HISTORY}}", dir.display().to_string()));
    }
    pairs.push(("{{BUDDY_HOME}}", h.display().to_string()));
    pairs
}

fn status(timer: &str) -> Option<String> {
    let mut parts = Vec::new();
    for (ext, props) in [
        (
            "timer",
            "ActiveState,UnitFileState,LastTriggerUSec,NextElapseUSecRealtime",
        ),
        (
            "service",
            "ActiveState,Result,ExecMainExitTimestamp,ExecMainStatus",
        ),
    ] {
        let out = Command::new("systemctl")
            .env("LC_ALL", "C")
            .args(["--user", "show", &format!("{timer}.{ext}"), "-p", props])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        parts.extend(String::from_utf8(out.stdout).ok()?.lines().map(|line| {
            if ext == "service" {
                line.replacen("ActiveState=", "ServiceState=", 1)
            } else {
                line.to_owned()
            }
        }));
    }
    Some(parts.join(" "))
}

fn capture(h: &Path, name: &str, cfg: &Config, spec: Spec, old: Option<&Bundle>) -> Result<Bundle> {
    let mut paths = spec.paths(name)?;
    let dir = work(name);
    let root = local(h, &dir)?;
    let mut files = BTreeMap::new();
    if !spec.records.is_empty() {
        for f in fs::read_dir(&root)? {
            let file = f?.file_name();
            if let Some(s) = file.to_str()
                && dated(s, &spec)
            {
                paths.insert(format!("{dir}/{s}"));
            }
        }
        if let Some(old) = old {
            for (path, f) in &old.files {
                if path
                    .strip_prefix(&format!("{dir}/"))
                    .is_some_and(|s| dated(s, &spec))
                {
                    files.insert(path.clone(), f.clone());
                }
            }
        }
    }
    let pairs = substitutions(h, cfg, &spec);
    for rel in paths {
        let path = local(h, &rel)?;
        let mut text = read(&path)?;
        if rel.ends_with(".log") {
            // Codex logs can also contain prompts and chat bodies.
            text = redact_secrets(
                &text
                    .lines()
                    .filter(|line| {
                        line.starts_with("ERROR:")
                            || line.starts_with("warning:")
                            || line.contains(" ERROR ")
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        ensure!(text == redact_secrets(&text), "possible secret in {rel}");
        for (key, value) in &pairs {
            if *key != "{{BUDDY_BIN}}"
                || (rel.ends_with(".service") && Path::new(value).starts_with(h))
            {
                text = text.replace(value, key);
            }
        }
        if rel.ends_with(".sent")
            && let Some(previous) = files.get(&rel)
        {
            ensure!(previous.text == text, "changed delivery receipt {rel}");
        }
        files.insert(
            rel,
            File {
                text,
                executable: executable(&path)?,
            },
        );
    }
    let mut states = BTreeMap::new();
    for timer in &spec.timers {
        if let Some(s) = status(timer) {
            states.insert(timer.clone(), s);
        }
    }
    Ok(Bundle {
        owner: cfg
            .sync
            .device
            .clone()
            .context("configure sync.device for tasks")?,
        spec,
        files,
        status: states,
    })
}

fn fingerprint(f: &File) -> String {
    format!("{:x}", Sha256::digest(serde_json::to_vec(f).unwrap()))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Sync,
    Preview,
    Init,
    Check,
    List,
}

fn restore(h: &Path, name: &str, cfg: &Config, b: &Bundle, mode: Mode) -> Result<usize> {
    let spec = &b.spec;
    let required = spec.paths(name)?;
    ensure!(
        required.iter().all(|p| b.files.contains_key(p)),
        "incomplete task bundle"
    );
    let base_path = local(h, &format!(".local/state/buddy/tasks/{name}.json"))?;
    let mut base: BTreeMap<String, String> = if base_path.try_exists()? {
        serde_json::from_str(&read(&base_path)?)?
    } else {
        BTreeMap::new()
    };
    let pairs = substitutions(h, cfg, spec);
    let owner = cfg.sync.device.as_deref() == Some(&b.owner);
    let mut pending = vec![];
    let mut dirty = false;
    for (rel, f) in &b.files {
        let record = rel
            .strip_prefix(&format!("{}/", work(name)))
            .is_some_and(|s| dated(s, spec));
        ensure!(
            required.contains(rel) || record,
            "unexpected task file {rel}"
        );
        let path = local(h, rel)?;
        let mut next = f.clone();
        for (key, value) in &pairs {
            next.text = next.text.replace(key, value);
        }
        // Keep missing tools visible in checks rather than binding to the old host.
        if next.text.contains("{{BUDDY_BIN}}") {
            next.text = next
                .text
                .replace("{{BUDDY_BIN}}", &h.join(".local/bin").display().to_string());
        }
        ensure!(
            !next.text.contains("{{BUDDY_HISTORY}}"),
            "configure sync.path before restoring tasks"
        );
        if path.try_exists()? {
            let current = File {
                text: read(&path)?,
                executable: executable(&path)?,
            };
            if owner && rel.ends_with(".log") {
                continue;
            }
            if current != next {
                ensure!(
                    !owner
                        && !rel.ends_with(".sent")
                        && base.get(rel) == Some(&fingerprint(&current)),
                    "local task conflict: {rel}"
                );
                pending.push((path, next.clone()));
            }
        } else {
            pending.push((path, next.clone()));
        }
        let hash = fingerprint(&next);
        if base.get(rel) != Some(&hash) {
            base.insert(rel.clone(), hash);
            dirty = true;
        }
    }
    if !owner {
        for timer in &spec.timers {
            let link = h
                .join(UNITS)
                .join(format!("timers.target.wants/{timer}.timer"));
            ensure!(
                !link.is_symlink() && !link.try_exists()?,
                "standby timer enabled: {timer}"
            );
        }
    }
    ensure!(
        mode != Mode::Check || pending.is_empty(),
        "{} task files missing or stale",
        pending.len()
    );
    if matches!(mode, Mode::Init | Mode::Sync) {
        for (path, file) in &pending {
            home::atomic(path, file.text.as_bytes())?;
            #[cfg(unix)]
            if file.executable {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
            }
        }
        if dirty {
            home::atomic(&base_path, &serde_json::to_vec(&base)?)?;
        }
    }
    Ok(pending.len())
}

fn entries(dir: &Path, ext: &str) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    if dir.try_exists()? {
        ensure!(!dir.is_symlink(), "linked task directory");
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            if path.extension().is_some_and(|x| x == ext) {
                let n = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .context("invalid task name")?;
                ensure!(safe(n), "invalid task name");
                names.insert(n.to_owned());
            }
        }
    }
    Ok(names)
}

fn describe(h: &Path, name: &str, cfg: &Config, b: &Bundle) {
    let owner = cfg.sync.device.as_deref() == Some(&b.owner);
    println!(
        "{name}: owner={} local={}",
        b.owner,
        if owner { "owner" } else { "standby" }
    );
    for timer in &b.spec.timers {
        let live = owner.then(|| status(timer)).flatten();
        let state = live.as_ref().or_else(|| b.status.get(timer));
        println!(
            "  {timer} [{}] {}",
            if live.is_some() { "live" } else { "saved" },
            state.map_or("unknown", String::as_str)
        );
    }
    if let Some(date) = b
        .files
        .keys()
        .filter(|s| s.ends_with(".sent"))
        .filter_map(|s| s.rsplit('/').next()?.get(..10))
        .max()
    {
        let count = b
            .files
            .keys()
            .filter(|s| {
                s.ends_with(".sent") && s.rsplit('/').next().is_some_and(|f| f.starts_with(date))
            })
            .count();
        println!("  Last receipt date: {date} ({count} receipts)");
    }
    for cmd in &b.spec.commands {
        if bin(cmd).is_none() {
            println!("  Missing command: {cmd}");
        }
    }
    for file in &b.spec.requires {
        if !h.join(file).exists() {
            println!("  Missing local dependency: {file}");
        }
    }
}

pub fn run(h: &Path, p: &Path, mode: Mode) -> Result<usize> {
    let cfg = Config::load(&Config::default_path(h))?;
    let reg = h.join(REG);
    let dir = p.join("tasks");
    let mut names = entries(&dir, "json")?;
    let enrolled = entries(&reg, "toml")?;
    names.extend(enrolled.iter().cloned());
    if names.is_empty() {
        if mode == Mode::List {
            println!("No registered tasks");
        }
        return Ok(0);
    }
    let mut changes = 0;
    let mut failures = 0;
    for name in &names {
        let path = dir.join(format!("{name}.json"));
        let handle = || -> Result<usize> {
            let previous = if path.try_exists()? {
                Some(read(&path)?)
            } else {
                None
            };
            let bundle: Option<Bundle> =
                previous.as_deref().map(serde_json::from_str).transpose()?;
            if let Some(b) = &bundle {
                b.spec.paths(name)?;
                ensure!(safe(&b.owner), "invalid task owner");
            }
            let registered = enrolled.contains(name);
            let is_owner = bundle
                .as_ref()
                .is_some_and(|b| Some(&b.owner) == cfg.sync.device.as_ref());
            if registered {
                ensure!(
                    bundle.is_none() || is_owner,
                    "another device owns this task"
                );
                let spec: Spec = toml::from_str(&read(&local(h, &format!("{REG}/{name}.toml"))?)?)?;
                if matches!(mode, Mode::Sync | Mode::Preview) {
                    let next = capture(h, name, &cfg, spec, bundle.as_ref())?;
                    ensure!(safe(&next.owner), "invalid task device");
                    if bundle.as_ref() == Some(&next) {
                        return Ok(0);
                    }
                    let bytes = serde_json::to_vec_pretty(&next)?;
                    ensure!(bytes.len() <= LIMIT as usize, "task bundle exceeds 16 MiB");
                    if mode == Mode::Sync {
                        let _guard = LockWriter::acquire(p)?;
                        ensure!(
                            if let Some(old) = previous {
                                read(&path)? == old
                            } else {
                                !path.try_exists()?
                            },
                            "task changed; retry"
                        );
                        home::atomic(&path, &bytes)?;
                    }
                    println!(
                        "Record task {name} ({} files, {} timers)",
                        next.files.len(),
                        next.spec.timers.len()
                    );
                    return Ok(1);
                }
                if mode == Mode::List && bundle.is_none() {
                    println!("{name}: registered, run buddy sync");
                    return Ok(0);
                }
                ensure!(
                    bundle.as_ref().is_some_and(|b| b.spec == spec),
                    "registration not synced; run buddy sync"
                );
            }
            let b = bundle.context("missing task bundle")?;
            if mode == Mode::List {
                describe(h, name, &cfg, &b);
                return Ok(0);
            }
            let count = restore(h, name, &cfg, &b, mode)?;
            if is_owner && !registered && matches!(mode, Mode::Init | Mode::Sync) {
                home::atomic(
                    &local(h, &format!("{REG}/{name}.toml"))?,
                    toml::to_string_pretty(&b.spec)?.as_bytes(),
                )?;
            }
            if count > 0 || mode == Mode::Init {
                println!(
                    "Restore task {name}: {count} files, owner={}, timers not started",
                    b.owner
                );
                if mode == Mode::Init {
                    describe(h, name, &cfg, &b);
                }
            }
            Ok(usize::from(count > 0))
        };
        match handle() {
            Ok(n) => changes += n,
            Err(e) => {
                failures += 1;
                if mode != Mode::Check {
                    eprintln!("Task {name}: {e:#}");
                } else {
                    return Err(e).context(format!("task {name}"));
                }
            }
        }
    }
    if matches!(mode, Mode::Sync | Mode::Preview) {
        println!(
            "Tasks: {} tracked, {changes} changed, {failures} unresolved",
            names.len()
        );
    }
    ensure!(failures == 0, "{failures} unresolved tasks");
    Ok(names.len())
}

/// A planned handoff requires a final sync after stopping the old device.
/// Keep activation separate so an operator can verify credentials and units.
pub fn take_over(h: &Path, name: &str) -> Result<()> {
    ensure!(safe(name), "invalid task name");
    let cfg = Config::load(&Config::default_path(h))?;
    let device = cfg.sync.device.clone().context("configure sync.device")?;
    ensure!(safe(&device), "invalid device");
    let p = home::root(h)?;
    let _guard = LockWriter::acquire(&p)?;
    let path = local(&p, &format!("tasks/{name}.json"))?;
    let original = read(&path)?;
    let mut b: Bundle = serde_json::from_str(&original)?;
    ensure!(b.owner != device, "already the owner");
    let reg = local(h, &format!("{REG}/{name}.toml"))?;
    ensure!(!reg.try_exists()?, "existing registration");
    restore(h, name, &cfg, &b, Mode::Check)?;
    for timer in &b.spec.timers {
        let state = b
            .status
            .get(timer)
            .context("missing owner status; sync on owner first")?;
        ensure!(
            ["ActiveState=inactive", "UnitFileState=disabled"]
                .iter()
                .all(|expected| state.split_whitespace().any(|s| s == *expected))
                && state
                    .split_whitespace()
                    .any(|s| matches!(s, "ServiceState=inactive" | "ServiceState=failed")),
            "stop and disable {timer}.timer on the owner, sync there, then wait for replication"
        );
    }
    let previous = b.owner;
    b.owner = device;
    b.status.clear();
    let bytes = serde_json::to_vec_pretty(&b)?;
    ensure!(read(&path)? == original, "task changed; retry");
    home::atomic(&path, &bytes)?;
    home::atomic(&reg, toml::to_string_pretty(&b.spec)?.as_bytes())?;
    println!(
        "{name}: transferred from {previous} to {}. Timers remain disabled. Review dependencies with buddy tasks before enabling.",
        b.owner
    );
    Ok(())
}

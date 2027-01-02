//! Portable, content-addressed snapshots and trusted profile installation.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
use walkdir::WalkDir;
#[path = "skill_copies.rs"]
pub(crate) mod skill_copies;
#[path = "skill_sync.rs"]
mod skill_sync;
#[path = "skills_cli.rs"]
mod skills_cli;
pub use skill_sync::sync_skills;

#[derive(clap::Args, Debug)]
pub struct Init {
    /// Shared parent of home/ and history/ (or buddy-home/ and buddy-history/)
    #[arg(long, conflicts_with = "from")]
    path: Option<PathBuf>,
    /// Trusted Git URL or local repository. Defaults to BUDDY_REPO or gh's <login>/buddy-home
    #[arg(long, conflicts_with_all=["new","check"])]
    from: Option<String>,
    /// Create an empty profile without network access
    #[arg(long, conflicts_with = "check")]
    new: bool,
    /// Verify the profile, native entries and duplicate skill directories without writing
    #[arg(long)]
    check: bool,
    /// Use another agent home, e.g. a mounted Windows user directory
    #[arg(long)]
    target: Option<PathBuf>,
    /// Run the pinned upstream gstack installer for Claude (requires Bun)
    #[arg(long,conflicts_with_all=["new","check","target"])]
    setup_gstack: bool,
    /// Restore missing global skills with npx skills
    #[arg(long,conflicts_with_all=["new","check","target"])]
    setup_skills: bool,
}
#[derive(clap::Args, Debug)]
pub struct Capture {
    /// Extra home, chezmoi checkout, skills directory or individual skill (repeatable)
    #[arg(long)]
    from: Vec<PathBuf>,
    /// Only scan the explicit roots
    #[arg(long, requires = "from")]
    only: bool,
    /// Only capture global Skills CLI registrations from this machine
    #[arg(long, conflicts_with_all=["from","only","instructions"])]
    npx: bool,
    /// Record reviewed sources and snapshots in the private profile
    #[arg(long)]
    write: bool,
    /// Select a single skill
    #[arg(long)]
    skill: Option<String>,
    /// Import a reviewed, portable global instructions file
    #[arg(long)]
    instructions: Option<PathBuf>,
}
#[derive(clap::Args, Debug)]
pub struct Update {
    /// Existing skill to refresh
    name: String,
    /// Local skill directory, checkout, or trusted Git URL
    #[arg(long)]
    from: Option<String>,
    /// Record the replacement after preview
    #[arg(long)]
    write: bool,
}

#[derive(Deserialize, Serialize)]
struct Settings {
    agents: Vec<String>,
}
const AGENTS: [&str; 5] = ["codex", "claude", "cursor", "gemini", "agy"];
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) hash: String,
    source: String,
}
type Lock = BTreeMap<String, Entry>;
pub fn root(h: &Path) -> Result<PathBuf> {
    use crate::config::Config;
    let c = Config::load(&Config::default_path(h))?;
    Ok(c.profile.path.unwrap_or_else(|| h.join(".agents/buddy")))
}

/// Append only missing sections. Never rewrite unrelated settings or redirect
/// an existing archive to a different folder.
fn shared(h: &Path, base: &Path, a: &Init) -> Result<(PathBuf, Option<String>)> {
    use crate::config::Config;
    let config = Config::default_path(h);
    let c = Config::load(&config)?;
    let base = std::path::absolute(base)?;
    let siblings = base.join("buddy-home").exists() || base.join("buddy-history").exists();
    ensure!(
        !siblings
            || (!base.join("home").join("buddy.toml").exists()
                && !base.join("history").join("devices").exists()),
        "ambiguous shared layouts"
    );
    let profile = base.join(if siblings { "buddy-home" } else { "home" });
    let history = base.join(if siblings { "buddy-history" } else { "history" });
    ensure!(
        profile.exists() || a.new,
        "shared profile missing: wait for sync or use --new"
    );
    let mut extra = String::new();
    let quote = |path: &Path| -> Result<String> {
        Ok(toml::Value::String(path.to_str().context("non-UTF8 path")?.into()).to_string())
    };
    if let Some(p) = c.profile.path {
        ensure!(
            p == profile,
            "different profile configured; check profile.path"
        );
    } else {
        let old = h.join(".agents/buddy");
        ensure!(
            !old.exists() || (profile.exists() && old.canonicalize()? == profile.canonicalize()?),
            "existing local profile: migrate it first (see docs/agent-home.md)"
        );
        extra.push_str(&format!("\n[profile]\npath = {}\n", quote(&profile)?));
    }
    if let Some(p) = c.sync.path {
        ensure!(
            p == history,
            "different archive configured; check sync.path"
        );
    } else {
        ensure!(c.sync.device.is_none(), "incomplete sync configuration");
        extra.push_str(&format!(
            "\n[sync]\npath = {}\ndevice = \"device-{:016x}\"\n",
            quote(&history)?,
            rand::random::<u64>()
        ));
    }
    if extra.is_empty() || a.check {
        return Ok((profile, None));
    }
    ensure!(!config.is_symlink(), "edit linked config.toml manually");
    let mut text = if config.exists() {
        fs::read_to_string(config)?
    } else {
        String::new()
    };
    text.push_str(&extra);
    ensure!(
        toml::from_str::<Config>(&text).is_ok(),
        "cannot append profile settings; check existing sections"
    );
    Ok((profile, Some(text)))
}
pub(crate) fn valid(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
pub(crate) fn atomic(p: &Path, b: &[u8]) -> Result<()> {
    let dir = p.parent().context("missing parent")?;
    fs::create_dir_all(dir)?;
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(b)?;
    f.persist(p)?;
    Ok(())
}
fn settings(p: &Path) -> Result<Settings> {
    let s: Settings = toml::from_str(
        &fs::read_to_string(p.join("buddy.toml"))
            .context("missing profile: run buddy init --new or buddy init")?,
    )?;
    ensure!(
        !s.agents.is_empty() && s.agents.iter().all(|a| AGENTS.contains(&a.as_str())),
        "invalid agents in buddy.toml"
    );
    Ok(s)
}
pub(crate) fn lock(p: &Path) -> Result<Lock> {
    let l: Lock = toml::from_str(&fs::read_to_string(p.join("buddy-lock.toml"))?)?;
    for (name, e) in &l {
        ensure!(
            valid(name) && e.hash.len() == 64 && e.hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid lock entry"
        );
    }
    Ok(l)
}
pub(crate) fn object(p: &Path, e: &Entry) -> PathBuf {
    p.join("store").join(&e.hash)
}
/// Reject common user-specific path literals on ingestion. Existing pinned
/// snapshots remain readable so their owners can migrate them.
pub(crate) fn portable(text: &str) -> Result<()> {
    static LOCAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?im)(?:^|[\s="'`(])(?:/mnt/[a-z]/|/(?:home|Users)/[\w.-]*[\w-][\w.-]*/|[a-z]:[\\/]+Users[\\/]+[\w.-]+[\\/]+)"#).unwrap()
    });
    ensure!(
        !LOCAL.is_match(text),
        "machine-specific path detected; use a local environment variable or runtime discovery"
    );
    Ok(())
}

fn candidate_hash(dir: &Path) -> Result<String> {
    let hash = snapshot(dir, None)?;
    portable(&fs::read_to_string(dir.join("SKILL.md"))?)?;
    Ok(hash)
}

fn clean(b: &[u8]) -> Result<()> {
    let t = String::from_utf8_lossy(b);
    ensure!(
        crate::secrets::redact_secrets(&t) == t,
        "possible secret detected"
    );
    Ok(())
}
fn executable(path: &Path) -> Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(fs::metadata(path)?.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(false)
    }
}
/// Only snapshot operations export bytes or publish a digest. Validate every file
/// before it can leave the source directory.
pub(crate) fn snapshot(src: &Path, dest: Option<&Path>) -> Result<String> {
    skill_digest(src, |path, rel, bytes| {
        clean(bytes).with_context(|| rel.display().to_string())?;
        if let Some(d) = dest {
            let out = d.join(rel);
            fs::create_dir_all(out.parent().unwrap())?;
            fs::write(&out, bytes)?;
            #[cfg(unix)]
            if executable(path)? {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(out, fs::Permissions::from_mode(0o755))?;
            }
        }
        Ok(())
    })
}

/// Hash paths, boundaries and contents in deterministic order. Nested links
/// are never followed: they can escape a checkout or depend on another package.
fn skill_digest(
    src: &Path,
    mut visit: impl FnMut(&Path, &Path, &[u8]) -> Result<()>,
) -> Result<String> {
    let src = src.canonicalize()?;
    ensure!(src.join("SKILL.md").is_file(), "missing SKILL.md");
    let mut hash = Sha256::new();
    let mut total = 0;
    for f in WalkDir::new(&src)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            !matches!(
                e.file_name().to_str(),
                Some(".git" | "node_modules" | ".venv" | "__pycache__" | "target" | ".DS_Store")
            )
        })
    {
        let f = f?;
        if f.file_type().is_dir() {
            continue;
        }
        let rel = f.path().strip_prefix(&src)?;
        let key = rel
            .to_str()
            .context("non-UTF8 path")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        ensure!(
            f.file_type().is_file(),
            "non-portable link or special file {key}"
        );
        let lower = f.file_name().to_string_lossy().to_lowercase();
        ensure!(
            !lower.starts_with(".env")
                && !lower.ends_with(".pem")
                && !lower.ends_with(".key")
                && !matches!(
                    lower.as_str(),
                    "credentials.json" | "secrets.toml" | "id_rsa" | "id_ed25519" | ".npmrc"
                ),
            "private file {key}"
        );
        total += f.metadata()?.len();
        ensure!(total <= 64 * 1024 * 1024, "skill exceeds 64 MiB");
        let b = fs::read(f.path())?;
        visit(f.path(), rel, &b)?;
        hash.update((key.len() as u64).to_be_bytes());
        hash.update(key);
        hash.update((b.len() as u64).to_be_bytes());
        hash.update(&b);
    }
    Ok(format!("{:x}", hash.finalize()))
}
/// Serialize local publishers. A sync service can still produce a remote
/// conflict, so retain each previous lockfile by content.
pub(crate) struct LockWriter(PathBuf);
impl LockWriter {
    pub(crate) fn acquire(p: &Path) -> Result<Self> {
        let d = p.join(".buddy-writing");
        fs::create_dir(&d)
            .context("profile write in progress; check .buddy-writing before retrying")?;
        Ok(Self(d))
    }
}
impl Drop for LockWriter {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}
pub(crate) fn put(p: &Path, name: &str, dir: &Path, source: &str, expected: &str) -> Result<()> {
    put_checked(p, name, dir, source, expected, None)
}

fn put_checked(
    p: &Path,
    name: &str,
    dir: &Path,
    source: &str,
    expected: &str,
    base: Option<Option<&str>>,
) -> Result<()> {
    ensure!(valid(name), "invalid skill name");
    let previous = fs::read(p.join("buddy-lock.toml"))?;
    let mut l = lock(p)?;
    if let Some(base) = base {
        ensure!(
            l.get(name).map(|e| e.hash.as_str()) == base,
            "skill changed since review"
        );
    }
    ensure!(
        !skills_cli::profile(p)?.contains_key(name),
        "{name} is managed by npx skills"
    );
    let store = p.join("store");
    fs::create_dir_all(&store)?;
    ensure!(!store.is_symlink(), "linked store");
    let tmp = tempfile::tempdir_in(&store)?;
    let hash = snapshot(dir, Some(tmp.path()))?;
    portable(&fs::read_to_string(tmp.path().join("SKILL.md"))?)?;
    ensure!(hash == expected, "skill changed during capture");
    let target = store.join(&hash);
    if target.try_exists()? {
        ensure!(
            !target.is_symlink() && snapshot(&target, None)? == hash,
            "modified object"
        );
    } else {
        fs::rename(tmp.path(), target)?;
    }
    l.insert(
        name.into(),
        Entry {
            hash,
            source: source.into(),
        },
    );
    publish_lock(p, name, &previous, &l)
}

fn publish_lock(p: &Path, name: &str, previous: &[u8], l: &Lock) -> Result<()> {
    let path = p.join("buddy-lock.toml");
    let _guard = LockWriter::acquire(p)?;
    ensure!(
        !skills_cli::profile(p)?.contains_key(name),
        "managed by Skills CLI"
    );
    ensure!(
        fs::read(&path)? == previous,
        "buddy-lock.toml changed during capture; retry"
    );
    let backup = p
        .join("lock-history")
        .join(format!("{:x}.toml", Sha256::digest(previous)));
    if !backup.exists() {
        atomic(&backup, previous)?
    }
    ensure!(
        fs::read(&path)? == previous,
        "buddy-lock.toml changed during capture; retry"
    );
    atomic(&path, toml::to_string_pretty(&l)?.as_bytes())
}
pub(crate) fn remote_skills(p: &Path) -> Result<Vec<String>> {
    Ok(skills_cli::profile(p)?.into_keys().collect())
}

pub(crate) fn verified_skill(p: &Path, e: &Entry) -> Result<PathBuf> {
    let dir = object(p, e);
    ensure!(
        !p.join("store").is_symlink() && !dir.is_symlink() && snapshot(&dir, None)? == e.hash,
        "modified skill snapshot"
    );
    Ok(dir)
}

/// Preserve the complete skill tree and only replace its Markdown entry point.
pub(crate) fn learned(p: &Path, name: &str, text: &str, old: Option<&Entry>) -> Result<String> {
    let tmp = tempfile::tempdir()?;
    if let Some(entry) = old {
        let dir = verified_skill(p, entry)?;
        ensure!(
            snapshot(&dir, Some(tmp.path()))? == entry.hash,
            "skill changed during copy"
        );
    }
    fs::write(tmp.path().join("SKILL.md"), text)?;
    let hash = snapshot(tmp.path(), None)?;
    put_checked(
        p,
        name,
        tmp.path(),
        "learned",
        &hash,
        Some(old.map(|e| e.hash.as_str())),
    )?;
    Ok(hash)
}

pub(crate) fn undo_learned(p: &Path, name: &str, hash: &str, old: Option<Entry>) -> Result<()> {
    let previous = fs::read(p.join("buddy-lock.toml"))?;
    let mut pins = lock(p)?;
    let current = pins.remove(name).context("missing skill")?;
    ensure!(
        current.hash == hash && current.source == "learned",
        "skill changed after acceptance"
    );
    verified_skill(p, &current)?;
    if let Some(entry) = old {
        ensure!(
            entry.hash.len() == 64 && entry.hash.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid old pin"
        );
        verified_skill(p, &entry)?;
        pins.insert(name.into(), entry);
    }
    publish_lock(p, name, &previous, &pins)
}

const SOURCE_ROOTS: [&str; 2] = [".local/share/chezmoi/dot_codex/skills", "dot_codex/skills"];
fn candidates(base: &Path) -> Result<Vec<(PathBuf, String)>> {
    let mut dirs = vec![];
    ensure!(base.is_dir(), "missing {}", base.display());
    if base.join("SKILL.md").is_file() {
        return Ok(vec![(base.to_owned(), "local".into())]);
    }
    let mut roots: Vec<_> = skill_copies::NATIVE
        .iter()
        .chain(&SOURCE_ROOTS)
        .map(|r| base.join(r))
        .filter(|r| r.is_dir())
        .collect();
    if roots.is_empty() {
        roots.push(if base.join("skills").is_dir() {
            base.join("skills")
        } else {
            base.to_owned()
        });
    }
    for r in roots {
        let npx = r.parent().unwrap_or(&r).join(".skill-lock.json");
        let data: serde_json::Value = if npx.exists() {
            serde_json::from_slice(&fs::read(npx)?)?
        } else {
            serde_json::Value::Null
        };
        for item in fs::read_dir(&r)? {
            let d = item?.path();
            let name = d.file_name().unwrap().to_string_lossy();
            if !d.join("SKILL.md").is_file() || name.starts_with('.') {
                continue;
            }
            let source = if r.ends_with("dot_codex/skills") {
                "chezmoi"
            } else {
                data["skills"][&*name]["source"]
                    .as_str()
                    .filter(|s| s.split('/').all(valid))
                    .unwrap_or("local")
            };
            dirs.push((d, source.into()));
        }
    }
    dirs.sort();
    Ok(dirs)
}
pub fn capture(h: &Path, a: Capture) -> Result<()> {
    let p = root(h)?;
    let l = if p.join("buddy-lock.toml").exists() {
        lock(&p)?
    } else {
        ensure!(!a.write, "run buddy init --new first");
        Lock::new()
    };
    let mut external = skills_cli::profile(&p)?;
    let bases: Vec<_> = (!a.only)
        .then_some(h.to_owned())
        .into_iter()
        .chain(a.from)
        .collect();
    for base in &bases {
        let (installed, changed) =
            skills_cli::capture(base, &p, &l, a.skill.as_deref(), a.write, &mut external)?;
        if a.npx {
            ensure!(
                a.skill.is_none() || installed > 0,
                "no matching Skills CLI installation"
            );
            let findings = skill_copies::installed(h, |name| {
                external.contains_key(name) && a.skill.as_deref().is_none_or(|n| n == name)
            })?;
            skill_copies::report(findings);
            println!("{installed} installed Skills CLI skills, {changed} new or changed sources");
            return Ok(());
        }
    }
    let mut cli_copies = skill_copies::Copies::default();
    let mut bundles = BTreeSet::new();
    let mut groups = BTreeMap::<String, BTreeMap<String, (PathBuf, String)>>::new();
    let mut seen = BTreeSet::new();
    let mut errors = 0;
    let mut blocked = BTreeSet::new();
    for base in bases {
        for (path, source) in candidates(&base)? {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if a.skill.as_ref().is_some_and(|n| n != &name) {
                continue;
            }
            let first = seen.insert(name.clone());
            if external.contains_key(&name) {
                if first && a.only {
                    let installed = h.join(".agents/skills").join(&name);
                    if installed.join("SKILL.md").is_file() {
                        cli_copies.add(&name, installed);
                    }
                }
                cli_copies.add(&name, path);
                if first && a.skill.is_some() {
                    println!("{name} is managed by npx skills");
                }
                continue;
            }
            if !valid(&name) {
                eprintln!("skip invalid name: {}", path.display());
                errors += 1;
                continue;
            }
            let real = path.canonicalize()?;
            if let Some(package) = gstack_package(&path) {
                bundles.insert(package);
                continue;
            }
            if real.starts_with(p.join("store")) {
                if let Some(entry) = l.get(&name)
                    && real == object(&p, entry)
                    && snapshot(&real, None)? != entry.hash
                {
                    eprintln!("modified profile snapshot: {name}; use update --from to pin edits");
                    errors += 1;
                }
                continue;
            }
            match candidate_hash(&real) {
                Ok(hash) => {
                    println!("{} {} {} {}", name, &hash[..12], source, path.display());
                    let entry = groups
                        .entry(name)
                        .or_default()
                        .entry(hash)
                        .or_insert((path, source.clone()));
                    if entry.1 == "local" {
                        entry.1 = source;
                    }
                }
                Err(e) => {
                    eprintln!("skip {}: {e:#}", path.display());
                    if blocked.insert(name) {
                        errors += 1;
                    }
                }
            }
        }
    }
    skill_copies::report(cli_copies.compare());
    for checkout in bundles {
        let rev = revision(&checkout)?;
        println!(
            "external garrytan/gstack {rev} ({}) - local changes excluded",
            checkout.display()
        );
        let pin = p.join("gstack.rev");
        if a.write {
            ensure!(
                !pin.exists() || fs::read_to_string(&pin)?.trim() == rev,
                "gstack revision conflict"
            );
            atomic(&pin, rev.as_bytes())?;
        }
    }
    for (name, versions) in groups {
        if blocked.contains(&name) {
            continue;
        }
        if versions.len() != 1 {
            eprintln!("conflict {name}: select with --only --from");
            errors += 1;
            continue;
        }
        let (hash, (dir, source)) = versions.into_iter().next().unwrap();
        if let Some(old) = l.get(&name) {
            if old.hash == hash {
                continue;
            }
            if !a.only {
                eprintln!("changed {name}: select with --only --from");
                errors += 1;
                continue;
            }
        }
        println!("pin {name} {hash}");
        if a.write {
            put(&p, &name, &dir, &source, &hash)?
        }
    }
    if !a.only && a.skill.is_none() {
        for n in l.keys().filter(|n| !seen.contains(*n)) {
            println!("missing {n} (kept)");
        }
    }
    if let Some(n) = a.skill {
        ensure!(seen.contains(&n), "skill not found: {n}")
    }
    if let Some(file) = a.instructions {
        let bytes = fs::read_to_string(file)?;
        clean(bytes.as_bytes())?;
        portable(&bytes)?;
        println!("import AGENTS.md");
        if a.write {
            let out = p.join("AGENTS.md");
            ensure!(
                !out.exists() || fs::read_to_string(&out)? == bytes,
                "existing AGENTS.md differs"
            );
            atomic(&out, bytes.as_bytes())?;
        }
    }
    ensure!(
        !a.write || errors == 0,
        "{errors} unresolved entries; other snapshots retained"
    );
    Ok(())
}
fn git(args: &[&str], dir: &Path) -> Result<()> {
    let status = Command::new("git").args(args).arg(dir).status()?;
    ensure!(status.success(), "git operation failed");
    Ok(())
}
fn clone_repo(url: &str, d: &Path) -> Result<()> {
    ensure!(
        !url.starts_with('-') && !url.contains("::"),
        "invalid Git source"
    );
    git(&["clone", "--depth", "1", "--no-local", "--", url], d)
}
pub fn update(h: &Path, a: Update) -> Result<()> {
    let p = root(h)?;
    let l = lock(&p)?;
    ensure!(
        !skills_cli::profile(&p)?.contains_key(&a.name),
        "{} is managed by npx skills; use npx skills update",
        a.name
    );
    let old = l.get(&a.name).context("unknown skill")?;
    let url = match a.from {
        Some(s) => s,
        None => {
            ensure!(
                old.source.split('/').count() == 2 && old.source.split('/').all(valid),
                "provide --from"
            );
            format!("https://github.com/{}.git", old.source)
        }
    };
    let tmp = tempfile::tempdir()?;
    let mut dir = PathBuf::from(&url);
    if !dir.is_dir() {
        dir = tmp.path().join("repo");
        clone_repo(&url, &dir)?;
    }
    let mut found = vec![];
    for item in WalkDir::new(&dir).max_depth(8) {
        let item = item?;
        if item.file_type().is_dir()
            && item.path().join("SKILL.md").is_file()
            && (item.path() == dir || item.file_name() == a.name.as_str())
        {
            found.push(item.into_path())
        }
    }
    ensure!(
        found.len() == 1,
        "expected one matching skill, found {}",
        found.len()
    );
    let hash = candidate_hash(&found[0])?;
    println!("{} {} -> {hash}", a.name, old.hash);
    if a.write && hash != old.hash {
        let source = if url == format!("https://github.com/{}.git", old.source) {
            &old.source
        } else {
            "local"
        };
        put(&p, &a.name, &found[0], source, &hash)?;
    }
    Ok(())
}

fn validate(p: &Path) -> Result<(Settings, Lock)> {
    let s = settings(p)?;
    let l = lock(p)?;
    for name in skills_cli::profile(p)?.keys() {
        ensure!(!l.contains_key(name), "duplicate skill ownership: {name}");
    }
    ensure!(!p.join("store").is_symlink(), "linked store");
    for (name, e) in &l {
        let d = object(p, e);
        ensure!(
            !d.is_symlink() && snapshot(&d, None).with_context(|| name.clone())? == e.hash,
            "{name}: damaged snapshot"
        );
    }
    Ok((s, l))
}
fn bootstrap(p: &Path, a: &Init) -> Result<()> {
    if p.exists() {
        ensure!(!a.new, "profile already exists");
        ensure!(a.from.is_none(), "profile already exists");
        return Ok(());
    }
    ensure!(!a.check, "profile missing");
    let parent = p.parent().unwrap();
    fs::create_dir_all(parent)?;
    let tmp = tempfile::tempdir_in(parent)?;
    let dir = tmp.path().join("profile");
    if a.new {
        fs::create_dir(&dir)?;
        let s = Settings {
            agents: AGENTS.iter().map(|s| s.to_string()).collect(),
        };
        fs::write(dir.join("buddy.toml"), toml::to_string_pretty(&s)?)?;
        fs::write(dir.join("buddy-lock.toml"), "")?;
    } else {
        if let Some(s) = a.from.clone().or_else(|| std::env::var("BUDDY_REPO").ok()) {
            clone_repo(&s, &dir)?;
        } else {
            let out = Command::new("gh")
                .args(["api", "user", "--jq", ".login"])
                .output()
                .context("set BUDDY_REPO, use --from, or create a profile with --new")?;
            let login = std::str::from_utf8(&out.stdout)?.trim();
            ensure!(
                out.status.success() && valid(login),
                "cannot resolve GitHub identity; use --from or --new"
            );
            ensure!(
                Command::new("gh")
                    .args(["repo", "clone", &format!("{login}/buddy-home")])
                    .arg(&dir)
                    .status()?
                    .success(),
                "could not clone private profile"
            );
        }
        for item in WalkDir::new(&dir) {
            ensure!(!item?.file_type().is_symlink(), "profile contains links");
        }
        validate(&dir)?;
    }
    fs::rename(dir, p)?;
    Ok(())
}
fn connect(src: &Path, dst: &Path, p: &Path, check: bool, copy: bool) -> Result<()> {
    let existing = dst.try_exists()? || dst.is_symlink();
    if existing {
        if dst.canonicalize().ok().as_ref() == Some(&src.canonicalize()?) {
            return Ok(());
        }
        if src.is_dir()
            && dst.is_dir()
            && snapshot(dst, None)? == src.file_name().unwrap().to_string_lossy()
        {
            return Ok(());
        }
        if src.is_file() && dst.is_file() && fs::read(dst)? == fs::read(src)? {
            return Ok(());
        }
        let owned = dst.is_symlink()
            && fs::read_link(dst)?.parent().is_some_and(|parent| {
                parent == p.join("store")
                    || parent
                        .canonicalize()
                        .is_ok_and(|real| real == p.join("store"))
            });
        ensure!(
            owned && !copy && !check,
            "conflict or stale entry: {}",
            dst.display()
        );
    }
    ensure!(!check, "missing: {}", dst.display());
    let parent = dst.parent().unwrap();
    fs::create_dir_all(parent)?;
    if copy || cfg!(not(unix)) {
        if src.is_dir() {
            let tmp = tempfile::tempdir_in(parent)?;
            snapshot(src, Some(tmp.path()))?;
            fs::rename(tmp.path(), dst)?;
        } else {
            atomic(dst, &fs::read(src)?)?;
        }
    } else {
        #[cfg(unix)]
        {
            if existing {
                let tmp = tempfile::tempdir_in(parent)?;
                let link = tmp.path().join("link");
                std::os::unix::fs::symlink(src, &link)?;
                fs::rename(link, dst)?;
            } else {
                std::os::unix::fs::symlink(src, dst)?;
            }
        }
    }
    println!("installed {}", dst.display());
    Ok(())
}
pub fn init(h: &Path, a: Init) -> Result<()> {
    let (p, change) = match &a.path {
        Some(base) => shared(h, base, &a)?,
        None => {
            let p = root(h)?;
            if crate::config::Config::load(&crate::config::Config::default_path(h))?
                .profile
                .path
                .is_some()
            {
                ensure!(
                    p.is_dir(),
                    "shared profile unavailable: check sync or mount"
                );
            }
            (p, None)
        }
    };
    bootstrap(&p, &a)?;
    let (s, l) = validate(&p)?;
    if let Some(text) = change {
        atomic(&crate::config::Config::default_path(h), text.as_bytes())?;
    }
    if a.target.is_none() {
        let mode = if a.check {
            crate::tasks::Mode::Check
        } else {
            crate::tasks::Mode::Init
        };
        crate::tasks::run(h, &p, mode)?;
    }
    let target = a.target.as_deref().unwrap_or(h);
    let mut issues = 0;
    if a.check {
        issues += skill_copies::report(skill_copies::installed(target, |_| true)?);
    }
    skills_cli::restore(
        target,
        &skills_cli::profile(&p)?,
        &s.agents,
        a.setup_skills,
        a.check,
    )?;
    let mut dirs = BTreeSet::new();
    let mut rules = BTreeSet::new();
    for agent in s.agents {
        dirs.insert(if agent == "claude" {
            ".claude/skills"
        } else {
            ".agents/skills"
        });
        match agent.as_str() {
            "codex" => {
                rules.insert(".codex/AGENTS.md");
            }
            "claude" => {
                rules.insert(".claude/CLAUDE.md");
            }
            "gemini" | "agy" => {
                rules.insert(".gemini/GEMINI.md");
            }
            _ => {}
        }
    }
    if p.join("gstack.rev").exists()
        && dirs.contains(".claude/skills")
        && let Err(err) = gstack(target, &p, a.setup_gstack)
    {
        eprintln!("gstack: {err:#}");
        issues += 1;
    }
    let editable = !a.check && a.target.is_none();
    if editable {
        issues += skill_sync::restore(h, &p, &l, &dirs)?;
    }
    let mut deploy = |src: &Path, dst: PathBuf| {
        if let Err(e) = connect(src, &dst, &p, a.check, a.target.is_some()) {
            eprintln!("{e:#}");
            issues += 1;
        }
    };
    if !editable {
        for (name, e) in &l {
            for dir in &dirs {
                deploy(&object(&p, e), target.join(dir).join(name));
            }
        }
    }
    let instructions = p.join("AGENTS.md");
    if instructions.is_file() {
        for rule in rules {
            deploy(&instructions, target.join(rule));
        }
    }
    println!("{} locked skills; profile {}", l.len(), p.display());
    ensure!(issues == 0, "{issues} unresolved entries");
    Ok(())
}

fn gstack_package(path: &Path) -> Option<PathBuf> {
    let file = path.join("SKILL.md");
    if !file.is_symlink() && !path.is_symlink() {
        return None;
    }
    let file = file.canonicalize().ok()?;
    file.ancestors()
        .take(3)
        .find(|p| p.ends_with("gstack") && p.join("setup").is_file() && p.join(".git").exists())
        .map(Path::to_owned)
}
fn revision(dir: &Path) -> Result<String> {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()?;
    ensure!(o.status.success(), "unable to read gstack revision");
    Ok(String::from_utf8(o.stdout)?.trim().to_owned())
}
fn gstack(h: &Path, p: &Path, setup: bool) -> Result<()> {
    let rev = fs::read_to_string(p.join("gstack.rev"))?;
    let rev = rev.trim();
    ensure!(
        rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid revision"
    );
    let d = h.join(".claude/skills/gstack");
    if d.exists() {
        ensure!(revision(&d)? == rev, "existing checkout differs from {rev}");
        ensure!(
            h.join(".claude/skills/plan-eng-review/SKILL.md").is_file(),
            "checkout exists but needs setup"
        );
        return Ok(());
    }
    ensure!(
        setup,
        "review garrytan/gstack@{rev} then use buddy init --setup-gstack"
    );
    ensure!(
        Command::new("bun").arg("--version").status()?.success(),
        "Bun required"
    );
    fs::create_dir_all(d.parent().unwrap())?;
    let tmp = tempfile::tempdir_in(d.parent().unwrap())?;
    let repo = tmp.path().join("gstack");
    git(&["init", "-q"], &repo)?;
    for args in [
        vec![
            "remote",
            "add",
            "origin",
            "https://github.com/garrytan/gstack.git",
        ],
        vec!["fetch", "--depth=1", "origin", rev],
        vec!["checkout", "--detach", rev],
    ] {
        ensure!(
            Command::new("git")
                .current_dir(&repo)
                .args(args)
                .status()?
                .success(),
            "gstack Git operation failed"
        );
    }
    ensure!(revision(&repo)? == rev, "unexpected gstack checkout");
    fs::rename(repo, &d)?;
    ensure!(
        Command::new("bash")
            .current_dir(&d)
            .args(["./setup", "--host", "claude"])
            .status()?
            .success(),
        "gstack setup failed"
    );
    Ok(())
}

pub fn health(h: &Path) -> Result<usize> {
    let p = root(h)?;
    let (_, l) = validate(&p)?;
    Ok(l.len())
}

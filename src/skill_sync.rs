//! Reconcile editable native skills against an immutable, shared profile.
use super::*;

#[derive(Default, Serialize, Deserialize)]
struct State {
    snapshots: BTreeMap<String, String>,
    sources: skills_cli::Sources,
}

#[derive(Debug, thiserror::Error)]
#[error("{0:#}")]
struct Ineligible(anyhow::Error);

struct Session<'a> {
    home: &'a Path,
    profile: &'a Path,
    state_path: PathBuf,
    state: State,
    dry: bool,
    dirs: BTreeSet<&'static str>,
}

impl<'a> Session<'a> {
    fn open(
        home: &'a Path,
        profile: &'a Path,
        dirs: BTreeSet<&'static str>,
        dry: bool,
    ) -> Result<Self> {
        let id = Sha256::digest(profile.canonicalize()?.as_os_str().as_encoded_bytes());
        let state_path = home
            .join(".local/state/buddy")
            .join(format!("skills-{id:x}.json"));
        let state = if state_path.try_exists()? {
            serde_json::from_slice(&fs::read(&state_path)?)?
        } else {
            State::default()
        };
        Ok(Self {
            home,
            profile,
            state_path,
            state,
            dry,
            dirs,
        })
    }

    fn save(&self) -> Result<()> {
        if !self.dry {
            atomic(&self.state_path, &serde_json::to_vec_pretty(&self.state)?)?;
        }
        Ok(())
    }

    // Only replace verified, unchanged working trees. Preserve even ignored files
    // outside discovery roots and roll back if the staged install fails.
    fn install(&self, dst: &Path, entry: &Entry, old: Option<&str>) -> Result<()> {
        let parent = dst.parent().unwrap();
        fs::create_dir_all(parent)?;
        let stage = tempfile::tempdir_in(parent)?;
        ensure!(
            snapshot(&object(self.profile, entry), Some(stage.path()))? == entry.hash,
            "snapshot changed"
        );
        let backup = if dst.is_symlink() || dst.try_exists()? {
            if dst.is_symlink() {
                ensure!(self.legacy(dst)?, "unmanaged link {}", dst.display());
            } else {
                ensure!(
                    Some(snapshot(dst, None)?.as_str()) == old,
                    "local skill changed"
                );
            }
            let backups = self.state_path.parent().unwrap().join("backups");
            fs::create_dir_all(&backups)?;
            let path = tempfile::tempdir_in(backups)?
                .keep()
                .join(dst.file_name().unwrap());
            fs::rename(dst, &path)?;
            Some(path)
        } else {
            None
        };
        if let Err(e) = fs::rename(stage.path(), dst) {
            if let Some(path) = backup {
                fs::rename(path, dst)?;
            }
            return Err(e.into());
        }
        Ok(())
    }

    fn legacy(&self, path: &Path) -> Result<bool> {
        Ok(path.is_symlink()
            && fs::read_link(path)?.parent().is_some_and(|p| {
                p == self.profile.join("store")
                    || p.canonicalize()
                        .is_ok_and(|real| real == self.profile.join("store"))
            }))
    }

    fn reconcile(&mut self, name: &str, pin: Option<&Entry>, publish: bool) -> Result<bool> {
        ensure!(valid(name), "invalid name");
        let mut trees = BTreeSet::new();
        let mut links = Vec::new();
        for root in skill_copies::NATIVE {
            let dir = self.home.join(root).join(name);
            if self.legacy(&dir)? {
                if dir.try_exists()? {
                    ensure!(
                        snapshot(&dir, None)?
                            == dir
                                .canonicalize()?
                                .file_name()
                                .context("invalid store link")?
                                .to_string_lossy(),
                        "modified legacy snapshot"
                    );
                }
                links.push(dir);
            } else if dir.is_symlink() {
                // Native aliases must point to a working tree found in this scan.
                links.push(dir);
            } else if dir.try_exists()? {
                ensure!(
                    dir.join("SKILL.md").is_file(),
                    "existing path {}",
                    dir.display()
                );
                trees.insert(dir);
            }
        }
        // Without Unix aliases each configured client has its own copy.
        #[cfg(not(unix))]
        let replicas = if let Some(first) = trees.first().cloned() {
            let replicas = trees.split_off(&first);
            trees.insert(first.clone());
            let expected = snapshot(&first, None)?;
            for replica in &replicas {
                ensure!(
                    snapshot(replica, None)? == expected,
                    "conflicting native copies"
                );
            }
            replicas
        } else {
            BTreeSet::new()
        };
        ensure!(
            trees.len() <= 1,
            "multiple independent installations; compare copies before syncing"
        );
        let work = trees
            .into_iter()
            .next()
            .or_else(|| {
                links
                    .iter()
                    .filter_map(|p| fs::read_link(p).ok())
                    .find(|p| {
                        skill_copies::NATIVE
                            .iter()
                            .any(|r| self.home.join(r).join(name) == *p && !p.is_symlink())
                    })
            })
            .unwrap_or_else(|| self.home.join(self.dirs.first().unwrap()).join(name));
        for path in &links {
            ensure!(
                self.legacy(path)?
                    || (path != &work
                        && (fs::read_link(path)? == work
                            || path
                                .canonicalize()
                                .is_ok_and(|p| Some(p) == work.canonicalize().ok()))),
                "external link {}",
                path.display()
            );
        }
        let local = if work.is_symlink() || !work.try_exists()? {
            None
        } else {
            Some(
                if pin.is_none() && !self.state.snapshots.contains_key(name) {
                    candidate_hash(&work).map_err(Ineligible)?
                } else {
                    snapshot(&work, None)?
                },
            )
        };
        let base = self.state.snapshots.get(name);
        let remote = pin.map(|e| &e.hash);
        let mut changed = false;
        let mut target = pin.cloned();
        if let Some(hash) = &local
            && Some(hash) != remote
            && (remote.is_none() || Some(hash) != base)
        {
            ensure!(
                publish && base == remote,
                "conflict: local and profile differ; both retained"
            );
            if pin.is_some() {
                portable(&fs::read_to_string(work.join("SKILL.md"))?)?;
            }
            let source = pin.map_or("local", |e| &e.source);
            println!("Record {name} {}", &hash[..12]);
            if !self.dry {
                put_checked(
                    self.profile,
                    name,
                    &work,
                    source,
                    hash,
                    Some(remote.map(String::as_str)),
                )?;
            }
            target = Some(Entry {
                hash: hash.clone(),
                source: source.into(),
            });
            changed = true;
        }
        let target = target.context("missing profile pin; preserved local installation")?;
        if local.as_ref() != Some(&target.hash) {
            println!("Restore {name} {}", &target.hash[..12]);
            if !self.dry {
                self.install(&work, &target, local.as_deref())?;
            }
            changed = true;
        }
        let mut paths: BTreeSet<_> = self
            .dirs
            .iter()
            .map(|r| self.home.join(r).join(name))
            .collect();
        paths.extend(links);
        #[cfg(not(unix))]
        paths.extend(replicas);
        for path in paths {
            if path == work
                || (!self.legacy(&path)?
                    && path
                        .canonicalize()
                        .is_ok_and(|p| Some(p) == work.canonicalize().ok()))
            {
                continue;
            }
            #[cfg(unix)]
            if !self.dry {
                connect(&work, &path, self.profile, false, false)?;
            }
            #[cfg(not(unix))]
            {
                if path.try_exists()? && snapshot(&path, None)? == target.hash {
                    continue;
                }
                if !self.dry {
                    self.install(&path, &target, local.as_deref())?;
                }
            }
            changed = true;
        }
        if base != Some(&target.hash) {
            self.state.snapshots.insert(name.into(), target.hash);
            self.save()?;
        }
        Ok(changed)
    }
}

pub(super) fn restore(
    h: &Path,
    p: &Path,
    l: &Lock,
    dirs: &BTreeSet<&'static str>,
) -> Result<usize> {
    let mut session = Session::open(h, p, dirs.clone(), false)?;
    let mut issues = 0;
    for (name, entry) in l {
        if let Err(e) = session.reconcile(name, Some(entry), false) {
            eprintln!("{name}: {e:#}");
            issues += 1;
        }
    }
    Ok(issues)
}

pub fn sync_skills(h: &Path, dry: bool, required: bool) -> Result<bool> {
    let p = root(h)?;
    if !p.join("buddy.toml").try_exists()? {
        ensure!(
            !required
                && crate::config::Config::load(&crate::config::Config::default_path(h))?
                    .profile
                    .path
                    .is_none(),
            "profile unavailable; check mount or run buddy init"
        );
        return Ok(false);
    }
    let (settings, lock) = validate(&p)?;
    let dirs = settings
        .agents
        .iter()
        .map(|a| {
            if a == "claude" {
                ".claude/skills"
            } else {
                ".agents/skills"
            }
        })
        .collect();
    let mut session = Session::open(h, &p, dirs, dry)?;
    let mut excluded = BTreeSet::new();
    let installed = skills_cli::registrations(h, &mut excluded)?;
    let shared = skills_cli::profile(&p)?;
    let mut issues = skill_copies::report(skill_copies::installed(h, |n| {
        installed.contains_key(n) || shared.contains_key(n)
    })?);
    let mut changed = 0;
    let mut skipped = 0;
    let mut names: BTreeSet<_> = lock.keys().cloned().collect();
    for root in skill_copies::NATIVE {
        let dir = h.join(root);
        if !dir.try_exists()? {
            continue;
        }
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            let name = path.file_name().unwrap().to_string_lossy();
            if name.starts_with('.')
                || !path.join("SKILL.md").is_file()
                || excluded.contains(&*name)
                || installed.contains_key(&*name)
                || shared.contains_key(&*name)
                || gstack_package(&path).is_some()
                || (name == "gstack" && path.join(".git").exists())
            {
                continue;
            }
            names.insert(name.into_owned());
        }
    }
    for name in &names {
        let pin = lock.get(name);
        if excluded.contains(name) || installed.contains_key(name) {
            eprintln!("conflict {name}: also owned by Skills CLI");
            issues += 1;
            continue;
        }
        match session.reconcile(name, pin, true) {
            Ok(true) => changed += 1,
            Ok(false) => {}
            Err(e) if e.is::<Ineligible>() => {
                eprintln!("Skipped {name}: {e:#}");
                skipped += 1;
            }
            Err(e) => {
                eprintln!("{name}: {e:#}");
                issues += 1;
            }
        }
    }
    let sources = session.sync_sources(&settings.agents, &installed, &shared, &excluded)?;
    println!(
        "Skills: {changed} changed, {sources} source changes, {skipped} skipped, {issues} unresolved"
    );
    ensure!(issues == 0, "{issues} unresolved skills");
    Ok(true)
}

impl Session<'_> {
    fn sync_sources(
        &mut self,
        agents: &[String],
        installed: &skills_cli::Sources,
        shared: &skills_cli::Sources,
        excluded: &BTreeSet<String>,
    ) -> Result<usize> {
        let mut next = shared.clone();
        let mut missing = skills_cli::Sources::new();
        let mut conflicts = 0;
        let mut changes = 0;
        let pins = lock(self.profile)?;
        let names: BTreeSet<_> = installed.keys().chain(shared.keys()).collect();
        for name in names {
            let local = installed.get(name).filter(|_| {
                self.home
                    .join(".agents/skills")
                    .join(name)
                    .join("SKILL.md")
                    .is_file()
            });
            let remote = shared.get(name);
            let base = self.state.sources.get(name);
            if pins.contains_key(name) || excluded.contains(name) {
                eprintln!("conflicting skill ownership: {name}");
                conflicts += 1;
            } else if local == remote {
                continue;
            } else if let Some(source) = local
                && remote == base
            {
                println!("Record source {name} {source}");
                next.insert(name.clone(), source.clone());
                changes += 1;
            } else if let Some(source) = remote
                && local.is_none()
            {
                for root in skill_copies::NATIVE {
                    let path = self.home.join(root).join(name);
                    ensure!(
                        !path.is_symlink() && !path.try_exists()?,
                        "existing skill: {}",
                        path.display()
                    );
                }
                println!("Restore source {name} {source}");
                missing.insert(name.clone(), source.clone());
                changes += 1;
            } else {
                eprintln!("Skills CLI source conflict: {name}; review before reinstalling");
                conflicts += 1;
            }
        }
        if !self.dry {
            if next != *shared {
                let _writer = LockWriter::acquire(self.profile)?;
                ensure!(
                    skills_cli::profile(self.profile)? == *shared
                        && lock(self.profile)?.keys().all(|n| !next.contains_key(n)),
                    "profile changed; retry"
                );
                atomic(
                    &self.profile.join(skills_cli::FILE),
                    toml::to_string_pretty(&next)?.as_bytes(),
                )?;
            }
            skills_cli::restore(self.home, &missing, agents, true, false)?;
            if self.state.sources != next && conflicts == 0 {
                self.state.sources = next;
                self.save()?;
            }
        }
        ensure!(conflicts == 0, "{conflicts} unresolved Skills CLI sources");
        Ok(changes)
    }
}

//! Targets are selected from a closed set. The model cannot supply paths.
use super::*;
#[derive(Clone, Serialize, Deserialize)]
pub(super) enum Undo {
    File {
        after: String,
        start: usize,
        end: usize,
        created: bool,
    },
    Skill {
        after: String,
        old: Option<home::Entry>,
    },
}

pub(super) struct Catalog {
    pub root: PathBuf,
    pub project: Option<PathBuf>,
    pub files: BTreeMap<String, String>,
    pub external: BTreeSet<String>,
}

fn read_plain(path: &Path) -> Result<Option<String>> {
    ensure!(
        !path.is_symlink(),
        "refusing linked target {}",
        path.display()
    );
    if path.try_exists()? {
        Ok(Some(fs::read_to_string(path)?))
    } else {
        Ok(None)
    }
}
impl Catalog {
    pub fn read(root: &Path, project: Option<&Path>) -> Result<Self> {
        let mut files = BTreeMap::new();
        let mut external = BTreeSet::new();
        let base = project.unwrap_or(root);
        for name in [
            "AGENTS.md",
            if project.is_some() {
                "BUDDY-MEMORY.md"
            } else {
                "PROFILE.md"
            },
        ] {
            if let Some(text) = read_plain(&base.join(name))? {
                files.insert(name.into(), text);
            }
        }
        if project.is_none() && root.join("buddy-lock.toml").is_file() {
            external.extend(home::remote_skills(root)?);
            for (name, e) in home::lock(root)? {
                let dir = home::verified_skill(root, &e)?;
                files.insert(
                    format!("skills/{name}/SKILL.md"),
                    fs::read_to_string(dir.join("SKILL.md"))?,
                );
            }
        }
        Ok(Self {
            root: root.into(),
            project: project.map(PathBuf::from),
            files,
            external,
        })
    }
}
struct Change {
    old: Option<String>,
    pin: Option<home::Entry>,
    new: String,
    start: usize,
    end: usize,
    base: String,
}
impl Proposal {
    pub fn target(&self) -> String {
        match &self.skill {
            Some(n) => format!("skills/{n}/SKILL.md"),
            None if self.memory => "BUDDY-MEMORY.md".into(),
            None => "AGENTS.md".into(),
        }
    }
    fn dir<'a>(&'a self, root: &'a Path) -> Result<&'a Path> {
        if let Some(d) = &self.project {
            ensure!(
                d.is_dir() && d.canonicalize()? == *d && self.skill.is_none(),
                "invalid project"
            );
            Ok(d)
        } else {
            ensure!(!self.memory, "memory requires --project");
            Ok(root)
        }
    }
    fn change(&self, root: &Path) -> Result<Change> {
        let dir = self.dir(root)?;
        for t in [&self.text, &self.trigger, &self.before, &self.reason] {
            ensure!(
                t.len() < 20000
                    && !t.contains("[REDACTED]")
                    && !t.contains('\0')
                    && redact_secrets(t) == *t,
                "unsafe or oversized patch"
            );
        }
        ensure!(
            !self.text.trim().is_empty() && !self.trigger.trim().is_empty(),
            "missing trigger or action"
        );
        home::portable(&self.text)?;
        let mut pin = None;
        let old = if let Some(name) = &self.skill {
            ensure!(
                home::valid(name) && !home::remote_skills(dir)?.contains(name),
                "invalid or externally managed skill"
            );
            pin = home::lock(dir)?.remove(name);
            pin.as_ref()
                .map(|e| {
                    Ok::<_, anyhow::Error>(fs::read_to_string(
                        home::verified_skill(dir, e)?.join("SKILL.md"),
                    )?)
                })
                .transpose()?
        } else {
            read_plain(&dir.join(self.target()))?
        };
        let base = id(&serde_json::to_string(&(dir, self.target(), &old, &pin))?);
        let src = old.as_deref().unwrap_or_default();
        let (new, start, end) = if let (Some(name), None) = (&self.skill, &old) {
            let header = self
                .text
                .strip_prefix("---\n")
                .and_then(|s| s.split_once("\n---\n"))
                .context("new skills need YAML front matter and body")?;
            ensure!(
                self.before.is_empty()
                    && !header.1.trim().is_empty()
                    && header.0.lines().any(|l| l == format!("name: {name}"))
                    && header
                        .0
                        .lines()
                        .any(|l| l.starts_with("description: ") && !l[12..].trim().is_empty()),
                "invalid skill metadata"
            );
            let new = format!("{}\n", self.text.trim_end());
            let len = new.len();
            (new, 0, len)
        } else {
            ensure!(
                !self.text.contains(['\n', '\r']) && !self.before.contains(['\n', '\r']),
                "provide a single rule"
            );
            let rule = self.text.trim().trim_start_matches("- ");
            ensure!(
                !rule.is_empty()
                    && !src
                        .lines()
                        .any(|l| l.trim().trim_start_matches("- ") == rule),
                "already present"
            );
            if self.before.is_empty() {
                let heading = if self.memory {
                    "# Project memory"
                } else if self.project.is_some() {
                    "# Project instructions"
                } else {
                    "# Personal instructions"
                };
                let mut new = old.clone().unwrap_or_else(|| format!("{heading}\n"));
                if !new.ends_with('\n') {
                    new.push('\n');
                }
                new.push_str(&format!("\n- {rule}\n"));
                let len = new.len();
                (new, src.len(), len)
            } else {
                ensure!(
                    self.before.starts_with("- ")
                        && src.lines().filter(|l| *l == self.before).count() == 1,
                    "expected one matching bullet"
                );
                let start = src
                    .match_indices(&self.before)
                    .find(|(i, _)| {
                        (*i == 0 || src[..*i].ends_with('\n'))
                            && src[*i..].lines().next() == Some(&self.before)
                    })
                    .context("missing bullet")?
                    .0;
                let mut new = src.to_owned();
                let replacement = format!("- {rule}");
                new.replace_range(start..start + self.before.len(), &replacement);
                (new, start, start + replacement.len())
            }
        };
        Ok(Change {
            old,
            pin,
            new,
            start,
            end,
            base,
        })
    }
    pub fn prepare(&mut self, root: &Path) -> Result<()> {
        self.base = Some(self.change(root)?.base);
        Ok(())
    }
    fn checked(&self, root: &Path) -> Result<Change> {
        let ch = self.change(root)?;
        ensure!(
            self.base.as_ref() == Some(&ch.base),
            "target changed or legacy proposal; run learn edit with a reviewed action"
        );
        Ok(ch)
    }
    pub fn diff(&self, root: &Path) -> Result<()> {
        let c = self.checked(root)?;
        let old = c.old.as_deref().unwrap_or_default();
        let prefix = old[..c.start].bytes().filter(|b| *b == b'\n').count();
        let suffix = old[c.start + self.before.len()..]
            .lines()
            .count()
            .saturating_sub(1);
        println!(
            "--- {}\n+++ {}\n@@ line {} @@",
            self.target(),
            self.target(),
            prefix + 1
        );
        for line in old
            .lines()
            .skip(prefix)
            .take(old.lines().count().saturating_sub(prefix + suffix))
        {
            println!("-{line}");
        }
        for line in c
            .new
            .lines()
            .skip(prefix)
            .take(c.new.lines().count().saturating_sub(prefix + suffix))
        {
            println!("+{line}");
        }
        Ok(())
    }
    pub fn apply(&mut self, root: &Path) -> Result<()> {
        let d = self.dir(root)?;
        if self.project.is_none() {
            home::lock(root)?;
        }
        let _guard = if self.skill.is_none() {
            Some(home::LockWriter::acquire(d)?)
        } else {
            None
        };
        let c = self.checked(root)?;
        let applied_dir = d.canonicalize()?;
        self.undo = Some(if let Some(n) = &self.skill {
            let after = home::learned(root, n, &c.new, c.pin.as_ref())?;
            Undo::Skill { after, old: c.pin }
        } else {
            home::atomic(&d.join(self.target()), c.new.as_bytes())?;
            Undo::File {
                after: id(&c.new),
                start: c.start,
                end: c.end,
                created: c.old.is_none(),
            }
        });
        self.applied_dir = Some(applied_dir);
        Ok(())
    }
    pub fn rollback(&self, root: &Path) -> Result<()> {
        let dir = self.dir(root)?;
        ensure!(
            self.applied_dir.as_ref() == Some(&dir.canonicalize()?),
            "target directory changed"
        );
        match self.undo.clone().context("no rollback record")? {
            Undo::Skill { after, old } => home::undo_learned(
                dir,
                self.skill.as_ref().context("missing skill")?,
                &after,
                old,
            ),
            Undo::File {
                after,
                start,
                end,
                created,
            } => {
                let _guard = home::LockWriter::acquire(dir)?;
                let path = dir.join(self.target());
                let mut current = read_plain(&path)?.context("target removed")?;
                ensure!(
                    id(&current) == after && current.get(start..end).is_some(),
                    "file changed after acceptance"
                );
                current.replace_range(start..end, &self.before);
                if created {
                    fs::remove_file(path)?;
                } else {
                    home::atomic(&path, current.as_bytes())?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rule() -> Proposal {
        Proposal {
            text: "Include units.".into(),
            trigger: "Tests".into(),
            ..Default::default()
        }
    }
    #[test]
    fn skill_update_preserves_assets_and_undo_preserves_unrelated_pins() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        fs::write(d.join("buddy-lock.toml"), "").unwrap();
        let source = tempfile::tempdir().unwrap();
        let code = source.path();
        fs::write(code.join("SKILL.md"), "# Tests").unwrap();
        fs::write(code.join("helper.py"), "print(1)").unwrap();
        let old = home::learned(d, "suite", "# Tests", None).unwrap();
        let old_e = home::lock(d).unwrap().remove("suite").unwrap();
        assert_eq!(old, old_e.hash);
        let h = crate::home::snapshot(code, None).unwrap();
        home::put(d, "suite", code, "original", &h).unwrap();
        let mut p = Proposal {
            skill: Some("suite".into()),
            ..rule()
        };
        p.prepare(d).unwrap();
        p.apply(d).unwrap();
        let obj = home::object(d, &home::lock(d).unwrap()["suite"]);
        assert_eq!(
            fs::read_to_string(obj.join("helper.py")).unwrap(),
            "print(1)"
        );
        assert!(
            fs::read_to_string(obj.join("SKILL.md"))
                .unwrap()
                .contains("Include units")
        );
        let mut create = Proposal {
            skill: Some("other".into()),
            text: "---\nname: other\ndescription: Test.\n---\nVerify.".into(),
            ..rule()
        };
        create.prepare(d).unwrap();
        create.apply(d).unwrap();
        p.rollback(d).unwrap();
        let pins = home::lock(d).unwrap();
        assert_eq!(pins["suite"].hash, h);
        assert!(pins.contains_key("other"));
        create.rollback(d).unwrap();
        assert_eq!(home::lock(d).unwrap().len(), 1);
    }
    #[test]
    fn memory_is_scoped_and_rollback_refuses_drift() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().canonicalize().unwrap();
        let mut p = Proposal {
            memory: true,
            ..rule()
        };
        assert!(p.prepare(&d).is_err());
        p.project = Some(d.clone());
        p.prepare(&d).unwrap();
        let path = d.join("BUDDY-MEMORY.md");
        fs::write(&path, "Local edits").unwrap();
        assert!(p.apply(&d).is_err());
        p.prepare(&d).unwrap();
        p.apply(&d).unwrap();
        assert!(!d.join("AGENTS.md").exists());
        fs::write(&path, "Later edits").unwrap();
        assert!(p.rollback(&d).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "Later edits");
    }
    #[test]
    fn block_traversal_external_and_secret_targets() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        fs::write(d.join("buddy-lock.toml"), "").unwrap();
        fs::write(d.join("skills-cli.toml"), "suite = \"org/repo\"").unwrap();
        for n in ["../x", "suite"] {
            let mut p = Proposal {
                skill: Some(n.into()),
                text: format!("---\nname: {n}\ndescription: Test.\n---\nTest."),
                ..rule()
            };
            assert!(p.prepare(d).is_err());
        }
        let mut p = rule();
        p.text = "Use sk-abcdefghijklmno123456789".into();
        assert!(p.prepare(d).is_err());
    }
}

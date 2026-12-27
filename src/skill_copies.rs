//! Compare installed skill directories independently of who owns the name.
use super::skill_digest;
use anyhow::Result;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

pub(super) const NATIVE: [&str; 6] = [
    ".agents/skills",
    ".claude/skills",
    ".codex/skills",
    ".cursor/skills",
    ".gemini/skills",
    ".gemini/config/skills",
];

pub(crate) struct Finding {
    pub(crate) conflict: bool,
    pub(crate) message: String,
}

// Compare locally without logging hashes, copying files or applying import heuristics.
fn digest(path: &Path) -> Result<String> {
    skill_digest(path, |_, _, _| Ok(()))
}

#[derive(Default)]
pub(super) struct Copies(BTreeMap<String, Vec<PathBuf>>);

impl Copies {
    pub(super) fn add(&mut self, name: &str, path: PathBuf) {
        self.0.entry(name.to_owned()).or_default().push(path);
    }

    pub(super) fn compare(self) -> Vec<Finding> {
        let mut findings = Vec::new();
        for (name, paths) in self.0 {
            if paths.len() < 2 {
                continue;
            }
            let mut seen = BTreeSet::new();
            let mut distinct = paths
                .into_iter()
                .filter(|p| seen.insert(p.canonicalize().unwrap_or_else(|_| p.clone())));
            let Some(first) = distinct.next() else {
                continue;
            };
            let mut baseline = None;
            for other in distinct {
                let reference = baseline.get_or_insert_with(|| digest(&first));
                let (conflict, label) = match (reference.as_ref(), digest(&other)) {
                    (Ok(a), Ok(b)) if a == &b => (false, "identical copy"),
                    (Ok(_), Ok(_)) => (true, "conflicting copies"),
                    _ => (true, "cannot compare copies"),
                };
                findings.push(Finding {
                    conflict,
                    message: format!(
                        "{label} {name}: {} and {}",
                        first.display(),
                        other.display()
                    ),
                });
            }
        }
        findings
    }
}

pub(crate) fn installed(home: &Path, include: impl Fn(&str) -> bool) -> Result<Vec<Finding>> {
    let mut copies = Copies::default();
    for root in NATIVE {
        let dir = home.join(root);
        if !dir.try_exists()? {
            continue;
        }
        for item in fs::read_dir(dir)? {
            let item = item?;
            let file_name = item.file_name();
            let name = file_name.to_string_lossy();
            if !name.starts_with('.') && include(&name) && item.path().join("SKILL.md").is_file() {
                copies.add(&name, item.path());
            }
        }
    }
    Ok(copies.compare())
}

pub(super) fn report(findings: Vec<Finding>) -> usize {
    let mut errors = 0;
    for finding in findings {
        let level = if finding.conflict {
            errors += 1;
            "error"
        } else {
            "warning"
        };
        eprintln!("{level}: {}", finding.message);
    }
    errors
}

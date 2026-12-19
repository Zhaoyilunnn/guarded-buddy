#![cfg(unix)]
use assert_cmd::Command;
use predicates::str::contains;
use std::{fs, path::Path};
use tempfile::tempdir;

fn buddy(h: &Path) -> Command {
    let mut c = Command::new(assert_cmd::cargo::cargo_bin!("buddy"));
    c.env("HOME", h).env_remove("BUDDY_REPO");
    c
}
fn write(h: &Path, name: &str, data: &str) {
    let f = h.join(name);
    fs::create_dir_all(f.parent().unwrap()).unwrap();
    fs::write(f, data).unwrap();
}
fn new(h: &Path) {
    buddy(h).args(["init", "--new"]).assert().success();
}
#[test]
fn restore_private_git_profile_and_verify() {
    let src = tempdir().unwrap();
    let h = src.path();
    new(h);
    write(h, ".agents/skills/demo/SKILL.md", "demo");
    write(h, ".agents/skills/demo/assets/file.txt", "nested");
    write(
        h,
        ".agents/.skill-lock.json",
        r#"{"skills":{"demo":{"source":"org/project"}}}"#,
    );
    write(h, ".codex/AGENTS.md", "Prefer examples.");
    buddy(h)
        .args(["import", "--instructions"])
        .arg(h.join(".codex/AGENTS.md"))
        .arg("--write")
        .assert()
        .success();
    let p = h.join(".agents/buddy");
    assert!(
        fs::read_to_string(p.join("buddy.lock"))
            .unwrap()
            .contains("org/project")
    );
    for args in [
        vec!["add", "."],
        vec![
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "-m",
            "profile",
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&p)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let dest = tempdir().unwrap();
    let d = dest.path();
    buddy(d)
        .arg("init")
        .env("BUDDY_REPO", &p)
        .assert()
        .success();
    buddy(d).arg("init").assert().success();
    buddy(d).args(["init", "--check"]).assert().success();
    for f in [".claude/CLAUDE.md", ".codex/AGENTS.md", ".gemini/GEMINI.md"] {
        assert_eq!(fs::read_to_string(d.join(f)).unwrap(), "Prefer examples.");
    }
    let a = d.join(".agents/skills/demo");
    assert_eq!(
        a.canonicalize().unwrap(),
        d.join(".claude/skills/demo").canonicalize().unwrap()
    );
    assert_eq!(
        fs::read_to_string(a.join("assets/file.txt")).unwrap(),
        "nested"
    );
    let w = tempdir().unwrap();
    buddy(d)
        .args(["init", "--target"])
        .arg(w.path())
        .assert()
        .success();
    assert!(!w.path().join(".agents/skills/demo").is_symlink());
    write(d, ".agents/skills/demo/SKILL.md", "modified");
    buddy(d)
        .args(["init", "--check"])
        .assert()
        .failure()
        .stderr(contains("damaged snapshot"));
}
#[test]
fn conflict_preview_and_update_preserve_unowned_skills() {
    let t = tempdir().unwrap();
    let h = t.path();
    new(h);
    write(h, ".agents/skills/demo/SKILL.md", "a");
    write(h, ".claude/skills/demo/SKILL.md", "b");
    buddy(h)
        .arg("import")
        .assert()
        .success()
        .stderr(contains("conflict demo"));
    buddy(h).args(["capture", "--write"]).assert().failure();
    assert_eq!(
        fs::read_to_string(h.join(".agents/buddy/buddy.lock")).unwrap(),
        ""
    );
    buddy(h)
        .args(["capture", "--only", "--write", "--from"])
        .arg(h.join(".agents/skills"))
        .assert()
        .success();
    buddy(h).arg("init").assert().failure();
    assert_eq!(
        fs::read_to_string(h.join(".claude/skills/demo/SKILL.md")).unwrap(),
        "b"
    );
    buddy(h)
        .args(["update", "demo", "--write", "--from"])
        .arg(h.join(".claude/skills/demo"))
        .assert()
        .success();
    buddy(h)
        .args(["recall", "b"])
        .assert()
        .success()
        .stdout(contains("demo: b"));
}
#[test]
fn secrets_and_links_are_not_snapshotted() {
    let t = tempdir().unwrap();
    let h = t.path();
    new(h);
    write(h, ".agents/skills/demo/SKILL.md", "safe");
    write(h, ".agents/skills/demo/.env", "sensitive");
    write(h, ".agents/skills/link/SKILL.md", "safe");
    std::os::unix::fs::symlink(h, h.join(".agents/skills/link/external")).unwrap();
    buddy(h)
        .args(["import", "--write"])
        .assert()
        .failure()
        .stderr(contains("private file"))
        .stderr(contains("non-portable"));
    assert!(!h.join(".agents/buddy/store").exists());
}
#[test]
fn local_learning_requires_acceptance_and_remembers_rejection() {
    let t = tempdir().unwrap();
    let h = t.path();
    new(h);
    let ts = chrono::Local::now().to_rfc3339();
    let text=["Always show units.","Never hide errors."].iter().enumerate().map(|(i,msg)|format!(r#"{{"timestamp":"{ts}","type":"session_meta","payload":{{"session_id":"test{i}","cwd":"/test"}}}}
{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"user_message","message":"{msg}"}}}}"#)).collect::<Vec<_>>().join("\n");
    write(h, ".codex/sessions/2026/01/01/rollout-test.jsonl", &text);
    for _ in 0..2 {
        buddy(h)
            .arg("learn")
            .assert()
            .success()
            .stdout(contains("2 pending"));
    }
    assert!(!h.join(".agents/buddy/AGENTS.md").exists());
    let out = buddy(h).args(["learn", "review"]).output().unwrap();
    let s = String::from_utf8(out.stdout).unwrap();
    for (k, line) in s.lines().filter(|l| l.ends_with("preference")).enumerate() {
        buddy(h)
            .args([
                "learn",
                if k == 0 { "accept" } else { "reject" },
                line.split_whitespace().next().unwrap(),
            ])
            .assert()
            .success();
    }
    buddy(h)
        .arg("learn")
        .assert()
        .success()
        .stdout(contains("0 pending"));
    buddy(h).arg("init").assert().success();
    assert!(h.join(".codex/AGENTS.md").is_file());
    buddy(h)
        .args(["recall", "units", "--history"])
        .assert()
        .success()
        .stdout(contains("Always show units."));
}

#[test]
fn machine_paths_are_not_pinned_and_skill_filter_is_scoped() {
    let t = tempdir().unwrap();
    let h = t.path();
    new(h);
    write(h, ".agents/skills/other/SKILL.md", "other");
    buddy(h).args(["capture", "--write"]).assert().success();
    for path in [
        "/mnt/d/Example Vault/",
        "/Users/example/notes",
        "/home/user/notes",
        r"C:\Users\example\Notes",
    ] {
        write(
            h,
            ".agents/skills/demo/SKILL.md",
            &format!("Search `{path}`"),
        );
        buddy(h)
            .args(["capture", "--skill", "demo", "--write"])
            .assert()
            .failure()
            .stderr(contains("machine-specific path"))
            .stdout(predicates::prelude::PredicateBooleanExt::not(contains(
                "missing other",
            )));
    }
    write(
        h,
        ".agents/skills/demo/SKILL.md",
        r#"Search "$OBSIDIAN_VAULT" or "$HOME/notes""#,
    );
    buddy(h)
        .args(["capture", "--skill", "demo", "--write"])
        .assert()
        .success();
}

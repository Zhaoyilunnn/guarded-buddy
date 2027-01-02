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
        fs::read_to_string(p.join("buddy-lock.toml"))
            .unwrap()
            .contains("org/project")
    );
    for args in [
        vec!["init", "-q"],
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
        .stderr(contains("conflict or stale entry"));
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
    buddy(h).args(["import", "--write"]).assert().failure();
    assert_eq!(
        fs::read_to_string(h.join(".agents/buddy/buddy-lock.toml")).unwrap(),
        ""
    );
    buddy(h)
        .args(["import", "--only", "--write", "--from"])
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
            .args(["learn", "--offline"])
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
        .args(["learn", "--offline"])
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
    buddy(h).args(["import", "--write"]).assert().success();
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
            .args(["import", "--skill", "demo", "--write"])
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
        .args(["import", "--skill", "demo", "--write"])
        .assert()
        .success();
}

#[test]
fn shared_profile_round_trip_without_git() {
    let t = tempdir().unwrap();
    let a = t.path().join("a");
    let b = t.path().join("b");
    let parent = t.path().join("Cloud Folder");
    write(
        &a,
        ".config/buddy/config.toml",
        "# preserve this\n[wr]\ndays = 5\n",
    );
    buddy(&a)
        .env("PATH", "")
        .args(["init", "--new", "--path"])
        .arg(&parent)
        .assert()
        .success();
    let profile = parent.join("home");
    assert!(!profile.join(".git").exists());
    write(&a, ".agents/skills/demo/SKILL.md", "sample");
    buddy(&a).args(["import", "--write"]).assert().success();
    assert!(
        profile
            .join("lock-history")
            .read_dir()
            .unwrap()
            .next()
            .is_some()
    );
    buddy(&b)
        .env("PATH", "")
        .args(["init", "--path"])
        .arg(&parent)
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(b.join(".claude/skills/demo/SKILL.md")).unwrap(),
        "sample"
    );
    buddy(&b).args(["init", "--check"]).assert().success();
    buddy(&b)
        .args(["recall", "sample"])
        .assert()
        .success()
        .stdout(contains("demo: sample"));
    let cfg = |h: &Path| buddy::config::Config::load(&h.join(".config/buddy/config.toml")).unwrap();
    assert_eq!(cfg(&a).wr.days, Some(5));
    assert_eq!(cfg(&b).sync.path, Some(parent.join("history")));
    assert_ne!(cfg(&a).sync.device, cfg(&b).sync.device);
    fs::rename(&profile, parent.join("unmounted")).unwrap();
    buddy(&b).arg("init").assert().failure();
    assert!(!profile.exists());
}
#[test]
fn sibling_layout_preserves_existing_sync_settings() {
    let t = tempdir().unwrap();
    let h = t.path();
    let archive = h.join("buddy-history");
    fs::create_dir(&archive).unwrap();
    write(
        h,
        ".config/buddy/config.toml",
        &format!(
            "[sync]\npath = '{}/'\ndevice = 'laptop'\n",
            archive.display()
        ),
    );
    buddy(h)
        .args(["init", "--new", "--path"])
        .arg(h)
        .assert()
        .success();
    buddy(h).args(["init", "--path"]).arg(h).assert().success();
    assert!(h.join("buddy-home/buddy-lock.toml").exists());
    let cfg = buddy::config::Config::load(&h.join(".config/buddy/config.toml")).unwrap();
    assert_eq!(cfg.sync.device.as_deref(), Some("laptop"));
}

#[test]
fn github_skills_have_one_owner_and_restore_only_on_request() {
    use std::os::unix::fs::PermissionsExt;
    let src = tempdir().unwrap();
    let h = src.path();
    new(h);
    let lock = r#"{"skills":{"demo":{"sourceType":"github","source":"org/repo","ref":"abc123"}}}"#;
    write(h, ".agents/.skill-lock.json", lock);
    write(h, ".agents/skills/demo/SKILL.md", "original");
    std::os::unix::fs::symlink("../../.agents/skills/demo", {
        fs::create_dir_all(h.join(".claude/skills")).unwrap();
        h.join(".claude/skills/demo")
    })
    .unwrap();
    buddy(h).args(["sync", "--skills"]).assert().success();
    let p = h.join(".agents/buddy");
    let sources = fs::read_to_string(p.join("skills-cli.toml")).unwrap();
    assert!(sources.contains("org/repo#abc123"));
    assert!(
        !fs::read_to_string(p.join("buddy-lock.toml"))
            .unwrap()
            .contains("demo")
    );
    buddy(h)
        .args(["update", "demo", "--write"])
        .assert()
        .failure()
        .stderr(contains("npx skills"));
    let dst = tempdir().unwrap();
    let d = dst.path();
    new(d);
    write(d, ".agents/buddy/skills-cli.toml", &sources);
    write(
        d,
        "bin/npx",
        &format!(
            r#"#!/bin/sh
set -eu
echo "$@" >> "$HOME/calls"
mkdir -p "$HOME/.agents/skills/demo"
echo demo > "$HOME/.agents/skills/demo/SKILL.md"
echo '{lock}' > "$HOME/.agents/.skill-lock.json"
"#
        ),
    );
    fs::set_permissions(d.join("bin/npx"), fs::Permissions::from_mode(0o755)).unwrap();
    buddy(d)
        .arg("init")
        .assert()
        .success()
        .stdout(contains("--setup-skills"));
    buddy(d).args(["init", "--check"]).assert().failure();
    assert!(!d.join(".agents/skills/demo").exists());
    buddy(d)
        .args(["sync", "--skills", "--dry-run"])
        .assert()
        .success()
        .stdout(contains("Restore source demo"));
    assert!(!d.join("calls").exists());
    for args in [["sync", "--skills"], ["init", "--setup-skills"]] {
        buddy(d)
            .env("PATH", format!("{}/bin:/usr/bin:/bin", d.display()))
            .args(args)
            .assert()
            .success();
    }
    let calls = fs::read_to_string(d.join("calls")).unwrap();
    assert_eq!(calls.lines().count(), 1);
    assert!(calls.contains("skills add https://github.com/org/repo.git#abc123"));
    assert!(calls.contains("--skill demo"));
    buddy(d).args(["init", "--check"]).assert().success();
}

#[test]
fn npx_capture_only_records_installed_sources() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    new(h);
    write(
        h,
        ".agents/.skill-lock.json",
        r#"{"skills":{
        "one":{"sourceType":"well-known","sourceUrl":"https://example.org/.well-known/skills/one/SKILL.md"},
        "two":{"sourceType":"well-known","sourceBaseUrl":"https://example.org/"},
        "three":{"sourceType":"gitlab","sourceUrl":"https://gitlab.com/group/project.git","ref":"test"},
        "four":{"sourceType":"github","source":"org/repo"},
        "gone":{"sourceType":"github","source":"org/old"}
    }}"#,
    );
    for name in ["one", "two", "three", "four", "custom"] {
        write(h, &format!(".agents/skills/{name}/SKILL.md"), "demo");
    }
    let p = h.join(".agents/buddy");
    let path = p.join("skills-cli.toml");
    buddy(h)
        .args(["import", "--npx"])
        .assert()
        .success()
        .stdout(contains("4 installed"));
    assert!(!path.exists());
    buddy(h)
        .args(["import", "--npx", "--write"])
        .assert()
        .success();
    let manifest = fs::read_to_string(&path).unwrap();
    assert_eq!(manifest.matches("https://example.org").count(), 2);
    assert!(manifest.contains("https://gitlab.com/group/project.git#test"));
    assert!(manifest.contains("org/repo"));
    assert!(!manifest.contains("gone") && !manifest.contains("custom"));
    assert!(
        fs::read_to_string(p.join("buddy-lock.toml"))
            .unwrap()
            .is_empty()
    );
    buddy(h)
        .args(["import", "--npx", "--write"])
        .assert()
        .success()
        .stdout(contains("0 new"));
    buddy(h)
        .args(["import", "--npx", "--from", "."])
        .assert()
        .failure();
    buddy(h).args(["init", "--check"]).assert().success();
}

#[test]
fn legacy_learning_is_reviewable_and_editable_before_application() {
    let t = tempdir().unwrap();
    let h = t.path();
    new(h);
    write(
        h,
        ".local/state/buddy/learn.json",
        r#"{"processed":[],"proposals":{"legacy":{"text":"Always do that.","evidence":["example"]}}}"#,
    );
    buddy(h)
        .args(["learn", "review", "legacy"])
        .assert()
        .success()
        .stdout(contains("Legacy proposal"));
    buddy(h)
        .args(["learn", "accept", "legacy"])
        .assert()
        .failure();
    write(h, "action", "For reports, cite the test configuration.");
    buddy(h)
        .args(["learn", "edit", "legacy", "--trigger", "Reports", "--file"])
        .arg(h.join("action"))
        .assert()
        .success()
        .stdout(contains("+- For reports"));
    buddy(h)
        .args(["learn", "diff", "legacy"])
        .assert()
        .success()
        .stdout(contains("AGENTS.md"));
    buddy(h)
        .args(["learn", "accept", "legacy"])
        .assert()
        .success();
    let file = h.join(".agents/buddy/AGENTS.md");
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .contains("cite the test configuration")
    );
    buddy(h)
        .args(["learn", "rollback", "legacy"])
        .assert()
        .success();
    assert!(!file.exists());
    buddy(h)
        .args(["learn", "log"])
        .assert()
        .success()
        .stdout(contains("rolled back"));
}

#[test]
fn project_learning_filters_sessions_and_preserves_user_files() {
    let t = tempdir().unwrap();
    let h = t.path();
    let d = h.join("project");
    write(&d, "AGENTS.md", "# Notes\n");
    let ts = chrono::Local::now().to_rfc3339();
    for (i, dir) in [&d, &h.join("other")].iter().enumerate() {
        fs::create_dir_all(dir).unwrap();
        let text = format!(
            r#"{{"timestamp":"{ts}","type":"session_meta","payload":{{"session_id":"s{i}","cwd":"{}"}}}}
{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"user_message","message":"Always include sample {i}."}}}}
{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"user_message","message":"Check token sk-abcdefghijklmnopqrstuvwxyz"}}}}"#,
            dir.display()
        );
        write(
            h,
            &format!(".codex/sessions/2026/01/01/rollout-{i}.jsonl"),
            &text,
        );
    }
    buddy(h)
        .args(["learn", "--offline", "--project"])
        .arg(&d)
        .assert()
        .success()
        .stdout(contains("1 pending"));
    let out = buddy(h).args(["learn", "review"]).output().unwrap();
    let review = String::from_utf8(out.stdout).unwrap();
    assert!(review.contains("sample 0"));
    let id = review.split_whitespace().next().unwrap();
    buddy(h)
        .args(["learn", "evidence", id])
        .assert()
        .success()
        .stdout(contains("[REDACTED]"));
    buddy(h).args(["learn", "accept", id]).assert().success();
    assert!(!h.join(".agents/buddy/AGENTS.md").exists());
    buddy(h).args(["learn", "rollback", id]).assert().success();
    assert_eq!(
        fs::read_to_string(d.join("AGENTS.md")).unwrap(),
        "# Notes\n"
    );
}

fn learn_input(h: &Path) {
    let ts = chrono::Local::now().to_rfc3339();
    write(
        h,
        ".codex/sessions/2026/01/01/rollout-offline.jsonl",
        &format!(
            r#"{{"timestamp":"{ts}","type":"session_meta","payload":{{"session_id":"learn-test","cwd":"/test"}}}}
{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"user_message","message":"Always show the units in charts."}}}}"#
        ),
    );
}

fn fake_codex(h: &Path, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = h.join("bin");
    write(h, "bin/codex", &format!("#!/bin/sh\nset -eu\n{body}\n"));
    fs::set_permissions(bin.join("codex"), fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

#[test]
fn learn_codex_uses_schema_stdin_and_rebuilds_only_pending() {
    let t = tempdir().unwrap();
    let h = t.path();
    new(h);
    learn_input(h);
    let bin = fake_codex(
        h,
        r#"
echo "$@" >> "$HOME/calls"
test -s suggestions.schema.json
test "$PWD" != "$HOME"
input=$(while IFS= read -r line || [ -n "$line" ]; do printf "%s" "$line"; done)
case "$input" in *"Always show the units in charts."*) ;; *) exit 3;; esac
echo '{"suggestions":[{"indices":[0],"merge":null,"skill":null,"memory":false,"before":"","trigger":"Charts","text":"Label chart axes with units.","reason":"Avoid ambiguity."}]}'
"#,
    );
    let run = |args: &[&str]| {
        buddy(h).env("PATH", &bin).args(args).assert().success();
    };
    run(&["learn", "--offline"]);
    assert!(!h.join("calls").exists());
    run(&["learn", "--pending-only"]);
    let calls = fs::read_to_string(h.join("calls")).unwrap();
    for arg in [
        "exec",
        "--ephemeral",
        "--sandbox read-only",
        "--output-schema suggestions.schema.json",
        "--skip-git-repo-check",
        " -\n",
    ] {
        assert!(calls.contains(arg), "{calls}");
    }
    buddy(h)
        .args(["learn", "review"])
        .assert()
        .success()
        .stdout(contains("Label chart axes with units."))
        .stdout(contains("Trigger: Charts"));
    buddy(h)
        .args(["learn", "log"])
        .assert()
        .success()
        .stdout(contains("superseded"));
    assert!(!h.join(".agents/buddy/AGENTS.md").exists());
    run(&["learn"]);
    run(&["learn"]);
    assert_eq!(
        fs::read_to_string(h.join("calls")).unwrap().lines().count(),
        1
    );
}

#[test]
fn configured_cli_failure_preserves_pending_and_api_has_priority() {
    let t = tempdir().unwrap();
    let h = t.path();
    new(h);
    learn_input(h);
    write(
        h,
        ".config/buddy/config.toml",
        "[llm]\nbackend='cli'\ncli_cmd='my-model'\napi_key_env='BUDDY_NONEXISTENT_TEST_TOKEN'\n",
    );
    let bin = fake_codex(h, "echo 'invalid' > \"$HOME/ran\"; echo 'invalid'");
    fs::rename(bin.join("codex"), bin.join("my-model")).unwrap();
    buddy(h).args(["learn", "--offline"]).assert().success();
    let state = h.join(".local/state/buddy/learn.json");
    let before = fs::read(&state).unwrap();
    for flag in ["--api", "--pending-only"] {
        buddy(h)
            .args(["learn", "--offline", flag])
            .assert()
            .failure();
    }
    buddy(h)
        .env("PATH", &bin)
        .env_remove("BUDDY_NONEXISTENT_TEST_TOKEN")
        .args(["learn", "--api"])
        .assert()
        .failure()
        .stderr(contains("BUDDY_NONEXISTENT_TEST_TOKEN"));
    assert!(!h.join("ran").exists());
    buddy(h)
        .env("PATH", &bin)
        .args(["learn", "--pending-only"])
        .assert()
        .failure()
        .stderr(contains("invalid learning response"));
    assert!(h.join("ran").exists());
    assert_eq!(fs::read(&state).unwrap(), before);
}

#[test]
fn default_learning_uses_model_without_rule_prefix_and_checkpoints() {
    let t = tempdir().unwrap();
    let h = t.path();
    new(h);
    learn_input(h);
    let path = h.join(".codex/sessions/2026/01/01/rollout-offline.jsonl");
    fs::write(
        &path,
        fs::read_to_string(&path)
            .unwrap()
            .replace("Always show", "Show"),
    )
    .unwrap();
    let bin = fake_codex(
        h,
        "echo ran >> \"$HOME/calls\"; echo '{\"suggestions\":[]}'",
    );
    for _ in 0..2 {
        buddy(h)
            .env("PATH", &bin)
            .args(["learn", "--days", "7"])
            .assert()
            .success()
            .stderr(contains("via codex"))
            .stdout(contains("0 pending"));
    }
    assert_eq!(fs::read_to_string(h.join("calls")).unwrap(), "ran\n");
}

#[test]
fn duplicate_skills_check_aliases_copies_and_cli_owned_conflicts() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    new(h);
    write(
        h,
        ".agents/.skill-lock.json",
        r#"{"skills":{"demo":{"sourceType":"github","source":"org/demo"}}}"#,
    );
    write(h, ".agents/skills/demo/SKILL.md", "same");
    write(h, ".agents/skills/demo/scripts/run", "new");
    fs::create_dir_all(h.join(".claude/skills")).unwrap();
    std::os::unix::fs::symlink("../../.agents/skills/demo", h.join(".claude/skills/demo")).unwrap();
    buddy(h)
        .args(["import", "--npx", "--write"])
        .assert()
        .success();
    buddy(h)
        .args(["init", "--check"])
        .assert()
        .success()
        .stderr("");
    buddy(h)
        .arg("doctor")
        .assert()
        .success()
        .stdout(contains("PASS  Skill copies"));

    write(h, ".codex/skills/demo/SKILL.md", "same");
    write(h, ".codex/skills/demo/scripts/run", "new");
    write(h, ".codex/skills/demo/__pycache__/cache", "ignored");
    buddy(h)
        .arg("doctor")
        .assert()
        .success()
        .stdout(contains("WARN  Skill copies: identical copy demo"));
    buddy(h)
        .args(["init", "--check"])
        .assert()
        .success()
        .stderr(contains("identical copy demo"));

    write(h, ".codex/skills/demo/scripts/run", "old");
    buddy(h)
        .arg("doctor")
        .assert()
        .failure()
        .stdout(contains("FAIL  Skill copies: conflicting copies demo"))
        .stdout(contains(".agents/skills/demo"))
        .stdout(contains(".codex/skills/demo"));
    buddy(h)
        .args(["init", "--check"])
        .assert()
        .failure()
        .stderr(contains("conflicting copies demo"));
    buddy(h)
        .args(["import", "--only", "--from"])
        .arg(h.join(".codex/skills/demo"))
        .args(["--skill", "demo"])
        .assert()
        .success()
        .stderr(contains("conflicting copies demo"));
    buddy(h)
        .args(["import", "--npx"])
        .assert()
        .success()
        .stderr(contains("conflicting copies demo"));
    assert_eq!(
        fs::read_to_string(h.join(".codex/skills/demo/scripts/run")).unwrap(),
        "old"
    );
    assert!(
        fs::read_to_string(h.join(".agents/buddy/buddy-lock.toml"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn duplicate_skills_use_the_target_and_do_not_follow_nested_links() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    new(h);
    let target = tempdir().unwrap();
    let d = target.path();
    write(d, ".cursor/skills/local/SKILL.md", "same");
    write(d, ".gemini/config/skills/local/SKILL.md", "same");
    std::os::unix::fs::symlink(d, d.join(".cursor/skills/local/escape")).unwrap();
    buddy(h).args(["init", "--check"]).assert().success();
    buddy(h)
        .args(["init", "--check", "--target"])
        .arg(d)
        .assert()
        .failure()
        .stderr(contains("cannot compare copies local"));
    buddy(d)
        .arg("doctor")
        .assert()
        .failure()
        .stdout(contains("cannot compare copies local"));
}

#[test]
fn duplicate_skills_compare_locally_but_keep_snapshot_checks() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    new(h);
    let example = "Bearer sample-token-for-test";
    write(h, ".agents/skills/sample/SKILL.md", example);
    write(h, ".gemini/skills/sample/SKILL.md", example);
    let output = buddy(h)
        .arg("doctor")
        .assert()
        .success()
        .stdout(contains("identical copy sample"));
    assert!(!String::from_utf8_lossy(&output.get_output().stdout).contains(example));
    buddy(h)
        .args(["import", "--write"])
        .assert()
        .failure()
        .stderr(contains("possible secret detected"));
    assert!(!h.join(".agents/buddy/store").exists());
}

#[test]
fn sync_is_bidirectional_and_keeps_divergent_edits() {
    let temp = tempdir().unwrap();
    let shared = temp.path().join("cloud");
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    buddy(&a)
        .args(["init", "--new", "--path"])
        .arg(&shared)
        .assert()
        .success();
    let file = ".agents/skills/test/SKILL.md";
    write(&a, file, "v1");
    write(&a, ".codex/memories/demo.md", "private");
    buddy(&a)
        .args(["sync", "--dry-run"])
        .assert()
        .success()
        .stdout(contains("Record test"))
        .stdout(contains("created=1"));
    assert!(!shared.join("history/devices").exists());
    assert!(!shared.join("home/store").exists());
    assert!(!a.join(".local/state/buddy").exists());
    buddy(&a).args(["sync", "--history"]).assert().success();
    assert!(!shared.join("home/store").exists());
    buddy(&a).arg("sync").assert().success();
    buddy(&b)
        .args(["init", "--path"])
        .arg(&shared)
        .assert()
        .success();
    assert_eq!(fs::read_to_string(b.join(file)).unwrap(), "v1");
    assert!(!b.join(".codex/memories/demo.md").exists());
    write(&b, ".claude/skills/test/SKILL.md", "v2");
    buddy(&b).args(["sync", "--skills"]).assert().success();
    assert_eq!(fs::read_to_string(a.join(file)).unwrap(), "v1");
    buddy(&a).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(a.join(file)).unwrap(), "v2");
    buddy(&a)
        .arg("sync")
        .assert()
        .success()
        .stdout(contains("Skills: 0 changed"));
    fs::remove_dir_all(a.join(".agents/skills/test")).unwrap();
    buddy(&a).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(a.join(file)).unwrap(), "v2");
    write(&a, file, "A");
    write(&b, file, "B");
    buddy(&a).arg("sync").assert().success();
    let lock = shared.join("home/buddy-lock.toml");
    let before = fs::read(&lock).unwrap();
    buddy(&b)
        .arg("sync")
        .assert()
        .failure()
        .stderr(contains("conflict"));
    assert_eq!(fs::read(&lock).unwrap(), before);
    assert_eq!(fs::read_to_string(b.join(file)).unwrap(), "B");
    buddy(&a).args(["init", "--check"]).assert().success();
}

#[test]
fn sync_protects_unreviewed_and_machine_local_skills() {
    let t = tempdir().unwrap();
    let h = t.path();
    new(h);
    write(
        h,
        ".agents/.skill-lock.json",
        r#"{"skills":{"local":{"sourceType":"local"},"external":{"sourceType":"github","source":"org/tool"}}}"#,
    );
    for name in ["local", "external", "private", "ordinary"] {
        write(h, &format!(".agents/skills/{name}/SKILL.md"), "test");
    }
    write(h, ".agents/skills/private/.env", "private");
    buddy(h)
        .args(["sync", "--skills"])
        .assert()
        .success()
        .stderr(contains("Skipped private"));
    let pins = fs::read_to_string(h.join(".agents/buddy/buddy-lock.toml")).unwrap();
    assert!(pins.contains("[ordinary]"));
    for name in ["local", "external", "private"] {
        assert!(!pins.contains(&format!("[{name}]")));
    }
    assert!(
        fs::read_to_string(h.join(".agents/buddy/skills-cli.toml"))
            .unwrap()
            .contains("org/tool")
    );
    write(h, ".agents/skills/ordinary/SKILL.md", "edited");
    fs::create_dir(h.join(".agents/buddy/.buddy-writing")).unwrap();
    buddy(h)
        .arg("sync")
        .assert()
        .failure()
        .stderr(contains("profile write in progress"));
    assert_eq!(
        fs::read_to_string(h.join(".agents/buddy/buddy-lock.toml")).unwrap(),
        pins
    );
}

#[test]
fn sync_migrates_store_links_without_editing_old_objects() {
    let t = tempdir().unwrap();
    let h = t.path();
    new(h);
    write(h, "checkout/demo/SKILL.md", "before");
    buddy(h)
        .args(["import", "--only", "--from"])
        .arg(h.join("checkout/demo"))
        .arg("--write")
        .assert()
        .success();
    let obj = fs::read_dir(h.join(".agents/buddy/store"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    for root in [".agents/skills", ".claude/skills"] {
        fs::create_dir_all(h.join(root)).unwrap();
        std::os::unix::fs::symlink(&obj, h.join(root).join("demo")).unwrap();
    }
    buddy(h).arg("sync").assert().success();
    write(h, ".claude/skills/demo/SKILL.md", "after");
    assert_eq!(fs::read_to_string(obj.join("SKILL.md")).unwrap(), "before");
    buddy(h).arg("sync").assert().success();
    buddy(h).args(["init", "--check"]).assert().success();
}

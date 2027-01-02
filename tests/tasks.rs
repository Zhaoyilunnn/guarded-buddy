#![cfg(unix)]
use assert_cmd::Command;
use predicates::str::contains;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};
use tempfile::tempdir;

fn run(h: &Path) -> Command {
    let mut c = Command::new(assert_cmd::cargo::cargo_bin!("buddy"));
    c.env("HOME", h)
        .env_remove("BUDDY_REPO")
        .env("PATH", h.join("bin"));
    c
}
fn write(h: &Path, rel: &str, data: &str) {
    let p = h.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, data).unwrap();
}
const REG: &str = ".config/buddy/tasks/sample.toml";
const SCRIPT: &str = ".local/share/sample/send";
const RECEIPT: &str = ".local/share/sample/2027-01-01.sent";
const UNIT: &str = ".config/systemd/user/sample.service";
const TIMER: &str = ".config/systemd/user/sample.timer";
const ENABLED: &str = ".config/systemd/user/timers.target.wants/sample.timer";
fn enroll(a: &Path, cloud: &Path) {
    fs::create_dir_all(a).unwrap();
    run(a)
        .args(["init", "--new", "--path"])
        .arg(cloud)
        .assert()
        .success();
    write(
        a,
        REG,
        r#"timers=["sample"]
files=["send"]
dropins=["sample.service.d/local.conf"]
commands=["tool"]
records=[".sent",".log"]
"#,
    );
    write(a, SCRIPT, "#!/bin/sh\nexit 1");
    fs::set_permissions(a.join(SCRIPT), fs::Permissions::from_mode(0o700)).unwrap();
    write(a, RECEIPT, "receipt");
    write(
        a,
        ".local/share/sample/2027-01-01.log",
        "private prompt\nERROR: network timeout",
    );
    write(
        a,
        ".local/share/sample/2027-01-01.history",
        "private group messages",
    );
    write(
        a,
        ".local/share/sample/credentials.json",
        "private credentials",
    );
    write(a, TIMER, "[Timer]\nOnCalendar=weekly");
    write(
        a,
        UNIT,
        &format!("{} {}/history", a.display(), cloud.display()),
    );
    write(
        a,
        ".config/systemd/user/sample.service.d/local.conf",
        "[Service]",
    );
    write(
        a,
        "bin/systemctl",
        "#!/bin/sh\n[ \"$2\" = show ] || exit 2\necho ActiveState=active",
    );
    fs::set_permissions(a.join("bin/systemctl"), fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn init_restores_portable_standby_and_sync_preserves_local_edits() {
    let t = tempdir().unwrap();
    let a = t.path().join("first");
    let b = t.path().join("second");
    let cloud = t.path().join("cloud");
    enroll(&a, &cloud);
    for args in [
        ["sync", "--dry-run"],
        ["sync", "--history"],
        ["sync", "--skills"],
    ] {
        run(&a).args(args).assert().success();
        assert!(!cloud.join("home/tasks").exists());
    }
    run(&a)
        .arg("sync")
        .assert()
        .success()
        .stdout(contains("1 tracked, 1 changed"));
    run(&a)
        .arg("sync")
        .assert()
        .success()
        .stdout(contains("1 tracked, 0 changed"));
    let text = fs::read_to_string(cloud.join("home/tasks/sample.json")).unwrap();
    assert!(!text.contains("private"));
    assert!(!text.contains(a.to_str().unwrap()));
    assert!(text.contains("network timeout"));
    assert!(text.contains("ActiveState=active"));
    let replica = t.path().join("replica");
    fs::rename(&cloud, &replica).unwrap();
    fs::create_dir_all(&b).unwrap();
    run(&b)
        .args(["init", "--path"])
        .arg(&replica)
        .assert()
        .success()
        .stdout(contains("standby"))
        .stdout(contains("Missing command: tool"));
    assert_eq!(
        fs::read_to_string(b.join(UNIT)).unwrap(),
        format!("{} {}/history", b.display(), replica.display())
    );
    assert_eq!(fs::read_to_string(b.join(RECEIPT)).unwrap(), "receipt");
    assert_eq!(
        fs::metadata(b.join(SCRIPT)).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(b.join(TIMER).exists());
    assert!(!b.join(ENABLED).is_symlink());
    assert!(!b.join(REG).exists());
    run(&b).args(["init", "--check"]).assert().success();
    run(&b)
        .arg("tasks")
        .assert()
        .success()
        .stdout(contains("Last receipt"))
        .stdout(contains("[saved]"));
    fs::rename(&replica, &cloud).unwrap();
    write(&a, SCRIPT, "new");
    run(&a).arg("sync").assert().success();
    fs::rename(&cloud, &replica).unwrap();
    run(&b).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(b.join(SCRIPT)).unwrap(), "new");
    write(&b, SCRIPT, "local changes");
    run(&b)
        .arg("sync")
        .assert()
        .failure()
        .stderr(contains("conflict"));
    assert_eq!(fs::read_to_string(b.join(SCRIPT)).unwrap(), "local changes");
    run(&b).args(["init", "--check"]).assert().failure();
}

#[test]
fn reject_unsafe_paths_secrets_and_changed_receipts() {
    let t = tempdir().unwrap();
    let h = t.path().join("a");
    let cloud = t.path().join("cloud");
    enroll(&h, &cloud);
    run(&h).arg("sync").assert().success();
    let bundle = cloud.join("home/tasks/sample.json");
    let original = fs::read(&bundle).unwrap();
    write(&h, RECEIPT, "wrong");
    run(&h)
        .arg("sync")
        .assert()
        .failure()
        .stderr(contains("changed delivery receipt"));
    write(&h, RECEIPT, "receipt");
    write(&h, SCRIPT, "api_key=abcdefghijklmnopqrst");
    run(&h)
        .arg("sync")
        .assert()
        .failure()
        .stderr(contains("possible secret"));
    fs::remove_file(h.join(SCRIPT)).unwrap();
    symlink(h.join(UNIT), h.join(SCRIPT)).unwrap();
    run(&h)
        .arg("sync")
        .assert()
        .failure()
        .stderr(contains("linked task path"));
    write(&h, REG, "timers=['sample']\nfiles=['../../.ssh/id_rsa']");
    run(&h)
        .arg("sync")
        .assert()
        .failure()
        .stderr(contains("invalid task filename"));
    assert_eq!(fs::read(&bundle).unwrap(), original);
}

#[test]
fn standby_never_replaces_an_enabled_task_or_writes_outside_allowed_roots() {
    let t = tempdir().unwrap();
    let h = t.path().join("a");
    let b = t.path().join("b");
    let cloud = t.path().join("cloud");
    enroll(&h, &cloud);
    run(&h).arg("sync").assert().success();
    write(&b, ENABLED, "preexisting");
    run(&b)
        .args(["init", "--path"])
        .arg(&cloud)
        .assert()
        .failure()
        .stderr(contains("standby timer enabled"));
    assert!(!b.join(SCRIPT).exists());
    let file = cloud.join("home/tasks/sample.json");
    let mut bundle: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    bundle["files"][".ssh/authorized_keys"] = bundle["files"][SCRIPT].clone();
    fs::write(&file, serde_json::to_vec(&bundle).unwrap()).unwrap();
    run(&b)
        .arg("init")
        .assert()
        .failure()
        .stderr(contains("unexpected task file"));
    assert!(!b.join(".ssh/authorized_keys").exists());
}

#[test]
fn handoff_requires_a_stopped_owner_and_leaves_timers_disabled() {
    let t = tempdir().unwrap();
    let a = t.path().join("a");
    let b = t.path().join("b");
    let cloud = t.path().join("cloud");
    enroll(&a, &cloud);
    fs::create_dir_all(&b).unwrap();
    run(&a).arg("sync").assert().success();
    run(&b)
        .args(["init", "--path"])
        .arg(&cloud)
        .assert()
        .success();
    run(&b)
        .args(["tasks", "--take-over", "sample"])
        .assert()
        .failure()
        .stderr(contains("stop and disable"));
    assert!(!b.join(REG).exists());
    write(
        &a,
        "bin/systemctl",
        "#!/bin/sh\necho ActiveState=inactive\necho UnitFileState=disabled\n",
    );
    run(&a).arg("sync").assert().success();
    run(&b)
        .args(["tasks", "--take-over", "sample"])
        .assert()
        .success();
    assert!(b.join(REG).is_file());
    assert!(!b.join(ENABLED).is_symlink());
    run(&b).arg("sync").assert().success();
    run(&a)
        .arg("sync")
        .assert()
        .failure()
        .stderr(contains("another device owns"));
}

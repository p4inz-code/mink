//! `mink new`: a starter folder that builds and runs straight away, refuses bad names and never writes into a folder
//! that already has files.

use std::fs;
use std::process::Command;

#[test]
fn a_new_project_runs_and_a_second_new_is_refused() {
    let dir = std::env::temp_dir().join(format!("mink_new_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mink = |args: &[&str], cwd: &std::path::Path| Command::new(env!("CARGO_BIN_EXE_mink")).current_dir(cwd).args(args).output().unwrap();

    let made = mink(&["new", "hello"], &dir);
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    for file in ["mink.toml", "main.mink", "README.md"] {
        assert!(dir.join("hello").join(file).is_file(), "{file}");
    }
    assert!(fs::read_to_string(dir.join("hello/README.md")).unwrap().contains("mink explain"));
    let run = mink(&["run", "main.mink"], &dir.join("hello"));
    assert!(run.status.success(), "{}{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
    assert!(String::from_utf8_lossy(&run.stdout).contains("Hello from MINK!"));

    let again = mink(&["new", "hello"], &dir);
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("already exists"));
    let bad = mink(&["new", "Bad Name"], &dir);
    assert!(!bad.status.success());
    assert!(!dir.join("Bad Name").exists());
    assert!(!mink(&["new"], &dir).status.success());
    let _ = fs::remove_dir_all(&dir);
}

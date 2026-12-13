//! `mink build --debug` writes a program database a Windows debugger can use: the test is a debugger that
//! reads it with dbghelp, sets breakpoints on source lines and watches the program reach them in order.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;

const PROGRAM: &str = "fn square(n: Int) -> Int {
    let r = n * n;
    return r;
}

fn main() -> Int {
    let mut total = 0;
    for i in 1..4 {
        total = total + square(i);
    }
    rt_print_int(total);
    return 0;
}
";

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mink-debug-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    dir
}

fn build(source: &Path, debug: bool) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mink"));
    command.arg("build").arg(source);
    if debug {
        command.arg("--debug");
    }
    let out = command.output().expect("mink runs");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn a_debugger_stops_on_source_lines_in_the_order_they_run() {
    let dir = folder("session");
    let source = dir.join("main.mink");
    std::fs::write(&source, PROGRAM).unwrap();
    build(&source, true);
    assert!(dir.join("main.pdb").is_file(), "no database was written");

    let out = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/debug_session.ps1"))
        .arg("-Exe")
        .arg(dir.join("main.exe"))
        .arg("-Source")
        .arg(&source)
        .args(["-Lines", "2,9,11"])
        .env_remove("NoDefaultCurrentDirectoryInExePath")
        .output()
        .expect("powershell runs");
    let text = String::from_utf8_lossy(&out.stdout).replace('\r', "");
    // The program's own output shares the console, so keep what the debugger wrote.
    let session: Vec<&str> = text.lines().filter(|l| l.starts_with("line ") || l.starts_with("exit ")).collect();
    assert_eq!(
        session,
        ["line 9", "line 2", "line 9", "line 2", "line 9", "line 2", "line 11", "exit 0"],
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn without_debug_nothing_changes_and_with_it_the_same_source_gives_the_same_files() {
    let dir = folder("same");
    let source = dir.join("main.mink");
    std::fs::write(&source, PROGRAM).unwrap();
    build(&source, false);
    assert!(!dir.join("main.pdb").exists(), "a database appeared without --debug");
    let plain = std::fs::read(dir.join("main.exe")).unwrap();

    build(&source, true);
    let first = (std::fs::read(dir.join("main.exe")).unwrap(), std::fs::read(dir.join("main.pdb")).unwrap());
    build(&source, true);
    let second = (std::fs::read(dir.join("main.exe")).unwrap(), std::fs::read(dir.join("main.pdb")).unwrap());
    assert!(first == second, "a debug build is not reproducible");
    assert!(first.0 != plain, "the debug program does not name its database");

    let run = Command::new(dir.join("main.exe")).output().expect("the program runs");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "14");
    let _ = std::fs::remove_dir_all(dir);
}

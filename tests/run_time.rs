//! `mink run --time` prints how long compiling and running took, on stderr, and leaves the program's own output and
//! exit code alone.

use std::fs;
use std::process::Command;

#[test]
fn run_time_reports_compile_and_run_on_stderr_and_keeps_the_exit_code() {
    let dir = std::env::temp_dir().join(format!("mink_run_time_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("main.mink");
    fs::write(&source, "fn main() -> Int {\n    rt_print_str(\"hello\");\n    return 3;\n}\n").unwrap();
    let plain = Command::new(env!("CARGO_BIN_EXE_mink")).arg("run").arg(&source).output().unwrap();
    assert_eq!(plain.status.code(), Some(3));
    assert!(!String::from_utf8_lossy(&plain.stderr).contains("mink: time"));
    let timed = Command::new(env!("CARGO_BIN_EXE_mink")).args(["run", "--time"]).arg(&source).output().unwrap();
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(timed.status.code(), Some(3), "the program's exit code is forwarded");
    assert!(String::from_utf8_lossy(&timed.stdout).contains("hello"));
    let err = String::from_utf8_lossy(&timed.stderr).into_owned();
    assert!(err.contains("mink: time: compile ") && err.contains(" ms, run ") && err.contains(", total "), "{err}");
}

//! `mod cli`: reading the command line (MINK 1.1). Builds `examples/cli_args` and runs it with arguments.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;

// The tests share one built program, so they take turns.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn build_and_run(args: &[&str]) -> (i32, String) {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let built = Command::new(env!("CARGO_BIN_EXE_mink"))
        .current_dir(&root)
        .args(["build", "examples/cli_args/main.mink"])
        .output()
        .unwrap();
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let out = Command::new(root.join("examples").join("cli_args").join("main.exe")).args(args).output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"))
}

#[test]
fn flags_options_and_positional_arguments_are_read_from_the_command_line() {
    let (code, out) = build_and_run(&["--verbose", "--out=a.txt", "input.txt", "--level", "3", "other.txt"]);
    assert_eq!(code, 0, "no leak: {out}");
    assert_eq!(out, "6\nverbose\na.txt\n3\n3\ninput.txt\n0\n");
}

#[test]
fn missing_options_fall_back_and_there_is_nothing_to_find_with_no_arguments() {
    let (code, out) = build_and_run(&[]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out, "0\ndefault.txt\n1\n0\n\n0\n");
}

#[test]
fn an_option_with_no_value_after_it_uses_the_fallback() {
    let (code, out) = build_and_run(&["--out"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out, "1\ndefault.txt\n1\n0\n\n0\n");
}

#[test]
fn the_equals_form_can_hold_an_empty_value_and_a_value_with_equals_signs() {
    let (code, out) = build_and_run(&["--out=", "--level=a=b"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out, "2\n\na=b\n0\n\n0\n");
}

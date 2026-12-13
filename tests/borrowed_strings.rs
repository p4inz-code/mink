//! A borrowed string (`&Str`) can be given to a runtime intrinsic that takes a `Str` (MINK 1.1). Before, the helper
//! had to be handed a copy and free it, or write `*s` at every use.

use std::process::Command;

fn run(label: &str, source: &str) -> (i32, String) {
    let dir = std::env::temp_dir().join(format!("mink_borrow_{label}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prog.mink");
    std::fs::write(&path, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mink")).arg("run").arg(&path).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (
        out.status.code().unwrap_or(-1),
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)),
    )
}

#[test]
fn a_borrowing_helper_reads_a_string_without_a_copy_or_a_free() {
    let (code, out) = run(
        "reads",
        r#"
fn length(s: &Str) -> Int {
    return rt_str_len(s);
}

fn count_byte(s: &Str, wanted: Int) -> Int {
    let mut n = 0;
    let mut i = 0;
    while i < rt_str_len(s) {
        if rt_str_byte(s, i) == wanted {
            n = n + 1;
        }
        i = i + 1;
    }
    return n;
}

fn same(a: &Str, b: &Str) -> Bool {
    return rt_str_eq(a, b);
}

fn main() -> Int {
    let text = rt_str_concat("banana", "!");
    let other = rt_str_concat("banana", "!");
    rt_print_int(length(&text));
    rt_print_int(count_byte(&text, 97));
    rt_print_int(count_byte(&text, 97));
    if same(&text, &other) {
        rt_print_str("same");
    }
    rt_print_int(length(&text));
    rt_str_free(text);
    rt_str_free(other);
    return 0;
}
"#,
    );
    assert_eq!(code, 0, "no leak, no move error: {out}");
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    assert_eq!(lines, vec!["7", "3", "3", "same", "7"], "{out}");
}

#[test]
fn a_user_function_that_takes_a_string_by_value_still_does_not_accept_a_borrow() {
    let (code, out) = run(
        "still_moves",
        r#"
fn take(s: Str) -> Int {
    let n = rt_str_len(s);
    rt_str_free(s);
    return n;
}

fn main() -> Int {
    let text = rt_str_concat("a", "b");
    let r = &text;
    rt_print_int(take(r));
    rt_str_free(text);
    return 0;
}
"#,
    );
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("E-T01"), "a borrow is still not a value for a user function: {out}");
}

#[test]
fn the_explicit_dereference_still_works() {
    let (code, out) = run(
        "explicit",
        r#"
fn length(s: &Str) -> Int {
    return rt_str_len(*s);
}

fn main() -> Int {
    let text = rt_str_concat("four", "");
    rt_print_int(length(&text));
    rt_str_free(text);
    return 0;
}
"#,
    );
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.trim(), "4");
}

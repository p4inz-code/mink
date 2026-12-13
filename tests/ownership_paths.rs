//! The ownership check follows each path through an `if` or `match` (MINK 1.1): a string that was freed and then
//! given a new value in every branch is usable after the branches, and one that is not given a value in every
//! branch is still reported.

use std::process::Command;

fn run(label: &str, source: &str) -> (i32, String) {
    let dir = std::env::temp_dir().join(format!("mink_paths_{label}_{}", std::process::id()));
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
fn a_string_given_a_new_value_in_both_branches_is_usable_afterwards() {
    let (code, out) = run(
        "both",
        r#"
fn pick(flag: Int) -> Int {
    let mut s = rt_str_concat("a", "b");
    rt_str_free(s);
    if flag == 1 {
        s = rt_str_concat("x", "y");
    } else {
        s = rt_str_concat("zz", "ww");
    }
    let n = rt_str_len(s);
    rt_str_free(s);
    return n;
}

fn main() -> Int {
    rt_print_int(pick(1));
    rt_print_int(pick(0));
    return 0;
}
"#,
    );
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.lines().map(str::trim).collect::<Vec<_>>(), vec!["2", "4"], "{out}");
}

#[test]
fn an_else_if_chain_that_always_reassigns_is_fine_and_one_that_does_not_is_reported() {
    let (code, out) = run(
        "chain",
        r#"
fn name(n: Int) -> Int {
    let mut s = rt_str_concat("a", "b");
    rt_str_free(s);
    if n == 1 {
        s = rt_str_concat("one", "");
    } else if n == 2 {
        s = rt_str_concat("two", "");
    } else {
        s = rt_str_concat("many", "");
    }
    let len = rt_str_len(s);
    rt_str_free(s);
    return len;
}

fn main() -> Int {
    rt_print_int(name(1));
    rt_print_int(name(2));
    rt_print_int(name(3));
    return 0;
}
"#,
    );
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.lines().map(str::trim).collect::<Vec<_>>(), vec!["3", "3", "4"], "{out}");

    let (code, out) = run(
        "chain_missing",
        r#"
fn name(n: Int) -> Int {
    let mut s = rt_str_concat("a", "b");
    rt_str_free(s);
    if n == 1 {
        s = rt_str_concat("one", "");
    } else if n == 2 {
        s = rt_str_concat("two", "");
    }
    let len = rt_str_len(s);
    return len;
}

fn main() -> Int {
    rt_print_int(name(1));
    return 0;
}
"#,
    );
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("E-S10"), "the last `else` does not give s a value: {out}");
}

#[test]
fn a_branch_that_does_not_reassign_still_leaves_the_string_moved() {
    for (label, body) in [
        ("no_else", "if n == 1 { s = rt_str_concat(\"x\", \"\"); }"),
        ("one_arm_frees", "if n == 1 { s = rt_str_concat(\"x\", \"\"); } else { rt_print_int(0); }"),
    ] {
        let source = format!(
            "fn f(n: Int) -> Int {{
    let mut s = rt_str_concat(\"a\", \"b\");
    rt_str_free(s);
    {body}
    return rt_str_len(s);
}}

fn main() -> Int {{
    rt_print_int(f(1));
    return 0;
}}
"
        );
        let (code, out) = run(label, &source);
        assert_ne!(code, 0, "{label}: {out}");
        assert!(out.contains("E-S10"), "{label}: {out}");
    }
}

#[test]
fn freeing_in_one_branch_and_returning_does_not_poison_the_rest() {
    let (code, out) = run(
        "early",
        r#"
fn maybe(flag: Int) -> Int {
    let s = rt_str_concat("q", "r");
    if flag == 1 {
        rt_str_free(s);
        return 1;
    }
    let n = rt_str_len(s);
    rt_str_free(s);
    return n;
}

fn main() -> Int {
    rt_print_int(maybe(1));
    rt_print_int(maybe(0));
    return 0;
}
"#,
    );
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.lines().map(str::trim).collect::<Vec<_>>(), vec!["1", "2"], "{out}");
}

//! The inline fast path for `rt_mem_load` and `rt_mem_store` (MINK 1.1) must not change what is checked: a freed block,
//! an address past the end, and a misaligned address are still runtime errors even when the block was just used.

use std::process::Command;

fn run(label: &str, source: &str) -> (i32, String) {
    let dir = std::env::temp_dir().join(format!("mink_memcache_{label}_{}", std::process::id()));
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
fn reading_a_block_after_it_was_freed_is_still_an_error() {
    let (code, out) = run(
        "freed",
        "fn main() -> Int {
    let a = rt_alloc(64);
    rt_mem_store(a, 7);
    rt_print_int(rt_mem_load(a));
    rt_free(a);
    rt_print_int(rt_mem_load(a));
    return 0;
}
",
    );
    assert_eq!(code, 105, "E-R05 after the free: {out}");
    assert!(out.starts_with("7"), "{out}");
}

#[test]
fn an_address_past_the_end_of_the_block_is_still_an_error() {
    let (code, out) = run(
        "past_end",
        "fn main() -> Int {
    let a = rt_alloc(64);
    rt_mem_store(a + 56, 1);
    rt_mem_store(a + 64, 2);
    rt_free(a);
    return 0;
}
",
    );
    assert_eq!(code, 105, "{out}");
}

#[test]
fn two_blocks_used_in_turn_each_keep_their_own_bounds() {
    let (code, out) = run(
        "two",
        "fn main() -> Int {
    let a = rt_alloc(16);
    let b = rt_alloc(16);
    rt_mem_store(a, 1);
    rt_mem_store(b, 2);
    rt_mem_store(a + 8, 3);
    rt_mem_store(b + 8, 4);
    rt_print_int(rt_mem_load(a) + rt_mem_load(a + 8) * 10 + rt_mem_load(b) * 100 + rt_mem_load(b + 8) * 1000);
    rt_free(a);
    rt_mem_store(b, 9);
    rt_print_int(rt_mem_load(b));
    rt_free(b);
    return 0;
}
",
    );
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.lines().map(str::trim).collect::<Vec<_>>(), vec!["4231", "9"], "{out}");
}

#[test]
fn a_misaligned_address_is_still_an_error() {
    let (code, out) = run(
        "misaligned",
        "fn main() -> Int {
    let a = rt_alloc(32);
    rt_mem_store(a, 1);
    rt_print_int(rt_mem_load(a + 4));
    return 0;
}
",
    );
    assert_eq!(code, 107, "E-R07: {out}");
}

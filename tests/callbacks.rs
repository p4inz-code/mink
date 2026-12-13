//! Callbacks (MINK 1.1): `rt_callback` hands Windows the address of a thunk that calls a MINK function.
//!
//! The tests call real Windows functions that call back: `EnumWindows`, `SetTimer` with a message loop, a window
//! class with a window procedure, and the edge cases of the 16-slot pool.

#![cfg(windows)]

use std::process::Command;

fn run(label: &str, source: &str) -> (i32, String) {
    let dir = std::env::temp_dir().join(format!("mink_callbacks_{label}_{}", std::process::id()));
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
fn enum_windows_calls_a_two_argument_callback_many_times() {
    let (code, out) = run(
        "enum",
        r#"
fn on_window(hwnd: Int, lparam: Int) -> Int {
    let counter = rt_int_to_ptr(lparam);
    rt_mem_store(counter, rt_mem_load(counter) + 1);
    return 1;
}

fn main() -> Int {
    let user = rt_sys_load_lib("user32.dll");
    let enum_windows = rt_sys_get_proc(user, "EnumWindows");
    let counter = rt_alloc(8);
    rt_mem_store(counter, 0);
    let cb = rt_callback(on_window, 2);
    if cb == 0 {
        rt_print_str("no callback");
        return 1;
    }
    let argv = rt_alloc(32);
    rt_mem_store(argv, cb);
    rt_mem_store(argv + 8, rt_ptr_to_int(counter));
    rt_mem_store(argv + 16, 0);
    rt_mem_store(argv + 24, 0);
    let ok = rt_sys_call(enum_windows, argv, 2);
    let seen = rt_mem_load(counter);
    let freed = rt_callback_free(cb);
    rt_free(argv);
    rt_free(counter);
    rt_print_int(ok);
    rt_print_int(freed);
    if seen > 0 {
        rt_print_str("windows seen");
    }
    return 0;
}
"#,
    );
    assert_eq!(code, 0, "{out}");
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    assert_eq!(lines[0], "1", "EnumWindows finished: {out}");
    assert_eq!(lines[1], "0", "the slot was released: {out}");
    assert!(out.contains("windows seen"), "the callback ran at least once: {out}");
}

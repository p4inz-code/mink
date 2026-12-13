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

#[test]
fn set_timer_calls_a_four_argument_callback_from_the_message_loop() {
    let (code, out) = run(
        "timer",
        r#"
fn on_timer(hwnd: Int, msg: Int, id: Int, time: Int) -> Int {
    let cell = rt_int_to_ptr(rt_thread_local_get());
    let n = rt_mem_load(cell) + 1;
    rt_mem_store(cell, n);
    if n >= 3 {
        let argv = rt_int_to_ptr(rt_mem_load(cell + 8));
        rt_mem_store(argv, 0);
        rt_sys_call(rt_mem_load(cell + 16), argv, 1);
    }
    return 0;
}

fn main() -> Int {
    let user = rt_sys_load_lib("user32.dll");
    let set_timer = rt_sys_get_proc(user, "SetTimer");
    let kill_timer = rt_sys_get_proc(user, "KillTimer");
    let get_message = rt_sys_get_proc(user, "GetMessageA");
    let dispatch = rt_sys_get_proc(user, "DispatchMessageA");
    let post_quit = rt_sys_get_proc(user, "PostQuitMessage");
    let cell = rt_alloc(32);
    let argv = rt_alloc(32);
    let msg = rt_alloc(64);
    rt_mem_store(cell, 0);
    rt_mem_store(cell + 8, rt_ptr_to_int(argv));
    rt_mem_store(cell + 16, post_quit);
    rt_thread_local_set(rt_ptr_to_int(cell));
    let cb = rt_callback(on_timer, 4);
    rt_mem_store(argv, 0);
    rt_mem_store(argv + 8, 0);
    rt_mem_store(argv + 16, 10);
    rt_mem_store(argv + 24, cb);
    let id = rt_sys_call(set_timer, argv, 4);
    let mut running = 1;
    let mut spins = 0;
    while running == 1 {
        rt_mem_store(argv, rt_ptr_to_int(msg));
        rt_mem_store(argv + 8, 0);
        rt_mem_store(argv + 16, 0);
        rt_mem_store(argv + 24, 0);
        let got = rt_sys_call(get_message, argv, 4);
        if got <= 0 {
            running = 0;
        } else {
            rt_mem_store(argv, rt_ptr_to_int(msg));
            rt_sys_call(dispatch, argv, 1);
        }
        spins = spins + 1;
        if spins > 200 {
            running = 0;
        }
    }
    rt_mem_store(argv, 0);
    rt_mem_store(argv + 8, id);
    rt_sys_call(kill_timer, argv, 2);
    rt_print_int(rt_mem_load(cell));
    rt_callback_free(cb);
    rt_free(argv);
    rt_free(msg);
    rt_free(cell);
    return 0;
}
"#,
    );
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.lines().next().map(str::trim), Some("3"), "the timer callback ran three times: {out}");
}

#[test]
fn a_window_procedure_receives_four_arguments_and_returns_a_value() {
    let (code, out) = run(
        "wndproc",
        r#"
fn wnd_proc(hwnd: Int, msg: Int, wparam: Int, lparam: Int) -> Int {
    let cell = rt_int_to_ptr(rt_thread_local_get());
    let argv = rt_int_to_ptr(rt_mem_load(cell + 8));
    if msg == 1025 {
        rt_mem_store(cell, wparam * 1000 + lparam);
        return 42;
    }
    if msg == 2 {
        rt_mem_store(cell + 24, 1);
        rt_mem_store(argv, 0);
        rt_sys_call(rt_mem_load(cell + 16), argv, 1);
        return 0;
    }
    rt_mem_store(argv, hwnd);
    rt_mem_store(argv + 8, msg);
    rt_mem_store(argv + 16, wparam);
    rt_mem_store(argv + 24, lparam);
    return rt_sys_call(rt_mem_load(cell + 32), argv, 4);
}

fn main() -> Int {
    let user = rt_sys_load_lib("user32.dll");
    let kern = rt_sys_load_lib("kernel32.dll");
    let register = rt_sys_get_proc(user, "RegisterClassA");
    let create = rt_sys_get_proc(user, "CreateWindowExA");
    let send = rt_sys_get_proc(user, "SendMessageA");
    let destroy = rt_sys_get_proc(user, "DestroyWindow");
    let get_message = rt_sys_get_proc(user, "GetMessageA");
    let dispatch = rt_sys_get_proc(user, "DispatchMessageA");
    let post_quit = rt_sys_get_proc(user, "PostQuitMessage");
    let def_proc = rt_sys_get_proc(user, "DefWindowProcA");
    let module = rt_sys_get_proc(kern, "GetModuleHandleA");
    let cell = rt_alloc(48);
    let argv = rt_alloc(112);
    let wc = rt_alloc(80);
    let msg = rt_alloc(64);
    rt_mem_store(cell, 0);
    rt_mem_store(cell + 8, rt_ptr_to_int(argv));
    rt_mem_store(cell + 16, post_quit);
    rt_mem_store(cell + 24, 0);
    rt_mem_store(cell + 32, def_proc);
    rt_thread_local_set(rt_ptr_to_int(cell));
    let cb = rt_callback(wnd_proc, 4);
    rt_mem_store(argv, 0);
    let hinst = rt_sys_call(module, argv, 1);
    let class_name = rt_to_cstr("MinkCallbackTest");
    let title = rt_to_cstr("t");
    let mut i = 0;
    while i < 10 {
        rt_mem_store(wc + i * 8, 0);
        i = i + 1;
    }
    rt_mem_store(wc + 8, cb);
    rt_mem_store(wc + 24, hinst);
    rt_mem_store(wc + 64, rt_ptr_to_int(class_name));
    rt_mem_store(argv, rt_ptr_to_int(wc));
    let atom = rt_sys_call(register, argv, 1);
    rt_mem_store(argv, 0);
    rt_mem_store(argv + 8, rt_ptr_to_int(class_name));
    rt_mem_store(argv + 16, rt_ptr_to_int(title));
    rt_mem_store(argv + 24, 0);
    rt_mem_store(argv + 32, 0);
    rt_mem_store(argv + 40, 0);
    rt_mem_store(argv + 48, 0);
    rt_mem_store(argv + 56, 0);
    rt_mem_store(argv + 64, 0);
    rt_mem_store(argv + 72, 0);
    rt_mem_store(argv + 80, hinst);
    rt_mem_store(argv + 88, 0);
    let hwnd = rt_sys_call(create, argv, 12);
    rt_mem_store(argv, hwnd);
    rt_mem_store(argv + 8, 1025);
    rt_mem_store(argv + 16, 7);
    rt_mem_store(argv + 24, 9);
    let answer = rt_sys_call(send, argv, 4);
    rt_print_int(answer);
    rt_print_int(rt_mem_load(cell));
    rt_mem_store(argv, hwnd);
    rt_sys_call(destroy, argv, 1);
    let mut running = 1;
    let mut spins = 0;
    while running == 1 {
        rt_mem_store(argv, rt_ptr_to_int(msg));
        rt_mem_store(argv + 8, 0);
        rt_mem_store(argv + 16, 0);
        rt_mem_store(argv + 24, 0);
        let got = rt_sys_call(get_message, argv, 4);
        if got <= 0 {
            running = 0;
        } else {
            rt_mem_store(argv, rt_ptr_to_int(msg));
            rt_sys_call(dispatch, argv, 1);
        }
        spins = spins + 1;
        if spins > 50 {
            running = 0;
        }
    }
    rt_print_int(rt_mem_load(cell + 24));
    if atom == 0 {
        rt_print_str("class not registered");
    }
    rt_callback_free(cb);
    rt_free_cstr(class_name);
    rt_free_cstr(title);
    rt_free(msg);
    rt_free(wc);
    rt_free(argv);
    rt_free(cell);
    return 0;
}
"#,
    );
    assert_eq!(code, 0, "{out}");
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    assert_eq!(lines.first().copied(), Some("42"), "SendMessage returned the procedure's result: {out}");
    assert_eq!(lines.get(1).copied(), Some("7009"), "wparam and lparam arrived in order: {out}");
    assert_eq!(lines.get(2).copied(), Some("1"), "WM_DESTROY reached the procedure and ended the loop: {out}");
    assert!(!out.contains("class not registered"), "{out}");
}

#[test]
fn the_pool_has_sixteen_slots_runs_out_cleanly_and_refuses_bad_requests() {
    let (code, out) = run(
        "pool",
        r#"
fn noop(a: Int, b: Int) -> Int {
    return a + b;
}

fn main() -> Int {
    let held = rt_alloc(160);
    let mut i = 0;
    let mut distinct = 1;
    while i < 16 {
        let cb = rt_callback(noop, 2);
        rt_mem_store(held + i * 8, cb);
        if cb == 0 {
            rt_print_str("early zero");
        }
        let mut j = 0;
        while j < i {
            if rt_mem_load(held + j * 8) == cb {
                distinct = 0;
            }
            j = j + 1;
        }
        i = i + 1;
    }
    rt_print_int(distinct);
    let extra = rt_callback(noop, 2);
    rt_print_int(extra);
    let first = rt_mem_load(held);
    rt_print_int(rt_callback_free(first));
    rt_print_int(rt_callback_free(first));
    let again = rt_callback(noop, 2);
    if again == first {
        rt_print_str("slot reused");
    }
    rt_print_int(rt_callback_free(again));
    rt_print_int(rt_callback_free(12345));
    rt_print_int(rt_callback_free(first + 1));
    rt_print_int(rt_callback(noop, 5));
    rt_print_int(rt_callback(noop, 0 - 1));
    let mut k = 1;
    while k < 16 {
        rt_callback_free(rt_mem_load(held + k * 8));
        k = k + 1;
    }
    rt_free(held);
    return 0;
}
"#,
    );
    assert_eq!(code, 0, "{out}");
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    assert!(!out.contains("early zero"), "{out}");
    assert_eq!(lines[0], "1", "sixteen different thunks: {out}");
    assert_eq!(lines[1], "0", "the seventeenth request is refused with 0: {out}");
    assert_eq!(lines[2], "0", "freeing a live slot works: {out}");
    assert_eq!(lines[3], "-1", "freeing it twice is refused: {out}");
    assert!(out.contains("slot reused"), "{out}");
    assert_eq!(lines[5], "0", "{out}");
    assert_eq!(lines[6], "-1", "an address that is not a thunk: {out}");
    assert_eq!(lines[7], "-1", "an address inside a thunk but not at its start: {out}");
    assert_eq!(lines[8], "0", "five arguments are refused: {out}");
    assert_eq!(lines[9], "0", "a negative count is refused: {out}");
}

#[test]
fn a_runtime_error_inside_a_callback_stops_the_program_with_a_normal_error() {
    let (code, out) = run(
        "error_inside",
        r#"
fn bad(hwnd: Int, lparam: Int) -> Int {
    let zero = 0;
    return 10 / zero;
}

fn main() -> Int {
    let user = rt_sys_load_lib("user32.dll");
    let enum_windows = rt_sys_get_proc(user, "EnumWindows");
    let cb = rt_callback(bad, 2);
    let argv = rt_alloc(32);
    rt_mem_store(argv, cb);
    rt_mem_store(argv + 8, 0);
    rt_mem_store(argv + 16, 0);
    rt_mem_store(argv + 24, 0);
    rt_sys_call(enum_windows, argv, 2);
    rt_print_str("not reached");
    return 0;
}
"#,
    );
    assert!(!out.contains("not reached"), "{out}");
    assert!((101..=120).contains(&code), "a MINK runtime error exit code (100 + number), not a crash: {code} {out}");
    assert!(out.contains("E-R"), "{out}");
}

#[test]
fn the_stack_inside_a_callback_is_aligned_like_the_stack_in_main() {
    let (code, out) = run(
        "align",
        r#"
fn capture(ctx_addr: Int) -> Int {
    let user = 0;
    return ctx_addr;
}

fn in_callback(hwnd: Int, lparam: Int) -> Int {
    let cell = rt_int_to_ptr(rt_thread_local_get());
    let argv = rt_int_to_ptr(rt_mem_load(cell + 8));
    let ctx = rt_int_to_ptr(rt_mem_load(cell + 16));
    rt_mem_store(argv, rt_ptr_to_int(ctx));
    rt_sys_call(rt_mem_load(cell + 24), argv, 1);
    rt_mem_store(cell + 32, rt_mem_load(ctx + 152));
    return 0;
}

fn main() -> Int {
    let ntdll = rt_sys_load_lib("ntdll.dll");
    let user = rt_sys_load_lib("user32.dll");
    let capture_ctx = rt_sys_get_proc(ntdll, "RtlCaptureContext");
    let enum_windows = rt_sys_get_proc(user, "EnumWindows");
    let raw = rt_alloc(1296);
    let base = rt_ptr_to_int(raw);
    let aligned = (base + 15) / 16 * 16;
    let ctx = rt_int_to_ptr(aligned);
    let argv = rt_alloc(32);
    let cell = rt_alloc(48);
    rt_mem_store(cell, 0);
    rt_mem_store(cell + 8, rt_ptr_to_int(argv));
    rt_mem_store(cell + 16, aligned);
    rt_mem_store(cell + 24, capture_ctx);
    rt_mem_store(cell + 32, 0);
    rt_thread_local_set(rt_ptr_to_int(cell));

    rt_mem_store(argv, aligned);
    rt_sys_call(capture_ctx, argv, 1);
    let in_main = rt_mem_load(ctx + 152);

    let cb = rt_callback(in_callback, 2);
    rt_mem_store(argv, cb);
    rt_mem_store(argv + 8, 0);
    rt_mem_store(argv + 16, 0);
    rt_mem_store(argv + 24, 0);
    rt_sys_call(enum_windows, argv, 2);
    let in_cb = rt_mem_load(cell + 32);
    rt_callback_free(cb);
    rt_print_int(in_main % 16);
    rt_print_int(in_cb % 16);
    rt_free(cell);
    rt_free(argv);
    rt_free(raw);
    return 0;
}
"#,
    );
    assert_eq!(code, 0, "{out}");
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    assert_eq!(lines.len() >= 2, true, "{out}");
    assert_eq!(lines[0], lines[1], "the Windows call made from inside a callback sees the same stack alignment as one made from main: {out}");
}

#[test]
fn a_callback_that_is_never_released_is_reported_as_a_leak_at_exit() {
    let (code, out) = run(
        "leak",
        r#"
fn noop(a: Int, b: Int) -> Int {
    return a + b;
}

fn main() -> Int {
    let cb = rt_callback(noop, 2);
    if cb == 0 {
        rt_print_str("no slot");
    }
    return 0;
}
"#,
    );
    assert_eq!(code, 106, "E-R06 at exit: {out}");
    assert!(out.contains("E-R06"), "{out}");

    let (code, out) = run(
        "no_leak",
        r#"
fn noop(a: Int, b: Int) -> Int {
    return a + b;
}

fn main() -> Int {
    let cb = rt_callback(noop, 2);
    rt_callback_free(cb);
    rt_print_str("clean");
    return 0;
}
"#,
    );
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("clean"), "{out}");
}

# Callbacks: letting Windows call your MINK function

Written for MINK 1.1. Some Windows functions do not return an answer. They take a function and call it later:
`EnumWindows` calls it once for every window, `SetTimer` calls it on a timer, and every window has a window
procedure that Windows calls for each message. Until 1.1 a MINK program could not hand Windows a function.
`rt_callback` does that.

## The two calls

```mink
rt_callback(function, argument_count) -> Int
rt_callback_free(address) -> Int
```

- `rt_callback(f, n)` claims one of 16 slots and returns an address you pass to Windows in place of a function
  pointer. `n` is how many arguments Windows will pass, from 0 to 4. It returns 0 when `n` is not 0 to 4, or when
  all 16 slots are in use.
- When Windows calls that address, MINK calls `f` with the arguments and gives Windows what `f` returns.
- `rt_callback_free(address)` gives the slot back. It returns 0, or -1 when the address is not a live callback
  (a second free of the same address, or a number that was never a callback).

## An example

```mink
fn on_window(hwnd: Int, lparam: Int) -> Int {
    let counter = rt_int_to_ptr(lparam);
    rt_mem_store(counter, rt_mem_load(counter) + 1);
    return 1;                      // 1 means: keep going
}

fn main() -> Int {
    let user = rt_sys_load_lib("user32.dll");
    let enum_windows = rt_sys_get_proc(user, "EnumWindows");
    let counter = rt_alloc(8);
    rt_mem_store(counter, 0);
    let cb = rt_callback(on_window, 2);
    let argv = rt_alloc(32);
    rt_mem_store(argv, cb);
    rt_mem_store(argv + 8, rt_ptr_to_int(counter));
    rt_mem_store(argv + 16, 0);
    rt_mem_store(argv + 24, 0);
    rt_sys_call(enum_windows, argv, 2);
    rt_print_int(rt_mem_load(counter));      // how many windows there are
    rt_callback_free(cb);
    rt_free(argv);
    rt_free(counter);
    return 0;
}
```

The function takes and returns `Int` only. To give it data, pass a pointer as an integer (here `lparam`) or keep
the data where `rt_thread_local_get` and `rt_thread_local_set` can reach it from the callback.

## Rules

- Every argument and the result are `Int`. A pointer is an `Int` (`rt_ptr_to_int`, `rt_int_to_ptr`).
- At most four arguments. Windows functions that call back with more are not reachable yet.
- A callback runs on the thread Windows calls it from. For window procedures and timers that is the thread that
  runs the message loop. If two threads share data, they must lock it themselves.
- Claim callbacks from one thread at a time. The slot table has no lock.
- A slot still claimed when the program exits is reported like a leaked allocation: error E-R06, exit code 106.
- A runtime error inside a callback stops the program with its normal error message and exit code (100 plus the
  error number), as anywhere else.
- Floating-point arguments and results are not supported, because the thunk passes the four integer registers only.

## How it works

The compiler writes sixteen small thunks (16 bytes each) and one shared trampoline into the program. A thunk puts
its slot number in `eax` and jumps to the trampoline. The trampoline saves the registers Windows expects to keep
(`rbx`, `rdi`, `rsi`, `r12` to `r15`), pushes `rcx`, `rdx`, `r8` and `r9` as MINK stack arguments, calls the
function named in the slot, restores the registers and returns the result in `rax`. Nothing is written to
executable memory while the program runs. The slot table lives in the program's `.bss`.

## Tested against real Windows

`tests/callbacks.rs` runs `EnumWindows`, `SetTimer` with a message loop, a window class with a window procedure
(`SendMessage` in, `WM_DESTROY` out), all 16 slots and the 17th request, bad requests, an error inside a callback,
the stack alignment seen from inside a callback, and the leak report.

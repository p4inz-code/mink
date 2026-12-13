# Writing MINK programs: instructions for a coding agent

You are writing **MINK**, a small statically typed language that compiles to one native Windows `.exe`.
You have probably not seen it before. Do not assume it behaves like Rust, C or Python: where this file and
your habits disagree, this file and the compiler are right. Every complete program below is run by MINK's
test suite, and the output shown is what it printed.

## The loop to follow

1. Write `main.mink`.
2. `mink check main.mink --json` until it reports no errors. `mink explain E-XXX` explains a code.
3. `mink run main.mink` and compare the output with what you intended. A program that leaks memory fails
   here (E-R06, exit code 106), so a clean run also proves nothing was left unfreed on that path.
4. Add `fn test_something()` functions and run `mink test main.mink`.
5. `mink fmt main.mink`, then `mink build main.mink` to produce `main.exe`.

Never report a program as working unless step 3 succeeded. If something cannot be done in MINK, say so
instead of inventing a function: the complete list of built-in and library functions is at the end of this
file.

## What MINK is not

- Windows 10 and newer, 64-bit only. No Linux, macOS, browser or mobile.
- No classes, methods, traits or interfaces. Use `struct`, `enum` and plain functions.
- No exceptions. Functions return codes, tuples or enums; runtime faults stop the program.
- No string interpolation and no `+` on text. Join with `rt_str_concat`.
- No garbage collector.
- All modules share one namespace: two functions cannot have the same name anywhere in a program.
- A young language. There is no large package ecosystem; the public registry does not exist yet.

## Ownership: the rules that cause most mistakes

- A string made at run time (`rt_str_concat`, `rt_str_from_int`, `fs_read`, any function returning `Str`)
  must be freed exactly once with `rt_str_free`.
- Passing a `Str` to a user function or a library function **moves** it. Using it afterwards is E-S10. To
  keep using it, pass a copy: `f(rt_str_concat(s, ""))`.
- Built-in readers borrow and do not move: `rt_print_str`, `rt_str_len`, `rt_str_byte`, `rt_str_eq`.
- Your own read-only functions should take `&Str`, be called with `&name`, and read with `*name`.
- Never nest an allocating call inside another call: bind it to a name, use it, free it.
- Collections are handles: always assign the result of `rt_vec_push`, `rt_map_insert`, `rt_set_insert`
  back, and free with `rt_vec_free`, `rt_map_free`, `rt_set_free`.
- Every `rt_alloc` needs one `rt_free`.

```mink
fn greet(name: &Str) {
    let line = rt_str_concat("hello ", *name);
    rt_print_str(line);
    rt_str_free(line);
}

fn main() {
    let user = rt_str_concat("Ad", "a");
    greet(&user);
    greet(&user);
    rt_str_free(user);
}
```

```text
hello Ada
hello Ada
```

## Syntax in one program

```mink
const LIMIT = 5;

struct Item { price: Int, count: Int }

enum Status {
    Ok,
    Failed(Int),
}

fn total(item: Item) -> Int {
    return item.price * item.count;
}

fn check(value: Int) -> Status {
    if value > LIMIT {
        return Status::Failed(value);
    }
    return Status::Ok;
}

fn describe(status: Status) -> Int {
    return match status {
        Status::Ok => 0,
        Status::Failed(code) => code,
    };
}

fn main() -> Int {
    let item = Item { price: 3, count: 4 };
    rt_print_int(total(item));
    let mut sum = 0;
    for i in 0..LIMIT {
        sum += i;
    }
    while sum > 7 {
        sum -= 1;
    }
    rt_print_int(sum);
    rt_print_int(describe(check(9)));
    let values = [10, 20, 30];
    rt_print_int(values[1]);
    let (a, b) = (1, 2);
    rt_print_int(a + b);
    return 0;
}
```

```text
12
7
9
20
3
```

Notes: statements end with `;`. `if`, `match` and blocks can produce values. `main` returns nothing or an
`Int` exit code. Module-level `let` and `const` take constant values only. Printing a `Bool`: convert with
`rt_str_from_bool`, print, free.

## Recipes

### A command-line tool that reads and writes a file

```mink
mod filesystem;
mod strings;

fn main() -> Int {
    fs_write("input.txt", "one two three\n");
    let body = fs_read("input.txt");
    let loud = str_to_upper(body);
    fs_write("output.txt", rt_str_concat(loud, ""));
    rt_print_str(loud);
    rt_str_free(loud);
    fs_remove_file("input.txt");
    fs_remove_file("output.txt");
    return 0;
}
```

```text
ONE TWO THREE
```

Arguments: `rt_argc()` is how many follow the program name, `rt_argv(i)` returns an owned string. From the
release after 1.0.5, `mod cli` gives `cli_has`, `cli_option` and `cli_positional`.

### JSON

```mink
mod json;

fn main() {
    let arena = rt_alloc(65536);
    let doc = json_parse("{\"name\":\"app\",\"port\":8080}", arena);
    if doc == 0 {
        rt_print_str("bad json");
    } else {
        let name = json_as_str(arena, json_obj_get_val(arena, doc, 0));
        rt_print_str(name);
        rt_str_free(name);
        rt_print_int(json_as_int(arena, json_obj_get_val(arena, doc, 1)));
    }
    rt_free(arena);
}
```

```text
app
8080
```

`json_obj_get_val` takes the position of a member; find a member by name by comparing `json_obj_get_key`.

### A list of records

```mink
fn main() {
    let mut ids = rt_vec_new(4);
    let mut prices = rt_map_new(8);
    ids = rt_vec_push(ids, 7);
    prices = rt_map_insert(prices, 7, 250);
    ids = rt_vec_push(ids, 9);
    prices = rt_map_insert(prices, 9, 100);
    let mut sum = 0;
    for i in 0..rt_vec_len(ids) {
        sum += rt_map_get(prices, rt_vec_get(ids, i));
    }
    rt_print_int(sum);
    rt_vec_free(ids);
    rt_map_free(prices);
}
```

```text
350
```

### A database

```mink
mod sqlite;

fn run(db: Str, sql: Str) -> Str {
    let result = sql_exec(db, sql);
    rt_print_str(result.0);
    rt_str_free(result.0);
    return result.1;
}

fn main() {
    let mut db = sql_new();
    db = run(db, "CREATE TABLE notes (id INT, body STR)");
    db = run(db, "INSERT INTO notes VALUES (1, 'first')");
    db = run(db, "SELECT * FROM notes");
    sql_free(db);
}
```

```text
OK
OK
1	first
```

### Calling a Windows function

```mink
fn main() -> Int {
    let lib = rt_sys_load_lib("kernel32.dll");
    if lib == 0 {
        return 1;
    }
    let beep = rt_sys_get_proc(lib, "GetTickCount");
    let args = rt_alloc(32);
    let ticks = rt_sys_call(beep, args, 0);
    if ticks != 0 {
        rt_print_str("got a tick count");
    }
    rt_free(args);
    return 0;
}
```

```text
got a tick count
```

The argument block holds at least four words; write argument `i` at `args + 8 * i`, then pass the count.

### Windows, tray icons and menus (release after 1.0.5)

```powershell
mod ui;
// let win = ui_window("Title", 360, 200);
// ui_label(win, 1, 20, 56, 320, 28, "text");
// ui_button(win, 2, 20, 120, 140, 40, "Click", on_click);   // fn on_click(id: Int) -> Int
// ui_run(win); ui_free(win);
```

See `examples/ui_counter`, `ui_form` and `ui_tray` in the repository before writing a window program.

## Errors you are likely to meet

| Code | Meaning | What to do |
| --- | --- | --- |
| E-S01 | name not found | check the spelling and that the module is declared with `mod` |
| E-S02 | name defined twice | rename; modules share one namespace |
| E-S03 | assigned to something immutable | declare it with `let mut` |
| E-S10 | used after it was moved | pass a copy, or borrow with `&` |
| E-T01 | types do not match | read the two types in the message |
| E-R05 | memory access outside an allocation | check sizes and indexes |
| E-R06 | memory leak at exit | free every string, collection and block |

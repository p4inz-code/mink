# 8. Working like a professional

## The tools

| Command | What it does |
| --- | --- |
| `mink run main.mink` | compile and run |
| `mink build main.mink` | write `main.exe` |
| `mink check main.mink` | find mistakes without building |
| `mink test main.mink` | run every function named `test_*` |
| `mink fmt .` | put every file under this folder in the one MINK layout |
| `mink explain E-S10` | what an error code means |
| `mink repl` | try things one line at a time |
| `mink lsp` | the language server editors use |

## Tests

```mink
mod assert;

fn double(n: Int) -> Int {
    return n * 2;
}

fn test_double() {
    assert_eq_int(double(4), 8);
}

fn main() {
    rt_print_int(double(4));
}
```

```text
8
```

Run `mink test main.mink` to run `test_double`.

## A larger project

Keep `main.mink` short and put each topic in its own file with `mod`. `mink init` writes a `mink.toml` that
names the project and its dependencies; `mink add`, `mink install` and `mink update` manage them, and
`mink env` keeps separate package sets.

## Habits that pay

- Free text where you made it, or hand it to one owner who will.
- Prefer `&Str` parameters for functions that only read.
- Give every made-up number a name with `const`.
- Run `mink fmt` and `mink test` before you share code.
- When a program stops with a runtime code, `mink explain` it: the message names the line.

## Coming in the next release

These are in the repository and not in 1.0.5:

- **Windows with buttons** (`mod ui`), a tray icon and popup menus, drawn by MINK itself.
- **`mink build --debug`**, so Visual Studio or VS Code can step through your source.
- **`mink doc`**, documentation made from your comments.
- **Package files** (`mink pack`, `mink search`) and `mod cli`, `mod ini`, `mod winreg`, `mod clip`, `mod html`.

## Cheat sheet

```text
let x = 1;               a value that does not change
let mut y = 1;           a value that can
fn f(a: Int) -> Int {}   a function
if c {} else {}          a decision
for i in 0..n {}         a counted loop
while c {}               a loop with a condition
match v { p => e, }      pick a case
struct S { a: Int }      your own record
enum E { A, B(Int) }     one of several
mod name;                load a file or library module
defer { }                run when leaving the block
&x  *r                   borrow, and read through a borrow
```

Where next: the examples gallery, the language guide, and the standard library reference. When something is
broken or unclear, open an issue from the Report page.

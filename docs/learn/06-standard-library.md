# 6. Everyday work

Many library functions **take** the text you pass. If you need it again, give them a copy with
`rt_str_concat(text, "")`.

## Text

```mink
mod strings;

fn show(value: Bool) {
    let text = rt_str_from_bool(value);
    rt_print_str(text);
    rt_str_free(text);
}

fn main() {
    let raw = rt_str_concat("  Hello, World  ", "");
    let clean = str_trim(raw);
    let loud = str_to_upper(rt_str_concat(clean, ""));
    rt_print_str(clean);
    rt_print_str(loud);
    rt_str_free(loud);
    let found = str_contains(clean, "World");
    show(found.0);
    let swapped = str_replace_all(found.1, "World", "MINK");
    rt_print_str(swapped);
    rt_str_free(swapped);
}
```

```text
Hello, World
HELLO, WORLD
true
Hello, MINK
```

## Math

```mink
mod math;

fn main() {
    rt_print_int(math_pow(2, 16));
    rt_print_int(math_isqrt(144));
    rt_print_int(math_gcd(84, 36));
    rt_print_int(math_clamp(120, 0, 100));
}
```

```text
65536
12
12
100
```

## Files

Write, read, then remove. The text you read is yours to free.

```mink
mod filesystem;

fn show(value: Bool) {
    let text = rt_str_from_bool(value);
    rt_print_str(text);
    rt_str_free(text);
}

fn main() {
    fs_write("note.txt", "remember the milk");
    show(fs_exists("note.txt"));
    let body = fs_read("note.txt");
    rt_print_str(body);
    rt_str_free(body);
    fs_remove_file("note.txt");
    show(fs_exists("note.txt"));
}
```

```text
true
remember the milk
false
```

## JSON

The parsed document lives in a block of memory you provide, called an arena.

```mink
mod json;

fn main() {
    let arena = rt_alloc(65536);
    let doc = json_parse("{\"name\":\"mink\",\"workers\":4}", arena);
    let name = json_as_str(arena, json_obj_get_val(arena, doc, 0));
    rt_print_str(name);
    rt_str_free(name);
    rt_print_int(json_as_int(arena, json_obj_get_val(arena, doc, 1)));
    rt_free(arena);
}
```

```text
mink
4
```

## Command-line arguments

```mink
mod cli;

fn main() {
    if cli_has("--verbose") {
        rt_print_str("verbose");
    }
    let out = cli_option("--out", "result.txt");
    rt_print_str(out);
    rt_str_free(out);
}
```

```text
result.txt
```

Try `mink build` and then `.\main.exe --verbose --out data.txt`. `mod cli` arrives with the release after
1.0.5.

## Random numbers and checks

A seed makes random numbers repeatable. `assert` stops the program when something is not true.

```mink
mod random;
mod assert;

fn main() {
    random_seed(7);
    let a = random_int(1, 100);
    random_seed(7);
    let b = random_int(1, 100);
    assert_eq_int(a, b);
    rt_print_str("repeatable");
}
```

```text
repeatable
```

## Running another program

```mink
mod process;

fn main() {
    let code = process_run("cmd /c echo from another program");
    rt_print_int(code);
    rt_print_str(process_stdout());
}
```

```text
0
from another program
```

Next: [advanced MINK](07-advanced.md).

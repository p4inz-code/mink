# 3. Text and memory

This chapter is the one rule that surprises people: **you free what you allocate**. MINK has no garbage
collector. In exchange, programs stay small and predictable, and the compiler and runtime tell you when you
get it wrong.

## Two kinds of text

A literal such as `"hello"` is part of the program. Text that is *made while running* (joined, converted,
read from a file) takes memory, and belongs to whoever holds it.

```mink
fn main() {
    let name = "Sam";
    let line = rt_str_concat("hello ", name);
    rt_print_str(line);
    rt_print_int(rt_str_len(line));
    rt_str_free(line);
}
```

```text
hello Sam
9
```

Numbers become text with `rt_str_from_int`, `rt_str_from_float` and `rt_str_from_bool`:

```mink
fn main() {
    let n = rt_str_from_int(42);
    let line = rt_str_concat("answer: ", n);
    rt_str_free(n);
    rt_print_str(line);
    rt_str_free(line);
}
```

```text
answer: 42
```

Note the order: `n` is used, then freed. Never pass a freshly made string straight into another call, because
then nothing has a name to free it by.

## Forgetting to free

This program leaks. It runs, then stops with error E-R06 and exit code 106:

```mink
fn main() {
    let s = rt_str_concat("a", "b");
    rt_print_str(s);
}
```

```error
E-R06
```

## Ownership: one owner at a time

Passing text to your own function **moves** it there. Using it afterwards is a compile error:

```mink
fn show(s: Str) {
    rt_print_str(s);
    rt_str_free(s);
}

fn main() {
    let s = rt_str_concat("a", "b");
    show(s);
    rt_print_str(s);
}
```

```error
E-S10
```

To let a function look without taking, borrow with `&`, and read it with `*`:

```mink
fn length(s: &Str) -> Int {
    return rt_str_len(*s);
}

fn main() {
    let s = rt_str_concat("mi", "nk");
    rt_print_int(length(&s));
    rt_print_str(s);
    rt_str_free(s);
}
```

```text
4
mink
```

Built-in functions that only read (`rt_print_str`, `rt_str_len`, `rt_str_byte`, `rt_str_eq`) borrow, so you
can keep using the text. A function that returns text gives ownership to the caller.

## Cleanup you cannot forget: defer

`defer { ... }` runs when the block is left, however it is left:

```mink
fn work(early: Bool) {
    rt_print_str("start");
    defer {
        rt_print_str("cleanup");
    }
    if early {
        rt_print_str("leaving early");
        return;
    }
    rt_print_str("normal end");
}

fn main() {
    work(true);
    work(false);
}
```

```text
start
leaving early
cleanup
start
normal end
cleanup
```

To let `defer` free something you own, hand it over with `defer move`:

```mink
fn main() {
    let s = rt_str_concat("x", "y");
    defer move (s) {
        rt_str_free(s);
    }
    rt_print_str("working");
}
```

```text
working
```

## Looking inside text

```mink
fn show(value: Bool) {
    let text = rt_str_from_bool(value);
    rt_print_str(text);
    rt_str_free(text);
}

fn main() {
    let text = "abc";
    let mut i = 0;
    while i < rt_str_len(text) {
        rt_print_int(rt_str_byte(text, i));
        i += 1;
    }
    show(rt_str_eq(text, "abc"));
}
```

```text
97
98
99
true
```

Next: [your own types](04-data.md).

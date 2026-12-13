# 2. Values, decisions, loops and functions

## Values and names

`let` gives a value a name. A name cannot change unless you say `mut` (mutable).

```mink
fn main() {
    let apples = 5;
    let mut total = apples;
    total = total + 3;
    total += 2;
    rt_print_int(total);
}
```

```text
10
```

The basic types:

| Type | Holds | Example | Print with |
| --- | --- | --- | --- |
| `Int` | whole numbers, 64-bit | `42` | `rt_print_int` |
| `Bool` | yes or no | `true` | `rt_str_from_bool`, then `rt_print_str` |
| `Float` | numbers with a point | `2.5` | `rt_print_float` |
| `Str` | text | `"mink"` | `rt_print_str` |

The compiler works out the type. You can also write it: `let n: Int = 3;`.

## Arithmetic and comparisons

```mink
fn show(value: Bool) {
    let text = rt_str_from_bool(value);
    rt_print_str(text);
    rt_str_free(text);
}

fn main() {
    rt_print_int(7 + 2 * 3);
    rt_print_int(17 / 5);
    rt_print_int(17 % 5);
    show(3 < 4 && 4 < 3);
    show(3 < 4 || 4 < 3);
    show(!true);
}
```

```text
13
3
2
false
true
false
```

`/` between whole numbers drops the remainder, and `%` gives the remainder.

## Decisions

```mink
fn main() {
    let hour = 15;
    if hour < 12 {
        rt_print_str("morning");
    } else if hour < 18 {
        rt_print_str("afternoon");
    } else {
        rt_print_str("evening");
    }
}
```

```text
afternoon
```

`if` can also produce a value: `let sign = if n < 0 { -1 } else { 1 };`

## Loops

`for` walks a range. `0..3` stops before 3; `0..=3` includes it. `while` repeats while something is true.
`loop` repeats until `break`. `continue` skips to the next turn.

```mink
fn main() {
    for i in 0..3 {
        rt_print_int(i);
    }
    let mut n = 10;
    while n > 7 {
        n -= 1;
    }
    rt_print_int(n);
    let mut k = 0;
    loop {
        k += 1;
        if k % 2 == 0 {
            continue;
        }
        if k > 6 {
            break;
        }
        rt_print_int(k);
    }
}
```

```text
0
1
2
7
1
3
5
```

## Functions

A function takes values and can give one back. Write the types of parameters and of the result with `->`.

```mink
fn square(n: Int) -> Int {
    return n * n;
}

fn biggest(a: Int, b: Int) -> Int {
    if a > b {
        return a;
    }
    return b;
}

fn main() {
    rt_print_int(square(9));
    rt_print_int(biggest(4, 11));
}
```

```text
81
11
```

Functions can call themselves (recursion):

```mink
fn fib(n: Int) -> Int {
    if n < 2 {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}

fn main() {
    rt_print_int(fib(20));
}
```

```text
6765
```

## The exit code

`main` may return a number. `0` means success; other programs and scripts can read it.

```mink
fn main() -> Int {
    return 0;
}
```

```text
```

Try it yourself: print the numbers from 1 to 30, but print `-1` instead of multiples of 3.

Next: [text and memory](03-memory.md).

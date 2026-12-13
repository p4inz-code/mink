# 5. Collections and modules

## Vec: a list that grows

A collection is a handle you must free. Operations that may move it give you the handle back, so always
assign the result.

```mink
fn main() {
    let mut list = rt_vec_new(4);
    for i in 1..=5 {
        list = rt_vec_push(list, i * i);
    }
    rt_print_int(rt_vec_len(list));
    rt_print_int(rt_vec_get(list, 4));
    rt_vec_free(list);
}
```

```text
5
25
```

## Map: look things up by key

```mink
fn show(value: Bool) {
    let text = rt_str_from_bool(value);
    rt_print_str(text);
    rt_str_free(text);
}

fn main() {
    let mut ages = rt_map_new(8);
    ages = rt_map_insert(ages, 1, 30);
    ages = rt_map_insert(ages, 2, 41);
    ages = rt_map_insert(ages, 1, 31);
    rt_print_int(rt_map_len(ages));
    rt_print_int(rt_map_get(ages, 1));
    show(rt_map_has(ages, 3));
    rt_map_free(ages);
}
```

```text
2
31
false
```

## Set: each value once

```mink
fn show(value: Bool) {
    let text = rt_str_from_bool(value);
    rt_print_str(text);
    rt_str_free(text);
}

fn main() {
    let mut seen = rt_set_new(8);
    seen = rt_set_insert(seen, 5);
    seen = rt_set_insert(seen, 5);
    seen = rt_set_insert(seen, 9);
    rt_print_int(rt_set_len(seen));
    show(rt_set_has(seen, 9));
    rt_set_free(seen);
}
```

```text
2
true
```

## Splitting a program into files

`mod name;` loads `name.mink` from the same folder. `pub` marks what a module shows to others.

`shapes.mink`:

```mink file=shapes.mink
pub fn square_area(side: Int) -> Int {
    return side * side;
}
```

`main.mink`, beside it:

```mink
mod shapes;

fn main() {
    rt_print_int(shapes::square_area(6));
    rt_print_int(square_area(2));
}
```

```text
36
4
```

All modules share one namespace, so two modules cannot define a function with the same name. Starting with
the release after 1.0.5, an item not marked `pub` in such a module cannot be named as `shapes::item`.

## The standard library

The same `mod` loads the modules that come with MINK:

| Module | For |
| --- | --- |
| `strings` | searching, cutting, trimming, replacing |
| `math` | powers, roots, limits, greatest common divisor |
| `collections` | more list, map and set helpers |
| `filesystem` | files, folders, paths |
| `json`, `csv`, `encoding` | common formats |
| `time`, `random` | clocks and random numbers |
| `process`, `environment` | other programs and settings |
| `threads`, `tasks` | doing several things at once |
| `network`, `http`, `httpserver`, `tls` | the network |
| `sqlite` | a small database |
| `hashing`, `crypto`, `zlib`, `zip` | hashes and compression |

Every function is listed in the standard library reference.

Next: [working with the standard library](06-standard-library.md).

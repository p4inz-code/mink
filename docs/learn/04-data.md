# 4. Your own types

## Arrays

A fixed number of values of one type. Reading outside an array stops the program instead of reading
garbage.

```mink
fn main() {
    let mut scores = [90, 72, 85];
    scores[1] = 75;
    let mut sum = 0;
    for i in 0..3 {
        sum += scores[i];
    }
    rt_print_int(sum);
}
```

```text
250
```

## Structs: values that belong together

```mink
struct Point { x: Int, y: Int }

fn moved(p: Point, dx: Int) -> Point {
    return Point { x: p.x + dx, y: p.y };
}

fn main() {
    let start = Point { x: 1, y: 2 };
    let next = moved(start, 10);
    rt_print_int(next.x);
    rt_print_int(next.y);
}
```

```text
11
2
```

## Tuples

A few values without naming a type:

```mink
fn divide(a: Int, b: Int) -> (Int, Int) {
    return (a / b, a % b);
}

fn main() {
    let (quotient, remainder) = divide(17, 5);
    rt_print_int(quotient);
    rt_print_int(remainder);
}
```

```text
3
2
```

## Enums: one of several shapes

A variant can carry data. `match` picks the case, and the compiler checks that you covered every one.

```mink
struct Rect { width: Int, height: Int }

enum Shape {
    Square(Int),
    Rectangle(Rect),
    Nothing,
}

fn area(shape: Shape) -> Int {
    return match shape {
        Shape::Square(side) => side * side,
        Shape::Rectangle(Rect { width, height }) => width * height,
        Shape::Nothing => 0,
    };
}

fn main() {
    rt_print_int(area(Shape::Square(3)));
    rt_print_int(area(Shape::Rectangle(Rect { width: 4, height: 5 })));
    rt_print_int(area(Shape::Nothing));
}
```

```text
9
20
0
```

## match on numbers

Patterns can be lists, ranges, and can have a condition. `_` means anything else.

```mink
fn name(n: Int) -> Int {
    return match n {
        0 => 10,
        1 | 2 => 20,
        3..=9 => 30,
        x if x < 0 => 40,
        _ => 50,
    };
}

fn main() {
    rt_print_int(name(0));
    rt_print_int(name(2));
    rt_print_int(name(7));
    rt_print_int(name(-4));
    rt_print_int(name(100));
}
```

```text
10
20
30
40
50
```

## Generics: one function, many types

```mink
fn first<T>(a: T, b: T) -> T {
    return a;
}

fn show(value: Bool) {
    let text = rt_str_from_bool(value);
    rt_print_str(text);
    rt_str_free(text);
}

fn main() {
    rt_print_int(first(1, 2));
    show(first(true, false));
}
```

```text
1
true
```

## Closures: small functions on the spot

```mink
fn main() {
    let step = 10;
    let add_step = |x: Int| x + step;
    rt_print_int(add_step(5));
}
```

```text
15
```

Next: [collections and modules](05-collections-modules.md).

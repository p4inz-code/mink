# 7. Advanced MINK

## Threads

A thread runs a function alongside the rest of the program. It receives the address of a block of memory.
A lock keeps two threads from changing the same number at once.

```mink
mod threads;

fn add_up(block: Ptr<Int>) -> Int {
    let lock = rt_mem_load(block);
    lock_acquire(lock);
    rt_mem_store(block + 8, rt_mem_load(block + 8) + 100);
    lock_release(lock);
    return 0;
}

fn main() {
    let block = rt_alloc(16);
    rt_mem_store(block, lock_new());
    rt_mem_store(block + 8, 0);
    let a = thread_spawn(add_up, block);
    let b = thread_spawn(add_up, block);
    thread_join(a);
    thread_join(b);
    rt_print_int(rt_mem_load(block + 8));
    lock_free(rt_mem_load(block));
    rt_free(block);
}
```

```text
200
```

`rt_alloc`, `rt_mem_load`, `rt_mem_store` and `rt_free` work with raw memory. Each word is 8 bytes.

## Tasks: async and await

```mink
mod tasks;

async fn double(n: Int) -> Int {
    return n * 2;
}

fn main() {
    let task = double(21);
    rt_print_int(await task);
}
```

```text
42
```

## A web server and client in one program

```mink
mod network;
mod http;
mod httpserver;
mod threads;

fn serve_one(arg: Ptr<Int>) -> Int {
    let sock = rt_mem_load(arg);
    let got = http_server_serve_default(sock);
    if got.0 == -1 {
        rt_str_free(got.1);
        return 1;
    }
    rt_str_free(got.1);
    http_server_respond_ok(got.0, "hello from mink");
    net_close(got.0);
    return 0;
}

fn main() -> Int {
    net_init();
    let sock = http_server_listen("127.0.0.1", 18093);
    if sock < 0 {
        rt_print_str("port busy");
        return 1;
    }
    let arg = rt_alloc(8);
    rt_mem_store(arg, sock);
    let server = thread_spawn(serve_one, arg);
    let response = http_client_get_with("127.0.0.1", 18093, "/hi");
    let copy = rt_str_concat(response, "");
    let body = http_body(copy);
    rt_print_int(http_status_code(response));
    rt_print_str(body);
    rt_str_free(body);
    thread_join(server);
    http_server_close(sock);
    rt_free(arg);
    net_cleanup();
    return 0;
}
```

```text
200
hello from mink
```

## A database

`mod sqlite` is a small SQL engine written in MINK. Each call takes the database and gives it back.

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
    db = run(db, "CREATE TABLE pets (name STR, age INT)");
    db = run(db, "INSERT INTO pets VALUES ('mink', 3)");
    db = run(db, "SELECT * FROM pets WHERE age > 1");
    sql_free(db);
}
```

```text
OK
OK
mink	3
```

## Calling Windows directly

Any function in a Windows library can be called. You load the library, find the function, put the
arguments in a block of at least four words, and say how many there are. This asks for the screen width.

```mink
fn show(value: Bool) {
    let text = rt_str_from_bool(value);
    rt_print_str(text);
    rt_str_free(text);
}

fn main() -> Int {
    let user = rt_sys_load_lib("user32.dll");
    if user == 0 {
        return 1;
    }
    let metrics = rt_sys_get_proc(user, "GetSystemMetrics");
    let args = rt_alloc(32);
    rt_mem_store(args, 0);
    let width = rt_sys_call(metrics, args, 1);
    show(width > 0);
    rt_free(args);
    return 0;
}
```

```text
true
```

## How fast is it

The compiler writes machine code directly. Array and arithmetic code is many times faster than Python and
still slower than Go and Rust; the Benchmarks page has the numbers.

Next: [working like a professional](08-professional.md).

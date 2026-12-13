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

## Built-in functions (no `mod` needed)

These are read from the compiler. `VecOfElem`, `Elem` and similar stand for the collection's own types.

```text
rt_alloc(Int) -> Ptr
rt_free(Ptr) -> Unit
rt_mem_load(Ptr) -> Int
rt_mem_store(Ptr, Int) -> Unit
rt_str_alloc(Int) -> Str
rt_str_free(Str) -> Unit
rt_str_len(Str) -> Int
rt_str_byte(Str, Int) -> Int
rt_str_set_byte(Str, Int, Int) -> Unit
rt_print_str(Str) -> Unit
rt_exit(Int) -> Unit
rt_print_int(Int) -> Unit
rt_print_float(Float) -> Unit
rt_print_char(Char) -> Unit
rt_vec_new(Int) -> Vec
rt_vec_push(Vec, Elem) -> Vec
rt_vec_get(Vec, Int) -> Elem
rt_vec_len(Vec) -> Int
rt_dbg_word0(Vec) -> Int
rt_dbg_word8(Vec) -> Int
rt_vec_free(Vec) -> Unit
rt_vec_set(Vec, Int, Elem) -> Vec
rt_vec_pop(Vec) -> Elem
rt_vec_remove(Vec, Int) -> Vec
rt_map_new(Int) -> Map
rt_map_insert(Map, Key, Value) -> Map
rt_map_get(Map, Key) -> Value
rt_map_has(Map, Key) -> Bool
rt_map_remove(Map, Key) -> Map
rt_map_len(Map) -> Int
rt_map_free(Map) -> Unit
rt_map_keys(Map) -> VecOfKey
rt_map_values(Map) -> VecOfValue
rt_set_new(Int) -> Set
rt_set_insert(Set, Elem) -> Set
rt_set_has(Set, Elem) -> Bool
rt_set_remove(Set, Elem) -> Set
rt_set_len(Set) -> Int
rt_set_free(Set) -> Unit
rt_set_elements(Set) -> VecOfElem
rt_str_concat(Str, Str) -> Str
rt_str_eq(Str, Str) -> Bool
rt_str_from_int(Int) -> Str
rt_str_from_bool(Bool) -> Str
rt_int_to_float(Int) -> Float
rt_float_to_int(Float) -> Int
rt_fs_read(Str) -> Str
rt_fs_write(Str, Str) -> Int
rt_fs_exists(Str) -> Bool
rt_fs_file_size(Str) -> Int
rt_fs_create_dir(Str) -> Int
rt_fs_remove_dir(Str) -> Int
rt_fs_remove_file(Str) -> Int
rt_fs_copy(Str, Str) -> Int
rt_fs_move(Str, Str) -> Int
rt_fs_get_cwd() -> Str
rt_fs_set_cwd(Str) -> Int
rt_dir_open(Str) -> Int
rt_dir_next(Int) -> Str
rt_dir_close(Int) -> Int
rt_to_cstr(Str) -> Ptr
rt_free_cstr(Ptr) -> Unit
rt_process_run(Str) -> Int
rt_process_run_input(Str, Str) -> Int
rt_process_stdout() -> Str
rt_process_stderr() -> Str
rt_process_stdout_len() -> Int
rt_process_stderr_len() -> Int
rt_process_id() -> Int
rt_time_now() -> Int
rt_time_millis() -> Int
rt_time_ticks() -> Int
rt_time_freq() -> Int
rt_time_filetime() -> Int
rt_time_filetime_high() -> Int
rt_random_seed(Int) -> Unit
rt_random_next() -> Int
rt_env_get(Str) -> Str
rt_env_set(Str, Str) -> Int
rt_env_has(Str) -> Bool
rt_env_remove(Str) -> Int
rt_home_dir() -> Str
rt_net_wsa_startup() -> Int
rt_net_wsa_cleanup() -> Int
rt_net_wsa_last_error() -> Int
rt_net_wsa_set_last_error(Int) -> Int
rt_net_socket(Int, Int, Int) -> Int
rt_net_connect(Int, Str, Int) -> Int
rt_net_bind(Int, Str, Int) -> Int
rt_net_listen(Int, Int) -> Int
rt_net_accept(Int) -> Int
rt_net_send(Int, Str) -> Int
rt_net_recv(Int, Int) -> Str
rt_net_close(Int) -> Int
rt_net_shutdown(Int, Int) -> Int
rt_net_getaddrinfo(Str, Int) -> Str
rt_net_freeaddrinfo() -> Unit
rt_net_gethostname() -> Str
rt_net_sendto(Int, Str, Str, Int) -> Int
rt_net_recvfrom(Int, Int) -> Str
rt_net_sender_port() -> Int
rt_net_sender_ip() -> Str
rt_net_htons(Int) -> Int
rt_net_so_error(Int) -> Int
rt_sys_load_lib(Str) -> Int
rt_sys_get_proc(Int, Str) -> Int
rt_sys_call(Int, Ptr, Int) -> Int
rt_sys_load64(Int) -> Int
rt_sys_load32(Int) -> Int
rt_crypto_init() -> Int
rt_crypto_random_bytes(Str, Int) -> Int
rt_crypto_random_int() -> Int
rt_crypto_secure_zero(Int, Int) -> Unit
rt_sleep(Int) -> Unit
rt_stderr_write(Str) -> Int
rt_stdin_read() -> Str
rt_argc() -> Int
rt_argv(Int) -> Str
rt_str_from_float(Float) -> Str
rt_str_format(Str, Str, Str, Str) -> Str
rt_thread_spawn(Fn, Ptr) -> Int
rt_thread_join(Int) -> Int
rt_thread_id() -> Int
rt_callback(Fn, Int) -> Int
rt_callback_free(Int) -> Int
rt_mutex_new() -> Int
rt_mutex_lock(Int) -> Unit
rt_mutex_unlock(Int) -> Unit
rt_mutex_free(Int) -> Unit
rt_ptr_to_int(Ptr) -> Int
rt_int_to_ptr(Int) -> Ptr
rt_thread_local_get() -> Int
rt_thread_local_set(Int) -> Unit
rt_net_set_nonblocking(Int, Int) -> Int
rt_net_poll(Ptr, Int, Int) -> Int
rt_task_spawn(Fn, Int) -> Int
rt_task_spawn0(Fn) -> Int
rt_task_await(Int) -> Int
rt_task_run() -> Int
rt_task_pending() -> Int
rt_task_stop() -> Unit
```

## Standard library (`mod name;`)

Parameters typed `Str` take ownership; `&Str` borrows. A returned `Str` is yours to free. Modules marked *next release* are not in MINK 1.0.5.

### mod assert

```text
fn assert_true(cond: Bool)
fn assert_false(cond: Bool)
fn assert_eq_int(a: Int, b: Int)
fn assert_ne_int(a: Int, b: Int)
fn assert_eq_str(a: Str, b: Str)
fn assert_ne_str(a: Str, b: Str)
fn assert_eq_float(a: Float, b: Float)
```

### mod cli (*next release*)

```text
fn cli_count() -> Int
fn cli_arg(index: Int) -> Str
fn cli_has(flag: Str) -> Bool
fn cli_option(name: Str, fallback: Str) -> Str
fn cli_positional_count() -> Int
fn cli_positional(wanted: Int) -> Str
```

### mod clip (*next release*)

```text
fn clip_formats() -> Int
fn clip_has_text() -> Int
fn clip_clear() -> Int
fn clip_get() -> Str
fn clip_set(text: Str) -> Int
```

### mod collections

```text
fn vec_new(capacity)
fn vec_free(v)
fn vec_len(v)
fn vec_is_empty(v)
fn vec_get(v, index)
fn vec_set(v, index, value)
fn vec_first(v)
fn vec_last(v)
fn vec_push(v, value)
fn vec_pop(v)
fn vec_remove(v, index)
fn vec_insert(v, index, value)
fn vec_contains(v, value)
fn vec_index_of(v, value)
fn vec_count(v, value)
fn vec_sum(v)
fn vec_min(v)
fn vec_max(v)
fn vec_reverse(v)
```

### mod crypto

```text
fn crypto_init() -> Int
fn crypto_random_bytes(count: Int) -> Str
fn crypto_random_int() -> Int
fn crypto_random_hex(count: Int) -> Str
fn crypto_verify(a: Str, b: Str) -> Bool
fn hmac_sha256(key: Str, message: Str) -> Str
fn hkdf_extract(salt: Str, ikm: Str) -> Str
fn hkdf_expand(prk_raw: Str, info: Str, length: Int) -> Str
fn hkdf_sha256(ikm: Str, salt: Str, info: Str, length: Int) -> Str
fn crypto_secure_zero_str(s: Str) -> Str
```

### mod csv

```text
fn csv_parse_row(line: Str) -> Vec<Str>
fn csv_escape(field: Str) -> Str
fn csv_write_row(fields: Vec<Str>) -> Str
fn csv_field_count(row: Vec<Str>) -> Int
fn csv_round_trip(fields: Vec<Str>) -> Vec<Str>
```

### mod encoding

```text
fn hex_encode(s: Str) -> Str
fn hex_encode_upper(s: Str) -> Str
fn hex_decode_alloc(s: Str) -> (Str, Int)
fn base64_encode(s: Str) -> Str
fn base64_url_encode(s: Str) -> Str
fn base64_decode_alloc(s: Str) -> (Str, Int)
fn base64_url_decode_alloc(s: Str) -> (Str, Int)
fn utf8_validate(s: Str) -> Bool
fn utf8_char_count(s: Str) -> Int
fn utf8_decode(s: Str) -> Vec<Int>
fn utf8_encode(codes: Vec<Int>) -> Str
fn utf8_char_at(s: Str, index: Int) -> Int
fn utf8_byte_index(s: Str, char_index: Int) -> Int
fn utf8_slice(s: Str, start: Int, end: Int) -> Str
fn byte_is_digit(b: Int) -> Bool
fn byte_is_upper(b: Int) -> Bool
fn byte_is_lower(b: Int) -> Bool
fn byte_is_alpha(b: Int) -> Bool
fn byte_is_alphanumeric(b: Int) -> Bool
fn byte_is_hex(b: Int) -> Bool
fn byte_is_printable(b: Int) -> Bool
fn byte_is_whitespace(b: Int) -> Bool
fn str_is_ascii(s: Str) -> Bool
fn int_to_hex(n: Int) -> Str
fn hex_to_int(s: Str) -> Int
fn url_encode(s: Str) -> Str
fn url_decode_alloc(s: Str) -> (Str, Int)
```

### mod environment

```text
fn env_get(name: Str) -> Str
fn env_set(name: Str, value: Str) -> Int
fn env_has(name: Str) -> Bool
fn env_remove(name: Str) -> Int
fn env_cwd() -> Str
```

### mod filesystem

```text
fn path_join(a: Str, b: Str) -> Str
fn path_parent(p: Str) -> Str
fn path_filename(p: Str) -> Str
fn path_extension(p: Str) -> Str
fn path_stem(p: Str) -> Str
fn path_has_extension(p: Str, ext: Str) -> Bool
fn path_is_absolute(p: Str) -> Bool
fn path_is_relative(p: Str) -> Bool
fn path_with_extension(p: Str, ext: Str) -> Str
fn path_normalize(p: Str) -> Str
fn fs_exists(path: Str) -> Bool
fn fs_file_size(path: Str) -> Int
fn fs_read(path: Str) -> Str
fn fs_write(path: Str, data: Str) -> Int
fn fs_copy_file(src: Str, dst: Str) -> Int
fn fs_move(src: Str, dst: Str) -> Int
fn fs_remove_file(path: Str) -> Int
fn fs_create_dir(path: Str) -> Int
fn fs_remove_dir(path: Str) -> Int
fn fs_get_cwd() -> Str
fn fs_set_cwd(path: Str) -> Int
fn fs_dir_open(path: Str) -> Int
fn fs_dir_next(handle: Int) -> Str
fn fs_dir_close(handle: Int) -> Int
fn fs_is_file(path: Str) -> Bool
fn fs_is_dir(path: Str) -> Bool
fn fs_file_size_or(path: Str, default: Int) -> Int
```

### mod hashing

```text
fn hash_fnv1a(s: Str) -> Int
fn hash_djb2(s: Str) -> Int
fn hash_combine(a: Int, b: Int) -> Int
fn hex_encode_byte(b: Int) -> Str
fn hash_digest_equal(a: Str, b: Str) -> Bool
fn hash_sha256(s: Str) -> Str
```

### mod html (*next release*)

```text
fn html_escape(text: Str) -> Str
fn html_attr(name: Str, value: Str) -> Str
fn html_el(tag: Str, inner: Str) -> Str
fn html_el_attr(tag: Str, attrs: Str, inner: Str) -> Str
fn html_text_el(tag: Str, text: Str) -> Str
fn html_replace(template: Str, key: Str, value: Str) -> Str
fn html_page(title: Str, body: Str) -> Str
```

### mod http

```text
fn MAX_BODY() -> Int
fn HTTP_ERR_SOCKET() -> Int
fn HTTP_ERR_CONNECT() -> Int
fn HTTP_ERR_SEND() -> Int
fn HTTP_ERR_TOO_LARGE() -> Int
fn HTTP_ERR_RECV() -> Int
fn http_last_error() -> Int
fn http_response_ok(response: Str) -> Bool
fn http_parse_int_from_bytes(s: Str, start: Int, end: Int) -> Int
fn rt_str_parse_int(s: Str) -> Int
fn http_sub_bytes(s: Str, start: Int, end: Int) -> Str
fn rt_str_from_char(b: Int) -> Str
fn http_is_upper(b: Int) -> Bool
fn http_to_lower(b: Int) -> Int
fn http_byte_eq_ci(a: Int, b: Int) -> Bool
fn http_url_host(url: Str) -> Str
fn http_url_port(url: Str) -> Int
fn http_url_path(url: Str) -> Str
fn http_request(method: Str, path: Str) -> Str
fn http_get(path: Str) -> Str
fn http_add_header(request: Str, name: Str, value: Str) -> Str
fn http_finalize_request(request: Str) -> Str
fn http_header(response: Str, name: Str) -> Str
fn http_content_length(response: Str) -> Int
fn http_status_code(response: Str) -> Int
fn http_status_text(response: Str) -> Str
fn http_body(response: Str) -> Str
fn http_recv_all(sock: Int) -> Str
fn http_send(request: Str, host: Str, port: Int) -> Str
fn http_client_get_with(host: Str, port: Int, path: Str) -> Str
fn http_client_post_with(host: Str, port: Int, path: Str, body: Str) -> Str
fn http_client_get(url: Str) -> Str
fn http_client_post(url: Str, body: Str) -> Str
```

### mod httpserver

```text
fn http_server_backlog() -> Int
fn http_server_timeout_ms() -> Int
fn http_server_recv_chunk() -> Int
fn http_server_max_request() -> Int
fn http_server_max_headers() -> Int
fn http_server_text_type() -> Str
fn http_server_listen(addr: Str, port: Int) -> Int
fn http_server_listen_backlog(addr: Str, port: Int, backlog: Int) -> Int
fn http_server_close(sock: Int) -> Int
fn http_server_accept(sock: Int, timeout_ms: Int) -> Int
fn http_server_accept_default(sock: Int) -> Int
fn http_server_read_request(sock: Int, maxlen: Int) -> Str
fn http_server_read_request_default(sock: Int) -> Str
fn http_server_serve(sock: Int, timeout_ms: Int, maxlen: Int) -> (Int, Str)
fn http_server_serve_default(sock: Int) -> (Int, Str)
fn http_server_request_copy(request: Str) -> Str
fn http_server_parse(request: Str, name: Str) -> (Str, Str, Str, Int, Str, Str)
fn http_server_request_line(request: Str) -> Str
fn http_server_method(request: Str) -> Str
fn http_server_path(request: Str) -> Str
fn http_server_version(request: Str) -> Str
fn http_server_header(request: Str, name: Str) -> Str
fn http_server_content_length(request: Str) -> Int
fn http_server_body(request: Str) -> Str
fn http_server_reason(status: Int) -> Str
fn http_server_response(status: Int, reason: Str, content_type: Str, body: Str) -> Str
fn http_server_response_text(status: Int, reason: Str, body: Str) -> Str
fn http_server_ok(body: Str) -> Str
fn http_server_not_found(body: Str) -> Str
fn http_server_send(sock: Int, response: Str) -> Int
fn http_server_respond(sock: Int, status: Int, reason: Str, body: Str) -> Int
fn http_server_respond_ok(sock: Int, body: Str) -> Int
fn http_server_respond_not_found(sock: Int, body: Str) -> Int
```

### mod ini (*next release*)

```text
fn ini_has(text: Str, section: Str, key: Str) -> Bool
fn ini_get(text: Str, section: Str, key: Str, fallback: Str) -> Str
fn ini_get_int(text: Str, section: Str, key: Str, fallback: Int) -> Int
fn ini_set(text: Str, section: Str, key: Str, value: Str) -> Str
```

### mod json

```text
fn json_null(arena: Ptr<Int>, wp: Int) -> Int
fn json_bool_val(arena: Ptr<Int>, wp: Int, b: Bool) -> Int
fn json_int_val(arena: Ptr<Int>, wp: Int, n: Int) -> Int
fn json_num_text(arena: Ptr<Int>, wp: Int, s: Str) -> Int
fn json_str_val(arena: Ptr<Int>, wp: Int, s: &Str) -> Int
fn json_arr_start(arena: Ptr<Int>, wp: Int) -> Int
fn json_obj_start(arena: Ptr<Int>, wp: Int) -> Int
fn json_tag(arena: Ptr<Int>, offset: Int) -> Int
fn json_as_bool(arena: Ptr<Int>, offset: Int) -> Bool
fn json_as_int(arena: Ptr<Int>, offset: Int) -> Int
fn json_num_str(arena: Ptr<Int>, offset: Int) -> Str
fn json_as_str(arena: Ptr<Int>, offset: Int) -> Str
fn json_arr_len(arena: Ptr<Int>, offset: Int) -> Int
fn json_arr_get(arena: Ptr<Int>, arr_off: Int, idx: Int) -> Int
fn json_obj_len(arena: Ptr<Int>, offset: Int) -> Int
fn json_obj_get_key(arena: Ptr<Int>, obj_off: Int, idx: Int) -> Str
fn json_obj_get_val(arena: Ptr<Int>, obj_off: Int, idx: Int) -> Int
fn json_parse_in(input: Str, arena: Ptr<Int>, slots: Int) -> Int
fn json_parse(input: Str, arena: Ptr<Int>) -> Int
fn json_to_str(arena: Ptr<Int>, offset: Int) -> Str
```

### mod logging

```text
fn log_level_debug() -> Int
fn log_level_info() -> Int
fn log_level_warning() -> Int
fn log_level_error() -> Int
fn log_level_critical() -> Int
fn log_level_name(level: Int) -> Str
fn log_level_from_name(name: Str) -> Int
fn log_set_level(level: Int) -> Int
fn log_get_level() -> Int
fn log_set_level_name(name: Str) -> Int
fn log_enabled(level: Int) -> Bool
fn log_log(level: Int, msg: Str) -> Int
fn log_debug(msg: Str) -> Int
fn log_info(msg: Str) -> Int
fn log_warning(msg: Str) -> Int
fn log_error(msg: Str) -> Int
fn log_critical(msg: Str) -> Int
```

### mod math

```text
fn math_pi() -> Float
fn math_e() -> Float
fn math_tau() -> Float
fn math_sqrt2() -> Float
fn math_ln2() -> Float
fn math_ln10() -> Float
fn math_inf() -> Float
fn math_abs(n: Int) -> Int
fn math_min(a: Int, b: Int) -> Int
fn math_max(a: Int, b: Int) -> Int
fn math_clamp(v: Int, lo: Int, hi: Int) -> Int
fn math_sign(n: Int) -> Int
fn math_pow(base: Int, exp: Int) -> Int
fn math_factorial(n: Int) -> Int
fn math_isqrt(n: Int) -> Int
fn math_gcd(a: Int, b: Int) -> Int
fn math_lcm(a: Int, b: Int) -> Int
fn math_popcount(n: Int) -> Int
fn math_is_power_of_two(n: Int) -> Bool
fn math_next_power_of_two(n: Int) -> Int
fn math_int_to_float(n: Int) -> Float
fn math_float_to_int(f: Float) -> Int
fn math_float_abs(f: Float) -> Float
fn math_float_min(a: Float, b: Float) -> Float
fn math_float_max(a: Float, b: Float) -> Float
fn math_float_sign(f: Float) -> Float
fn math_float_floor(f: Float) -> Float
fn math_float_ceil(f: Float) -> Float
fn math_float_round(f: Float) -> Float
fn math_float_trunc(f: Float) -> Float
fn math_float_pow(base: Float, exp: Float) -> Float
fn math_float_sqrt(n: Float) -> Float
fn math_float_ln(x: Float) -> Float
fn math_float_log2(x: Float) -> Float
fn math_float_log10(x: Float) -> Float
fn math_float_log(base: Float, x: Float) -> Float
fn math_float_exp(x: Float) -> Float
fn math_float_sin(x: Float) -> Float
fn math_float_cos(x: Float) -> Float
fn math_float_tan(x: Float) -> Float
fn math_float_asin(x: Float) -> Float
fn math_float_acos(x: Float) -> Float
fn math_float_atan(x: Float) -> Float
fn math_float_atan2(y: Float, x: Float) -> Float
fn math_float_sinh(x: Float) -> Float
fn math_float_cosh(x: Float) -> Float
fn math_float_tanh(x: Float) -> Float
fn math_lerp(a: Float, b: Float, t: Float) -> Float
fn math_inverse_lerp(a: Float, b: Float, v: Float) -> Float
fn math_remap(value: Float, in_min: Float, in_max: Float, out_min: Float, out_max: Float) -> Float
fn math_degrees(rad: Float) -> Float
fn math_radians(deg: Float) -> Float
fn math_approximately_equal(a: Float, b: Float, epsilon: Float) -> Bool
```

### mod network

```text
fn AF_INET() -> Int
fn SOCK_STREAM() -> Int
fn SOCK_DGRAM() -> Int
fn IPPROTO_TCP() -> Int
fn IPPROTO_UDP() -> Int
fn SD_RECEIVE() -> Int
fn SD_SEND() -> Int
fn SD_BOTH() -> Int
fn net_init() -> Int
fn net_cleanup() -> Int
fn net_last_error() -> Int
fn net_set_last_error(code: Int) -> Int
fn net_tcp_socket() -> Int
fn net_udp_socket() -> Int
fn net_socket(af: Int, ty: Int, proto: Int) -> Int
fn net_connect(sock: Int, addr: Str, port: Int) -> Int
fn net_bind(sock: Int, addr: Str, port: Int) -> Int
fn net_listen(sock: Int, backlog: Int) -> Int
fn net_accept(sock: Int) -> Int
fn net_send(sock: Int, data: Str) -> Int
fn net_recv(sock: Int, maxlen: Int) -> Str
fn net_sendto(sock: Int, data: Str, addr: Str, port: Int) -> Int
fn net_recvfrom(sock: Int, maxlen: Int) -> Str
fn net_sender_ip() -> Str
fn net_sender_port() -> Int
fn net_close(sock: Int) -> Int
fn net_shutdown(sock: Int, how: Int) -> Int
fn net_resolve(host: Str, port: Int) -> Str
fn net_free_resolve()
fn net_hostname() -> Str
fn net_htons(value: Int) -> Int
fn net_ntohs(value: Int) -> Int
fn net_is_valid_socket(sock: Int) -> Bool
fn net_is_ok(result: Int) -> Bool
fn net_dial(addr: Str, port: Int) -> Int
fn net_listen_on(addr: Str, port: Int, backlog: Int) -> Int
fn net_pollin() -> Int
fn net_pollout() -> Int
fn net_would_block_code() -> Int
fn net_would_block() -> Bool
fn net_set_nonblocking(sock: Int, on: Int) -> Int
fn net_poll(fds: Ptr<Int>, count: Int, timeout_ms: Int) -> Int
fn net_poll_alloc(count: Int) -> Ptr<Int>
fn net_poll_set(fds: Ptr<Int>, i: Int, sock: Int, events: Int)
fn net_poll_events(fds: Ptr<Int>, i: Int) -> Int
fn net_poll_revents(fds: Ptr<Int>, i: Int) -> Int
fn net_wait_readable(sock: Int, timeout_ms: Int) -> Int
fn net_wait_writable(sock: Int, timeout_ms: Int) -> Int
fn net_can_read(sock: Int) -> Bool
fn net_can_write(sock: Int) -> Bool
fn net_timeout_code() -> Int
fn net_timeout_ms(timeout_ms: Int) -> Int
fn net_socket_error(sock: Int) -> Int
fn net_recv_timeout(sock: Int, maxlen: Int, timeout_ms: Int) -> Str
fn net_connect_timeout(sock: Int, addr: Str, port: Int, timeout_ms: Int) -> Int
```

### mod process

```text
fn process_run(cmd: Str) -> Int
fn process_run_input(cmd: Str, input: Str) -> Int
fn process_stdout() -> Str
fn process_stderr() -> Str
fn process_stdout_len() -> Int
fn process_stderr_len() -> Int
fn process_id() -> Int
fn process_is_valid_cmd(cmd: Str) -> Bool
fn process_run_ok(cmd: Str) -> Bool
fn process_has_output(cmd: Str) -> Bool
```

### mod random

```text
fn random_seed(seed: Int)
fn random_next() -> Int
fn random_int(min: Int, max: Int) -> Int
fn random_bool() -> Int
fn random_byte() -> Int
fn random_float_bits() -> Int
fn random_choice(count: Int) -> Int
fn random_shuffle_3(a: Int, b: Int, c: Int) -> Int
fn random_uniform_check(n: Int) -> Int
fn random_bit_count(n: Int) -> Int
```

### mod re

```text
fn re_is_match(pat: Str, text: Str) -> (Bool, Str)
fn re_search(pat: Str, text: Str) -> (Int, Str)
fn re_match_end(pat: Str, text: Str) -> (Int, Str)
fn re_full_match(pat: Str, text: Str) -> (Bool, Str)
fn re_find(pat: Str, text: Str) -> (Int, Int, Str)
fn re_count(pat: Str, text: Str) -> (Int, Str)
fn re_find_all(pat: Str, text: Str) -> (Vec<Int>, Str)
fn re_split(pat: Str, text: Str) -> (Vec<Str>, Str)
fn re_replace(pat: Str, text: Str, repl: Str) -> Str
fn re_replace_first(pat: Str, text: Str, repl: Str) -> Str
```

### mod sqlite

```text
fn sql_new() -> Str
fn sql_free(db: Str)
fn sql_in_transaction(db: Str) -> (Bool, Str)
fn sql_exec(db: Str, sql: Str) -> (Str, Str)
fn sql_rows(db: Str, table: Str) -> (Int, Str)
fn sql_has_table(db: Str, name: Str) -> (Bool, Str)
fn sql_tables(db: Str) -> (Str, Str)
fn sql_quote(s: Str) -> Str
fn sql_field(line: Str, index: Int) -> Str
```

### mod strings

```text
fn str_cmp(a: Str, b: Str) -> Int
fn str_index_of(s: Str, sub: Str) -> (Int, Str)
fn str_last_index_of(s: Str, sub: Str) -> (Int, Str)
fn str_contains(s: Str, sub: Str) -> (Bool, Str)
fn str_starts_with(s: Str, prefix: Str) -> (Bool, Str)
fn str_ends_with(s: Str, suffix: Str) -> (Bool, Str)
fn str_count(s: Str, sub: Str) -> (Int, Str)
fn str_is_numeric(s: Str) -> (Bool, Str)
fn str_is_alpha(s: Str) -> (Bool, Str)
fn str_is_alphanumeric(s: Str) -> (Bool, Str)
fn str_sub(s: Str, start_in: Int, end_in: Int) -> Str
fn str_trim(s: Str) -> Str
fn str_trim_start(s: Str) -> Str
fn str_trim_end(s: Str) -> Str
fn str_to_upper(s: Str) -> Str
fn str_to_lower(s: Str) -> Str
fn str_repeat(s: Str, count: Int) -> Str
fn str_pad_left(s: Str, target_len: Int, pad_byte: Int) -> Str
fn str_pad_right(s: Str, target_len: Int, pad_byte: Int) -> Str
fn str_reverse(s: Str) -> Str
fn str_replace(s: Str, old: Str, new: Str) -> Str
fn str_replace_all(s: Str, old: Str, new: Str) -> Str
fn str_join_2(a: Str, b: Str) -> Str
fn str_join_3(a: Str, b: Str, c: Str) -> Str
fn str_split(s: Str, delim: Str) -> Vec<Str>
fn str_join(parts: Vec<Str>, delim: Str) -> Str
fn str_char_at(s: Str, index: Int) -> (Int, Str)
fn str_is_space(b: Int) -> Bool
fn str_parse_int(s: Str) -> (Int, Bool)
fn str_parse_float(s: Str) -> (Float, Bool)
```

### mod tasks

```text
fn task_pending() -> Int
fn task_run() -> Int
fn task_stop()
fn task_await(handle: Int) -> Int
```

### mod threads

```text
fn thread_spawn(f, arg: Ptr<Int>) -> Int
fn thread_join(handle: Int) -> Int
fn thread_self() -> Int
fn lock_new() -> Int
fn lock_acquire(lock: Int)
fn lock_release(lock: Int)
fn lock_free(lock: Int)
```

### mod time

```text
fn time_now() -> Int
fn time_millis() -> Int
fn time_ticks() -> Int
fn time_freq() -> Int
fn duration_ms(start_ticks: Int, end_ticks: Int) -> Int
fn duration_us(start_ticks: Int, end_ticks: Int) -> Int
fn time_year(ts: Int) -> Int
fn time_month(ts: Int) -> Int
fn time_day(ts: Int) -> Int
fn time_hour(ts: Int) -> Int
fn time_minute(ts: Int) -> Int
fn time_second(ts: Int) -> Int
fn time_weekday(ts: Int) -> Int
fn time_is_leap_year(year: Int) -> Int
fn time_days_in_month(year: Int, month: Int) -> Int
fn time_diff(ts1: Int, ts2: Int) -> Int
fn time_add(ts: Int, seconds: Int) -> Int
fn time_format(ts: Int) -> Str
fn time_pad4(n: Int) -> Str
fn time_byte_str(b: Int) -> Str
fn time_month_name(m: Int) -> Str
fn time_month_abbr(m: Int) -> Str
fn time_weekday_name(w: Int) -> Str
fn time_weekday_abbr(w: Int) -> Str
fn time_strftime_directive(ts: Int, c: Int) -> Str
fn time_strftime(ts: Int, fmt: Str) -> Str
fn time_digits(hi: Int, lo: Int) -> Int
fn time_days_from_civil(y0: Int, m: Int, d: Int) -> Int
fn time_epoch(y: Int, mo: Int, d: Int, h: Int, mi: Int, s: Int) -> Int
fn time_strptime(s: Str, fmt: Str) -> (Int, Bool)
fn time_zone_offset() -> Int
fn time_local(ts: Int) -> Int
```

### mod tls

```text
fn tls_connect(host: Str, port: Int, ca_path: Str, out_err: Ptr<Int>) -> Ptr<Int>
fn tls_status(h: Ptr<Int>) -> Int
fn tls_err(h: Ptr<Int>) -> Int
fn tls_cipher(h: Ptr<Int>) -> Int
fn tls_send(h: Ptr<Int>, data: Str) -> Int
fn tls_recv(h: Ptr<Int>, maxlen: Int) -> Str
fn tls_close(h: Ptr<Int>) -> Int
fn https_client_get_with(host: Str, port: Int, path: Str, ca_path: Str) -> Str
fn https_client_get(url: Str, ca_path: Str) -> Str
```

### mod ui (*next release*)

```text
fn ui_window(title: Str, width: Int, height: Int) -> Int
fn ui_label(win: Int, id: Int, x: Int, y: Int, width: Int, height: Int, text: Str) -> Int
fn ui_button(win: Int, id: Int, x: Int, y: Int, width: Int, height: Int, text: Str, on_click) -> Int
fn ui_set_text(win: Int, id: Int, text: Str) -> Int
fn ui_checkbox(win: Int, id: Int, x: Int, y: Int, width: Int, height: Int, text: Str, on_change) -> Int
fn ui_checked(win: Int, id: Int) -> Int
fn ui_set_checked(win: Int, id: Int, on: Int) -> Int
fn ui_progress(win: Int, id: Int, x: Int, y: Int, width: Int, height: Int) -> Int
fn ui_set_progress(win: Int, id: Int, percent: Int) -> Int
fn ui_textbox(win: Int, id: Int, x: Int, y: Int, width: Int, height: Int, on_enter) -> Int
fn ui_input(win: Int, id: Int) -> Str
fn ui_set_input(win: Int, id: Int, text: Str) -> Int
fn ui_timer(win: Int, id: Int, milliseconds: Int, on_tick) -> Int
fn ui_list(win: Int, id: Int, x: Int, y: Int, width: Int, height: Int, on_select) -> Int
fn ui_list_add(win: Int, id: Int, text: Str) -> Int
fn ui_list_clear(win: Int, id: Int) -> Int
fn ui_list_selected(win: Int, id: Int) -> Int
fn ui_list_len(win: Int, id: Int) -> Int
fn ui_tray(win: Int, tip: Str, on_event) -> Int
fn ui_tray_tip(win: Int, tip: Str) -> Int
fn ui_notify(win: Int, title: Str, text: Str) -> Int
fn ui_tray_remove(win: Int) -> Int
fn ui_start_hidden(win: Int) -> Int
fn ui_hide(win: Int) -> Int
fn ui_show(win: Int) -> Int
fn ui_close(win: Int) -> Int
fn ui_popup(win: Int, x: Int, y: Int) -> Int
fn ui_popup_at_cursor(win: Int) -> Int
fn ui_run(win: Int) -> Int
fn ui_free(win: Int)
```

### mod winreg (*next release*)

```text
fn reg_hkcu() -> Int
fn reg_hklm() -> Int
fn reg_get_str(root: Int, key: Str, name: Str, fallback: Str) -> Str
fn reg_get_int(root: Int, key: Str, name: Str, fallback: Int) -> Int
fn reg_set_str(root: Int, key: Str, name: Str, value: Str) -> Int
fn reg_set_int(root: Int, key: Str, name: Str, value: Int) -> Int
fn reg_delete_value(root: Int, key: Str, name: Str) -> Int
fn reg_delete_key(root: Int, key: Str) -> Int
```

### mod zip

```text
fn zip_new() -> Ptr<Int>
fn zip_new_level(level: Int) -> Ptr<Int>
fn zip_free(arc: Ptr<Int>)
fn zip_count(arc: Ptr<Int>) -> Int
fn zip_add(arc: Ptr<Int>, name: Str, data: Str) -> Ptr<Int>
fn zip_add_stored(arc: Ptr<Int>, name: Str, data: Str) -> Ptr<Int>
fn zip_add_dir(arc: Ptr<Int>, name: Str) -> Ptr<Int>
fn zip_finish(arc: Ptr<Int>) -> Str
fn zip_read_count(data: Str) -> (Int, Str)
fn zip_list(data: Str) -> Vec<Str>
fn zip_entry_name(data: Str, index: Int) -> (Str, Int)
fn zip_entry_size(data: Str, index: Int) -> (Int, Str)
fn zip_entry_is_dir(data: Str, index: Int) -> (Bool, Str)
fn zip_is_safe_path(name: Str) -> Bool
fn zip_entry_data(data: Str, index: Int) -> (Str, Int)
fn zip_entry_data_by_name(data: Str, name: Str) -> (Str, Int)
fn zip_extract_all(data: Str, dest: Str) -> Int
fn zip_extract_entry(data: Str, index: Int, dest: Str) -> Int
```

### mod zlib

```text
fn zlib_adler32(data: Str) -> (Int, Str)
fn zlib_crc32(data: Str) -> (Int, Str)
fn deflate_raw(data: Str, level: Int) -> Str
fn inflate_raw(data: Str) -> (Str, Int)
fn zlib_compress(data: Str, level: Int) -> Str
fn zlib_decompress(data: Str) -> (Str, Int)
fn gzip_compress(data: Str, level: Int) -> Str
fn gzip_decompress(data: Str) -> (Str, Int)
```

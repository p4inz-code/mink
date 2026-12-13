//! The runtime ABI: the contract between generated code and the MINK
//! runtime.
//!
//! Every native image embeds a small runtime (see
//! `src/backend/emit/runtime.rs`) that provides initialization, the
//! deterministic heap, and error/exit handling. The ABI below is the
//! single source of truth for the machine-level layout; the backend
//! emitter and the reference allocator both read these constants, so the
//! Rust-side specification and the emitted machine code cannot drift.
//!
//! ## Calling convention
//!
//! Generated code calls runtime services exactly like MINK functions (the
//! same convention used between MINK functions, see
//! `docs/implementation/NATIVE_BACKEND_IMPLEMENTATION.md`):
//!
//! - arguments are pushed on the stack rightmost-first, one 64-bit word
//!   each;
//! - the callee reads argument `i` at `[rbp + 16 + 8 * i]`;
//! - the result is returned in `rax`;
//! - the stack stays 16-byte aligned at every `call` (the emitter inserts
//!   padding when an odd number of argument words is pushed);
//! - `rbp`/`rsp` are the only callee-saved registers.
//!
//! Runtime-internal helpers (error reporting, output thunks) use a private
//! register convention documented in `src/backend/emit/runtime.rs`.
//!
//! ## The heap
//!
//! The heap is a fixed-size arena in the image's `.bss` section (zero-
//! filled by the loader, so the runtime state starts deterministic):
//!
//! - blocks are 16-byte aligned, sizes are rounded up to 16;
//! - allocation is a validated bump allocator with an address-ordered free
//!   list: a reused block is split at the requested size (the remainder
//!   returns to the list) and a freed block coalesces with an adjacent free
//!   block, so released capacity is never lost to a smaller request;
//! - every live allocation is recorded in a bounded liveness table
//!   ([`MAX_LIVE_ALLOCS`] entries); invalid operations are detected
//!   against the table and reported as runtime errors (`E-R02`…`E-R08`);
//! - on Windows the heap continues past the `.bss` prefix into a lazily
//!   reserved, chunk-committed growth region up to [`HEAP_MAX_BYTES`], and
//!   the heap is exhausted when the bump cursor would cross that limit
//!   (`E-R02`).
//!
//! ## Process lifecycle
//!
//! The entry stub captures the process-entry stack pointer, calls
//! [`RuntimeService::Init`](crate::backend::RuntimeService::Init), calls
//! `main`, then calls the exit service with `main`'s result. The exit
//! service verifies that no live allocations remain (a leak is `E-R06`)
//! and terminates by restoring the captured stack pointer and returning —
//! the loader turns the result into the process exit code. Runtime errors
//! terminate with exit code [`EXIT_CODE_BASE`]` + error number` after
//! writing a structured diagnostic to stderr.

/// The size of one machine word in bytes.
pub const WORD_SIZE: u64 = 8;

/// The alignment (and minimum rounded size) of every heap allocation.
pub const ALLOC_ALIGNMENT: u64 = 16;

/// The size of the runtime heap arena that lives in the image's `.bss`
/// section, in bytes. This is the initial, pre-committed part of the
/// Windows heap; allocations that fit here need no operating-system
/// interaction (Session 125).
// 4 MiB .bss prefix. The HTTP receive path buffers up to `MAX_BODY`
// (1 MiB) plus framing slack and copies it once into an exact-length
// result, so the prefix must hold roughly twice a maximum body plus live
// network chunks; the original 1 MiB arena could not fit even one such
// buffer. Everything beyond the prefix is committed on demand from the
// growth region (see [`HEAP_MAX_BYTES`]).
pub const HEAP_BSS_BYTES: u64 = 4 * 1024 * 1024;

/// The maximum size of the Windows heap, in bytes: the `.bss` prefix plus
/// the growth region. The growth region is reserved lazily on first use
/// (one `VirtualAlloc(MEM_RESERVE)` of [`HEAP_GROWTH_RESERVE`] bytes) and
/// committed on demand in [`HEAP_COMMIT_CHUNK`]-sized steps, so a program
/// only pays for the memory it actually allocates. A bump that would
/// cross this limit is `E-R02`; a failed commit is also `E-R02`, so
/// allocation failure stays diagnosable.
pub const HEAP_MAX_BYTES: u64 = 1024 * 1024 * 1024;

/// The reserved-but-uncommitted growth region, in bytes (everything above
/// the `.bss` prefix).
pub const HEAP_GROWTH_RESERVE: u64 = HEAP_MAX_BYTES - HEAP_BSS_BYTES;

/// The commit granularity of the growth region, in bytes. A bump that
/// crosses the committed frontier commits at least this much.
pub const HEAP_COMMIT_CHUNK: u64 = 1024 * 1024;

/// The per-stream capacity of the stdio capture region, in bytes. The
/// region is three consecutive windows of this size (stdin, stdout,
/// stderr); each window holds an 8-byte length prefix followed by data.
/// Reading or capturing past the window is a structured `E-R02` — never a
/// silent truncation.
pub const STDIO_CAPTURE_WINDOW_BYTES: u64 = 8 * 1024 * 1024;

/// The total size of the stdio capture region (three windows).
pub const STDIO_CAPTURE_BYTES: u64 = STDIO_CAPTURE_WINDOW_BYTES * 3;

/// The maximum number of simultaneously live allocations. The liveness
/// table is a fixed-size array, so the bound is part of the ABI.
///
/// Raised from 256 to 1024 in Session 101 (Wave B): a `Vec<Str>` with
/// 1000 owned string elements, or a `Map<Str, V>` with 1000 owned string
/// keys, holds that many live blobs simultaneously, and the Wave B stress
/// contract requires 1000+ entry collections. The table costs 1024 × 24
/// bytes of `.bss` (24 KiB), which is negligible against the 4 MiB arena.
pub const MAX_LIVE_ALLOCS: usize = 1024;

/// The size of one liveness-table entry: (address `u64`, size `u64`,
/// live-and-generation `u64`).
///
/// The third word carries the live flag in its low byte and the blocking
/// generation of the current occupant in its high half (Session 197). The
/// generation is what makes a stale `Vec`/`Map`/`Set` handle distinguishable
/// from a new object that reuses the same block: see [`HANDLE_GENERATION_SHIFT`].
pub const LIVE_ENTRY_BYTES: u64 = 24;

/// The bytes of the liveness table (all entries).
pub const LIVE_TABLE_BYTES: u64 = MAX_LIVE_ALLOCS as u64 * LIVE_ENTRY_BYTES;

/// Bit shift of the generation inside a live entry's third word.
///
/// Entry `+16` is `(generation << LIVE_ENTRY_GENERATION_SHIFT) | live`;
/// the live flag is inspected as a byte at `+16`, so the two fields never
/// overlap.
pub const LIVE_ENTRY_GENERATION_SHIFT: u8 = 32;

/// Bit shift of the generation tag inside a collection handle.
///
/// A `Vec`/`Map`/`Set` handle is `(generation << HANDLE_GENERATION_SHIFT) |
/// address`. Windows x86-64 user-mode addresses occupy the low 47 bits, so
/// bits 48..63 are free for the tag and a 48-bit mask recovers the address.
/// Handles are opaque words: the runtime is the only component that
/// dereferences them, and it always strips the tag first (Session 197).
pub const HANDLE_GENERATION_SHIFT: u8 = 48;

/// Mask that recovers the address from a collection handle.
pub const HANDLE_ADDRESS_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;

/// Generation counter width, in bits (the tag field above).
///
/// A freed block whose generation reaches `0xFFFF` is retired rather than
/// reused (Session 204): generation 0 is never issued, so a stale handle
/// cannot alias a later occupant. Retirement costs one block per 65,536
/// reuses of a block and leaves the handle encoding unchanged.
pub const HANDLE_GENERATION_BITS: u32 = 16;

/// The exit code base for runtime errors: a runtime error with number `n`
/// terminates the process with exit code [`EXIT_CODE_BASE`]` + n`.
pub const EXIT_CODE_BASE: u64 = 100;

/// The stack frame of every generated function: the return address and the
/// saved `rbp` occupy `[rbp]` and `[rbp + 8]`; the first argument is at
/// `[rbp + 16]`; locals live below `rbp` in a 16-byte-aligned frame.
pub mod frame {
    /// Bytes of the return address + saved `rbp` (the "argument base").
    pub const ARG_BASE: u64 = 16;
}

/// The offsets of the runtime state within the `.bss` section. The state
/// is zero-initialized by the loader; only position-dependent values
/// (the arena base) are written by `rt_init`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeLayout {
    /// Process-entry stack pointer, captured by the entry stub.
    pub entry_rsp: u64,
    /// Head of the free list (an absolute address, or 0 when empty). The
    /// list is intrusive (each free block stores its successor at `+0` and
    /// its size at `+8`) and ordered by ascending address, so a freed block
    /// can be coalesced with its address neighbours.
    pub free_head: u64,
    /// The bump cursor: committed bytes from the arena base. Zero-initialized.
    pub cursor: u64,
    /// Cached stdout handle (0 = not fetched yet).
    pub stdout_handle: u64,
    /// Cached stderr handle (0 = not fetched yet).
    pub stderr_handle: u64,
    /// Scratch slot for `WriteFile`'s bytes-written count.
    pub bytes_written: u64,
    /// Scratch buffer for decimal conversion in the Linux runtime's
    /// `rt_print_int`/`rt_str_from_int` paths (32 bytes). The Windows print
    /// paths build their text in per-call stack scratch and leave this cell
    /// unused, so concurrent printing cannot collide in it.
    pub print_buf: u64,
    /// Scratch words for `rt_print_float`'s exact big-integer expansion
    /// (40 u64 words = 320 bytes; `f * 5^1074` needs 2548 bits).
    pub dtoa_words: u64,
    /// Scratch digits for `rt_print_float`: the exact decimal expansion
    /// (up to 767 digits, stored one byte each).
    pub dtoa_digits: u64,
    /// Start of the image's immutable string-data region (an absolute
    /// address, written by `rt_init`). String blobs (length prefix + UTF-8
    /// bytes) live here; the bounds let the string intrinsics validate
    /// literal strings and distinguish them from heap blobs.
    pub str_data_start: u64,
    /// One past the end of the image's immutable string-data region.
    pub str_data_end: u64,
    // --- Process output storage (Session 59) ---
    /// Pointer to last process stdout (BSS Str, or 0).
    pub proc_stdout_ptr: u64,
    /// Length of last process stdout.
    pub proc_stdout_len: u64,
    /// Pointer to last process stderr (BSS Str, or 0).
    pub proc_stderr_ptr: u64,
    /// Length of last process stderr.
    pub proc_stderr_len: u64,
    /// The heap arena, 16-byte aligned.
    pub arena: u64,
    /// The liveness table: `MAX_LIVE_ALLOCS` entries of
    /// `LIVE_ENTRY_BYTES` bytes each.
    pub table: u64,
    /// Fixed BSS buffer for process stdout [len:u64][bytes;4088].
    pub stdout_buf: u64,
    /// Fixed BSS buffer for process stderr [len:u64][bytes;4088].
    pub stderr_buf: u64,
    // --- Networking (Session 67) ---
    /// Winsock2 initialized flag.
    pub wsa_initialized: u64,
    /// ws2_32.dll handle from LoadLibraryA.
    pub ws2_dll_handle: u64,
    /// Function pointer table for ws2_32 functions (17 × 8 = 136 bytes).
    pub net_func_table: u64,
    /// Buffer for received data [len:u64][bytes;4088].
    pub recv_buf: u64,
    // --- Crypto (Session 71) ---
    /// bcryptprimitives.dll handle from LoadLibraryA.
    pub bcrypt_dll_handle: u64,
    /// Function pointer table for bcrypt functions (3 × 8 = 24 bytes).
    pub crypto_func_table: u64,
    // --- Random (Session 73) ---
    /// xorshift64* PRNG state (8 bytes).
    pub rng_state: u64,
    // --- Environment (Session 73) ---
    /// Simple env key-value storage (4096 bytes).
    pub env_storage: u64,
    /// Pointer to the process environment array (Linux: envp from initial stack).
    pub env_ptr: u64,
    // --- Session 99: Windows Wave A tranche 1 ---
    /// argv parse complete flag (1 when `argv_table` is populated).
    pub argv_ready: u64,
    /// Number of parsed arguments (excluding the executable name).
    pub argv_count: u64,
    /// argv table: 64 entries of (offset-into-arg_data u64, length u64).
    pub argv_table: u64,
    /// Copy area for parsed argument bytes (4096 bytes).
    pub arg_data: u64,
    /// Fixed BSS buffer for stdin reads [len:u64][bytes;65528].
    pub stdin_buf: u64,
    /// Redirect owner for `rt_str_from_float`: the arming thread's id, or 0
    /// when disarmed. The write thunk appends into `float_sink` instead of
    /// the console only for that thread (Session 143), so a concurrent
    /// print on another thread is not swallowed by the formatter's sink.
    pub write_redirect: u64,
    /// Float-to-string sink buffer (80 bytes; trailing CRLF stripped).
    pub float_sink: u64,
    /// Fail-site location id (Session 100, R06): set by generated code
    /// immediately before an operation that can raise a runtime error (a
    /// generated bounds check or a runtime-intrinsic call), read by
    /// `rt_fail` to print the embedded source location. `0` means no
    /// location is recorded (every error path that is not tied to one
    /// user operation — e.g. the exit-time leak scan — clears the cell
    /// first).
    pub fail_loc: u64,
    /// Runtime-wide spin lock (Session 112) guarding the shared heap
    /// cursor, free list and liveness table. `0` is unlocked; the value
    /// is otherwise irrelevant. Only the allocator and the raw memory
    /// accessors take it, and none of them nests, so it is a plain
    /// (non-recursive) acquire/test-and-set spin lock. The lock word is
    /// stored in `.bss`, so it starts zeroed.
    pub rt_lock: u64,
    // --- Non-blocking I/O (Session 113, S63) ---
    /// Lazily resolved `WSAPoll` entry point (0 until first use).
    pub net_poll_fn: u64,
    /// Lazily resolved `ioctlsocket` entry point (0 until first use).
    pub net_ioctl_fn: u64,
    /// Scratch area for the NUL-terminated import names the two lazy
    /// resolvers above pass to `GetProcAddress` (2 * 32 bytes).
    pub net_name_buf: u64,
    // --- Async / event loop (Session 114, R20/S73) ---
    /// The process-global task loop, a 32-byte struct:
    /// `+0` lock (spin lock guarding `count`), `+8` outstanding-task count,
    /// `+16` stop flag, `+24` completion semaphore handle (0 = not created).
    /// A task runs on a real OS thread; its completion releases one
    /// semaphore token. `rt_task_await`/`rt_task_run` consume tokens.
    pub task_loop: u64,
    // --- Session 125: growable heap (Windows) ---
    /// Base address of the lazily reserved growth region (0 until the
    /// first allocation that crosses [`HEAP_BSS_BYTES`]). Reserved with
    /// `VirtualAlloc(MEM_RESERVE)` and committed in chunks.
    pub heap_base: u64,
    /// Bytes of the growth region committed so far.
    pub heap_committed: u64,
    // --- Session 125: extended ws2_32 function table ---
    /// Second function-pointer table for ws2_32 entry points added after
    /// Session 67: `WSASetLastError`, `getsockopt`, `sendto`, `recvfrom`
    /// (4 × 8 = 32 bytes). Keeping it separate leaves every earlier BSS
    /// offset unchanged.
    pub net_func_table2: u64,
    /// Base of the stdio capture region (Windows): one lazily reserved and
    /// committed 24 MiB block holding three [`STDIO_CAPTURE_WINDOW_BYTES`]
    /// windows — stdin, captured stdout, captured stderr, in that order —
    /// so large standard I/O and process capture no longer hit the old
    /// fixed 4 KiB/64 KiB buffers. 0 until the first use. The region is
    /// runtime-owned scratch: it is not part of the heap liveness table,
    /// and callers receive copies (stdin) or borrowed views (process
    /// output).
    pub stdio_capture_base: u64,
    /// The `sockaddr_in` of the datagram sender of the last `rt_net_recvfrom`
    /// call (16 bytes), written by `recvfrom` itself. `rt_net_sender_ip` and
    /// `rt_net_sender_port` read it; before the first datagram the family word
    /// is zero, which both accessors report as "no sender". Appended last so
    /// every earlier BSS offset is unchanged.
    pub net_sender_sockaddr: u64,
    // --- Session 144: per-thread runtime scratch ---
    /// One per-thread word exposed by `rt_thread_local_get/set`. On Windows
    /// it holds `TlsAlloc()`'s index + 1 (0 = not allocated); `rt_init`
    /// allocates the slot once, before `main`, so the first access cannot
    /// race. On Linux — whose runtime is frozen and has no thread-local
    /// mechanism — it holds the value itself, i.e. the pair is one
    /// process-global word. Appended last so every earlier BSS offset is
    /// unchanged.
    pub tls_slot: u64,
    /// Fast-path hint for [`BSS::table`] validation: the byte offset of the
    /// liveness entry that last validated a heap string (Session 280). A
    /// string access (`rt_str_byte`, `rt_str_set_byte`, `rt_str_len`, …)
    /// otherwise scans all 1024 liveness entries to prove the pointer is a
    /// live block start, which makes byte-wise buffer building quadratic in
    /// the string length. The hint is re-checked (entry still live, still
    /// holding this exact address) before it is trusted, so a freed or
    /// reused block can never be validated from a stale hint; without a hint
    /// the full scan runs and re-arms it. Purely a cache — zero is a valid
    /// "no hint" value because no live block starts at address 0.
    pub str_validate_slot: u64,
    /// The address the hint above was armed with.
    pub str_validate_start: u64,
    // --- Callbacks (MINK 1.1) ---
    /// The callback table: 16 slots of 16 bytes, `+0` the MINK function to call (0 = the slot is free) and
    /// `+8` its argument count. `rt_callback` fills a slot and hands back the address of the matching thunk;
    /// `rt_callback_free` empties it. Appended last so every earlier BSS offset is unchanged.
    pub callback_table: u64,
    /// Whether the program can have more than one thread running its code: 0 until `rt_thread_spawn`, `rt_task_spawn` or
    /// `rt_callback` is first used, then 1. While it is 0 the runtime services skip their spin lock (an atomic
    /// exchange on every allocation and memory access), which is the largest cost of an array access.
    pub threaded: u64,
    /// The start of the heap block the last `rt_mem_load` or `rt_mem_store` found live (0 when none is remembered).
    /// Generated code checks an access against this block inline and skips the call into the runtime when it fits.
    pub memcache_start: u64,
    /// One past the end of that block. `rt_free` sets it to 0, so a freed block is never read through the cache.
    pub memcache_end: u64,
    /// The total `.bss` size.
    pub size: u64,
}

/// How many callbacks can be live at once.
pub const CALLBACK_SLOTS: u64 = 16;
/// The bytes of one callback slot, and of one thunk.
pub const CALLBACK_STRIDE: u64 = 16;

/// The canonical [`RuntimeLayout`] the backend emits against.
pub const BSS: RuntimeLayout = RuntimeLayout {
    entry_rsp: 0,
    free_head: 8,
    cursor: 16,
    stdout_handle: 24,
    stderr_handle: 32,
    bytes_written: 40,
    print_buf: 48,
    dtoa_words: 80,
    dtoa_digits: 400,
    str_data_start: 1424,
    str_data_end: 1432,
    // Process output storage at 1440..1472 (4 qwords)
    proc_stdout_ptr: 1440,
    proc_stdout_len: 1448,
    proc_stderr_ptr: 1456,
    proc_stderr_len: 1464,
    arena: 1488,
    table: 1488 + HEAP_BSS_BYTES,
    // Output buffers after liveness table (Session 62)
    stdout_buf: 1488 + HEAP_BSS_BYTES + LIVE_TABLE_BYTES,
    stderr_buf: 1488 + HEAP_BSS_BYTES + LIVE_TABLE_BYTES + 4096,
    // --- Networking (Session 67) ---
    wsa_initialized: 1488 + HEAP_BSS_BYTES + LIVE_TABLE_BYTES + 4096 * 2,
    ws2_dll_handle: 1488 + HEAP_BSS_BYTES + LIVE_TABLE_BYTES + 4096 * 2 + 8,
    net_func_table: 1488 + HEAP_BSS_BYTES + LIVE_TABLE_BYTES + 4096 * 2 + 16,
    recv_buf: 1488 + HEAP_BSS_BYTES + LIVE_TABLE_BYTES + 4096 * 2 + 16 + 17 * 8,
    // Crypto BSS after networking
    bcrypt_dll_handle: 1488 + HEAP_BSS_BYTES + LIVE_TABLE_BYTES + 4096 * 2 + 16 + 17 * 8 + 4096,
    crypto_func_table: 1488 + HEAP_BSS_BYTES + LIVE_TABLE_BYTES + 4096 * 2 + 16 + 17 * 8 + 4096 + 8,
    // --- Random (Session 73) ---
    rng_state: 1488 + HEAP_BSS_BYTES + LIVE_TABLE_BYTES + 4096 * 2 + 16 + 17 * 8 + 4096 + 8 + 24,
    // --- Environment (Session 73) ---
    env_storage: 1488 + HEAP_BSS_BYTES + LIVE_TABLE_BYTES + 4096 * 2 + 16 + 17 * 8 + 4096 + 8 + 24 + 8,
    env_ptr: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096,
    // --- Session 99: Windows Wave A tranche 1 ---
    // argv_ready / argv_count / argv_table(64×16) / arg_data(4096) /
    // stdin_buf(65536) / write_redirect / float_sink(80)
    argv_ready: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8,
    argv_count: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 8,
    argv_table: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16,
    arg_data: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16,
    stdin_buf: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096,
    write_redirect: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536,
    float_sink: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8,
    fail_loc: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80,
    rt_lock: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 8,
    net_poll_fn: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 16,
    net_ioctl_fn: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 24,
    net_name_buf: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 32,
    task_loop: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 96,
    heap_base: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 128,
    heap_committed: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 136,
    net_func_table2: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 144,
    stdio_capture_base: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 176,
    net_sender_sockaddr: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 184,
    tls_slot: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 200,
    str_validate_slot: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 208,
    str_validate_start: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 216,
    callback_table: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 224,
    threaded: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 224 + 256,
    memcache_start: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 224 + 256 + 8,
    memcache_end: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 224 + 256 + 16,
    size: 1488
        + HEAP_BSS_BYTES
        + LIVE_TABLE_BYTES
        + 4096 * 2
        + 16
        + 17 * 8
        + 4096
        + 8
        + 24
        + 8
        + 4096
        + 8
        + 16
        + 64 * 16
        + 4096
        + 65536
        + 8
        + 80
        + 224 + 256 + 24,
};

/// The arithmetic performed on sizes: round up to [`ALLOC_ALIGNMENT`].
pub fn align_up(size: u64, alignment: u64) -> u64 {
    debug_assert!(alignment.is_power_of_two());
    size.wrapping_add(alignment - 1) & !(alignment - 1)
}

//! Runtime intrinsics: the memory/runtime primitives MINK programs call.
//!
//! The runtime is exposed to MINK source through a small closed set of
//! intrinsic functions. They are predeclared by semantic analysis as
//! [`SymbolKind::Intrinsic`](crate::semantics::SymbolKind::Intrinsic)
//! symbols (the `rt_` names are reserved), typed by the type checker with
//! the concrete signatures in this table, lowered through HIR/MIR as
//! ordinary direct calls, and lowered by the backend to
//! [`RuntimeCall`](crate::backend::BInstKind::RuntimeCall) instructions
//! that invoke the embedded machine-level services.
//!
//! The intrinsics:
//!
//! - `rt_alloc(size: Int) -> Ptr<Int>` — allocate a 16-byte-aligned block
//!   of at least `size` bytes; returns the block's address as a typed
//!   pointer (or terminates with a runtime error);
//! - `rt_free(ptr: Ptr<Int>)` — deallocate the block at `ptr` (must be the
//!   exact start of a live allocation);
//! - `rt_mem_load(ptr: Ptr<Int>) -> Int` — load the 8-byte word at `ptr`;
//! - `rt_mem_store(ptr: Ptr<Int>, value: Int)` — store the 8-byte word
//!   `value` at `ptr`;
//! - `rt_str_alloc(size: Int) -> Str` — allocate a zero-initialized string
//!   blob of `size` bytes (a length-prefixed heap block) and return it;
//! - `rt_str_free(s: Str)` — deallocate the string blob at `s`;
//! - `rt_str_len(s: Str) -> Int` — the byte length of `s`;
//! - `rt_str_byte(s: Str, index: Int) -> Int` — the byte of `s` at
//!   `index` (0-based, bounds-checked);
//! - `rt_str_set_byte(s: Str, index: Int, value: Int)` — write the byte
//!   `value` of `s` at `index` (heap strings only; immutable literals are
//!   rejected);
//! - `rt_print_str(s: Str)` — write the bytes of `s` plus a newline to
//!   stdout;
//! - `rt_exit(code: Int)` — terminate the process with exit code `code`
//!   after verifying there are no leaks;
//! - `rt_print_int(value: Int)` — write the decimal representation of
//!   `value` plus a newline to stdout;
//! - `rt_print_float(value: Float)` — write the decimal representation of
//!   `value` plus a newline to stdout (session 24: exact
//!   17-significant-digit expansion, fixed or scientific, with
//!   `Inf`/`NaN`/`-0` forms);
//! - `rt_print_char(value: Char)` — write the single byte of `value` plus
//!   a newline to stdout;
//! - `rt_str_concat(a: Str, b: Str) -> Str` — allocate a new string
//!   containing the bytes of `a` followed by the bytes of `b`;
//! - `rt_str_eq(a: Str, b: Str) -> Bool` — byte-for-byte comparison,
//!   returning true when both strings have equal length and content;
//! - `rt_str_from_int(value: Int) -> Str` — allocate a string holding
//!   the decimal representation of `value`;
//! - `rt_str_from_bool(value: Bool) -> Str` — allocate a string holding
//!   `"true"` or `"false"`.
//!
//! Addresses are typed pointers (`Ptr<Int>`), distinct from strings
//! (`Str`). Dereferencing goes through the validated `rt_mem_load` /
//! `rt_mem_store` accessors, so every memory operation is checked against
//! the liveness table (see [`allocator`](super::allocator)), and string
//! operations validate their targets against the liveness table and the
//! image's immutable string-data region.

/// The type of an intrinsic parameter or result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntrinsicType {
    /// A 64-bit integer (sizes, indices, and word values).
    Int,
    /// A typed pointer to a word (`Ptr<Int>`): the type of a heap-block
    /// address in the runtime model. The pointer element types the model
    /// needs are a closed set; today only `Ptr<Int>` occurs.
    Ptr,
    /// A string value (the address of a length-prefixed byte blob).
    Str,
    /// A 64-bit IEEE-754 double-precision floating-point value.
    Float,
    /// A byte-sized character (a Unicode scalar value that fits in one
    /// byte; the runtime's char model is byte-sized).
    Char,
    /// A boolean value (0 = false, 1 = true).
    Bool,
    /// No value (the intrinsic produces nothing).
    Unit,
    /// A Vec<T> value: a dynamic array of elements (Session 101 Wave B:
    /// element storage is fully typed, including owned `Str` elements and
    /// multi-word aggregate elements).
    Vec,
    /// A Map<K, V> value: a hash map of keys to values.
    Map,
    /// A Set<T> value: a hash set of elements.
    Set,
    /// A function pointer value (at the machine level, an Int-sized
    /// code address). Used by thread spawn intrinsics.
    Fn,
    /// The element type of the signature's `Vec`/`Set` parameter (a fresh
    /// inference variable; never used at pre-registration — collection
    /// intrinsics are instantiated per call site).
    Elem,
    /// The key type of the signature's `Map` parameter.
    Key,
    /// The value type of the signature's `Map` parameter.
    Value,
    /// `Vec<K>` for the signature's `Map<K, V>` parameter (`rt_map_keys`).
    VecOfKey,
    /// `Vec<V>` for the signature's `Map<K, V>` parameter (`rt_map_values`).
    VecOfValue,
    /// `Vec<T>` for the signature's `Set<T>` parameter (`rt_set_elements`).
    VecOfElem,
}

/// A declared runtime intrinsic: its reserved name and its signature.
#[derive(Debug, Clone, Copy)]
pub struct Intrinsic {
    /// The reserved source name (prefix `rt_`).
    pub name: &'static str,
    /// The parameter types, in order.
    pub params: &'static [IntrinsicType],
    /// The result type.
    pub result: IntrinsicType,
}

/// The stable identity of an intrinsic: its index in [`ALL`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IntrinsicId(pub usize);

impl IntrinsicId {
    /// The raw index of this intrinsic in [`ALL`].
    pub fn raw(self) -> usize {
        self.0
    }

    /// The intrinsic this id denotes.
    pub fn get(self) -> &'static Intrinsic {
        &ALL[self.0]
    }
}

/// Every runtime intrinsic, in stable order. The order is part of the
/// runtime ABI: intrinsic ids travel through HIR and MIR and are mapped
/// to backend services by the backend.
pub const ALL: &[Intrinsic] = &[
    Intrinsic {
        name: "rt_alloc",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Ptr,
    },
    Intrinsic {
        name: "rt_free",
        params: &[IntrinsicType::Ptr],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_mem_load",
        params: &[IntrinsicType::Ptr],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_mem_store",
        params: &[IntrinsicType::Ptr, IntrinsicType::Int],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_str_alloc",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_str_free",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_str_len",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_str_byte",
        params: &[IntrinsicType::Str, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_str_set_byte",
        params: &[IntrinsicType::Str, IntrinsicType::Int, IntrinsicType::Int],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_print_str",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_exit",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_print_int",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_print_float",
        params: &[IntrinsicType::Float],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_print_char",
        params: &[IntrinsicType::Char],
        result: IntrinsicType::Unit,
    },
    // --- Vec intrinsics (Session 41, element-typed Session 107) ---
    // Buffer layout: [capacity: Int][length: Int][elem_desc: Int][elem0]...
    // Elements are `elem_size` bytes wide (from the descriptor entry), so
    // Str/Float/aggregate elements are stored and owned descriptor-driven.
    // `rt_vec_push`/`rt_vec_set` move the value argument into the Vec
    // (the Vec becomes the sole owner); `rt_vec_get` returns a view (the
    // caller must not free it); `rt_vec_pop` transfers ownership of the
    // popped element to the caller (the caller frees it).
    Intrinsic {
        name: "rt_vec_new",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Vec,
    },
    Intrinsic {
        name: "rt_vec_push",
        params: &[IntrinsicType::Vec, IntrinsicType::Elem],
        result: IntrinsicType::Vec,
    },
    Intrinsic {
        name: "rt_vec_get",
        params: &[IntrinsicType::Vec, IntrinsicType::Int],
        result: IntrinsicType::Elem,
    },
    Intrinsic {
        name: "rt_vec_len",
        params: &[IntrinsicType::Vec],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_dbg_word0",
        params: &[IntrinsicType::Vec],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_dbg_word8",
        params: &[IntrinsicType::Vec],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_vec_free",
        params: &[IntrinsicType::Vec],
        result: IntrinsicType::Unit,
    },
    // --- Vec operations (Session 57) ---
    Intrinsic {
        name: "rt_vec_set",
        params: &[IntrinsicType::Vec, IntrinsicType::Int, IntrinsicType::Elem],
        result: IntrinsicType::Vec,
    },
    Intrinsic {
        name: "rt_vec_pop",
        params: &[IntrinsicType::Vec],
        result: IntrinsicType::Elem,
    },
    Intrinsic {
        name: "rt_vec_remove",
        params: &[IntrinsicType::Vec, IntrinsicType::Int],
        result: IntrinsicType::Vec,
    },
    // --- Map operations (Session 101, Wave B) ---
    // Buffer layout: [capacity: Int][length: Int][dead: Int][key_desc: Int]
    //                [value_desc: Int][bucket0][bucket1]...
    // Each bucket: [occupied: Int][key words][value words].
    // occupied: 0 = empty, 1 = live, 2 = tombstone.
    Intrinsic {
        name: "rt_map_new",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Map,
    },
    Intrinsic {
        name: "rt_map_insert",
        params: &[IntrinsicType::Map, IntrinsicType::Key, IntrinsicType::Value],
        result: IntrinsicType::Map,
    },
    Intrinsic {
        name: "rt_map_get",
        params: &[IntrinsicType::Map, IntrinsicType::Key],
        result: IntrinsicType::Value,
    },
    Intrinsic {
        name: "rt_map_has",
        params: &[IntrinsicType::Map, IntrinsicType::Key],
        result: IntrinsicType::Bool,
    },
    Intrinsic {
        name: "rt_map_remove",
        params: &[IntrinsicType::Map, IntrinsicType::Key],
        result: IntrinsicType::Map,
    },
    Intrinsic {
        name: "rt_map_len",
        params: &[IntrinsicType::Map],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_map_free",
        params: &[IntrinsicType::Map],
        result: IntrinsicType::Unit,
    },
    // Enumeration: returns a NEW Vec owning deep clones of the keys or
    // values (the Map keeps its own copies), so the result can be freed
    // independently without double-frees.
    Intrinsic {
        name: "rt_map_keys",
        params: &[IntrinsicType::Map],
        result: IntrinsicType::VecOfKey,
    },
    Intrinsic {
        name: "rt_map_values",
        params: &[IntrinsicType::Map],
        result: IntrinsicType::VecOfValue,
    },
    // --- Set operations (Session 101, Wave B) ---
    // Buffer layout: [capacity: Int][length: Int][dead: Int][elem_desc: Int]
    //                [bucket0][bucket1]...
    // Each bucket: [occupied: Int][elem words].
    Intrinsic {
        name: "rt_set_new",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Set,
    },
    Intrinsic {
        name: "rt_set_insert",
        params: &[IntrinsicType::Set, IntrinsicType::Elem],
        result: IntrinsicType::Set,
    },
    Intrinsic {
        name: "rt_set_has",
        params: &[IntrinsicType::Set, IntrinsicType::Elem],
        result: IntrinsicType::Bool,
    },
    Intrinsic {
        name: "rt_set_remove",
        params: &[IntrinsicType::Set, IntrinsicType::Elem],
        result: IntrinsicType::Set,
    },
    Intrinsic {
        name: "rt_set_len",
        params: &[IntrinsicType::Set],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_set_free",
        params: &[IntrinsicType::Set],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_set_elements",
        params: &[IntrinsicType::Set],
        result: IntrinsicType::VecOfElem,
    },
    // --- String operations (Session 44) ---
    Intrinsic {
        name: "rt_str_concat",
        params: &[IntrinsicType::Str, IntrinsicType::Str],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_str_eq",
        params: &[IntrinsicType::Str, IntrinsicType::Str],
        result: IntrinsicType::Bool,
    },
    Intrinsic {
        name: "rt_str_from_int",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_str_from_bool",
        params: &[IntrinsicType::Bool],
        result: IntrinsicType::Str,
    },
    // --- Numeric conversion (Session 54) ---
    Intrinsic {
        name: "rt_int_to_float",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Float,
    },
    Intrinsic {
        name: "rt_float_to_int",
        params: &[IntrinsicType::Float],
        result: IntrinsicType::Int,
    },
    // --- Filesystem (Session 56) ---
    Intrinsic {
        name: "rt_fs_read",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_fs_write",
        params: &[IntrinsicType::Str, IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_fs_exists",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Bool,
    },
    Intrinsic {
        name: "rt_fs_file_size",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_fs_create_dir",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_fs_remove_dir",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_fs_remove_file",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_fs_copy",
        params: &[IntrinsicType::Str, IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_fs_move",
        params: &[IntrinsicType::Str, IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_fs_get_cwd",
        params: &[],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_fs_set_cwd",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    // --- Directory enumeration (Session 108, S28) ---
    // The handle is an opaque `Int` (a raw address) so programs can test
    // `handle == 0`; the type system has no pointer/null comparison.
    Intrinsic {
        name: "rt_dir_open",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_dir_next",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_dir_close",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_to_cstr",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Ptr,
    },
    Intrinsic {
        name: "rt_free_cstr",
        params: &[IntrinsicType::Ptr],
        result: IntrinsicType::Unit,
    },
    // --- Process (Session 59) ---
    Intrinsic {
        name: "rt_process_run",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    // Session 125: run a command with `input` written to its standard input.
    // The child's stdin is a pipe closed before the parent starts draining,
    // so the child sees EOF exactly as it would from a redirected file, and
    // `rt_process_stdout` / `rt_process_stderr` are published unchanged. At
    // most one pipe buffer (4096 bytes) of `input` is written: a larger
    // synchronous write would block against a child that has not started
    // reading stdin, deadlocking the parent before it drains stdout.
    Intrinsic {
        name: "rt_process_run_input",
        params: &[IntrinsicType::Str, IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_process_stdout",
        params: &[],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_process_stderr",
        params: &[],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_process_stdout_len",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_process_stderr_len",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_process_id",
        params: &[],
        result: IntrinsicType::Int,
    },
    // --- Time (Session 60) ---
    Intrinsic {
        name: "rt_time_now",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_time_millis",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_time_ticks",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_time_freq",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_time_filetime",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_time_filetime_high",
        params: &[],
        result: IntrinsicType::Int,
    },
    // --- Random (Session 61) ---
    Intrinsic {
        name: "rt_random_seed",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_random_next",
        params: &[],
        result: IntrinsicType::Int,
    },
    // --- Environment (Session 65) ---
    Intrinsic {
        name: "rt_env_get",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_env_set",
        params: &[IntrinsicType::Str, IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_env_has",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Bool,
    },
    Intrinsic {
        name: "rt_env_remove",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    // --- Session 100: home-directory discovery (W14) ---
    Intrinsic {
        name: "rt_home_dir",
        params: &[],
        result: IntrinsicType::Str,
    },
    // --- Networking (Session 67) ---
    Intrinsic {
        name: "rt_net_wsa_startup",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_wsa_cleanup",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_wsa_last_error",
        params: &[],
        result: IntrinsicType::Int,
    },
    // --- Session 141: preserve the Winsock error across socket cleanup ---
    Intrinsic {
        name: "rt_net_wsa_set_last_error",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_socket",
        params: &[IntrinsicType::Int, IntrinsicType::Int, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_connect",
        params: &[IntrinsicType::Int, IntrinsicType::Str, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_bind",
        params: &[IntrinsicType::Int, IntrinsicType::Str, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_listen",
        params: &[IntrinsicType::Int, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_accept",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_send",
        params: &[IntrinsicType::Int, IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_recv",
        params: &[IntrinsicType::Int, IntrinsicType::Int],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_net_close",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_shutdown",
        params: &[IntrinsicType::Int, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_getaddrinfo",
        params: &[IntrinsicType::Str, IntrinsicType::Int],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_net_freeaddrinfo",
        params: &[],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_net_gethostname",
        params: &[],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_net_sendto",
        params: &[
            IntrinsicType::Int,
            IntrinsicType::Str,
            IntrinsicType::Str,
            IntrinsicType::Int,
        ],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_recvfrom",
        params: &[IntrinsicType::Int, IntrinsicType::Int],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_net_sender_port",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_sender_ip",
        params: &[],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_net_htons",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    // --- Session 145: bounded connect/read ---
    // The pending error of a socket (`getsockopt(SOL_SOCKET, SO_ERROR)`).
    // A non-blocking `connect` reports both completion and failure as
    // "writable", so this is the only way the stdlib can tell a completed
    // handshake (0) from a failed one (the Winsock code). Returns -1 when the
    // query itself fails or networking is not initialized.
    Intrinsic {
        name: "rt_net_so_error",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    // --- Dynamic library call (Session 117, S62) ---
    Intrinsic {
        name: "rt_sys_load_lib",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_sys_get_proc",
        params: &[IntrinsicType::Int, IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_sys_call",
        params: &[IntrinsicType::Int, IntrinsicType::Ptr, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_sys_load64",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_sys_load32",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    // --- Crypto (Session 71) ---
    Intrinsic {
        name: "rt_crypto_init",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_crypto_random_bytes",
        params: &[IntrinsicType::Str, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_crypto_random_int",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_crypto_secure_zero",
        params: &[IntrinsicType::Int, IntrinsicType::Int],
        result: IntrinsicType::Unit,
    },
    // --- Session 99: Windows Wave A tranche 1 ---
    Intrinsic {
        name: "rt_sleep",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_stderr_write",
        params: &[IntrinsicType::Str],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_stdin_read",
        params: &[],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_argc",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_argv",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_str_from_float",
        params: &[IntrinsicType::Float],
        result: IntrinsicType::Str,
    },
    Intrinsic {
        name: "rt_str_format",
        params: &[
            IntrinsicType::Str,
            IntrinsicType::Str,
            IntrinsicType::Str,
            IntrinsicType::Str,
        ],
        result: IntrinsicType::Str,
    },
    // --- Thread + lock (Session 112, R19/S71) ---
    // The thread entry function takes one `Ptr<Int>` argument and returns
    // `Int`; `rt_thread_spawn` hands the argument through unchanged, so a
    // thread can be given a pointer to any shared context. The returned
    // handle is a word-valued opaque token (so it can be stored in memory
    // and passed around exactly like the lock words `rt_mutex_new`
    // returns); `rt_thread_join` consumes it.
    Intrinsic {
        name: "rt_thread_spawn",
        params: &[IntrinsicType::Fn, IntrinsicType::Ptr],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_thread_join",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_thread_id",
        params: &[],
        result: IntrinsicType::Int,
    },
    // --- Callbacks (MINK 1.1) ---
    // `rt_callback(fn, nargs)` claims one of 16 slots and returns the address of a small thunk that Windows can
    // call with up to four integer arguments (`rcx`, `rdx`, `r8`, `r9`). The thunk calls the MINK function with
    // those arguments and returns its result. Returns 0 when `nargs` is not 0 to 4 or no slot is free.
    // `rt_callback_free` gives the slot back: 0 on success, -1 for an address that is not a live callback.
    Intrinsic {
        name: "rt_callback",
        params: &[IntrinsicType::Fn, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_callback_free",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_mutex_new",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_mutex_lock",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_mutex_unlock",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Unit,
    },
    Intrinsic {
        name: "rt_mutex_free",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Unit,
    },
    // A `Ptr<Int>` and an `Int` are both one machine word. These casts
    // exist because `rt_mem_store` takes an `Int` value: a shared context
    // pointer must be widened to a word to be published for a thread, and
    // narrowed back to a pointer in the worker.
    Intrinsic {
        name: "rt_ptr_to_int",
        params: &[IntrinsicType::Ptr],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_int_to_ptr",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Ptr,
    },
    // --- Per-thread runtime scratch (Session 144) ---
    // One machine word of runtime state that belongs to the calling thread.
    // `rt_init` allocates the OS thread-local slot before `main` runs, so the
    // first access never races on initialization; every thread starts at 0,
    // including threads created later by `rt_thread_spawn`. This is the
    // storage behind process-wide state that must not leak between threads
    // (`stdlib/http.mink`'s last-error code is the first user).
    Intrinsic {
        name: "rt_thread_local_get",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_thread_local_set",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Unit,
    },
    // --- Non-blocking I/O (Session 113, S63) ---
    Intrinsic {
        name: "rt_net_set_nonblocking",
        params: &[IntrinsicType::Int, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_net_poll",
        params: &[IntrinsicType::Ptr, IntrinsicType::Int, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    // --- Async / task loop (Session 114, R20/S73) ---
    // A task is `fn(arg: Int) -> Int` running on its own OS thread.  The
    // returned handle is a word-valued opaque token consumed by
    // `rt_task_await`; a spawn without an await/running the loop is a leak
    // (E-R06), exactly like a thread spawn without a join.
    Intrinsic {
        name: "rt_task_spawn",
        params: &[IntrinsicType::Fn, IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_task_spawn0",
        params: &[IntrinsicType::Fn],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_task_await",
        params: &[IntrinsicType::Int],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_task_run",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_task_pending",
        params: &[],
        result: IntrinsicType::Int,
    },
    Intrinsic {
        name: "rt_task_stop",
        params: &[],
        result: IntrinsicType::Unit,
    },
];

/// Looks up an intrinsic by its reserved name.
pub fn by_name(name: &str) -> Option<&'static Intrinsic> {
    ALL.iter().find(|intrinsic| intrinsic.name == name)
}

/// The [`IntrinsicId`] of the intrinsic named `name`, if any.
pub fn id_of(name: &str) -> Option<IntrinsicId> {
    ALL.iter()
        .position(|intrinsic| intrinsic.name == name)
        .map(IntrinsicId)
}

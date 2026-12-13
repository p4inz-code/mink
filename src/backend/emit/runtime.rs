//! The machine-level MINK runtime: hand-assembled runtime services.
//!
//! Every emitted image embeds a small runtime that provides process
//! initialization, the deterministic heap, error/exit handling, and
//! integer output. The services are emitted as ordinary x86-64 functions
//! appended to `.text` after the user functions, using the same calling
//! convention as generated code (stack arguments, result in `rax`,
//! 16-byte-aligned stack at every `call`, `rbp`/`rsp` the only
//! callee-saved registers). The ABI — `.bss` layout, arena size, liveness
//! table, error codes — is defined once in `src/runtime/abi.rs` and
//! `src/runtime/error.rs`; this module is its machine implementation.
//!
//! ## Services
//!
//! - [`RuntimeService::Init`] — sets the bump cursor to the arena base;
//!   called by the entry stub before `main`;
//! - [`RuntimeService::Alloc`] — `rt_alloc(size)`: a validated bump
//!   allocator with an address-ordered free list that splits reused blocks
//!   and coalesces adjacent free blocks, behind a fixed-size liveness table;
//! - [`RuntimeService::Free`] — `rt_free(ptr)`: validates the pointer
//!   against the liveness table (alignment, liveness, exact start) and
//!   returns the block to the free list;
//! - [`RuntimeService::MemLoad`] / [`RuntimeService::MemStore`] — the
//!   validated 8-byte accessors behind `rt_mem_load` / `rt_mem_store`;
//! - [`RuntimeService::Exit`] — the leak-checked process exit: verifies
//!   that no live allocations remain (a leak is `E-R06`), then restores
//!   the process-entry stack pointer and returns — the loader turns the
//!   result into the exit code. The entry stub invokes it with `main`'s
//!   result; `rt_exit` calls it directly;
//! - [`RuntimeService::Fail`] — internal: writes the structured
//!   diagnostic for an error number to stderr and terminates with exit
//!   code `100 + number`. Never returns;
//! - [`RuntimeService::WriteStdout`] / [`RuntimeService::WriteStderr`] —
//!   internal thunks that write a buffer to the console through
//!   `kernel32`'s `GetStdHandle`/`WriteFile` (imported via the image's
//!   import table).
//!
//! ## Internal calling convention
//!
//! `rt_fail` and the write thunks are runtime-internal and use a private
//! register convention: `rt_fail(rcx = error number)` and
//! `write_stdout/write_stderr(rcx = buffer, rdx = length)`. The services
//! that call them keep the stack 16-byte aligned at the call site, so the
//! Win32 calls inside the thunks are correctly aligned too.

use std::collections::HashMap;

use super::super::ir::RuntimeService;
use super::x86_64::{Code, PatchKind, Reg};
use crate::runtime::abi::{
    CALLBACK_SLOTS, CALLBACK_STRIDE, BSS, HANDLE_ADDRESS_MASK, HANDLE_GENERATION_SHIFT, HEAP_BSS_BYTES, HEAP_COMMIT_CHUNK,
    HEAP_GROWTH_RESERVE, HEAP_MAX_BYTES, LIVE_ENTRY_GENERATION_SHIFT, MAX_LIVE_ALLOCS,
};
use crate::runtime::error::RuntimeErrorKind;

/// The liveness table size in bytes.
const TABLE_BYTES: i32 = (MAX_LIVE_ALLOCS as u32 * 24) as i32;

// --- Networking BSS (Session 67) ---
const NET_INIT_FLAG: u32 = BSS.wsa_initialized as u32;
const NET_DLL_HANDLE: u32 = BSS.ws2_dll_handle as u32;
const NET_FUNC_TABLE: u32 = BSS.net_func_table as u32;
const NET_RECV_BUF: u32 = BSS.recv_buf as u32;
const NET_POLL_FN: u32 = BSS.net_poll_fn as u32;
const NET_IOCTL_FN: u32 = BSS.net_ioctl_fn as u32;
const NET_NAME_BUF: u32 = BSS.net_name_buf as u32;
// --- Session 125: growable heap + extended ws2_32 table ---
const HEAP_BASE: u32 = BSS.heap_base as u32;
const HEAP_COMMITTED: u32 = BSS.heap_committed as u32;
const NET_FUNC_TABLE2: u32 = BSS.net_func_table2 as u32;
// --- Session 126: unconnected UDP ---
/// The `sockaddr_in` written by the last `recvfrom` (source of the datagram).
const NET_SENDER_SOCKADDR: u32 = BSS.net_sender_sockaddr as u32;
/// The largest IPv4 UDP payload: 65,535 minus the 20-byte IP header and the
/// 8-byte UDP header. A larger receive request buys nothing and is capped
/// here rather than becoming an unbounded allocation.
const NET_DATAGRAM_MAX: u32 = 65507;
// --- Session 125: stdio capture region (stdin / stdout / stderr windows) ---
const STDIO_CAPTURE: u32 = BSS.stdio_capture_base as u32;
const STDIO_STDOUT_OFF: u64 = crate::runtime::abi::STDIO_CAPTURE_WINDOW_BYTES;
const STDIO_STDERR_OFF: u64 = crate::runtime::abi::STDIO_CAPTURE_WINDOW_BYTES * 2;
/// Usable data bytes per capture window (the first word is the Str length
/// prefix).
const STDIO_WINDOW_DATA: u64 = crate::runtime::abi::STDIO_CAPTURE_WINDOW_BYTES - 8;
/// Most bytes `rt_process_run_input` feeds to a child at once: the default
/// anonymous-pipe buffer. A larger synchronous write would block until the
/// child reads, which a child that ignores stdin never does.
const STDIN_PIPE_LIMIT: u64 = 4096;
// --- Crypto BSS (Session 71) ---
const CRYPTO_DLL: u32 = BSS.bcrypt_dll_handle as u32;
const CRYPTO_TABLE: u32 = BSS.crypto_func_table as u32;
const RNG_STATE: u32 = BSS.rng_state as u32;
const ENV_STORAGE: u32 = BSS.env_storage as u32;
// --- Session 99: Windows Wave A tranche 1 ---
const ARGV_READY: u32 = BSS.argv_ready as u32;
const ARGV_COUNT: u32 = BSS.argv_count as u32;
const ARGV_TABLE: u32 = BSS.argv_table as u32;
const ARG_DATA: u32 = BSS.arg_data as u32;
const WRITE_REDIRECT: u32 = BSS.write_redirect as u32;
const FLOAT_SINK: u32 = BSS.float_sink as u32;
// --- Session 100: R06 source-location metadata ---
const FAIL_LOC: u32 = BSS.fail_loc as u32;
// --- Async / task loop (Session 114, R20/S73) ---
const TASK_LOOP: u32 = BSS.task_loop as u32;
// --- Per-thread runtime scratch (Session 144) ---
/// Holds `TlsAlloc()`'s index + 1 (0 = not allocated). See
/// [`RuntimeLayout::tls_slot`](crate::runtime::abi::RuntimeLayout::tls_slot).
const TLS_SLOT: u32 = BSS.tls_slot as u32;

/// The offsets of the machine services within `.text`, plus the labels
/// the services reference (bound by [`emit_data`] and the emitter's string
/// data).
#[derive(Debug, Clone)]
pub(crate) struct RuntimeOffsets {
    services: HashMap<RuntimeService, u32>,
    /// Label of the error-message blob in `.text`.
    pub(crate) msg_blob_label: u32,
    /// Label of the error-index table in `.text`.
    pub(crate) msg_table_label: u32,
    /// Label of the `\r\n` constant in `.text`.
    pub(crate) crlf_label: u32,
    /// Label bounding the start of the image's immutable string-data
    /// region (bound by the emitter after the runtime data).
    pub(crate) str_data_start: u32,
    /// Label bounding one past the end of that region.
    pub(crate) str_data_end: u32,
    /// Label of the start of the embedded source-location region (R06),
    /// bound by the emitter after the string data.
    pub(crate) loc_region: u32,
    /// Label bounding one past the end of that region.
    pub(crate) loc_region_end: u32,
    /// Label of the literal `USERPROFILE\0` name (Session 100, W14).
    pub(crate) profile_label: u32,
    /// Label of the literal `HOMEDRIVE\0` name (Session 100, W14).
    pub(crate) home_drive_label: u32,
    /// Label of the literal `HOMEPATH\0` name (Session 100, W14).
    pub(crate) home_path_label: u32,
    /// Label of the collection descriptor table (Session 101, Wave B),
    /// bound by [`emit_data`] from the program's serialized descriptors.
    pub(crate) desc_table_label: u32,
    /// Label of the collection field/variant lists, bound by
    /// [`emit_data`] after the descriptor entries.
    pub(crate) desc_lists_label: u32,
    /// Label of the thread trampoline function (Session 112).
    pub(crate) thread_tramp_label: u32,
    /// Label of the shared callback trampoline (MINK 1.1).
    pub(crate) callback_common_label: u32,
    /// Label of the first of the 16 callback thunks, each [`CALLBACK_STRIDE`] bytes (MINK 1.1).
    pub(crate) callback_thunks_label: u32,
}

impl RuntimeOffsets {
    /// The absolute `.text` offset of a service.
    pub(crate) fn of(&self, service: RuntimeService) -> u32 {
        self.services[&service]
    }
}

/// Emits every runtime service into `code`, returning their offsets and
/// the data labels the services reference. The message data is emitted
/// separately by [`emit_data`], and the string data by the caller, which
/// binds those labels. `str_data_start` and `str_data_end` are the labels
/// bounding the image's immutable string-data region; `rt_init` records
/// their addresses so the string intrinsics can validate literal strings.
pub(crate) fn emit_services(
    code: &mut Code,
    str_data_start: u32,
    str_data_end: u32,
    loc_region: u32,
    loc_region_end: u32,
) -> RuntimeOffsets {
    let mut offsets = RuntimeOffsets {
        services: HashMap::new(),
        msg_blob_label: code.label(),
        msg_table_label: code.label(),
        crlf_label: code.label(),
        str_data_start,
        str_data_end,
        loc_region,
        loc_region_end,
        profile_label: code.label(),
        home_drive_label: code.label(),
        home_path_label: code.label(),
        desc_table_label: code.label(),
        desc_lists_label: code.label(),
        thread_tramp_label: code.label(),
        callback_common_label: code.label(),
        callback_thunks_label: code.label(),
    };
    let mut emit =
        |code: &mut Code, service: RuntimeService, body: fn(&mut Code, &RuntimeOffsets)| {
            offsets.services.insert(service, code.len() as u32);
            body(code, &offsets);
        };
    emit(code, RuntimeService::Init, emit_init);
    emit(code, RuntimeService::Alloc, |code, r| emit_alloc(code, r));
    emit(code, RuntimeService::Free, |code, r| emit_free(code, r));
    emit(code, RuntimeService::MemLoad, |code, _| emit_mem_load(code));
    emit(code, RuntimeService::MemStore, |code, _| {
        emit_mem_store(code)
    });
    emit(code, RuntimeService::StrAlloc, |code, _| {
        emit_str_alloc(code)
    });
    emit(code, RuntimeService::StrFree, |code, _| emit_str_free(code));
    emit(code, RuntimeService::StrLen, |code, _| emit_str_len(code));
    emit(code, RuntimeService::StrByte, |code, _| emit_str_byte(code));
    emit(code, RuntimeService::StrSetByte, |code, _| {
        emit_str_set_byte(code)
    });
    emit(code, RuntimeService::PrintStr, |code, r| {
        emit_print_str(code, r)
    });
    emit(code, RuntimeService::PrintInt, |code, r| {
        emit_print_int(code, r)
    });
    emit(code, RuntimeService::PrintFloat, |code, r| {
        emit_print_float(code, r);
    });
    emit(code, RuntimeService::IntToFloat, |code, _| {
        emit_int_to_float(code)
    });
    emit(code, RuntimeService::FloatToInt, |code, _| {
        emit_float_to_int(code)
    });
    emit(code, RuntimeService::PrintChar, |code, r| {
        emit_print_char(code, r)
    });
    emit(code, RuntimeService::Exit, |code, _| emit_exit(code));
    emit(code, RuntimeService::Fail, emit_fail);
    emit(code, RuntimeService::WriteStdout, |code, _| {
        emit_write(code, true)
    });
    emit(code, RuntimeService::WriteStderr, |code, _| {
        emit_write(code, false)
    });
    emit(code, RuntimeService::StrValidate, |code, _| {
        emit_str_validate(code, false)
    });
    emit(code, RuntimeService::StrValidateHeap, |code, _| {
        emit_str_validate(code, true)
    });
    // --- Vec services (Session 41; reworked Session 101 Wave B for
    // typed elements: element stride, ownership frees, multi-word values) ---
    emit(code, RuntimeService::DbgWord0, |code, r| {
        emit_dbg_word0(code, r)
    });
    emit(code, RuntimeService::DbgWord8, |code, _| {
        emit_dbg_word8(code)
    });
    emit(code, RuntimeService::VecNew, |code, r| {
        emit_vec_new(code, r)
    });
    emit(code, RuntimeService::VecPush, |code, r| {
        emit_vec_push(code, r)
    });
    emit(code, RuntimeService::VecGet, |code, r| {
        emit_vec_get(code, r)
    });
    emit(code, RuntimeService::VecLen, |code, _| emit_vec_len(code));
    emit(code, RuntimeService::VecFree, |code, r| {
        emit_vec_free(code, r)
    });
    emit(code, RuntimeService::VecSet, |code, r| {
        emit_vec_set(code, r)
    });
    emit(code, RuntimeService::VecPop, |code, r| {
        emit_vec_pop(code, r)
    });
    emit(code, RuntimeService::VecRemove, |code, r| {
        emit_vec_remove(code, r)
    });
    // --- Map services (Session 101, Wave B) ---
    emit(code, RuntimeService::MapNew, |code, r| {
        emit_map_new(code, r)
    });
    emit(code, RuntimeService::MapInsert, |code, r| {
        emit_map_insert(code, r)
    });
    emit(code, RuntimeService::MapGet, |code, r| {
        emit_map_get(code, r)
    });
    emit(code, RuntimeService::MapHas, |code, r| {
        emit_map_has(code, r)
    });
    emit(code, RuntimeService::MapRemove, |code, r| {
        emit_map_remove(code, r)
    });
    emit(code, RuntimeService::MapLen, |code, _| emit_map_len(code));
    emit(code, RuntimeService::MapFree, |code, r| {
        emit_map_free(code, r)
    });
    emit(code, RuntimeService::MapKeys, |code, r| {
        emit_map_keys(code, r)
    });
    emit(code, RuntimeService::MapValues, |code, r| {
        emit_map_values(code, r)
    });
    // --- Set services (Session 101, Wave B) ---
    emit(code, RuntimeService::SetNew, |code, r| {
        emit_set_new(code, r)
    });
    emit(code, RuntimeService::SetInsert, |code, r| {
        emit_set_insert(code, r)
    });
    emit(code, RuntimeService::SetHas, |code, r| {
        emit_set_has(code, r)
    });
    emit(code, RuntimeService::SetRemove, |code, r| {
        emit_set_remove(code, r)
    });
    emit(code, RuntimeService::SetLen, |code, _| emit_set_len(code));
    emit(code, RuntimeService::SetFree, |code, r| {
        emit_set_free(code, r)
    });
    emit(code, RuntimeService::SetElements, |code, r| {
        emit_set_elements(code, r)
    });
    // --- Internal collection helpers (Session 101, Wave B) ---
    emit(code, RuntimeService::CollFreeValue, |code, r| {
        emit_coll_free_value(code, r)
    });
    emit(code, RuntimeService::CollCloneValue, |code, r| {
        emit_coll_clone_value(code, r)
    });
    emit(code, RuntimeService::CollHash, |code, r| {
        emit_coll_hash(code, r)
    });
    emit(code, RuntimeService::CollKeyEq, |code, r| {
        emit_coll_key_eq(code, r)
    });
    emit(code, RuntimeService::MapRebuild, |code, r| {
        emit_map_rebuild(code, r)
    });
    emit(code, RuntimeService::SetRebuild, |code, r| {
        emit_set_rebuild(code, r)
    });
    emit(code, RuntimeService::StrConcat, |code, _| {
        emit_str_concat(code)
    });
    emit(code, RuntimeService::StrEq, |code, _| emit_str_eq(code));
    emit(code, RuntimeService::StrFromInt, |code, _| {
        emit_str_from_int(code)
    });
    emit(code, RuntimeService::StrFromBool, |code, _| {
        emit_str_from_bool(code)
    });
    // --- Networking (Session 67) ---
    // --- Per-thread runtime scratch (Session 144) ---
    emit(code, RuntimeService::ThreadLocalGet, |code, r| {
        emit_thread_local_get(code, r)
    });
    emit(code, RuntimeService::ThreadLocalSet, |code, r| {
        emit_thread_local_set(code, r)
    });
    // --- Networking (Session 67) ---
    emit(code, RuntimeService::NetWsaStartup, |code, _| {
        emit_net_wsa_startup(code)
    });
    emit(code, RuntimeService::NetWsaCleanup, |code, _| {
        emit_net_wsa_cleanup(code)
    });
    emit(code, RuntimeService::NetWsaLastError, |code, _| {
        emit_net_wsa_last_error(code)
    });
    emit(code, RuntimeService::NetWsaSetLastError, |code, _| {
        emit_net_wsa_set_last_error(code)
    });
    emit(code, RuntimeService::NetSocket, |code, _| {
        emit_net_socket(code)
    });
    emit(code, RuntimeService::NetConnect, |code, _| {
        emit_net_connect(code)
    });
    emit(code, RuntimeService::NetBind, |code, _| emit_net_bind(code));
    emit(code, RuntimeService::NetListen, |code, _| {
        emit_net_listen(code)
    });
    emit(code, RuntimeService::NetAccept, |code, _| {
        emit_net_accept(code)
    });
    emit(code, RuntimeService::NetSend, |code, _| emit_net_send(code));
    emit(code, RuntimeService::NetRecv, |code, _| emit_net_recv(code));
    emit(code, RuntimeService::NetClose, |code, _| {
        emit_net_close(code)
    });
    emit(code, RuntimeService::NetShutdown, |code, _| {
        emit_net_shutdown(code)
    });
    emit(code, RuntimeService::NetSendTo, |code, _| emit_net_sendto(code));
    emit(code, RuntimeService::NetRecvFrom, |code, _| {
        emit_net_recvfrom(code)
    });
    emit(code, RuntimeService::NetSenderPort, |code, _| {
        emit_net_sender_port(code)
    });
    emit(code, RuntimeService::NetSenderIp, |code, _| {
        emit_net_sender_ip(code)
    });
    emit(code, RuntimeService::NetGetAddrInfo, |code, _| {
        emit_net_get_addr_info(code)
    });
    emit(code, RuntimeService::NetFreeAddrInfo, |code, _| {
        emit_net_free_addr_info(code)
    });
    emit(code, RuntimeService::NetGetHostName, |code, _| {
        emit_net_get_host_name(code)
    });
    emit(code, RuntimeService::NetHtons, |code, _| {
        emit_net_htons(code)
    });
    // --- Non-blocking I/O (Session 113, S63) ---
    emit(code, RuntimeService::NetSetNonblocking, |code, _| {
        emit_net_set_nonblocking(code)
    });
    emit(code, RuntimeService::NetPoll, |code, _| emit_net_poll(code));
    emit(code, RuntimeService::NetSoError, |code, _| {
        emit_net_so_error(code)
    });
    // --- Dynamic library call (Session 117, S62) ---
    emit(code, RuntimeService::SysLoadLib, |code, _| {
        emit_sys_load_lib(code)
    });
    emit(code, RuntimeService::SysGetProc, |code, _| {
        emit_sys_get_proc(code)
    });
    emit(code, RuntimeService::SysCall, emit_sys_call);
    emit(code, RuntimeService::SysLoad64, |code, _| {
        emit_sys_load(code, true)
    });
    emit(code, RuntimeService::SysLoad32, |code, _| {
        emit_sys_load(code, false)
    });
    // --- Crypto (Session 71) ---
    emit(code, RuntimeService::CryptoInit, |code, _| {
        emit_crypto_init(code)
    });
    emit(code, RuntimeService::CryptoRandomBytes, |code, _| {
        emit_crypto_random_bytes(code)
    });
    emit(code, RuntimeService::CryptoRandomInt, |code, _| {
        emit_crypto_random_int(code)
    });
    emit(code, RuntimeService::CryptoSecureZero, |code, _| {
        emit_crypto_secure_zero(code)
    });
    // --- Time (Session 72) ---
    emit(code, RuntimeService::TimeNow, |code, _| emit_time_now(code));
    emit(code, RuntimeService::TimeMillis, |code, _| {
        emit_time_millis(code)
    });
    emit(code, RuntimeService::TimeTicks, |code, _| {
        emit_time_ticks(code)
    });
    emit(code, RuntimeService::TimeFreq, |code, _| {
        emit_time_freq(code)
    });
    emit(code, RuntimeService::TimeFiletime, |code, _| {
        emit_time_filetime(code)
    });
    emit(code, RuntimeService::TimeFiletimeHigh, |code, _| {
        emit_time_filetime_high(code)
    });
    // --- Process (Session 72) ---
    emit(code, RuntimeService::ProcessId, |code, _| {
        emit_process_id(code)
    });
    emit(code, RuntimeService::ProcessRun, |code, _| {
        emit_process_run(code)
    });
    emit(code, RuntimeService::ProcessRunInput, |code, _| {
        emit_process_run_input(code)
    });
    emit(code, RuntimeService::ProcessStdout, |code, _| {
        emit_process_stdout(code)
    });
    emit(code, RuntimeService::ProcessStderr, |code, _| {
        emit_process_stderr(code)
    });
    emit(code, RuntimeService::ProcessStdoutLen, |code, _| {
        emit_process_stdout_len(code)
    });
    emit(code, RuntimeService::ProcessStderrLen, |code, _| {
        emit_process_stderr_len(code)
    });
    // --- Random (Session 73) ---
    emit(code, RuntimeService::RandomSeed, |code, _| {
        emit_random_seed(code)
    });
    emit(code, RuntimeService::RandomNext, |code, _| {
        emit_random_next(code)
    });
    // --- Environment (Session 73) ---
    emit(code, RuntimeService::EnvGet, |code, _| emit_env_get(code));
    emit(code, RuntimeService::EnvSet, |code, _| emit_env_set(code));
    emit(code, RuntimeService::EnvHas, |code, _| emit_env_has(code));
    emit(code, RuntimeService::EnvRemove, |code, _| {
        emit_env_remove(code)
    });
    // --- Session 100: home-directory discovery (W14) ---
    emit(code, RuntimeService::HomeDir, |code, offsets| {
        emit_home_dir(code, offsets)
    });
    // --- Session 99: Windows Wave A tranche 1 ---
    emit(code, RuntimeService::Sleep, |code, _| emit_sleep(code));
    emit(code, RuntimeService::StderrWrite, |code, _| {
        emit_stderr_write(code)
    });
    emit(code, RuntimeService::StdinRead, |code, _| {
        emit_stdin_read(code)
    });
    emit(code, RuntimeService::Argc, |code, _| emit_argc(code));
    emit(code, RuntimeService::Argv, |code, _| emit_argv(code));
    emit(code, RuntimeService::ArgvParse, |code, _| {
        emit_argv_parse(code)
    });
    emit(code, RuntimeService::StrFromFloat, |code, _| {
        emit_str_from_float(code)
    });
    emit(code, RuntimeService::StrFormat, |code, _| {
        emit_str_format(code)
    });
    // --- Filesystem (Session 56) ---
    emit(code, RuntimeService::FsRead, |code, _| emit_fs_read(code));
    emit(code, RuntimeService::FsWrite, |code, _| emit_fs_write(code));
    emit(code, RuntimeService::FsExists, |code, _| {
        emit_fs_exists(code)
    });
    emit(code, RuntimeService::FsFileSize, |code, _| {
        emit_fs_file_size(code)
    });
    emit(code, RuntimeService::FsCreateDir, |code, _| {
        emit_fs_create_dir(code)
    });
    emit(code, RuntimeService::FsRemoveDir, |code, _| {
        emit_fs_remove_dir(code)
    });
    emit(code, RuntimeService::FsRemoveFile, |code, _| {
        emit_fs_remove_file(code)
    });
    emit(code, RuntimeService::FsCopy, |code, _| emit_fs_copy(code));
    emit(code, RuntimeService::FsMove, |code, _| emit_fs_move(code));
    emit(code, RuntimeService::FsGetCwd, |code, _| {
        emit_fs_get_cwd(code)
    });
    emit(code, RuntimeService::FsSetCwd, |code, _| {
        emit_fs_set_cwd(code)
    });
    // --- Directory enumeration (Session 108, S28) ---
    emit(code, RuntimeService::FsDirOpen, |code, _| {
        emit_dir_open(code)
    });
    emit(code, RuntimeService::FsDirNext, |code, _| {
        emit_dir_next(code)
    });
    emit(code, RuntimeService::FsDirClose, |code, _| {
        emit_dir_close(code)
    });
    emit(code, RuntimeService::ToCstr, |code, _| emit_to_cstr(code));
    emit(code, RuntimeService::FreeCstr, |code, _| {
        emit_free_cstr(code)
    });
    // --- Thread services (Session 112) ---
    emit(code, RuntimeService::ThreadSpawn, |code, o| {
        emit_thread_spawn(code, o)
    });
    emit(code, RuntimeService::CallbackNew, |code, o| {
        emit_callback_new(code, o)
    });
    emit(code, RuntimeService::CallbackFree, |code, o| {
        emit_callback_free(code, o)
    });
    emit(code, RuntimeService::ThreadJoin, |code, o| {
        emit_thread_join(code, o)
    });
    emit(code, RuntimeService::ThreadId, |code, o| {
        emit_thread_id(code, o)
    });
    emit(code, RuntimeService::MutexNew, |code, o| {
        emit_mutex_new(code, o)
    });
    emit(code, RuntimeService::MutexLock, |code, o| {
        emit_mutex_lock(code, o)
    });
    emit(code, RuntimeService::MutexUnlock, |code, o| {
        emit_mutex_unlock(code, o)
    });
    emit(code, RuntimeService::MutexFree, |code, o| {
        emit_mutex_free(code, o)
    });
    emit(code, RuntimeService::PtrToInt, |code, o| {
        emit_reinterpret(code, o)
    });
    emit(code, RuntimeService::IntToPtr, |code, o| {
        emit_reinterpret(code, o)
    });

    // --- Async / task loop (Session 114, R20/S73) ---
    emit(code, RuntimeService::TaskSpawn, |code, o| {
        emit_task_spawn(code, o, true)
    });
    emit(code, RuntimeService::TaskSpawn0, |code, o| {
        emit_task_spawn(code, o, false)
    });
    emit(code, RuntimeService::TaskAwait, |code, o| {
        emit_task_await(code, o)
    });
    emit(code, RuntimeService::TaskRun, |code, o| {
        emit_task_run(code, o)
    });
    emit(code, RuntimeService::TaskPending, |code, o| {
        emit_task_pending(code, o)
    });
    emit(code, RuntimeService::TaskStop, |code, o| {
        emit_task_stop(code, o)
    });

    // Thread trampoline: bridges Windows x64 ABI -> MINK stack ABI.
    code.bind_label(offsets.thread_tramp_label);
    emit_thread_trampoline(code);

    // Callback trampoline and thunks (MINK 1.1): bridge Windows x64 -> MINK stack ABI.
    code.bind_label(offsets.callback_common_label);
    emit_callback_common(code);
    code.bind_label(offsets.callback_thunks_label);
    emit_callback_thunks(code, offsets.callback_common_label);

    offsets
}

/// Emits the message data into `code` (after the services): the
/// concatenated error messages, the error-index table (offset, length
/// pairs, one per error number), the CRLF constant, and the collection
/// descriptor tables (Session 101, Wave B). Binds the labels the
/// services reference.
pub(crate) fn emit_data(
    code: &mut Code,
    offsets: &RuntimeOffsets,
    descs: &[u8],
    desc_lists: &[u8],
) {
    // Error messages in number order (E-R01 first). Each message is the
    // full diagnostic line the runtime writes to stderr.
    let mut kinds = [
        RuntimeErrorKind::InitFailed,
        RuntimeErrorKind::OutOfMemory,
        RuntimeErrorKind::TableExhausted,
        RuntimeErrorKind::InvalidFree,
        RuntimeErrorKind::OutOfBounds,
        RuntimeErrorKind::Leak,
        RuntimeErrorKind::Misaligned,
        RuntimeErrorKind::InvalidSize,
        RuntimeErrorKind::StringIndexOutOfRange,
        RuntimeErrorKind::ArrayIndexOutOfRange,
        RuntimeErrorKind::MissingKey,
        RuntimeErrorKind::ThreadCreateFailed,
        RuntimeErrorKind::InvalidTaskHandle,
        RuntimeErrorKind::IntegerDivisionByZero,
        RuntimeErrorKind::ArithmeticOverflow,
    ];
    kinds.sort_by_key(|kind| kind.number());
    let messages = kinds
        .iter()
        .map(|kind| {
            format!(
                "mink: runtime error[{}]: {}\r\n",
                kind.code(),
                kind.message()
            )
        })
        .collect::<Vec<_>>();

    // The message blob, then the table of (offset, length) pairs indexed
    // by (error number - 1) * 16 bytes.
    let mut blob = Vec::new();
    let mut table = Vec::with_capacity(kinds.len() * 16);
    for message in &messages {
        table.extend_from_slice(&(blob.len() as u64).to_le_bytes());
        table.extend_from_slice(&(message.len() as u64).to_le_bytes());
        blob.extend_from_slice(message.as_bytes());
    }

    code.bind_label(offsets.msg_blob_label);
    code.bytes(&blob);
    code.bind_label(offsets.msg_table_label);
    code.bytes(&table);
    code.bind_label(offsets.crlf_label);
    code.bytes(b"\r\n");
    // The environment-variable names `rt_home_dir` queries (Session 100,
    // W14), each NUL-terminated for `GetEnvironmentVariableA`.
    code.bind_label(offsets.profile_label);
    code.bytes(b"USERPROFILE\0");
    code.bind_label(offsets.home_drive_label);
    code.bytes(b"HOMEDRIVE\0");
    code.bind_label(offsets.home_path_label);
    code.bytes(b"HOMEPATH\0");
    // The collection descriptor tables (Session 101, Wave B): first the
    // 16-byte descriptor entries, then the field/variant lists. The
    // runtime collection services reach them RIP-relative through the
    // labels, so the tables are as much a part of the image as the error
    // messages.
    code.bind_label(offsets.desc_table_label);
    code.bytes(descs);
    code.bind_label(offsets.desc_lists_label);
    code.bytes(desc_lists);
}

/// The standard MINK-function prologue: `push rbp; mov rbp, rsp`.
fn prologue(code: &mut Code) {
    code.u8(0x55);
    code.bytes(&[0x48, 0x89, 0xE5]);
}

/// `mov rcx, error_number; call rt_fail` — a fatal error path. `rt_fail`
/// never returns. Shared with the user-function emitter for generated
/// bounds checks (array indexing, `E-R10`).
pub(crate) fn fail(code: &mut Code, number: u32) {
    code.mov_r32_imm32(Reg::Rcx, number);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Fail));
}

// ---------------------------------------------------------------------------
// Services
// ---------------------------------------------------------------------------

/// `rt_init`: reset the bump cursor and the free list, and record the
/// bounds of the image's immutable string-data region. The `.bss` state is
/// zero-initialized by the loader, so the resets are explicit no-ops that
/// keep the runtime state deterministic even if the loader contract
/// changes; the cursor is an offset from the arena base (a block lives at
/// `arena + offset`), so it starts at zero. The string-data bounds are
/// absolute addresses (positions within `.text`), read by the string
/// intrinsics to validate literal strings.
fn emit_init(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.mov_rip_imm32(PatchKind::Bss(BSS.cursor as u32), 0);
    code.mov_rip_imm32(PatchKind::Bss(BSS.free_head as u32), 0);
    // Session 125: the growth region starts unreserved/uncommitted.
    code.mov_rip_imm32(PatchKind::Bss(HEAP_BASE), 0);
    code.mov_rip_imm32(PatchKind::Bss(HEAP_COMMITTED), 0);
    code.lea_r_rip(Reg::Rax, PatchKind::Label(offsets.str_data_start));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(BSS.str_data_start as u32));
    code.lea_r_rip(Reg::Rax, PatchKind::Label(offsets.str_data_end));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(BSS.str_data_end as u32));
    // Initialize RNG state (non-zero seed for xorshift64*)
    code.movabs(Reg::Rax, 1u64);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(RNG_STATE));
    // Session 144: allocate the per-thread scratch slot once, before main.
    // The cell stores index + 1 because TLS index 0 is valid, so the
    // loader-zeroed 0 means "not allocated". TlsAlloc returning
    // TLS_OUT_OF_INDEXES (0xFFFFFFFF) leaves the cell 0: get then answers 0
    // and set is a no-op rather than an invalid-index call. The guard also
    // makes a second Init harmless (no leaked index, no state reset).
    let tls_ready = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(TLS_SLOT));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, tls_ready); // jnz — already allocated
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(IAT_TLS_ALLOC));
    code.add_rsp(32);
    // `mov eax, eax`: zero-extend the DWORD result (the Win64 ABI leaves the
    // upper half of RAX unspecified). Any index above 0x7FFF_FFFF — the
    // documented TLS_OUT_OF_INDEXES failure included — is not a usable slot.
    code.bytes(&[0x89, 0xC0]);
    code.cmp_r_imm32(Reg::Rax, 0x7FFF_FFFFu32);
    code.jcc_label(0x87, tls_ready); // ja — out of indices: stay unallocated
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(TLS_SLOT));
    code.bind_label(tls_ready);
    code.leave_ret();
}

/// `rt_alloc(size) -> addr` (size at `[rbp + 16]`).
///
/// Validated bump allocation with an address-ordered free list, exact
/// splitting of reused blocks, and a bounded liveness table: every returned
/// block is 16-aligned and recorded in the table as live, so later frees and
/// accesses are checked against it.
fn emit_alloc(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(32);
    rt_lock_acquire(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // size spill

    // Validate and align the size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.test_rr(Reg::Rax, Reg::Rax);
    let bad_size = code.label();
    code.jcc_label(0x8E, bad_size); // jle
    code.add_r_imm8(Reg::Rax, 15);
    code.and_r_imm8(Reg::Rax, 0xF0); // align up to 16
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);

    // Walk the address-ordered free list and reuse the FIRST block large
    // enough for this allocation. A too-small block is skipped and stays
    // on the list (it may serve a later small request); when no block fits
    // the whole list is preserved and the allocator bumps.
    //
    // The reused block is *split* when it is larger than the request: the
    // live block gets exactly the requested size (the liveness record is
    // the request, never the reused block's original size, so interior
    // validation cannot widen) and the remainder becomes an independent
    // free block. Every free block is a multiple of 16 bytes, so a
    // remainder is either absent or at least one alignment unit, which is
    // enough for the two-word free header (next, size). Re-feeding the
    // remainder is what makes a 64 KiB/1 KiB churn stay inside one 64 KiB
    // block instead of growing the arena until `E-R02`.
    // Registers: this service keeps the historical footprint (rax, rcx,
    // rdx, r8, r9). `rt_alloc` is an ordinary call under the documented
    // convention — `rbp`/`rsp` are the only callee-saved registers — so
    // callers must not hold values in r10/r11 across it; several emitted
    // services predate that rule, and clobbering those two here would
    // silently corrupt them (it truncated the `process_run` command line).
    let bump = code.label();
    let record = code.label();
    let walk = code.label();
    let reuse = code.label();
    let unlink = code.label();
    let unlink_head = code.label();
    code.xor_rr32(Reg::R8, Reg::R8); // prev = null
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(BSS.free_head as u32));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, bump); // jz (empty free list)
    code.bind_label(walk);
    // Read the saved size from [block+8].
    code.mov_r_mem(Reg::Rdx, Reg::Rax, 8); // Rdx = block size
    code.cmp_r_mem(Reg::Rdx, Reg::Rbp, -8); // size vs needed
    code.jcc_label(0x8D, reuse); // jge — large enough, reuse this block
    code.mov_rr(Reg::R8, Reg::Rax); // prev = current
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // Rax = next block
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, walk); // jnz — keep walking
    code.jmp_label(bump); // walked off the end: nothing fits

    code.bind_label(reuse);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // Rcx = fit's next link
    code.mov_r_mem(Reg::R9, Reg::Rbp, -8); // needed
    code.sub_rr(Reg::Rdx, Reg::R9); // Rdx = remainder after the split
    code.test_rr(Reg::Rdx, Reg::Rdx);
    code.jcc_label(0x84, unlink); // jz — the block is consumed exactly
    // Split: the remainder starts `needed` bytes into the fit and inherits
    // its successor link. Rcx becomes the replacement link.
    code.mov_r_mem(Reg::R9, Reg::Rbp, -8);
    code.add_rr(Reg::R9, Reg::Rax); // R9 = remainder address
    code.mov_mem_r(Reg::R9, 0, Reg::Rcx); // remainder.next = fit's next
    code.mov_mem_r(Reg::R9, 8, Reg::Rdx); // remainder.size = remainder
    code.mov_rr(Reg::Rcx, Reg::R9); // the remainder takes the fit's place
    // Unlink the fit: link the replacement (remainder or successor) where
    // the fit was. Blocks ahead of the fit stay on the list, so no free
    // capacity is ever dropped.
    code.bind_label(unlink);
    code.test_rr(Reg::R8, Reg::R8);
    code.jcc_label(0x84, unlink_head);
    code.mov_mem_r(Reg::R8, 0, Reg::Rcx); // prev.next = replacement
    code.jmp_label(record);
    code.bind_label(unlink_head);
    code.mov_rip_r(Reg::Rcx, PatchKind::Bss(BSS.free_head as u32));
    code.jmp_label(record);

    // Otherwise bump the cursor within the logical arena.
    //
    // Session 125: the heap is no longer capped at the `.bss` prefix. The
    // first `HEAP_BSS_BYTES` of the offset space live in `.bss`; anything
    // beyond is served from a growth region reserved lazily with
    // `VirtualAlloc(MEM_RESERVE)` and committed in `HEAP_COMMIT_CHUNK`
    // steps. A bump that crosses the committed frontier commits more; a
    // bump beyond `HEAP_MAX_BYTES` (or a failed reserve/commit) is E-R02,
    // so the ceiling stays diagnosable instead of silently truncating.
    code.bind_label(bump);
    code.mov_r_rip(Reg::Rcx, PatchKind::Bss(BSS.cursor as u32));
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    code.add_rr(Reg::Rax, Reg::Rdx); // tentative end offset
    // A block must live entirely in one backing region: the `.bss` prefix
    // and the growth region are not address-contiguous. When a block would
    // straddle the boundary, place it at the start of the growth region
    // and leave the remaining prefix tail unused (small waste, correct
    // contiguous blocks).
    let no_straddle = code.label();
    code.cmp_r_imm32(Reg::Rcx, HEAP_BSS_BYTES as u32);
    code.jcc_label(0x83, no_straddle); // jae — starts in growth already
    code.cmp_r_imm32(Reg::Rax, HEAP_BSS_BYTES as u32);
    code.jcc_label(0x86, no_straddle); // jbe — ends inside the prefix
    code.movabs(Reg::Rcx, HEAP_BSS_BYTES);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    code.add_rr(Reg::Rax, Reg::Rdx); // block start moved to the boundary
    code.bind_label(no_straddle);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // spill the new cursor
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx); // spill the block offset
    code.cmp_r_imm32(Reg::Rax, HEAP_MAX_BYTES as u32);
    let oom = code.label();
    code.jcc_label(0x87, oom); // ja

    // Capacity check: commit more when the new cursor crosses
    // `HEAP_BSS_BYTES + heap_committed`.
    let growth_ok = code.label();
    code.mov_r_rip(Reg::R8, PatchKind::Bss(HEAP_COMMITTED));
    code.movabs(Reg::R9, HEAP_BSS_BYTES);
    code.add_rr(Reg::R8, Reg::R9); // committed total
    code.cmp_rr(Reg::Rax, Reg::R8);
    code.jcc_label(0x86, growth_ok); // jbe — capacity already committed

    // Reserve the growth region once (lazy: small programs never call
    // VirtualAlloc at all).
    let reserved = code.label();
    code.mov_r_rip(Reg::R9, PatchKind::Bss(HEAP_BASE));
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x85, reserved); // jnz — already reserved
    code.sub_rsp(32);
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // lpAddress = NULL
    code.movabs(Reg::Rdx, HEAP_GROWTH_RESERVE);
    code.movabs(Reg::R8, 0x2000); // MEM_RESERVE
    code.movabs(Reg::R9, 0x01); // PAGE_NOACCESS
    code.call_rip(PatchKind::Iat(IAT_VIRTUAL_ALLOC));
    code.add_rsp(32);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, oom); // jz — reserve failed
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(HEAP_BASE));
    code.bind_label(reserved);

    // Commit `align_up(need, HEAP_COMMIT_CHUNK)` bytes at
    // `heap_base + heap_committed`, clamped to the reservation.
    code.mov_r_rip(Reg::R9, PatchKind::Bss(HEAP_BASE)); // base
    code.mov_r_rip(Reg::R8, PatchKind::Bss(HEAP_COMMITTED)); // committed
    code.movabs(Reg::R10, HEAP_BSS_BYTES);
    code.add_rr(Reg::R10, Reg::R8);
    code.mov_r_mem(Reg::R11, Reg::Rbp, -24); // new cursor
    code.sub_rr(Reg::R11, Reg::R10); // need
    code.movabs(Reg::R10, HEAP_COMMIT_CHUNK - 1);
    code.add_rr(Reg::R11, Reg::R10);
    code.movabs(Reg::R10, !(HEAP_COMMIT_CHUNK - 1));
    code.and_rr(Reg::R11, Reg::R10); // aligned chunk
    code.movabs(Reg::R10, HEAP_GROWTH_RESERVE);
    code.sub_rr(Reg::R10, Reg::R8); // remaining reservation
    code.cmp_rr(Reg::R11, Reg::R10);
    let chunk_ok = code.label();
    code.jcc_label(0x86, chunk_ok); // jbe
    code.mov_rr(Reg::R11, Reg::R10); // clamp
    code.bind_label(chunk_ok);
    code.mov_rr(Reg::Rcx, Reg::R9);
    code.add_rr(Reg::Rcx, Reg::R8); // base + committed
    code.mov_rr(Reg::Rdx, Reg::R11); // size
    code.movabs(Reg::R8, 0x1000); // MEM_COMMIT
    code.movabs(Reg::R9, 0x04); // PAGE_READWRITE
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(IAT_VIRTUAL_ALLOC));
    code.add_rsp(32);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, oom); // jz — commit failed
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(HEAP_COMMITTED));
    code.add_rr(Reg::Rax, Reg::R11);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(HEAP_COMMITTED));
    code.bind_label(growth_ok);

    // Store the new cursor, then translate the block's offset to its
    // absolute address: the `.bss` prefix below `HEAP_BSS_BYTES`, the
    // growth region above it.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32); // adjusted block offset
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24); // new cursor
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(BSS.cursor as u32));
    code.mov_rr(Reg::Rax, Reg::Rcx); // block offset
    let in_growth = code.label();
    let translated = code.label();
    code.cmp_r_imm32(Reg::Rcx, HEAP_BSS_BYTES as u32);
    code.jcc_label(0x83, in_growth); // jae
    code.lea_r_rip(Reg::Rdx, PatchKind::Bss(BSS.arena as u32));
    code.add_rr(Reg::Rax, Reg::Rdx); // absolute block address (prefix)
    code.jmp_label(translated);
    code.bind_label(in_growth);
    code.movabs(Reg::Rdx, HEAP_BSS_BYTES);
    code.sub_rr(Reg::Rax, Reg::Rdx);
    code.mov_r_rip(Reg::Rdx, PatchKind::Bss(HEAP_BASE));
    code.add_rr(Reg::Rax, Reg::Rdx); // absolute block address (growth)
    code.bind_label(translated);

    // Record the allocation in the first dead table slot.
    code.bind_label(record);
    let scan = code.label();
    let found = code.label();
    let table_full = code.label();
    code.lea_r_rip(Reg::Rcx, PatchKind::Bss(BSS.table as u32));
    code.lea_r_mem(Reg::Rdx, Reg::Rcx, TABLE_BYTES);
    code.bind_label(scan);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x83, table_full); // jae
    code.cmp_mem_imm8(Reg::Rcx, 16, 0);
    code.jcc_label(0x84, found); // je
    code.add_r_imm8(Reg::Rcx, 24);
    code.jmp_label(scan);
    code.bind_label(found);
    code.mov_mem_r(Reg::Rcx, 0, Reg::Rax);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.mov_mem_r(Reg::Rcx, 8, Reg::Rdx);
    // Session 197: stamp the slot with a fresh generation. Every allocation
    // that reuses this block — collection or raw — must invalidate handles
    // issued for its previous occupant. The previous generation is carried
    // by the block itself (`emit_free` writes it at `block + 16`, where the
    // free list has room), so the counter advances even when the slot that
    // held the previous occupant has since been reused for another block.
    // The slot value is `(gen << 32) | live`; the live flag is the low byte
    // and the generation wraps at 16 bits.
    code.mov_r_mem(Reg::Rdx, Reg::Rax, 16); // block lineage
    code.add_r_imm8(Reg::Rdx, 1);
    code.movabs(Reg::R8, 0xFFFF);
    code.and_rr(Reg::Rdx, Reg::R8);
    code.shl_r_imm8(Reg::Rdx, LIVE_ENTRY_GENERATION_SHIFT);
    code.movabs(Reg::R8, 1);
    code.or_rr(Reg::Rdx, Reg::R8);
    code.mov_mem_r(Reg::Rcx, 16, Reg::Rdx);
    rt_lock_release(code);
    code.leave_ret();

    code.bind_label(bad_size);
    fail(code, 8); // E-R08
    code.bind_label(oom);
    fail(code, 2); // E-R02
    code.bind_label(table_full);
    fail(code, 3); // E-R03
}

/// Emits the lazy setup of the stdio capture region: one
/// `VirtualAlloc(MEM_RESERVE | MEM_COMMIT)` of [`STDIO_CAPTURE_BYTES`],
/// stored in [`BSS.stdio_capture_base`]. A failed allocation is `E-R02`.
/// Private convention: clobbers `rax`, `rcx`, `rdx`, `r8`, `r9`; the
/// region base ends up in `rax` (the caller usually reloads it).
fn ensure_stdio_capture(code: &mut Code) {
    let have = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(STDIO_CAPTURE));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, have); // jnz — already set up
    code.sub_rsp(32);
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // lpAddress = NULL
    code.movabs(Reg::Rdx, crate::runtime::abi::STDIO_CAPTURE_BYTES);
    code.movabs(Reg::R8, 0x3000); // MEM_RESERVE | MEM_COMMIT
    code.movabs(Reg::R9, 0x04); // PAGE_READWRITE
    code.call_rip(PatchKind::Iat(IAT_VIRTUAL_ALLOC));
    code.add_rsp(32);
    code.test_rr(Reg::Rax, Reg::Rax);
    let ok = code.label();
    code.jcc_label(0x85, ok); // jnz — committed
    fail(code, 2); // E-R02: the capture region could not be committed
    code.bind_label(ok);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(STDIO_CAPTURE));
    code.bind_label(have);
}

/// `rt_free(ptr)` (ptr at `[rbp + 16]`).
///
/// The pointer must be the 16-aligned exact start of a live allocation;
/// anything else (a double free, a never-allocated or interior pointer,
/// `null`, or a misaligned address) is a structured runtime error.
fn emit_free(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(32);
    rt_lock_acquire(code);
    // Forget the remembered block: generated code must never read through the cache into a freed block.
    code.xor_rr32(Reg::R8, Reg::R8);
    code.mov_rip_r(Reg::R8, PatchKind::Bss(MEMCACHE_END));
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);

    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    // Freeing an immutable image literal is a safe no-op: image string
    // data is immortal and was never heap-allocated, so there is nothing
    // to release. This lets consuming stdlib functions free their Owned
    // Str parameters unconditionally (callers may legitimately pass
    // literals, which the checker cannot distinguish at runtime).
    // Heap misuse below is still fully detected: double frees and free
    // of non-live pointers fall through this check and fail E-R04.
    let not_image = code.label();
    code.mov_r_rip(Reg::Rcx, PatchKind::Bss(BSS.str_data_start as u32));
    code.cmp_rr(Reg::Rax, Reg::Rcx);
    code.jcc_label(0x82, not_image); // jb — below the image region
    code.mov_r_rip(Reg::Rdx, PatchKind::Bss(BSS.str_data_end as u32));
    code.cmp_rr(Reg::Rax, Reg::Rdx);
    code.jcc_label(0x83, not_image); // jae — at/above the image region
    code.xor_rr32(Reg::Rax, Reg::Rax);
    rt_lock_release(code);
    code.leave_ret(); // inside the image region: no-op success
    code.bind_label(not_image);

    code.test_rr(Reg::Rax, Reg::Rax);
    let invalid = code.label();
    code.jcc_label(0x84, invalid); // jz (null free)
    code.test_r_imm32(Reg::Rax, 15);
    let misaligned = code.label();
    code.jcc_label(0x85, misaligned); // jnz

    // Find the live table slot whose start equals the pointer.
    let scan = code.label();
    let next = code.label();
    code.lea_r_rip(Reg::Rcx, PatchKind::Bss(BSS.table as u32));
    code.lea_r_mem(Reg::Rdx, Reg::Rcx, TABLE_BYTES);
    code.bind_label(scan);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x83, invalid); // jae
    code.cmp_r_mem(Reg::Rax, Reg::Rcx, 0);
    code.jcc_label(0x85, next); // jne
    code.cmp_mem_imm8(Reg::Rcx, 16, 0);
    code.jcc_label(0x84, invalid); // je (dead: double free)
    // Save the block's original size at [block+8] for the free-list
    // allocator to check on reuse.
    code.mov_r_mem(Reg::Rdx, Reg::Rcx, 8); // Rdx = slot.size
    code.mov_mem_r(Reg::Rax, 8, Reg::Rdx); // [block+8] = size

    // Session 197: carry the block's generation into its next life. The
    // lineage word lives at `block + 16`, inside the free list's metadata
    // area; blocks smaller than that have no generation history and cannot
    // hold a collection buffer (whose header starts at 24 bytes).
    let no_lineage = code.label();
    let retire = code.label();
    code.cmp_r_imm32(Reg::Rdx, 24);
    code.jcc_label(0x82, no_lineage); // jb
    code.mov_r_mem(Reg::R8, Reg::Rcx, 16);
    code.shr_r_imm8(Reg::R8, LIVE_ENTRY_GENERATION_SHIFT);
    code.mov_mem_r(Reg::Rax, 16, Reg::R8);
    // Session 204: never issue generation 0. A block whose occupant used
    // generation 0xFFFF is retired instead of being reused: after 65,536
    // reuses of one block the 16-bit tag would otherwise wrap and a stale
    // handle would match the new occupant again (ABA). Retiring costs one
    // block per 65,536 reuses and keeps every stale handle permanently
    // stale. Blocks below 24 bytes never carry collection handles and keep
    // the plain free-list path.
    code.cmp_r_imm32(Reg::R8, 0xFFFF);
    code.jcc_label(0x84, retire); // je — generation exhausted
    code.bind_label(no_lineage);

    // Mark dead and insert into the address-ordered free list, coalescing
    // with an adjacent free block before and/or after it. Coalescing is
    // what makes a split remainder reusable by the next large request: the
    // 1 KiB block handed out of a 64 KiB block merges straight back with
    // the 63 KiB remainder when it is freed. Adjacency is the exact
    // address equality `left.start + left.size == right.start`, which also
    // means the two ranges are contiguous, so a merge never spans unmapped
    // memory (blocks never straddle the `.bss`/growth boundary).
    //
    // Registers: this service keeps the historical footprint (rax, rcx,
    // rdx, r8) and spills the rest, because emitted callers are not
    // guaranteed to treat r9-r11 as volatile across a service call (see the
    // same note in `emit_alloc`). Frame slots: [rbp-8] block, [rbp-16]
    // block size, [rbp-24] predecessor, [rbp-32] successor.
    //
    // Rax = block, Rdx = block size, Rcx = its (now dead) table slot.
    code.mov_mem_imm32(Reg::Rcx, 16, 0);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rdx);
    code.xor_rr32(Reg::R8, Reg::R8); // prev = null
    code.mov_r_rip(Reg::Rcx, PatchKind::Bss(BSS.free_head as u32)); // cur
    let seek = code.label();
    let insert = code.label();
    let try_next = code.label();
    let plain_link = code.label();
    let link_block = code.label();
    let link_head = code.label();
    let freed = code.label();
    code.bind_label(seek);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, insert); // end of list: append
    code.cmp_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.jcc_label(0x87, insert); // cur > block: insert before cur
    code.mov_rr(Reg::R8, Reg::Rcx); // prev = cur
    code.mov_r_mem(Reg::Rcx, Reg::Rcx, 0); // cur = cur.next
    code.jmp_label(seek);
    code.bind_label(insert);
    code.mov_mem_r(Reg::Rbp, -24, Reg::R8);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx);

    // Coalesce with the predecessor when it ends exactly at this block.
    code.test_rr(Reg::R8, Reg::R8);
    code.jcc_label(0x84, try_next); // no predecessor
    code.mov_r_mem(Reg::Rdx, Reg::R8, 8); // prev.size
    code.mov_rr(Reg::Rax, Reg::R8);
    code.add_rr(Reg::Rax, Reg::Rdx); // prev end
    code.cmp_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.jcc_label(0x85, try_next); // jnz — not adjacent
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.add_rr(Reg::Rdx, Reg::Rax); // prev.size += block.size
    code.mov_mem_r(Reg::R8, 8, Reg::Rdx);
    // The merged block may now also touch the successor.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, freed);
    code.mov_rr(Reg::Rax, Reg::R8);
    code.add_rr(Reg::Rax, Reg::Rdx); // merged end
    code.cmp_rr(Reg::Rax, Reg::Rcx);
    code.jcc_label(0x85, freed); // jnz — successor not adjacent
    code.mov_r_mem(Reg::Rax, Reg::Rcx, 8); // cur.size
    code.add_rr(Reg::Rdx, Reg::Rax);
    code.mov_mem_r(Reg::R8, 8, Reg::Rdx);
    code.mov_r_mem(Reg::Rax, Reg::Rcx, 0); // cur.next
    code.mov_mem_r(Reg::R8, 0, Reg::Rax);
    code.jmp_label(freed);

    // Otherwise coalesce with the successor when it starts exactly at this
    // block's end.
    code.bind_label(try_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, plain_link); // empty tail: link as the last block
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx); // block end
    code.cmp_rr(Reg::Rax, Reg::Rcx);
    code.jcc_label(0x85, plain_link); // jnz — not adjacent
    code.mov_r_mem(Reg::Rax, Reg::Rcx, 8); // cur.size
    code.add_rr(Reg::Rdx, Reg::Rax); // block.size += cur.size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rdx);
    code.mov_r_mem(Reg::Rdx, Reg::Rcx, 0); // cur.next
    code.mov_mem_r(Reg::Rax, 0, Reg::Rdx);
    code.jmp_label(link_block); // link where cur was

    code.bind_label(plain_link);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx);
    code.bind_label(link_block);
    code.test_rr(Reg::R8, Reg::R8);
    code.jcc_label(0x84, link_head);
    code.mov_mem_r(Reg::R8, 0, Reg::Rax);
    code.jmp_label(freed);
    code.bind_label(link_head);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(BSS.free_head as u32));
    code.bind_label(freed);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    rt_lock_release(code);
    code.leave_ret();

    code.bind_label(retire);
    // The block stays dead and is never linked into the free list, so its
    // address cannot be handed out again in this process.
    code.mov_mem_imm32(Reg::Rcx, 16, 0); // dead, generation cleared
    code.xor_rr32(Reg::Rax, Reg::Rax);
    rt_lock_release(code);
    code.leave_ret();

    code.bind_label(next);
    code.add_r_imm8(Reg::Rcx, 24);
    code.jmp_label(scan);

    code.bind_label(misaligned);
    fail(code, 7); // E-R07
    code.bind_label(invalid);
    fail(code, 4); // E-R04
}

/// `rt_mem_load(addr) -> word` (addr at `[rbp + 16]`).
///
/// The 8-byte word at `addr` must lie entirely inside a live allocation.
fn emit_mem_load(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16);
    rt_lock_acquire(code);

    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.test_r_imm32(Reg::Rax, 7);
    let misaligned = code.label();
    code.jcc_label(0x85, misaligned); // jnz

    let scan = code.label();
    let next = code.label();
    let oob = code.label();
    code.lea_r_rip(Reg::Rcx, PatchKind::Bss(BSS.table as u32));
    code.lea_r_mem(Reg::Rdx, Reg::Rcx, TABLE_BYTES);
    code.bind_label(scan);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x83, oob); // jae
    code.cmp_mem_imm8(Reg::Rcx, 16, 0);
    code.jcc_label(0x84, next); // je — dead entry, skip
    code.mov_r_mem(Reg::R8, Reg::Rcx, 0); // start
    code.cmp_rr(Reg::Rax, Reg::R8);
    code.jcc_label(0x82, next); // jb
    code.mov_r_mem(Reg::R9, Reg::Rcx, 8); // size
    code.add_rr(Reg::R9, Reg::R8); // end = start + size
    code.cmp_rr(Reg::Rax, Reg::R9);
    code.jcc_label(0x83, next); // jae
    code.mov_rr(Reg::R10, Reg::Rax);
    code.add_r_imm8(Reg::R10, 8);
    code.cmp_rr(Reg::R10, Reg::R9);
    code.jcc_label(0x87, oob); // ja
    code.mov_rip_r(Reg::R8, PatchKind::Bss(MEMCACHE_START));
    code.mov_rip_r(Reg::R9, PatchKind::Bss(MEMCACHE_END));
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0);
    rt_lock_release(code);
    code.leave_ret();

    code.bind_label(next);
    code.add_r_imm8(Reg::Rcx, 24);
    code.jmp_label(scan);

    code.bind_label(misaligned);
    fail(code, 7); // E-R07
    code.bind_label(oob);
    fail(code, 5); // E-R05
}

/// `rt_mem_store(addr, value)` (addr at `[rbp + 16]`, value at `[rbp + 24]`).
fn emit_mem_store(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16);
    rt_lock_acquire(code);

    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.test_r_imm32(Reg::Rax, 7);
    let misaligned = code.label();
    code.jcc_label(0x85, misaligned); // jnz

    let scan = code.label();
    let next = code.label();
    let oob = code.label();
    code.lea_r_rip(Reg::Rdx, PatchKind::Bss(BSS.table as u32));
    code.lea_r_mem(Reg::R8, Reg::Rdx, TABLE_BYTES);
    code.bind_label(scan);
    code.cmp_rr(Reg::Rdx, Reg::R8);
    code.jcc_label(0x83, oob); // jae
    code.cmp_mem_imm8(Reg::Rdx, 16, 0);
    code.jcc_label(0x84, next); // je — dead entry, skip
    code.mov_r_mem(Reg::R9, Reg::Rdx, 0); // start
    code.cmp_rr(Reg::Rax, Reg::R9);
    code.jcc_label(0x82, next); // jb
    code.mov_r_mem(Reg::R10, Reg::Rdx, 8); // size
    code.add_rr(Reg::R10, Reg::R9); // end
    code.cmp_rr(Reg::Rax, Reg::R10);
    code.jcc_label(0x83, next); // jae
    code.mov_rr(Reg::R11, Reg::Rax);
    code.add_r_imm8(Reg::R11, 8);
    code.cmp_rr(Reg::R11, Reg::R10);
    code.jcc_label(0x87, oob); // ja
    code.mov_rip_r(Reg::R9, PatchKind::Bss(MEMCACHE_START));
    code.mov_rip_r(Reg::R10, PatchKind::Bss(MEMCACHE_END));
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    rt_lock_release(code);
    code.leave_ret();

    code.bind_label(next);
    code.add_r_imm8(Reg::Rdx, 24);
    code.jmp_label(scan);

    code.bind_label(misaligned);
    fail(code, 7); // E-R07
    code.bind_label(oob);
    fail(code, 5); // E-R05
}

/// `rt_str_alloc(size) -> Str` (size at `[rbp + 16]`): allocate a
/// length-prefixed string blob of `size` bytes through the regular
/// allocator (`8 + size` bytes) and write the length prefix at the block
/// start. The block's data bytes are zero on fresh bumps and retain old
/// contents on free-list reuse, matching `rt_alloc`. A negative size is
/// `E-R08`; the allocator reports exhaustion (`E-R02`/`E-R03`) itself.
fn emit_str_alloc(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16); // [rbp-8] holds the size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.test_rr(Reg::Rax, Reg::Rax);
    let bad_size = code.label();
    code.jcc_label(0x8C, bad_size); // js
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);

    // Allocate 8 + size bytes through `rt_alloc` (the argument is pushed
    // with alignment padding, so the stack stays 16-aligned at the call).
    code.add_r_imm8(Reg::Rax, 8);
    code.sub_rsp(8);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(16);

    // Write the length prefix: [rax] = size.
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rdx);
    code.leave_ret();

    code.bind_label(bad_size);
    fail(code, 8); // E-R08
}

/// `rt_str_free(s)` (s at `[rbp + 16]`): deallocate the string blob at `s`.
/// The block must be the exact start of a live allocation (`E-R04`/`E-R07`
/// otherwise, matching `rt_free`); freeing an immutable image literal is a
/// safe no-op (see `emit_free`).
fn emit_str_free(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.sub_rsp(8);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Free));
    code.add_rsp(16);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
}

/// `rt_str_len(s) -> Int` (s at `[rbp + 16]`): the byte length of a
/// validated string (`E-R05` when `s` is neither a live heap string nor an
/// image literal).
fn emit_str_len(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrValidate));
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // len = [s]
    code.leave_ret();
}

/// `rt_str_byte(s, index) -> Int` (s at `[rbp + 16]`, index at `[rbp + 24]`):
/// the byte of a validated string at `index`, bounds-checked against the
/// length prefix (`E-R09` out of range, `E-R05` for an invalid string).
fn emit_str_byte(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrValidate));
    code.mov_r_mem(Reg::R8, Reg::Rbp, 24); // index
    code.test_rr(Reg::R8, Reg::R8);
    let oob = code.label();
    code.jcc_label(0x8C, oob); // js
    code.mov_r_mem(Reg::R9, Reg::Rax, 0); // len
    code.cmp_rr(Reg::R8, Reg::R9);
    code.jcc_label(0x83, oob); // jae
    code.add_r_imm8(Reg::Rax, 8); // data base
    code.add_rr(Reg::Rax, Reg::R8); // data base + index
    code.movzx_byte(Reg::Rax, Reg::Rax, 0);
    code.leave_ret();

    code.bind_label(oob);
    fail(code, 9); // E-R09
}

/// `rt_str_set_byte(s, index, value)` (s at `[rbp + 16]`, index at
/// `[rbp + 24]`, value at `[rbp + 32]`): write the low byte of `value` at
/// `index` of a *heap* string (immutable image literals are rejected with
/// `E-R05`; an out-of-range index is `E-R09`).
fn emit_str_set_byte(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrValidateHeap));
    code.mov_r_mem(Reg::R8, Reg::Rbp, 24); // index
    code.test_rr(Reg::R8, Reg::R8);
    let oob = code.label();
    code.jcc_label(0x8C, oob); // js
    code.mov_r_mem(Reg::R9, Reg::Rax, 0); // len
    code.cmp_rr(Reg::R8, Reg::R9);
    code.jcc_label(0x83, oob); // jae
    code.add_r_imm8(Reg::Rax, 8); // data base
    code.add_rr(Reg::Rax, Reg::R8); // data base + index
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 32); // value
    code.mov_mem_r8(Reg::Rax, 0, Reg::Rcx);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();

    code.bind_label(oob);
    fail(code, 9); // E-R09
}

/// The largest string whose complete line is assembled in the per-call
/// stack buffer. The frame is 4,096 bytes: eight bytes of spills at
/// `[rbp-8..-32]` and a 4,064-byte buffer at `[rbp-4096..-33]`, so a
/// 4,062-byte payload plus its CRLF fits exactly. Longer strings use a
/// temporary runtime heap block instead of truncating or writing the payload
/// and CRLF separately.
const PRINT_STR_STACK_CAP: u32 = 4062;

/// `rt_print_str(s)` (s at `[rbp + 16]`): write the bytes of a validated
/// string plus a CRLF to stdout as **one** write.
///
/// The old path wrote the payload and then the shared CRLF label in two
/// calls, so concurrent printers could interleave the writes and split each
/// other's lines. The line is now assembled in per-call storage first:
///
/// - `[rbp-8]` length, `[rbp-16]` source data, `[rbp-24]` line buffer,
///   `[rbp-32]` 0 for the stack buffer / 1 for a heap block;
/// - `[rbp-4096 .. rbp-33)` is a 4,064-byte stack buffer; lines up to
///   [`PRINT_STR_STACK_CAP`] bytes use it with no allocation;
/// - a longer line is allocated from the validated runtime heap (which is
///   already required to print a `Str`, because `StrValidate` needs the
///   image region recorded by `rt_init`), filled, and freed here.
///
/// No shared scratch, lock, or thread-local buffer is involved. A heap
/// allocation failure is the existing allocator error (E-R02); no line is
/// truncated and no half-written line is emitted.
fn emit_print_str(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(4096);

    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrValidate));
    code.mov_r_mem(Reg::R8, Reg::Rax, 0); // len
    code.mov_mem_r(Reg::Rbp, -8, Reg::R8);
    code.lea_r_mem(Reg::R8, Reg::Rax, 8); // data base
    code.mov_mem_r(Reg::Rbp, -16, Reg::R8);

    let heap_line = code.label();
    let copy_line = code.label();
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.cmp_r_imm32(Reg::Rax, PRINT_STR_STACK_CAP);
    code.jcc_label(0x87, heap_line); // ja — longer than the stack buffer

    code.lea_r_mem(Reg::Rax, Reg::Rbp, -4096);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.mov_mem_imm32(Reg::Rbp, -32, 0);
    code.jmp_label(copy_line);

    code.bind_label(heap_line);
    // Alloc(len + 2) through the same runtime allocator used by StrAlloc.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.add_r_imm8(Reg::Rax, 2);
    code.sub_rsp(8);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.mov_mem_imm32(Reg::Rbp, -32, 1);

    code.bind_label(copy_line);
    code.mov_r_mem(Reg::R9, Reg::Rbp, -24); // destination
    code.mov_r_mem(Reg::R10, Reg::Rbp, -16); // source
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8); // count
    let copy_loop = code.label();
    let copied = code.label();
    code.bind_label(copy_loop);
    code.test_rr(Reg::Rdx, Reg::Rdx);
    code.jcc_label(0x84, copied); // jz
    code.movzx_byte(Reg::Rax, Reg::R10, 0);
    code.mov_mem_r8(Reg::R9, 0, Reg::Rax);
    code.add_r_imm8(Reg::R9, 1);
    code.add_r_imm8(Reg::R10, 1);
    code.sub_r_imm32(Reg::Rdx, 1);
    code.jmp_label(copy_loop);
    code.bind_label(copied);

    // Append the CRLF after the payload and write the whole line once.
    code.mov_mem_imm8(Reg::R9, 0, b'\r');
    code.mov_mem_imm8(Reg::R9, 1, b'\n');
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_r_imm8(Reg::Rdx, 2);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::WriteStdout));

    let done = code.label();
    code.cmp_mem8_imm8(Reg::Rbp, -32, 0);
    code.jcc_label(0x84, done); // stack path: nothing to free
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.sub_rsp(8);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Free));
    code.add_rsp(16);

    code.bind_label(done);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
}

/// Internal string-pointer validator: `rt_str_validate(rax = s) -> s`, or
/// `E-R05`. With `heap_only`, only a live heap-block start is accepted
/// (used by `rt_str_set_byte`, which cannot write immutable image data);
/// otherwise a pointer into the image's string-data region is accepted too
/// (used by every read). Uses the private register convention: `rax` in
/// and out; `rcx`/`rdx`/`r8`/`r9` are scratch. Never calls out (the `E-R05`
/// path goes through `rt_fail`), so its frame needs no extra alignment.
fn emit_str_validate(code: &mut Code, heap_only: bool) {
    prologue(code);
    code.sub_rsp(16);

    // Fast path for `Str` reads (Session 280): image literals live in a known
    // range, so proving one valid costs two loads instead of the full table
    // scan. Byte loops almost always read from a literal or a buffer, and the
    // scan made that quadratic.
    if !heap_only {
        let check_heap = code.label();
        code.mov_r_rip(Reg::Rcx, PatchKind::Bss(BSS.str_data_start as u32));
        code.mov_r_rip(Reg::Rdx, PatchKind::Bss(BSS.str_data_end as u32));
        code.cmp_rr(Reg::Rax, Reg::Rcx);
        code.jcc_label(0x82, check_heap); // jb — below the image region
        code.cmp_rr(Reg::Rax, Reg::Rdx);
        code.jcc_label(0x83, check_heap); // jae — one past its end
        code.leave_ret(); // an immutable image literal
        code.bind_label(check_heap);
    }

    // Fast path (Session 280): the hint records the liveness entry that
    // validated the previous string, so the steady state of a byte loop (the
    // same output buffer, byte after byte) is two loads instead of a scan of
    // all 1024 entries. The hint is only trusted after re-reading the entry's
    // live flag and start address, so a freed or reused block falls through
    // to the full scan below.
    let scan = code.label();
    let scan_loop = code.label();
    let next = code.label();
    let not_heap = code.label();
    let not_heap_next = code.label();
    let fail5 = code.label();
    code.mov_r_rip(Reg::R9, PatchKind::Bss(BSS.str_validate_start as u32));
    code.cmp_rr(Reg::R9, Reg::Rax);
    code.jcc_label(0x85, scan); // jne — not the hinted string
    code.mov_r_rip(Reg::R10, PatchKind::Bss(BSS.str_validate_slot as u32));
    code.lea_r_rip(Reg::Rcx, PatchKind::Bss(BSS.table as u32));
    code.add_rr(Reg::Rcx, Reg::R10);
    code.cmp_mem_imm8(Reg::Rcx, 16, 0);
    code.jcc_label(0x84, scan); // je — hinted entry has been freed
    code.cmp_r_mem(Reg::Rax, Reg::Rcx, 0);
    code.jcc_label(0x85, scan); // jne — entry now holds another block
    code.leave_ret(); // still the live start of `s`

    // Scan the liveness table for a live entry whose start equals `s`.
    code.bind_label(scan);
    code.lea_r_rip(Reg::Rcx, PatchKind::Bss(BSS.table as u32));
    code.lea_r_mem(Reg::Rdx, Reg::Rcx, TABLE_BYTES);
    code.bind_label(scan_loop);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x83, not_heap); // jae
    code.cmp_mem_imm8(Reg::Rcx, 16, 0);
    code.jcc_label(0x84, next); // je — dead entry
    code.cmp_r_mem(Reg::Rax, Reg::Rcx, 0);
    code.jcc_label(0x85, next); // jne — different start
    // A live heap string: arm the fast-path hint with this entry, then
    // return. `rcx` is the entry address; the hint stores its byte offset.
    code.lea_r_rip(Reg::Rdx, PatchKind::Bss(BSS.table as u32));
    code.sub_rr(Reg::Rcx, Reg::Rdx);
    code.mov_rip_r(Reg::Rcx, PatchKind::Bss(BSS.str_validate_slot as u32));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(BSS.str_validate_start as u32));
    code.leave_ret();

    code.bind_label(next);
    code.add_r_imm8(Reg::Rcx, 24);
    code.jmp_label(scan_loop);

    // Not a heap block: only the image's immutable string-data region is
    // a valid home for a literal string (and only for reads).
    code.bind_label(not_heap);
    if heap_only {
        code.jmp_label(fail5);
    } else {
        // Check the runtime-owned stdio capture windows (stdin, stdout,
        // stderr): accessors hand out borrowed views into them.
        let check_image = code.label();
        code.mov_r_rip(Reg::Rcx, PatchKind::Bss(STDIO_CAPTURE));
        code.test_rr(Reg::Rcx, Reg::Rcx);
        code.jcc_label(0x84, check_image); // no region yet
        code.cmp_rr(Reg::Rax, Reg::Rcx);
        code.jcc_label(0x84, not_heap_next); // stdin window
        code.movabs(Reg::R11, STDIO_STDOUT_OFF);
        code.add_rr(Reg::R11, Reg::Rcx);
        code.cmp_rr(Reg::Rax, Reg::R11);
        code.jcc_label(0x84, not_heap_next); // stdout window
        code.movabs(Reg::R11, STDIO_STDERR_OFF);
        code.add_rr(Reg::R11, Reg::Rcx);
        code.cmp_rr(Reg::Rax, Reg::R11);
        code.jcc_label(0x84, not_heap_next); // stderr window
        // Check image immutable string-data region
        code.bind_label(check_image);
        code.mov_r_rip(Reg::Rcx, PatchKind::Bss(BSS.str_data_start as u32));
        code.mov_r_rip(Reg::Rdx, PatchKind::Bss(BSS.str_data_end as u32));
        code.cmp_rr(Reg::Rax, Reg::Rcx);
        code.jcc_label(0x82, fail5); // jb
        code.cmp_rr(Reg::Rax, Reg::Rdx);
        code.jcc_label(0x83, fail5); // jae
        code.bind_label(not_heap_next);
        code.leave_ret();
    }

    code.bind_label(fail5);
    fail(code, 5); // E-R05
}

/// `rt_print_int(value)` (value at `[rbp + 16]`): decimal conversion into
/// a per-call stack scratch area, then one write of the digits (with a `-`
/// sign for negatives) and the CRLF to stdout.
///
/// The scratch is stack memory on purpose: it used to be the process-global
/// `.bss` `print_buf`, which two threads printing at once overwrote between
/// formatting and writing, so a worker could print another thread's digits.
/// Appending the CRLF to the same buffer makes one print one write, so
/// concurrent calls cannot split each other's lines. Nothing here reads
/// runtime-initialized state — the image's `.bss` only has to be zeroed by
/// the loader, and the write thunk fetches the stdout handle lazily — so the
/// first print needs no `rt_init`.
fn emit_print_int(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    // [rbp-8] value; digits at [rbp-17] downward; CRLF at -16,-15.
    code.sub_rsp(48);

    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // save the value for the sign

    // Build the digits from the end of the stack scratch downward.
    code.lea_r_mem(Reg::R8, Reg::Rbp, -17);
    code.test_rr(Reg::Rax, Reg::Rax);
    let digits = code.label();
    let digit_loop = code.label();
    code.jcc_label(0x89, digits); // jns
    code.neg_r(Reg::Rax);
    code.bind_label(digits);
    code.bind_label(digit_loop);
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.mov_r32_imm32(Reg::Rcx, 10);
    code.div_r(Reg::Rcx); // unsigned rdx:rax / rcx
    code.add_r_imm8(Reg::Rdx, b'0');
    code.mov_mem_r8(Reg::R8, 0, Reg::Rdx);
    code.dec_r(Reg::R8);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, digit_loop); // jnz

    // A negative value gets a leading '-'.
    let write = code.label();
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x89, write); // jns
    code.mov_mem_imm8(Reg::R8, 0, b'-');
    code.dec_r(Reg::R8);

    // Append the CRLF after the last digit and write digits+CRLF at once.
    code.bind_label(write);
    code.mov_mem_imm8(Reg::Rbp, -16, b'\r');
    code.mov_mem_imm8(Reg::Rbp, -15, b'\n');
    code.lea_r_mem(Reg::Rcx, Reg::R8, 1); // buffer start
    code.lea_r_mem(Reg::Rdx, Reg::Rbp, -14);
    code.sub_rr(Reg::Rdx, Reg::Rcx); // length
    code.call_patch(PatchKind::RuntimeService(RuntimeService::WriteStdout));

    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
}

/// `rt_print_char(value)` (value at `[rbp + 16]`): write the single byte
/// of the character plus a CRLF to stdout. The char model is byte-sized
/// (layout `(1, 1)`), so the low byte of the value word is the character.
/// `rt_int_to_float(n: Int) -> Float`: convert integer to float.
fn emit_int_to_float(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // n
    // cvtsi2sd xmm0, [rsp] — need to put on stack first
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    // F2 REX.W 0F 2A 04 24 = cvtsi2sd xmm0, [rsp]
    code.bytes(&[0xF2, 0x48, 0x0F, 0x2A, 0x04, 0x24]);
    // Store xmm0 back to stack, return as Int bits
    // F2 0F 11 04 24 = movsd [rsp], xmm0
    code.bytes(&[0xF2, 0x0F, 0x11, 0x04, 0x24]);
    code.mov_r_mem(Reg::Rax, Reg::Rsp, 0);
    code.add_rsp(8);
    code.leave_ret();
}

/// `rt_float_to_int(f: Float) -> Int`: truncate float to integer.
fn emit_float_to_int(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // bits
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    // F2 0F 10 04 24 = movsd xmm0, [rsp]
    code.bytes(&[0xF2, 0x0F, 0x10, 0x04, 0x24]);
    code.add_rsp(8);
    // F2 REX.W 0F 2C C0 = cvttsd2si rax, xmm0
    code.bytes(&[0xF2, 0x48, 0x0F, 0x2C, 0xC0]);
    code.leave_ret();
}

fn emit_print_char(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(16); // [rbp-16] char, [rbp-15] CR, [rbp-14] LF
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r8(Reg::Rbp, -16, Reg::Rax);
    code.mov_mem_imm8(Reg::Rbp, -15, b'\r');
    code.mov_mem_imm8(Reg::Rbp, -14, b'\n');
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_r32_imm32(Reg::Rdx, 3);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::WriteStdout));
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
}

/// `rt_print_float(value)` (value at `[rbp + 16]`): the deterministic
/// decimal representation of the double, then a CRLF.
///
/// Format (17 significant digits, round-half-even, `%g`-style):
/// - `NaN`, `Inf`/`-Inf` for non-finite values;
/// - fixed notation when `-4 <= E < 17` (e.g. `0.015`, `123456.25`);
/// - otherwise scientific: `d[.dddd]e+XX` / `e-XX`, the exponent sign
///   always present (e.g. `1e+308`, `5e-324`, `1e-5`);
/// - trailing zeros in the fractional part are trimmed (`2.5`, `1e+17`);
/// - negative zero prints `-0`.
///
/// The digits are exact: the value `f * 2^k` is expanded into the exact
/// integer `f * 5^N` (N = `-k` for `k < 0`, `f << k` for `k >= 0`), the
/// full decimal expansion (up to 767 digits) is extracted by repeated
/// division by 10 into `dtoa_digits`, and the 17 significant digits are
/// rounded half-even against the remaining digits. 17 digits guarantee a
/// round trip through `decode_float` back to the same double.
///
/// Scratch: a 320-byte stack area holds the big integer, built by repeated
/// multiplication by 5 (or doubling for `k >= 0`); a 1024-byte stack area
/// holds the expansion digits, one byte each; a 40-byte stack area is the
/// output assembly area (the format never exceeds 24 characters). All of it
/// is per-call stack memory: the float path used to share the process-global
/// `.bss` `print_buf`/`dtoa_words`/`dtoa_digits`, so concurrent prints
/// corrupted each other's digits. The value and its CRLF leave in one write.
/// Nothing here depends on `rt_init`.
fn emit_print_float(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(1440);
    // Stack scratch, per call: [rbp-88 .. rbp-48) output area (40 bytes),
    // [rbp-408 .. rbp-88) dtoa words (320 bytes),
    // [rbp-1432 .. rbp-408) dtoa digits (1024 bytes).
    // Spills: [rbp-8] sign flag, [rbp-16] bits, [rbp-24] digit count,
    // [rbp-32] decimal exponent E, [rbp-40] N (digits shifted right by
    // N decimal places), [rbp-48] unused. Registers: r12 = words base,
    // r13 = digits base, r14 = big-int word count, r15 = output offset.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);

    // --- sign flag and magnitude ---
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.shr_r_imm8(Reg::Rcx, 63);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rcx);
    code.movabs(Reg::Rdx, 0x7FFF_FFFF_FFFF_FFFF);
    code.and_rr(Reg::Rax, Reg::Rdx);

    // --- non-finite values: NaN / Inf ---
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.shr_r_imm8(Reg::Rcx, 52);
    code.movabs(Reg::Rdx, 0x7FF);
    code.and_rr(Reg::Rcx, Reg::Rdx);
    let normal = code.label();
    let nan = code.label();
    let special = code.label();
    let special_write = code.label();
    code.cmp_r_imm32(Reg::Rcx, 0x7FF);
    code.jcc_label(0x85, normal); // jne: finite
    code.movabs(Reg::Rdx, 0xF_FFFF_FFFF_FFFF);
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.and_rr(Reg::Rcx, Reg::Rdx);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x85, nan); // jnz: NaN
    // Inf at [buf .. buf+3).
    code.lea_r_mem(Reg::R8, Reg::Rbp, -88);
    code.mov_mem_imm8(Reg::R8, 0, b'I');
    code.mov_mem_imm8(Reg::R8, 1, b'n');
    code.mov_mem_imm8(Reg::R8, 2, b'f');
    code.mov_r32_imm32(Reg::Rdx, 3);
    code.jmp_label(special);
    // NaN at [buf .. buf+3).
    code.bind_label(nan);
    code.lea_r_mem(Reg::R8, Reg::Rbp, -88);
    code.mov_mem_imm8(Reg::R8, 0, b'N');
    code.mov_mem_imm8(Reg::R8, 1, b'a');
    code.mov_mem_imm8(Reg::R8, 2, b'N');
    code.mov_r32_imm32(Reg::Rdx, 3);
    code.bind_label(special);
    // Prepend '-' when the sign is set (shift the three chars right).
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, special_write); // jz
    code.movzx_byte(Reg::Rax, Reg::R8, 2);
    code.mov_mem_r8(Reg::R8, 3, Reg::Rax);
    code.movzx_byte(Reg::Rax, Reg::R8, 1);
    code.mov_mem_r8(Reg::R8, 2, Reg::Rax);
    code.movzx_byte(Reg::Rax, Reg::R8, 0);
    code.mov_mem_r8(Reg::R8, 1, Reg::Rax);
    code.mov_mem_imm8(Reg::R8, 0, b'-');
    code.add_r_imm8(Reg::Rdx, 1);
    code.bind_label(special_write);
    // Rdx is the text length (3, or 4 with a sign). Append the CRLF after
    // the text and write once, like the finite path.
    let special_three = code.label();
    let special_crlf = code.label();
    code.cmp_r_imm32(Reg::Rdx, 3);
    code.jcc_label(0x84, special_three); // je
    code.mov_mem_imm8(Reg::R8, 4, b'\r');
    code.mov_mem_imm8(Reg::R8, 5, b'\n');
    code.jmp_label(special_crlf);
    code.bind_label(special_three);
    code.mov_mem_imm8(Reg::R8, 3, b'\r');
    code.mov_mem_imm8(Reg::R8, 4, b'\n');
    code.bind_label(special_crlf);
    code.add_r_imm8(Reg::Rdx, 2);
    code.mov_rr(Reg::Rcx, Reg::R8);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::WriteStdout));
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();

    // --- finite values ---
    // r15 = output offset into the stack output area (0, or 1 with '-' at [0]).
    code.bind_label(normal);
    let sign_done = code.label();
    code.xor_rr32(Reg::R15, Reg::R15);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, sign_done); // jz
    code.lea_r_mem(Reg::R8, Reg::Rbp, -88);
    code.mov_mem_imm8(Reg::R8, 0, b'-');
    code.mov_r32_imm32(Reg::R15, 1);
    code.bind_label(sign_done);

    // Decompose: f = frac | 2^52 (normal) or frac (subnormal);
    // k = exp_field - 1075 (normal) or -1074 (subnormal); value = f * 2^k.
    // The exponent field is recomputed here (the sign handling above
    // clobbered `rcx`, which held it after the NaN check).
    code.lea_r_mem(Reg::R12, Reg::Rbp, -408);
    code.lea_r_mem(Reg::R13, Reg::Rbp, -1432);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // bits
    code.shr_r_imm8(Reg::Rcx, 52);
    code.movabs(Reg::Rdx, 0x7FF);
    code.and_rr(Reg::Rcx, Reg::Rdx); // exp_field
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16); // bits
    code.movabs(Reg::Rdx, 0xF_FFFF_FFFF_FFFF);
    code.and_rr(Reg::Rax, Reg::Rdx); // frac
    code.movabs(Reg::Rdx, 1);
    code.shl_r_imm8(Reg::Rdx, 52); // 2^52
    let subnormal = code.label();
    let have_k = code.label();
    code.test_rr(Reg::Rcx, Reg::Rcx); // rcx = exp_field
    code.jcc_label(0x84, subnormal); // jz
    code.or_rr(Reg::Rax, Reg::Rdx); // f |= 2^52
    code.movabs(Reg::Rdx, 1075);
    code.sub_rr(Reg::Rcx, Reg::Rdx); // k = exp - 1075
    code.jmp_label(have_k);
    code.bind_label(subnormal);
    code.movabs(Reg::Rcx, (-1074i64) as u64); // k = -1074
    code.bind_label(have_k);
    // f in rax, k in rcx. A zero significand prints 0/-0 directly.
    let print_zero = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, print_zero); // jz
    code.mov_mem_r(Reg::R12, 0, Reg::Rax); // words[0] = f
    code.mov_r32_imm32(Reg::R14, 1); // len = 1
    // Build I: k < 0 → I = f * 5^N (N = -k, multiplier 5);
    // k >= 0 → I = f << k (multiplier 2, count = k); N = 0.
    let k_nonneg = code.label();
    let mul_outer = code.label();
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x89, k_nonneg); // jns
    code.neg_r(Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // N = -k
    code.mov_r32_imm32(Reg::Rsi, 5);
    code.mov_rr(Reg::Rdi, Reg::Rcx); // count
    code.jmp_label(mul_outer);
    code.bind_label(k_nonneg);
    code.mov_mem_imm32(Reg::Rbp, -40, 0); // N = 0
    code.mov_r32_imm32(Reg::Rsi, 2);
    code.mov_rr(Reg::Rdi, Reg::Rcx); // count = k
    // Multiply the big int (len words at r12) by rsi, rdi times.
    let mul_inner = code.label();
    let mul_grow = code.label();
    let mul_no_grow = code.label();
    let mul_done = code.label();
    code.bind_label(mul_outer);
    code.test_rr(Reg::Rdi, Reg::Rdi);
    code.jcc_label(0x84, mul_done); // jz
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // carry = 0
    code.mov_rr(Reg::R8, Reg::R12); // word pointer
    code.mov_rr(Reg::R9, Reg::R14); // words left
    code.bind_label(mul_inner);
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, mul_grow); // jz: pass done
    code.mov_r_mem(Reg::Rax, Reg::R8, 0);
    code.mul_r(Reg::Rsi); // rdx:rax = word * multiplier
    code.add_rr(Reg::Rax, Reg::Rcx); // + carry_in
    code.bytes(&[0x48, 0x83, 0xD2, 0x00]); // adc rdx, 0: fold the carry
    code.mov_mem_r(Reg::R8, 0, Reg::Rax);
    code.mov_rr(Reg::Rcx, Reg::Rdx); // carry_out
    code.add_r_imm8(Reg::R8, 8);
    code.dec_r(Reg::R9);
    code.jmp_label(mul_inner);
    code.bind_label(mul_grow);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, mul_no_grow); // jz: no new word
    code.mov_mem_r(Reg::R8, 0, Reg::Rcx); // append carry word
    code.add_r_imm8(Reg::R14, 1);
    code.bind_label(mul_no_grow);
    code.dec_r(Reg::Rdi);
    code.jmp_label(mul_outer);
    code.bind_label(mul_done);

    // --- exact decimal expansion ---
    // Repeatedly divide the big int by 10, storing one digit (the
    // remainder) per pass into digits at r11, until the number is zero.
    let digit_outer = code.label();
    let digit_inner = code.label();
    let digit_shrink = code.label();
    let digit_shrink_done = code.label();
    let digits_done = code.label();
    code.mov_rr(Reg::R11, Reg::R13); // digit write pointer
    code.bind_label(digit_outer);
    code.test_rr(Reg::R14, Reg::R14);
    code.jcc_label(0x84, digits_done); // jz: number is zero
    code.mov_rr(Reg::R8, Reg::R14);
    code.shl_r_imm8(Reg::R8, 3);
    code.add_rr(Reg::R8, Reg::R12);
    code.sub_r_imm32(Reg::R8, 8); // top word pointer
    code.xor_rr32(Reg::Rdx, Reg::Rdx); // carry = 0
    code.mov_r32_imm32(Reg::Rcx, 10);
    code.bind_label(digit_inner);
    code.mov_r_mem(Reg::Rax, Reg::R8, 0);
    code.div_r(Reg::Rcx); // rdx:rax / 10
    code.mov_mem_r(Reg::R8, 0, Reg::Rax);
    code.sub_r_imm32(Reg::R8, 8);
    code.cmp_rr(Reg::R8, Reg::R12);
    code.jcc_label(0x83, digit_inner); // jae: more words below
    code.mov_mem_r8(Reg::R11, 0, Reg::Rdx); // digits[D_total] = digit
    code.add_r_imm8(Reg::R11, 1);
    // Shrink len to the highest nonzero word (0 when the number is 0).
    code.mov_rr(Reg::R9, Reg::R14);
    code.bind_label(digit_shrink);
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, digit_shrink_done); // jz: all zero
    code.mov_rr(Reg::Rax, Reg::R9);
    code.shl_r_imm8(Reg::Rax, 3);
    code.add_rr(Reg::Rax, Reg::R12);
    code.sub_r_imm32(Reg::Rax, 8);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x85, digit_shrink_done); // jnz: top word nonzero
    code.dec_r(Reg::R9);
    code.jmp_label(digit_shrink);
    code.bind_label(digit_shrink_done);
    code.mov_rr(Reg::R14, Reg::R9);
    code.jmp_label(digit_outer);
    code.bind_label(digits_done);
    // D_total = r11 - r13; E = D_total - 1 - N.
    code.mov_rr(Reg::Rax, Reg::R11);
    code.sub_rr(Reg::Rax, Reg::R13);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.dec_r(Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40); // N
    code.sub_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // E

    // --- round the 17 significant digits (half-even) ---
    // Rounding digit index = D_total - 18 (absent below zero); sticky is
    // any nonzero digit below it; the tie checks the 17th digit's parity.
    let no_round = code.label();
    let round_up = code.label();
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.sub_r_imm32(Reg::Rax, 18);
    code.jcc_label(0x88, no_round); // js: D_total < 18
    code.mov_rr(Reg::R8, Reg::R13);
    code.add_rr(Reg::R8, Reg::Rax); // round digit pointer
    code.mov_rr(Reg::R9, Reg::R8);
    code.add_r_imm8(Reg::R9, 1); // 17th digit pointer
    let sticky_scan = code.label();
    let sticky_set = code.label();
    let sticky_done = code.label();
    code.xor_rr32(Reg::R10, Reg::R10); // sticky = 0
    code.mov_rr(Reg::Rax, Reg::R13); // scan pointer
    code.bind_label(sticky_scan);
    code.cmp_rr(Reg::Rax, Reg::R8);
    code.jcc_label(0x83, sticky_done); // jae: scanned everything
    code.cmp_mem_imm8(Reg::Rax, 0, 0);
    code.jcc_label(0x85, sticky_set); // jnz: nonzero below
    code.add_r_imm8(Reg::Rax, 1);
    code.jmp_label(sticky_scan);
    code.bind_label(sticky_set);
    code.mov_r32_imm32(Reg::R10, 1);
    code.bind_label(sticky_done);
    code.movzx_byte(Reg::Rax, Reg::R8, 0); // round digit
    code.cmp_r_imm8(Reg::Rax, 5);
    code.jcc_label(0x87, round_up); // ja
    code.jcc_label(0x82, no_round); // jb
    // == 5: round up iff sticky || the 17th digit is odd.
    code.test_rr(Reg::R10, Reg::R10);
    code.jcc_label(0x85, round_up);
    code.movzx_byte(Reg::Rax, Reg::R9, 0);
    code.test_r_imm32(Reg::Rax, 1);
    code.jcc_label(0x85, round_up); // jnz: odd
    code.jmp_label(no_round);
    // Increment the 17-digit significand (least significant first),
    // propagating the carry; leaving the top is an exponent bump.
    let inc_loop = code.label();
    let inc_no_carry = code.label();
    let inc_done = code.label();
    let overflow = code.label();
    code.bind_label(round_up);
    code.mov_rr(Reg::Rax, Reg::R9); // start at the 17th digit
    code.mov_r32_imm32(Reg::Rdx, 1); // carry
    code.bind_label(inc_loop);
    code.movzx_byte(Reg::Rcx, Reg::Rax, 0);
    code.add_rr(Reg::Rcx, Reg::Rdx); // sum
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.cmp_r_imm8(Reg::Rcx, 10);
    code.jcc_label(0x82, inc_no_carry); // jb: no carry
    code.mov_r32_imm32(Reg::Rdx, 1);
    code.sub_r_imm32(Reg::Rcx, 10);
    code.bind_label(inc_no_carry);
    code.mov_mem_r8(Reg::Rax, 0, Reg::Rcx);
    code.mov_rr(Reg::Rsi, Reg::R13);
    code.add_rr(Reg::Rsi, Reg::R11);
    code.sub_rr(Reg::Rsi, Reg::R13); // top ptr = r13 + D_total - 1
    code.dec_r(Reg::Rsi);
    code.cmp_rr(Reg::Rax, Reg::Rsi);
    code.jcc_label(0x83, inc_done); // jae: top processed
    code.add_r_imm8(Reg::Rax, 1);
    code.jmp_label(inc_loop);
    code.bind_label(inc_done);
    code.test_rr(Reg::Rdx, Reg::Rdx);
    code.jcc_label(0x84, no_round); // jz: carried inside
    // Carried past the top: the value is now exactly 10^(E+1); the
    // rounded digits are all zero, so write 10^E directly.
    code.bind_label(overflow);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax);
    let write_pow10 = code.label();
    code.jmp_label(write_pow10);

    // --- formatting ---
    // The output is assembled at [rbp-88 + out ..]; r9 is the write
    // pointer, r15 the offset, r13 the digits, D_total/E/N in spills.
    let format_dispatch = code.label();
    let scientific = code.label();
    let fixed_neg = code.label();
    code.bind_label(no_round);
    code.bind_label(format_dispatch);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.cmp_r_imm32(Reg::Rax, (-4i32) as u32);
    code.jcc_label(0x8C, scientific); // jl: E < -4
    code.cmp_r_imm32(Reg::Rax, 17);
    code.jcc_label(0x8D, scientific); // jge: E >= 17
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x88, fixed_neg); // js: -4 <= E < 0
    // Fixed notation, E >= 0: integer digits then a trimmed fraction.
    code.lea_r_mem(Reg::R9, Reg::Rbp, -88);
    code.add_rr(Reg::R9, Reg::R15);
    code.mov_rr(Reg::R8, Reg::R13);
    code.add_rr(Reg::R8, Reg::R11);
    code.sub_rr(Reg::R8, Reg::R13); // digits top ptr
    code.dec_r(Reg::R8);
    let int_loop = code.label();
    let finish = code.label();
    code.mov_rr(Reg::R10, Reg::Rax); // count = E + 1
    code.add_r_imm8(Reg::R10, 1);
    code.bind_label(int_loop);
    code.movzx_byte(Reg::Rax, Reg::R8, 0);
    code.add_r_imm8(Reg::Rax, b'0');
    code.mov_mem_r8(Reg::R9, 0, Reg::Rax);
    code.add_r_imm8(Reg::R9, 1);
    code.dec_r(Reg::R8);
    code.dec_r(Reg::R10);
    code.jcc_label(0x85, int_loop); // jnz
    // Fraction: digits at indices N-1 down to N+E-16, trailing zeros
    // trimmed; absent when the range is empty or all zero.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40); // N
    code.mov_rr(Reg::Rax, Reg::R13);
    code.add_rr(Reg::Rax, Reg::Rcx); // digits + N
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.dec_r(Reg::Rcx); // high ptr
    code.mov_rr(Reg::Rdx, Reg::R11);
    code.sub_r_imm32(Reg::Rdx, 17); // low ptr = r13 + D_total - 17
    let frac_low_ok = code.label();
    code.cmp_rr(Reg::Rdx, Reg::R13);
    code.jcc_label(0x83, frac_low_ok);
    code.mov_rr(Reg::Rdx, Reg::R13);
    code.bind_label(frac_low_ok);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x82, finish); // jb: empty fraction
    // Trim trailing zeros: digits are stored least-significant first, so
    // the last digit to write is the LOWEST nonzero, found by scanning
    // from the low bound upward.
    let frac_trim = code.label();
    let frac_found = code.label();
    code.mov_rr(Reg::R8, Reg::Rdx); // scan from the low bound up
    code.bind_label(frac_trim);
    code.cmp_mem8_imm8(Reg::R8, 0, 0);
    code.jcc_label(0x85, frac_found); // jnz: lowest nonzero
    code.add_r_imm8(Reg::R8, 1);
    code.cmp_rr(Reg::R8, Reg::Rcx);
    code.jcc_label(0x86, frac_trim); // jbe: keep scanning (incl. high bound)
    code.jmp_label(finish); // all zero: no fraction
    code.bind_label(frac_found);
    code.mov_rr(Reg::R11, Reg::R8); // stop ptr
    code.mov_rr(Reg::R8, Reg::Rcx); // restart at high
    code.mov_mem_imm8(Reg::R9, 0, b'.');
    code.add_r_imm8(Reg::R9, 1);
    let frac_write = code.label();
    code.bind_label(frac_write);
    code.movzx_byte(Reg::Rax, Reg::R8, 0);
    code.add_r_imm8(Reg::Rax, b'0');
    code.mov_mem_r8(Reg::R9, 0, Reg::Rax);
    code.add_r_imm8(Reg::R9, 1);
    code.cmp_rr(Reg::R8, Reg::R11);
    code.jcc_label(0x86, finish); // jbe: stop reached
    code.dec_r(Reg::R8);
    code.jmp_label(frac_write);
    // Fixed notation, -4 <= E < 0: 0.00…digits.
    code.bind_label(fixed_neg);
    code.lea_r_mem(Reg::R9, Reg::Rbp, -88);
    code.add_rr(Reg::R9, Reg::R15);
    code.mov_mem_imm8(Reg::R9, 0, b'0');
    code.add_r_imm8(Reg::R9, 1);
    code.mov_mem_imm8(Reg::R9, 0, b'.');
    code.add_r_imm8(Reg::R9, 1);
    code.neg_r(Reg::Rax); // zeros count = -E - 1
    code.dec_r(Reg::Rax);
    let fneg_zero_loop = code.label();
    let fneg_digits = code.label();
    code.bind_label(fneg_zero_loop);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, fneg_digits); // jz
    code.mov_mem_imm8(Reg::R9, 0, b'0');
    code.add_r_imm8(Reg::R9, 1);
    code.dec_r(Reg::Rax);
    code.jmp_label(fneg_zero_loop);
    code.bind_label(fneg_digits);
    code.mov_rr(Reg::R8, Reg::R13);
    code.add_rr(Reg::R8, Reg::R11);
    code.sub_rr(Reg::R8, Reg::R13);
    code.dec_r(Reg::R8); // high ptr
    code.mov_rr(Reg::Rcx, Reg::R13);
    code.add_rr(Reg::Rcx, Reg::R11);
    code.sub_rr(Reg::Rcx, Reg::R13);
    code.sub_r_imm32(Reg::Rcx, 17);
    let fneg_low_ok = code.label();
    code.cmp_rr(Reg::Rcx, Reg::R13);
    code.jcc_label(0x83, fneg_low_ok);
    code.mov_rr(Reg::Rcx, Reg::R13);
    code.bind_label(fneg_low_ok);
    // Trim trailing zeros: scan from the low bound up for the lowest
    // nonzero digit, then write from the high bound down to it.
    code.mov_rr(Reg::R10, Reg::Rcx); // scan from the low bound up
    let fneg_trim = code.label();
    let fneg_found = code.label();
    code.bind_label(fneg_trim);
    code.cmp_mem8_imm8(Reg::R10, 0, 0);
    code.jcc_label(0x85, fneg_found); // jnz: lowest nonzero
    code.add_r_imm8(Reg::R10, 1);
    code.cmp_rr(Reg::R10, Reg::R8);
    code.jcc_label(0x86, fneg_trim); // jbe: keep scanning (incl. high bound)
    code.jmp_label(finish); // all zero (unreachable for f != 0)
    code.bind_label(fneg_found);
    code.mov_rr(Reg::R11, Reg::R10);
    let fneg_write = code.label();
    code.bind_label(fneg_write);
    code.movzx_byte(Reg::Rax, Reg::R8, 0);
    code.add_r_imm8(Reg::Rax, b'0');
    code.mov_mem_r8(Reg::R9, 0, Reg::Rax);
    code.add_r_imm8(Reg::R9, 1);
    code.cmp_rr(Reg::R8, Reg::R11);
    code.jcc_label(0x86, finish);
    code.dec_r(Reg::R8);
    code.jmp_label(fneg_write);
    // Scientific: d[.dddd]e±XX.
    code.bind_label(scientific);
    code.lea_r_mem(Reg::R9, Reg::Rbp, -88);
    code.add_rr(Reg::R9, Reg::R15);
    code.mov_rr(Reg::R8, Reg::R13);
    code.add_rr(Reg::R8, Reg::R11);
    code.sub_rr(Reg::R8, Reg::R13);
    code.dec_r(Reg::R8); // leading digit ptr
    code.movzx_byte(Reg::Rax, Reg::R8, 0);
    code.add_r_imm8(Reg::Rax, b'0');
    code.mov_mem_r8(Reg::R9, 0, Reg::Rax);
    code.add_r_imm8(Reg::R9, 1);
    code.dec_r(Reg::R8);
    code.mov_rr(Reg::Rcx, Reg::R13);
    code.add_rr(Reg::Rcx, Reg::R11);
    code.sub_rr(Reg::Rcx, Reg::R13);
    code.sub_r_imm32(Reg::Rcx, 17);
    let sci_low_ok = code.label();
    code.cmp_rr(Reg::Rcx, Reg::R13);
    code.jcc_label(0x83, sci_low_ok);
    code.mov_rr(Reg::Rcx, Reg::R13);
    code.bind_label(sci_low_ok);
    // Trim trailing zeros: scan from the low bound up for the lowest
    // nonzero digit, then write from the fraction top down to it.
    code.mov_rr(Reg::R10, Reg::Rcx); // scan from the low bound up
    let sci_trim = code.label();
    let sci_found = code.label();
    let sci_exp = code.label();
    code.bind_label(sci_trim);
    code.cmp_mem8_imm8(Reg::R10, 0, 0);
    code.jcc_label(0x85, sci_found);
    code.add_r_imm8(Reg::R10, 1);
    code.cmp_rr(Reg::R10, Reg::R8);
    code.jcc_label(0x86, sci_trim); // jbe: keep scanning (incl. high bound)
    code.jmp_label(sci_exp); // all zero: no fraction
    code.bind_label(sci_found);
    code.mov_rr(Reg::R11, Reg::R10); // stop ptr (r8 is still the fraction top)
    code.mov_mem_imm8(Reg::R9, 0, b'.');
    code.add_r_imm8(Reg::R9, 1);
    let sci_write = code.label();
    code.bind_label(sci_write);
    code.movzx_byte(Reg::Rax, Reg::R8, 0);
    code.add_r_imm8(Reg::Rax, b'0');
    code.mov_mem_r8(Reg::R9, 0, Reg::Rax);
    code.add_r_imm8(Reg::R9, 1);
    code.cmp_rr(Reg::R8, Reg::R11);
    code.jcc_label(0x86, sci_exp);
    code.dec_r(Reg::R8);
    code.jmp_label(sci_write);
    // Exponent: 'e' + sign + unpadded digits of |E|.
    let sci_pos = code.label();
    let sci_exp_digits = code.label();
    let sci_no_h = code.label();
    let sci_ones = code.label();
    let sci_tens_written = code.label();
    code.bind_label(sci_exp);
    code.mov_mem_imm8(Reg::R9, 0, b'e');
    code.add_r_imm8(Reg::R9, 1);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x89, sci_pos); // jns: positive — write '+'
    code.mov_mem_imm8(Reg::R9, 0, b'-');
    code.add_r_imm8(Reg::R9, 1);
    code.neg_r(Reg::Rax);
    code.jmp_label(sci_exp_digits);
    code.bind_label(sci_pos);
    code.mov_mem_imm8(Reg::R9, 0, b'+');
    code.add_r_imm8(Reg::R9, 1);
    code.bind_label(sci_exp_digits);
    code.mov_r32_imm32(Reg::Rcx, 100);
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.div_r(Reg::Rcx); // rax = E/100, rdx = E%100
    code.mov_rr(Reg::R10, Reg::Rax); // hundreds
    code.mov_rr(Reg::R11, Reg::Rdx); // remainder
    code.test_rr(Reg::R10, Reg::R10);
    code.jcc_label(0x84, sci_no_h);
    code.add_r_imm8(Reg::R10, b'0');
    code.mov_mem_r8(Reg::R9, 0, Reg::R10);
    code.add_r_imm8(Reg::R9, 1);
    code.bind_label(sci_no_h);
    code.mov_rr(Reg::Rax, Reg::R11);
    code.mov_r32_imm32(Reg::Rcx, 10);
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.div_r(Reg::Rcx); // rax = tens, rdx = ones
    code.mov_rr(Reg::R11, Reg::Rdx);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, sci_tens_written);
    code.test_rr(Reg::R10, Reg::R10); // hmm — r10 = hundreds (nonzero iff written)
    code.jcc_label(0x84, sci_ones); // jz: no hundreds written
    code.mov_mem_imm8(Reg::R9, 0, b'0');
    code.add_r_imm8(Reg::R9, 1);
    code.jmp_label(sci_ones);
    code.bind_label(sci_tens_written);
    code.add_r_imm8(Reg::Rax, b'0');
    code.mov_mem_r8(Reg::R9, 0, Reg::Rax);
    code.add_r_imm8(Reg::R9, 1);
    code.bind_label(sci_ones);
    code.mov_rr(Reg::Rax, Reg::R11);
    code.add_r_imm8(Reg::Rax, b'0');
    code.mov_mem_r8(Reg::R9, 0, Reg::Rax);
    code.add_r_imm8(Reg::R9, 1);
    code.jmp_label(finish);
    // The value is exactly 10^E (a rounding overflow): 1 + zeros.
    code.bind_label(write_pow10);
    code.lea_r_mem(Reg::R9, Reg::Rbp, -88);
    code.add_rr(Reg::R9, Reg::R15);
    code.mov_mem_imm8(Reg::R9, 0, b'1');
    code.add_r_imm8(Reg::R9, 1);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    let pow_sci = code.label();
    let pow_neg = code.label();
    code.cmp_r_imm32(Reg::Rax, 17);
    code.jcc_label(0x8D, pow_sci); // jge
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x88, pow_neg); // js
    let pow_zero_loop = code.label();
    code.bind_label(pow_zero_loop);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, finish); // jz
    code.mov_mem_imm8(Reg::R9, 0, b'0');
    code.add_r_imm8(Reg::R9, 1);
    code.dec_r(Reg::Rax);
    code.jmp_label(pow_zero_loop);
    code.bind_label(pow_neg);
    code.mov_mem_imm8(Reg::R9, 0, b'0');
    code.add_r_imm8(Reg::R9, 1);
    code.mov_mem_imm8(Reg::R9, 0, b'.');
    code.add_r_imm8(Reg::R9, 1);
    code.neg_r(Reg::Rax);
    code.dec_r(Reg::Rax);
    let pow_neg_zero_loop = code.label();
    let pow_neg_one = code.label();
    code.bind_label(pow_neg_zero_loop);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, pow_neg_one);
    code.mov_mem_imm8(Reg::R9, 0, b'0');
    code.add_r_imm8(Reg::R9, 1);
    code.dec_r(Reg::Rax);
    code.jmp_label(pow_neg_zero_loop);
    code.bind_label(pow_neg_one);
    code.mov_mem_imm8(Reg::R9, 0, b'1');
    code.add_r_imm8(Reg::R9, 1);
    code.jmp_label(finish);
    code.bind_label(pow_sci);
    code.mov_mem_imm8(Reg::R9, 0, b'e');
    code.add_r_imm8(Reg::R9, 1);
    code.mov_mem_imm8(Reg::R9, 0, b'+');
    code.add_r_imm8(Reg::R9, 1);
    code.jmp_label(sci_exp_digits); // E' >= 17: |E'| is 2-3 digits

    // --- append the CRLF and write the assembled output in one call ---
    code.bind_label(finish);
    code.mov_mem_imm8(Reg::R9, 0, b'\r');
    code.mov_mem_imm8(Reg::R9, 1, b'\n');
    code.add_r_imm8(Reg::R9, 2);
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.mov_rr(Reg::Rdx, Reg::R9);
    code.sub_rr(Reg::Rdx, Reg::Rcx);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::WriteStdout));
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();

    // Zero value (including -0.0): "0" at the output offset.
    code.bind_label(print_zero);
    code.lea_r_mem(Reg::R9, Reg::Rbp, -88);
    code.add_rr(Reg::R9, Reg::R15);
    code.mov_mem_imm8(Reg::R9, 0, b'0');
    code.add_r_imm8(Reg::R9, 1);
    code.jmp_label(finish);
}

/// `rt_exit(code)` (code at `[rbp + 16]`): the leak-checked process exit.
/// Scans the liveness table; a live allocation is a leak (`E-R06`). Then
/// terminates the process with `code` through the kernel.
///
/// The exit is `TerminateProcess(GetCurrentProcess(), code)` rather than a
/// return from the entry point. Returning would let the loader run every
/// foreign DLL's `DLL_PROCESS_DETACH` handler, and Windows' certificate-chain
/// engine (crypt32) deadlocks in its detach handler once any chain has been
/// built — measured, and triggered by `CertGetCertificateChain` alone, so no
/// caller can avoid it (see SESSION_117_WINDOWS_TLS.md, defect 10). MINK's own cleanup
/// is already complete by this point: the leak scan above is the last thing it
/// owes the process. The current-process pseudo handle is -1, so no
/// `GetCurrentProcess` call is needed. Also invoked by the entry stub with
/// `main`'s result.
fn emit_exit(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // requested code

    // The exit-time leak scan is not tied to one user operation, so its
    // `E-R06` fail path must not report the last instrumented site's
    // location. Clear the fail-location cell before scanning (R06).
    code.mov_rip_imm32(PatchKind::Bss(FAIL_LOC), 0);

    let scan = code.label();
    let done = code.label();
    let heap_ok = code.label();
    let leak = code.label();
    code.lea_r_rip(Reg::Rax, PatchKind::Bss(BSS.table as u32));
    code.lea_r_mem(Reg::Rdx, Reg::Rax, TABLE_BYTES);
    code.bind_label(scan);
    code.cmp_rr(Reg::Rax, Reg::Rdx);
    code.jcc_label(0x83, heap_ok); // jae
    code.cmp_mem_imm8(Reg::Rax, 16, 0);
    code.jcc_label(0x85, leak); // jne
    code.add_r_imm8(Reg::Rax, 24);
    code.jmp_label(scan);

    // A callback slot still claimed at exit is a leak too (E-R06), like an allocation that was never freed.
    code.bind_label(heap_ok);
    code.lea_r_rip(Reg::R8, PatchKind::Bss(CALLBACK_TABLE));
    code.lea_r_mem(Reg::R9, Reg::R8, (CALLBACK_SLOTS * CALLBACK_STRIDE) as i32);
    let cb_scan = code.label();
    code.bind_label(cb_scan);
    code.cmp_rr(Reg::R8, Reg::R9);
    code.jcc_label(0x83, done); // jae: every slot was free
    code.mov_r_mem(Reg::Rax, Reg::R8, 0);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, leak); // jnz: a slot is still in use
    code.add_r_imm8(Reg::R8, CALLBACK_STRIDE as u8);
    code.jmp_label(cb_scan);

    code.bind_label(leak);
    fail(code, 6); // E-R06

    code.bind_label(done);
    code.mov_rr(Reg::Rdx, Reg::Rcx); // exit code
    code.movabs(Reg::Rcx, 0xFFFF_FFFF_FFFF_FFFFu64); // (HANDLE) -1 = current process
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(IAT_TERMINATE_PROCESS));
    code.add_rsp(32);
    // TerminateProcess does not return for the current process; this is the
    // belt-and-braces path if it ever does.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_rip(Reg::Rsp, PatchKind::Bss(BSS.entry_rsp as u32));
    code.u8(0xC3); // ret
}

/// `rt_fail(rcx = error number)`: writes the structured diagnostic to
/// stderr and terminates with exit code `100 + number`. Never returns.
///
/// When the fail-location cell (R06) holds a valid location-table id, a
/// second line naming the source file and line is appended. Every table
/// read is bounds-checked against the embedded region, so malformed or
/// truncated metadata degrades to the location-less message, and when no
/// location applies (a leak at exit, an error not tied to a user
/// operation) the location line is omitted entirely.
///
/// Stack slots (relative to `rbp`): -8 error number, -16 location id,
/// -24 region base, -32 region length, -40 count, -48 blob offset,
/// -56 suffix offset, -64 suffix length. All scratch values live in these
/// slots, so no value survives across the stderr-write calls in registers
/// (the write thunk clobbers every scratch register).
fn emit_fail(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(72); // frame (see slot map); keeps rsp ≡ 8 (mod 16) at calls
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rcx);

    // Index the message table: entry = (number - 1) * 16.
    code.dec_r(Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    code.shl_r_imm8(Reg::Rax, 4);
    code.lea_r_rip(Reg::Rcx, PatchKind::Label(offsets.msg_table_label));
    code.mov_rr(Reg::Rdx, Reg::Rcx);
    code.add_rr(Reg::Rdx, Reg::Rax); // entry
    code.mov_r_mem(Reg::Rax, Reg::Rdx, 0); // offset
    code.mov_r_mem(Reg::Rdx, Reg::Rdx, 8); // length
    code.lea_r_rip(Reg::Rcx, PatchKind::Label(offsets.msg_blob_label));
    code.add_rr(Reg::Rcx, Reg::Rax); // buffer
    code.call_patch(PatchKind::RuntimeService(RuntimeService::WriteStderr));

    // --- Source-location suffix (R06) --------------------------------
    // `fail_loc` holds a 1-based id written by the failing generated
    // site (or 0 when no location applies: a leak at exit, an error not
    // tied to a user operation). All reads are bounded by the region
    // [loc_region, loc_region_end).
    let no_loc = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(FAIL_LOC));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, no_loc); // jz — no location recorded
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);

    // Region base and length. The length is derived from code labels
    // (not from the embedded header), so it is the authoritative bound
    // every later read is checked against.
    code.lea_r_rip(Reg::Rcx, PatchKind::Label(offsets.loc_region));
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx);
    code.lea_r_rip(Reg::Rax, PatchKind::Label(offsets.loc_region_end));
    code.sub_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax);

    // The header occupies 32 bytes; a shorter region cannot hold the
    // four header fields, so nothing below is read unless the whole
    // header fits.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.cmp_r_imm32(Reg::Rax, 32);
    code.jcc_label(0x82, no_loc); // jb

    // Magic and version guards.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.mov_r_mem(Reg::Rax, Reg::Rcx, 0);
    code.movabs(Reg::Rdx, super::x86_64::LOC_MAGIC);
    code.cmp_rr(Reg::Rax, Reg::Rdx);
    code.jcc_label(0x85, no_loc); // jne
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.mov_r_mem(Reg::Rax, Reg::Rcx, 8);
    code.movabs(Reg::Rdx, super::x86_64::LOC_VERSION);
    code.cmp_rr(Reg::Rax, Reg::Rdx);
    code.jcc_label(0x85, no_loc); // jne

    // Count and blob offset.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.mov_r_mem(Reg::Rax, Reg::Rcx, 16);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rcx, 24);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax);

    // Region-shape guards: entries end (32 + 16 * count) must not pass
    // blob_off, and blob_off must not pass the region end.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.shl_r_imm8(Reg::Rax, 4);
    code.add_r_imm8(Reg::Rax, 32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rax); // blob_off vs entries end
    code.jcc_label(0x82, no_loc); // jb
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.cmp_rr(Reg::Rcx, Reg::Rax); // blob_off vs region length
    code.jcc_label(0x87, no_loc); // ja

    // id - 1 must be below count.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.dec_r(Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.cmp_rr(Reg::Rax, Reg::Rcx);
    code.jcc_label(0x83, no_loc); // jae

    // The entry's 16 bytes must fit inside the region before the entry
    // is read. The count check alone is not authoritative (a corrupted
    // count can be arbitrarily large), so the entry offset is bounded by
    // the code-derived region length instead.
    code.shl_r_imm8(Reg::Rax, 4);
    code.add_r_imm8(Reg::Rax, 48); // entry offset + entry width
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.cmp_rr(Reg::Rax, Reg::Rcx);
    code.jcc_label(0x87, no_loc); // ja

    // Entry address = base + 32 + (id - 1) * 16: read offset and length.
    code.sub_r_imm32(Reg::Rax, 16); // back to the entry offset
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.add_rr(Reg::Rcx, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rax); // suffix offset
    code.mov_r_mem(Reg::Rax, Reg::Rcx, 8);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // suffix length

    // off + len must fit within the blob region (region length - blob_off).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -56);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -64);
    code.add_rr(Reg::Rax, Reg::Rcx); // off + len
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.sub_rr(Reg::Rcx, Reg::Rdx); // blob region length
    code.cmp_rr(Reg::Rax, Reg::Rcx);
    code.jcc_label(0x87, no_loc); // ja

    // Write buffer = base + blob_off + off; length = len.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    code.add_rr(Reg::Rcx, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -56);
    code.add_rr(Reg::Rcx, Reg::Rax);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::WriteStderr));

    code.bind_label(no_loc);
    // Terminate through the kernel with 100 + the error number, for the same
    // reason `emit_exit` does: a return from the entry point would run foreign
    // DLL detach handlers, and crypt32's deadlocks once a chain has been built.
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8); // error number
    code.add_r_imm8(Reg::Rdx, 100);
    code.movabs(Reg::Rcx, 0xFFFF_FFFF_FFFF_FFFFu64); // current process
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(IAT_TERMINATE_PROCESS));
    code.add_rsp(32);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.add_r_imm8(Reg::Rax, 100);
    code.mov_r_rip(Reg::Rsp, PatchKind::Bss(BSS.entry_rsp as u32));
    code.u8(0xC3); // ret
}

/// The stdout/stderr write thunk: `write(rcx = buffer, rdx = length)`.
/// Fetches (and caches) the standard handle through `GetStdHandle`, then
/// writes through `WriteFile`. A missing console silently skips the write
/// — the process exit code remains authoritative.
fn emit_write(code: &mut Code, stdout: bool) {
    let handle_const: u32 = if stdout { 0xFFFF_FFF5 } else { 0xFFFF_FFF4 }; // -11 / -12
    let cache = if stdout {
        BSS.stdout_handle
    } else {
        BSS.stderr_handle
    };
    prologue(code);
    // Spills: [rbp-8] = buffer, [rbp-16] = length, [rbp-24] = redirect owner.
    code.sub_rsp(32);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rdx);

    // When `write_redirect` is set (only during `rt_str_from_float`, and
    // only for the arming thread), append into the `float_sink` BSS buffer
    // instead of the console:
    // [float_sink+0..8] = byte count, [float_sink+8..80] = data. This
    // lets `rt_str_from_float` reuse the exact `rt_print_float` dtoa
    // pipeline without duplicating it.
    let normal = code.label();
    let done = code.label();
    let redirect_store = code.label();
    let redirect_ok = code.label();
    let redirect_loop = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(WRITE_REDIRECT));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, normal); // jz — no redirect
    // The sink belongs to the thread that armed it: WRITE_REDIRECT holds
    // that thread's id. A print from any other thread must reach stdout,
    // not the formatter's sink (Session 143).
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // owner id
    code.sub_rsp(32);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::ThreadId));
    code.add_rsp(32);
    code.cmp_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.jcc_label(0x85, normal); // jne — another thread
    code.lea_r_rip(Reg::Rax, PatchKind::Bss(FLOAT_SINK));
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // count
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // length
    code.test_rr(Reg::Rdx, Reg::Rdx);
    code.jcc_label(0x84, redirect_store); // jz — nothing to append
    code.mov_rr(Reg::R8, Reg::Rcx);
    code.add_rr(Reg::R8, Reg::Rdx); // count + length
    code.cmp_r_imm32(Reg::R8, 72);
    code.jcc_label(0x86, redirect_ok); // jbe
    code.mov_r32_imm32(Reg::R8, 72); // clamp the final count
    code.mov_r32_imm32(Reg::Rdx, 72); // clamp the copy length
    code.sub_rr(Reg::Rdx, Reg::Rcx);
    code.bind_label(redirect_ok);
    // Copy `length` bytes from the source buffer into float_sink+8+count.
    code.lea_r_rip(Reg::R9, PatchKind::Bss(FLOAT_SINK));
    code.add_r_imm8(Reg::R9, 8);
    code.add_rr(Reg::R9, Reg::Rcx); // dest cursor
    code.mov_r_mem(Reg::R10, Reg::Rbp, -8); // source buffer
    code.bind_label(redirect_loop);
    code.test_rr(Reg::Rdx, Reg::Rdx);
    code.jcc_label(0x84, redirect_store); // jz
    code.movzx_byte(Reg::R11, Reg::R10, 0);
    code.mov_mem_r8(Reg::R9, 0, Reg::R11);
    code.add_r_imm8(Reg::R9, 1);
    code.add_r_imm8(Reg::R10, 1);
    code.sub_r_imm32(Reg::Rdx, 1);
    code.jmp_label(redirect_loop);
    code.bind_label(redirect_store);
    code.mov_mem_r(Reg::Rax, 0, Reg::R8); // store the new count
    code.jmp_label(done);
    code.bind_label(normal);

    let have = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(cache as u32));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, have); // jnz
    code.sub_rsp(32); // shadow space for GetStdHandle
    code.mov_r32_imm32(Reg::Rcx, handle_const);
    code.call_rip(PatchKind::Iat(0)); // GetStdHandle
    code.add_rsp(32);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(cache as u32));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, done); // jz
    code.cmp_r_imm8(Reg::Rax, 0xFF); // -1: INVALID_HANDLE_VALUE
    code.jcc_label(0x84, done); // je

    code.bind_label(have);
    code.mov_rr(Reg::Rcx, Reg::Rax); // handle
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8); // buffer
    code.mov_r32_mem(Reg::R8, Reg::Rbp, -16); // length (DWORD)
    code.lea_r_rip(Reg::R9, PatchKind::Bss(BSS.bytes_written as u32));
    code.sub_rsp(48); // 32 shadow + 8 (5th arg) + 8 padding; rsp stays 16-aligned
    code.mov_mem_imm32(Reg::Rsp, 32, 0); // lpOverlapped = NULL
    code.call_rip(PatchKind::Iat(1)); // WriteFile
    code.add_rsp(48);

    code.bind_label(done);
    code.leave_ret();
}

// ---------------------------------------------------------------------------
// Collection machinery (Session 101, Wave B)
// ---------------------------------------------------------------------------
//
// Every Vec/Map/Set buffer embeds the id of a collection descriptor in
// its header. The descriptor entry (16 bytes in the image's data region)
// carries the element size, a tag describing what the element owns, and
// the hashing/equality kind used when the element type is a Map key or
// Set element:
//
//   [0..4]  elem_size   [4] tag   [5] hash   [8..12] ref   [12..16] ref2
//
// Tags: 0 plain, 1 str, 2 vec, 3 map, 4 set, 5 struct, 6 enum, 7 array.
// Hashes: 0 none, 1 word, 2 str-bytes.

use crate::backend::descriptors::{
    HASH_STR, TAG_ARRAY, TAG_ENUM, TAG_MAP, TAG_SET, TAG_STR, TAG_STRUCT, TAG_VEC,
};

const DESC_ELEM_SIZE: i32 = 0;
const DESC_TAG: i32 = 4;
const DESC_HASH: i32 = 5;
const DESC_REF: i32 = 8;
const DESC_REF2: i32 = 12;

/// Bytes of a Vec buffer header: [capacity][length][elem_desc].
const VEC_HEADER: i32 = 24;
/// Bytes of a Map table header: [capacity][length][dead][key_desc][value_desc].
const MAP_HEADER: i32 = 40;
/// Bytes of a Set table header: [capacity][length][dead][elem_desc].
const SET_HEADER: i32 = 32;
/// Bytes of one bucket's occupancy word (before the key/element).
const BUCKET_HEADER: i32 = 8;

/// Acquires the runtime-wide spin lock (BSS `rt_lock`).
///
/// Clobbers only `rax`: the exchange is RIP-relative (no scratch base
/// register) and the test is register-only. Callers must invoke this
/// right after their frame is set up, before `rax` holds a live value.
/// The lock is non-recursive; the allocator, `rt_free` and the raw
/// memory accessors never nest, so a plain test-and-set is sufficient.
/// `xchg` with a memory operand is implicitly locked, so the pair
/// acquire/release is atomic on x86-64.
fn rt_lock_acquire(code: &mut Code) {
    // While the program has only ever had one thread of its own code, nothing can contend for the lock, and the atomic
    // exchange is the largest cost of a memory access. `THREADED` is set before the first thread, task or callback exists.
    let spin = code.label();
    let locked = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(THREADED));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, locked); // jnz: more than one thread may run, take the lock
    let skip = code.label();
    code.jmp_label(skip);
    code.bind_label(locked);
    code.bind_label(spin);
    code.movabs(Reg::Rax, 1);
    code.xchg_rip_r(Reg::Rax, PatchKind::Bss(BSS.rt_lock as u32));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, spin); // jnz — another thread holds it, retry
    code.bind_label(skip);
}

/// Releases the runtime-wide spin lock. Clobbers nothing: the store is a
/// RIP-relative immediate, so a caller's live `rax` (its result) survives.
fn rt_lock_release(code: &mut Code) {
    code.mov_rip_imm32(PatchKind::Bss(BSS.rt_lock as u32), 0);
}

/// Pushes `args` rightmost-first with the alignment pad, calls `service`,
/// and cleans up. The caller must leave `rsp` 16-byte aligned. Clobbers
/// nothing beyond the pushed registers' values (caller-saved anyway).
fn call_service(code: &mut Code, service: RuntimeService, args: &[Reg]) {
    let pad = args.len() % 2;
    if pad == 1 {
        code.sub_rsp(8);
    }
    for arg in args.iter().rev() {
        code.sub_rsp(8);
        code.mov_mem_r(Reg::Rsp, 0, *arg);
    }
    code.call_patch(PatchKind::RuntimeService(service));
    code.add_rsp((8 * (args.len() + pad)) as i32);
}

/// `out = desc_table_base + id * 16` (the descriptor entry for `id`).
/// Session 101 fix: `out = id * 16` is computed BEFORE the table base is
/// loaded, so the common `out == id` call form keeps the id intact (the
/// previous order destroyed the id whenever the caller passed the same
/// register twice, producing a garbage entry pointer and a segfault in
/// every collection constructor). Clobbers `r11` only.
fn desc_entry_addr(code: &mut Code, out: Reg, id: Reg, offsets: &RuntimeOffsets) {
    code.mov_rr(out, id);
    code.shl_r_imm8(out, 4);
    code.lea_r_rip(Reg::R11, PatchKind::Label(offsets.desc_table_label));
    code.add_rr(out, Reg::R11);
}

/// Copies `size` bytes (a register, a multiple of 8) from `src_addr` to
/// `dst_addr` in 8-byte chunks. Session 101 fix: the scratch registers are
/// `r9`/`r10`/`r11` and `rax` is never touched, so callers may pass
/// `src`/`dst`/`size` in any of `rax`, `rcx`, `rdx`, `r8`, or `r10`
/// (Session 57 callers passed `size` in `r8`; clobbering it mid-loop
/// corrupted the copy bound for element values >= 8).
fn emit_memcpy_words(code: &mut Code, src: Reg, dst: Reg, size: Reg) {
    let top = code.label();
    let exit = code.label();
    code.mov_r32_imm32(Reg::R9, 0); // k = 0
    code.bind_label(top);
    code.cmp_rr(Reg::R9, size);
    code.jcc_label(0x8D, exit); // jge
    code.mov_rr(Reg::R10, Reg::R9);
    code.add_rr(Reg::R10, src);
    code.mov_r_mem(Reg::R11, Reg::R10, 0);
    code.mov_rr(Reg::R10, Reg::R9);
    code.add_rr(Reg::R10, dst);
    code.mov_mem_r(Reg::R10, 0, Reg::R11);
    code.add_r_imm8(Reg::R9, 8);
    code.jmp_label(top);
    code.bind_label(exit);
}

/// Copies `size` bytes (a register, multiple of 8) from `src` (linear)
/// into a stack slot using the *chunked* word layout: word 0 at `dst+0`,
/// word 1 at `dst-8`, word 2 at `dst-16`, etc.  This matches the
/// calling-convention layout used for multi-word struct/array/enum
/// return values.
fn emit_memcpy_words_chunked(code: &mut Code, src: Reg, dst: Reg, size: Reg) {
    let top = code.label();
    let exit = code.label();
    code.mov_r32_imm32(Reg::R9, 0); // k = 0
    code.bind_label(top);
    code.cmp_rr(Reg::R9, size);
    code.jcc_label(0x8D, exit); // jge
    // Load src[k]
    code.mov_rr(Reg::R10, Reg::R9);
    code.add_rr(Reg::R10, src);
    code.mov_r_mem(Reg::R11, Reg::R10, 0);
    // Store to dst[k] → dst - k (chunked: word0 at +0, word1 at -8, …)
    code.mov_rr(Reg::R10, dst);
    code.sub_rr(Reg::R10, Reg::R9);
    code.mov_mem_r(Reg::R10, 0, Reg::R11);
    code.add_r_imm8(Reg::R9, 8);
    code.jmp_label(top);
    code.bind_label(exit);
}

/// Copies `size` bytes (a register) from `src_addr` to `dst_addr` one
/// byte at a time (for string blobs). `src`/`dst`/`size` must not be
/// `rax`, `r8`, or `r9` (clobbered).
fn emit_memcpy_bytes(code: &mut Code, src: Reg, dst: Reg, size: Reg) {
    let top = code.label();
    let exit = code.label();
    code.mov_r32_imm32(Reg::R9, 0); // k = 0
    code.bind_label(top);
    code.cmp_rr(Reg::R9, size);
    code.jcc_label(0x8D, exit); // jge
    code.mov_rr(Reg::Rax, Reg::R9);
    code.add_rr(Reg::Rax, src);
    code.movzx_byte(Reg::R8, Reg::Rax, 0);
    code.mov_rr(Reg::Rax, Reg::R9);
    code.add_rr(Reg::Rax, dst);
    code.mov_mem_r8(Reg::Rax, 0, Reg::R8);
    code.add_r_imm8(Reg::R9, 1);
    code.jmp_label(top);
    code.bind_label(exit);
}

/// Whether the string blob in `rax` is an immutable image literal (its
/// address lies in the image's string-data region). Jumps to `yes` when
/// it is, `no` when it is not. Clobbers `rcx`.
fn jcc_literal_str(code: &mut Code, yes: u32, no: u32) {
    code.mov_r_rip(Reg::Rcx, PatchKind::Bss(BSS.str_data_start as u32));
    code.cmp_rr(Reg::Rax, Reg::Rcx);
    code.jcc_label(0x82, no); // jb — below the region: not a literal
    code.mov_r_rip(Reg::Rcx, PatchKind::Bss(BSS.str_data_end as u32));
    code.cmp_rr(Reg::Rax, Reg::Rcx);
    code.jcc_label(0x82, yes); // jb — inside [start, end): a literal
    // At/above the end: a heap pointer — fall through (not a literal).
}

/// `CollFreeValue(addr, desc_id)`: recursively free one element of the
/// descriptor's type at `addr`. Internal service (never called from
/// generated code).
///
/// Stack layout (after sub_rsp(96)):
///   [rbp-8]  = addr        [rbp-48] = loop bound (len/cap/count)
///   [rbp-16] = desc id     [rbp-56] = key/elem desc
///   [rbp-24] = entry addr  [rbp-64] = value desc / tag word
///   [rbp-32] = value addr  [rbp-72] = key size
///   [rbp-40] = loop index  [rbp-80] = value size / bucket size
///                            [rbp-88] = list addr / scratch
fn emit_coll_free_value(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(96);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // addr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // desc id
    code.mov_rr(Reg::Rax, Reg::Rax);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // entry

    // Tag dispatch.
    code.movzx_byte(Reg::Rax, Reg::Rax, DESC_TAG);
    let tag_str = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_STR);
    code.jcc_label(0x84, tag_str); // je
    let tag_vec = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_VEC);
    code.jcc_label(0x84, tag_vec);
    let tag_map = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_MAP);
    code.jcc_label(0x84, tag_map);
    let tag_set = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_SET);
    code.jcc_label(0x84, tag_set);
    let tag_struct = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_STRUCT);
    code.jcc_label(0x84, tag_struct);
    let tag_enum = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_ENUM);
    code.jcc_label(0x84, tag_enum);
    let tag_array = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_ARRAY);
    code.jcc_label(0x84, tag_array);
    let done = code.label();
    code.jmp_label(done); // TAG_PLAIN (and unknown tags): nothing owned

    // --- TAG_STR: free the blob unless it is an image literal. ---
    code.bind_label(tag_str);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // s = *addr
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, done); // jz — null pointer: nothing
    let str_literal = code.label();
    let str_heap = code.label();
    jcc_literal_str(code, str_literal, str_heap);
    code.bind_label(str_heap);
    call_service(code, RuntimeService::StrFree, &[Reg::Rax]);
    code.jmp_label(done);
    code.bind_label(str_literal);
    code.jmp_label(done);

    // --- TAG_VEC: free each element, then the buffer. ---
    code.bind_label(tag_vec);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // vec (tagged handle)
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, done); // jz
    code.movabs(Reg::R11, HANDLE_ADDRESS_MASK);
    code.and_rr(Reg::Rax, Reg::R11); // strip the generation tag
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // vec
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16); // elem desc
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx); // elem_size
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // i = 0
    let vec_loop = code.label();
    let vec_exit = code.label();
    code.bind_label(vec_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, vec_exit); // jge
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -72);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, VEC_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -32);
    code.add_rr(Reg::Rax, Reg::Rdx); // elem_addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -56); // elem desc
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.jmp_label(vec_loop);
    code.bind_label(vec_exit);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    call_service(code, RuntimeService::Free, &[Reg::Rax]);
    code.jmp_label(done);

    // --- TAG_MAP: free every live key and value, then the table. ---
    code.bind_label(tag_map);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // map (tagged handle)
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, done); // jz
    code.movabs(Reg::R11, HANDLE_ADDRESS_MASK);
    code.and_rr(Reg::Rax, Reg::R11); // strip the generation tag
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // map
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16); // key desc
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // value desc
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rcx); // value_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -56);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx); // key_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -80);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // bucket_size
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // i = 0
    let map_loop = code.label();
    let map_exit = code.label();
    let map_next = code.label();
    code.bind_label(map_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, map_exit); // jge
    // bucket = map + MAP_HEADER + i * bucket_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -32);
    code.add_rr(Reg::Rax, Reg::Rdx); // bucket
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // bucket (scratch)
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, map_next); // jne — not live
    // Free the key at bucket+8 (desc [rbp-56]).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -88);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // key addr (reuse entry slot)
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -56);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    // Free the value at bucket+8+key_size (desc [rbp-64]).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -72); // key_size
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.bind_label(map_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.jmp_label(map_loop);
    code.bind_label(map_exit);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    call_service(code, RuntimeService::Free, &[Reg::Rax]);
    code.jmp_label(done);

    // --- TAG_SET: free every live element, then the table. ---
    code.bind_label(tag_set);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // set (tagged handle)
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, done); // jz
    code.movabs(Reg::R11, HANDLE_ADDRESS_MASK);
    code.and_rr(Reg::Rax, Reg::R11); // strip the generation tag
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // set
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16); // elem desc
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx); // elem_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // bucket_size
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // i = 0
    let set_loop = code.label();
    let set_exit = code.label();
    let set_next = code.label();
    code.bind_label(set_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, set_exit); // jge
    // bucket = set + SET_HEADER + i * bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -32);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // bucket (scratch)
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, set_next); // jne
    // Free the element at bucket+8 (desc [rbp-56]).
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -56);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.bind_label(set_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.jmp_label(set_loop);
    code.bind_label(set_exit);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    call_service(code, RuntimeService::Free, &[Reg::Rax]);
    code.jmp_label(done);

    // --- TAG_STRUCT: free each owned field at its offset. ---
    code.bind_label(tag_struct);
    code.lea_r_rip(Reg::Rax, PatchKind::Label(offsets.desc_lists_label));
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24); // entry
    code.mov_r32_mem(Reg::Rcx, Reg::Rcx, DESC_REF2);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // list
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, 0); // count
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // i = 0
    let struct_loop = code.label();
    let struct_exit = code.label();
    let struct_next = code.label();
    code.bind_label(struct_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, struct_exit); // jge
    // off = [list + 8 + 8i]; fdesc = [list + 12 + 8i].
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -88); // list
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -40);
    code.shl_r_imm8(Reg::Rdx, 3); // 8i
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.add_r_imm8(Reg::Rax, 8);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, 0); // offset
    code.mov_r32_mem(Reg::Rdx, Reg::Rax, 4); // field desc
    code.movabs(Reg::R8, u32::MAX as u64);
    code.cmp_rr(Reg::Rdx, Reg::R8);
    code.jcc_label(0x84, struct_next); // je — no owned field
    // CollFreeValue(addr + off, fdesc)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // addr
    code.add_rr(Reg::Rax, Reg::Rcx);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.bind_label(struct_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.jmp_label(struct_loop);
    code.bind_label(struct_exit);
    code.jmp_label(done);

    // --- TAG_ENUM: free the payload of the live variant, if any. ---
    code.bind_label(tag_enum);
    code.lea_r_rip(Reg::Rax, PatchKind::Label(offsets.desc_lists_label));
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24); // entry
    code.mov_r32_mem(Reg::Rcx, Reg::Rcx, DESC_REF2);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // list
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, 0); // count
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, done); // jz — no payload
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, 4); // tag_offset
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, 8); // payload_offset
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rcx);
    // tag = [addr + tag_offset].
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -72);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx); // tag
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // i = 0
    let enum_loop = code.label();
    let enum_exit = code.label();
    let enum_next = code.label();
    code.bind_label(enum_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, enum_exit); // jge
    // disc = [list + 12 + 16i]; fdesc = [list + 20 + 16i].
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -88);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -40);
    code.shl_r_imm8(Reg::Rdx, 4); // 16i
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.add_r_imm8(Reg::Rax, 12);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // discriminant
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64); // tag
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x85, enum_next); // jne
    code.mov_r32_mem(Reg::Rdx, Reg::Rax, 8); // payload desc
    code.movabs(Reg::R8, u32::MAX as u64);
    code.cmp_rr(Reg::Rdx, Reg::R8);
    code.jcc_label(0x84, enum_exit); // je — no payload to free
    // CollFreeValue(addr + payload_offset, fdesc)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -80);
    code.add_rr(Reg::Rax, Reg::Rcx);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.jmp_label(enum_exit);
    code.bind_label(enum_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.jmp_label(enum_loop);
    code.bind_label(enum_exit);
    code.jmp_label(done);

    // --- TAG_ARRAY: free every element at its stride. ---
    code.bind_label(tag_array);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24); // entry
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx); // elem_size
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_REF2);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx); // count
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_REF);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx); // elem desc
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // i = 0
    let arr_loop = code.label();
    let arr_exit = code.label();
    code.bind_label(arr_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, arr_exit); // jge
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -72);
    code.imul_rax_rcx();
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -56);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.jmp_label(arr_loop);
    code.bind_label(arr_exit);
    code.jmp_label(done);

    code.bind_label(done);
    code.leave_ret();
}

/// `CollCloneValue(src, dst, desc_id)`: deep-clone one descriptor-typed
/// value from `src` to `dst` (both addresses). Owned strings are copied
/// into fresh blobs, nested collections are cloned recursively, and
/// plain words are copied verbatim. Internal service.
///
/// Stack layout (after sub_rsp(128)):
///   [rbp-8]  = src         [rbp-64] = elem/key desc
///   [rbp-16] = dst         [rbp-72] = src collection addr
///   [rbp-24] = desc id     [rbp-80] = value desc
///   [rbp-32] = entry       [rbp-88] = value size / scratch
///   [rbp-40] = length      [rbp-96] = bucket size / scratch
///   [rbp-48] = capacity    [rbp-104] = new collection addr
///   [rbp-56] = elem size   [rbp-112] = loop index / idx
///                            [rbp-120] = scratch
fn emit_coll_clone_value(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(128);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // src
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // dst
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 32);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // desc id
    code.mov_rr(Reg::Rax, Reg::Rax);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // entry

    // Tag dispatch (default: TAG_PLAIN — verbatim word copy).
    code.movzx_byte(Reg::Rax, Reg::Rax, DESC_TAG);
    let tag_str = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_STR);
    code.jcc_label(0x84, tag_str); // je
    let tag_vec = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_VEC);
    code.jcc_label(0x84, tag_vec);
    let tag_map = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_MAP);
    code.jcc_label(0x84, tag_map);
    let tag_set = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_SET);
    code.jcc_label(0x84, tag_set);
    let tag_struct = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_STRUCT);
    code.jcc_label(0x84, tag_struct);
    let tag_enum = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_ENUM);
    code.jcc_label(0x84, tag_enum);
    let tag_array = code.label();
    code.cmp_r_imm8(Reg::Rax, TAG_ARRAY);
    code.jcc_label(0x84, tag_array);
    let done = code.label();
    let tag_plain = code.label();
    code.jmp_label(tag_plain);

    // --- TAG_PLAIN: verbatim copy of elem_size bytes. ---
    code.bind_label(tag_plain);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32); // entry
    code.mov_r32_mem(Reg::R8, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8); // src
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // dst
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    code.jmp_label(done);

    // --- TAG_STR: copy literals verbatim; clone heap blobs. ---
    code.bind_label(tag_str);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // s = *src
    code.test_rr(Reg::Rax, Reg::Rax);
    let str_null = code.label();
    code.jcc_label(0x84, str_null); // jz
    let str_literal = code.label();
    let str_heap = code.label();
    jcc_literal_str(code, str_literal, str_heap);
    code.bind_label(str_heap);
    // Clone: len = [s]; StrAlloc(len); copy len bytes from s+8 to new+8.
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // len
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx); // len
    code.mov_rr(Reg::Rax, Reg::Rcx);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(8);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // new
    // src = s + 8, dst = new + 8, size = len.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0);
    code.add_r_imm8(Reg::Rcx, 8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rdx, 8);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -48);
    emit_memcpy_bytes(code, Reg::Rcx, Reg::Rdx, Reg::R10);
    // [dst] = new
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -72);
    code.mov_mem_r(Reg::Rcx, 0, Reg::Rdx);
    code.jmp_label(done);
    code.bind_label(str_null);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.mov_mem_imm32(Reg::Rax, 0, 0);
    code.jmp_label(done);
    code.bind_label(str_literal);
    // [dst] = s (immortal literal pointer).
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rcx, 0, Reg::Rax);
    code.jmp_label(done);

    // --- TAG_VEC: clone the buffer and every element. ---
    code.bind_label(tag_vec);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // src_vec (tagged handle)
    code.movabs(Reg::R11, HANDLE_ADDRESS_MASK);
    code.and_rr(Reg::Rax, Reg::R11); // strip the generation tag
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16); // elem desc
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx); // elem_size
    // Allocate: 24 + capacity * elem_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, VEC_HEADER as u8);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(8);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // new
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -64);
    code.mov_mem_r(Reg::Rax, 16, Reg::Rcx);
    // Clone every element.
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rcx); // i = 0
    let vec_loop = code.label();
    let vec_exit = code.label();
    code.bind_label(vec_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -112);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -40);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, vec_exit); // jge
    // src_elem = src_vec + 24 + i*esize; dst_elem = new + 24 + i*esize.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -112);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, VEC_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -72);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // src_elem
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -112);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, VEC_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -120, Reg::Rax); // dst_elem
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64); // elem desc
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88); // src
    code.mov_r_mem(Reg::R10, Reg::Rbp, -120); // dst
    call_service(
        code,
        RuntimeService::CollCloneValue,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -112);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rcx);
    code.jmp_label(vec_loop);
    code.bind_label(vec_exit);
    // [dst] = new
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104);
    emit_tag_collection_handle(code);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rcx, 0, Reg::Rax);
    code.jmp_label(done);

    // --- TAG_MAP: clone the table, deep-cloning keys and values. ---
    code.bind_label(tag_map);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // src_map (tagged handle)
    code.movabs(Reg::R11, HANDLE_ADDRESS_MASK);
    code.and_rr(Reg::Rax, Reg::R11); // strip the generation tag
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16); // key desc
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // value desc
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rcx); // value_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx); // key_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -88);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // bucket_size
    // Allocate: MAP_HEADER + capacity * bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(8);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // new
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx);
    code.mov_mem_imm32(Reg::Rax, 8, 0); // length = 0 (filled as we insert)
    code.mov_mem_imm32(Reg::Rax, 16, 0); // dead = 0
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -64);
    code.mov_mem_r(Reg::Rax, 24, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -80);
    code.mov_mem_r(Reg::Rax, 32, Reg::Rcx);
    // Walk the old buckets, rehashing into the new table.
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // i = 0
    let map_loop = code.label();
    let map_exit = code.label();
    let map_next = code.label();
    code.bind_label(map_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, map_exit); // jge
    // b_old = src_map + MAP_HEADER + i*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -72);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -120, Reg::Rax); // b_old
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, map_next); // jne
    // Hash the key at b_old + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -120);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // key addr (scratch)
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64);
    call_service(code, RuntimeService::CollHash, &[Reg::Rax, Reg::Rdx]);
    // idx = hash & (capacity - 1).
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rax); // idx
    let probe_loop = code.label();
    let probe_found = code.label();
    code.bind_label(probe_loop);
    // b_new = new + MAP_HEADER + idx*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -112);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -120, Reg::Rax); // b_new
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, probe_found); // jz — empty slot
    // idx = (idx + 1) & (capacity - 1).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -112);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(probe_found);
    // Deep-clone the key into b_new + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -120); // b_new
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // dst key addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64); // key desc
    code.mov_r_mem(Reg::R10, Reg::Rbp, -88); // dst key addr
    // (src key addr = b_old + 8, recomputed from [rbp-120] before the call)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -120);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -120, Reg::Rax); // src key addr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -120);
    call_service(
        code,
        RuntimeService::CollCloneValue,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    // Deep-clone the value into b_new + 8 + key_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -120); // src key addr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56); // key_size
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -120, Reg::Rax); // src value addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -88); // dst key addr
    code.add_rr(Reg::Rdx, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rdx); // dst value addr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -120);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -88);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -80); // value desc
    call_service(
        code,
        RuntimeService::CollCloneValue,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    // Mark the bucket live and bump the length.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104); // new
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -112); // idx
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96); // bucket_size
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_imm32(Reg::Rax, 0, 1); // occupied = 1
    code.bind_label(map_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.jmp_label(map_loop);
    code.bind_label(map_exit);
    // [dst] = new
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104);
    emit_tag_collection_handle(code);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rcx, 0, Reg::Rax);
    code.jmp_label(done);

    // --- TAG_SET: clone the table, deep-cloning every element. ---
    code.bind_label(tag_set);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // src_set (tagged handle)
    code.movabs(Reg::R11, HANDLE_ADDRESS_MASK);
    code.and_rr(Reg::Rax, Reg::R11); // strip the generation tag
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16); // elem desc
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx); // elem_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -56);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // bucket_size
    // Allocate: SET_HEADER + capacity * bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(8);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // new
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx); // capacity
    code.mov_mem_imm32(Reg::Rax, 8, 0); // length = 0
    code.mov_mem_imm32(Reg::Rax, 16, 0); // dead = 0
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -64);
    code.mov_mem_r(Reg::Rax, 24, Reg::Rcx); // elem desc
    // Walk the old buckets, rehashing into the new table.
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rcx); // i = 0
    let set_loop = code.label();
    let set_exit = code.label();
    let set_next = code.label();
    code.bind_label(set_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -112);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, set_exit); // jge
    // b_old = src_set + SET_HEADER + i*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -112);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -72);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -120, Reg::Rax); // b_old
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, set_next); // jne
    // Hash the element at b_old + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -120);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // src elem addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64);
    call_service(code, RuntimeService::CollHash, &[Reg::Rax, Reg::Rdx]);
    // idx = hash & (capacity - 1).
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax); // idx
    let probe_loop = code.label();
    let probe_found = code.label();
    code.bind_label(probe_loop);
    // b_new = new + SET_HEADER + idx*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -120, Reg::Rax); // b_new
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, probe_found); // jz — empty slot
    // idx = (idx + 1) & (capacity - 1).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(probe_found);
    // Deep-clone the element: src = b_old + 8 (kept in [rbp-88]),
    // dst = b_new + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -120); // b_new
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -120, Reg::Rax); // dst elem addr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88); // src elem addr
    code.mov_r_mem(Reg::R10, Reg::Rbp, -120); // dst elem addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64); // elem desc
    call_service(
        code,
        RuntimeService::CollCloneValue,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    // Mark the bucket live and bump the length.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104); // new
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40); // idx
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96); // bucket_size
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_imm32(Reg::Rax, 0, 1); // occupied = 1
    code.bind_label(set_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -112);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rcx);
    code.jmp_label(set_loop);
    code.bind_label(set_exit);
    // [dst] = new
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104);
    emit_tag_collection_handle(code);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rcx, 0, Reg::Rax);
    code.jmp_label(done);

    // --- TAG_STRUCT: copy verbatim, then deep-clone each owned field. ---
    code.bind_label(tag_struct);
    // Copy elem_size bytes verbatim.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32); // entry
    code.mov_r32_mem(Reg::R8, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8); // src
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // dst
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    // Clone each owned field at its offset.
    code.lea_r_rip(Reg::Rax, PatchKind::Label(offsets.desc_lists_label));
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32); // entry
    code.mov_r32_mem(Reg::Rcx, Reg::Rcx, DESC_REF2);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // list
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, 0); // count
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rcx); // i = 0
    let struct_loop = code.label();
    let struct_exit = code.label();
    let struct_next = code.label();
    code.bind_label(struct_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -112);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, struct_exit); // jge
    // off = [list + 8 + 8i]; fdesc = [list + 12 + 8i].
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96); // list
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -112);
    code.shl_r_imm8(Reg::Rdx, 3); // 8i
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.add_r_imm8(Reg::Rax, 8);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, 0); // offset
    code.mov_r32_mem(Reg::Rdx, Reg::Rax, 4); // field desc
    code.movabs(Reg::R8, u32::MAX as u64);
    code.cmp_rr(Reg::Rdx, Reg::R8);
    code.jcc_label(0x84, struct_next); // je — plain field: already copied
    // CollCloneValue(src + off, dst + off, fdesc)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // src
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // src field
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16); // dst
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -120, Reg::Rax); // dst field
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -120);
    call_service(
        code,
        RuntimeService::CollCloneValue,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.bind_label(struct_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -112);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rcx);
    code.jmp_label(struct_loop);
    code.bind_label(struct_exit);
    code.jmp_label(done);

    // --- TAG_ENUM: copy verbatim, then deep-clone the live payload. ---
    code.bind_label(tag_enum);
    // Copy elem_size bytes verbatim.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32); // entry
    code.mov_r32_mem(Reg::R8, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8); // src
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // dst
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    // No variant list (unit-only enum): nothing owned.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32); // entry
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_REF2);
    code.movabs(Reg::R8, u32::MAX as u64);
    code.cmp_rr(Reg::Rcx, Reg::R8);
    code.jcc_label(0x84, done); // je
    code.lea_r_rip(Reg::Rax, PatchKind::Label(offsets.desc_lists_label));
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // list
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, 0); // count
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, done); // jz
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, 4); // tag_offset
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, 8); // payload_offset
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rcx);
    // tag = [src + tag_offset].
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -72);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx); // tag
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rcx); // i = 0
    let enum_loop = code.label();
    let enum_exit = code.label();
    let enum_next = code.label();
    code.bind_label(enum_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -112);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, enum_exit); // jge
    // disc = [list + 12 + 16i]; pdesc = [list + 20 + 16i].
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -112);
    code.shl_r_imm8(Reg::Rdx, 4); // 16i
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.add_r_imm8(Reg::Rax, 12);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // discriminant
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64); // tag
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x85, enum_next); // jne
    code.mov_r32_mem(Reg::Rdx, Reg::Rax, 8); // payload desc
    code.movabs(Reg::R8, u32::MAX as u64);
    code.cmp_rr(Reg::Rdx, Reg::R8);
    code.jcc_label(0x84, enum_exit); // je — no payload
    // CollCloneValue(src + payload_offset, dst + payload_offset, pdesc)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -80);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // src payload
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -80);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -120, Reg::Rax); // dst payload
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -120);
    call_service(
        code,
        RuntimeService::CollCloneValue,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.jmp_label(enum_exit);
    code.bind_label(enum_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -112);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rcx);
    code.jmp_label(enum_loop);
    code.bind_label(enum_exit);
    code.jmp_label(done);

    // --- TAG_ARRAY: deep-clone every element at its stride. ---
    code.bind_label(tag_array);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32); // entry
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx); // elem_size
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_REF2);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx); // count
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_REF);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx); // elem desc
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rcx); // i = 0
    let arr_loop = code.label();
    let arr_exit = code.label();
    code.bind_label(arr_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -112);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, arr_exit); // jge
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -112);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -72);
    code.imul_rax_rcx();
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // src elem
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -112);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -72);
    code.imul_rax_rcx();
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -120, Reg::Rax); // dst elem
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -120);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -56);
    call_service(
        code,
        RuntimeService::CollCloneValue,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -112);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -112, Reg::Rcx);
    code.jmp_label(arr_loop);
    code.bind_label(arr_exit);
    code.jmp_label(done);

    code.bind_label(done);
    code.leave_ret();
}

// Vec buffer layout: [capacity][length][elem_desc][element_0][element_1]...
// Elements start at offset 24 and are `elem_size` bytes wide (elem_size
// comes from the buffer's collection descriptor, always a multiple of 8).

/// `rt_vec_new(capacity, elem_desc) -> data_ptr` (capacity at [rbp + 16],
/// the hidden element-descriptor id at [rbp + 24]).
///
/// Allocates a Vec buffer for typed elements. The descriptor drives the
/// element stride, ownership frees, and deep clones for the buffer's
/// lifetime. Capacity must be positive (E-R08, unchanged contract).
/// Debug helper: returns the word at [v+0] (capacity) of a Vec buffer.
fn emit_dbg_word0(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // load [v+0]
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    code.leave_ret();
}

/// Debug helper: returns the word at [v+8] (length) of a Vec buffer.
fn emit_dbg_word8(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 8);
    code.leave_ret();
}

/// Requires the collection handle at `[rbp + 16]` to be the start of a live
/// allocation, faulting `E-R05` otherwise.
///
/// The `Vec`/`Map`/`Set` services read their header (`capacity`, `length`,
/// descriptor) directly from the handle. Without this check a freed handle
/// returns stale header bytes — a silent use-after-free — instead of the
/// structured error every other pointer operation produces. The scan runs
/// under the runtime lock so it cannot observe a half-written table entry.
///
/// Session 197: a handle also carries its allocation generation in bits
/// 48..63 (see [`crate::runtime::abi::HANDLE_GENERATION_SHIFT`]). The scan
/// requires both a live entry whose start equals the handle's address *and*
/// a matching generation, so a handle whose block was freed and reused by a
/// new object is rejected as `E-R05` instead of aliasing the replacement.
/// On success the untagged address is written back to `[rbp + 16]`, so every
/// service downstream keeps working with a plain buffer pointer.
///
/// Must be called immediately after `prologue`, before any argument is loaded.
/// Clobbers RAX, RCX, RDX, R8, R9, R10, R11. `fail` does not return.
fn emit_require_live_handle(code: &mut Code) {
    let scan = code.label();
    let next = code.label();
    let found = code.label();
    let invalid = code.label();
    let cont = code.label();

    rt_lock_acquire(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // tagged handle
    code.mov_rr(Reg::R11, Reg::Rax);
    code.movabs(Reg::R9, HANDLE_ADDRESS_MASK);
    code.and_rr(Reg::R11, Reg::R9); // R11 = address
    code.shr_r_imm8(Reg::Rax, HANDLE_GENERATION_SHIFT); // RAX = generation
    code.mov_rr(Reg::R10, Reg::Rax);
    code.lea_r_rip(Reg::Rcx, PatchKind::Bss(BSS.table as u32));
    code.lea_r_mem(Reg::Rdx, Reg::Rcx, TABLE_BYTES);
    code.bind_label(scan);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x83, invalid); // jae — table exhausted
    code.cmp_mem_imm8(Reg::Rcx, 16, 0);
    code.jcc_label(0x84, next); // je — dead entry, skip
    code.cmp_r_mem(Reg::R11, Reg::Rcx, 0);
    code.jcc_label(0x84, found); // je — start equals the handle address
    code.bind_label(next);
    code.add_r_imm8(Reg::Rcx, 24);
    code.jmp_label(scan);
    code.bind_label(found);
    // The block is live; its occupant must be the generation the handle was
    // issued for. A newer occupant means this handle is stale.
    code.mov_r_mem(Reg::R8, Reg::Rcx, 16);
    code.shr_r_imm8(Reg::R8, LIVE_ENTRY_GENERATION_SHIFT);
    code.cmp_rr(Reg::R10, Reg::R8);
    code.jcc_label(0x85, invalid); // jne — stale handle
    code.mov_mem_r(Reg::Rbp, 16, Reg::R11); // hand the service a plain address
    rt_lock_release(code);
    code.jmp_label(cont);
    code.bind_label(invalid);
    fail(code, 5); // E-R05: invalid, freed or stale collection handle
    code.bind_label(cont);
}

/// Stamps a freshly allocated collection buffer with the generation of the
/// live entry that owns it. `RAX` holds the buffer address on entry and the
/// tagged handle on return; clobbers RCX, RDX, R8, R9, R11. If the address
/// has no live entry the address is returned untagged — the next service
/// call reports `E-R05` instead of silently accepting it.
fn emit_tag_collection_handle(code: &mut Code) {
    let scan = code.label();
    let next = code.label();
    let found = code.label();
    let cont = code.label();

    code.movabs(Reg::R9, HANDLE_ADDRESS_MASK);
    code.and_rr(Reg::Rax, Reg::R9);
    code.mov_rr(Reg::R11, Reg::Rax);
    rt_lock_acquire(code);
    code.lea_r_rip(Reg::Rcx, PatchKind::Bss(BSS.table as u32));
    code.lea_r_mem(Reg::Rdx, Reg::Rcx, TABLE_BYTES);
    code.bind_label(scan);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x83, cont); // jae — not found: leave the raw address
    code.cmp_mem_imm8(Reg::Rcx, 16, 0);
    code.jcc_label(0x84, next); // je — dead entry
    code.cmp_r_mem(Reg::R11, Reg::Rcx, 0);
    code.jcc_label(0x84, found); // je — live entry for this address
    code.bind_label(next);
    code.add_r_imm8(Reg::Rcx, 24);
    code.jmp_label(scan);
    code.bind_label(found);
    code.mov_r_mem(Reg::R8, Reg::Rcx, 16);
    code.shr_r_imm8(Reg::R8, LIVE_ENTRY_GENERATION_SHIFT);
    code.shl_r_imm8(Reg::R8, HANDLE_GENERATION_SHIFT);
    code.or_rr(Reg::R11, Reg::R8);
    code.bind_label(cont);
    code.mov_rr(Reg::Rax, Reg::R11);
    rt_lock_release(code);
}

/// Unpacks the handle of a collection being released (`[rbp + 16]`) to its
/// plain address, rejecting a stale handle with `E-R05`. Unlike
/// [`emit_require_live_handle`] a *dead* entry is not an error here: the
/// service's own free path must keep reporting a double free as `E-R04`.
/// A live entry with a newer generation means the block was reused after
/// this handle was freed, which is a stale handle (`E-R05`).
///
/// Clobbers RAX, RCX, RDX, R8, R9, R10, R11.
fn emit_unpack_handle_for_free(code: &mut Code) {
    let scan = code.label();
    let next = code.label();
    let found = code.label();
    let no_entry = code.label();
    let stale = code.label();
    let cont = code.label();

    rt_lock_acquire(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, cont); // jz — null handle: leave it to the service
    code.mov_rr(Reg::R11, Reg::Rax);
    code.movabs(Reg::R9, HANDLE_ADDRESS_MASK);
    code.and_rr(Reg::R11, Reg::R9);
    code.shr_r_imm8(Reg::Rax, HANDLE_GENERATION_SHIFT);
    code.mov_rr(Reg::R10, Reg::Rax);
    code.lea_r_rip(Reg::Rcx, PatchKind::Bss(BSS.table as u32));
    code.lea_r_mem(Reg::Rdx, Reg::Rcx, TABLE_BYTES);
    code.bind_label(scan);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x83, no_entry); // jae — no live entry: let E-R04 decide
    code.cmp_mem_imm8(Reg::Rcx, 16, 0);
    code.jcc_label(0x84, next); // je — dead entry, keep looking
    code.cmp_r_mem(Reg::R11, Reg::Rcx, 0);
    code.jcc_label(0x84, found); // je
    code.bind_label(next);
    code.add_r_imm8(Reg::Rcx, 24);
    code.jmp_label(scan);
    code.bind_label(found);
    code.mov_r_mem(Reg::R8, Reg::Rcx, 16);
    code.shr_r_imm8(Reg::R8, LIVE_ENTRY_GENERATION_SHIFT);
    code.cmp_rr(Reg::R10, Reg::R8);
    code.jcc_label(0x85, stale); // jne — the block was reused
    code.bind_label(no_entry);
    code.mov_mem_r(Reg::Rbp, 16, Reg::R11);
    rt_lock_release(code);
    code.jmp_label(cont);
    code.bind_label(stale);
    fail(code, 5); // E-R05: stale collection handle
    code.bind_label(cont);
}

fn emit_vec_new(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(32);

    // elem_size = [desc_entry(desc) + 0].
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rcx); // [rbp-8] = elem_size

    // Validate: capacity must be > 0 (E-R08).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.test_rr(Reg::Rax, Reg::Rax);
    let bad = code.label();
    code.jcc_label(0x8E, bad); // jle

    // size = 24 + capacity * elem_size.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, 24);

    // Allocate (1 arg = odd: sub 8 pad, then store the arg at [rsp]).
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(8);
    // rax = allocated buffer pointer.

    // Header: [rax+0] = capacity, [rax+8] = 0 (length), [rax+16] = desc.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx);
    code.mov_mem_imm32(Reg::Rax, 8, 0);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_mem_r(Reg::Rax, 16, Reg::Rcx);
    emit_tag_collection_handle(code);

    code.add_rsp(32);
    code.leave_ret();

    code.bind_label(bad);
    fail(code, 8); // E-R08 (invalid size)
}

/// `rt_vec_push(data, value) -> data_ptr`
/// (data at [rbp + 16], value words at [rbp + 24..]).
///
/// Pushes `value` onto the end of the Vec buffer. Element storage is
/// `elem_size` bytes wide (from the buffer's descriptor), so multi-word
/// values (structs, ranges, tagged enums) are copied whole. If the buffer
/// is full (length == capacity), reallocates with double capacity, moves
/// the elements, and frees the old buffer. Returns the (possibly new)
/// data pointer.
///
/// Stack layout (after sub_rsp(48)):
///   [rbp-8]   = data ptr (updated if reallocated)
///   [rbp-16]  = elem_size
///   [rbp-24]  = length
///   [rbp-32]  = old data ptr (for free after realloc)
///   [rbp-40]  = elem_desc
///   [rbp-48]  = scratch (new data ptr during realloc)
fn emit_vec_push(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(48);
    // Save args.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // data ptr
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // elem_desc = [data+16]; elem_size = [desc_entry(elem_desc) + 0].
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx); // elem_size

    let no_realloc = code.label();
    let store_value = code.label();

    // Check if realloc needed: length == capacity?
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // data ptr
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_r_mem(Reg::Rdx, Reg::Rax, 8); // length
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rdx); // length (spill)
    code.cmp_rr(Reg::Rdx, Reg::Rcx);
    code.jcc_label(0x8C, no_realloc); // jl (length < capacity)

    // --- Reallocation ---
    // Save old data ptr.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax);

    // new_size = 24 + capacity * 2 * elem_size.
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // capacity
    code.shl_r_imm8(Reg::Rax, 1); // * 2
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // elem_size
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, 24);

    // Call rt_alloc(new_size) (1 arg = odd).
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(8);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // new data ptr

    // Copy header: new_cap = old_cap * 2, length = old length, desc.
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -32); // old data ptr
    code.mov_r_mem(Reg::Rcx, Reg::Rdx, 0); // old capacity
    code.shl_r_imm8(Reg::Rcx, 1); // new cap = old cap * 2
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rdx, 8); // old length
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rdx, 16); // elem desc
    code.mov_mem_r(Reg::Rax, 16, Reg::Rcx);

    // Copy elements: size = length * elem_size bytes, src = old+24,
    // dst = new+24.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24); // length
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // elem_size
    code.imul_rax_rcx(); // rax = length * elem_size
    code.mov_rr(Reg::R8, Reg::Rax); // size
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32); // old
    code.add_r_imm8(Reg::Rcx, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48); // new
    code.add_r_imm8(Reg::Rdx, 24);
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);

    // Free old buffer.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Free));
    code.add_rsp(8);
    // data = new.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.jmp_label(store_value);

    // --- No reallocation ---
    code.bind_label(no_realloc);
    code.jmp_label(store_value);

    // Store the value and increment length.
    code.bind_label(store_value);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // data (spill)
    code.mov_r_mem(Reg::Rax, Reg::Rax, 8); // length
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // elem_size
    code.imul_rax_rcx(); // rax = length * elem_size
    code.add_r_imm8(Reg::Rax, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48); // data
    code.add_rr(Reg::Rax, Reg::Rdx); // elem_addr
    // Copy elem_size bytes from the value argument area ([rbp+24]).
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -16); // size
    code.mov_rr(Reg::Rdx, Reg::Rax); // dst
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    // Increment length.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48); // data ptr
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    // Return data ptr.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    emit_tag_collection_handle(code);
    code.leave_ret();
}

/// `rt_vec_get(data, index) -> T`
/// (data at [rbp + 16], index at [rbp + 24], hidden multi-word return
/// slot at [rbp + 32] when the element is wider than one word).
///
/// Bounds-checked element access (E-R10). Word-sized elements return in
/// `rax`; multi-word elements are copied into the caller's return slot.
fn emit_vec_get(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(16);
    // elem_size from the header descriptor.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // data
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rdx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rdx); // elem_size
    // rcx = index; bounds check: index < 0 -> error.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    let oob = code.label();
    code.jcc_label(0x88, oob); // js (negative)
    // r8 = length from [data+8]; index >= length -> error.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::R8, Reg::Rax, 8);
    code.cmp_rr(Reg::Rcx, Reg::R8);
    code.jcc_label(0x8D, oob); // jge
    // elem_addr = data + 24 + index * elem_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx); // elem_addr
    // elem_size <= 8: word load; else copy to the return slot.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.cmp_r_imm8(Reg::Rcx, 8);
    let multi = code.label();
    code.jcc_label(0x87, multi); // ja
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // load element
    code.add_rsp(16);
    code.leave_ret();
    code.bind_label(multi);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, 32); // slot address
    code.mov_r_mem(Reg::R8, Reg::Rbp, -16); // size
    code.mov_rr(Reg::Rcx, Reg::Rax); // src = elem_addr
    emit_memcpy_words_chunked(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    code.add_rsp(16);
    code.leave_ret();

    code.bind_label(oob);
    fail(code, 10); // E-R10 (array index out of range)
}

/// `rt_vec_set(data, index, value) -> data_ptr`
/// (data at [rbp+16], index at [rbp+24], value words at [rbp+32..]).
/// Returns the data pointer (for chaining). The Vec owns its elements,
/// so the element being replaced is freed first (descriptor-driven).
fn emit_vec_set(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(32);
    // rax = data ptr — save it for the return value.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // data
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx); // elem_desc
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx); // elem_size
    // rcx = index; bounds check: index < 0 -> error.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    let oob = code.label();
    code.jcc_label(0x88, oob); // js (negative)
    // r8 = length; index >= length -> error.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::R8, Reg::Rax, 8);
    code.cmp_rr(Reg::Rcx, Reg::R8);
    code.jcc_label(0x8D, oob); // jge
    // elem_addr = data + 24 + index * elem_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // elem_addr
    // The Vec owns its elements: free the old element.
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // elem_desc
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    // Copy the new value from the argument area ([rbp+32]).
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 32);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -32); // dst = elem_addr
    code.mov_r_mem(Reg::R8, Reg::Rbp, -24); // size = elem_size
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    // Return data pointer.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    emit_tag_collection_handle(code);
    code.add_rsp(32);
    code.leave_ret();

    code.bind_label(oob);
    fail(code, 10); // E-R10 (array index out of range)
}

/// `rt_vec_pop(data) -> T`: pop the last element. The popped value's
/// ownership transfers to the caller (it is NOT freed here). Word-sized
/// elements return in `rax`; multi-word elements are copied into the
/// hidden return slot at [rbp + 24].
fn emit_vec_pop(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // data ptr
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx); // elem_desc
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx); // elem_size
    // Empty check (E-R10, unchanged contract).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    let empty = code.label();
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, empty); // jz
    // Decrement length.
    code.sub_r_imm32(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    // elem_addr = data + 24 + length * elem_size (length already -1).
    code.mov_rr(Reg::Rax, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx); // elem_addr
    // Word or multi-word result?
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.cmp_r_imm8(Reg::Rcx, 8);
    let multi = code.label();
    code.jcc_label(0x87, multi); // ja
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0);
    code.add_rsp(32);
    code.leave_ret();
    code.bind_label(multi);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, 24); // slot address
    code.mov_r_mem(Reg::R8, Reg::Rbp, -24); // size
    code.mov_rr(Reg::Rcx, Reg::Rax); // src
    emit_memcpy_words_chunked(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    code.add_rsp(32);
    code.leave_ret();
    code.bind_label(empty);
    fail(code, 10); // E-R10
}

/// `rt_vec_remove(data, index) -> data_ptr`: remove the element at
/// `index`, shifting the remaining elements left. The removed element is
/// discarded (the Vec owns its elements), so it is freed
/// descriptor-driven. Returns the data pointer (caller reassigns).
fn emit_vec_remove(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(56);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // data ptr
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx); // elem_desc
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx); // elem_size
    // Bounds check.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 24); // index
    code.test_rr(Reg::Rcx, Reg::Rcx);
    let oob = code.label();
    code.jcc_label(0x88, oob);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::R8, Reg::Rax, 8); // length
    code.cmp_rr(Reg::Rcx, Reg::R8);
    code.jcc_label(0x8D, oob);
    code.mov_mem_r(Reg::Rbp, -32, Reg::R8); // length (spill)
    // elem_addr = data + 24 + index * elem_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    // Free the removed element (owned by the Vec).
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax); // elem_addr (spill)
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    // Shift elements left: for k in index..length-1: elem[k+1] -> elem[k].
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 24); // k = index
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -32); // bound = length - 1
    code.sub_r_imm32(Reg::R8, 1);
    // Session 107 fix: the bound is spilled because the inlined element
    // copy below reloads `r8` with the element size, which clobbered the
    // live bound and terminated the shift one iteration early (the last
    // element was left unshifted and duplicated, causing a double free
    // on `rt_vec_free` and a leak otherwise).
    code.mov_mem_r(Reg::Rbp, -56, Reg::R8); // bound (spill)
    let shift_loop = code.label();
    let shift_done = code.label();
    code.bind_label(shift_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48); // k
    code.mov_r_mem(Reg::R8, Reg::Rbp, -56); // bound (reload)
    code.cmp_rr(Reg::Rcx, Reg::R8);
    code.jcc_label(0x8D, shift_done); // jge
    // src = data + 24 + (k+1) * elem_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax); // src_addr (scratch)
    // dst = data + 24 + k * elem_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx); // dst_addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -40); // src_addr
    code.mov_r_mem(Reg::R8, Reg::Rbp, -24); // size
    emit_memcpy_words(code, Reg::Rdx, Reg::Rax, Reg::R8);
    // k++
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.jmp_label(shift_loop);
    code.bind_label(shift_done);
    // Decrement length.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    // Return data pointer (caller reassigns v = result).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    emit_tag_collection_handle(code);
    code.add_rsp(56);
    code.leave_ret();
    code.bind_label(oob);
    fail(code, 10);
}

/// `rt_vec_len(data) -> Int` (data at [rbp + 16]).
///
/// Returns the current length of the Vec.
fn emit_vec_len(code: &mut Code) {
    prologue(code);
    emit_require_live_handle(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // data ptr
    code.mov_r_mem(Reg::Rax, Reg::Rax, 8); // length from [data+8]
    code.leave_ret();
}

/// `rt_vec_free(data)` (data at [rbp + 16]).
///
/// Frees every element (descriptor-driven ownership: `Vec<Str>` frees
/// its strings, nested collections free recursively) and then frees the
/// Vec buffer itself.
fn emit_vec_free(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_unpack_handle_for_free(code);
    code.sub_rsp(48);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.test_rr(Reg::Rax, Reg::Rax);
    let done = code.label();
    code.jcc_label(0x84, done); // jz — null Vec: nothing (defensive)
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // vec
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16); // elem_desc
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx); // elem_size
    // i = 0; loop over elements.
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    let loop_top = code.label();
    let loop_exit = code.label();
    code.bind_label(loop_top);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40); // i
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // length
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, loop_exit); // jge
    // elem_addr = vec + 24 + i * elem_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -24); // elem_desc
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    // i++
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.jmp_label(loop_top);
    code.bind_label(loop_exit);
    // Free the buffer. The `Free` runtime service has exactly one argument
    // (the pointer), so the MINK stack cleanup is one word (8 bytes).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Free));
    code.add_rsp(8);
    code.bind_label(done);
    code.leave_ret();
}

// ---------------------------------------------------------------------------
// Map / Set operations (Session 101, Wave B)
// ---------------------------------------------------------------------------
//
// Map buffer:   [capacity][length][dead][key_desc][value_desc][bucket_0]...
// Set buffer:   [capacity][length][dead][elem_desc][bucket_0]...
// One bucket:   [occupied][key/elem words][value words]
//   occupied:   0 = empty, 1 = live, 2 = tombstone
//
// Probing is linear over power-of-two capacities (`idx = hash & (cap-1)`,
// `idx = (idx + 1) & (cap-1)`), with tombstones counted in the header so
// rebuilds happen before the table saturates. Keys are word-sized (Int,
// Bool, Char, Str pointers, unit enums), values may be multi-word.
//
// Ownership: inserting a key/value transfers ownership to the table
// (shallow word copy; the previous stored value is freed on replacement).
// Removal frees the stored key and value. Enumeration
// (`rt_map_keys`/`rt_map_values`/`rt_set_elements`) returns a NEW Vec of
// deep clones, so the table and the Vec can be freed independently.

/// `CollHash(addr, desc_id) -> Int`: the 64-bit hash of the descriptor-
/// typed value at `addr`. Word-hashable keys return the word itself;
/// strings use FNV-1a over the blob bytes. Internal service.
fn emit_coll_hash(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(32);
    // entry from the desc id at [rbp+24]; hash kind at entry[5].
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.movzx_byte(Reg::Rcx, Reg::Rax, DESC_HASH);
    code.cmp_r_imm8(Reg::Rcx, HASH_STR);
    let str_hash = code.label();
    code.jcc_label(0x84, str_hash); // je
    // HASH_WORD (and default): the word itself.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0);
    code.add_rsp(32);
    code.leave_ret();
    code.bind_label(str_hash);
    // s = [addr]; a null pointer hashes like the empty string.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0);
    code.test_rr(Reg::Rax, Reg::Rax);
    let null_str = code.label();
    code.jcc_label(0x84, null_str); // jz
    // FNV-1a: h = offset; for each byte: h ^= b; h *= prime.
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // len
    code.add_r_imm8(Reg::Rax, 8); // base = s + 8
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // base
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx); // len
    code.movabs(Reg::Rax, 0xcbf29ce484222325);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // h
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx); // i = 0
    let hash_loop = code.label();
    let hash_done = code.label();
    code.bind_label(hash_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32); // i
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // len
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, hash_done); // jge
    // h ^= byte[base + i]
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.movzx_byte(Reg::Rcx, Reg::Rax, 0);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.xor_rr(Reg::Rax, Reg::Rcx);
    // h *= 0x100000001b3
    code.movabs(Reg::Rcx, 0x100000001b3);
    code.imul_rax_rcx();
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    // i++
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx);
    code.jmp_label(hash_loop);
    code.bind_label(hash_done);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.add_rsp(32);
    code.leave_ret();
    code.bind_label(null_str);
    code.movabs(Reg::Rax, 0xcbf29ce484222325);
    code.add_rsp(32);
    code.leave_ret();
}

/// `CollKeyEq(a, b, desc_id) -> Bool`: whether the descriptor-typed
/// values at `a` and `b` are equal under the Map/Set key contract
/// (word equality, or byte equality for strings). Internal service.
fn emit_coll_key_eq(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 32);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.movzx_byte(Reg::Rcx, Reg::Rax, DESC_HASH);
    code.cmp_r_imm8(Reg::Rcx, HASH_STR);
    let str_eq = code.label();
    code.jcc_label(0x84, str_eq); // je
    // Word equality.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rcx, Reg::Rcx, 0);
    code.cmp_rr(Reg::Rax, Reg::Rcx);
    code.setcc_al(0x95); // setne — 0 if equal, 1 if different
    code.movzx_rax_al();
    code.add_rsp(16);
    code.leave_ret();
    code.bind_label(str_eq);
    // s1 = [a], s2 = [b].
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rcx, Reg::Rcx, 0);
    code.cmp_rr(Reg::Rax, Reg::Rcx);
    let str_not_equal = code.label();
    let str_equal = code.label();
    code.jcc_label(0x84, str_equal); // je — identical pointer
    // Null handling: either null (not both — covered above) -> not equal.
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, str_not_equal); // jz
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, str_not_equal); // jz
    // Lengths must match.
    code.mov_r_mem(Reg::Rdx, Reg::Rax, 0); // len1
    code.mov_r_mem(Reg::R8, Reg::Rcx, 0); // len2
    code.cmp_rr(Reg::Rdx, Reg::R8);
    code.jcc_label(0x85, str_not_equal); // jne
    // Byte-by-byte comparison.
    code.add_r_imm8(Reg::Rax, 8); // base1
    code.add_r_imm8(Reg::Rcx, 8); // base2
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_r32_imm32(Reg::Rcx, 0); // k = 0
    let eq_loop = code.label();
    code.bind_label(eq_loop);
    code.cmp_rr(Reg::Rcx, Reg::Rdx); // k vs len1
    code.jcc_label(0x8D, str_equal); // jge
    code.mov_r_mem(Reg::R8, Reg::Rbp, -8);
    code.add_rr(Reg::R8, Reg::Rcx);
    code.movzx_byte(Reg::R9, Reg::R8, 0);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -16);
    code.add_rr(Reg::R8, Reg::Rcx);
    code.movzx_byte(Reg::R10, Reg::R8, 0);
    code.cmp_rr(Reg::R9, Reg::R10);
    code.jcc_label(0x85, str_not_equal); // jne
    code.add_r_imm8(Reg::Rcx, 1);
    code.jmp_label(eq_loop);
    code.bind_label(str_equal);
    code.xor_rr32(Reg::Rax, Reg::Rax); // 0 = equal
    code.add_rsp(16);
    code.leave_ret();
    code.bind_label(str_not_equal);
    code.mov_r32_imm32(Reg::Rax, 1); // 1 = not equal
    code.add_rsp(16);
    code.leave_ret();
}

/// `MapRebuild(map, new_capacity) -> Map`: allocate a fresh table at
/// `new_capacity`, rehash every live key into it (moving keys and values
/// verbatim — ownership transfers), free the old table, and return the
/// new pointer. Internal service.
fn emit_map_rebuild(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(112);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // map
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // old capacity
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // key_desc
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 32); // value_desc
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx);
    // value_size / key_size / bucket_size.
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // value_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx); // key_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rax); // bucket_size
    // Allocate: MAP_HEADER + new_cap * bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24); // new_cap
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(8);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // new
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx);
    code.mov_mem_imm32(Reg::Rax, 8, 0);
    code.mov_mem_imm32(Reg::Rax, 16, 0);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.mov_mem_r(Reg::Rax, 24, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.mov_mem_r(Reg::Rax, 32, Reg::Rcx);
    // Clear every bucket's occupied word (reused free-list blocks retain
    // stale entries; unmarked buckets would make probing spin). Session
    // 106 fix, mirroring the constructors.
    code.mov_r_mem(Reg::R8, Reg::Rbp, -56); // bucket_size
    code.mov_r_mem(Reg::R9, Reg::Rbp, -16); // new_cap
    code.mov_rr(Reg::R10, Reg::Rax);
    code.add_r_imm8(Reg::R10, MAP_HEADER as u8); // first bucket
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // i = 0
    let clear_loop = code.label();
    let clear_done = code.label();
    code.bind_label(clear_loop);
    code.cmp_rr(Reg::Rcx, Reg::R9);
    code.jcc_label(0x8D, clear_done); // jge
    code.mov_mem_imm32(Reg::R10, 0, 0);
    code.add_rr(Reg::R10, Reg::R8);
    code.add_r_imm8(Reg::Rcx, 1);
    code.jmp_label(clear_loop);
    code.bind_label(clear_done);
    // Walk the old buckets, rehashing live keys into the new table.
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx); // i = 0
    let walk_loop = code.label();
    let walk_exit = code.label();
    let walk_next = code.label();
    code.bind_label(walk_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -72);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, walk_exit); // jge
    // bucket = map + MAP_HEADER + i*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, walk_next); // jne
    // Hash the key at bucket + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -88);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax); // key addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -24);
    call_service(code, RuntimeService::CollHash, &[Reg::Rax, Reg::Rdx]);
    // idx = hash & (new_cap - 1).
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax); // idx
    let probe_loop = code.label();
    let probe_done = code.label();
    code.bind_label(probe_loop);
    // b_new = new + MAP_HEADER + idx*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -80);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -96);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // b_new
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, probe_done); // jne — not live, insert here
    // idx = (idx + 1) & (new_cap - 1).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -80);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(probe_done);
    // Mark the bucket live FIRST, while [rbp-104] is still the bucket
    // base (b_new). Session 106 fix: the previous code wrote the flag
    // after [rbp-104] had been converted to the value address, so the
    // occupied word was never set and the value data was clobbered with
    // 1 — every rehashed entry became invisible.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104);
    code.mov_mem_imm32(Reg::Rax, 0, 1); // occupied = 1
    // Move the key verbatim: src = bucket + 8, dst = b_new + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -88);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // src key addr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // dst key addr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -48); // key_size
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    // Move the value: src = bucket + 8 + key_size, dst = b_new + 8 + key_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -88);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // src value addr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // dst value addr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -40); // value_size
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    // Bump the length.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96); // new
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    code.bind_label(walk_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx);
    code.jmp_label(walk_loop);
    code.bind_label(walk_exit);
    // Free the old table (its keys/values have moved verbatim).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    call_service(code, RuntimeService::Free, &[Reg::Rax]);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96);
    code.add_rsp(112);
    code.leave_ret();
}

/// `SetRebuild(set, new_capacity) -> Set`: the Set analogue of
/// [`emit_map_rebuild`]. Internal service.
fn emit_set_rebuild(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(112);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // set
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // old capacity
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // elem_desc
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // elem_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rax); // bucket_size
    // Allocate: SET_HEADER + new_cap * bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24); // new_cap
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(8);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // new
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx);
    code.mov_mem_imm32(Reg::Rax, 8, 0);
    code.mov_mem_imm32(Reg::Rax, 16, 0);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.mov_mem_r(Reg::Rax, 24, Reg::Rcx);
    // Clear every bucket's occupied word (reused free-list blocks retain
    // stale entries; unmarked buckets would make probing spin). Session
    // 106 fix, mirroring the constructors.
    code.mov_r_mem(Reg::R8, Reg::Rbp, -56); // bucket_size
    code.mov_r_mem(Reg::R9, Reg::Rbp, -16); // new_cap
    code.mov_rr(Reg::R10, Reg::Rax);
    code.add_r_imm8(Reg::R10, SET_HEADER as u8); // first bucket
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // i = 0
    let clear_loop = code.label();
    let clear_done = code.label();
    code.bind_label(clear_loop);
    code.cmp_rr(Reg::Rcx, Reg::R9);
    code.jcc_label(0x8D, clear_done); // jge
    code.mov_mem_imm32(Reg::R10, 0, 0);
    code.add_rr(Reg::R10, Reg::R8);
    code.add_r_imm8(Reg::Rcx, 1);
    code.jmp_label(clear_loop);
    code.bind_label(clear_done);
    // Walk the old buckets.
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx); // i = 0
    let walk_loop = code.label();
    let walk_exit = code.label();
    let walk_next = code.label();
    code.bind_label(walk_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -72);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, walk_exit); // jge
    // bucket = set + SET_HEADER + i*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, walk_next); // jne
    // Hash the element at bucket + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -88);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax); // elem addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -24);
    call_service(code, RuntimeService::CollHash, &[Reg::Rax, Reg::Rdx]);
    // idx = hash & (new_cap - 1).
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax); // idx
    let probe_loop = code.label();
    let probe_done = code.label();
    code.bind_label(probe_loop);
    // b_new = new + SET_HEADER + idx*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -80);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -96);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // b_new
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, probe_done); // jne — not live, insert here
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -80);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(probe_done);
    // Mark the bucket live FIRST, while [rbp-104] is still the bucket
    // base (b_new). Session 106 fix: the previous code wrote the flag
    // after [rbp-104] had been converted to the element address, so the
    // occupied word was never set and the first element word was
    // clobbered with 1 — every rehashed entry became invisible.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104);
    code.mov_mem_imm32(Reg::Rax, 0, 1);
    // Move the element verbatim: src = bucket + 8, dst = b_new + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -88);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // src elem addr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // dst elem addr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -40); // elem_size
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    // Bump the length.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    code.bind_label(walk_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx);
    code.jmp_label(walk_loop);
    code.bind_label(walk_exit);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    call_service(code, RuntimeService::Free, &[Reg::Rax]);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96);
    code.add_rsp(112);
    code.leave_ret();
}

/// `rt_map_new(capacity, key_desc, value_desc) -> Map` (capacity at
/// [rbp+16], hidden key-descriptor id at [rbp+24], hidden value-descriptor
/// id at [rbp+32]). Capacity must be positive (E-R08).
fn emit_map_new(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.test_rr(Reg::Rax, Reg::Rax);
    let bad = code.label();
    code.jcc_label(0x8E, bad); // jle
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // capacity
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx); // key_desc
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 32);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx); // value_desc
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx); // value_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    // bucket_size = 8 + key_size + value_size.
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -32);
    code.add_rr(Reg::Rcx, Reg::Rdx);
    code.add_r_imm8(Reg::Rcx, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx); // bucket_size (value_size done)
    // size = MAP_HEADER + capacity * bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(16);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx); // capacity
    code.mov_mem_imm32(Reg::Rax, 8, 0); // length
    code.mov_mem_imm32(Reg::Rax, 16, 0); // dead
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rax, 24, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.mov_mem_r(Reg::Rax, 32, Reg::Rcx);
    // Clear every bucket's occupied word. A fresh bump is loader-zeroed,
    // but a free-list-reused block retains stale entries from its
    // previous life; unmarked buckets would poison probing (spurious
    // hits, probe-chain loops). Session 106 fix.
    code.mov_r_mem(Reg::R8, Reg::Rbp, -32); // bucket_size (spilled above)
    code.mov_r_mem(Reg::R9, Reg::Rbp, -8); // capacity
    code.mov_rr(Reg::R10, Reg::Rax);
    code.add_r_imm8(Reg::R10, MAP_HEADER as u8); // first bucket
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // i = 0
    let clear_loop = code.label();
    let clear_done = code.label();
    code.bind_label(clear_loop);
    code.cmp_rr(Reg::Rcx, Reg::R9);
    code.jcc_label(0x8D, clear_done); // jge
    code.mov_mem_imm32(Reg::R10, 0, 0);
    code.add_rr(Reg::R10, Reg::R8);
    code.add_r_imm8(Reg::Rcx, 1);
    code.jmp_label(clear_loop);
    code.bind_label(clear_done);
    emit_tag_collection_handle(code);
    code.add_rsp(32);
    code.leave_ret();
    code.bind_label(bad);
    fail(code, 8); // E-R08 (invalid size)
}

/// `rt_map_insert(map, key, value...) -> Map` (map at [rbp+16], key word
/// at [rbp+24], value words at [rbp+32..]). Inserts or replaces; on
/// replacement the previous value is freed (the table owns its values).
/// Returns the (possibly rebuilt) table pointer.
fn emit_map_insert(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(112);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // map
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // key_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 32); // value_desc
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx); // value_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // key_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // bucket_size
    code.mov_mem_imm32(Reg::Rbp, -96, -1); // first_tombstone = none
    // Hash the key argument at [rbp+24].
    code.lea_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollHash, &[Reg::Rax, Reg::Rdx]);
    // idx = hash & (capacity - 1).
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // idx
    let probe_loop = code.label();
    let occ_tomb = code.label();
    let occ_empty = code.label();
    let probe_found = code.label();
    let probe_next = code.label();
    code.bind_label(probe_loop);
    // bucket = map + MAP_HEADER + idx*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, occ_tomb); // jne — 0 or 2
    // Live bucket: compare keys.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // bucket key addr
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -104);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(
        code,
        RuntimeService::CollKeyEq,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, probe_next); // jne — different key
    // FOUND: the table already owns an equal key, so it keeps its own copy.
    // The call consumed the key argument, so release it here: otherwise a
    // replacement leaks the caller's key and the program fails with a
    // spurious E-R06 (memory leak) at exit.
    code.lea_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // key_desc
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    // FOUND: free the previous value, then copy the new value words.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104); // bucket key addr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40); // key_size
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // value addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -24);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 32);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -32); // value_size
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    code.jmp_label(probe_found);
    code.bind_label(probe_next);
    // idx = (idx + 1) & (capacity - 1).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(occ_tomb);
    // occupied != 1: 2 = tombstone, 0 = empty.
    code.cmp_r_imm8(Reg::Rcx, 2);
    code.jcc_label(0x85, occ_empty); // jne — must be 0
    // Tombstone: remember the first one seen.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96);
    code.test_rr(Reg::Rax, Reg::Rax);
    let have_tomb = code.label();
    code.jcc_label(0x89, have_tomb); // jns — already recorded
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax);
    code.bind_label(have_tomb);
    code.jmp_label(probe_next);
    code.bind_label(occ_empty);
    // Insert at the first tombstone when one was seen, else this slot.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96);
    code.test_rr(Reg::Rax, Reg::Rax);
    let use_empty = code.label();
    code.jcc_label(0x88, use_empty); // js — no tombstone
    let slot_found = code.label();
    code.jmp_label(slot_found);
    code.bind_label(use_empty);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.bind_label(slot_found);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // chosen idx
    // bucket = map + MAP_HEADER + idx*bucket_size.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // bucket
    code.mov_mem_imm32(Reg::Rax, 0, 1); // occupied = 1
    // Copy the key: [rbp+24] -> bucket + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // dst key addr
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -40); // key_size
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    // Copy the value: [rbp+32] -> bucket + 8 + key_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -104);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // dst value addr
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 32);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -32); // value_size
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    // length++ (and dead-- when a tombstone was reused).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // map
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    let no_tomb = code.label();
    code.jcc_label(0x88, no_tomb); // js
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 16, Reg::Rcx);
    code.bind_label(no_tomb);
    // Growth check: 4*(length + dead) >= 3*capacity -> rebuild *2.
    code.mov_r_mem(Reg::Rdx, Reg::Rax, 8); // length
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16); // dead
    code.add_rr(Reg::Rdx, Reg::Rcx);
    code.shl_r_imm8(Reg::Rdx, 2); // 4x
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_rr(Reg::R8, Reg::Rcx);
    code.shl_r_imm8(Reg::R8, 1);
    code.add_rr(Reg::R8, Reg::Rcx); // 3x
    code.cmp_rr(Reg::Rdx, Reg::R8);
    let no_grow = code.label();
    code.jcc_label(0x8C, no_grow); // jl
    code.mov_r_mem(Reg::Rdx, Reg::Rax, 0); // capacity
    code.shl_r_imm8(Reg::Rdx, 1); // new_cap = capacity * 2
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8); // map
    call_service(code, RuntimeService::MapRebuild, &[Reg::Rcx, Reg::Rdx]);
    emit_tag_collection_handle(code);
    code.add_rsp(112);
    code.leave_ret();
    code.bind_label(no_grow);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    emit_tag_collection_handle(code);
    code.add_rsp(112);
    code.leave_ret();
    code.bind_label(probe_found);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    emit_tag_collection_handle(code);
    code.add_rsp(112);
    code.leave_ret();
}

/// `rt_map_get(map, key, [slot]) -> Value` (map at [rbp+16], key word at
/// [rbp+24], hidden multi-word return slot at [rbp+32]). A missing key
/// raises E-R11.
fn emit_map_get(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(96);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // map
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // key_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 32); // value_desc
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx); // value_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // key_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // bucket_size
    // Hash the key argument at [rbp+24].
    code.lea_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollHash, &[Reg::Rax, Reg::Rdx]);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // idx
    let probe_loop = code.label();
    let probe_empty = code.label();
    let probe_found = code.label();
    let probe_miss = code.label();
    code.bind_label(probe_loop);
    // bucket = map + MAP_HEADER + idx*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    let occ_one = code.label();
    code.jcc_label(0x84, occ_one); // je
    code.cmp_r_imm8(Reg::Rcx, 2);
    code.jcc_label(0x85, probe_empty); // jne — must be 0
    // Tombstone: keep probing.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(occ_one);
    // Compare keys.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax); // bucket key addr
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -80);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(
        code,
        RuntimeService::CollKeyEq,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, probe_found); // jz — equal, found
    // Session 106 fix: a differing key must continue probing. The
    // previous code jumped to probe_miss (E-R11), so any get() whose
    // key shared a probe chain with another key failed spuriously.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(probe_found);
    // FOUND: value addr = bucket + 8 + key_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -80); // bucket key addr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40); // key_size
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // value addr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32); // value_size
    code.cmp_r_imm8(Reg::Rcx, 8);
    let multi = code.label();
    code.jcc_label(0x87, multi); // ja
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // word result
    code.add_rsp(96);
    code.leave_ret();
    code.bind_label(multi);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, 32); // return slot
    code.mov_r_mem(Reg::R8, Reg::Rbp, -32); // value_size
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    emit_memcpy_words_chunked(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    code.add_rsp(96);
    code.leave_ret();
    code.bind_label(probe_empty);
    code.bind_label(probe_miss);
    fail(code, 11); // E-R11 (missing key)
}

/// `rt_map_has(map, key) -> Bool`: membership test, no error on absence.
fn emit_map_has(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(96);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // map
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // key_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 32); // value_desc
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx); // value_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // key_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // bucket_size
    code.lea_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollHash, &[Reg::Rax, Reg::Rdx]);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // idx
    let probe_loop = code.label();
    let probe_empty = code.label();
    let probe_found = code.label();
    code.bind_label(probe_loop);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    let occ_one = code.label();
    code.jcc_label(0x84, occ_one); // je
    code.cmp_r_imm8(Reg::Rcx, 2);
    code.jcc_label(0x85, probe_empty); // jne — must be 0
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(occ_one);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax);
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -80);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(
        code,
        RuntimeService::CollKeyEq,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, probe_found); // jz — equal
    // Different key: keep probing.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(probe_found);
    code.mov_r32_imm32(Reg::Rax, 1);
    code.add_rsp(96);
    code.leave_ret();
    code.bind_label(probe_empty);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.add_rsp(96);
    code.leave_ret();
}

/// `rt_map_remove(map, key) -> Map`: remove the entry if present (the
/// stored key and value are freed; the bucket becomes a tombstone).
/// Absence is a no-op.
fn emit_map_remove(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(96);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // map
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // key_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 32); // value_desc
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx); // value_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // key_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // bucket_size
    code.lea_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollHash, &[Reg::Rax, Reg::Rdx]);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // idx
    let probe_loop = code.label();
    let probe_empty = code.label();
    let _probe_found = code.label();
    let probe_miss = code.label();
    code.bind_label(probe_loop);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    let occ_one = code.label();
    code.jcc_label(0x84, occ_one); // je
    code.cmp_r_imm8(Reg::Rcx, 2);
    code.jcc_label(0x85, probe_empty); // jne — must be 0
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(occ_one);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax); // bucket key addr
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -80);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(
        code,
        RuntimeService::CollKeyEq,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, probe_miss); // jne — different key
    // FOUND: free the stored key and value, mark the tombstone.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -80); // key addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -80);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40); // key_size
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // value addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -24);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    // Mark the tombstone and update the counters.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72); // bucket
    code.mov_mem_imm32(Reg::Rax, 0, 2); // occupied = 2
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // map
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16); // dead
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 16, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.sub_r_imm32(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    emit_tag_collection_handle(code);
    code.add_rsp(96);
    code.leave_ret();
    code.bind_label(probe_miss);
    // Different key: keep probing.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(probe_empty);
    // Not present: return the map unchanged.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    emit_tag_collection_handle(code);
    code.add_rsp(96);
    code.leave_ret();
}

/// `rt_map_len(map) -> Int`.
fn emit_map_len(code: &mut Code) {
    prologue(code);
    emit_require_live_handle(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 8); // length
    code.leave_ret();
}

/// `rt_map_free(map)`: free every live key and value, then the table.
fn emit_map_free(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_unpack_handle_for_free(code);
    code.sub_rsp(96);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.test_rr(Reg::Rax, Reg::Rax);
    let done = code.label();
    code.jcc_label(0x84, done); // jz
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // map
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // key_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 32); // value_desc
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx); // value_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx); // key_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rax); // bucket_size
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx); // i = 0
    let free_loop = code.label();
    let free_exit = code.label();
    let free_next = code.label();
    code.bind_label(free_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -64);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, free_exit); // jge
    // bucket = map + MAP_HEADER + i*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, free_next); // jne
    // Free the key.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax); // key addr
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    // Free the value.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -80);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40); // key_size
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -24);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.bind_label(free_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -64);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx);
    code.jmp_label(free_loop);
    code.bind_label(free_exit);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    call_service(code, RuntimeService::Free, &[Reg::Rax]);
    code.bind_label(done);
    code.leave_ret();
}

/// `rt_map_keys(map) -> Vec<K>`: a NEW Vec owning deep clones of every
/// key (the map keeps its own copies). Capacity is at least 1 so an
/// empty map yields an empty, usable Vec.
fn emit_map_keys(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(112);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // map
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // key_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx); // key_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    // capacity = max(length, 1).
    code.mov_rr(Reg::Rax, Reg::Rcx);
    code.test_rr(Reg::Rax, Reg::Rax);
    let nonempty = code.label();
    code.jcc_label(0x85, nonempty); // jnz
    code.mov_r32_imm32(Reg::Rax, 1);
    code.bind_label(nonempty);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // cap
    // Allocate VEC_HEADER + cap*key_size.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, VEC_HEADER as u8);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(8);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // vec
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx); // capacity
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx); // length
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rax, 16, Reg::Rcx); // elem desc
    // Map capacity and bucket size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx); // map cap
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 32); // value desc
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rcx); // value_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24); // key_size
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // bucket_size
    // Walk the buckets; j counts cloned keys.
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx); // i = 0
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx); // j = 0
    let walk_loop = code.label();
    let walk_exit = code.label();
    let walk_next = code.label();
    code.bind_label(walk_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -72);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, walk_exit); // jge
    // bucket = map + MAP_HEADER + i*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, walk_next); // jne
    // dst = vec + 24 + j*key_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -56); // j
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24); // key_size
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, VEC_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64); // vec
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // dst
    // src = bucket + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // src
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -104);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // key desc
    call_service(
        code,
        RuntimeService::CollCloneValue,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    // j++
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.bind_label(walk_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.jmp_label(walk_loop);
    code.bind_label(walk_exit);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    emit_tag_collection_handle(code);
    code.add_rsp(112);
    code.leave_ret();
}

/// `rt_map_values(map) -> Vec<V>`: a NEW Vec owning deep clones of every
/// value (the map keeps its own copies).
fn emit_map_values(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(112);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // map
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 32); // value_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx); // value_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    // capacity = max(length, 1).
    code.mov_rr(Reg::Rax, Reg::Rcx);
    code.test_rr(Reg::Rax, Reg::Rax);
    let nonempty = code.label();
    code.jcc_label(0x85, nonempty); // jnz
    code.mov_r32_imm32(Reg::Rax, 1);
    code.bind_label(nonempty);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // cap
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, VEC_HEADER as u8);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(8);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // vec
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rax, 16, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx); // map cap
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // key desc
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rcx); // key_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24); // value_size
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // bucket_size
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx); // i = 0
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx); // j = 0
    let walk_loop = code.label();
    let walk_exit = code.label();
    let walk_next = code.label();
    code.bind_label(walk_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -72);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, walk_exit); // jge
    // bucket = map + MAP_HEADER + i*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, MAP_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, walk_next); // jne
    // dst = vec + 24 + j*value_size; src = bucket + 8 + key_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -56); // j
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24); // value_size
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, VEC_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64); // vec
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // dst
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96); // bucket
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -80); // key_size
    code.add_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // src
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -104);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // value desc
    call_service(
        code,
        RuntimeService::CollCloneValue,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.bind_label(walk_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.jmp_label(walk_loop);
    code.bind_label(walk_exit);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    emit_tag_collection_handle(code);
    code.add_rsp(112);
    code.leave_ret();
}

/// `rt_set_new(capacity, elem_desc) -> Set` (capacity at [rbp+16], hidden
/// element-descriptor id at [rbp+24]). Capacity must be positive (E-R08).
fn emit_set_new(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.test_rr(Reg::Rax, Reg::Rax);
    let bad = code.label();
    code.jcc_label(0x8E, bad); // jle
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // capacity
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx); // elem_desc
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.add_r_imm8(Reg::Rcx, BUCKET_HEADER as u8); // bucket_size
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(8);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx);
    code.mov_mem_imm32(Reg::Rax, 8, 0);
    code.mov_mem_imm32(Reg::Rax, 16, 0);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rax, 24, Reg::Rcx);
    // Clear every bucket's occupied word. A fresh bump is loader-zeroed,
    // but a free-list-reused block retains stale entries from its
    // previous life; unmarked buckets would poison probing (spurious
    // hits, probe-chain loops). Session 106 fix.
    code.mov_r_mem(Reg::R8, Reg::Rbp, -24); // bucket_size
    code.mov_r_mem(Reg::R9, Reg::Rbp, -8); // capacity
    code.mov_rr(Reg::R10, Reg::Rax);
    code.add_r_imm8(Reg::R10, SET_HEADER as u8); // first bucket
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // i = 0
    let clear_loop = code.label();
    let clear_done = code.label();
    code.bind_label(clear_loop);
    code.cmp_rr(Reg::Rcx, Reg::R9);
    code.jcc_label(0x8D, clear_done); // jge
    code.mov_mem_imm32(Reg::R10, 0, 0);
    code.add_rr(Reg::R10, Reg::R8);
    code.add_r_imm8(Reg::Rcx, 1);
    code.jmp_label(clear_loop);
    code.bind_label(clear_done);
    emit_tag_collection_handle(code);
    code.add_rsp(32);
    code.leave_ret();
    code.bind_label(bad);
    fail(code, 8); // E-R08 (invalid size)
}

/// `rt_set_insert(set, elem) -> Set`: insert; duplicates are a no-op.
fn emit_set_insert(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(112);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // set
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // elem_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx); // elem_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // bucket_size
    code.mov_mem_imm32(Reg::Rbp, -96, -1); // first_tombstone = none
    // Hash the element argument at [rbp+24].
    code.lea_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollHash, &[Reg::Rax, Reg::Rdx]);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // idx
    let probe_loop = code.label();
    let occ_tomb = code.label();
    let occ_empty = code.label();
    let probe_done = code.label();
    let probe_next = code.label();
    let dup_found = code.label();
    code.bind_label(probe_loop);
    // bucket = set + SET_HEADER + idx*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, occ_tomb); // jne — 0 or 2
    // Live bucket: compare elements.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // bucket elem addr
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -104);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(
        code,
        RuntimeService::CollKeyEq,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, dup_found); // jz — duplicate element
    code.jmp_label(probe_next);
    code.bind_label(dup_found);
    // The set already holds an equal element, so it keeps its own copy. The
    // call consumed the element argument, so release it here: otherwise a
    // duplicate insert leaks and the program fails with a spurious E-R06 at
    // exit.
    code.lea_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // elem_desc
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.jmp_label(probe_done);
    code.bind_label(probe_next);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(occ_tomb);
    code.cmp_r_imm8(Reg::Rcx, 2);
    code.jcc_label(0x85, occ_empty); // jne — must be 0
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96);
    code.test_rr(Reg::Rax, Reg::Rax);
    let have_tomb = code.label();
    code.jcc_label(0x89, have_tomb); // jns
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax);
    code.bind_label(have_tomb);
    code.jmp_label(probe_next);
    code.bind_label(occ_empty);
    // Insert at the first tombstone when one was seen, else this slot.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96);
    code.test_rr(Reg::Rax, Reg::Rax);
    let use_empty = code.label();
    code.jcc_label(0x88, use_empty); // js
    let slot_found = code.label();
    code.jmp_label(slot_found);
    code.bind_label(use_empty);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.bind_label(slot_found);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // chosen idx
    // bucket = set + SET_HEADER + idx*bucket_size.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // bucket
    code.mov_mem_imm32(Reg::Rax, 0, 1); // occupied = 1
    // Copy the element: [rbp+24] -> bucket + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // dst elem addr
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -104);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -24); // elem_size
    emit_memcpy_words(code, Reg::Rcx, Reg::Rdx, Reg::R8);
    // length++ (and dead-- when a tombstone was reused).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // set
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    let no_tomb = code.label();
    code.jcc_label(0x88, no_tomb); // js
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 16, Reg::Rcx);
    code.bind_label(no_tomb);
    // Growth check: 4*(length + dead) >= 3*capacity -> rebuild *2.
    code.mov_r_mem(Reg::Rdx, Reg::Rax, 8);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16);
    code.add_rr(Reg::Rdx, Reg::Rcx);
    code.shl_r_imm8(Reg::Rdx, 2);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0);
    code.mov_rr(Reg::R8, Reg::Rcx);
    code.shl_r_imm8(Reg::R8, 1);
    code.add_rr(Reg::R8, Reg::Rcx);
    code.cmp_rr(Reg::Rdx, Reg::R8);
    let no_grow = code.label();
    code.jcc_label(0x8C, no_grow); // jl
    code.mov_r_mem(Reg::Rdx, Reg::Rax, 0);
    code.shl_r_imm8(Reg::Rdx, 1);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    call_service(code, RuntimeService::SetRebuild, &[Reg::Rcx, Reg::Rdx]);
    emit_tag_collection_handle(code);
    code.add_rsp(112);
    code.leave_ret();
    code.bind_label(no_grow);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    emit_tag_collection_handle(code);
    code.add_rsp(112);
    code.leave_ret();
    code.bind_label(probe_done);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    emit_tag_collection_handle(code);
    code.add_rsp(112);
    code.leave_ret();
}

/// `rt_set_has(set, elem) -> Bool`: membership test, no error on absence.
fn emit_set_has(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(96);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // set
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // elem_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx); // elem_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // bucket_size
    code.lea_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollHash, &[Reg::Rax, Reg::Rdx]);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // idx
    let probe_loop = code.label();
    let probe_empty = code.label();
    let probe_found = code.label();
    code.bind_label(probe_loop);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    let occ_one = code.label();
    code.jcc_label(0x84, occ_one); // je
    code.cmp_r_imm8(Reg::Rcx, 2);
    code.jcc_label(0x85, probe_empty); // jne — must be 0
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(occ_one);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax);
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -80);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(
        code,
        RuntimeService::CollKeyEq,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, probe_found); // jz — equal
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(probe_found);
    code.mov_r32_imm32(Reg::Rax, 1);
    code.add_rsp(96);
    code.leave_ret();
    code.bind_label(probe_empty);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.add_rsp(96);
    code.leave_ret();
}

/// `rt_set_remove(set, elem) -> Set`: remove if present (the stored
/// element is freed; the bucket becomes a tombstone). Absence is a no-op.
fn emit_set_remove(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(96);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // set
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // elem_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx); // elem_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // bucket_size
    code.lea_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollHash, &[Reg::Rax, Reg::Rdx]);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // idx
    let probe_loop = code.label();
    let probe_empty = code.label();
    let _probe_found = code.label();
    let probe_miss = code.label();
    code.bind_label(probe_loop);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    let occ_one = code.label();
    code.jcc_label(0x84, occ_one); // je
    code.cmp_r_imm8(Reg::Rcx, 2);
    code.jcc_label(0x85, probe_empty); // jne — must be 0
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(occ_one);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax); // bucket elem addr
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -80);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(
        code,
        RuntimeService::CollKeyEq,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, probe_miss); // jne — different element
    // FOUND: free the stored element and mark the tombstone.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -80);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72); // bucket
    code.mov_mem_imm32(Reg::Rax, 0, 2); // occupied = 2
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // set
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 16); // dead
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 16, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.sub_r_imm32(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    emit_tag_collection_handle(code);
    code.add_rsp(96);
    code.leave_ret();
    code.bind_label(probe_miss);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.add_rax_one();
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.and_rr(Reg::Rax, Reg::Rcx);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.jmp_label(probe_loop);
    code.bind_label(probe_empty);
    // Not present: return the set unchanged.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    emit_tag_collection_handle(code);
    code.add_rsp(96);
    code.leave_ret();
}

/// `rt_set_len(set) -> Int`.
fn emit_set_len(code: &mut Code) {
    prologue(code);
    emit_require_live_handle(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 8); // length
    code.leave_ret();
}

/// `rt_set_free(set)`: free every live element, then the table.
fn emit_set_free(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_unpack_handle_for_free(code);
    code.sub_rsp(80);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.test_rr(Reg::Rax, Reg::Rax);
    let done = code.label();
    code.jcc_label(0x84, done); // jz
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // set
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // capacity
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // elem_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx); // elem_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rax); // bucket_size
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx); // i = 0
    let free_loop = code.label();
    let free_exit = code.label();
    let free_next = code.label();
    code.bind_label(free_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -64);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, free_exit); // jge
    // bucket = set + SET_HEADER + i*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, free_next); // jne
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    call_service(code, RuntimeService::CollFreeValue, &[Reg::Rax, Reg::Rdx]);
    code.bind_label(free_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -64);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rcx);
    code.jmp_label(free_loop);
    code.bind_label(free_exit);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    call_service(code, RuntimeService::Free, &[Reg::Rax]);
    code.bind_label(done);
    code.leave_ret();
}

/// `rt_set_elements(set) -> Vec<T>`: a NEW Vec owning deep clones of
/// every element (the set keeps its own copies).
fn emit_set_elements(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    emit_require_live_handle(code);
    code.sub_rsp(112);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // set
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 24); // elem_desc
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    desc_entry_addr(code, Reg::Rax, Reg::Rax, offsets);
    code.mov_r32_mem(Reg::Rcx, Reg::Rax, DESC_ELEM_SIZE);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rcx); // elem_size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 8); // length
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rcx);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    code.test_rr(Reg::Rax, Reg::Rax);
    let nonempty = code.label();
    code.jcc_label(0x85, nonempty); // jnz
    code.mov_r32_imm32(Reg::Rax, 1);
    code.bind_label(nonempty);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // cap
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, VEC_HEADER as u8);
    code.sub_rsp(8);
    code.mov_mem_r(Reg::Rsp, 0, Reg::Rax);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(8);
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax); // vec
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.mov_mem_r(Reg::Rax, 0, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_mem_r(Reg::Rax, 8, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rax, 16, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0);
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rcx); // set cap
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24); // elem_size
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // bucket_size
    code.mov_r32_imm32(Reg::Rcx, 0);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx); // i = 0
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx); // j = 0
    let walk_loop = code.label();
    let walk_exit = code.label();
    let walk_next = code.label();
    code.bind_label(walk_loop);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -72);
    code.cmp_rr(Reg::Rcx, Reg::Rdx);
    code.jcc_label(0x8D, walk_exit); // jge
    // bucket = set + SET_HEADER + i*bucket_size.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -88);
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, SET_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // bucket
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0); // occupied
    code.cmp_r_imm8(Reg::Rcx, 1);
    code.jcc_label(0x85, walk_next); // jne
    // dst = vec + 24 + j*elem_size; src = bucket + 8.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -56); // j
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24); // elem_size
    code.imul_rax_rcx();
    code.add_r_imm8(Reg::Rax, VEC_HEADER as u8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -64); // vec
    code.add_rr(Reg::Rax, Reg::Rdx);
    code.mov_mem_r(Reg::Rbp, -104, Reg::Rax); // dst
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -96);
    code.add_r_imm8(Reg::Rax, BUCKET_HEADER as u8);
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // src
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -96);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -104);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // elem desc
    call_service(
        code,
        RuntimeService::CollCloneValue,
        &[Reg::Rcx, Reg::R10, Reg::Rdx],
    );
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rcx);
    code.bind_label(walk_next);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rcx);
    code.jmp_label(walk_loop);
    code.bind_label(walk_exit);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -64);
    emit_tag_collection_handle(code);
    code.add_rsp(112);
    code.leave_ret();
}

// ---------------------------------------------------------------------------
// String operations (Session 44)
// ---------------------------------------------------------------------------

/// `rt_str_concat(a, b) -> Str`
/// (a at [rbp + 16], b at [rbp + 24]): allocate a new string containing
/// the bytes of `a` followed by the bytes of `b`.
///
/// Stack layout:
/// - `[rbp-8]`  = saved a pointer
/// - `[rbp-16]` = saved b pointer
/// - `[rbp-24]` = len_a
/// - `[rbp-32]` = len_b
/// - `[rbp-40]` = new string data pointer
fn emit_str_concat(code: &mut Code) {
    prologue(code);
    code.sub_rsp(40);

    // Validate and save a.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrValidate));
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // save a
    code.mov_r_mem(Reg::R8, Reg::Rax, 0); // len_a
    code.mov_mem_r(Reg::Rbp, -24, Reg::R8); // save len_a

    // Validate and save b.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrValidate));
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // save b
    code.mov_r_mem(Reg::R9, Reg::Rax, 0); // len_b
    code.mov_mem_r(Reg::Rbp, -32, Reg::R9); // save len_b

    // total = len_a + len_b (check overflow).
    code.movabs(Reg::R10, i64::MAX as u64);
    code.cmp_rr(Reg::R8, Reg::R10);
    let overflow = code.label();
    code.jcc_label(0x87, overflow); // ja (unsigned >)
    code.sub_rr(Reg::R10, Reg::R8); // R10 = MAX - len_a
    code.cmp_rr(Reg::R9, Reg::R10);
    code.jcc_label(0x87, overflow); // ja
    code.add_rr(Reg::R8, Reg::R9); // R8 = total

    // Allocate 8 + total bytes.
    code.mov_rr(Reg::Rax, Reg::R8);
    code.add_r_imm8(Reg::Rax, 8);
    code.sub_rsp(8);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax); // save new data ptr

    // Write length prefix: [rax] = total.
    code.mov_r_mem(Reg::R8, Reg::Rbp, -24);
    code.mov_r_mem(Reg::R9, Reg::Rbp, -32);
    code.add_rr(Reg::R8, Reg::R9);
    code.mov_mem_r(Reg::Rax, 0, Reg::R8);

    // Copy a bytes: dst = new+8, src = a+8, count = len_a.
    code.mov_r_mem(Reg::R8, Reg::Rbp, -24); // len_a
    code.test_rr(Reg::R8, Reg::R8);
    let copy_b_setup = code.label();
    code.jcc_label(0x84, copy_b_setup); // je (len_a == 0)
    code.mov_r32_imm32(Reg::R9, 0); // i = 0
    let copy_a = code.label();
    code.bind_label(copy_a);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -8); // a ptr
    code.add_r_imm8(Reg::R10, 8); // a+8 (data start)
    code.add_rr(Reg::R10, Reg::R9); // a+8+i
    code.movzx_byte(Reg::R10, Reg::R10, 0); // byte from a
    code.mov_r_mem(Reg::R11, Reg::Rbp, -40); // new ptr
    code.add_r_imm8(Reg::R11, 8); // new+8
    code.add_rr(Reg::R11, Reg::R9); // new+8+i
    code.mov_mem_r8(Reg::R11, 0, Reg::R10); // store byte
    code.add_r_imm8(Reg::R9, 1); // i++
    code.cmp_rr(Reg::R9, Reg::R8); // i < len_a?
    code.jcc_label(0x8C, copy_a); // jl

    // Copy b bytes: dst = new+8+len_a, src = b+8, count = len_b.
    code.bind_label(copy_b_setup);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -32); // len_b
    code.test_rr(Reg::R8, Reg::R8);
    let done = code.label();
    code.jcc_label(0x84, done); // je (len_b == 0)
    code.mov_r32_imm32(Reg::R9, 0); // i = 0
    let copy_b = code.label();
    code.bind_label(copy_b);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -16); // b ptr
    code.add_r_imm8(Reg::R10, 8); // b+8
    code.add_rr(Reg::R10, Reg::R9); // b+8+i
    code.movzx_byte(Reg::R10, Reg::R10, 0); // byte from b
    code.mov_r_mem(Reg::R11, Reg::Rbp, -40); // new ptr
    code.add_r_imm8(Reg::R11, 8); // new+8
    code.mov_r_mem(Reg::R12, Reg::Rbp, -24); // len_a
    code.add_rr(Reg::R11, Reg::R12); // new+8+len_a
    code.add_rr(Reg::R11, Reg::R9); // new+8+len_a+i
    code.mov_mem_r8(Reg::R11, 0, Reg::R10); // store byte
    code.add_r_imm8(Reg::R9, 1); // i++
    code.cmp_rr(Reg::R9, Reg::R8); // i < len_b?
    code.jcc_label(0x8C, copy_b); // jl

    code.bind_label(done);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40); // return new data ptr
    code.leave_ret();

    code.bind_label(overflow);
    fail(code, 2); // E-R02 (out of memory / overflow)
}

/// `rt_str_eq(a, b) -> Bool`
/// (a at [rbp + 16], b at [rbp + 24]): byte-for-byte comparison.
///
/// Returns 1 (true) when both strings have equal length and content,
/// 0 (false) otherwise.
fn emit_str_eq(code: &mut Code) {
    prologue(code);
    code.sub_rsp(8);

    // Validate a.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrValidate));
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // save a data ptr
    code.mov_r_mem(Reg::R8, Reg::Rax, 0); // len_a

    // Validate b.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrValidate));
    // rax = b data ptr
    code.mov_r_mem(Reg::R9, Reg::Rax, 0); // len_b

    // Compare lengths.
    code.cmp_rr(Reg::R8, Reg::R9);
    let not_equal = code.label();
    code.jcc_label(0x85, not_equal); // jne

    // len_a == 0 means both are empty -> equal.
    code.test_rr(Reg::R8, Reg::R8);
    let equal = code.label();
    code.jcc_label(0x84, equal); // je

    // Byte-by-byte comparison.
    // rcx = a+8 (data start of a)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.add_r_imm8(Reg::Rcx, 8);
    // rdx = b+8 (data start of b)
    code.lea_r_mem(Reg::Rdx, Reg::Rax, 8);
    // r8 = len_a (loop counter, decrementing)
    let cmp_loop = code.label();
    code.bind_label(cmp_loop);
    code.movzx_byte(Reg::R10, Reg::Rcx, 0);
    code.movzx_byte(Reg::R11, Reg::Rdx, 0);
    code.cmp_rr(Reg::R10, Reg::R11);
    code.jcc_label(0x85, not_equal); // jne
    code.add_r_imm8(Reg::Rcx, 1);
    code.add_r_imm8(Reg::Rdx, 1);
    code.dec_r(Reg::R8);
    code.jcc_label(0x85, cmp_loop); // jnz

    code.bind_label(equal);
    code.add_rsp(8);
    code.mov_r32_imm32(Reg::Rax, 1); // true
    code.leave_ret();

    code.bind_label(not_equal);
    code.add_rsp(8);
    code.xor_rr32(Reg::Rax, Reg::Rax); // false
    code.leave_ret();
}

/// `rt_str_from_int(value) -> Str`
/// (value at [rbp + 16]): decimal representation of the signed integer.
///
/// Stack layout:
/// - `[rbp-8]`  = saved length (across Alloc call)
/// - `[rbp-16]` = saved data start pointer
/// - `[rbp-48 ..= rbp-17]` = 32-byte digit scratch
///
/// Strategy: build the digits backwards in a stack scratch area, then
/// allocate a string of the correct size and copy. The scratch is per-thread
/// on purpose: `rt_str_from_int` is called from worker threads (HTTP and
/// server code format integers into responses), and a shared `.bss` scratch
/// let two threads overwrite each other's digits, so one thread returned
/// another thread's number. The minus sign is written AFTER all digits so it
/// appears first when reading left-to-right.
fn emit_str_from_int(code: &mut Code) {
    prologue(code);
    code.sub_rsp(48);

    // rax = value.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);

    // Cursor starts at the last byte of the 32-byte stack scratch.
    code.lea_r_mem(Reg::R8, Reg::Rbp, -17);

    // Handle zero: write '0', decrement cursor, done.
    code.test_rr(Reg::Rax, Reg::Rax);
    let non_zero = code.label();
    code.jcc_label(0x85, non_zero); // jnz
    code.mov_mem_imm8(Reg::R8, 0, b'0');
    code.dec_r(Reg::R8); // cursor now before '0'
    let build_done = code.label();
    code.jmp_label(build_done);

    code.bind_label(non_zero);
    // If negative, negate for digit extraction.
    code.test_rr(Reg::Rax, Reg::Rax);
    let digit_loop = code.label();
    code.jcc_label(0x89, digit_loop); // jns (not negative)
    code.neg_r(Reg::Rax);

    // Digit extraction loop: RAX = |value|, R8 = cursor (writing backwards).
    code.bind_label(digit_loop);
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.mov_r32_imm32(Reg::Rcx, 10);
    code.div_r(Reg::Rcx); // RDX:RAX / 10 -> RAX=quot, RDX=rem
    code.add_r_imm8(Reg::Rdx, b'0');
    code.mov_mem_r8(Reg::R8, 0, Reg::Rdx);
    code.dec_r(Reg::R8);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, digit_loop); // jnz

    // After the digit loop, write '-' for negative values.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // reload original value
    code.test_rr(Reg::Rax, Reg::Rax);
    let after_sign = code.label();
    code.jcc_label(0x89, after_sign); // jns
    code.mov_mem_imm8(Reg::R8, 0, b'-');
    code.dec_r(Reg::R8);
    code.bind_label(after_sign);

    code.bind_label(build_done);
    // R8 points to one byte before the first character.
    // Data start = R8 + 1. Length = (rbp - 17) - R8.
    code.lea_r_mem(Reg::R9, Reg::R8, 1); // data start
    code.lea_r_mem(Reg::R10, Reg::Rbp, -17);
    code.sub_rr(Reg::R10, Reg::R8); // R10 = length (use R8, not R9)

    // Save length and data start before alloc (caller-saved).
    code.mov_mem_r(Reg::Rbp, -8, Reg::R10); // save length
    code.mov_mem_r(Reg::Rbp, -16, Reg::R9); // save data start

    // Allocate 8 + length bytes.
    code.mov_rr(Reg::Rax, Reg::R10);
    code.add_r_imm8(Reg::Rax, 8);
    code.sub_rsp(8);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(16);
    // RAX = new string data pointer.

    // Reload length and data start.
    code.mov_r_mem(Reg::R10, Reg::Rbp, -8); // length
    code.mov_r_mem(Reg::R9, Reg::Rbp, -16); // data start

    // Write length prefix: [rax] = length.
    code.mov_mem_r(Reg::Rax, 0, Reg::R10);

    // Save block start (rax) for the return value.
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // overwrite data start slot

    // Copy digits: dst = new+8, src = R9, count = R10.
    code.add_r_imm8(Reg::Rax, 8); // data start of new string
    code.mov_r32_imm32(Reg::R11, 0); // i = 0
    let copy_loop = code.label();
    code.bind_label(copy_loop);
    code.cmp_rr(Reg::R11, Reg::R10);
    let copy_done = code.label();
    code.jcc_label(0x8D, copy_done); // jge
    code.movzx_byte(Reg::R12, Reg::R9, 0); // src[i]
    code.mov_mem_r8(Reg::Rax, 0, Reg::R12); // dst[i]
    code.add_r_imm8(Reg::R9, 1);
    code.add_r_imm8(Reg::Rax, 1);
    code.add_r_imm8(Reg::R11, 1);
    code.jmp_label(copy_loop);

    code.bind_label(copy_done);
    // Return saved block start pointer.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();
}

/// `rt_str_from_bool(value) -> Str`
/// (value at [rbp + 16]): produce `"true"` or `"false"`.
///
/// Strategy: allocate a 4-byte or 5-byte string via `rt_str_alloc`, then
/// write each byte directly to the data region (offset +8 from the block
/// start). This avoids repeated calls to `rt_str_set_byte` and keeps the
/// stack management simple.
fn emit_str_from_bool(code: &mut Code) {
    prologue(code);
    code.sub_rsp(8); // [rbp-8] = saved string ptr

    // rax = value.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.test_rr(Reg::Rax, Reg::Rax);
    let emit_false = code.label();
    code.jcc_label(0x84, emit_false); // je (false)

    // true: allocate 4 bytes.
    code.sub_rsp(8);
    code.mov_r32_imm32(Reg::Rax, 4);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    // rax = new string ptr. Write 't','r','u','e' at data offsets 8-11.
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // save
    code.mov_mem_imm8(Reg::Rax, 8, b't');
    code.mov_mem_imm8(Reg::Rax, 9, b'r');
    code.mov_mem_imm8(Reg::Rax, 10, b'u');
    code.mov_mem_imm8(Reg::Rax, 11, b'e');
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // return ptr
    code.add_rsp(8);
    code.leave_ret();

    code.bind_label(emit_false);
    // false: allocate 5 bytes.
    code.sub_rsp(8);
    code.mov_r32_imm32(Reg::Rax, 5);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    // rax = new string ptr. Write 'f','a','l','s','e' at offsets 8-12.
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // save
    code.mov_mem_imm8(Reg::Rax, 8, b'f');
    code.mov_mem_imm8(Reg::Rax, 9, b'a');
    code.mov_mem_imm8(Reg::Rax, 10, b'l');
    code.mov_mem_imm8(Reg::Rax, 11, b's');
    code.mov_mem_imm8(Reg::Rax, 12, b'e');
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // return ptr
    code.add_rsp(8);
    code.leave_ret();
}
// ===========================================================================
// Networking services (Session 67)
// ===========================================================================

// BSS constants for networking (defined at file top as NET_*)

/// `rt_net_wsa_startup() -> Int`: Load ws2_32.dll, resolve function pointers, call WSAStartup.
/// Returns 0 on success, -1 on error.
fn emit_net_wsa_startup(code: &mut Code) {
    prologue(code);
    // Session 133: serialize first-time initialization. The init sequence
    // stages the ws2_32 entry-point names and the WSADATA block in the shared
    // `recv_buf`, so two threads that both enter before `NET_INIT_FLAG` is set
    // can overwrite each other's names while the other is still calling
    // GetProcAddress. That stores null function pointers, and the next call
    // through the table segfaults (observed with 8 threads and implicit
    // net_init from http_send). The runtime spin lock (the allocator's) makes
    // the whole sequence one-time and atomic; the second thread sees the flag
    // set and takes the `already` path.
    rt_lock_acquire(code);
    // Check if already initialized
    let already = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, already); // jnz

    // Load ws2_32.dll if not already loaded
    let have_dll = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_DLL_HANDLE));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, have_dll); // jnz

    // Write "ws2_32.dll\0" to temp area in recv_buf
    // NET_RECV_BUF is used as temp during init (safe: no active sockets yet)
    let dll_name_off = NET_RECV_BUF;
    code.movabs(Reg::Rax, u64::from_le_bytes(*b"ws2_32.d"));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(dll_name_off));
    code.movabs(Reg::Rax, 0x0000_0000_0000_6C6Cu64); // "ll\0..."
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(dll_name_off + 8));
    // LoadLibraryA(&dll_name)
    code.lea_r_rip(Reg::Rcx, PatchKind::Bss(dll_name_off));
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(32)); // LoadLibraryA
    code.add_rsp(32);
    code.test_rr(Reg::Rax, Reg::Rax);
    let dll_fail = code.label();
    code.jcc_label(0x84, dll_fail); // jz: LoadLibraryA failed
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(NET_DLL_HANDLE));

    code.bind_label(have_dll);

    // Resolve 15 function pointers from ws2_32.dll
    // Names go into recv_buf temp area (offsets 0..320, 20 bytes each)
    // Function pointers go into NET_FUNC_TABLE (17 * 8 = 136 bytes)
    // We'll resolve 15 unique functions, then copy htons to ntohs slot

    let names: [&[u8]; 16] = [
        b"WSAStartup\0",
        b"WSACleanup\0",
        b"WSAGetLastError",
        b"WSASocketA\0\0",
        b"connect\0\0\0",
        b"bind\0\0\0\0",
        b"listen\0\0\0\0",
        b"accept\0\0\0\0",
        b"send\0\0\0\0\0",
        b"recv\0\0\0\0\0",
        b"closesocket\0",
        b"shutdown\0\0\0",
        b"getaddrinfo\0",
        b"freeaddrinfo\0",
        b"gethostname\0",
        b"htons\0\0\0\0",
    ];

    let name_size: u32 = 20;
    // Write each name and resolve it
    for (i, name_bytes) in names.iter().enumerate() {
        let name_off = NET_RECV_BUF + (i as u32) * name_size;
        // Write name in 8-byte chunks
        for chunk_off in (0..name_bytes.len()).step_by(8) {
            let mut buf = [0u8; 8];
            let end = (chunk_off + 8).min(name_bytes.len());
            buf[..end - chunk_off].copy_from_slice(&name_bytes[chunk_off..end]);
            code.movabs(Reg::Rax, u64::from_le_bytes(buf));
            code.mov_rip_r(Reg::Rax, PatchKind::Bss(name_off + chunk_off as u32));
        }
        // GetProcAddress(dll_handle, &name)
        code.mov_r_rip(Reg::Rcx, PatchKind::Bss(NET_DLL_HANDLE));
        code.lea_r_rip(Reg::Rdx, PatchKind::Bss(name_off));
        code.sub_rsp(32);
        code.call_rip(PatchKind::Iat(33)); // GetProcAddress
        code.add_rsp(32);
        // Store result
        let slot = NET_FUNC_TABLE + (i as u32) * 8;
        code.mov_rip_r(Reg::Rax, PatchKind::Bss(slot));
    }

    // Slot 16 (ntohs) = copy from slot 15 (htons) — they're the same function
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 15 * 8));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 16 * 8));

    // Session 125: the extended table — WSASetLastError (so resolver
    // failures are visible through net_last_error), getsockopt, sendto and
    // recvfrom (UDP datagram send/receive). The names stage in recv_buf
    // after the 16 base names (the table slots are what matter later).
    let extra_names: [&[u8]; 4] = [
        b"WSASetLastError\0",
        b"getsockopt\0\0\0\0\0\0",
        b"sendto\0\0\0\0\0\0\0\0\0\0",
        b"recvfrom\0\0\0\0\0\0\0\0",
    ];
    for (i, name_bytes) in extra_names.iter().enumerate() {
        let name_off = NET_RECV_BUF + (names.len() as u32 + i as u32) * name_size;
        for chunk_off in (0..name_bytes.len()).step_by(8) {
            let mut buf = [0u8; 8];
            let end = (chunk_off + 8).min(name_bytes.len());
            buf[..end - chunk_off].copy_from_slice(&name_bytes[chunk_off..end]);
            code.movabs(Reg::Rax, u64::from_le_bytes(buf));
            code.mov_rip_r(Reg::Rax, PatchKind::Bss(name_off + chunk_off as u32));
        }
        code.mov_r_rip(Reg::Rcx, PatchKind::Bss(NET_DLL_HANDLE));
        code.lea_r_rip(Reg::Rdx, PatchKind::Bss(name_off));
        code.sub_rsp(32);
        code.call_rip(PatchKind::Iat(33)); // GetProcAddress
        code.add_rsp(32);
        let slot = NET_FUNC_TABLE2 + (i as u32) * 8;
        code.mov_rip_r(Reg::Rax, PatchKind::Bss(slot));
    }

    // Call WSAStartup(MAKEWORD(2,2), &wsadata)
    // WSADATA is 408 bytes, stored at NET_RECV_BUF as temp
    // Already cleared (zero-init BSS)
    let wsadata_off = NET_RECV_BUF;
    code.lea_r_rip(Reg::Rdx, PatchKind::Bss(wsadata_off)); // lpWSAData
    code.mov_r32_imm32(Reg::Rcx, 0x0202); // MAKEWORD(2,2)
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE)); // WSAStartup ptr
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);

    // Check result (WSAStartup returns 0 on success, non-zero on error)
    code.test_rr(Reg::Rax, Reg::Rax);
    let wsa_fail = code.label();
    code.jcc_label(0x85, wsa_fail); // jnz: jump on error (non-zero return)

    // Mark initialized
    code.movabs(Reg::Rax, 1);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));

    code.bind_label(already);
    rt_lock_release(code);
    code.xor_rr32(Reg::Rax, Reg::Rax); // return 0
    code.leave_ret();

    // WSAStartup failed
    code.bind_label(wsa_fail);
    rt_lock_release(code);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64); // -1
    code.leave_ret();

    // LoadLibraryA failed
    code.bind_label(dll_fail);
    rt_lock_release(code);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFEu64); // -2
    code.leave_ret();
}

/// `rt_net_wsa_cleanup() -> Int`: WSACleanup. Returns 0 on success.
fn emit_net_wsa_cleanup(code: &mut Code) {
    prologue(code);
    let skip = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, skip); // jz: not initialized
    // WSACleanup()
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 8)); // slot 1 = WSACleanup
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG)); // clear flag
    code.bind_label(skip);
    code.xor_rr32(Reg::Rax, Reg::Rax); // return 0
    code.leave_ret();
}

/// `rt_net_wsa_last_error() -> Str`: Return WSAGetLastError as a string.
fn emit_net_wsa_last_error(code: &mut Code) {
    prologue(code);
    // Before WSAStartup the ws2_32 table is still null, so calling the
    // WSAGetLastError slot would fault. Report 0 instead: that is what
    // WSAGetLastError itself returns when no error has been recorded, the
    // same fixed result the Linux implementation returns, and the value the
    // surrounding runtime uses for "not initialized" (`net_socket` answers
    // -1, `net_wsa_cleanup` answers 0).
    let skip = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, skip); // jz: WSA not initialized -> no error to report
    // WSAGetLastError() -> int (intrinsic returns Int)
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 16)); // slot 2
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.bind_label(skip);
    // Return the integer error code directly
    code.leave_ret();
}

/// `rt_net_wsa_set_last_error(code) -> Int`: set the calling thread's
/// Winsock error code.
///
/// `closesocket` clears the thread's last-error, so a helper that has to
/// close a failed socket after reading the reason republishes it through
/// `WSASetLastError` here instead of losing it. Returns 0.
fn emit_net_wsa_set_last_error(code: &mut Code) {
    prologue(code);
    // Not initialized: the extended ws2_32 table is still null, so report
    // the no-op instead of calling through a null pointer.
    let skip = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, skip); // jz: not initialized
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // code
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE2)); // WSASetLastError
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.bind_label(skip);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
}

/// `rt_net_socket(af, ty, proto) -> Int`: WSASocketA. Returns socket handle.
fn emit_net_socket(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> clean error
    code.mov_r_mem(Reg::R10, Reg::Rbp, 16); // af
    code.mov_r_mem(Reg::R11, Reg::Rbp, 24); // type
    code.mov_r_mem(Reg::R12, Reg::Rbp, 32); // protocol
    // WSASocketA(af, type, protocol, NULL, 0, 0)
    code.mov_rr(Reg::Rcx, Reg::R10); // af
    code.mov_rr(Reg::Rdx, Reg::R11); // type
    code.mov_rr(Reg::R8, Reg::R12); // protocol
    code.xor_rr32(Reg::R9, Reg::R9); // lpProtocolInfo = NULL
    // Stack args: g = 0, flags = 0
    code.sub_rsp(48); // 32 shadow + 16 for 2 stack args
    code.mov_mem_imm32(Reg::Rsp, 32, 0); // g = 0
    code.mov_mem_imm32(Reg::Rsp, 40, 0); // flags = 0
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 24)); // WSASocketA
    code.call_rax();
    code.add_rsp(48);
    code.leave_ret();
    // Not initialized: return INVALID_SOCKET (-1) instead of faulting.
    code.bind_label(ninit);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
}

/// `rt_net_connect(sock, addr, port) -> Int`: connect the socket to
/// `addr`, which may be an IPv4 literal (`"127.0.0.1"`) or a host name
/// (`"example.com"`).
///
/// Resolution goes through Winsock's `getaddrinfo`, the same resolver the
/// `rt_net_getaddrinfo` intrinsic and `stdlib/tls.mink` already use, so
/// hostname-based plain TCP and HTTP work — not just dotted quads. A
/// resolver failure is explicit: the call returns -1 and reports the
/// `getaddrinfo` code through `net_last_error()` via `WSASetLastError`,
/// rather than connecting to a bogus address. Returns 0 on success and -1
/// on any failure.
fn emit_net_connect(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> clean error
    // Frame (112 bytes): [rbp-8]=cstr, [rbp-16]=addrinfo list,
    // [rbp-24]=addr Str ptr, [rbp-32]=sock, [rbp-40]=port (then the
    // connect result), [rbp-48]=getaddrinfo code,
    // [rbp-64..-49]=sockaddr_in, [rbp-112..-65]=ADDRINFOA hints.
    code.sub_rsp(112);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // sock
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24); // addr Str ptr
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 32); // port
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax);

    // cstr = rt_to_cstr(addr) — getaddrinfo needs a NUL-terminated name.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.sub_rsp(8);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::ToCstr));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);

    // Hints: ai_flags 0, ai_family AF_INET, ai_socktype SOCK_STREAM,
    // ai_protocol IPPROTO_TCP, ai_addrlen 0 (same shape as the
    // rt_net_getaddrinfo intrinsic builds).
    code.xor_rr32(Reg::R10, Reg::R10);
    for off in 0..6 {
        code.mov_mem_r(Reg::Rbp, -112 + off * 8, Reg::R10);
    }
    code.movabs(Reg::R10, (1u64 << 32) | 2); // ai_socktype | ai_family
    code.mov_mem_r(Reg::Rbp, -108, Reg::R10);
    code.movabs(Reg::R10, 6); // ai_protocol | a zero ai_addrlen
    code.mov_mem_r(Reg::Rbp, -100, Reg::R10);

    // getaddrinfo(cstr, NULL, &hints, &result)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.lea_r_mem(Reg::R8, Reg::Rbp, -112);
    code.lea_r_mem(Reg::R9, Reg::Rbp, -16);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 96));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // getaddrinfo code
    let resolver_failed = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, resolver_failed); // jnz — resolution failed
    code.mov_r_mem(Reg::R9, Reg::Rbp, -16);
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, resolver_failed); // jz — no result
    code.mov_r_mem(Reg::R9, Reg::R9, 32); // -> ai_addr
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, resolver_failed);

    // Copy the resolved sockaddr_in (16 bytes) into the frame.
    code.mov_r_mem(Reg::R10, Reg::R9, 0);
    code.mov_mem_r(Reg::Rbp, -64, Reg::R10);
    code.mov_r_mem(Reg::R10, Reg::R9, 8);
    code.mov_mem_r(Reg::Rbp, -56, Reg::R10);

    // sin_port = htons(port) (sockaddr_in offset 2). The resolved
    // sockaddr already carries the family and address; merge the port into
    // bits 16..31 of the first word without disturbing the rest (a plain
    // 8-byte store at offset 2 would clobber the address bytes).
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 15 * 8));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -64); // first sockaddr word
    code.movabs(Reg::R11, 0xFFFF_FFFF_0000_FFFFu64); // keep family + addr
    code.and_rr(Reg::R10, Reg::R11);
    code.movabs(Reg::R11, 0xFFFFu64);
    code.and_rr(Reg::Rax, Reg::R11); // port only
    code.shl_r_imm8(Reg::Rax, 16);
    code.or_rr(Reg::R10, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -64, Reg::R10);

    // connect(sock, &sockaddr_in, 16)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.lea_r_mem(Reg::Rdx, Reg::Rbp, -64);
    code.movabs(Reg::R8, 16);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 32));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax); // connect result (port is spent)

    // freeaddrinfo(result); rt_free_cstr(cstr)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 104));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.sub_rsp(8);
    code.u8(0x51); // push rcx
    code.call_patch(PatchKind::RuntimeService(RuntimeService::FreeCstr));
    code.add_rsp(16);

    // Return 0 on success, -1 on connect failure.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    let ok = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ok);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
    code.bind_label(ok);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();

    // Resolution failed: publish the resolver code through
    // WSASetLastError so net_last_error() is meaningful, release the
    // c-string, and return -1.
    code.bind_label(resolver_failed);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE2));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.sub_rsp(8);
    code.u8(0x51); // push rcx
    code.call_patch(PatchKind::RuntimeService(RuntimeService::FreeCstr));
    code.add_rsp(16);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();

    // Not initialized: clean -1 instead of faulting.
    code.bind_label(ninit);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
}

/// `rt_net_bind(sock, addr, port) -> Int`: Bind to IPv4 address.
fn emit_net_bind(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> clean error
    code.sub_rsp(64);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // sock
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // addr ptr
    // Store port at [rbp-56] (outside sockaddr_in to avoid overwrite)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 32);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rax); // port

    // Zero-init sockaddr_in (16 bytes at [rbp-40])
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax);
    code.mov_r32_imm32(Reg::Rax, 2);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax); // AF_INET

    // Parse IP: build sin_addr as single 32-bit value in R8
    code.xor_rr32(Reg::R8, Reg::R8); // accumulator = 0
    code.mov_r_mem(Reg::R10, Reg::Rbp, -24);
    code.add_r_imm8(Reg::R10, 8); // skip len prefix
    // Compute end-of-string pointer for bounds checking.
    code.mov_r_mem(Reg::R12, Reg::Rbp, -24);
    code.mov_r_mem(Reg::R11, Reg::R12, 0); // R11 = string length
    code.add_r_imm8(Reg::R12, 8);
    code.add_rr(Reg::R12, Reg::R11); // R12 = end_ptr
    for octet in 0..4u32 {
        let done_label = code.label();
        code.xor_rr32(Reg::R9, Reg::R9); // octet value = 0
        // Bounds check
        code.cmp_rr(Reg::R10, Reg::R12);
        code.jcc_label(0x83, done_label); // jae
        let digit_loop = code.label();
        code.bind_label(digit_loop);
        code.movzx_byte(Reg::R11, Reg::R10, 0); // R11 = byte
        code.test_rr(Reg::R11, Reg::R11);
        code.jcc_label(0x84, done_label);
        code.cmp_r_imm8(Reg::R11, 0x2E);
        code.jcc_label(0x84, done_label);
        code.sub_r_imm32(Reg::R11, '0' as u32); // R11 = digit
        code.mov_r32_imm32(Reg::Rax, 10);
        code.mul_r(Reg::R9); // RAX = 10 * R9
        code.mov_rr(Reg::R9, Reg::Rax);
        code.add_rr(Reg::R9, Reg::R11);
        code.add_r_imm8(Reg::R10, 1);
        // Bounds check after advancing
        code.cmp_rr(Reg::R10, Reg::R12);
        code.jcc_label(0x83, done_label); // jae
        code.jmp_label(digit_loop);
        code.bind_label(done_label);
        code.add_r_imm8(Reg::R10, 1);
        // Shift octet into correct position for network byte order
        if octet > 0 {
            code.shl_r_imm8(Reg::R9, (octet * 8) as u8);
        }
        code.add_rr(Reg::R8, Reg::R9);
    }
    // Save sin_addr before htons (R8 is volatile, clobbered by call)
    code.mov_mem_r(Reg::Rbp, -8, Reg::R8);
    // htons(port) — port stored at [rbp-56]
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 15 * 8));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    // RAX = htons result. Restore sin_addr from spill slot.
    code.mov_r_mem(Reg::R8, Reg::Rbp, -8);
    // Store sin_port then sin_addr
    code.mov_mem_r(Reg::Rbp, -38, Reg::Rax); // sin_port
    code.mov_mem_r(Reg::Rbp, -36, Reg::R8); // sin_addr

    // bind(sock, &addr, 16)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.lea_r_mem(Reg::Rdx, Reg::Rbp, -40);
    code.movabs(Reg::R8, 16);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 40)); // bind
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.test_rr(Reg::Rax, Reg::Rax);
    let ok = code.label();
    code.jcc_label(0x84, ok); // jz: jump if zero (success)
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
    code.bind_label(ok);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
    // Not initialized: clean -1 instead of faulting.
    code.bind_label(ninit);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
}

/// `rt_net_listen(sock, backlog) -> Int`: Start listening.
fn emit_net_listen(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> clean error
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // sock
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, 24); // backlog
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 48)); // listen
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.test_rr(Reg::Rax, Reg::Rax);
    let ok = code.label();
    code.jcc_label(0x84, ok);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
    code.bind_label(ok);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
    // Not initialized: clean -1 instead of faulting.
    code.bind_label(ninit);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
}

/// `rt_net_accept(sock) -> Int`: Accept connection. Returns new socket or -1.
fn emit_net_accept(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> clean error
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // sock
    code.xor_rr32(Reg::Rdx, Reg::Rdx); // addr = NULL
    code.xor_rr32(Reg::R8, Reg::R8); // addrlen = NULL
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 56)); // accept
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    // accept returns INVALID_SOCKET (-1) on error
    code.cmp_r_imm32(Reg::Rax, 0xFFFF_FFFFu32);
    let ok = code.label();
    code.jcc_label(0x85, ok); // jne: valid socket
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
    code.bind_label(ok);
    code.leave_ret();
    // Not initialized: clean -1 instead of faulting.
    code.bind_label(ninit);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
}

/// `rt_net_send(sock, data) -> Int`: Send data. Returns bytes sent or -1.
fn emit_net_send(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> clean error
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // sock
    // data is a Str: [len:8][bytes...] at [rbp+24]
    code.mov_r_mem(Reg::R10, Reg::Rbp, 24); // data ptr
    code.lea_r_mem(Reg::Rdx, Reg::R10, 8); // data+8 = byte array
    code.mov_r_mem(Reg::R8, Reg::R10, 0); // length (first 8 bytes of Str)
    code.xor_rr32(Reg::R9, Reg::R9); // flags = 0
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 64)); // send
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.cdqe(); // sign-extend EAX to RAX (send returns int)
    // send returns bytes sent on success, SOCKET_ERROR on failure
    code.cmp_r_imm32(Reg::Rax, 0xFFFF_FFFFu32);
    let ok = code.label();
    code.jcc_label(0x85, ok);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
    code.bind_label(ok);
    code.leave_ret();
    // Not initialized: clean -1 instead of faulting.
    code.bind_label(ninit);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
}

/// `rt_net_recv(sock, maxlen) -> Str`: receive into a fresh owned Str.
///
/// Session 133: the destination is the allocation itself, never the shared
/// `recv_buf`. Two threads receiving concurrently used to overwrite each
/// other's bytes between `recv` and the copy (wrong payloads under concurrent
/// HTTP), and a `maxlen` of 4096 wrote 8 bytes past the 4096-byte BSS scratch
/// buffer. Allocating `maxlen` up front and writing the actual byte count into
/// the length prefix removes both: every call owns its destination and the
/// receive cannot run past the block.
fn emit_net_recv(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> empty Str
    // Frame: [rbp-8] = bytes received, [rbp-16] = Str ptr, [rbp-24] = maxlen
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24); // maxlen
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    let empty = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x8E, empty); // jle: no positive request -> empty Str

    // StrAlloc(maxlen): the block itself is the receive destination.
    code.sub_rsp(8);
    code.u8(0x50); // push rax (maxlen)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);

    // recv(sock, str+8, maxlen, 0)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // sock
    code.mov_rr(Reg::Rdx, Reg::Rax);
    code.add_r_imm8(Reg::Rdx, 8); // skip length prefix
    code.mov_r_mem(Reg::R8, Reg::Rbp, -24); // maxlen
    code.xor_rr32(Reg::R9, Reg::R9); // flags = 0
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 72)); // recv
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.cdqe(); // sign-extend EAX to RAX (recv returns int)
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);

    // Length prefix = bytes actually received (0 on close or error).
    let positive = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x8F, positive); // jg
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.bind_label(positive);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rcx, 0, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();

    // Empty/error and not-initialized paths: an owned zero-length Str.
    code.bind_label(empty);
    code.sub_rsp(8);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.leave_ret();

    code.bind_label(ninit);
    code.sub_rsp(8);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.leave_ret();
}

/// `rt_net_close(sock) -> Int`: Close socket. Returns 0 on success.
fn emit_net_close(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> clean error
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // sock
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 80)); // closesocket
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    // closesocket returns 0 on success
    code.test_rr(Reg::Rax, Reg::Rax);
    let ok = code.label();
    code.jcc_label(0x84, ok);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
    code.bind_label(ok);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
    // Not initialized: clean -1 instead of faulting.
    code.bind_label(ninit);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
}

/// `rt_net_shutdown(sock, how) -> Int`: Shutdown socket.
fn emit_net_shutdown(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> clean error
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // sock
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, 24); // how
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 88)); // shutdown
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.test_rr(Reg::Rax, Reg::Rax);
    let ok = code.label();
    code.jcc_label(0x84, ok);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
    code.bind_label(ok);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
    // Not initialized: clean -1 instead of faulting.
    code.bind_label(ninit);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
}

/// Decimal-digit count of the byte in R10, accumulated in R11.
fn ipv4_digits_of(code: &mut Code) {
    code.add_r_imm8(Reg::R11, 1);
    let one = code.label();
    code.cmp_r_imm32(Reg::R10, 10);
    code.jcc_label(0x82, one); // jb
    code.add_r_imm8(Reg::R11, 1);
    code.cmp_r_imm32(Reg::R10, 100);
    code.jcc_label(0x82, one);
    code.add_r_imm8(Reg::R11, 1);
    code.bind_label(one);
}

/// Write the decimal form of the byte in R10 (no leading zeros) at R8 and
/// advance R8 over the digits written.
fn ipv4_write_digits(code: &mut Code) {
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // hundreds
    let h_loop = code.label();
    let h_done = code.label();
    code.bind_label(h_loop);
    code.cmp_r_imm32(Reg::R10, 100);
    code.jcc_label(0x82, h_done); // jb
    code.sub_r_imm32(Reg::R10, 100);
    code.add_r_imm8(Reg::Rcx, 1);
    code.jmp_label(h_loop);
    code.bind_label(h_done);
    code.xor_rr32(Reg::Rdx, Reg::Rdx); // tens
    let t_loop = code.label();
    let t_done = code.label();
    code.bind_label(t_loop);
    code.cmp_r_imm32(Reg::R10, 10);
    code.jcc_label(0x82, t_done); // jb
    code.sub_r_imm32(Reg::R10, 10);
    code.add_r_imm8(Reg::Rdx, 1);
    code.jmp_label(t_loop);
    code.bind_label(t_done);
    // A leading digit forces the next one out, so 105 keeps its zero.
    let no_hundreds = code.label();
    let units = code.label();
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, no_hundreds); // jz
    code.add_r_imm8(Reg::Rcx, b'0');
    code.mov_mem_r8(Reg::R8, 0, Reg::Rcx);
    code.add_r_imm8(Reg::R8, 1);
    code.add_r_imm8(Reg::Rdx, b'0');
    code.mov_mem_r8(Reg::R8, 0, Reg::Rdx);
    code.add_r_imm8(Reg::R8, 1);
    code.jmp_label(units);
    code.bind_label(no_hundreds);
    let no_tens = code.label();
    code.test_rr(Reg::Rdx, Reg::Rdx);
    code.jcc_label(0x84, no_tens); // jz
    code.add_r_imm8(Reg::Rdx, b'0');
    code.mov_mem_r8(Reg::R8, 0, Reg::Rdx);
    code.add_r_imm8(Reg::R8, 1);
    code.bind_label(no_tens);
    code.bind_label(units);
    code.add_r_imm8(Reg::R10, b'0');
    code.mov_mem_r8(Reg::R8, 0, Reg::R10);
    code.add_r_imm8(Reg::R8, 1);
}

/// `rt_net_sendto(sock, data, addr, port) -> Int`: send one datagram to
/// `addr`:`port` without connecting the socket first.
///
/// `addr` may be an IPv4 literal or a host name: the resolution runs through
/// Winsock's `getaddrinfo` with UDP hints, exactly like `rt_net_connect`. The
/// result is the number of bytes sent, or -1; a failure reason is always
/// visible through `net_last_error` (the resolver code is republished through
/// `WSASetLastError`, so a bad name is never mistaken for a send failure on a
/// valid socket).
///
/// Frame (192 bytes): [rbp-8] cstr, [rbp-16] addrinfo list, [rbp-24] addr Str
/// pointer, [rbp-32] sock, [rbp-40] port, [rbp-48] getaddrinfo code,
/// [rbp-56] data Str pointer, [rbp-64] data length, [rbp-72] sendto result,
/// [rbp-128..-113] the resolved sockaddr_in, [rbp-176..-129] the ADDRINFOA
/// hints.
fn emit_net_sendto(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> clean error
    code.sub_rsp(192);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // sock
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24); // data Str pointer
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // data length
    code.mov_mem_r(Reg::Rbp, -64, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 32); // addr Str pointer
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 40); // port
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax);

    // cstr = rt_to_cstr(addr) — getaddrinfo needs a NUL-terminated name.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.sub_rsp(8);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::ToCstr));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);

    // Hints: ai_flags 0, ai_family AF_INET, ai_socktype SOCK_DGRAM,
    // ai_protocol IPPROTO_UDP, ai_addrlen 0.
    code.xor_rr32(Reg::R10, Reg::R10);
    for off in 0..6 {
        code.mov_mem_r(Reg::Rbp, -176 + off * 8, Reg::R10);
    }
    code.movabs(Reg::R10, (2u64 << 32) | 2); // ai_socktype | ai_family
    code.mov_mem_r(Reg::Rbp, -172, Reg::R10); // offsets 4..11
    code.movabs(Reg::R10, 17); // ai_protocol | a zero ai_addrlen
    code.mov_mem_r(Reg::Rbp, -164, Reg::R10); // offsets 12..19

    // getaddrinfo(cstr, NULL, &hints, &result)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.lea_r_mem(Reg::R8, Reg::Rbp, -176);
    code.lea_r_mem(Reg::R9, Reg::Rbp, -16);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 96));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // getaddrinfo code
    let resolver_failed = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, resolver_failed); // jnz — resolution failed
    code.mov_r_mem(Reg::R9, Reg::Rbp, -16);
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, resolver_failed); // jz — no result
    code.mov_r_mem(Reg::R9, Reg::R9, 32); // -> ai_addr
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, resolver_failed);

    // Copy the resolved sockaddr_in (16 bytes) into the frame.
    code.mov_r_mem(Reg::R10, Reg::R9, 0);
    code.mov_mem_r(Reg::Rbp, -128, Reg::R10);
    code.mov_r_mem(Reg::R10, Reg::R9, 8);
    code.mov_mem_r(Reg::Rbp, -120, Reg::R10);

    // sin_port = htons(port), merged into bits 16..31 of the first word so
    // the family and address bytes survive.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 15 * 8));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -128); // first sockaddr word
    code.movabs(Reg::R11, 0xFFFF_FFFF_0000_FFFFu64); // keep family + addr
    code.and_rr(Reg::R10, Reg::R11);
    code.movabs(Reg::R11, 0xFFFFu64);
    code.and_rr(Reg::Rax, Reg::R11); // port only
    code.shl_r_imm8(Reg::Rax, 16);
    code.or_rr(Reg::R10, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -128, Reg::R10);

    // sendto(sock, data + 8, data_len, 0, &sockaddr_in, 16)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32); // sock
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -56); // data Str pointer
    code.add_r_imm8(Reg::Rdx, 8); // byte array past the length prefix
    code.mov_r_mem(Reg::R8, Reg::Rbp, -64); // length
    code.xor_rr32(Reg::R9, Reg::R9); // flags = 0
    code.sub_rsp(48); // 32 shadow + 16 for the two stack arguments
    code.lea_r_mem(Reg::Rax, Reg::Rbp, -128);
    code.mov_mem_r(Reg::Rsp, 32, Reg::Rax); // to
    code.mov_mem_imm32(Reg::Rsp, 40, 16); // tolen
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE2 + 16)); // sendto
    code.call_rax();
    code.add_rsp(48);
    code.cdqe(); // sign-extend EAX to RAX (sendto returns int)
    code.mov_mem_r(Reg::Rbp, -72, Reg::Rax);

    // freeaddrinfo(result); rt_free_cstr(cstr)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 104));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.sub_rsp(8);
    code.u8(0x51); // push rcx
    code.call_patch(PatchKind::RuntimeService(RuntimeService::FreeCstr));
    code.add_rsp(16);

    // sendto returns bytes sent, or SOCKET_ERROR (-1) — already sign
    // extended, so the value passes through unchanged.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -72);
    code.leave_ret();

    // Resolution failed: publish the resolver code through WSASetLastError,
    // release the c-string, and return -1.
    code.bind_label(resolver_failed);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE2));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.sub_rsp(8);
    code.u8(0x51); // push rcx
    code.call_patch(PatchKind::RuntimeService(RuntimeService::FreeCstr));
    code.add_rsp(16);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();

    // Not initialized: clean -1 instead of faulting.
    code.bind_label(ninit);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
}

/// `rt_net_recvfrom(sock, maxlen) -> Str`: receive one datagram on a socket
/// that was never connected, and record its sender in
/// [`NET_SENDER_SOCKADDR`] for `rt_net_sender_ip` / `rt_net_sender_port`.
///
/// `maxlen` is the receive buffer, exactly as with `rt_net_recv`: a
/// non-positive request returns an owned empty Str without waiting, and a
/// larger request allocates up to the largest IPv4 UDP payload (65,507
/// bytes). The allocation itself is the receive destination, so there is no
/// shared runtime scratch and concurrent receives cannot see each other's
/// bytes. Winsock does not truncate a datagram that does not fit: a too-small
/// `maxlen` fails with WSAEMSGSIZE, which surfaces as an owned empty Str with
/// `net_last_error` holding 10040.
///
/// Frame (48 bytes): [rbp-8] bytes received, [rbp-16] the returned Str,
/// [rbp-24] the 4-byte `fromlen` written by `recvfrom`, [rbp-32] the
/// effective `maxlen`.
fn emit_net_recvfrom(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> empty Str
    code.sub_rsp(48);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24); // maxlen
    // No positive request: an owned empty Str, with no receive and no wait —
    // the same rule `rt_net_recv` follows.
    let empty = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x8E, empty); // jle
    // Cap at the largest IPv4 UDP payload; a larger request buys nothing and
    // must not become an unbounded allocation.
    code.cmp_r_imm32(Reg::Rax, NET_DATAGRAM_MAX);
    let fits = code.label();
    code.jcc_label(0x86, fits); // jbe
    code.mov_r32_imm32(Reg::Rax, NET_DATAGRAM_MAX);
    code.bind_label(fits);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // effective maxlen

    // StrAlloc(maxlen): the block itself is the receive destination.
    code.sub_rsp(8);
    code.u8(0x50); // push rax (maxlen)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);

    // fromlen = 16 (a 4-byte field the callee updates).
    code.mov_mem_imm32(Reg::Rbp, -24, 16);

    // recvfrom(sock, str + 8, maxlen, 0, &sender, &fromlen)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // sock
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // Str ptr
    code.add_r_imm8(Reg::Rdx, 8); // skip the length prefix
    code.mov_r_mem(Reg::R8, Reg::Rbp, -32); // maxlen
    code.xor_rr32(Reg::R9, Reg::R9); // flags = 0
    code.sub_rsp(48); // 32 shadow + 16 for the two stack arguments
    code.lea_r_rip(Reg::Rax, PatchKind::Bss(NET_SENDER_SOCKADDR));
    code.mov_mem_r(Reg::Rsp, 32, Reg::Rax); // from (the address, not its contents)
    code.lea_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.mov_mem_r(Reg::Rsp, 40, Reg::Rax); // fromlen
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE2 + 24)); // recvfrom
    code.call_rax();
    code.add_rsp(48);
    code.cdqe(); // sign-extend EAX to RAX (recvfrom returns int)
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // SOCKET_ERROR is a zero-length result, never garbage bytes.
    let got_data = code.label();
    code.cmp_r_imm32(Reg::Rax, 0xFFFF_FFFFu32);
    code.jcc_label(0x85, got_data); // jne: not SOCKET_ERROR
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.bind_label(got_data);
    // The allocation is the destination: record the datagram's actual length
    // (zero for an error or a zero-length datagram) and return it.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // Str ptr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_mem_r(Reg::Rcx, 0, Reg::Rax); // length prefix
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();

    // Empty/error and not-initialized paths: an owned zero-length Str.
    code.bind_label(empty);
    code.sub_rsp(8); // alignment padding
    code.xor_rr32(Reg::Rax, Reg::Rax); // length = 0
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.leave_ret();

    // Not initialized: an owned empty Str instead of a fault.
    code.bind_label(ninit);
    code.sub_rsp(8); // alignment padding
    code.xor_rr32(Reg::Rax, Reg::Rax); // length = 0
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.leave_ret();
}

/// `rt_net_sender_port() -> Int`: host-order port of the last datagram sender,
/// or -1 when `rt_net_recvfrom` has not received one yet.
///
/// `recvfrom` writes `sin_port` in network order, so bits 16..31 of the cell's
/// first word are the port as stored; `ntohs` converts it exactly like every
/// other network-order value in this file.
fn emit_net_sender_port(code: &mut Code) {
    prologue(code);
    // The first eight bytes of the cell ARE the sin_family/sin_port word —
    // loading it needs no second indirection.
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_SENDER_SOCKADDR));
    code.test_rr(Reg::Rax, Reg::Rax);
    let none = code.label();
    code.jcc_label(0x84, none); // jz — zeroed cell: no datagram yet
    code.shr_r_imm8(Reg::Rax, 16);
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 16 * 8)); // ntohs
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.leave_ret();
    code.bind_label(none);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
}

/// `rt_net_sender_ip() -> Str`: dotted-quad address of the last datagram
/// sender, or an owned empty Str when none was received. IPv4 only, matching
/// the AF_INET-only socket API.
///
/// Frame (16 bytes): [rbp-8] the allocated Str base, kept across the digit
/// writes that advance RAX into the data area.
fn emit_net_sender_ip(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16);
    let none = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_SENDER_SOCKADDR));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, none); // jz — zeroed cell: no datagram yet

    // Length: the four octets' decimal forms plus three dots. The address
    // bytes start after sin_family and sin_port.
    code.xor_rr32(Reg::R11, Reg::R11);
    for i in 0..4 {
        code.lea_r_rip(Reg::R10, PatchKind::Bss(NET_SENDER_SOCKADDR));
        code.movzx_byte(Reg::R10, Reg::R10, 4 + i);
        ipv4_digits_of(code);
    }
    code.mov_rr(Reg::R8, Reg::R11);
    code.add_r_imm8(Reg::R8, 3);
    code.sub_rsp(8); // alignment padding
    code.mov_rr(Reg::Rax, Reg::R8); // length is the last pushed slot
    code.u8(0x50); // push rax (= length) as the stack argument
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // the Str base outlives the writes
    code.add_r_imm8(Reg::Rax, 8); // data area
    code.mov_rr(Reg::R8, Reg::Rax);

    for i in 0..4 {
        if i > 0 {
            code.mov_r32_imm32(Reg::R10, b'.' as u32);
            code.mov_mem_r8(Reg::R8, 0, Reg::R10);
            code.add_r_imm8(Reg::R8, 1);
        }
        code.lea_r_rip(Reg::R10, PatchKind::Bss(NET_SENDER_SOCKADDR));
        code.movzx_byte(Reg::R10, Reg::R10, 4 + i);
        ipv4_write_digits(code);
    }
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // return the base, not the cursor
    code.leave_ret();

    code.bind_label(none);
    code.sub_rsp(8); // alignment padding
    code.xor_rr32(Reg::Rax, Reg::Rax); // length = 0
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.leave_ret();
}

/// `rt_net_getaddrinfo(host, port) -> Str`: resolve `host` to IPv4 text with
/// Winsock's `getaddrinfo`.
///
/// `rt_net_connect` accepts an IPv4 literal, so the resolved dotted quad is what
/// a connection uses while the original host name stays available for
/// certificate name checking (see `stdlib/tls.mink`). The result is an OWNED
/// Str: on any failure an empty Str is returned, never the borrowed host
/// pointer, which the caller also releases.
fn emit_net_get_addr_info(code: &mut Code) {
    prologue(code);
    // [rbp-8] c-string, [rbp-16] result list, [rbp-24] ai_addr, [rbp-32] the
    // returned Str; the 48-byte ADDRINFOA hints live at [rbp-96].
    code.sub_rsp(96);
    let empty = code.label();
    let failed = code.label();
    // An uninitialised process gets an empty Str rather than a fault.
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, empty); // jz

    // cstr = rt_to_cstr(host)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.sub_rsp(8);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::ToCstr));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);

    // Hints: ai_flags 0, ai_family AF_INET, ai_socktype SOCK_STREAM,
    // ai_protocol IPPROTO_TCP, ai_addrlen 0. Clear the block first, then write
    // the four fields as two packed words (MINK memory ops are word-sized).
    code.xor_rr32(Reg::R10, Reg::R10);
    for off in 0..6 {
        code.mov_mem_r(Reg::Rbp, -96 + off * 8, Reg::R10);
    }
    code.movabs(Reg::R10, (1u64 << 32) | 2); // ai_socktype | ai_family
    code.mov_mem_r(Reg::Rbp, -92, Reg::R10); // offsets 4..11
    code.movabs(Reg::R10, 6); // ai_protocol | a zero ai_addrlen
    code.mov_mem_r(Reg::Rbp, -84, Reg::R10); // offsets 12..19

    // getaddrinfo(cstr, NULL, &hints, &result)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.lea_r_mem(Reg::R8, Reg::Rbp, -96);
    code.lea_r_mem(Reg::R9, Reg::Rbp, -16);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 96)); // getaddrinfo
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.mov_r_mem(Reg::R9, Reg::Rbp, -16);
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, failed); // jz: no result
    code.mov_r_mem(Reg::R9, Reg::R9, 32); // -> ai_addr
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, failed);
    code.mov_mem_r(Reg::Rbp, -24, Reg::R9);

    // Length: the four octets' decimal forms plus three dots. The address
    // bytes start after sin_family and sin_port.
    code.xor_rr32(Reg::R11, Reg::R11);
    for i in 0..4 {
        code.movzx_byte(Reg::R10, Reg::R9, 4 + i);
        ipv4_digits_of(code);
    }
    code.mov_rr(Reg::R8, Reg::R11);
    code.add_r_imm8(Reg::R8, 3);
    code.sub_rsp(8); // alignment padding
    code.mov_rr(Reg::Rax, Reg::R8); // length is the last pushed slot
    code.u8(0x50); // push rax (= length) as the stack argument
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax);
    code.add_r_imm8(Reg::Rax, 8); // data area
    code.mov_rr(Reg::R8, Reg::Rax);

    for i in 0..4 {
        if i > 0 {
            code.mov_r32_imm32(Reg::R10, b'.' as u32);
            code.mov_mem_r8(Reg::R8, 0, Reg::R10);
            code.add_r_imm8(Reg::R8, 1);
        }
        code.mov_r_mem(Reg::R9, Reg::Rbp, -24);
        code.movzx_byte(Reg::R10, Reg::R9, 4 + i);
        ipv4_write_digits(code);
    }

    // freeaddrinfo(result); rt_free_cstr(cstr); return the Str.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 104)); // freeaddrinfo
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.sub_rsp(8);
    code.u8(0x51); // push rcx
    code.call_patch(PatchKind::RuntimeService(RuntimeService::FreeCstr));
    code.add_rsp(16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.leave_ret();

    // Resolution failed: release the c-string, then hand back an empty Str.
    code.bind_label(failed);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.sub_rsp(8);
    code.u8(0x51); // push rcx
    code.call_patch(PatchKind::RuntimeService(RuntimeService::FreeCstr));
    code.add_rsp(16);
    code.bind_label(empty);
    code.sub_rsp(8);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.u8(0x50); // push rax (length 0)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.leave_ret();
}

/// `rt_net_freeaddrinfo()`: V1 no-op.
fn emit_net_free_addr_info(code: &mut Code) {
    prologue(code);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
}

/// `rt_net_gethostname() -> Str`: Get local hostname.
/// Allocates a heap Str via StrAlloc and copies the hostname into it.
fn emit_net_get_host_name(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> clean error
    code.sub_rsp(16); // [rbp-8] = length, [rbp-16] = saved string ptr
    // Use BSS recv_buf as temp buffer: gethostname(NET_RECV_BUF, 255)
    code.lea_r_rip(Reg::Rcx, PatchKind::Bss(NET_RECV_BUF));
    code.movabs(Reg::Rdx, 255);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 112)); // gethostname
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    // Scan for null terminator to compute length
    code.lea_r_rip(Reg::R10, PatchKind::Bss(NET_RECV_BUF));
    code.xor_rr32(Reg::R8, Reg::R8);
    let scan = code.label();
    let scan_done = code.label();
    code.bind_label(scan);
    code.cmp_r_imm32(Reg::R8, 255);
    code.jcc_label(0x83, scan_done);
    code.movzx_byte(Reg::R9, Reg::R10, 0);
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, scan_done);
    code.add_r_imm8(Reg::R10, 1);
    code.add_r_imm8(Reg::R8, 1);
    code.jmp_label(scan);
    code.bind_label(scan_done);
    // R8 = hostname length. Store in spill slot.
    code.mov_mem_r(Reg::Rbp, -8, Reg::R8);
    // Allocate a Str via StrAlloc(length)
    code.sub_rsp(8); // alignment padding
    code.mov_rr(Reg::Rax, Reg::R8); // RAX = length (for stack arg)
    code.u8(0x50); // push length as stack arg
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16); // pop arg + alignment padding
    // RAX = allocated string ptr. Save it.
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    // Copy hostname from NET_RECV_BUF to string+8
    code.lea_r_rip(Reg::R10, PatchKind::Bss(NET_RECV_BUF)); // source
    code.add_r_imm8(Reg::Rax, 8); // skip length prefix
    code.mov_rr(Reg::R8, Reg::Rax); // dest
    code.mov_r_mem(Reg::R9, Reg::Rbp, -8); // count
    let copy_loop = code.label();
    let copy_done = code.label();
    code.bind_label(copy_loop);
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, copy_done);
    code.movzx_byte(Reg::Rax, Reg::R10, 0);
    code.mov_mem_r8(Reg::R8, 0, Reg::Rax);
    code.add_r_imm8(Reg::R10, 1);
    code.add_r_imm8(Reg::R8, 1);
    code.sub_r_imm32(Reg::R9, 1);
    code.jmp_label(copy_loop);
    code.bind_label(copy_done);
    // Return saved string ptr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();
    // Not initialized: return empty Str instead of faulting.
    code.bind_label(ninit);
    code.sub_rsp(8); // alignment padding
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.u8(0x50); // push rax (= 0 length) as stack arg
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.leave_ret();
}

/// `rt_net_htons(value) -> Int`: Host to network byte order.
fn emit_net_htons(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // value
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE + 120)); // htons
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.leave_ret();
}

// ===========================================================================
// Time services (Session 72)
// ===========================================================================

/// `rt_time_now() -> Int`: Return current Unix timestamp (seconds since epoch).
/// Uses GetSystemTimeAsFileTime, converts from 100-ns intervals since 1601.
fn emit_time_now(code: &mut Code) {
    prologue(code);
    // FILETIME is 8 bytes on stack
    code.sub_rsp(8);
    // GetSystemTimeAsFileTime(&ft)
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.call_rip(PatchKind::Iat(24)); // GET_SYSTEM_TIME_AS_FILE_TIME
    // Load ft into RAX (100-ns intervals since 1601-01-01)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    // Convert: Unix timestamp = (ft - 116444736000000000) / 10000000
    // 116444736000000000 = 0x019DB1DED53E8000
    code.movabs(Reg::Rdx, 0x019DB1DED53E8000u64);
    code.sub_rr(Reg::Rax, Reg::Rdx);
    // Divide by 10000000
    code.movabs(Reg::Rdx, 0);
    code.movabs(Reg::R10, 10_000_000u64);
    code.div_r(Reg::R10); // RAX = RAX / 10000000
    code.add_rsp(8);
    code.leave_ret();
}

/// `rt_time_millis() -> Int`: Return milliseconds since boot.
/// Uses GetTickCount64.
fn emit_time_millis(code: &mut Code) {
    prologue(code);
    code.call_rip(PatchKind::Iat(25)); // GET_TICK_COUNT_64
    code.leave_ret();
}

/// `rt_time_ticks() -> Int`: Return QueryPerformanceCounter value.
/// Stub: returns GetTickCount64 (close enough for V1).
fn emit_time_ticks(code: &mut Code) {
    prologue(code);
    code.call_rip(PatchKind::Iat(25)); // GET_TICK_COUNT_64
    code.leave_ret();
}

/// `rt_time_freq() -> Int`: Return QueryPerformanceFrequency.
/// Stub: returns 1000 (millisecond resolution).
fn emit_time_freq(code: &mut Code) {
    prologue(code);
    code.movabs(Reg::Rax, 1000);
    code.leave_ret();
}

/// `rt_time_filetime() -> Int`: Return low 32 bits of FILETIME.
fn emit_time_filetime(code: &mut Code) {
    prologue(code);
    code.sub_rsp(8);
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.call_rip(PatchKind::Iat(24));
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.add_rsp(8);
    code.leave_ret();
}

/// `rt_time_filetime_high() -> Int`: Return high 32 bits of FILETIME.
fn emit_time_filetime_high(code: &mut Code) {
    prologue(code);
    code.sub_rsp(8);
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.call_rip(PatchKind::Iat(24));
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -4); // high DWORD at offset +4
    code.add_rsp(8);
    code.leave_ret();
}

// ===========================================================================
// Process services (Session 72)
// ===========================================================================

/// `rt_process_id() -> Int`: Return current process ID.
fn emit_process_id(code: &mut Code) {
    prologue(code);
    code.call_rip(PatchKind::Iat(22)); // GET_CURRENT_PROCESS_ID
    code.leave_ret();
}

/// `rt_process_run(cmd) -> Int`: Run command via cmd.exe /c, capture stdout/stderr.
/// Frame layout:
///   [rbp-8]=cstr  [rbp-16]=cmd_cstr  [rbp-24]=stdout_read  [rbp-32]=stdout_write
///   [rbp-40]=stderr_read  [rbp-48]=stderr_write  [rbp-52]=exit_code(DWORD)
///   [rbp-168..rbp-64]=STARTUPINFOA(104 bytes)
///   [rbp-192..rbp-168]=PROCESS_INFORMATION(24 bytes)
/// Emit a drain block for one pipe: peek the pipe and read all currently
/// available bytes into the pipe's window of the stdio capture region,
/// looping until the pipe is momentarily empty.
///
/// This is the core of the Session 97 `process_run` deadlock fix: the parent
/// keeps draining both pipes while the child runs, so a child producing more
/// output than the anonymous-pipe buffer can never block forever on a full
/// pipe while the parent waits for it.
///
/// Capture grows with demand inside the window (up to [`STDIO_WINDOW_DATA`]
/// bytes). A child that produces more than that is a structured `E-R02` —
/// the run fails explicitly instead of silently truncating or discarding
/// output. `PeekNamedPipe` gives an immediate, non-blocking availability
/// count.
#[allow(clippy::too_many_arguments)]
fn emit_proc_pipe_drain(
    code: &mut Code,
    h_slot: i32,
    avail_slot: i32,
    written_slot: i32,
    window_off: u64,
    bytes_read: i32,
) {
    let loop_start = code.label();
    let done = code.label();
    let use_avail = code.label();
    let overflow = code.label();

    code.bind_label(loop_start);
    // avail = 0 (PeekNamedPipe may leave it untouched on failure)
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, avail_slot, Reg::Rax);
    // PeekNamedPipe(hPipe, NULL, 0, &bytes_read, &avail, NULL)
    code.sub_rsp(64); // 4 reg args + 2 stack args
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, h_slot);
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.xor_rr32(Reg::R8, Reg::R8);
    code.lea_r_mem(Reg::R9, Reg::Rbp, bytes_read);
    code.lea_r_mem(Reg::Rax, Reg::Rbp, avail_slot);
    code.mov_mem_r(Reg::Rsp, 32, Reg::Rax);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rsp, 40, Reg::Rax);
    code.call_rip(PatchKind::Iat(IAT_PEEK_NAMED_PIPE));
    code.add_rsp(64);
    // avail == 0 → nothing to read right now
    code.mov_r_mem(Reg::Rax, Reg::Rbp, avail_slot);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, done); // jz
    // remaining = STDIO_WINDOW_DATA - written
    code.mov_r_mem(Reg::R10, Reg::Rbp, written_slot);
    code.movabs(Reg::R11, STDIO_WINDOW_DATA);
    code.sub_rr(Reg::R11, Reg::R10); // R11 = remaining capture space
    code.test_rr(Reg::R11, Reg::R11);
    code.jcc_label(0x8E, overflow); // jle → window full: explicit E-R02
    // to_read = min(avail, remaining)
    code.cmp_rr(Reg::Rax, Reg::R11);
    code.jcc_label(0x8E, use_avail); // jle: use avail
    code.mov_rr(Reg::Rax, Reg::R11); // else use remaining
    code.bind_label(use_avail);
    // ReadFile(hPipe, capture + window_off + 8 + written, to_read,
    //          &bytes_read, NULL)
    code.sub_rsp(48); // 4 reg args + 1 stack arg
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, h_slot);
    code.mov_r_rip(Reg::Rdx, PatchKind::Bss(STDIO_CAPTURE));
    code.movabs(Reg::R11, window_off + 8);
    code.add_rr(Reg::Rdx, Reg::R11);
    code.add_rr(Reg::Rdx, Reg::R10); // + written
    code.mov_rr(Reg::R8, Reg::Rax); // to_read
    code.lea_r_mem(Reg::R9, Reg::Rbp, bytes_read);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rsp, 32, Reg::Rax); // lpOverlapped = NULL
    code.call_rip(PatchKind::Iat(IAT_READ_FILE));
    code.add_rsp(48);
    // The pipe closed under us → nothing more to capture.
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, done);
    // written += bytes_read
    code.mov_r_mem(Reg::R10, Reg::Rbp, bytes_read);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, written_slot);
    code.add_rr(Reg::Rax, Reg::R10);
    code.mov_mem_r(Reg::Rbp, written_slot, Reg::Rax);
    code.jmp_label(loop_start);

    code.bind_label(overflow);
    fail(code, 2); // E-R02: captured output exceeded the stream window

    code.bind_label(done);
}

/// `rt_process_run(cmd) -> Int` — run `cmd`, capture stdout/stderr, wait, and
/// return the child's exit code.
fn emit_process_run(code: &mut Code) {
    emit_process_run_common(code, false);
}

/// `rt_process_run_input(cmd, input) -> Int` — [`emit_process_run`], with
/// `input` written to the child's standard input first.
///
/// The child gets its own stdin pipe; the parent writes `input`, closes the
/// write end (so the child sees EOF exactly as it would from a redirected
/// file), and then proceeds with the usual capture-and-wait loop. Writing is
/// capped at one pipe buffer, because a synchronous write of more than the
/// buffer holds while a child that does not read stdin would deadlock the
/// parent before it ever began draining stdout.
fn emit_process_run_input(code: &mut Code) {
    emit_process_run_common(code, true);
}

/// Shared body of the two process-run services. `with_input` adds the stdin
/// pipe; every other instruction is identical, so the capture window, the
/// drain loop and the handle cleanup cannot drift between the two.
fn emit_process_run_common(code: &mut Code, with_input: bool) {
    prologue(code);
    ensure_stdio_capture(code);
    // [rbp+16] = cmd Str ptr, [rbp+24] = input Str ptr (with_input only)

    // Convert cmd to CStr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax); // RSP = RBP on return

    // Allocate frame. SECURITY_ATTRIBUTES at [rbp-544]; pipe-drain scratch
    // buffer (2048 bytes, offsets -2624..-577) below it.
    code.sub_rsp(2624);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // [rbp-8] = original cstr

    // Start from empty capture windows: zero both length prefixes and
    // publish the (still empty) stdout/stderr views, so a launch failure
    // still leaves consistent accessors.
    code.mov_r_rip(Reg::R10, PatchKind::Bss(STDIO_CAPTURE)); // region base
    // stdout window
    code.movabs(Reg::R11, STDIO_STDOUT_OFF);
    code.add_rr(Reg::R11, Reg::R10);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::R11, 0, Reg::Rax); // stdout length prefix = 0
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(BSS.proc_stdout_len as u32));
    code.mov_rip_r(Reg::R11, PatchKind::Bss(BSS.proc_stdout_ptr as u32));
    // stderr window
    code.movabs(Reg::R11, STDIO_STDERR_OFF);
    code.add_rr(Reg::R11, Reg::R10);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::R11, 0, Reg::Rax); // stderr length prefix = 0
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(BSS.proc_stderr_len as u32));
    code.mov_rip_r(Reg::R11, PatchKind::Bss(BSS.proc_stderr_ptr as u32));

    // Build "cmd.exe /c " + cmd CStr
    // Get MINK string length
    code.mov_r_mem(Reg::R10, Reg::Rbp, 16);
    code.mov_r_mem(Reg::R11, Reg::R10, 0); // R11 = len

    // Allocate 12 + len bytes (11 for "cmd.exe /c ", 1 for null)
    code.lea_r_mem(Reg::Rax, Reg::R11, 12); // RAX = len + 12
    // `rt_alloc` is an ordinary call: r10/r11 are volatile, so the length
    // must live in the frame across it. The command line used to stay in
    // r11, which worked only while the allocator happened not to touch that
    // register — the reused-block split does touch it, and the truncated
    // command line made `cmd.exe /c` run an empty command.
    code.mov_mem_r(Reg::Rbp, -104, Reg::R11);
    code.sub_rsp(8);
    code.u8(0x50); // push rax (push size for Alloc)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(16);
    code.mov_r_mem(Reg::R11, Reg::Rbp, -104); // R11 = len
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // [rbp-16] = cmd_cstr

    // Copy "cmd.exe /c " (11 bytes)
    code.movabs(Reg::R10, 0x2065_7865_2E64_6D63_u64);
    code.mov_mem_r(Reg::Rax, 0, Reg::R10); // "cmd.exe " (8 bytes)
    code.movabs(Reg::R10, 0x2Fu64);
    code.mov_mem_r8(Reg::Rax, 8, Reg::R10); // '/' at offset 8
    code.movabs(Reg::R10, 0x63u64);
    code.mov_mem_r8(Reg::Rax, 9, Reg::R10); // 'c' at offset 9
    code.movabs(Reg::R10, 0x20u64);
    code.mov_mem_r8(Reg::Rax, 10, Reg::R10); // ' ' at offset 10

    // Copy original CStr to buf[11..11+len]
    let cp_loop = code.label();
    let cp_done = code.label();
    code.mov_rr(Reg::R8, Reg::R11);
    code.bind_label(cp_loop);
    code.test_rr(Reg::R8, Reg::R8);
    code.jcc_label(0x84, cp_done);
    code.mov_rr(Reg::Rax, Reg::R11);
    code.sub_rr(Reg::Rax, Reg::R8); // offset
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_rr(Reg::Rdx, Reg::Rax);
    code.movzx_byte(Reg::Rdx, Reg::Rdx, 0);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -16);
    code.add_rr(Reg::R10, Reg::Rax);
    code.add_r_imm8(Reg::R10, 11);
    code.mov_mem_r8(Reg::R10, 0, Reg::Rdx);
    code.sub_r_imm32(Reg::R8, 1);
    code.jmp_label(cp_loop);
    code.bind_label(cp_done);

    // Null-terminate
    code.mov_r_mem(Reg::R10, Reg::Rbp, -16);
    code.add_rr(Reg::R10, Reg::R11);
    code.add_r_imm8(Reg::R10, 11);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r8(Reg::R10, 0, Reg::Rax);

    // Free original CStr
    code.sub_rsp(8);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::FreeCstr));
    code.add_rsp(16);

    // Zero pipe handles
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax);
    if with_input {
        code.mov_mem_r(Reg::Rbp, -200, Reg::Rax);
        code.mov_mem_r(Reg::Rbp, -208, Reg::Rax);
        code.mov_mem_r(Reg::Rbp, -216, Reg::Rax);
    }

    // Remember the input string while [rbp+24] is still live. Slots
    // -200/-208/-216 sit below PROCESS_INFORMATION ([rbp-192]) and clear of
    // every other local in this frame.
    if with_input {
        code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
        code.mov_r_mem(Reg::R10, Reg::Rax, 0); // R10 = input length
        code.mov_mem_r(Reg::Rbp, -208, Reg::R10);
        // An empty input still needs a non-null pointer; the placeholder is
        // never dereferenced because the length is zero.
        let len_is_zero = code.label();
        let len_known = code.label();
        code.test_rr(Reg::R10, Reg::R10);
        code.jcc_label(0x84, len_is_zero);
        code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
        code.add_r_imm8(Reg::Rax, 8); // RAX = input data (Str: [len][bytes])
        code.jmp_label(len_known);
        code.bind_label(len_is_zero);
        code.movabs(Reg::Rax, 1);
        code.bind_label(len_known);
        code.mov_mem_r(Reg::Rbp, -200, Reg::Rax);
    }

    // Build SECURITY_ATTRIBUTES at [rbp-544] with bInheritHandle=TRUE
    // SA layout (x64): nLength(4)+pad(4)+lpSecDesc(8)+bInherit(8) = 24 bytes
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -544, Reg::Rax); // zero first 8 bytes (nLength + pad)
    code.mov_mem_r(Reg::Rbp, -536, Reg::Rax); // zero next 8 bytes (lpSecurityDescriptor)
    code.mov_mem_r(Reg::Rbp, -528, Reg::Rax); // zero next 8 bytes (bInheritHandle + pad)
    code.mov_r32_imm32(Reg::Rax, 24);
    code.mov_mem_r(Reg::Rbp, -544, Reg::Rax); // nLength = 24
    code.movabs(Reg::Rax, 1u64);
    code.mov_mem_r(Reg::Rbp, -528, Reg::Rax); // bInheritHandle = TRUE

    // CreatePipeA for stdout (with inheritable handles via SECURITY_ATTRIBUTES)
    code.sub_rsp(32);
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, -24); // &stdout_read
    code.lea_r_mem(Reg::Rdx, Reg::Rbp, -32); // &stdout_write
    code.lea_r_mem(Reg::R8, Reg::Rbp, -544); // &SECURITY_ATTRIBUTES
    code.xor_rr32(Reg::R9, Reg::R9); // nSize = 0 (default)
    code.call_rip(PatchKind::Iat(IAT_CREATE_PIPE_A));
    code.add_rsp(32);

    // Make parent-side stdout_read non-inheritable
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24); // hHandle = stdout_read
    code.movabs(Reg::Rdx, 1u64); // dwMask = HANDLE_FLAG_INHERIT (1)
    code.xor_rr32(Reg::R8, Reg::R8); // dwFlags = 0 (remove flag)
    code.call_rip(PatchKind::Iat(IAT_SET_HANDLE_INFORMATION));
    code.add_rsp(32);

    // CreatePipeA for stderr (with inheritable handles)
    code.sub_rsp(32);
    code.lea_r_mem(Reg::Rcx, Reg::Rbp, -40); // &stderr_read
    code.lea_r_mem(Reg::Rdx, Reg::Rbp, -48); // &stderr_write
    code.lea_r_mem(Reg::R8, Reg::Rbp, -544); // &SECURITY_ATTRIBUTES
    code.xor_rr32(Reg::R9, Reg::R9); // nSize = 0 (default)
    code.call_rip(PatchKind::Iat(IAT_CREATE_PIPE_A));
    code.add_rsp(32);

    // Make parent-side stderr_read non-inheritable
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40); // hHandle = stderr_read
    code.movabs(Reg::Rdx, 1u64); // dwMask = HANDLE_FLAG_INHERIT (1)
    code.xor_rr32(Reg::R8, Reg::R8); // dwFlags = 0 (remove flag)
    code.call_rip(PatchKind::Iat(IAT_SET_HANDLE_INFORMATION));
    code.add_rsp(32);

    // CreatePipeA for stdin. Both ends start inheritable, then the inherit
    // flag is cleared on the parent-side WRITE end: the child must inherit
    // the read end as its stdin, and it must not inherit the write end, or
    // it would hold the pipe open after the parent closes its own write
    // handle and never see EOF.
    if with_input {
        code.sub_rsp(32);
        code.lea_r_mem(Reg::Rcx, Reg::Rbp, -56); // &stdin_read
        code.lea_r_mem(Reg::Rdx, Reg::Rbp, -64); // &stdin_write
        code.lea_r_mem(Reg::R8, Reg::Rbp, -544); // &SECURITY_ATTRIBUTES
        code.xor_rr32(Reg::R9, Reg::R9); // nSize = 0 (default)
        code.call_rip(PatchKind::Iat(IAT_CREATE_PIPE_A));
        code.add_rsp(32);

        code.sub_rsp(32);
        code.mov_r_mem(Reg::Rcx, Reg::Rbp, -64); // hHandle = stdin_write
        code.movabs(Reg::Rdx, 1u64); // HANDLE_FLAG_INHERIT
        code.xor_rr32(Reg::R8, Reg::R8); // clear the flag
        code.call_rip(PatchKind::Iat(IAT_SET_HANDLE_INFORMATION));
        code.add_rsp(32);
    }

    // Zero STARTUPINFOA (104 bytes at [rbp-168])
    for i in 0..13 {
        code.xor_rr32(Reg::Rax, Reg::Rax);
        code.mov_mem_r(Reg::Rbp, -168 + i * 8, Reg::Rax);
    }

    // Set STARTUPINFOA.cb = 104
    code.mov_r32_imm32(Reg::Rax, 104);
    code.mov_mem_r(Reg::Rbp, -168, Reg::Rax);

    // Set dwFlags = STARTF_USESTDHANDLES (0x100)
    code.movabs(Reg::Rax, 0x100u64);
    code.mov_mem_r(Reg::Rbp, -168 + 60, Reg::Rax);

    // Set hStdInput = stdin_read. STARTUPINFOA puts hStdInput at offset 80
    // (after the 8-byte lpReserved2 at 72), not at 76: a store at 76 covers
    // only the low half of the handle and leaves the high half zero, which
    // happens to work for small handle values but is not the field. Without
    // a valid hStdInput the child gets an invalid stdin handle, so `input`
    // would go nowhere.
    if with_input {
        code.mov_r_mem(Reg::Rax, Reg::Rbp, -56);
        code.mov_mem_r(Reg::Rbp, -168 + 80, Reg::Rax);
    }

    // Set hStdOutput = stdout_write (offset 88 in STARTUPINFOA)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.mov_mem_r(Reg::Rbp, -168 + 88, Reg::Rax);

    // Set hStdError = stderr_write (offset 96 in STARTUPINFOA)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48);
    code.mov_mem_r(Reg::Rbp, -168 + 96, Reg::Rax);

    // Zero PROCESS_INFORMATION (24 bytes at [rbp-192])
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -192, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -184, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -176, Reg::Rax);

    // CreateProcessA(NULL, cmd_cstr, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)
    code.sub_rsp(80);
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // lpApplicationName = NULL
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    code.xor_rr32(Reg::R8, Reg::R8);
    code.xor_rr32(Reg::R9, Reg::R9);
    code.movabs(Reg::Rax, 1u64);
    code.mov_mem_r(Reg::Rsp, 32, Reg::Rax); // bInheritHandles=TRUE
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rsp, 40, Reg::Rax); // dwCreationFlags=0
    code.mov_mem_r(Reg::Rsp, 48, Reg::Rax); // lpEnvironment=NULL
    code.mov_mem_r(Reg::Rsp, 56, Reg::Rax); // lpCurrentDirectory=NULL
    code.lea_r_mem(Reg::Rax, Reg::Rbp, -168);
    code.mov_mem_r(Reg::Rsp, 64, Reg::Rax); // &si
    code.lea_r_mem(Reg::Rax, Reg::Rbp, -192);
    code.mov_mem_r(Reg::Rsp, 72, Reg::Rax); // &pi
    code.call_rip(PatchKind::Iat(IAT_CREATE_PROCESS_A));
    code.add_rsp(80);

    // Feed the child's stdin, then close the write end so the child sees EOF
    // exactly as it would from a redirected file. The write is capped at one
    // pipe buffer (4096): a synchronous write of more would block here while
    // the child is still starting up, deadlocking the parent before the
    // drain loop below begins.
    if with_input {
        // The running "bytes left" count lives in [rbp-208] rather than in a
        // register: `WriteFile` follows the Windows ABI, so R10/R11 are
        // volatile across it, and a loop that kept the count in R11 would
        // resume with a clobbered value and flood the pipe with parent
        // memory (then block forever once the pipe filled).
        let write_loop = code.label();
        let write_done = code.label();
        code.mov_r_mem(Reg::R10, Reg::Rbp, -208); // total to write
        code.movabs(Reg::R11, STDIN_PIPE_LIMIT);
        // R11 = min(total, one pipe buffer).
        let use_total = code.label();
        code.cmp_rr(Reg::R10, Reg::R11);
        code.jcc_label(0x87, use_total); // ja → total > limit, keep the limit
        code.mov_rr(Reg::R11, Reg::R10);
        code.bind_label(use_total);
        code.mov_mem_r(Reg::Rbp, -208, Reg::R11); // bytes left to write
        code.bind_label(write_loop);
        code.mov_r_mem(Reg::R11, Reg::Rbp, -208); // reload across the call
        code.test_rr(Reg::R11, Reg::R11);
        code.jcc_label(0x84, write_done); // jz
        // WriteFile(stdin_write, [input], R11, &written[rbp-216], NULL)
        code.sub_rsp(32);
        code.mov_r_mem(Reg::Rcx, Reg::Rbp, -64); // hFile = stdin_write
        code.mov_r_mem(Reg::Rdx, Reg::Rbp, -200); // lpBuffer
        code.mov_rr(Reg::R8, Reg::R11); // nNumberOfBytesToWrite
        code.lea_r_mem(Reg::R9, Reg::Rbp, -216); // lpNumberOfBytesWritten
        code.xor_rr32(Reg::Rax, Reg::Rax); // lpOverlapped = NULL
        code.mov_mem_r(Reg::Rsp, 32, Reg::Rax);
        code.call_rip(PatchKind::Iat(IAT_WRITE_FILE));
        code.add_rsp(32);
        // A failed or short write stops the loop rather than spinning: the
        // child may have exited, in which case there is nobody to drain.
        code.test_rr(Reg::Rax, Reg::Rax);
        code.jcc_label(0x84, write_done); // jz → WriteFile failed
        // Advance the buffer by the bytes actually written.
        code.mov_r_mem(Reg::Rax, Reg::Rbp, -216);
        code.test_rr(Reg::Rax, Reg::Rax);
        code.jcc_label(0x84, write_done); // jz → wrote nothing
        code.mov_r_mem(Reg::R10, Reg::Rbp, -200);
        code.add_rr(Reg::R10, Reg::Rax);
        code.mov_mem_r(Reg::Rbp, -200, Reg::R10);
        code.mov_r_mem(Reg::R11, Reg::Rbp, -208);
        code.sub_rr(Reg::R11, Reg::Rax);
        code.mov_mem_r(Reg::Rbp, -208, Reg::R11);
        code.jmp_label(write_loop);
        code.bind_label(write_done);
    }

    // Close pipe write ends
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);
    if with_input {
        code.sub_rsp(32);
        code.mov_r_mem(Reg::Rcx, Reg::Rbp, -64); // stdin_write
        code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
        code.add_rsp(32);
        code.sub_rsp(32);
        code.mov_r_mem(Reg::Rcx, Reg::Rbp, -56); // stdin_read (parent copy)
        code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
        code.add_rsp(32);
    }

    // Zero capture counters, exit-code slot, and bytes-read scratch.
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -80, Reg::Rax); // written_stdout
    code.mov_mem_r(Reg::Rbp, -88, Reg::Rax); // written_stderr
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rax); // exit_code
    code.mov_mem_r(Reg::Rbp, -96, Reg::Rax); // bytes_read scratch

    // Poll-and-drain loop (Session 97 fix): drain both pipes while the child
    // runs and wait at most 20 ms at a time. A child producing more output
    // than the ~4 KB anonymous-pipe buffer can never block forever on a full
    // pipe while the parent waits for it, because the parent keeps draining.
    let poll_loop = code.label();
    code.bind_label(poll_loop);
    // Drain stdout into its capture window.
    emit_proc_pipe_drain(code, -24, -64, -80, STDIO_STDOUT_OFF, -96);
    // Drain stderr into its capture window.
    emit_proc_pipe_drain(code, -40, -72, -88, STDIO_STDERR_OFF, -96);
    // WaitForSingleObject(hProcess, 20)
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -192);
    code.movabs(Reg::Rdx, 20u64);
    code.call_rip(PatchKind::Iat(IAT_WAIT_FOR_SINGLE_OBJECT));
    code.add_rsp(32);
    // WAIT_TIMEOUT (0x102) → keep draining
    code.movabs(Reg::Rcx, 0x102u64);
    code.cmp_rr(Reg::Rax, Reg::Rcx);
    code.jcc_label(0x84, poll_loop); // jz

    // Final drain after the child exited (captures anything still buffered).
    emit_proc_pipe_drain(code, -24, -64, -80, STDIO_STDOUT_OFF, -96);
    emit_proc_pipe_drain(code, -40, -72, -88, STDIO_STDERR_OFF, -96);

    // GetExitCodeProcess(hProcess, &exit_code)
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -192);
    code.lea_r_mem(Reg::Rdx, Reg::Rbp, -56);
    code.call_rip(PatchKind::Iat(IAT_GET_EXIT_CODE_PROCESS));
    code.add_rsp(32);

    // Publish captured stdout: the window's length prefix plus the
    // proc_stdout_ptr/proc_stdout_len cells the accessors read. The window
    // base is runtime-owned scratch; accessors hand out a borrowed view.
    code.mov_r_rip(Reg::R10, PatchKind::Bss(STDIO_CAPTURE));
    code.movabs(Reg::R11, STDIO_STDOUT_OFF);
    code.add_rr(Reg::R11, Reg::R10); // stdout window base
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -80);
    code.mov_mem_r(Reg::R11, 0, Reg::Rax); // [window] = captured length
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(BSS.proc_stdout_len as u32));
    code.mov_rip_r(Reg::R11, PatchKind::Bss(BSS.proc_stdout_ptr as u32));

    // Publish captured stderr (its window sits at STDIO_STDERR_OFF).
    code.mov_r_rip(Reg::R10, PatchKind::Bss(STDIO_CAPTURE));
    code.movabs(Reg::R11, STDIO_STDERR_OFF);
    code.add_rr(Reg::R10, Reg::R11);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -88);
    code.mov_mem_r(Reg::R10, 0, Reg::Rax);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(BSS.proc_stderr_len as u32));
    code.mov_rip_r(Reg::R10, PatchKind::Bss(BSS.proc_stderr_ptr as u32));

    // Close handles
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -192);
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -184);
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -24);
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -40);
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);

    // Free cmd_cstr
    code.sub_rsp(8);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::FreeCstr));
    code.add_rsp(16);

    // Return exit_code
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -56);
    code.leave_ret();
}

/// `rt_process_stdout() -> Str`: the captured stdout of the last
/// `rt_process_run`, as a borrowed view into the runtime-owned capture
/// window (the caller must not free it; the next run overwrites it).
fn emit_process_stdout(code: &mut Code) {
    prologue(code);
    ensure_stdio_capture(code);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(STDIO_CAPTURE));
    code.movabs(Reg::R11, STDIO_STDOUT_OFF);
    code.add_rr(Reg::Rax, Reg::R11);
    code.leave_ret();
}

/// `rt_process_stderr() -> Str`: the captured stderr of the last
/// `rt_process_run`, as a borrowed view into the runtime-owned capture
/// window (the caller must not free it; the next run overwrites it).
fn emit_process_stderr(code: &mut Code) {
    prologue(code);
    ensure_stdio_capture(code);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(STDIO_CAPTURE));
    code.movabs(Reg::R11, STDIO_STDERR_OFF);
    code.add_rr(Reg::Rax, Reg::R11);
    code.leave_ret();
}

/// `rt_process_stdout_len() -> Int`: Return captured stdout length.
fn emit_process_stdout_len(code: &mut Code) {
    prologue(code);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(BSS.proc_stdout_len as u32));
    code.leave_ret();
}

/// `rt_process_stderr_len() -> Int`: Return captured stderr length.
fn emit_process_stderr_len(code: &mut Code) {
    prologue(code);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(BSS.proc_stderr_len as u32));
    code.leave_ret();
}

// ===========================================================================
// Random services (Session 73)
// ===========================================================================

/// `rt_random_seed(seed)`: Seed the xorshift64* PRNG.
fn emit_random_seed(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // seed
    // xorshift64* requires nonzero state: map 0 -> 1.
    code.test_rr(Reg::Rax, Reg::Rax);
    let nonzero = code.label();
    code.jcc_label(0x85, nonzero); // jnz
    code.movabs(Reg::Rax, 1u64);
    code.bind_label(nonzero);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(RNG_STATE));
    code.leave_ret();
}

/// `rt_random_next() -> Int`: Return next xorshift64* value.
fn emit_random_next(code: &mut Code) {
    prologue(code);
    // x ^= x >> 12; x ^= x << 25; x ^= x >> 27; return x * 2685821657736338717
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(RNG_STATE));
    // x ^= x >> 12
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.shr_r_imm8(Reg::Rcx, 12);
    code.xor_rr(Reg::Rax, Reg::Rcx);
    // x ^= x << 25
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.shl_r_imm8(Reg::Rcx, 25);
    code.xor_rr(Reg::Rax, Reg::Rcx);
    // x ^= x >> 27
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.shr_r_imm8(Reg::Rcx, 27);
    code.xor_rr(Reg::Rax, Reg::Rcx);
    // x *= multiplier (2685821657736338717)
    // mul_r uses RDX:RAX = RAX * r/m, clobbers RDX
    code.movabs(Reg::Rdx, 2685821657736338717u64);
    code.mul_r(Reg::Rdx);
    // Store back to RNG_STATE
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(RNG_STATE));
    code.leave_ret();
}

// ===========================================================================
// Environment services (Session 73)

// ===========================================================================

// --- Session 99: real Windows environment (was V1 stub) ---
// `GetEnvironmentVariableA` two-call length-query pattern: the first call
// with (name, NULL, 0) returns the required size including the NUL
// (0 when the variable is missing), the second fills the exact-length
// buffer. Missing variables return an owned empty `Str`.

/// `rt_env_get(key) -> Str`: the value of the environment variable, or an
/// owned empty string when missing.
fn emit_env_get(code: &mut Code) {
    prologue(code);
    code.sub_rsp(48); // spills: [rbp-8] cstr, [rbp-16] raw size, [rbp-24] result
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // GetEnvironmentVariableA(cstr, NULL, 0)
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.xor_rr32(Reg::R8, Reg::R8);
    code.call_rip(PatchKind::Iat(IAT_GET_ENVIRONMENT_VARIABLE_A));
    code.add_rsp(32);
    let missing = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, missing); // jz — not present
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // required size incl. NUL
    // StrAlloc(size - 1) — exact length without the NUL
    code.sub_r_imm32(Reg::Rax, 1);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // result ptr
    // GetEnvironmentVariableA(cstr, result+8, raw_size)
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.mov_rr(Reg::Rdx, Reg::Rax);
    code.add_r_imm8(Reg::Rdx, 8);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -16);
    code.call_rip(PatchKind::Iat(IAT_GET_ENVIRONMENT_VARIABLE_A));
    code.add_rsp(32);
    let done = code.label();
    code.jmp_label(done);
    code.bind_label(missing);
    // Owned empty Str for a missing variable.
    code.sub_rsp(8);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.bind_label(done);
    // Free the name CStr, then return the result.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.leave_ret();
}

/// `rt_home_dir() -> Str` (Session 100, W14): the current user's
/// home/profile directory as an owned, exact-length `Str` (no trailing
/// NUL). Resolution order:
///
/// 1. `USERPROFILE`, when set to a non-empty value;
/// 2. otherwise `HOMEDRIVE` + `HOMEPATH` concatenated, when both are set;
/// 3. otherwise an owned empty `Str`.
///
/// Each read uses `GetEnvironmentVariableA`'s two-call length-query
/// pattern (exactly like `rt_env_get`), so no value is ever truncated and
/// no caller-visible environment state is modified. Every intermediate
/// allocation is freed before returning (the leak checker stays silent),
/// and the result is heap-owned: the caller releases it with `rt_str_free`
/// exactly once.
///
/// Stack slots (relative to `rbp`): -8 result, -16 `USERPROFILE`
/// required size, -24 `HOMEDRIVE` blob, -32 `HOMEPATH` blob,
/// -40 `HOMEDRIVE` length, -48 `HOMEPATH` length.
fn emit_home_dir(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(48);

    // --- Primary: USERPROFILE ----------------------------------------
    // raw = GetEnvironmentVariableA("USERPROFILE", NULL, 0): the required
    // size including the NUL (0 when the variable is not set).
    code.sub_rsp(32);
    code.lea_r_rip(Reg::Rcx, PatchKind::Label(offsets.profile_label));
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.xor_rr32(Reg::R8, Reg::R8);
    code.call_rip(PatchKind::Iat(IAT_GET_ENVIRONMENT_VARIABLE_A));
    code.add_rsp(32);
    let fallback = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, fallback); // jz — USERPROFILE not set
    // result = StrAlloc(raw - 1); GetEnvironmentVariableA("USERPROFILE",
    // result + 8, raw) fills the exact payload. The required size is
    // spilled first: `StrAlloc` clobbers `rax`, and the fill call needs
    // the raw size as its third argument (exactly like `rt_env_get`).
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // required size incl. NUL
    code.sub_r_imm32(Reg::Rax, 1);
    code.sub_rsp(8);
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // result ptr
    code.sub_rsp(32);
    code.lea_r_rip(Reg::Rcx, PatchKind::Label(offsets.profile_label));
    code.mov_rr(Reg::Rdx, Reg::Rax);
    code.add_r_imm8(Reg::Rdx, 8);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -16);
    code.call_rip(PatchKind::Iat(IAT_GET_ENVIRONMENT_VARIABLE_A));
    code.add_rsp(32);
    let done = code.label();
    code.jmp_label(done);

    code.bind_label(fallback);
    // --- Fallback: HOMEDRIVE + HOMEPATH ------------------------------
    let empty = code.label();
    // raw = GetEnvironmentVariableA("HOMEDRIVE", NULL, 0); 0 -> empty.
    code.sub_rsp(32);
    code.lea_r_rip(Reg::Rcx, PatchKind::Label(offsets.home_drive_label));
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.xor_rr32(Reg::R8, Reg::R8);
    code.call_rip(PatchKind::Iat(IAT_GET_ENVIRONMENT_VARIABLE_A));
    code.add_rsp(32);
    // The call's return value is in `rax`; its condition flags are not
    // part of the ABI and must not be trusted, so the zero test is
    // explicit (an omitted `test` here caused a fall-through into
    // `StrAlloc(raw - 1)` with `raw == 0` → E-R08 when `HOMEDRIVE` was
    // missing).
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, empty); // jz
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax); // HOMEDRIVE raw size
    // drive = StrAlloc(raw - 1); read into drive + 8.
    code.sub_r_imm32(Reg::Rax, 1);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.sub_rsp(32);
    code.lea_r_rip(Reg::Rcx, PatchKind::Label(offsets.home_drive_label));
    code.mov_rr(Reg::Rdx, Reg::Rax);
    code.add_r_imm8(Reg::Rdx, 8);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -40);
    code.call_rip(PatchKind::Iat(IAT_GET_ENVIRONMENT_VARIABLE_A));
    code.add_rsp(32);

    // raw = GetEnvironmentVariableA("HOMEPATH", NULL, 0); 0 -> free+empty.
    code.sub_rsp(32);
    code.lea_r_rip(Reg::Rcx, PatchKind::Label(offsets.home_path_label));
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.xor_rr32(Reg::R8, Reg::R8);
    code.call_rip(PatchKind::Iat(IAT_GET_ENVIRONMENT_VARIABLE_A));
    code.add_rsp(32);
    let free_drive_empty = code.label();
    // Explicit zero test again (flags from the call are not reliable).
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, free_drive_empty); // jz
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // HOMEPATH raw size
    // path = StrAlloc(raw - 1); read into path + 8.
    code.sub_r_imm32(Reg::Rax, 1);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax);
    code.sub_rsp(32);
    code.lea_r_rip(Reg::Rcx, PatchKind::Label(offsets.home_path_label));
    code.mov_rr(Reg::Rdx, Reg::Rax);
    code.add_r_imm8(Reg::Rdx, 8);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -48);
    code.call_rip(PatchKind::Iat(IAT_GET_ENVIRONMENT_VARIABLE_A));
    code.add_rsp(32);

    // --- Concatenate drive + path into the owned result ----------------
    // total = (raw_drive - 1) + (raw_path - 1); result = StrAlloc(total).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.dec_r(Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48);
    code.dec_r(Reg::Rcx);
    code.add_rr(Reg::Rax, Reg::Rcx); // total
    code.sub_rsp(8);
    code.u8(0x50); // push total
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // result

    // Copy the HOMEDRIVE payload (drive + 8, raw_drive - 1 bytes) into
    // result + 8. Loop counter in r9; drive/result pointers reloaded each
    // iteration from their slots (no calls inside the loop clobber them).
    // Loop shape: guard-jump to a check label bound *before* the
    // `cmp`/`jl`, so an empty payload skips the body but a non-empty one
    // runs it (an earlier draft bound the guard target after the branch,
    // which skipped the body unconditionally and left the result
    // zero-filled).
    code.mov_r_mem(Reg::R8, Reg::Rbp, -40); // raw_drive
    code.dec_r(Reg::R8); // len_drive
    code.xor_rr32(Reg::R9, Reg::R9); // i = 0
    let drive_body = code.label();
    let drive_check = code.label();
    code.jmp_label(drive_check);
    code.bind_label(drive_body);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -24); // drive blob
    code.add_r_imm8(Reg::R10, 8);
    code.add_rr(Reg::R10, Reg::R9); // drive + 8 + i
    code.movzx_byte(Reg::R11, Reg::R10, 0);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -8); // result
    code.add_r_imm8(Reg::R10, 8);
    code.add_rr(Reg::R10, Reg::R9); // result + 8 + i
    code.mov_mem_r8(Reg::R10, 0, Reg::R11);
    code.add_r_imm8(Reg::R9, 1);
    code.bind_label(drive_check);
    code.cmp_rr(Reg::R9, Reg::R8);
    code.jcc_label(0x8C, drive_body); // jl

    // Copy the HOMEPATH payload into result + 8 + len(drive). Same
    // check-first loop shape as the drive copy above.
    code.mov_r_mem(Reg::R8, Reg::Rbp, -48); // raw_path
    code.dec_r(Reg::R8); // len_path
    code.xor_rr32(Reg::R9, Reg::R9); // i = 0
    let path_body = code.label();
    let path_check = code.label();
    code.jmp_label(path_check);
    code.bind_label(path_body);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -32); // path blob
    code.add_r_imm8(Reg::R10, 8);
    code.add_rr(Reg::R10, Reg::R9); // path + 8 + i
    code.movzx_byte(Reg::R11, Reg::R10, 0);
    code.mov_r_mem(Reg::R10, Reg::Rbp, -8); // result
    code.add_r_imm8(Reg::R10, 8);
    code.mov_r_mem(Reg::R12, Reg::Rbp, -40); // len(drive) = raw_drive - 1
    code.dec_r(Reg::R12);
    code.add_rr(Reg::R10, Reg::R12);
    code.add_rr(Reg::R10, Reg::R9); // result + 8 + len(drive) + i
    code.mov_mem_r8(Reg::R10, 0, Reg::R11);
    code.add_r_imm8(Reg::R9, 1);
    code.bind_label(path_check);
    code.cmp_rr(Reg::R9, Reg::R8);
    code.jcc_label(0x8C, path_body); // jl

    // Free the two temporary blobs, then return the result.
    code.sub_rsp(8);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.u8(0x50); // push path blob
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrFree));
    code.add_rsp(16);
    code.sub_rsp(8);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.u8(0x50); // push drive blob
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrFree));
    code.add_rsp(16);
    code.jmp_label(done);

    // --- HOMEDRIVE set but HOMEPATH missing: free the drive blob -------
    code.bind_label(free_drive_empty);
    code.sub_rsp(8);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrFree));
    code.add_rsp(16);
    // Fall through into the owned-empty result.
    code.bind_label(empty);
    // Owned empty Str for an unavailable home directory.
    code.sub_rsp(8);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.bind_label(done);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.leave_ret();
}

/// `rt_env_set(key, value) -> Int`: set an environment variable for this
/// process (0 on success, -1 on failure). A zero-length value removes the
/// variable, matching the Win32 semantics of `SetEnvironmentVariableA`.
fn emit_env_set(code: &mut Code) {
    prologue(code);
    code.sub_rsp(48); // [rbp-8] name cstr, [rbp-16] value cstr, [rbp-24] result
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    to_cstr(code, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    // SetEnvironmentVariableA(name, value)
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    code.call_rip(PatchKind::Iat(IAT_SET_ENVIRONMENT_VARIABLE_A));
    code.add_rsp(32);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    // Free both CStrs (order irrelevant).
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    free_cstr(code, Reg::Rcx);
    // 1 = success, 0 = failure (-1).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    let ok = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, ok); // jnz
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
    code.bind_label(ok);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
}

/// `rt_env_has(key) -> Bool`: whether the variable is present (an empty
/// value counts as present).
fn emit_env_has(code: &mut Code) {
    prologue(code);
    code.sub_rsp(32); // [rbp-8] cstr, [rbp-16] size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // GetEnvironmentVariableA(cstr, NULL, 0) — returns 1 for set-empty.
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.xor_rr32(Reg::R8, Reg::R8);
    code.call_rip(PatchKind::Iat(IAT_GET_ENVIRONMENT_VARIABLE_A));
    code.add_rsp(32);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    let present = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, present); // jnz
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
    code.bind_label(present);
    code.mov_r32_imm32(Reg::Rax, 1);
    code.leave_ret();
}

/// `rt_env_remove(key) -> Int`: delete an environment variable (0 on
/// success, -1 on failure; deleting a missing variable succeeds).
fn emit_env_remove(code: &mut Code) {
    prologue(code);
    code.sub_rsp(32); // [rbp-8] cstr, [rbp-16] result
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // SetEnvironmentVariableA(name, NULL) deletes the variable.
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.call_rip(PatchKind::Iat(IAT_SET_ENVIRONMENT_VARIABLE_A));
    code.add_rsp(32);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    let ok = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, ok); // jnz
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
    code.bind_label(ok);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
}

// ===========================================================================
// Session 99: sleep, stderr write, stdin read, argv, float->Str, str_format
// ===========================================================================

/// `rt_sleep(ms: Int)`: sleep for `ms` milliseconds (kernel32 `Sleep`;
/// zero returns immediately, no busy spin).
fn emit_sleep(code: &mut Code) {
    prologue(code);
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16);
    code.call_rip(PatchKind::Iat(IAT_SLEEP));
    code.add_rsp(32);
    code.leave_ret();
}

/// `rt_stderr_write(s: Str) -> Int`: write the exact bytes of `s` to
/// stderr through the shared write thunk. Returns the requested length
/// (the thunk's console write is fire-and-forget like all runtime
/// console output; the byte count is authoritative for the contract).
fn emit_stderr_write(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.add_r_imm8(Reg::Rcx, 8); // data start
    code.mov_r_mem(Reg::Rdx, Reg::Rax, 0); // length
    code.call_patch(PatchKind::RuntimeService(RuntimeService::WriteStderr));
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0);
    code.leave_ret();
}

/// `rt_stdin_read() -> Str`: read all available standard input to EOF
/// (chunked `ReadFile` into the stdin window of the runtime-owned stdio
/// capture region, up to [`STDIO_WINDOW_DATA`] bytes), returned as an
/// owned exact-length `Str`. EOF and error stop the read; no input is an
/// owned empty `Str`. Input larger than the window is a structured
/// `E-R02` — never a silent truncation.
fn emit_stdin_read(code: &mut Code) {
    prologue(code);
    ensure_stdio_capture(code);
    code.sub_rsp(48); // [rbp-8] total, [rbp-16] handle, [rbp-24] result
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // total = 0
    // GetStdHandle(STD_INPUT_HANDLE = -10)
    code.sub_rsp(32);
    code.mov_r32_imm32(Reg::Rcx, IAT_STD_INPUT_HANDLE as u32);
    code.call_rip(PatchKind::Iat(0));
    code.add_rsp(32);
    let empty = code.label();
    code.cmp_r_imm8(Reg::Rax, 0xFF); // -1: INVALID_HANDLE_VALUE
    code.jcc_label(0x84, empty); // je
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // handle
    let loop_start = code.label();
    let loop_done = code.label();
    code.bind_label(loop_start);
    // remaining = STDIO_WINDOW_DATA - total
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.movabs(Reg::R8, STDIO_WINDOW_DATA);
    code.sub_rr(Reg::R8, Reg::Rdx);
    code.test_rr(Reg::R8, Reg::R8);
    let overflow = code.label();
    code.jcc_label(0x84, overflow); // jz — window full: explicit E-R02
    // ReadFile(handle, capture+8+total, remaining, &bytes_written, NULL)
    code.sub_rsp(48); // 32 shadow + 8 (5th arg) + 8 pad
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // total
    code.mov_r_rip(Reg::Rdx, PatchKind::Bss(STDIO_CAPTURE));
    code.add_r_imm8(Reg::Rdx, 8);
    code.add_rr(Reg::Rdx, Reg::Rax);
    code.lea_r_rip(Reg::R9, PatchKind::Bss(BSS.bytes_written as u32));
    code.mov_mem_imm32(Reg::Rsp, 32, 0); // lpOverlapped = NULL
    code.call_rip(PatchKind::Iat(4)); // ReadFile
    code.add_rsp(48);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, loop_done); // jz — read error: stop
    // total += bytes_read
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(BSS.bytes_written as u32));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, loop_done); // jz — EOF
    code.add_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.jmp_label(loop_start);
    code.bind_label(loop_done);
    // Build the owned exact-length Str: StrAlloc(total), copy from
    // stdin_buf+8, return.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    // Copy loop: for i in 0..total: dst[8+i] = src[8+i]
    code.mov_r_mem(Reg::R9, Reg::Rbp, -8); // total
    let copy_loop = code.label();
    let copy_done = code.label();
    code.bind_label(copy_loop);
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, copy_done); // jz
    code.mov_r_rip(Reg::R10, PatchKind::Bss(STDIO_CAPTURE));
    code.add_r_imm8(Reg::R10, 8);
    code.mov_r_mem(Reg::R11, Reg::Rbp, -8);
    code.sub_rr(Reg::R11, Reg::R9); // offset
    code.add_rr(Reg::R10, Reg::R11); // src = stdin_buf+8+offset
    code.movzx_byte(Reg::R8, Reg::R10, 0);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -24); // dst base
    code.add_r_imm8(Reg::Rdx, 8);
    code.add_rr(Reg::Rdx, Reg::R11);
    code.mov_mem_r8(Reg::Rdx, 0, Reg::R8);
    code.sub_r_imm32(Reg::R9, 1);
    code.jmp_label(copy_loop);
    code.bind_label(copy_done);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.leave_ret();
    code.bind_label(overflow);
    fail(code, 2); // E-R02: standard input exceeded the capture window
    code.bind_label(empty);
    // Owned empty Str.
    code.sub_rsp(8);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.leave_ret();
}

/// Parse the Win32 command line once (lazily, on first argc/argv call):
/// skip the executable name (quoted or bare), then tokenize arguments
/// with quote handling — `"` groups spaces, `""` is an empty argument,
/// quoted and unquoted runs concatenate (`"a"b` is `ab`). Results go
/// into `arg_data` (≤ 4080 bytes) with an index table of up to 64
/// (offset, length) entries. Truncated arguments are dropped; the parse
/// simply stops at either cap.
fn emit_argv_parse(code: &mut Code) {
    prologue(code);
    code.sub_rsp(48); // [rbp-8] cursor, [rbp-16] arg count, [rbp-24] arg_data cursor
    // If already parsed, do nothing.
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(ARGV_READY));
    code.test_rr(Reg::Rax, Reg::Rax);
    let already = code.label();
    code.jcc_label(0x85, already); // jnz — already parsed: return as-is
    // GetCommandLineA()
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(IAT_GET_COMMAND_LINE_A));
    code.add_rsp(32);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // cursor
    // --- skip the executable token ---
    let skip_ws = code.label();
    let skip_exe = code.label();
    let skip_quoted = code.label();
    let skip_bare = code.label();
    let main_loop = code.label();
    let copy_byte = code.label();
    let token_plain2 = code.label();
    let skip_ws_adv = code.label();
    code.bind_label(skip_ws);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.movzx_byte(Reg::Rcx, Reg::Rax, 0);
    code.test_r_imm32(Reg::Rcx, 0xFF);
    code.jcc_label(0x84, skip_exe); // jz — end of string
    code.cmp_r_imm8(Reg::Rcx, b' ');
    code.jcc_label(0x84, skip_ws_adv); // je — space: advance
    code.cmp_r_imm8(Reg::Rcx, b'\t');
    code.jcc_label(0x84, skip_ws_adv); // je — tab: advance
    code.jmp_label(skip_exe); // not whitespace: the executable begins
    code.bind_label(skip_ws_adv);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.jmp_label(skip_ws);
    code.bind_label(skip_exe);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.movzx_byte(Reg::Rcx, Reg::Rax, 0);
    code.test_r_imm32(Reg::Rcx, 0xFF);
    code.jcc_label(0x84, main_loop); // jz — nothing after the exe
    code.cmp_r_imm8(Reg::Rcx, b'"');
    code.jcc_label(0x85, skip_bare); // jne — bare token
    // Quoted executable: consume up to the closing quote.
    code.bind_label(skip_quoted);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.movzx_byte(Reg::Rcx, Reg::Rax, 0);
    code.test_r_imm32(Reg::Rcx, 0xFF);
    code.jcc_label(0x84, main_loop); // jz
    code.cmp_r_imm8(Reg::Rcx, b'"');
    code.jcc_label(0x85, skip_quoted); // jne — keep scanning
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.jmp_label(main_loop);
    // Bare executable: consume up to whitespace.
    code.bind_label(skip_bare);
    code.movzx_byte(Reg::Rcx, Reg::Rax, 0);
    code.test_r_imm32(Reg::Rcx, 0xFF);
    code.jcc_label(0x84, main_loop); // jz
    code.cmp_r_imm8(Reg::Rcx, b' ');
    code.jcc_label(0x84, main_loop); // je — whitespace ends the exe
    code.cmp_r_imm8(Reg::Rcx, b'\t');
    code.jcc_label(0x84, main_loop); // je
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.jmp_label(skip_bare);
    // --- main tokenize loop ---
    code.bind_label(main_loop);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // arg count = 0
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // arg_data cursor = 0
    let token_ws = code.label();
    let token_start = code.label();
    let token_done = code.label();
    let token_quote = code.label();
    let token_plain = code.label();
    let record = code.label();
    let cap_hit = code.label();
    let finish = code.label();
    let token_ws_adv = code.label();
    code.bind_label(token_ws);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.movzx_byte(Reg::Rcx, Reg::Rax, 0);
    code.test_r_imm32(Reg::Rcx, 0xFF);
    code.jcc_label(0x84, finish); // jz — end of string: parsing complete
    code.cmp_r_imm8(Reg::Rcx, b' ');
    code.jcc_label(0x84, token_ws_adv); // je — whitespace: skip
    code.cmp_r_imm8(Reg::Rcx, b'\t');
    code.jcc_label(0x84, token_ws_adv); // je
    code.jmp_label(token_start); // token begins
    code.bind_label(token_ws_adv);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.jmp_label(token_ws);
    // --- a new token begins at [rbp-8] ---
    code.bind_label(token_start);
    // offset = arg_data cursor; save it in [rbp-32]... reuse [rbp-24] as
    // the running byte cursor and track length separately in [rbp-40].
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // arg offset
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax); // arg length = 0
    code.mov_r32_imm32(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // "token started" flag
    code.jmp_label(token_plain);
    code.bind_label(token_quote);
    // Consume a quoted run: copy bytes until the closing quote.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    let quote_loop = code.label();
    code.bind_label(quote_loop);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.movzx_byte(Reg::Rcx, Reg::Rax, 0);
    code.test_r_imm32(Reg::Rcx, 0xFF);
    code.jcc_label(0x84, token_done); // jz — unterminated quote
    code.cmp_r_imm8(Reg::Rcx, b'"');
    let quote_copy = code.label();
    code.jcc_label(0x85, quote_copy); // jne — copy the byte
    // Closing quote: consume it and continue plain parsing.
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.jmp_label(token_plain);
    code.bind_label(quote_copy);
    code.mov_r_mem(Reg::R9, Reg::Rbp, -40); // length
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -24); // data cursor
    code.cmp_r_imm32(Reg::Rdx, 4080);
    code.jcc_label(0x83, cap_hit); // jae — byte cap
    code.lea_r_rip(Reg::R8, PatchKind::Bss(ARG_DATA));
    code.add_rr(Reg::R8, Reg::Rdx);
    code.mov_mem_r8(Reg::R8, 0, Reg::Rcx);
    code.add_r_imm8(Reg::Rdx, 1);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rdx);
    code.add_r_imm8(Reg::R9, 1);
    code.mov_mem_r(Reg::Rbp, -40, Reg::R9);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.jmp_label(quote_loop);
    code.bind_label(copy_byte);
    code.mov_r_mem(Reg::R9, Reg::Rbp, -40); // length
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -24); // data cursor
    code.cmp_r_imm32(Reg::Rdx, 4080);
    code.jcc_label(0x83, cap_hit); // jae — byte cap
    code.lea_r_rip(Reg::R8, PatchKind::Bss(ARG_DATA));
    code.add_rr(Reg::R8, Reg::Rdx);
    code.mov_mem_r8(Reg::R8, 0, Reg::Rcx);
    code.add_r_imm8(Reg::Rdx, 1);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rdx);
    code.add_r_imm8(Reg::R9, 1);
    code.mov_mem_r(Reg::Rbp, -40, Reg::R9);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    code.jmp_label(token_plain);
    code.bind_label(token_plain);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.movzx_byte(Reg::Rcx, Reg::Rax, 0);
    code.test_r_imm32(Reg::Rcx, 0xFF);
    code.jcc_label(0x84, token_done); // jz — token ends at NUL
    code.cmp_r_imm8(Reg::Rcx, b'"');
    code.jcc_label(0x85, token_plain2); // jne
    // Opening quote: check for `""`.
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.movzx_byte(Reg::R8, Reg::Rdx, 1);
    code.cmp_r_imm8(Reg::R8, b'"');
    code.jcc_label(0x85, token_quote); // jne — quoted run
    // `""` at the start of a token is an empty argument; inside a token
    // (`"a""b"`) it merges, contributing no bytes.
    code.mov_r_mem(Reg::R8, Reg::Rbp, -40); // current length
    let empty_merge = code.label();
    code.test_rr(Reg::R8, Reg::R8);
    code.jcc_label(0x85, empty_merge); // jnz — mid-token: merge
    code.add_r_imm8(Reg::Rdx, 2);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rdx);
    code.jmp_label(token_done); // `""` — empty argument ends here
    code.bind_label(empty_merge);
    code.add_r_imm8(Reg::Rdx, 2);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rdx);
    code.jmp_label(token_plain);
    code.bind_label(token_plain2);
    code.cmp_r_imm8(Reg::Rcx, b' ');
    code.jcc_label(0x84, token_done); // je — whitespace ends the token
    code.cmp_r_imm8(Reg::Rcx, b'\t');
    code.jcc_label(0x84, token_done); // je
    code.jmp_label(copy_byte); // copy the byte
    // --- record the completed token ---
    code.bind_label(token_done);
    // Entry: table[count] = (offset, length); count += 1. Bounded by 64.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // count
    code.cmp_r_imm32(Reg::Rcx, 64);
    code.jcc_label(0x83, record); // jae — table full
    code.lea_r_rip(Reg::Rdx, PatchKind::Bss(ARGV_TABLE));
    code.mov_rr(Reg::R8, Reg::Rcx);
    code.shl_r_imm8(Reg::R8, 4); // ×16
    code.add_rr(Reg::Rdx, Reg::R8);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -32); // offset
    code.mov_mem_r(Reg::Rdx, 0, Reg::R8);
    code.mov_r_mem(Reg::R8, Reg::Rbp, -40); // length
    code.mov_mem_r(Reg::Rdx, 8, Reg::R8);
    code.add_r_imm8(Reg::Rcx, 1);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx);
    code.bind_label(record);
    code.jmp_label(token_ws);
    code.bind_label(cap_hit);
    // Byte cap reached: stop parsing entirely (documented truncation).
    code.jmp_label(finish);
    // --- finish ---
    code.bind_label(finish);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // count
    code.mov_rip_r(Reg::Rcx, PatchKind::Bss(ARGV_COUNT));
    code.mov_r32_imm32(Reg::Rax, 1);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(ARGV_READY));
    code.bind_label(already);
    code.leave_ret();
}

/// `rt_argc() -> Int`: number of command-line arguments (excluding the
/// executable name).
fn emit_argc(code: &mut Code) {
    prologue(code);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::ArgvParse));
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(ARGV_COUNT));
    code.leave_ret();
}

/// `rt_argv(index: Int) -> Str`: the argument at `index` (0-based,
/// excluding the executable). Out-of-range indexes fail with `E-R10`;
/// the returned string is an owned heap `Str` the caller must free.
fn emit_argv(code: &mut Code) {
    prologue(code);
    // [rbp-8] result, [rbp-16] arg_data offset, [rbp-24] length.
    // The offset and length live in the frame rather than in R8/R9 because
    // both registers are volatile across the StrAlloc call below, and the
    // copy loop that consumes them must see the table's values.
    code.sub_rsp(32);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::ArgvParse));
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // index
    code.test_rr(Reg::Rax, Reg::Rax);
    let bad = code.label();
    code.jcc_label(0x8C, bad); // js
    code.mov_r_rip(Reg::Rdx, PatchKind::Bss(ARGV_COUNT));
    code.cmp_rr(Reg::Rax, Reg::Rdx);
    code.jcc_label(0x83, bad); // jae
    // table[index] = (offset, length)
    code.lea_r_rip(Reg::Rdx, PatchKind::Bss(ARGV_TABLE));
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.shl_r_imm8(Reg::Rcx, 4);
    code.add_rr(Reg::Rdx, Reg::Rcx);
    code.mov_r_mem(Reg::R8, Reg::Rdx, 0); // offset
    code.mov_r_mem(Reg::R9, Reg::Rdx, 8); // length
    code.mov_mem_r(Reg::Rbp, -16, Reg::R8); // spill offset
    code.mov_mem_r(Reg::Rbp, -24, Reg::R9); // spill length
    // StrAlloc(length)
    code.mov_rr(Reg::Rax, Reg::R9);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // Copy loop with advancing cursors: src = arg_data+offset, dst = result+8.
    // R9 holds the length (from the frame); R8 the offset.
    code.mov_r_mem(Reg::R10, Reg::Rbp, -8); // result ptr
    code.add_r_imm8(Reg::R10, 8); // dst cursor
    code.mov_r_mem(Reg::R8, Reg::Rbp, -16); // offset
    code.mov_r_mem(Reg::R9, Reg::Rbp, -24); // length
    code.lea_r_rip(Reg::R11, PatchKind::Bss(ARG_DATA));
    code.add_rr(Reg::R11, Reg::R8); // src cursor
    let copy_loop = code.label();
    let copy_done = code.label();
    code.bind_label(copy_loop);
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, copy_done); // jz
    code.movzx_byte(Reg::R8, Reg::R11, 0);
    code.mov_mem_r8(Reg::R10, 0, Reg::R8);
    code.add_r_imm8(Reg::R10, 1);
    code.add_r_imm8(Reg::R11, 1);
    code.sub_r_imm32(Reg::R9, 1);
    code.jmp_label(copy_loop);
    code.bind_label(copy_done);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.leave_ret();
    code.bind_label(bad);
    fail(code, 10); // E-R10 array index out of range
}

/// `rt_str_from_float(f: Float) -> Str`: the same deterministic decimal
/// representation `rt_print_float` writes (17 significant digits, `%g`
/// style, CRLF-terminated console form stripped), returned as an owned
/// exact-length `Str`. Reuses the dtoa pipeline verbatim through the
/// `write_redirect` sink.
fn emit_str_from_float(code: &mut Code) {
    prologue(code);
    code.sub_rsp(48); // [rbp-8] len, [rbp-16] result
    // Arm the redirect sink for this thread and reset its byte count. The
    // flag holds the owner's thread id, so another thread's print is not
    // captured into the sink (Session 143).
    code.sub_rsp(32);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::ThreadId));
    code.add_rsp(32);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(WRITE_REDIRECT));
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(FLOAT_SINK));
    // Call rt_print_float(value) — it appends digits + CRLF to the sink.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::PrintFloat));
    code.add_rsp(16);
    // Disarm the redirect.
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(WRITE_REDIRECT));
    // len = sink_count - 2 (strip the trailing CRLF); clamped to >= 0.
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(FLOAT_SINK));
    code.sub_r_imm32(Reg::Rax, 2);
    let nonneg = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x89, nonneg); // jns
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.bind_label(nonneg);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // len
    // StrAlloc(len)
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    // Copy len bytes from float_sink+8 into result+8.
    code.mov_r_mem(Reg::R9, Reg::Rbp, -8); // remaining
    let copy_loop = code.label();
    let copy_done = code.label();
    code.bind_label(copy_loop);
    code.test_rr(Reg::R9, Reg::R9);
    code.jcc_label(0x84, copy_done);
    code.lea_r_rip(Reg::R10, PatchKind::Bss(FLOAT_SINK));
    code.add_r_imm8(Reg::R10, 8);
    code.mov_r_mem(Reg::R11, Reg::Rbp, -8);
    code.sub_rr(Reg::R11, Reg::R9); // offset
    code.add_rr(Reg::R10, Reg::R11);
    code.movzx_byte(Reg::R8, Reg::R10, 0);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    code.add_r_imm8(Reg::Rdx, 8);
    code.add_rr(Reg::Rdx, Reg::R11);
    code.mov_mem_r8(Reg::Rdx, 0, Reg::R8);
    code.sub_r_imm32(Reg::R9, 1);
    code.jmp_label(copy_loop);
    code.bind_label(copy_done);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();
}

/// `rt_str_format(fmt: Str, a0: Str, a1: Str, a2: Str) -> Str`:
/// substitute `{}` placeholders with the next unused argument in order
/// (`a0`, `a1`, `a2`); `{{` and `}}` are literal braces; lone braces are
/// literal; a placeholder with no argument left is removed. Two-pass:
/// exact output length computed first, then one allocation and fill.
fn emit_str_format(code: &mut Code) {
    prologue(code);
    code.sub_rsp(64); // [rbp-8] arg index, [rbp-16] cursor/len,
    // [rbp-24] fmt ptr, [rbp-32] pass (0=length, 1=fill),
    // [rbp-40] result ptr, [rbp-48] output cursor
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // arg index
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // length
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // pass 0
    // ---- pass 1: compute the exact output length ----
    let pass1 = code.label();
    let scan_top = code.label();
    let scan_done = code.label();
    let literal = code.label();
    let close_brace = code.label();
    let open_lone = code.label();
    code.bind_label(pass1);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    // Bound the scan by the format string's length prefix (MINK image
    // strings are not NUL-terminated): remaining = [fmt].
    code.mov_r_mem(Reg::Rdx, Reg::Rax, 0);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rdx); // remaining
    code.add_r_imm8(Reg::Rax, 8); // data start (past the length prefix)
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // fmt cursor
    code.bind_label(scan_top);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -56);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, scan_done); // jz — consumed the whole format
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.movzx_byte(Reg::Rcx, Reg::Rax, 0);
    code.cmp_r_imm8(Reg::Rcx, b'{');
    code.jcc_label(0x85, close_brace); // jne
    // `{` — check the next byte.
    code.movzx_byte(Reg::Rdx, Reg::Rax, 1);
    code.cmp_r_imm8(Reg::Rdx, b'{');
    let open_escaped = code.label();
    code.jcc_label(0x85, open_escaped); // jne
    // `{{` → one literal brace.
    code.add_r_imm8(Reg::Rax, 2);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -2);
    code.add_mem_imm32(Reg::Rbp, -16, 1);
    code.jmp_label(scan_top);
    code.bind_label(open_escaped);
    code.cmp_r_imm8(Reg::Rdx, b'}');
    code.jcc_label(0x85, open_lone); // jne — lone `{`
    // `{}` — substitute the next argument if one remains.
    code.add_r_imm8(Reg::Rax, 2);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -2);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8); // arg index
    code.cmp_r_imm32(Reg::Rdx, 3);
    let no_arg1 = code.label();
    code.jcc_label(0x83, no_arg1); // jae — no argument: removed
    // length += len(arg[argi])
    code.mov_rr(Reg::R9, Reg::Rdx);
    code.shl_r_imm8(Reg::R9, 3); // ×8
    code.lea_r_mem(Reg::R10, Reg::Rbp, 24); // arg slot base: a0..a2 at [rbp+24..40]
    code.add_rr(Reg::R10, Reg::R9);
    code.mov_r_mem(Reg::R11, Reg::R10, 0); // arg Str ptr
    code.mov_r_mem(Reg::R10, Reg::R11, 0); // len of the arg Str
    code.add_mem_r(Reg::Rbp, -16, Reg::R10);
    code.add_mem_imm32(Reg::Rbp, -8, 1); // arg index += 1
    code.jmp_label(scan_top);
    code.bind_label(no_arg1);
    // The placeholder is still consumed (removed from the output); the
    // fmt advance and remaining decrement already happened above.
    code.jmp_label(scan_top);
    code.bind_label(open_lone);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -1);
    code.add_mem_imm32(Reg::Rbp, -16, 1);
    code.jmp_label(scan_top);
    code.bind_label(close_brace);
    code.cmp_r_imm8(Reg::Rcx, b'}');
    code.jcc_label(0x85, literal); // jne — ordinary byte
    code.movzx_byte(Reg::Rdx, Reg::Rax, 1);
    code.cmp_r_imm8(Reg::Rdx, b'}');
    let close_escaped = code.label();
    code.jcc_label(0x85, close_escaped); // jne
    // `}}` → one literal brace.
    code.add_r_imm8(Reg::Rax, 2);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -2);
    code.add_mem_imm32(Reg::Rbp, -16, 1);
    code.jmp_label(scan_top);
    code.bind_label(close_escaped);
    // Lone `}` → literal.
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -1);
    code.add_mem_imm32(Reg::Rbp, -16, 1);
    code.jmp_label(scan_top);
    code.bind_label(literal);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -1);
    code.add_mem_imm32(Reg::Rbp, -16, 1);
    code.jmp_label(scan_top);
    code.bind_label(scan_done);
    // Allocate the exact-length result.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax); // result ptr
    // ---- pass 2: fill the output ----
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // arg index = 0
    code.mov_mem_r(Reg::Rbp, -48, Reg::Rax); // output cursor = 0
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // fmt ptr
    code.add_r_imm8(Reg::Rax, 8); // data start (past the length prefix)
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0);
    code.mov_mem_r(Reg::Rbp, -56, Reg::Rax); // remaining
    let fill_top = code.label();
    let fill_done = code.label();
    let fill_literal = code.label();
    let fill_open_lone = code.label();
    let fill_close = code.label();
    let fill_byte = code.label();
    code.bind_label(fill_top);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -56);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, fill_done); // jz — consumed the whole format
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.movzx_byte(Reg::Rcx, Reg::Rax, 0);
    code.cmp_r_imm8(Reg::Rcx, b'{');
    code.jcc_label(0x85, fill_close); // jne
    code.movzx_byte(Reg::Rdx, Reg::Rax, 1);
    code.cmp_r_imm8(Reg::Rdx, b'{');
    let fill_open_esc = code.label();
    code.jcc_label(0x85, fill_open_esc); // jne
    code.add_r_imm8(Reg::Rax, 2);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -2);
    code.mov_r32_imm32(Reg::Rcx, b'{' as u32);
    code.jmp_label(fill_byte);
    code.bind_label(fill_open_esc);
    code.cmp_r_imm8(Reg::Rdx, b'}');
    code.jcc_label(0x85, fill_open_lone); // jne
    code.add_r_imm8(Reg::Rax, 2);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -2);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8); // arg index
    code.cmp_r_imm32(Reg::Rdx, 3);
    let no_arg2 = code.label();
    code.jcc_label(0x83, no_arg2); // jae — no argument: skip
    // Copy arg[argi] bytes into the output.
    code.mov_rr(Reg::R9, Reg::Rdx);
    code.shl_r_imm8(Reg::R9, 3);
    code.lea_r_mem(Reg::R10, Reg::Rbp, 24);
    code.add_rr(Reg::R10, Reg::R9);
    code.mov_r_mem(Reg::R10, Reg::R10, 0); // arg Str ptr
    code.mov_r_mem(Reg::R11, Reg::R10, 0); // arg length
    code.add_r_imm8(Reg::R10, 8); // data start
    let arg_copy = code.label();
    let arg_done = code.label();
    code.bind_label(arg_copy);
    code.test_rr(Reg::R11, Reg::R11);
    code.jcc_label(0x84, arg_done);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -48); // out cursor
    code.mov_r_mem(Reg::R8, Reg::Rbp, -40);
    code.add_r_imm8(Reg::R8, 8);
    code.add_rr(Reg::R8, Reg::Rcx); // dst = result+8+out
    code.movzx_byte(Reg::Rcx, Reg::R10, 0);
    code.mov_mem_r8(Reg::R8, 0, Reg::Rcx);
    code.add_r_imm8(Reg::R10, 1);
    code.add_mem_imm32(Reg::Rbp, -48, 1);
    code.sub_r_imm32(Reg::R11, 1);
    code.jmp_label(arg_copy);
    code.bind_label(arg_done);
    code.add_mem_imm32(Reg::Rbp, -8, 1);
    code.jmp_label(fill_top);
    code.bind_label(no_arg2);
    // The placeholder is still consumed (removed from the output); the
    // fmt advance and remaining decrement already happened above.
    code.jmp_label(fill_top);
    code.bind_label(fill_open_lone);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -1);
    code.mov_r32_imm32(Reg::Rcx, b'{' as u32);
    code.jmp_label(fill_byte);
    code.bind_label(fill_close);
    code.cmp_r_imm8(Reg::Rcx, b'}');
    code.jcc_label(0x85, fill_literal);
    code.movzx_byte(Reg::Rdx, Reg::Rax, 1);
    code.cmp_r_imm8(Reg::Rdx, b'}');
    let fill_close_esc = code.label();
    code.jcc_label(0x85, fill_close_esc);
    code.add_r_imm8(Reg::Rax, 2);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -2);
    code.mov_r32_imm32(Reg::Rcx, b'}' as u32);
    code.jmp_label(fill_byte);
    code.bind_label(fill_close_esc);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -1);
    code.mov_r32_imm32(Reg::Rcx, b'}' as u32);
    code.jmp_label(fill_byte);
    code.bind_label(fill_literal);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.add_mem_imm32(Reg::Rbp, -56, -1);
    code.jmp_label(fill_byte);
    code.bind_label(fill_byte);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -48); // out cursor
    code.mov_r_mem(Reg::R8, Reg::Rbp, -40);
    code.add_r_imm8(Reg::R8, 8);
    code.add_rr(Reg::R8, Reg::Rdx);
    code.mov_mem_r8(Reg::R8, 0, Reg::Rcx);
    code.add_mem_imm32(Reg::Rbp, -48, 1);
    code.jmp_label(fill_top);
    code.bind_label(fill_done);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40);
    code.leave_ret();
}

// ===========================================================================
// Crypto services (Session 71)
// ===========================================================================

/// `rt_crypto_init() -> Int`: Load bcrypt.dll, resolve BCryptGenRandom.
/// Returns 0 on success, -1 on error.
fn emit_crypto_init(code: &mut Code) {
    prologue(code);
    let already = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(CRYPTO_DLL));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, already); // jnz: already loaded

    // Write "bcrypt.dll\0" to temp area
    let dll_name = NET_RECV_BUF; // reuse temp area (crypto init happens before any recv)
    // "bcrypt.d" = 0x642E747079726362 in LE
    code.movabs(Reg::Rax, u64::from_le_bytes(*b"bcrypt.d"));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(dll_name));
    // "ll\0..." = 0x000000006C6C in LE
    code.movabs(Reg::Rax, u64::from_le_bytes(*b"ll\0\0\0\0\0\0"));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(dll_name + 8));

    // LoadLibraryA("bcrypt.dll")
    code.lea_r_rip(Reg::Rcx, PatchKind::Bss(dll_name));
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(32)); // LoadLibraryA
    code.add_rsp(32);
    code.test_rr(Reg::Rax, Reg::Rax);
    let fail = code.label();
    code.jcc_label(0x84, fail);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(CRYPTO_DLL));

    // Resolve BCryptGenRandom
    let func_name = NET_RECV_BUF + 32;
    code.movabs(Reg::Rax, u64::from_le_bytes(*b"BCryptGe"));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(func_name));
    code.movabs(Reg::Rax, u64::from_le_bytes(*b"nRandom\0"));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(func_name + 8));

    code.mov_r_rip(Reg::Rcx, PatchKind::Bss(CRYPTO_DLL));
    code.lea_r_rip(Reg::Rdx, PatchKind::Bss(func_name));
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(33)); // GetProcAddress
    code.add_rsp(32);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, fail);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(CRYPTO_TABLE));

    // Return 0 (success)
    code.bind_label(already);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
    code.bind_label(fail);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
}

/// `rt_crypto_random_bytes(buf, len) -> Int`: Fill buf with len secure random bytes.
/// Returns 0 on success, -1 on error.
fn emit_crypto_random_bytes(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16);
    code.mov_r_mem(Reg::R10, Reg::Rbp, 16); // buf ptr
    code.mov_r_mem(Reg::R11, Reg::Rbp, 24); // len
    // BCryptGenRandom(NULL, buf+8, len, BCRYPT_USE_SYSTEM_PREFERRED_RNG=0x00000002)
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // hAlgorithm = NULL
    code.lea_r_mem(Reg::Rdx, Reg::R10, 8); // buf+8 = data area
    code.mov_rr(Reg::R8, Reg::R11); // length
    code.movabs(Reg::R9, 2); // flags = BCRYPT_USE_SYSTEM_PREFERRED_RNG
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(CRYPTO_TABLE));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    // NTSTATUS: 0 = success
    code.test_rr(Reg::Rax, Reg::Rax);
    let ok = code.label();
    code.jcc_label(0x84, ok);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.leave_ret();
    code.bind_label(ok);
    // Set string length
    code.mov_r_mem(Reg::R10, Reg::Rbp, 24);
    code.mov_r_mem(Reg::R11, Reg::Rbp, 16);
    code.mov_mem_r(Reg::R11, 0, Reg::R10);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
}

/// `rt_crypto_random_int() -> Int`: Return a cryptographically secure 64-bit random integer.
fn emit_crypto_random_int(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16);
    // Use [rbp-8] as the 8-byte temp buffer
    code.mov_mem_imm32(Reg::Rbp, -8, 0);
    // BCryptGenRandom(NULL, &buf, 8, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
    code.xor_rr32(Reg::Rcx, Reg::Rcx);
    code.lea_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.movabs(Reg::R8, 8);
    code.movabs(Reg::R9, 2);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(CRYPTO_TABLE));
    code.sub_rsp(32);
    code.call_rax();
    code.add_rsp(32);
    code.test_rr(Reg::Rax, Reg::Rax);
    let ok = code.label();
    code.jcc_label(0x84, ok);
    code.add_rsp(16);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
    code.bind_label(ok);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.add_rsp(16);
    code.leave_ret();
}

/// `rt_crypto_secure_zero(ptr, len)`: Securely zero memory.
fn emit_crypto_secure_zero(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::R10, Reg::Rbp, 16); // ptr
    code.mov_r_mem(Reg::R11, Reg::Rbp, 24); // len
    let loop_start = code.label();
    let loop_done = code.label();
    code.bind_label(loop_start);
    code.test_rr(Reg::R11, Reg::R11);
    code.jcc_label(0x84, loop_done);
    code.mov_mem_imm32(Reg::R10, 0, 0);
    code.add_r_imm8(Reg::R10, 1);
    code.sub_r_imm32(Reg::R11, 1);
    code.jmp_label(loop_start);
    code.bind_label(loop_done);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
}

// ===========================================================================
// Filesystem stubs (Session 56 — prevent compiler panics, real Win32 calls TBD)
// ===========================================================================

/// `rt_to_cstr(s: Str) -> Ptr<Int>`: allocate a null-terminated copy of s.
/// The buffer is allocated on the runtime heap and must be freed with
/// `rt_free_cstr`.
fn emit_to_cstr(code: &mut Code) {
    prologue(code);
    // s at [rbp+16]
    code.sub_rsp(8);
    code.mov_r_mem(Reg::R10, Reg::Rbp, 16); // s ptr
    // len = [s]
    code.mov_r_mem(Reg::Rcx, Reg::R10, 0);
    // alloc(len + 1)
    code.add_r_imm8(Reg::Rcx, 1); // len + 1 for null terminator
    code.mov_rr(Reg::Rax, Reg::Rcx); // size into rax for push
    code.sub_rsp(8); // alignment padding for 1-arg call
    code.u8(0x50); // push rax (size)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(16);
    // Rax = allocated buffer
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // save buf
    // copy loop: for i in 0..len { buf[i] = s[8+i] }
    // String layout: [8-byte length prefix][data bytes]. Data starts at s+8.
    code.mov_r_mem(Reg::R10, Reg::Rbp, 16); // s ptr
    code.mov_r_mem(Reg::R11, Reg::R10, 0); // len
    code.mov_r_mem(Reg::R9, Reg::Rbp, -8); // buf
    code.mov_rr(Reg::R10, Reg::Rax); // R10 = buf cursor
    let loop_start = code.label();
    let loop_done = code.label();
    code.bind_label(loop_start);
    code.test_rr(Reg::R11, Reg::R11);
    code.jcc_label(0x84, loop_done); // jz done
    // R8 = s+8 (data start)
    code.mov_r_mem(Reg::R8, Reg::Rbp, 16);
    code.add_r_imm8(Reg::R8, 8);
    // Compute offset = original_len - R11
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rdx, Reg::Rdx, 0); // original len
    code.mov_rr(Reg::Rax, Reg::Rdx);
    code.sub_rr(Reg::Rax, Reg::R11); // offset
    // Load byte from s[8+offset]
    code.add_rr(Reg::R8, Reg::Rax);
    code.movzx_byte(Reg::Rdx, Reg::R8, 0);
    // Store byte to buf[offset]
    code.mov_r_mem(Reg::R9, Reg::Rbp, -8);
    code.add_rr(Reg::R9, Reg::Rax);
    code.mov_mem_r8(Reg::R9, 0, Reg::Rdx);
    code.sub_r_imm32(Reg::R11, 1);
    code.jmp_label(loop_start);
    code.bind_label(loop_done);
    // null terminate: a SINGLE-byte store at buf[len]. (A wider store
    // here would spill zeros past the end of a small CStr block into an
    // adjacent live allocation — that corrupted the next CStr's first
    // bytes and made SetEnvironmentVariableA fail with error 87 when the
    // free-list reused the neighboring block.)
    code.mov_r_mem(Reg::R9, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0); // len
    code.add_rr(Reg::R9, Reg::Rax);
    code.mov_mem_imm8(Reg::R9, 0, 0); // buf[len] = 0
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.leave_ret();
}

/// `rt_free_cstr(p: Ptr<Int>)`: free a buffer allocated by `rt_to_cstr`.
fn emit_free_cstr(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // ptr
    code.u8(0x50); // push rax
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Free));
    code.add_rsp(8);
    code.leave_ret();
}

/// Helper: convert a MINK Str (ptr at `reg`) to a null-terminated C string
/// via `rt_to_cstr`. Returns the CStr pointer in RAX.
/// Clobbers RCX, RDX, R8. Caller must have 16-byte aligned RSP.
fn to_cstr(code: &mut Code, str_reg: Reg) {
    if str_reg != Reg::Rax {
        code.mov_rr(Reg::Rax, str_reg);
    }
    code.sub_rsp(8); // padding for 1-arg call
    code.u8(0x50); // push rax (str ptr)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::ToCstr));
    code.add_rsp(16); // pop arg + padding
    // Rax = CStr pointer
}

/// Helper: free a CStr via `rt_free_cstr`. Clobbers RAX.
fn free_cstr(code: &mut Code, cstr_reg: Reg) {
    if cstr_reg != Reg::Rax {
        code.mov_rr(Reg::Rax, cstr_reg);
    }
    code.sub_rsp(8); // padding
    code.u8(0x50); // push rax (cstr ptr)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::FreeCstr));
    code.add_rsp(16); // pop arg + padding
}

/// IAT indices for kernel32 filesystem functions (numeric constants).
const IAT_GET_STD_HANDLE: u32 = 0;
const IAT_WRITE_FILE: u32 = 1;
const IAT_CREATE_FILE_A: u32 = 2;
const IAT_CLOSE_HANDLE: u32 = 3;
const IAT_READ_FILE: u32 = 4;
const IAT_GET_FILE_ATTRIBUTES_A: u32 = 5;
const IAT_GET_FILE_SIZE: u32 = 6;
const IAT_FIND_FIRST_FILE_A: u32 = 7;
const IAT_FIND_NEXT_FILE_A: u32 = 8;
const IAT_FIND_CLOSE: u32 = 9;
const IAT_CREATE_DIRECTORY_A: u32 = 10;
const IAT_REMOVE_DIRECTORY_A: u32 = 11;
const IAT_DELETE_FILE_A: u32 = 12;
const IAT_MOVE_FILE_A: u32 = 13;
const IAT_COPY_FILE_A: u32 = 14;
const IAT_GET_CURRENT_DIRECTORY_A: u32 = 15;
const IAT_SET_CURRENT_DIRECTORY_A: u32 = 16;
const IAT_CREATE_PIPE_A: u32 = 17;
const IAT_CREATE_PROCESS_A: u32 = 18;
const IAT_GET_EXIT_CODE_PROCESS: u32 = 19;
const IAT_WAIT_FOR_SINGLE_OBJECT: u32 = 20;
const IAT_SET_HANDLE_INFORMATION: u32 = 23;
const IAT_PEEK_NAMED_PIPE: u32 = 34;
// --- Session 99: Windows Wave A tranche 1 ---
const IAT_GET_ENVIRONMENT_VARIABLE_A: u32 = 28;
const IAT_SET_ENVIRONMENT_VARIABLE_A: u32 = 29;
const IAT_SLEEP: u32 = 35;
/// `kernel32!TerminateProcess`, already imported for the process module.
const IAT_TERMINATE_PROCESS: u32 = super::pe::iat::TERMINATE_PROCESS;
const IAT_GET_COMMAND_LINE_A: u32 = 36;
const IAT_CREATE_THREAD: u32 = 37;
const IAT_EXIT_THREAD: u32 = 38;
const IAT_GET_CURRENT_THREAD_ID: u32 = 39;
// --- Per-thread runtime scratch (Session 144) ---
const IAT_TLS_ALLOC: u32 = 41;
const IAT_TLS_GET_VALUE: u32 = 42;
const IAT_TLS_SET_VALUE: u32 = 43;
// --- Session 125: growable heap ---
const IAT_VIRTUAL_ALLOC: u32 = 40;
// --- Session 206: exact 64-bit file sizes ---
const IAT_GET_FILE_SIZE_EX: u32 = super::pe::iat::GET_FILE_SIZE_EX;

const IAT_STD_INPUT_HANDLE: i32 = -10;

/// `rt_fs_exists(path: Str) -> Bool`.
/// GetFileAttributesA returns INVALID_HANDLE_VALUE (0xFFFFFFFF) on error.
fn emit_fs_exists(code: &mut Code) {
    prologue(code);
    // [rbp+16] = path Str ptr. Convert to C string.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    // Spill: [rbp-8]=cstr, [rbp-16]=handle (32 bytes for alignment)
    code.sub_rsp(32);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // [rbp-8] = cstr
    // CreateFileA(cstr, GENERIC_READ=0x80000000, FILE_SHARE_READ=1, NULL,
    //             OPEN_EXISTING=3, 0, NULL)
    // 4 reg args + 3 stack args. Need 32 shadow + 24 stack + 8 pad = 64
    code.sub_rsp(64); // RSP = RBP-96
    code.mov_rr(Reg::Rcx, Reg::Rax); // lpFileName
    code.movabs(Reg::Rdx, 0x8000_0000u64); // dwDesiredAccess = GENERIC_READ
    code.mov_r32_imm32(Reg::R8, 7); // dwShareMode = FILE_SHARE_READ | WRITE | DELETE, so a file another program is writing can still be read
    code.xor_rr32(Reg::R9, Reg::R9); // lpSecurityAttributes = NULL
    code.mov_mem_imm32(Reg::Rsp, 32, 3); // dwCreationDisposition = OPEN_EXISTING
    code.mov_mem_imm32(Reg::Rsp, 40, 0x0200_0000); // dwFlagsAndAttributes = FILE_FLAG_BACKUP_SEMANTICS (allows dirs)
    code.mov_mem_imm32(Reg::Rsp, 48, 0);
    code.call_rip(PatchKind::Iat(IAT_CREATE_FILE_A));
    code.add_rsp(64); // cleanup: RSP = RBP-32
    // Rax = HANDLE
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // [rbp-16] = handle
    // Check INVALID_HANDLE_VALUE (0xFFFFFFFFFFFFFFFF)
    code.cmp_r_imm32(Reg::Rax, 0xFF_FF_FF_FFu32);
    let not_found = code.label();
    code.jcc_label(0x84, not_found); // je: invalid handle => not found
    // File exists - close the handle
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // handle
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);
    code.movabs(Reg::Rax, 1u64); // exists = 1
    let done = code.label();
    code.jmp_label(done);
    code.bind_label(not_found);
    code.movabs(Reg::Rax, 0u64); // not exists = 0
    code.bind_label(done);
    // Save return value before free_cstr clobbers RAX
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    // Free CStr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    // Restore return value
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.leave_ret();
}

/// `rt_fs_file_size(path: Str) -> Int`.
/// Opens the file, reads its exact 64-bit size via GetFileSizeEx, closes it.
/// `GetFileSize` reported only the low DWORD, so files at or above 4 GiB were
/// silently truncated to their size modulo 4 GiB (Session 206).
fn emit_fs_file_size(code: &mut Code) {
    prologue(code);
    // [rbp+16] = path Str ptr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    // Spill: [rbp-8]=cstr, [rbp-16]=handle, [rbp-24]=saved size (32 bytes, 16-aligned)
    code.sub_rsp(32);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // [rbp-8] = cstr
    // CreateFileA(cstr, GENERIC_READ=0x80000000, FILE_SHARE_READ=1, NULL, OPEN_EXISTING=3, 0, NULL)
    // Win64: 4 reg args + 3 stack args. Need 32 shadow + 24 stack + 8 pad = 64 bytes
    code.sub_rsp(64); // RSP = RBP-96 ≡ 0 mod 16
    code.mov_rr(Reg::Rcx, Reg::Rax); // lpFileName
    code.movabs(Reg::Rdx, 0x8000_0000u64); // dwDesiredAccess = GENERIC_READ
    code.mov_r32_imm32(Reg::R8, 7); // dwShareMode = FILE_SHARE_READ | WRITE | DELETE, so a file another program is writing can still be read
    code.xor_rr32(Reg::R9, Reg::R9); // lpSecurityAttributes = NULL
    code.mov_mem_imm32(Reg::Rsp, 32, 3); // dwCreationDisposition = OPEN_EXISTING
    code.mov_mem_imm32(Reg::Rsp, 40, 0); // dwFlagsAndAttributes = 0
    code.mov_mem_imm32(Reg::Rsp, 48, 0); // hTemplateFile = NULL
    code.call_rip(PatchKind::Iat(IAT_CREATE_FILE_A));
    code.add_rsp(64); // cleanup: RSP = RBP-32
    // Rax = HANDLE
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // [rbp-16] = handle
    // Check INVALID_HANDLE_VALUE (0xFFFFFFFFFFFFFFFF)
    code.cmp_r_imm32(Reg::Rax, 0xFF_FF_FF_FFu32);
    let err = code.label();
    code.jcc_label(0x84, err); // je
    // GetFileSizeEx(handle, &large_integer) — 2 reg args, 0 stack args.
    // [rbp-32] holds the LARGE_INTEGER; [rbp-24] holds the returned size.
    code.sub_rsp(32); // shadow only: RSP = RBP-64 ≡ 0 mod 16
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // hFile
    code.lea_r_mem(Reg::Rdx, Reg::Rbp, -32); // lpFileSize
    code.call_rip(PatchKind::Iat(IAT_GET_FILE_SIZE_EX));
    code.add_rsp(32);
    // Session 206: the BOOL result must be checked. Before this, a failed
    // query returned whatever happened to be in RAX as the file size.
    let have_size = code.label();
    let size_saved = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, have_size); // jnz — query succeeded
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64); // -1
    code.jmp_label(size_saved);
    code.bind_label(have_size);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32); // exact 64-bit size
    code.bind_label(size_saved);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // save size
    // CloseHandle — 1 reg arg, 0 stack args
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // handle
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);
    // Return saved size
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    let end = code.label();
    code.jmp_label(end);
    code.bind_label(err);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64); // -1
    code.bind_label(end);
    // Save return value before free_cstr clobbers RAX
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    // Free CStr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    // Restore return value
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.leave_ret();
}

/// `rt_fs_read(path: Str) -> Str`.
/// Opens the file, reads its entire contents, returns as a new Str.
fn emit_fs_read(code: &mut Code) {
    prologue(code);
    // [rbp+16] = path Str ptr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    // Spill: [rbp-8]=cstr [rbp-16]=handle [rbp-24]=size [rbp-32]=result_ptr
    // [rbp-40]=bytes_read (zeroed before ReadFile: it writes a DWORD)
    // [rbp-48]=LARGE_INTEGER size from GetFileSizeEx
    code.sub_rsp(64);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // cstr
    // CreateFileA(cstr, GENERIC_READ, FILE_SHARE_READ|WRITE|DELETE, NULL, OPEN_EXISTING, 0, NULL)
    code.sub_rsp(64); // 32 shadow + 24 stack args + 8 pad = 64
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.movabs(Reg::Rdx, 0x8000_0000u64);
    code.mov_r32_imm32(Reg::R8, 7); // FILE_SHARE_READ | WRITE | DELETE
    code.xor_rr32(Reg::R9, Reg::R9);
    code.mov_mem_imm32(Reg::Rsp, 32, 3); // OPEN_EXISTING
    code.mov_mem_imm32(Reg::Rsp, 40, 0);
    code.mov_mem_imm32(Reg::Rsp, 48, 0);
    code.call_rip(PatchKind::Iat(IAT_CREATE_FILE_A));
    code.add_rsp(64);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // handle
    // Check INVALID_HANDLE_VALUE
    code.cmp_r_imm32(Reg::Rax, 0xFF_FF_FF_FFu32);
    let err = code.label();
    code.jcc_label(0x84, err);
    // GetFileSizeEx(handle, &large_integer). Session 206: the 32-bit
    // `GetFileSize` silently truncated files at or above 4 GiB, and its
    // `INVALID_FILE_SIZE` failure value was indistinguishable from a real
    // 4 GiB-1 length. A failed query and a file too large for the arena are
    // both refused as an owned empty Str, never truncated.
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // hFile
    code.lea_r_mem(Reg::Rdx, Reg::Rbp, -48); // lpFileSize
    code.call_rip(PatchKind::Iat(IAT_GET_FILE_SIZE_EX));
    code.add_rsp(32);
    let unreadable = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, unreadable); // jz — size query failed
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -48); // exact 64-bit size
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // size
    // A Str of `size` needs 16 header bytes; refuse anything that could not
    // fit the arena instead of letting StrAlloc abort with E-R02.
    code.cmp_r_imm32(Reg::Rax, (HEAP_MAX_BYTES - 16) as u32);
    code.jcc_label(0x87, unreadable); // ja — larger than the arena
    // StrAlloc(size)
    code.sub_rsp(8);
    code.u8(0x50); // push rax (size)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // result ptr
    // ReadFile(handle, result+8, size, &bytes_read, NULL)
    // 5 args: 4 reg + 1 stack. Need 32 shadow + 8 stack + 8 pad = 48
    //
    // Session 203: the transferred-byte count goes to a stack slot rather
    // than the shared `BSS.bytes_written` scratch, so concurrent readers
    // cannot cross their lengths. The slot is zeroed first because ReadFile
    // writes only a DWORD; the 64-bit load below then has a defined high
    // half.
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -40, Reg::Rax);
    code.sub_rsp(48);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // handle
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -32); // lpBuffer = result
    code.add_r_imm8(Reg::Rdx, 8); // skip length prefix
    code.mov_r_mem(Reg::R8, Reg::Rbp, -24); // nNumberOfBytesToRead
    code.lea_r_mem(Reg::R9, Reg::Rbp, -40); // &bytes_read
    code.mov_mem_imm32(Reg::Rsp, 32, 0); // lpOverlapped = NULL
    code.call_rip(PatchKind::Iat(IAT_READ_FILE));
    code.add_rsp(48);
    // Session 203: honour the BOOL and the transferred byte count. A failed
    // read returns an owned empty Str (the documented "cannot read" result);
    // a short read returns exactly the bytes transferred, never the
    // uninitialised tail of the allocation. The length prefix must describe
    // the data, not the size that was requested at open time.
    let read_failed = code.label();
    let read_done = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, read_failed); // jz — ReadFile returned FALSE
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -40); // bytes actually transferred
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -32);
    code.mov_mem_r(Reg::Rdx, 0, Reg::Rax); // Str length = bytes_read
    code.jmp_label(read_done);
    code.bind_label(read_failed);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -32);
    code.mov_mem_r(Reg::Rdx, 0, Reg::Rax); // owned empty Str
    code.bind_label(read_done);
    // CloseHandle
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);
    // Return result
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    let end = code.label();
    code.jmp_label(end);
    // Size failure or a file larger than the arena: close the open handle,
    // then fall through to the owned-empty-string result.
    code.bind_label(unreadable);
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);
    // Error path (invalid handle: nothing to close): return empty string
    code.bind_label(err);
    code.sub_rsp(8);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.bind_label(end);
    // Save return value before free_cstr clobbers RAX
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax);
    // Free CStr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    // Restore return value
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -32);
    code.leave_ret();
}

/// `rt_fs_write(path: Str, data: Str) -> Int`.
/// Creates/overwrites the file with data. Returns bytes written.
fn emit_fs_write(code: &mut Code) {
    prologue(code);
    // [rbp+16] = path, [rbp+24] = data
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    // Spill: [rbp-8]=cstr [rbp-16]=handle [rbp-24]=bytes_written [rbp-32]=data_ptr
    code.sub_rsp(32);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // cstr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rax); // data ptr
    // CreateFileA(cstr, GENERIC_WRITE=0x40000000, 0, NULL, CREATE_ALWAYS=2, 0, NULL)
    code.sub_rsp(64); // 32 shadow + 24 stack args + 8 pad
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.movabs(Reg::Rdx, 0x4000_0000u64); // GENERIC_WRITE
    code.xor_rr32(Reg::R8, Reg::R8); // dwShareMode = 0
    code.xor_rr32(Reg::R9, Reg::R9); // lpSecurityAttributes = NULL
    code.mov_mem_imm32(Reg::Rsp, 32, 2); // CREATE_ALWAYS
    code.mov_mem_imm32(Reg::Rsp, 40, 0);
    code.mov_mem_imm32(Reg::Rsp, 48, 0);
    code.call_rip(PatchKind::Iat(IAT_CREATE_FILE_A));
    code.add_rsp(64);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // handle
    // Check INVALID_HANDLE_VALUE
    code.cmp_r_imm32(Reg::Rax, 0xFF_FF_FF_FFu32);
    let err = code.label();
    code.jcc_label(0x84, err);
    // WriteFile(handle, data+8, [data], &bytes_written, NULL)
    // 5 args: 4 reg + 1 stack. 32 shadow + 8 stack + 8 pad = 48
    code.sub_rsp(48);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // handle
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -32); // data ptr
    code.add_r_imm8(Reg::Rdx, 8); // skip length prefix
    code.mov_r_mem(Reg::R8, Reg::Rbp, -32);
    code.mov_r_mem(Reg::R8, Reg::R8, 0); // data len
    code.lea_r_rip(Reg::R9, PatchKind::Bss(BSS.bytes_written as u32));
    code.mov_mem_imm32(Reg::Rsp, 32, 0); // lpOverlapped = NULL
    code.call_rip(PatchKind::Iat(IAT_WRITE_FILE));
    code.add_rsp(48);
    // CloseHandle
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);
    // Return bytes_written
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(BSS.bytes_written as u32));
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // save
    let end = code.label();
    code.jmp_label(end);
    code.bind_label(err);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.bind_label(end);
    // Free path CStr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    // Return result
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.leave_ret();
}

/// `rt_fs_create_dir(path: Str) -> Int`.
/// CreateDirectoryA returns BOOL (0 = fail).
fn emit_fs_create_dir(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    // Spill: cstr at [rbp-8], needs to be OUTSIDE shadow space
    code.sub_rsp(32); // [rbp-8]=cstr; shadow will be at [rbp-40..rbp-9]
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // cstr
    // CreateDirectoryA(cstr, NULL) — 2 reg args, 0 stack args
    code.sub_rsp(32); // shadow: RSP = RBP-64 ≡ 0 mod 16
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.xor_rr32(Reg::Rdx, Reg::Rdx); // lpSecurityAttributes = NULL
    code.call_rip(PatchKind::Iat(IAT_CREATE_DIRECTORY_A));
    code.add_rsp(32);
    // Rax = BOOL (nonzero=success). Invert: 0=success, nonzero=error.
    code.test_rr(Reg::Rax, Reg::Rax);
    let is_ok = code.label();
    code.jcc_label(0x85, is_ok); // jnz: nonzero=Win32 success
    code.mov_r32_imm32(Reg::Rax, 1); // error = 1
    let end = code.label();
    code.jmp_label(end);
    code.bind_label(is_ok);
    code.xor_rr32(Reg::Rax, Reg::Rax); // success = 0
    code.bind_label(end);
    // Save return value before free_cstr clobbers RAX
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    // Free CStr
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    // Restore return value
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();
}

// ---------------------------------------------------------------------------
// Directory enumeration (Session 108, S28)
// ---------------------------------------------------------------------------

/// `WIN32_FIND_DATAA` size in bytes.
const FIND_DATA_SIZE: i32 = 320;
/// Offset of `cFileName` within `WIN32_FIND_DATAA`.
const FIND_DATA_NAME_OFFSET: i32 = 44;
/// Byte offset of the `WIN32_FIND_DATAA` record inside the handle block.
const DIR_STATE_DATA: i32 = 8;
/// Size of the opaque enumeration handle block (handle + find data).
const DIR_STATE_SIZE: u32 = (DIR_STATE_DATA as u32) + (FIND_DATA_SIZE as u32);

/// `rt_dir_open(path: Str) -> Ptr<Int>` (Session 108, S28).
///
/// Builds the wildcard pattern `path\*`, opens a `FindFirstFileA`
/// enumeration, and returns an opaque handle to a heap block holding the
/// Win32 find handle plus the `WIN32_FIND_DATAA` record. The caller owns
/// the handle and must release it with `rt_dir_close`; an unclosed handle
/// is reported as a leak by `rt_exit`, matching MINK's ownership rules.
/// Returns 0 when the directory cannot be opened.
fn emit_dir_open(code: &mut Code) {
    prologue(code);
    // [rbp+16] = path Str ptr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax); // Rax = CStr
    // Frame: [rbp-8]=cstr [rbp-16]=pattern [rbp-24]=state [rbp-32]=path_len
    code.sub_rsp(64);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // strlen(cstr)
    code.mov_rr(Reg::R10, Reg::Rax);
    code.xor_rr32(Reg::Rcx, Reg::Rcx);
    let len_loop = code.label();
    let len_done = code.label();
    code.bind_label(len_loop);
    code.movzx_byte(Reg::Rdx, Reg::R10, 0);
    code.test_rr(Reg::Rdx, Reg::Rdx);
    code.jcc_label(0x84, len_done);
    code.add_r_imm8(Reg::R10, 1);
    code.add_r_imm8(Reg::Rcx, 1);
    code.jmp_label(len_loop);
    code.bind_label(len_done);
    code.mov_mem_r(Reg::Rbp, -32, Reg::Rcx); // path_len
    // pattern = rt_alloc(path_len + 3) — '\' '*' NUL
    code.add_r_imm8(Reg::Rcx, 3);
    code.mov_rr(Reg::Rax, Reg::Rcx);
    code.sub_rsp(8);
    code.u8(0x50); // push size
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // pattern
    // Copy the path, then append '\', '*', NUL.
    code.mov_r_mem(Reg::R10, Reg::Rbp, -8);
    code.mov_r_mem(Reg::R11, Reg::Rbp, -16);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -32);
    let copy_loop = code.label();
    let copy_done = code.label();
    code.bind_label(copy_loop);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, copy_done);
    code.movzx_byte(Reg::Rdx, Reg::R10, 0);
    code.mov_mem_r8(Reg::R11, 0, Reg::Rdx);
    code.add_r_imm8(Reg::R10, 1);
    code.add_r_imm8(Reg::R11, 1);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.jmp_label(copy_loop);
    code.bind_label(copy_done);
    code.mov_mem_imm8(Reg::R11, 0, 92); // '\'
    code.mov_mem_imm8(Reg::R11, 1, 42); // '*'
    code.mov_mem_imm8(Reg::R11, 2, 0); // NUL
    // state = rt_alloc(336)
    code.mov_r32_imm32(Reg::Rax, DIR_STATE_SIZE);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Alloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // state
    // FindFirstFileA(pattern, state + 8)
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_rr(Reg::Rdx, Reg::Rax);
    code.add_r_imm8(Reg::Rdx, DIR_STATE_DATA as u8);
    code.call_rip(PatchKind::Iat(IAT_FIND_FIRST_FILE_A));
    code.add_rsp(32);
    code.cmp_r_imm32(Reg::Rax, 0xFF_FF_FF_FFu32);
    let bad = code.label();
    let end = code.label();
    code.jcc_label(0x84, bad);
    // state->handle = handle
    code.mov_r_mem(Reg::R9, Reg::Rbp, -24);
    code.mov_mem_r(Reg::R9, 0, Reg::Rax);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Free));
    code.add_rsp(16);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.jmp_label(end);
    code.bind_label(bad);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Free));
    code.add_rsp(16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Free));
    code.add_rsp(16);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.bind_label(end);
    code.leave_ret();
}

/// `rt_dir_next(handle: Ptr<Int>) -> Str` (Session 108, S28).
///
/// Advances the enumeration and returns the next entry name as a fresh
/// `Str`. Returns an empty `Str` when the enumeration is exhausted or the
/// handle is null. The caller owns the returned string.
fn emit_dir_next(code: &mut Code) {
    prologue(code);
    // [rbp+16] = state ptr. Frame: [rbp-8]=state [rbp-16]=len [rbp-24]=result
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    let not_found = code.label();
    let end = code.label();
    let attempt = code.label();
    let accept = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, not_found);
    // FindNextFileA(state->handle, state + 8). The FakeDirectoryEntries
    // "." and ".." are skipped so the stream matches Python's
    // os.scandir()/os.listdir(), which never yield them.
    code.bind_label(attempt);
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rcx, 0); // state->handle
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -8);
    code.add_r_imm8(Reg::Rdx, DIR_STATE_DATA as u8);
    code.call_rip(PatchKind::Iat(IAT_FIND_NEXT_FILE_A));
    code.add_rsp(32);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, not_found);
    // Skip "." and "..".
    code.mov_r_mem(Reg::R10, Reg::Rbp, -8);
    code.add_r_imm8(Reg::R10, (DIR_STATE_DATA + FIND_DATA_NAME_OFFSET) as u8);
    code.movzx_byte(Reg::Rdx, Reg::R10, 0);
    code.cmp_r_imm8(Reg::Rdx, 46); // '.'
    code.jcc_label(0x85, accept); // jne — ordinary name
    code.movzx_byte(Reg::Rdx, Reg::R10, 1);
    code.test_rr(Reg::Rdx, Reg::Rdx);
    code.jcc_label(0x84, attempt); // "\0" after '.': "."
    code.cmp_r_imm8(Reg::Rdx, 46);
    code.jcc_label(0x85, accept);
    code.movzx_byte(Reg::Rdx, Reg::R10, 2);
    code.test_rr(Reg::Rdx, Reg::Rdx);
    code.jcc_label(0x84, attempt); // ".\0": ".."
    code.bind_label(accept);
    // strlen(state + 8 + 44) — cFileName
    code.mov_r_mem(Reg::R10, Reg::Rbp, -8);
    code.add_r_imm8(Reg::R10, (DIR_STATE_DATA + FIND_DATA_NAME_OFFSET) as u8);
    code.xor_rr32(Reg::Rcx, Reg::Rcx);
    let len_loop = code.label();
    let len_done = code.label();
    code.bind_label(len_loop);
    code.movzx_byte(Reg::Rdx, Reg::R10, 0);
    code.test_rr(Reg::Rdx, Reg::Rdx);
    code.jcc_label(0x84, len_done);
    code.add_r_imm8(Reg::R10, 1);
    code.add_r_imm8(Reg::Rcx, 1);
    code.jmp_label(len_loop);
    code.bind_label(len_done);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rcx); // len
    code.mov_rr(Reg::Rax, Reg::Rcx); // StrAlloc(size = len)
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // result
    // Copy the name into result[8..].
    code.mov_r_mem(Reg::R10, Reg::Rbp, -8);
    code.add_r_imm8(Reg::R10, (DIR_STATE_DATA + FIND_DATA_NAME_OFFSET) as u8);
    code.mov_r_mem(Reg::R11, Reg::Rbp, -24);
    code.add_r_imm8(Reg::R11, 8);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    let copy_loop = code.label();
    let copy_done = code.label();
    code.bind_label(copy_loop);
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, copy_done);
    code.movzx_byte(Reg::Rdx, Reg::R10, 0);
    code.mov_mem_r8(Reg::R11, 0, Reg::Rdx);
    code.add_r_imm8(Reg::R10, 1);
    code.add_r_imm8(Reg::R11, 1);
    code.sub_r_imm32(Reg::Rcx, 1);
    code.jmp_label(copy_loop);
    code.bind_label(copy_done);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.jmp_label(end);
    code.bind_label(not_found);
    code.sub_rsp(8);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    code.bind_label(end);
    code.leave_ret();
}

/// `rt_dir_close(handle: Ptr<Int>) -> Int` (Session 108, S28).
///
/// Closes the Win32 enumeration and releases the handle block. Returns 0
/// on success and -1 for a null handle.
fn emit_dir_close(code: &mut Code) {
    prologue(code);
    // [rbp+16] = state ptr
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    let bad = code.label();
    let end = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, bad);
    // FindClose(state->handle)
    code.sub_rsp(32);
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0);
    code.call_rip(PatchKind::Iat(IAT_FIND_CLOSE));
    code.add_rsp(32);
    // rt_free(state)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.sub_rsp(8);
    code.u8(0x50);
    code.call_patch(PatchKind::RuntimeService(RuntimeService::Free));
    code.add_rsp(16);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.jmp_label(end);
    code.bind_label(bad);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64);
    code.bind_label(end);
    code.leave_ret();
}

/// `rt_fs_remove_dir(path: Str) -> Int`.
fn emit_fs_remove_dir(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    // Spill: cstr at [rbp-8]
    code.sub_rsp(32);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // RemoveDirectoryA(cstr) — 1 reg arg, 0 stack args
    code.sub_rsp(32); // shadow: RSP = RBP-64 ≡ 0 mod 16
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.call_rip(PatchKind::Iat(IAT_REMOVE_DIRECTORY_A));
    code.add_rsp(32);
    // Invert BOOL: 0=success, nonzero=error
    code.test_rr(Reg::Rax, Reg::Rax);
    let is_ok = code.label();
    code.jcc_label(0x85, is_ok); // jnz
    code.mov_r32_imm32(Reg::Rax, 1);
    let end = code.label();
    code.jmp_label(end);
    code.bind_label(is_ok);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.bind_label(end);
    // Save return value before free_cstr clobbers RAX
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    // Restore return value
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();
}

/// `rt_fs_remove_file(path: Str) -> Int`.
fn emit_fs_remove_file(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    // Spill: cstr at [rbp-8]
    code.sub_rsp(32);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // DeleteFileA(cstr) — 1 reg arg, 0 stack args
    code.sub_rsp(32); // shadow: RSP = RBP-64 ≡ 0 mod 16
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.call_rip(PatchKind::Iat(IAT_DELETE_FILE_A));
    code.add_rsp(32);
    // Invert BOOL: 0=success, nonzero=error
    code.test_rr(Reg::Rax, Reg::Rax);
    let is_ok = code.label();
    code.jcc_label(0x85, is_ok); // jnz
    code.mov_r32_imm32(Reg::Rax, 1);
    let end = code.label();
    code.jmp_label(end);
    code.bind_label(is_ok);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.bind_label(end);
    // Save return value before free_cstr clobbers RAX
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    // Restore return value
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();
}

/// `rt_fs_copy(src: Str, dst: Str) -> Int`.
fn emit_fs_copy(code: &mut Code) {
    prologue(code);
    // Convert src to CStr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    // Spill: [rbp-8]=src_cstr [rbp-16]=dst_cstr [rbp-24]=result (32 bytes for alignment)
    code.sub_rsp(32);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // src_cstr
    // Convert dst to CStr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    to_cstr(code, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // dst_cstr
    // CopyFileA(src_cstr, dst_cstr, FALSE=0) -> BOOL
    // 3 reg args, 0 stack args. 32 shadow + 32 pad = 64
    code.sub_rsp(64);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8); // lpExistingFileName
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16); // lpNewFileName
    code.xor_rr32(Reg::R8, Reg::R8); // bFailIfExists = FALSE
    code.call_rip(PatchKind::Iat(IAT_COPY_FILE_A));
    code.add_rsp(64);
    // Invert BOOL: 0=success, nonzero=error
    code.test_rr(Reg::Rax, Reg::Rax);
    let is_ok = code.label();
    code.jcc_label(0x85, is_ok); // jnz
    code.mov_r32_imm32(Reg::Rax, 1);
    let end = code.label();
    code.jmp_label(end);
    code.bind_label(is_ok);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.bind_label(end);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax); // save result
    // Free both CStrs
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    free_cstr(code, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.leave_ret();
}

/// `rt_fs_move(src: Str, dst: Str) -> Int`.
fn emit_fs_move(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    // Spill: [rbp-8]=src_cstr [rbp-16]=dst_cstr [rbp-24]=result
    code.sub_rsp(32);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // src_cstr
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    to_cstr(code, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // dst_cstr
    // MoveFileA(src, dst) -> BOOL
    // 2 reg args, 0 stack args. 32 shadow + 32 pad = 64
    code.sub_rsp(64);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, -16);
    code.call_rip(PatchKind::Iat(IAT_MOVE_FILE_A));
    code.add_rsp(64);
    // Invert BOOL: 0=success, nonzero=error
    code.test_rr(Reg::Rax, Reg::Rax);
    let is_ok = code.label();
    code.jcc_label(0x85, is_ok); // jnz
    code.mov_r32_imm32(Reg::Rax, 1);
    let end = code.label();
    code.jmp_label(end);
    code.bind_label(is_ok);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.bind_label(end);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    free_cstr(code, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -24);
    code.leave_ret();
}

/// `rt_fs_get_cwd() -> Str`.
/// Gets the current working directory as a MINK Str.
/// Fix: GetCurrentDirectoryA returns size including null terminator;
/// subtract 1 so the MINK string length excludes the trailing NUL.
fn emit_fs_get_cwd(code: &mut Code) {
    prologue(code);
    // Spill: [rbp-8] = result ptr, [rbp-16] = raw size from API
    code.sub_rsp(32);
    // GetCurrentDirectoryA(0, NULL) to get required size
    code.sub_rsp(32); // shadow: RSP = RBP-64 ≡ 0 mod 16
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // nBufferLength = 0
    code.xor_rr32(Reg::Rdx, Reg::Rdx); // lpBuffer = NULL
    code.call_rip(PatchKind::Iat(IAT_GET_CURRENT_DIRECTORY_A));
    code.add_rsp(32);
    // Rax = required size (including null terminator)
    // Save raw size for the second GetCurrentDirectoryA call
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    // StrAlloc(size - 1): exclude null terminator from MINK string length
    code.sub_r_imm32(Reg::Rax, 1);
    code.sub_rsp(8); // alignment for 1-arg call
    code.u8(0x50); // push rax (size - 1)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::StrAlloc));
    code.add_rsp(16);
    // Rax = result Str ptr (length prefix at [rax], data at [rax+8])
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // save result ptr
    // GetCurrentDirectoryA(raw_size, result+8)
    code.mov_rr(Reg::Rdx, Reg::Rax); // lpBuffer = result+8
    code.add_r_imm8(Reg::Rdx, 8);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16); // nBufferLength = raw size
    code.sub_rsp(32); // shadow: RSP = RBP-64 ≡ 0 mod 16
    code.call_rip(PatchKind::Iat(IAT_GET_CURRENT_DIRECTORY_A));
    code.add_rsp(32);
    // Rax = bytes written (includes NUL). Return result.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.leave_ret();
}

/// `rt_fs_set_cwd(path: Str) -> Int`.
fn emit_fs_set_cwd(code: &mut Code) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    to_cstr(code, Reg::Rax);
    // Spill: cstr at [rbp-8]
    code.sub_rsp(32);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // SetCurrentDirectoryA(cstr) — 1 reg arg, 0 stack args
    code.sub_rsp(32); // shadow: RSP = RBP-64 ≡ 0 mod 16
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.call_rip(PatchKind::Iat(IAT_SET_CURRENT_DIRECTORY_A));
    code.add_rsp(32);
    // SetCurrentDirectoryA returns BOOL (nonzero = success). Invert to the
    // runtime convention shared by the other fs mutators: 0=ok, 1=error.
    code.test_rr(Reg::Rax, Reg::Rax);
    let is_ok = code.label();
    code.jcc_label(0x85, is_ok); // jnz: nonzero = Win32 success
    code.mov_r32_imm32(Reg::Rax, 1); // error = 1
    let end = code.label();
    code.jmp_label(end);
    code.bind_label(is_ok);
    code.xor_rr32(Reg::Rax, Reg::Rax); // success = 0
    code.bind_label(end);
    // Save return value before free_cstr clobbers RAX
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    free_cstr(code, Reg::Rcx);
    // Restore return value
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();
}

// ---------------------------------------------------------------------------
// Thread services (Session 112, R19/S71)
// ---------------------------------------------------------------------------

/// Thread trampoline: bridges the Windows x64 ABI that `CreateThread`
/// uses into the MINK stack ABI.
///
/// `CreateThread` calls this with `rcx = lpParameter`, a pointer to a
/// 32-byte heap block `[os_handle][fn][arg][result]`. The trampoline
/// calls the MINK function as `fn(arg)` (argument 1 on the stack top at
/// `[rbp + 16]`, exactly like a user-function call) and stores its word
/// result into `block[3]` before exiting the thread.
///
/// Entry state: `rsp ≡ 8 (mod 16)` (a `call` pushed the return address).
/// `push rbp` makes it 16-aligned; `sub rsp, 32` keeps it aligned, and
/// the odd-arity pad word plus the pushed argument total 16 bytes, so
/// `rsp` is 16-aligned at the MINK `call`.
fn emit_thread_trampoline(code: &mut Code) {
    code.u8(0x55); // push rbp
    code.bytes(&[0x48, 0x89, 0xE5]); // mov rbp, rsp
    code.sub_rsp(32); // [rbp-8] block ptr; 16-aligned

    // [rbp-8] = block pointer (rcx survives until the call below).
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rcx);

    // Load fn and arg from the block.
    code.mov_r_mem(Reg::Rax, Reg::Rcx, 8); // rax = fn
    code.mov_r_mem(Reg::Rcx, Reg::Rcx, 16); // rcx = arg

    // Call fn(arg) with the MINK stack convention: an odd argument count
    // needs one 8-byte pad word before the argument.
    code.sub_rsp(8); // alignment pad
    code.u8(0x51); // push rcx (arg)
    code.u8(0xFF);
    code.u8(0xD0); // call rax
    code.add_rsp(16); // pop arg + pad

    // Store result into block[3].
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8); // rcx = block ptr
    code.mov_mem_r(Reg::Rcx, 24, Reg::Rax); // block[3] = result

    // ExitThread(0) — never returns.
    code.sub_rsp(32); // shadow space
    code.xor_rr32(Reg::Rcx, Reg::Rcx);
    code.call_rip(PatchKind::Iat(IAT_EXIT_THREAD));
    code.u8(0xCC); // unreachable
}

// --- Callbacks (MINK 1.1) ---
//
// Windows calls a callback with the x64 convention (arguments in rcx, rdx, r8, r9, callee-saved rbx, rdi, rsi,
// r12 to r15). MINK functions take their arguments on the stack and may clobber every register but rbp and rsp.
// Each of the 16 thunks loads its slot number into eax and jumps to one shared trampoline. The trampoline saves
// the registers Windows expects to survive, pushes the four register arguments as MINK stack arguments (the
// callee reads only as many as its argument count, and the trampoline removes all four), calls the function the
// slot names, restores the registers and returns the result in rax. Thunk i is at `thunks + i * 16`, and slot i
// of the table is at `table + i * 16`, so the same offset reaches both.

/// The callback table in `.bss`.
const CALLBACK_TABLE: u32 = BSS.callback_table as u32;
/// Set to 1 before the program can have a second thread running its code (see [`RuntimeLayout::threaded`]).
const THREADED: u32 = BSS.threaded as u32;
/// The block the last memory access found live (see [`RuntimeLayout::memcache_start`]).
const MEMCACHE_START: u32 = BSS.memcache_start as u32;
const MEMCACHE_END: u32 = BSS.memcache_end as u32;

/// `rt_callback(fn_ptr: Int, nargs: Int) -> Int`.
fn emit_callback_new(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    // Windows may call a callback from another thread, so from the first callback on the runtime takes its lock.
    code.mov_rip_imm32(PatchKind::Bss(THREADED), 1);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // fn
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, 24); // nargs
    let none = code.label();
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, none); // jz: no function
    code.cmp_r_imm8(Reg::Rdx, 4);
    code.jcc_label(0x87, none); // ja (unsigned): more than 4 arguments, or negative
    code.lea_r_rip(Reg::R8, PatchKind::Bss(CALLBACK_TABLE));
    code.xor_rr32(Reg::R9, Reg::R9);
    let scan = code.label();
    code.bind_label(scan);
    code.mov_r_mem(Reg::Rax, Reg::R8, 0);
    code.test_rr(Reg::Rax, Reg::Rax);
    let found = code.label();
    code.jcc_label(0x84, found); // jz: a free slot
    code.add_r_imm8(Reg::R8, CALLBACK_STRIDE as u8);
    code.add_r_imm8(Reg::R9, 1);
    code.cmp_r_imm8(Reg::R9, CALLBACK_SLOTS as u8);
    code.jcc_label(0x82, scan); // jb
    code.bind_label(none);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
    code.bind_label(found);
    code.mov_mem_r(Reg::R8, 0, Reg::Rcx);
    code.mov_mem_r(Reg::R8, 8, Reg::Rdx);
    code.mov_rr(Reg::Rax, Reg::R9);
    code.shl_r_imm8(Reg::Rax, 4);
    code.lea_r_rip(Reg::R10, PatchKind::Label(offsets.callback_thunks_label));
    code.add_rr(Reg::Rax, Reg::R10);
    code.leave_ret();
}

/// `rt_callback_free(address: Int) -> Int`.
fn emit_callback_free(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16);
    code.lea_r_rip(Reg::R10, PatchKind::Label(offsets.callback_thunks_label));
    code.sub_rr(Reg::Rcx, Reg::R10); // offset from the first thunk
    let bad = code.label();
    code.test_r_imm32(Reg::Rcx, (CALLBACK_STRIDE - 1) as u32);
    code.jcc_label(0x85, bad); // jnz: not on a thunk boundary
    code.cmp_r_imm32(Reg::Rcx, (CALLBACK_SLOTS * CALLBACK_STRIDE) as u32);
    code.jcc_label(0x83, bad); // jae (unsigned): outside the thunks
    code.lea_r_rip(Reg::R8, PatchKind::Bss(CALLBACK_TABLE));
    code.add_rr(Reg::R8, Reg::Rcx);
    code.mov_r_mem(Reg::Rax, Reg::R8, 0);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, bad); // jz: the slot is not in use
    code.xor_rr32(Reg::Rdx, Reg::Rdx);
    code.mov_mem_r(Reg::R8, 0, Reg::Rdx);
    code.mov_mem_r(Reg::R8, 8, Reg::Rdx);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
    code.bind_label(bad);
    code.movabs(Reg::Rax, u64::MAX);
    code.leave_ret();
}

/// The shared callback trampoline. On entry `eax` is the slot number and `rcx`, `rdx`, `r8`, `r9` are the
/// Windows arguments.
fn emit_callback_common(code: &mut Code) {
    code.u8(0x55); // push rbp
    code.bytes(&[0x48, 0x89, 0xE5]); // mov rbp, rsp
    code.u8(0x53); // push rbx
    code.u8(0x57); // push rdi
    code.u8(0x56); // push rsi
    code.bytes(&[0x41, 0x54]); // push r12
    code.bytes(&[0x41, 0x55]); // push r13
    code.bytes(&[0x41, 0x56]); // push r14
    code.bytes(&[0x41, 0x57]); // push r15
    code.sub_rsp(8); // keep the stack 16-aligned for the call below
    code.mov_rr(Reg::R10, Reg::Rax);
    code.shl_r_imm8(Reg::R10, 4);
    code.lea_r_rip(Reg::R11, PatchKind::Bss(CALLBACK_TABLE));
    code.add_rr(Reg::R11, Reg::R10);
    code.mov_r_mem(Reg::Rax, Reg::R11, 0); // the MINK function
    // The four register arguments as MINK stack arguments: the first is the lowest.
    code.bytes(&[0x41, 0x51]); // push r9
    code.bytes(&[0x41, 0x50]); // push r8
    code.u8(0x52); // push rdx
    code.u8(0x51); // push rcx
    code.call_rax();
    code.lea_r_mem(Reg::Rsp, Reg::Rbp, -56); // drop the pad and the four arguments
    code.bytes(&[0x41, 0x5F]); // pop r15
    code.bytes(&[0x41, 0x5E]); // pop r14
    code.bytes(&[0x41, 0x5D]); // pop r13
    code.bytes(&[0x41, 0x5C]); // pop r12
    code.u8(0x5E); // pop rsi
    code.u8(0x5F); // pop rdi
    code.u8(0x5B); // pop rbx
    code.u8(0x5D); // pop rbp
    code.u8(0xC3); // ret
}

/// The sixteen thunks: `mov eax, slot; jmp common`, padded to [`CALLBACK_STRIDE`] bytes each.
fn emit_callback_thunks(code: &mut Code, common: u32) {
    for slot in 0..CALLBACK_SLOTS as u32 {
        let start = code.len();
        code.mov_r32_imm32(Reg::Rax, slot);
        code.jmp_label(common);
        while code.len() - start < CALLBACK_STRIDE as usize {
            code.u8(0xCC);
        }
        assert_eq!(code.len() - start, CALLBACK_STRIDE as usize, "a callback thunk grew past its slot");
    }
}

/// `rt_thread_spawn(fn_ptr: Int, arg: Int) -> Int`.
fn emit_thread_spawn(code: &mut Code, offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(16); // [rbp-8] = block ptr; 16-aligned at calls
    // Arguments: [rbp+16] = fn, [rbp+24] = arg.

    // Allocate the 32-byte control block [os_handle][fn][arg][result].
    code.movabs(Reg::Rax, 32);
    call_service(code, RuntimeService::Alloc, &[Reg::Rax]);
    // Spill the block pointer: rax is clobbered by both the stores' index
    // loads and (crucially) by CreateThread itself.
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);

    // block[1] = fn, block[2] = arg, block[3] = 0.
    code.mov_r_mem(Reg::R11, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rax, 8, Reg::R11);
    code.mov_r_mem(Reg::R11, Reg::Rbp, 24);
    code.mov_mem_r(Reg::Rax, 16, Reg::R11);
    code.xor_rr32(Reg::R11, Reg::R11);
    code.mov_mem_r(Reg::Rax, 24, Reg::R11);

    // From here on the program can have two threads, so the runtime services must take their lock.
    code.mov_rip_imm32(PatchKind::Bss(THREADED), 1);
    // CreateThread(NULL, 0, trampoline, block, 0, NULL).
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // lpThreadAttributes = NULL
    code.xor_rr32(Reg::Rdx, Reg::Rdx); // dwStackSize = 0
    code.lea_r_rip(Reg::R8, PatchKind::Label(offsets.thread_tramp_label));
    code.mov_rr(Reg::R9, Reg::Rax); // lpParameter = block
    // 6 arguments: 32 bytes of shadow space + 2 stack words (48 total is
    // already 16-aligned at the call).
    code.sub_rsp(48);
    code.mov_mem_imm32(Reg::Rsp, 32, 0); // dwCreationFlags = 0
    code.mov_mem_imm32(Reg::Rsp, 40, 0); // lpThreadId = NULL
    code.call_rip(PatchKind::Iat(IAT_CREATE_THREAD));
    code.add_rsp(48);

    // A NULL handle means the thread was never created (E-R12).
    code.test_rr(Reg::Rax, Reg::Rax);
    let created = code.label();
    code.jcc_label(0x85, created); // jnz
    fail(code, 12); // E-R12
    code.bind_label(created);

    // block[0] = os handle; return the block as the MINK thread handle.
    code.mov_r_mem(Reg::R11, Reg::Rbp, -8);
    code.mov_mem_r(Reg::R11, 0, Reg::Rax);
    code.mov_rr(Reg::Rax, Reg::R11);
    code.leave_ret();
}

/// `rt_thread_join(handle: Int) -> Int`.
fn emit_thread_join(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(16); // [rbp-8] = block, [rbp-16] = result; 16-aligned

    // Spill the block; the block's first word is the OS handle.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);

    // WaitForSingleObject(os_handle, INFINITE) — needs 32 bytes of
    // shadow space; the frame above is 16-byte aligned at the call.
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0);
    code.movabs(Reg::Rdx, 0xFFFF_FFFF_u64); // INFINITE
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(IAT_WAIT_FOR_SINGLE_OBJECT));
    // Close the handle now that the thread has exited, so a spawn/join
    // cycle does not leak a kernel handle (verified by repeated joins).
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rcx, Reg::Rcx, 0);
    code.call_rip(PatchKind::Iat(3)); // CloseHandle
    code.add_rsp(32);

    // The thread has exited, so its result write is visible.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.mov_r_mem(Reg::Rax, Reg::Rax, 24);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // spill result across free
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    call_service(code, RuntimeService::Free, &[Reg::Rax]);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();
}

/// `rt_thread_local_get() -> Int`: the calling thread's runtime scratch
/// word. The slot's index was allocated by `rt_init`; a fresh thread starts
/// at 0 (Windows zero-initializes every thread's TLS value). If the slot was
/// never allocated (or TlsAlloc failed), the answer is 0.
fn emit_thread_local_get(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(TLS_SLOT));
    code.test_rr(Reg::Rax, Reg::Rax);
    let done = code.label();
    code.jcc_label(0x84, done); // jz — no slot: 0 (rax already 0)
    code.sub_r_imm8(Reg::Rax, 1);
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(IAT_TLS_GET_VALUE));
    code.add_rsp(32);
    code.bind_label(done);
    code.leave_ret();
}

/// `rt_thread_local_set(value: Int)`.
fn emit_thread_local_set(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(TLS_SLOT));
    code.test_rr(Reg::Rax, Reg::Rax);
    let done = code.label();
    code.jcc_label(0x84, done); // jz — no slot: nothing to write
    code.sub_r_imm8(Reg::Rax, 1);
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, 16);
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(IAT_TLS_SET_VALUE));
    code.add_rsp(32);
    code.bind_label(done);
    code.leave_ret();
}

/// `rt_thread_id() -> Int`.
fn emit_thread_id(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(32); // shadow space
    code.call_rip(PatchKind::Iat(IAT_GET_CURRENT_THREAD_ID));
    code.add_rsp(32);
    code.leave_ret();
}

/// `rt_mutex_new() -> Int` — allocate 8-byte zeroed lock word.
fn emit_mutex_new(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.movabs(Reg::Rax, 8);
    call_service(code, RuntimeService::Alloc, &[Reg::Rax]);
    // rt_alloc returns 16-aligned memory, which is already zeroed? No —
    // the free-list reuse path returns a recycled block, so clear the
    // lock word explicitly to guarantee the unlocked state.
    code.mov_mem_imm32(Reg::Rax, 0, 0);
    code.leave_ret();
}

/// `rt_mutex_lock(ptr: Int)` — acquire spinlock via atomic xchg.
fn emit_mutex_lock(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // rcx = lock ptr

    let spin = code.label();
    code.bind_label(spin);
    code.movabs(Reg::Rax, 1);
    code.xchg_r_mem(Reg::Rax, Reg::Rcx, 0); // atomic: rax=old, [rcx]=1
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, spin); // jnz spin

    code.leave_ret();
}

/// `rt_mutex_unlock(ptr: Int)` — release spinlock.
fn emit_mutex_unlock(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rcx, 0, Reg::Rax); // [rcx] = 0
    code.leave_ret();
}

/// `rt_mutex_free(ptr: Int)` — free the mutex block.
fn emit_mutex_free(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    call_service(code, RuntimeService::Free, &[Reg::Rax]);
    code.leave_ret();
}

/// `rt_ptr_to_int(p) -> Int` and `rt_int_to_ptr(i) -> Ptr<Int>` — a word
/// reinterpretation. A pointer and an integer are the same size on this
/// target, so both services are the identity move of argument 1 into the
/// result register.
fn emit_reinterpret(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.leave_ret();
}

// ---------------------------------------------------------------------------
// Non-blocking I/O (Session 113, S63)
// ---------------------------------------------------------------------------
//
// `WSAPoll` and `ioctlsocket` are not part of the 17 entry points the
// networking startup resolves eagerly, so each is resolved lazily on first
// use and cached in its own `.bss` slot. The import name is staged in the
// `net_name_buf` scratch area (64 bytes: 32 for a name, 32 for the
// `ioctlsocket` mode word), never in `recv_buf`, which may hold a pending
// receive when a poll call arrives.

/// `rt_net_set_nonblocking(sock: Int, on: Int) -> Int`.
///
/// Puts `sock` into (or out of) non-blocking mode with
/// `ioctlsocket(sock, FIONBIO, &mode)`. Returns 0 on success and -1 when the
/// socket cannot be switched or the runtime was never initialised.
fn emit_net_set_nonblocking(code: &mut Code) {
    prologue(code);
    // Not initialised: the DLL handle is null, so there is nothing to call.
    let init_fail = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, init_fail); // jz

    // mode = (on != 0) ? 1 : 0, stored as a 4-byte long in the scratch area.
    // The load must be followed by an explicit test: `mov` does not set
    // flags, so branching on the caller's leftover flags would store 1 for
    // an `on == 0` request and leave the socket non-blocking.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.test_rr(Reg::Rax, Reg::Rax);
    let zero = code.label();
    code.jcc_label(0x84, zero); // jz — on == 0
    code.movabs(Reg::Rax, 1);
    code.bind_label(zero);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(NET_NAME_BUF + 32));

    // Lazy resolution of ioctlsocket.
    let have = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_IOCTL_FN));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, have); // jnz — already resolved
    code.movabs(Reg::Rax, u64::from_le_bytes(*b"ioctlsoc"));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(NET_NAME_BUF));
    code.movabs(Reg::Rax, u64::from_le_bytes(*b"ket\0\0\0\0\0"));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(NET_NAME_BUF + 8));
    code.mov_r_rip(Reg::Rcx, PatchKind::Bss(NET_DLL_HANDLE));
    code.lea_r_rip(Reg::Rdx, PatchKind::Bss(NET_NAME_BUF));
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(33)); // GetProcAddress
    code.add_rsp(32);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(NET_IOCTL_FN));
    code.bind_label(have);

    // ioctlsocket(sock, FIONBIO, &mode)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16);
    code.movabs(Reg::Rdx, 0x8004_667E_u64); // FIONBIO
    code.lea_r_rip(Reg::R8, PatchKind::Bss(NET_NAME_BUF + 32));
    code.sub_rsp(32);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_IOCTL_FN));
    code.call_rax();
    code.add_rsp(32);
    // `ioctlsocket` returns `int`: sign-extend so -1 is a real -1.
    code.cdqe();
    code.leave_ret();

    code.bind_label(init_fail);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64); // -1
    code.leave_ret();
}

/// `rt_net_poll(fds: Ptr<Int>, count: Int, timeout_ms: Int) -> Int`.
///
/// `fds` points at `count` 16-byte `WSAPOLLFD` entries laid out exactly as
/// Windows expects them:
///
/// ```text
/// +0  SOCKET    the socket to watch
/// +8  SHORT     events  (input)
/// +10 SHORT     revents (output)
/// +12 padding
/// ```
///
/// which is byte-for-byte the low 4 bytes of the word at `+8`. MINK writes
/// `events` there, `WSAPoll` writes `revents` back, and the caller reads the
/// word and splits it — so no array is copied inside the runtime. Returns
/// the number of ready sockets, 0 on timeout, -1 on error or when the
/// runtime was never initialised.
fn emit_net_poll(code: &mut Code) {
    prologue(code);
    let init_fail = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, init_fail); // jz

    // Lazy resolution of WSAPoll.
    let have = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_POLL_FN));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, have); // jnz
    code.movabs(Reg::Rax, u64::from_le_bytes(*b"WSAPoll\0"));
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(NET_NAME_BUF));
    code.mov_r_rip(Reg::Rcx, PatchKind::Bss(NET_DLL_HANDLE));
    code.lea_r_rip(Reg::Rdx, PatchKind::Bss(NET_NAME_BUF));
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(33)); // GetProcAddress
    code.add_rsp(32);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(NET_POLL_FN));
    code.bind_label(have);

    // WSAPoll(fds, count, timeout_ms)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16);
    code.mov_r_mem(Reg::Rdx, Reg::Rbp, 24);
    code.mov_r_mem(Reg::R8, Reg::Rbp, 32);
    code.sub_rsp(32);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_POLL_FN));
    code.call_rax();
    code.add_rsp(32);
    // WSAPoll returns `int`; only EAX is defined on return, so SOCKET_ERROR
    // (-1) would otherwise reach the caller as 0x00000000FFFFFFFF and every
    // `> 0` / `< 0` test would read the wrong thing.
    code.cdqe();
    code.leave_ret();

    code.bind_label(init_fail);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64); // -1

    code.leave_ret();
}

/// `rt_net_so_error(sock: Int) -> Int`.
///
/// Reads the socket's pending error with
/// `getsockopt(sock, SOL_SOCKET, SO_ERROR, &optval, &optlen)`.
///
/// A non-blocking `connect` returns WSAEWOULDBLOCK and finishes
/// asynchronously; `WSAPoll` then reports the socket writable whether the
/// handshake succeeded or failed. SO_ERROR is the result: 0 for a completed
/// connection, the stored Winsock failure code (for example 10061,
/// WSAECONNREFUSED) otherwise. Reading it also clears it, exactly as Winsock
/// documents. Returns -1 when the query itself fails — the query's Winsock
/// code is then in `net_last_error` — and before `net_init`, where the
/// extended table is still null.
fn emit_net_so_error(code: &mut Code) {
    prologue(code);
    let ninit = code.label();
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_INIT_FLAG));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, ninit); // jz: WSA not initialized -> clean error

    // Frame: [rbp-8] = optval (an int, zero-extended to a word so the load
    // below cannot read stale bytes), [rbp-16] = optlen, [rbp-24] = result.
    code.sub_rsp(32);
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // optval = 0
    code.mov_mem_imm32(Reg::Rbp, -16, 4); // optlen = sizeof(int)

    // getsockopt(sock, SOL_SOCKET, SO_ERROR, &optval, &optlen)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, 16); // sock
    code.mov_r32_imm32(Reg::Rdx, 0xFFFF); // SOL_SOCKET
    code.mov_r32_imm32(Reg::R8, 0x1007); // SO_ERROR
    code.lea_r_mem(Reg::R9, Reg::Rbp, -8); // optval
    code.sub_rsp(48); // 32 shadow + 16 for the fifth argument
    code.lea_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.mov_mem_r(Reg::Rsp, 32, Reg::Rax); // optlen
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(NET_FUNC_TABLE2 + 8)); // getsockopt
    code.call_rax();
    code.add_rsp(48);
    code.mov_mem_r(Reg::Rbp, -24, Reg::Rax);

    let failed = code.label();
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, failed); // jnz: SOCKET_ERROR -> -1
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8); // optval (upper half zeroed above)
    code.leave_ret();

    code.bind_label(failed);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64); // -1
    code.leave_ret();

    code.bind_label(ninit);
    code.movabs(Reg::Rax, 0xFFFF_FFFF_FFFF_FFFFu64); // -1
    code.leave_ret();
}

// ---------------------------------------------------------------------------
// Async / task loop (Session 114, R20/S73)
// ---------------------------------------------------------------------------
//
// The task loop is MINK's asyncio-equivalent event loop, expressed in MINK's
// own architecture: a task is an ordinary MINK function `fn(arg: Int) -> Int`
// running on its own OS thread, and the loop is the process-global bookkeeping
// that tracks uncollected tasks so a program can wait for them (`rt_task_run`
// and the language-level `await`).
//
// A task genuinely runs concurrently with the code that spawned it: there is
// no synchronous stand-in. `rt_task_spawn` returns as soon as the OS thread is
// created; every task body executes on its own thread.
//
// Global loop (32 bytes in .bss at TASK_LOOP):
//   +0   lock  (Int) -- spin lock guarding `count` and `head`
//   +8   count (Int) -- spawned-but-not-yet-collected tasks
//   +16  stop  (Int) -- 1 asks `rt_task_run` to return at its next check
//   +24  head  (Int) -- LIFO list of uncollected task control blocks (0 = none)
//
// Task control block (48 bytes, MINK heap; owned by whoever collects it --
// `rt_task_await` or `rt_task_run`):
//   +0   os_handle (HANDLE from CreateThread, closed at collection)
//   +8   fn_ptr
//   +16  arg
//   +24  result
//   +32  next (list link)
//   +40  state (0 = live, 1 = collected)
//
// Collection is single-owner by design: one thread collects tasks (the thread
// that spawned them). Collecting the same task twice is rejected with E-R13
// rather than racing, and every control block is freed exactly once.

const TASK_COUNT: u32 = TASK_LOOP + 8;
const TASK_STOP: u32 = TASK_LOOP + 16;
const TASK_HEAD: u32 = TASK_LOOP + 24;

/// Spin-lock acquire on the task loop's first word.  Clobbers rax.
fn task_lock(code: &mut Code) {
    let spin = code.label();
    code.bind_label(spin);
    code.movabs(Reg::Rax, 1);
    code.xchg_rip_r(Reg::Rax, PatchKind::Bss(TASK_LOOP));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, spin); // jnz spin
}

/// Spin-lock release on the task loop's first word.  Clobbers rax.
fn task_unlock(code: &mut Code) {
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(TASK_LOOP));
}

/// Unlinks the task control block in r11 from the uncollected list, decrements
/// the loop count and marks the block collected.  Called with the loop lock
/// held.  Clobbers rax, rcx, rdx, r10 (r11 is preserved).
fn task_unlink(code: &mut Code) {
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // prev = 0
    code.mov_r_rip(Reg::Rdx, PatchKind::Bss(TASK_HEAD)); // cur = head

    let walk = code.label();
    let unlink = code.label();
    let not_found = code.label();
    let set_head = code.label();
    let after = code.label();

    code.bind_label(walk);
    code.test_rr(Reg::Rdx, Reg::Rdx);
    code.jcc_label(0x84, not_found); // jz not_found
    code.cmp_rr(Reg::Rdx, Reg::R11);
    code.jcc_label(0x84, unlink); // je unlink
    code.mov_rr(Reg::Rcx, Reg::Rdx); // prev = cur
    code.mov_r_mem(Reg::Rdx, Reg::Rdx, 32); // cur = cur.next
    code.jmp_label(walk);

    code.bind_label(unlink);
    code.mov_r_mem(Reg::Rax, Reg::Rdx, 32); // rax = cur.next
    code.test_rr(Reg::Rcx, Reg::Rcx);
    code.jcc_label(0x84, set_head); // jz set_head
    code.mov_mem_r(Reg::Rcx, 32, Reg::Rax); // prev.next = cur.next
    code.jmp_label(after);

    code.bind_label(set_head);
    code.mov_rip_r(Reg::Rax, PatchKind::Bss(TASK_HEAD)); // head = cur.next

    code.bind_label(after);
    code.mov_r_rip(Reg::R10, PatchKind::Bss(TASK_COUNT));
    code.sub_r_imm8(Reg::R10, 1);
    code.mov_rip_r(Reg::R10, PatchKind::Bss(TASK_COUNT));
    code.movabs(Reg::R10, 1);
    code.mov_mem_r(Reg::R11, 40, Reg::R10); // state = collected
    let done = code.label();
    code.jmp_label(done);

    code.bind_label(not_found);
    fail(code, 13); // E-R13: not a live, uncollected task

    code.bind_label(done);
}

/// `rt_task_pending() -> Int`: the number of spawned tasks not collected yet
/// (by `rt_task_await` or `rt_task_run`).  `0` means the loop is idle.
fn emit_task_pending(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(TASK_COUNT));
    code.leave_ret();
}

/// `rt_task_stop()`: ask `rt_task_run` to return at its next check without
/// collecting the remaining tasks (they must still be awaited, or the leak
/// check reports them).
fn emit_task_stop(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.movabs(Reg::R10, 1);
    code.mov_rip_r(Reg::R10, PatchKind::Bss(TASK_STOP));
    code.leave_ret();
}

/// `rt_task_spawn(fn_ptr: Int, arg: Int) -> Int` and
/// `rt_task_spawn0(fn_ptr: Int) -> Int`.
///
/// Allocates a task control block, registers it as uncollected (under the loop
/// lock) and starts the OS thread.  Returns the block as the task handle.  A
/// task that is never collected is a leak (E-R06) reported at exit, exactly
/// like a thread spawn without a join.
fn emit_task_spawn(code: &mut Code, offsets: &RuntimeOffsets, has_arg: bool) {
    prologue(code);
    code.sub_rsp(16); // [rbp-8] = task block; 16-aligned at calls

    // --- Allocate the 48-byte task control block. ---
    code.movabs(Reg::Rax, 48);
    call_service(code, RuntimeService::Alloc, &[Reg::Rax]);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);

    // block[1] = fn, block[2] = arg (0 when the task takes no argument),
    // block[3..5] = 0.
    code.mov_r_mem(Reg::R11, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rax, 8, Reg::R11);
    if has_arg {
        code.mov_r_mem(Reg::R11, Reg::Rbp, 24);
    } else {
        code.xor_rr32(Reg::R11, Reg::R11);
    }
    code.mov_mem_r(Reg::Rax, 16, Reg::R11);
    code.xor_rr32(Reg::R11, Reg::R11);
    code.mov_mem_r(Reg::Rax, 24, Reg::R11);
    code.mov_mem_r(Reg::Rax, 32, Reg::R11);
    code.mov_mem_r(Reg::Rax, 40, Reg::R11);

    // Register the task before the thread exists, so a task that finishes
    // immediately can never be missed by `rt_task_run`.
    code.mov_r_mem(Reg::R11, Reg::Rbp, -8);
    task_lock(code);
    code.mov_r_rip(Reg::R10, PatchKind::Bss(TASK_HEAD));
    code.mov_mem_r(Reg::R11, 32, Reg::R10); // block.next = head
    code.mov_rip_r(Reg::R11, PatchKind::Bss(TASK_HEAD)); // head = block
    code.mov_r_rip(Reg::R10, PatchKind::Bss(TASK_COUNT));
    code.add_r_imm8(Reg::R10, 1);
    code.mov_rip_r(Reg::R10, PatchKind::Bss(TASK_COUNT));
    task_unlock(code);

    // CreateThread(NULL, 0, thread_trampoline, block, 0, NULL).
    code.mov_rip_imm32(PatchKind::Bss(THREADED), 1);
    code.xor_rr32(Reg::Rcx, Reg::Rcx); // lpThreadAttributes = NULL
    code.xor_rr32(Reg::Rdx, Reg::Rdx); // dwStackSize = 0
    code.lea_r_rip(Reg::R8, PatchKind::Label(offsets.thread_tramp_label));
    code.mov_r_mem(Reg::R9, Reg::Rbp, -8); // lpParameter = block
    code.sub_rsp(48);
    code.mov_mem_imm32(Reg::Rsp, 32, 0); // dwCreationFlags = 0
    code.mov_mem_imm32(Reg::Rsp, 40, 0); // lpThreadId = NULL
    code.call_rip(PatchKind::Iat(IAT_CREATE_THREAD));
    code.add_rsp(48);

    code.test_rr(Reg::Rax, Reg::Rax);
    let created = code.label();
    code.jcc_label(0x85, created); // jnz created
    fail(code, 12); // E-R12
    code.bind_label(created);

    // block[0] = OS handle; the block is the task handle.
    code.mov_r_mem(Reg::R11, Reg::Rbp, -8);
    code.mov_mem_r(Reg::R11, 0, Reg::Rax);
    code.mov_rr(Reg::Rax, Reg::R11);
    code.leave_ret();
}

/// `rt_task_await(task: Int) -> Int`.
///
/// Waits for the task to finish, unlinks its control block from the loop,
/// frees it and returns the task's result.  Awaiting a task twice (or a word
/// that is not a live task) is E-R13.
fn emit_task_await(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(32); // [rbp-8] = block, [rbp-16] = result; 16-aligned

    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax); // block

    // Every read of a caller-supplied handle goes through the runtime's
    // validated word load, so a handle that is not (any longer) a live
    // allocation is a stable runtime error (`E-R05`) instead of a fault: this
    // is the same validation every raw pointer dereference gets.

    // block[5] = state (1 = already collected).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.add_r_imm8(Reg::Rax, 40);
    call_service(code, RuntimeService::MemLoad, &[Reg::Rax]);
    code.test_rr(Reg::Rax, Reg::Rax);
    let live = code.label();
    code.jcc_label(0x84, live); // jz live
    fail(code, 13); // E-R13
    code.bind_label(live);

    // handle = block[0] (validated); WaitForSingleObject(handle, INFINITE).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    call_service(code, RuntimeService::MemLoad, &[Reg::Rax]);
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.movabs(Reg::Rdx, 0xFFFF_FFFF_u64); // INFINITE
    code.sub_rsp(32); // shadow space for both calls below
    code.call_rip(PatchKind::Iat(IAT_WAIT_FOR_SINGLE_OBJECT));
    // CloseHandle(block[0]).
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    call_service(code, RuntimeService::MemLoad, &[Reg::Rax]);
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);

    // result = block[3] (validated), spilled across the unlink/free below.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.add_r_imm8(Reg::Rax, 24);
    call_service(code, RuntimeService::MemLoad, &[Reg::Rax]);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);

    // Unlink (membership in the loop's outstanding list is what makes this a
    // real task handle: a live allocation that is not an outstanding task is
    // `E-R13`), then free the control block.
    code.mov_r_mem(Reg::R11, Reg::Rbp, -8);
    task_lock(code);
    task_unlink(code);
    task_unlock(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    call_service(code, RuntimeService::Free, &[Reg::Rax]);

    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();
}

// ---------------------------------------------------------------------------
// Dynamic library call (Session 117, S62)
// ---------------------------------------------------------------------------
//
// The TLS subsystem drives Schannel from MINK source, so the runtime only has
// to supply the bootstrap and invocation mechanics:
//
//   rt_sys_load_lib(s: Str) -> Int            LoadLibraryA(s)
//   rt_sys_get_proc(lib: Int, s: Str) -> Int  GetProcAddress(lib, s)
//   rt_sys_call(fn: Int, argv: Ptr<Int>, n: Int) -> Int
//
// `rt_sys_call` reads `n` 64-bit arguments from the word array `argv` and
// applies the Win64 calling convention: the first four go in RCX/RDX/R8/R9,
// the rest into the shadow-space stack area, and RSP is forced to a 16-byte
// boundary before the `call` so any Win32 entry point (including one that uses
// aligned SSE) may be reached safely.  `argv` must hold at least four words.

/// `rt_sys_load_lib(name: Str) -> Int`: the `LoadLibraryA` bootstrap.
const IAT_LOAD_LIBRARY_A: u32 = super::pe::iat::LOAD_LIBRARY_A;
const IAT_GET_PROC_ADDRESS: u32 = super::pe::iat::GET_PROC_ADDRESS;

fn emit_sys_load_lib(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16); // [rbp-8] = cstr, [rbp-16] = handle
    // cstr = rt_to_cstr(name)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.sub_rsp(8);
    code.u8(0x50); // push rax (name)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::ToCstr));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // handle = LoadLibraryA(cstr)
    code.mov_rr(Reg::Rcx, Reg::Rax);
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(IAT_LOAD_LIBRARY_A));
    code.add_rsp(32);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    // rt_free_cstr(cstr) — LoadLibraryA copies the name, so it may go now.
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.sub_rsp(8);
    code.u8(0x51); // push rcx (cstr)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::FreeCstr));
    code.add_rsp(16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();
}

/// `rt_sys_get_proc(lib: Int, name: Str) -> Int`.
fn emit_sys_get_proc(code: &mut Code) {
    prologue(code);
    code.sub_rsp(16); // [rbp-8] = cstr, [rbp-16] = lib
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // lib
    // cstr = rt_to_cstr(name)
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 24);
    code.sub_rsp(8);
    code.u8(0x50); // push rax (name)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::ToCstr));
    code.add_rsp(16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);
    // fn = GetProcAddress(lib, cstr)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_rr(Reg::Rdx, Reg::Rax);
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(IAT_GET_PROC_ADDRESS));
    code.add_rsp(32);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax);
    // rt_free_cstr(cstr)
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -8);
    code.sub_rsp(8);
    code.u8(0x51); // push rcx (cstr)
    code.call_patch(PatchKind::RuntimeService(RuntimeService::FreeCstr));
    code.add_rsp(16);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.leave_ret();
}

/// `rt_sys_call(fn: Int, argv: Ptr<Int>, nargs: Int) -> Int`.
/// `rt_sys_load64(addr: Int) -> Int` and `rt_sys_load32(addr: Int) -> Int`:
/// the unvalidated foreign-memory reads that complete the FFI layer. They are
/// the ordinary mov from the address; the checked `rt_mem_load` validates the
/// address against the allocator table, which no foreign structure satisfies.
fn emit_sys_load(code: &mut Code, wide: bool) {
    prologue(code);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, 16); // addr
    code.mov_r_mem(Reg::Rax, Reg::Rax, 0);
    if !wide {
        // `mov eax, eax` (0x89 0xC0): a 32-bit move zero-extends RAX, so the
        // 32-bit form returns the low four bytes with no sign extension.
        code.u8(0x89);
        code.u8(0xC0);
    }
    code.leave_ret();
}

fn emit_sys_call(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(16); // [rbp-8] = fn, [rbp-16] = argv
    code.mov_r_mem(Reg::R10, Reg::Rbp, 16);
    code.mov_mem_r(Reg::Rbp, -8, Reg::R10); // fn
    code.mov_r_mem(Reg::R11, Reg::Rbp, 24);
    code.mov_mem_r(Reg::Rbp, -16, Reg::R11); // argv

    // More than twelve arguments is rejected (no caller needs a wider signature) and reported
    // as 0. Zero arguments is a real call: GetLastError, GetTickCount64, GetCurrentProcessId and
    // many other Win32 entry points take none, and the callee simply ignores the registers.
    code.mov_r_mem(Reg::R12, Reg::Rbp, 32); // nargs
    code.cmp_r_imm32(Reg::R12, 12);
    let arity_ok = code.label();
    code.jcc_label(0x86, arity_ok); // jbe -> 0..=12
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
    code.bind_label(arity_ok);
    // A null function pointer (a GetProcAddress that failed) reports 0 instead of crashing.
    code.test_rr(Reg::R10, Reg::R10);
    let have_fn = code.label();
    code.jcc_label(0x85, have_fn); // jnz -> a real address
    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.leave_ret();
    code.bind_label(have_fn);

    // Force a 16-byte stack boundary so the callee sees the alignment the
    // Win64 ABI promises.  `leave` restores RSP from RBP, so the pre-`and`
    // value never has to be saved.
    code.and_r_imm8(Reg::Rsp, 0xF0);
    // 32 bytes of shadow space + room for eight stack arguments (nargs 12).
    code.sub_rsp(96);

    // Stack arguments, highest first: argv[k] -> [rsp + 32 + (k-4)*8].
    for k in (4..12).rev() {
        let skip = code.label();
        code.cmp_r_imm32(Reg::R12, k as u32);
        code.jcc_label(0x86, skip); // jbe: fewer than k+1 arguments
        code.mov_r_mem(Reg::Rax, Reg::R11, (k * 8) as i32);
        code.mov_mem_r(Reg::Rsp, 32 + ((k - 4) * 8) as i32, Reg::Rax);
        code.bind_label(skip);
    }

    // Register arguments.  `argv` is documented to hold at least four words.
    code.mov_r_mem(Reg::Rcx, Reg::R11, 0);
    code.mov_r_mem(Reg::Rdx, Reg::R11, 8);
    code.mov_r_mem(Reg::R8, Reg::R11, 16);
    code.mov_r_mem(Reg::R9, Reg::R11, 24);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.call_rax();
    code.leave_ret();
}

/// `rt_task_run() -> Int`.
///
/// Collects tasks until none remain, returning the number collected.  Each
/// task is waited on through its real OS thread handle (no polling, no sleeps)
/// and its control block is freed, so a program that drains the loop leaves
/// nothing behind.
fn emit_task_run(code: &mut Code, _offsets: &RuntimeOffsets) {
    prologue(code);
    code.sub_rsp(32); // [rbp-8] = collected count, [rbp-16] = block; 16-aligned

    code.xor_rr32(Reg::Rax, Reg::Rax);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);

    let loop_top = code.label();
    let loop_end = code.label();
    let empty = code.label();
    code.bind_label(loop_top);

    // stop flag?
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(TASK_STOP));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x85, loop_end); // jnz loop_end

    // Pop the newest uncollected task (0 = loop idle).
    task_lock(code);
    code.mov_r_rip(Reg::Rax, PatchKind::Bss(TASK_HEAD));
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, empty); // jz empty
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 32); // next
    code.mov_rip_r(Reg::Rcx, PatchKind::Bss(TASK_HEAD));
    code.movabs(Reg::R10, 1);
    code.mov_mem_r(Reg::Rax, 40, Reg::R10); // state = collected
    code.mov_r_rip(Reg::R10, PatchKind::Bss(TASK_COUNT));
    code.sub_r_imm8(Reg::R10, 1);
    code.mov_rip_r(Reg::R10, PatchKind::Bss(TASK_COUNT));
    code.bind_label(empty);
    code.mov_mem_r(Reg::Rbp, -16, Reg::Rax); // spill before unlock clobbers rax
    task_unlock(code);

    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    code.test_rr(Reg::Rax, Reg::Rax);
    code.jcc_label(0x84, loop_end); // jz loop_end (nothing left)

    // WaitForSingleObject(block[0], INFINITE); CloseHandle(block[0]).
    code.mov_r_mem(Reg::Rcx, Reg::Rax, 0);
    code.movabs(Reg::Rdx, 0xFFFF_FFFF_u64); // INFINITE
    code.sub_rsp(32);
    code.call_rip(PatchKind::Iat(IAT_WAIT_FOR_SINGLE_OBJECT));
    code.mov_r_mem(Reg::Rcx, Reg::Rbp, -16);
    code.mov_r_mem(Reg::Rcx, Reg::Rcx, 0);
    code.call_rip(PatchKind::Iat(IAT_CLOSE_HANDLE));
    code.add_rsp(32);

    // Free the block and count it as collected.
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -16);
    call_service(code, RuntimeService::Free, &[Reg::Rax]);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.add_r_imm8(Reg::Rax, 1);
    code.mov_mem_r(Reg::Rbp, -8, Reg::Rax);

    code.jmp_label(loop_top);

    code.bind_label(loop_end);
    code.mov_r_mem(Reg::Rax, Reg::Rbp, -8);
    code.leave_ret();
}

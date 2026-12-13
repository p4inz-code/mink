//! MINK compiler library.
//!
//! MINK is a general-purpose programming language (see
//! `docs/core/MINK_MASTER_SPEC.md`). This crate hosts the compiler
//! implementation: the CLI driver, the compiler pipeline, and the shared
//! source infrastructure that every later stage builds upon.
//!
//! The lexer, the parser/AST, semantic analysis, the type-system
//! foundation, the HIR layer, the MIR layer, the MIR optimization
//! pipeline, and the native backend (code generation) are implemented
//! (see `docs/implementation/LEXER_IMPLEMENTATION.md`,
//! `docs/implementation/PARSER_IMPLEMENTATION.md`,
//! `docs/implementation/SEMANTIC_ANALYSIS_IMPLEMENTATION.md`,
//! `docs/implementation/TYPE_SYSTEM_IMPLEMENTATION.md`,
//! `docs/implementation/HIR_IMPLEMENTATION.md`,
//! `docs/implementation/MIR_IMPLEMENTATION.md`,
//! `docs/implementation/OPTIMIZATION_IMPLEMENTATION.md`, and
//! `docs/implementation/NATIVE_BACKEND_IMPLEMENTATION.md`); the runtime
//! foundation (memory model, deterministic allocator specification,
//! runtime ABI, and intrinsic primitives) is documented in
//! `docs/implementation/RUNTIME_IMPLEMENTATION.md`; the `diagnostics`
//! module is a structural placeholder at this stage; see
//! `docs/implementation/ENGINEERING_FOUNDATION.md` for the layout rationale.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod ast;
pub mod backend;
pub mod cli;
pub mod diagnostics;
pub mod doc;
pub mod driver;
pub mod formatter;
pub mod installer;
pub mod hir;
pub mod lexer;
pub mod lsp;
pub mod mir;
pub mod module;
/// Monomorphization: creates concrete copies of generic functions.
pub mod monomorphize;
pub mod ownership;
pub mod package;
pub mod parser;
pub mod runtime;
pub mod semantics;
pub mod setup;
pub mod source;
pub mod typecheck;
pub mod upgrade;
pub mod versions;

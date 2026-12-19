#![allow(unused_imports, dead_code)]
// Compile the CLI against the simulated owner only in this test target.
#[cfg(not(test))]
compile_error!("requires cargo test");
include!("../../src/main.rs");

//! The crate's integration tests, one module per file, linked into one test binary
//! (`autotests = false` in Cargo.toml): one link and one binary on disk instead of
//! one per file (decision 0153). Run one file's tests with a filter on its module,
//! `cargo test -p <crate> --test all -- <file>::`.

mod agda;
mod core_editor;
mod core_use_package;
mod editing;
mod facade;
mod faces;
mod features;
mod fit;
mod goto;
mod program_setting;
mod replay;
mod session;
mod transcript;
mod workspaces;

/// The packages these tests run with: this one and those it needs (decision 0182).
pub(crate) fn packages() -> Vec<edom_api::package::NativePackage> {
    vec![edom_agda::package(), edom_lsp::package()]
}

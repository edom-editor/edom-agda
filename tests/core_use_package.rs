//! `use-package` (decision 0065): packages fetched with git from a local repository made in a
//! temporary directory (no network), at their pin; the lock file; nothing runs before the
//! owner trusts the content; trust pinned to the content hash; grants held to the
//! declaration; lazy loading on the first command or hook; built-in packages configured by
//! the same form; disable and delete.
//!
//! The tests of edom's `core/tests/use_package.rs` that need this package's code, moved here when
//! the packages left the edom repository (decision 0182).

use std::path::{Path, PathBuf};

use edom_core::{Declaration, Editor};

/// A fresh directory for one test.
fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("edom-use-package-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn editor(store: &Path) -> Editor {
    let mut ed = Editor::new();
    ed.set_package_store(Some(store.to_owned())).unwrap();
    ed
}

/// A package off by default is turned on by a declaration, and off again once the init no
/// longer declares it (decision 0128).
// spec: packages-system/packages#R34, packages-system/packages#R80
#[test]
fn a_declaration_enables_a_built_in_package_that_is_off_by_default() {
    let dir = temp("off-by-default");
    let mut ed = editor(&dir.join("store"));
    ed.register_package(edom_api::host::native(edom_agda::package()));
    assert!(!ed.package_enabled("edom-agda"), "agda is off by default");
    let agda = || Declaration {
        name: "agda".into(),
        ..Declaration::default()
    };
    ed.use_package(agda()).unwrap();
    assert!(ed.package_enabled("edom-agda"));
    ed.use_packages_init_loaded();
    assert!(ed.package_enabled("edom-agda"));
    // reload-init declaring it again: still on.
    ed.forget_lisp();
    ed.use_package(agda()).unwrap();
    ed.use_packages_init_loaded();
    assert!(ed.package_enabled("edom-agda"));
    // reload-init without it: off again.
    ed.forget_lisp();
    ed.use_packages_init_loaded();
    assert!(!ed.package_enabled("edom-agda"));
    // Declared once more: on.
    ed.forget_lisp();
    ed.use_package(agda()).unwrap();
    ed.use_packages_init_loaded();
    assert!(ed.package_enabled("edom-agda"));
}

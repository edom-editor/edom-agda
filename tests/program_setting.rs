//! The program the owner names in `edom-agda-program-name` is one the package may run,
//! beside its manifest's `agda` (edom decisions 0101 and 0187): the owner chose it. A value
//! set by anyone else never widens what the package runs.

use edom_core::principal::Principal as Who;
use edom_core::{Editor, Principal, Value};

fn editor() -> Editor {
    let mut ed = Editor::new();
    for package in crate::packages() {
        ed.register_package(edom_api::host::native(package));
    }
    ed.package_enable("edom-agda").unwrap();
    ed
}

fn may_run(ed: &Editor, program: &str) -> bool {
    ed.broker().may_run(&Principal::Core("edom-agda"), program)
}

// spec: packages/model#R21, packages-system/packages#R14
#[test]
fn the_owners_agda_program_is_run_and_one_a_guarded_package_names_is_not() {
    let mut ed = editor();
    assert!(may_run(&ed, "agda") && !may_run(&ed, "ragda"));
    // A guarded package cannot name it: refused, and nothing is added.
    let refused = ed.with_principal(Who::Package("evil".to_owned()), |ed| {
        ed.package_set("edom-agda", "program-name", Value::Str("ragda".into()))
    });
    assert!(refused.is_err(), "{refused:?}");
    assert!(!may_run(&ed, "ragda"));
    // The owner's init file names his fork of Agda: it runs, as the manifest's agda does.
    ed.package_set("edom-agda", "program-name", Value::Str("ragda".into()))
        .unwrap();
    assert!(may_run(&ed, "ragda") && may_run(&ed, "agda"));
}

//! The editor through its public API: buffers, transactions, undo, keymaps, commands.
//!
//! The tests of edom's `core/tests/editor.rs` that need this package's code, moved here when
//! the packages left the edom repository (decision 0182).

use edom_core::{Editor, KeyChord, KeySeq};

fn seq(text: &str) -> KeySeq {
    text.parse().unwrap()
}

// ----- keymaps -----------------------------------------------------------------------------

/// `C-c` and a letter are left to the user, as Emacs leaves them (decision 0146). A mode
/// layer, enabled only in the buffers of its mode, may bind `C-c` and a control character, as
/// an Emacs major mode's map does (agda2-mode's keys in Agda buffers,
/// docs/design/decisions/agda.md); the only other key under `C-c` that is on everywhere is
/// the leader's, `C-c SPC` (decision 0142).
// spec: input/keymaps#R42
#[test]
fn keys_reserved_for_lisp_commands_are_free() {
    let mut ed = Editor::new();
    // agda2-mode's keys are the agda package's (decision 0039).
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda").unwrap(); // off by default (decision 0128)
    let letters = || {
        ('a'..='z')
            .chain('A'..='Z')
            .map(|c| format!("C-c {c}"))
            .collect::<Vec<_>>()
    };
    for key in letters() {
        assert!(ed.key_bindings(&seq(&key)).is_empty(), "{key} is bound");
    }
    let fs = std::sync::Arc::new(edom_core::MemFs::new());
    fs.add_file("/p/A.agda", "module A where\n");
    ed.set_file_system(fs);
    let scratch = ed.current_buffer();
    let agda = ed.open_file("/p/A.agda").unwrap();
    assert!(
        !ed.key_bindings(&seq("C-c C-l")).is_empty(),
        "the mode binds C-c C-l"
    );
    ed.switch_to_buffer(scratch).unwrap();
    assert!(ed.key_bindings(&seq("C-c C-l")).is_empty());
    for key in letters() {
        assert!(ed.key_bindings(&seq(&key)).is_empty(), "{key} is bound");
    }
    let ctrl_c = seq("C-c").chords()[0];
    let space = seq("SPC").chords()[0];
    let under_c = |keys: &[KeyChord]| keys.first() == Some(&ctrl_c);
    for layer in ed.layers() {
        if layer.everywhere {
            assert!(
                !ed.layer_bindings(&layer.name)
                    .unwrap()
                    .iter()
                    .any(|(key, _)| under_c(key.chords())),
                "{} binds C-c everywhere",
                layer.name
            );
            assert!(
                ed.layer_keymaps(&layer.name)
                    .unwrap()
                    .iter()
                    .all(|(key, _)| !under_c(key.chords()) || key.chords() == [ctrl_c, space]),
                "{} binds a keymap under C-c everywhere",
                layer.name
            );
        }
    }
    assert!(ed.layer_is_active(edom_agda::AGDA_LAYER, agda));
}

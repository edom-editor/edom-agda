//! Agda's faces (decision 0149): the aspects take the syntax colours, and the problems a
//! background every built-in theme's text stays readable on.

use edom_core::{builtin_themes, contrast, edom_syntax::Face, FaceTable};

/// The core's faces and Agda's, drawn in each built-in theme.
fn tables() -> Vec<(String, edom_core::ThemeSpec, FaceTable)> {
    let mut specs = edom_core::core_faces();
    specs.extend(edom_agda::faces::faces());
    builtin_themes()
        .iter()
        .map(|theme| {
            let table = FaceTable::resolve(&specs, theme, true);
            (theme.name.clone(), (**theme).clone(), table)
        })
        .collect()
}

// spec: engine/faces-themes#R9, engine/faces-themes#R11, packages/agda#R15
#[test]
fn agdas_aspects_take_the_syntax_colours_and_problems_a_background() {
    for (name, theme, table) in tables() {
        let fg = |face: &str| table.get(face).and_then(|f| f.foreground);
        let bg = |face: &str| table.get(face).and_then(|f| f.background);
        assert_eq!(
            fg("agda-datatype"),
            Some(theme.face(Face::Type).color),
            "{name}"
        );
        assert_eq!(fg("agda-bound"), Some(theme.face(Face::String).color));
        assert_eq!(fg("agda-field"), Some(theme.face(Face::Keyword).color));
        assert_eq!(
            fg("agda-inductiveconstructor"),
            Some(theme.face(Face::VariableBuiltin).color)
        );
        assert_eq!(fg("agda-postulate"), Some(theme.palette.diff_removed));
        assert_eq!(fg("agda-unsolvedmeta"), None);
        assert!(bg("agda-goal").is_some());
        assert_eq!(bg("agda-keyword"), None);
        for (face, drawn) in table.iter() {
            if let (true, Some(under)) = (face.starts_with("agda-"), drawn.background) {
                assert!(
                    contrast(theme.palette.foreground, under) >= edom_core::TINT_CONTRAST,
                    "{name}: text on {face} ({under:06x})"
                );
            }
        }
    }
}

// spec: engine/faces-themes#R6, packages/agda#R23
#[test]
fn the_faces_come_and_go_with_the_package() {
    let mut ed = edom_core::Editor::new();
    edom_api::host::register(&mut ed, edom_agda::package());
    assert!(ed.face("agda-goal").is_none(), "off by default");
    ed.package_enable("edom-agda").unwrap();
    let goal = ed.face("agda-goal").expect("defined");
    assert_eq!(goal.package, Some("edom-agda"));
    assert!(goal.background.is_some());
    assert!(ed.face_table().get("agda-goal").is_some());
    ed.package_disable("edom-agda").unwrap();
    assert!(ed.face("agda-goal").is_none());
    assert!(ed.face_table().get("agda-goal").is_none());
}

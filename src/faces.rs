//! Agda's faces (decision 0149; `docs/design/decisions/agda.md`): one per aspect of Agda's
//! highlighting, `agda-` and the aspect's name. The aspects that colour text take the
//! syntax faces, as an Emacs configuration may remap agda2-mode's faces onto font-lock's;
//! the problems and the goals are drawn behind the text, in hues tinted into the theme's
//! background only as far as keeps its text readable.

use edom_api::{FaceColor, FaceSpec, Underline};

/// The face of ragda's `mismatch` aspect (`--rich-messages`): the first subterms that
/// differ in a type mismatch, drawn over the face of what they are (R91).
pub const AGDA_MISMATCH_FACE: &str = "agda-mismatch";
/// The face of ragda's `section` aspect: a section's heading in the information buffer
/// and the goals panel (R92).
pub const AGDA_SECTION_FACE: &str = "agda-section";

/// A face of an aspect that colours text: the syntax face it inherits.
const TEXT: [(&str, &str); 21] = [
    ("keyword", "keyword"),
    ("field", "keyword"),
    ("string", "string"),
    ("bound", "string"),
    ("number", "constant"),
    ("module", "constant"),
    ("symbol", "operator"),
    ("generalizable", "operator"),
    ("datatype", "type"),
    ("primitivetype", "type"),
    ("inductiveconstructor", "variable.builtin"),
    ("coinductiveconstructor", "variable.builtin"),
    ("operator", "variable.builtin"),
    ("record", "variable.builtin"),
    ("primitive", "variable.builtin"),
    ("function", "function"),
    ("macro", "function"),
    ("comment", "comment"),
    ("markup", "comment"),
    ("pragma", "attribute"),
    ("postulate", ""),
];

/// A face of a goal or a problem: its background on light and on dark themes.
const BACKGROUNDS: [(&str, u32, u32); 17] = [
    ("goal", 0x00D6_E9F8, 0x002F_4A5C),
    ("unsolvedmeta", 0x00FF_F3A0, 0x006B_5A00),
    ("unsolvedconstraint", 0x00FF_F3A0, 0x006B_5A00),
    ("terminationproblem", 0x00FF_C9B0, 0x007A_2E1A),
    ("error", 0x00FF_B8B8, 0x007A_1F1F),
    ("errorwarning", 0x00FF_B8B8, 0x007A_1F1F),
    ("positivityproblem", 0x00E8_C9A0, 0x006E_4A1E),
    ("coverageproblem", 0x00F5_DEB3, 0x005E_5030),
    ("incompletepattern", 0x00F0_C8F0, 0x005A_2E5A),
    ("confluenceproblem", 0x00FF_D9A0, 0x006A_4A1A),
    ("instanceproblem", 0x00FF_D9A0, 0x006A_4A1A),
    ("missingdefinition", 0x00FF_D9A0, 0x006A_4A1A),
    ("deadcode", 0x00E2_E2E2, 0x0040_4040),
    ("catchallclause", 0x00E2_E2E2, 0x0040_4040),
    ("shadowingintelescope", 0x00E2_E2E2, 0x0040_4040),
    ("cosmeticproblem", 0x00E2_E2E2, 0x0040_4040),
    ("typechecks", 0x00CD_EFD2, 0x0024_452B),
];

/// Every face of Agda's.
pub fn faces() -> Vec<FaceSpec> {
    let text = TEXT.iter().map(|(aspect, syntax)| {
        let face = FaceSpec::new(format!("agda-{aspect}"), format!("Agda's aspect {aspect}."));
        match *syntax {
            // A postulate is drawn as a removed line is: it is not proved.
            "" => face.foreground(FaceColor::theme("diff-removed")),
            syntax => face.inherit(syntax),
        }
    });
    let backgrounds = BACKGROUNDS.iter().map(|(aspect, light, dark)| {
        FaceSpec::new(format!("agda-{aspect}"), format!("Behind Agda's {aspect}.")).background(
            FaceColor::Tint {
                light: *light,
                dark: *dark,
            },
        )
    });
    // ragda's two aspects of `--rich-messages`, in information buffers only. The mismatch
    // sets no text colour, so the face of what it is (a postulate, a bound name) shows
    // through it: an underline and the error's tint mark it.
    let rich = [
        FaceSpec::new(
            AGDA_MISMATCH_FACE,
            "Where the two sides of a type mismatch first differ (ragda's --rich-messages).",
        )
        .underline(Underline::Line, FaceColor::theme("error"))
        .background(FaceColor::Tint {
            light: 0x00FF_B8B8,
            dark: 0x007A_1F1F,
        })
        .bold(true),
        FaceSpec::new(
            AGDA_SECTION_FACE,
            "A section's heading in Agda's information (ragda's --rich-messages): \
             Goal, Context, Errors, ...; TAB folds the section.",
        )
        .inherit("section-heading")
        .bold(true),
    ];
    text.chain(backgrounds).chain(rich).collect()
}

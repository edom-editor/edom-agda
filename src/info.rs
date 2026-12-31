//! The information buffer as agda2-mode draws it (AGDA-0040): Agda's annotations of the
//! text it shows become ranges with the faces of the file's highlighting, a name in it goes
//! to its definition (agda2-mode's `agda2-info-goto-definition-keyboard`: `RET`, `M-.`),
//! a place Agda names in it (`/path/M.agda:9.10-14`) to that place, as agda2-mode's
//! `compile-goto-error` does when there is no name, and the title Agda gives is in the
//! buffer's mode line, where agda2-mode puts it (`mode-line-buffer-identification`).

use std::path::{Path, PathBuf};

use edom_api::here;
use edom_api::mode_line::{SegmentPlace, SegmentText};
use edom_api::{BufferId, Command, Ed, Effect, FaceSpec, Value, WindowId, WireError};

use crate::faces::{AGDA_MISMATCH_FACE, AGDA_SECTION_FACE};
use crate::{agda_error, Agda, AgdaAnnotation, BACKGROUND_ASPECTS, TEXT_ASPECTS};

/// The information buffer's keys (agda2-mode's local map of `*Agda information*`), the
/// layer of its major mode.
pub const AGDA_INFO_LAYER: &str = "agda2-info-mode-map";
/// Its keys in evil's normal state.
pub const AGDA_INFO_NORMAL_LAYER: &str = "agda2-info-mode-map/normal";
/// The owner of the ranges drawn from Agda's annotations of a text it sent: in
/// `*Agda information*`, `*Agda debug*` and the goals panel.
pub const AGDA_INFO_OWNER: &str = "agda-info";
/// The face of the title in the information buffer's mode line: bold, as agda2-mode
/// draws it.
pub const AGDA_INFO_TITLE_FACE: &str = "agda-info-title";

/// The faces of an annotation's aspects: the face of its first text aspect, in the order of
/// [`TEXT_ASPECTS`], and one for each background aspect it has (R15). Of the aspects only
/// information buffers have (ragda's `--rich-messages`, R91): a `section` heading is drawn
/// with [`AGDA_SECTION_FACE`], a `hole` (`?N`) as a goal of the file is, and a `mismatch`
/// with [`AGDA_MISMATCH_FACE`] over the face of what it is, after every other.
pub(crate) fn aspect_faces(aspects: &[String]) -> (Option<String>, Vec<String>) {
    let has = |aspect: &str| aspects.iter().any(|atom| atom == aspect);
    let text = if has("section") {
        Some(AGDA_SECTION_FACE.to_owned())
    } else {
        TEXT_ASPECTS
            .iter()
            .find(|a| has(a))
            .map(|a| format!("agda-{a}"))
    };
    let mut backgrounds: Vec<String> = BACKGROUND_ASPECTS
        .iter()
        .filter(|a| has(a))
        .map(|a| format!("agda-{a}"))
        .collect();
    if has("hole") {
        backgrounds.push("agda-goal".to_owned());
    }
    if has("mismatch") {
        backgrounds.push(AGDA_MISMATCH_FACE.to_owned());
    }
    (text, backgrounds)
}

/// A definition site as a range's value: `(FILE POSITION)`, the position from 1.
pub(crate) fn site_value(site: Option<&(PathBuf, usize)>) -> Value {
    site.map_or_else(Value::nil, |(file, pos)| {
        Value::List(vec![
            Value::Str(file.display().to_string()),
            Value::Int(i64::try_from(*pos).unwrap_or(0)),
        ])
    })
}

/// Draw `annotations` (0-based character offsets into the buffer's text) over the text of
/// `buffer`, replacing what was drawn of them before (R80): a range of owner
/// [`AGDA_INFO_OWNER`] with the face of its first text aspect and its definition site,
/// and one per background aspect, as the file's highlighting is drawn (R15).
pub(crate) fn draw(ed: &mut Ed, buffer: BufferId, annotations: &[AgdaAnnotation]) {
    ed.clear_ranges(buffer, AGDA_INFO_OWNER);
    let Some(len) = ed.buffer(buffer).map(|b| b.len_chars()) else {
        return;
    };
    for a in annotations {
        // Out of the text, nothing: as `annotation-annotate` leaves one out.
        let end = a.end;
        if end <= a.start || end > len {
            continue;
        }
        let (face, backgrounds) = aspect_faces(&a.aspects);
        let site = site_value(a.site.as_ref());
        if face.is_some() || !site.is_nil() {
            let _ = ed.add_range(buffer, a.start, end, AGDA_INFO_OWNER, face.as_deref(), site);
        }
        for face in backgrounds {
            let _ = ed.add_range(
                buffer,
                a.start,
                end,
                AGDA_INFO_OWNER,
                Some(&face),
                Value::nil(),
            );
        }
    }
}

/// Take `owner`'s ranges of `buffer` off `start .. end`, as agda2-mode's
/// `annotation-annotate` with no aspects removes the annotations there: a range inside
/// it goes, and one that reaches out of it keeps the parts outside (R85).
pub(crate) fn remove_between(ed: &mut Ed, buffer: BufferId, owner: &str, start: usize, end: usize) {
    let hit: Vec<_> = ed
        .ranges(buffer)
        .iter()
        .filter(|r| &*r.owner == owner && r.start < end && start < r.end)
        .map(|r| (r.id, r.start, r.end, r.face.clone(), r.value.clone()))
        .collect();
    for (id, from, to, face, value) in hit {
        ed.remove_range(buffer, id);
        for (a, b) in [(from, start), (end, to)] {
            if a < b {
                let _ = ed.add_range(buffer, a, b, owner, face.as_deref(), value.clone());
            }
        }
    }
}

/// The definition site `owner`'s ranges give `pos` of `buffer`.
pub(crate) fn site_at(
    ed: &Ed,
    buffer: BufferId,
    owner: &str,
    pos: usize,
) -> Option<(PathBuf, usize)> {
    ed.ranges_at(buffer, pos).into_iter().find_map(|r| {
        if &*r.owner != owner {
            return None;
        }
        match &r.value {
            Value::List(items) => match items.as_slice() {
                [Value::Str(file), Value::Int(pos)] => {
                    Some((PathBuf::from(file), usize::try_from(*pos).unwrap_or(1)))
                }
                _ => None,
            },
            _ => None,
        }
    })
}

/// A place Agda names in its text: `FILE:LINE.COL`, from 1, as agda2-mode's
/// `compilation-error-regexp-alist` of the information buffer reads it
/// (`[\/][^[:space:]]*:LINE.COL(-(LINE.)?COL)?`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Location {
    pub(crate) file: PathBuf,
    pub(crate) line: usize,
    pub(crate) col: usize,
    /// Where it is in the line it was read from, in characters.
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// The places named in `line`, in order.
pub(crate) fn locations(line: &str) -> Vec<Location> {
    let chars: Vec<char> = line.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let token_end = (i..chars.len())
            .find(|j| chars[*j].is_whitespace())
            .unwrap_or(chars.len());
        if let Some(location) = location_in(&chars, i, token_end) {
            found.push(location);
        }
        i = token_end;
    }
    found
}

/// The place named in `chars[from..to]`, a word: from its first `/` or `\` to the last
/// `:LINE.COL` after it (the regexp's greedy file name), and the range after it.
fn location_in(chars: &[char], from: usize, to: usize) -> Option<Location> {
    let start = (from..to).find(|i| matches!(chars[*i], '/' | '\\'))?;
    let digits = |at: usize| (at..to).take_while(|j| chars[*j].is_ascii_digit()).count();
    let number = |at: usize, n: usize| -> Option<usize> {
        chars[at..at + n].iter().collect::<String>().parse().ok()
    };
    for colon in (start + 1..to).rev() {
        if chars[colon] != ':' {
            continue;
        }
        let line_digits = digits(colon + 1);
        let dot = colon + 1 + line_digits;
        if line_digits == 0 || dot >= to || chars[dot] != '.' {
            continue;
        }
        let col_digits = digits(dot + 1);
        if col_digits == 0 {
            continue;
        }
        let mut end = dot + 1 + col_digits;
        // `-COL` or `-LINE.COL`.
        if end < to && chars[end] == '-' {
            let first = digits(end + 1);
            if first > 0 {
                let after = end + 1 + first;
                end = if after < to && chars[after] == '.' && digits(after + 1) > 0 {
                    after + 1 + digits(after + 1)
                } else {
                    after
                };
            }
        }
        return Some(Location {
            file: PathBuf::from(chars[start..colon].iter().collect::<String>()),
            line: number(colon + 1, line_digits)?,
            col: number(dot + 1, col_digits)?,
            start,
            end,
        });
    }
    None
}

/// The place named on the line of `pos` in `buffer`: the one `pos` is in, else the first.
pub(crate) fn location_at(ed: &Ed, buffer: BufferId, pos: usize) -> Option<Location> {
    let leaf = ed.buffer(buffer)?;
    let line = leaf.line_of(pos);
    let start = leaf.line_start(line);
    let text = leaf.substring(start, leaf.line_end(line)).ok()?;
    let column = pos - start;
    let all = locations(&text);
    all.iter()
        .find(|l| l.start <= column && column < l.end)
        .or(all.first())
        .cloned()
}

/// Where in a file to go.
pub(crate) enum Spot {
    /// A character offset, from 1, as Agda's definition sites give it.
    Offset(usize),
    /// A line and a column, from 1.
    LineCol(usize, usize),
    /// A buffer position, from 0.
    Pos(usize),
}

/// Go to `spot` of `file` from `from` (the information buffer or the goals panel), in
/// another window than `from`'s, as agda2-mode's `annotation-goto-indirect` with
/// OTHER-WINDOW does: a window of the current workspace that shows the file already, else
/// the other window `display-buffer` would use. `M-,` comes back.
pub(crate) fn jump(ed: &mut Ed, from: BufferId, file: &Path, spot: Spot) -> Result<(), WireError> {
    let target = match ed.find_file_buffer(file) {
        Some(buffer) => buffer,
        None => ed.visit_file(file)?,
    };
    jump_to_buffer(ed, from, target, spot)
}

/// [`jump`] to `spot` of buffer `target`.
pub(crate) fn jump_to_buffer(
    ed: &mut Ed,
    from: BufferId,
    target: BufferId,
    spot: Spot,
) -> Result<(), WireError> {
    ed.remember_jump();
    let window = window_for(ed, from, target)?;
    if ed.window_buffer(window) != Some(target) {
        ed.set_window_buffer(window, target)?;
    }
    ed.select_window(window)?;
    let leaf = ed.buf(target)?;
    let len = leaf.len_chars();
    let pos = match spot {
        Spot::Offset(pos) => pos.saturating_sub(1),
        Spot::Pos(pos) => pos,
        Spot::LineCol(line, col) => {
            let line = line
                .saturating_sub(1)
                .min(leaf.len_lines().saturating_sub(1));
            let start = leaf.line_start(line);
            (start + col.saturating_sub(1)).min(leaf.line_end(line))
        }
    };
    ed.set_point(target, pos.min(len))?;
    ed.windows_after_command();
    Ok(())
}

/// The window to show `target` in, from a window showing `from`.
fn window_for(ed: &mut Ed, from: BufferId, target: BufferId) -> Result<WindowId, WireError> {
    let workspace = ed.current_workspace();
    let selected = ed.selected_window();
    let here = |ed: &Ed, w: &WindowId| ed.window_workspace(*w) == Some(workspace);
    if let Some(window) = ed.buffer_windows(target).into_iter().find(|w| here(ed, w)) {
        return Ok(window);
    }
    if ed.window_buffer(selected) != Some(from) {
        return Ok(selected);
    }
    // A window of the workspace that shows neither, the file's buffers first: one that
    // showed an Agda file is where agda2-mode's `find-file-other-window` lands.
    let others: Vec<WindowId> = ed
        .windows()
        .into_iter()
        .filter(|w| *w != selected && here(ed, w))
        .filter(|w| ed.window_buffer(*w) != Some(from))
        .collect();
    if let Some(window) = others
        .iter()
        .find(|w| ed.window_buffer(**w).is_some_and(|b| ed.is_agda_buffer(b)))
        .or(others.first())
    {
        return Ok(*window);
    }
    Ok(ed.other_window_for_display()?.0)
}

/// `agda2-info-goto-definition-keyboard` in `buffer`: the definition of the name at point,
/// else the place named on its line.
pub(crate) fn goto(ed: &mut Ed, buffer: BufferId) -> Result<(), WireError> {
    let point = ed.buf(buffer)?.point();
    if let Some((file, pos)) = site_at(ed, buffer, AGDA_INFO_OWNER, point) {
        return jump(ed, buffer, &file, Spot::Offset(pos));
    }
    if let Some(at) = location_at(ed, buffer, point) {
        return jump(ed, buffer, &at.file, Spot::LineCol(at.line, at.col));
    }
    Err(agda_error("No definition or place named here"))
}

pub(crate) fn install(ed: &mut Ed) -> Result<(), WireError> {
    ed.define_face(
        FaceSpec::new(
            AGDA_INFO_TITLE_FACE,
            "The title Agda gives what *Agda information* shows, in its mode line.",
        )
        .bold(true),
    )?;
    ed.define_command(
        Command::new(
            "agda2-info-goto-definition-keyboard",
            Effect::Local,
            "In the Agda information buffer, go to the definition of the name at point, in \
             another window; on a place Agda names (/path/M.agda:9.10-14), go there. M-, goes \
             back.",
            here!(),
        )
        .keys(&[
            (AGDA_INFO_LAYER, "RET"),
            (AGDA_INFO_LAYER, "M-."),
            (AGDA_INFO_NORMAL_LAYER, "RET"),
            (AGDA_INFO_NORMAL_LAYER, "g d"),
        ])
        .run(|ed, inv| goto(ed, inv.buffer)),
    );
    // agda2-mode's title, in the place of the buffer's name in its mode line.
    ed.define_mode_line_segment(
        "agda-info-title",
        SegmentPlace::Left,
        0,
        100,
        |ed, buffer| {
            let title = ed.agda_info_title();
            if ed.agda_info_buffer() != Some(buffer) || title.is_empty() {
                return Vec::new();
            }
            vec![SegmentText::new(title).face(AGDA_INFO_TITLE_FACE)]
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: packages/agda#R81
    #[test]
    fn places_are_read_as_agda2_modes_information_buffer_reads_them() {
        let found = locations("/proj/Feat.agda:9.10-12.13: error: [UnsolvedInteractionMetas]");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].file, PathBuf::from("/proj/Feat.agda"));
        assert_eq!((found[0].line, found[0].col), (9, 10));
        assert_eq!((found[0].start, found[0].end), (0, 26));
        let found = locations("  /proj/Feat.agda:9.10-14 and /a b/c:1.2 x:3.4");
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].start, found[0].end), (2, 25));
        assert_eq!(found[1].file, PathBuf::from("/c"));
        assert_eq!((found[1].line, found[1].col), (1, 2));
        assert!(locations("Goal: ℕ ?0 : A").is_empty());
        let found = locations("bound at /proj/Cmds.agda:35.11-12");
        assert_eq!(found[0].file, PathBuf::from("/proj/Cmds.agda"));
        assert_eq!((found[0].line, found[0].col), (35, 11));
    }

    // spec: packages/agda#R80
    #[test]
    fn aspects_take_the_faces_of_the_files_highlighting() {
        let aspects = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            aspect_faces(&aspects(&["function", "operator"])),
            (Some("agda-function".to_owned()), vec![])
        );
        assert_eq!(
            aspect_faces(&aspects(&["unsolvedmeta", "bound"])),
            (
                Some("agda-bound".to_owned()),
                vec!["agda-unsolvedmeta".to_owned()]
            )
        );
        assert_eq!(aspect_faces(&[]), (None, vec![]));
    }

    // spec: packages/agda#R91
    #[test]
    fn ragdas_rich_aspects_take_a_heading_a_goal_and_a_mismatch_face() {
        let aspects = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            aspect_faces(&aspects(&["mismatch", "postulate"])),
            (
                Some("agda-postulate".to_owned()),
                vec!["agda-mismatch".to_owned()]
            )
        );
        assert_eq!(
            aspect_faces(&aspects(&["section"])),
            (Some("agda-section".to_owned()), vec![])
        );
        assert_eq!(
            aspect_faces(&aspects(&["hole"])),
            (None, vec!["agda-goal".to_owned()])
        );
        for kind in [
            "datatype",
            "record",
            "inductiveconstructor",
            "field",
            "postulate",
            "primitive",
            "macro",
            "bound",
        ] {
            assert_eq!(
                aspect_faces(&aspects(&[kind])).0,
                Some(format!("agda-{kind}"))
            );
        }
    }
}

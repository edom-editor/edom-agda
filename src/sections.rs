//! Sections of what Agda shows (AGDA-0047): ragda's `--rich-messages` marks section
//! headings in its information texts with the aspect `section`, its note the section's
//! name (`Goal`, `Context`, `Goals`, `Errors`, `Expected`, ...). A section runs from its
//! heading to the next heading, or to the end of the text. Headings are drawn with
//! `agda-section` (R91), and `TAB` on a section folds it: its lines after the heading's
//! are left out of the buffer and ` …` is drawn after the heading, as a section buffer of
//! edom's shows a folded section (the package API has no invisible text, so a fold writes
//! the buffer without them). The fold is kept by the section's name, so a `Context` folded
//! stays folded in the next goal's information, until `TAB` opens it (R92).
//!
//! The text Agda sent is kept whole, with its annotations at their places in it: what is
//! written is that text with the folded sections' bodies left out, and the annotations
//! moved with it. Nothing is folded until the owner folds it, so the buffer holds Agda's
//! text byte for byte until then (R18).

use std::collections::HashSet;

use edom_api::{here, BufferId, Command, Ed, Effect, WireError};

use crate::faces::AGDA_SECTION_FACE;
use crate::features::{state, state_mut};
use crate::info::{self, AGDA_INFO_LAYER, AGDA_INFO_NORMAL_LAYER, AGDA_INFO_OWNER};
use crate::panel::{AGDA_GOALS_LAYER, AGDA_GOALS_NORMAL_LAYER};
use crate::{agda_error, agda_ref, AgdaAnnotation};

/// What is drawn after a folded section's heading.
pub(crate) const FOLDED: &str = " \u{2026}";

/// A heading in a text: where it is (characters) and the section's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Heading {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) name: String,
}

/// The headings `annotations` mark in a text of `len` characters, in order: each
/// annotation with the aspect `section`, named by its note (else by its text).
pub(crate) fn headings(chars: &[char], annotations: &[AgdaAnnotation]) -> Vec<Heading> {
    let mut found: Vec<Heading> = annotations
        .iter()
        .filter(|a| a.aspects.iter().any(|x| x == "section"))
        .filter(|a| a.start < a.end && a.end <= chars.len())
        .map(|a| Heading {
            start: a.start,
            end: a.end,
            name: a.note.clone().unwrap_or_else(|| {
                chars[a.start..a.end]
                    .iter()
                    .collect::<String>()
                    .trim_end_matches(':')
                    .trim()
                    .to_owned()
            }),
        })
        .collect();
    found.sort_by_key(|h| h.start);
    found
}

/// The part of the text a fold of the section of heading `i` leaves out: from the end of
/// the heading's line to the end of the line before the next heading's (or of the text's
/// last line), so that the heading's line and the next one's stay whole. Empty when the
/// section has no line of its own after its heading's.
fn body(chars: &[char], headings: &[Heading], i: usize) -> (usize, usize) {
    let line_end = |from: usize| {
        (from..chars.len())
            .find(|j| chars[*j] == '\n')
            .unwrap_or(chars.len())
    };
    let from = line_end(headings[i].end);
    let to = match headings.get(i + 1) {
        // The line break before the next heading's line stays.
        Some(next) => (0..next.start)
            .rev()
            .find(|j| chars[*j] == '\n')
            .unwrap_or(0),
        // The text's last line break stays.
        None if chars.last() == Some(&'\n') => chars.len() - 1,
        None => chars.len(),
    };
    (from, to.max(from))
}

/// A text as it is written with some sections folded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct View {
    pub(crate) text: String,
    pub(crate) annotations: Vec<AgdaAnnotation>,
    /// The headings, at their places in [`View::text`], and whether each is folded.
    pub(crate) headings: Vec<(Heading, bool)>,
}

/// `text` with the sections named in `folded` folded, and `annotations` (of `text`) moved
/// to their places in what is left; an annotation in a folded body goes.
pub(crate) fn view(text: &str, annotations: &[AgdaAnnotation], folded: &HashSet<String>) -> View {
    let chars: Vec<char> = text.chars().collect();
    let all = headings(&chars, annotations);
    let mut hidden: Vec<(usize, usize)> = Vec::new();
    let mut shown_headings = Vec::new();
    for (i, heading) in all.iter().enumerate() {
        let (from, to) = body(&chars, &all, i);
        let fold = folded.contains(&heading.name) && from < to;
        if fold {
            hidden.push((from, to));
        }
        shown_headings.push((heading.clone(), fold));
    }
    // Where `pos` of the text is in the view: a position in a hidden part is at its start.
    let at = |pos: usize| -> usize {
        let mut out = pos;
        for (from, to) in &hidden {
            if pos >= *to {
                out -= to - from;
            } else if pos > *from {
                out -= pos - from;
            }
        }
        out
    };
    let mut shown = String::with_capacity(text.len());
    let mut next = 0;
    for (from, to) in &hidden {
        shown.extend(&chars[next..*from]);
        next = *to;
    }
    shown.extend(&chars[next..]);
    let moved = annotations
        .iter()
        .filter_map(|a| {
            let (start, end) = (at(a.start), at(a.end));
            (start < end || a.start == a.end).then(|| AgdaAnnotation {
                start,
                end,
                ..a.clone()
            })
        })
        .collect();
    View {
        text: shown,
        annotations: moved,
        headings: shown_headings
            .into_iter()
            .map(|(h, fold)| {
                (
                    Heading {
                        start: at(h.start),
                        end: at(h.end),
                        name: h.name,
                    },
                    fold,
                )
            })
            .collect(),
    }
}

/// Which of the package's buffers of Agda's text a buffer is: they keep their folds apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Place {
    Info,
    Panel,
}

/// The names of the sections folded in each place.
#[derive(Default)]
pub(crate) struct Folds {
    info: HashSet<String>,
    panel: HashSet<String>,
}

impl Folds {
    fn of(&self, place: Place) -> &HashSet<String> {
        match place {
            Place::Info => &self.info,
            Place::Panel => &self.panel,
        }
    }

    fn of_mut(&mut self, place: Place) -> &mut HashSet<String> {
        match place {
            Place::Info => &mut self.info,
            Place::Panel => &mut self.panel,
        }
    }
}

/// Where point goes when a text is written.
pub(crate) enum Point {
    Start,
    End,
    /// At the start of the line of the heading of this name, else the start.
    Heading(String),
}

/// Write `text` (Agda's, whole) into `buffer` with the sections folded in `place` folded,
/// drawn with `annotations` (of `text`, R80), headings with `agda-section` and ` …` after
/// a folded one (R92).
pub(crate) fn write(
    ed: &mut Ed,
    buffer: BufferId,
    place: Place,
    text: &str,
    annotations: &[AgdaAnnotation],
    point: Point,
) {
    let folded = state(ed)
        .map(|s| s.folds.of(place).clone())
        .unwrap_or_default();
    let view = view(text, annotations, &folded);
    let target = match &point {
        Point::Heading(name) => view
            .headings
            .iter()
            .find(|(h, _)| &h.name == name)
            .map(|(h, _)| h.start),
        _ => None,
    };
    let drawn = ed.draw_buffer(buffer, |leaf| {
        leaf.replace_all(&view.text);
        let pos = match (&point, target) {
            (Point::End, _) => leaf.len_chars(),
            (_, Some(pos)) => leaf.line_start(leaf.line_of(pos)),
            _ => 0,
        };
        leaf.set_point(pos);
    });
    if drawn.is_none() {
        return;
    }
    info::draw(ed, buffer, &view.annotations);
    // ` …` after each folded heading, as a section buffer marks a folded section.
    for (heading, _) in view.headings.iter().filter(|(_, fold)| *fold) {
        let id = ed
            .ranges(buffer)
            .iter()
            .find(|r| {
                &*r.owner == AGDA_INFO_OWNER
                    && r.start == heading.start
                    && r.end == heading.end
                    && r.face.as_deref() == Some(AGDA_SECTION_FACE)
            })
            .map(|r| r.id);
        if let Some(id) = id {
            ed.set_range_after(buffer, id, Some(FOLDED));
        }
    }
}

/// The place of `buffer` and the text it shows, whole, with its annotations.
fn source(ed: &Ed, buffer: BufferId) -> Option<(Place, String, Vec<AgdaAnnotation>)> {
    let agda = agda_ref(ed);
    if agda.info == Some(buffer) && agda.info_text.0 == Some(buffer) {
        return Some((
            Place::Info,
            agda.info_text.1.clone(),
            agda.info_annotations.clone(),
        ));
    }
    let (text, annotations) = crate::panel::listing_text(ed, buffer)?;
    Some((Place::Panel, text, annotations))
}

/// `edom-agda-section-toggle` in `buffer`: fold the section point is in, or open it.
pub(crate) fn toggle(ed: &mut Ed, buffer: BufferId) -> Result<(), WireError> {
    let (place, text, annotations) =
        source(ed, buffer).ok_or_else(|| agda_error("No sections here"))?;
    let folded = state(ed)
        .map(|s| s.folds.of(place).clone())
        .unwrap_or_default();
    let shown = view(&text, &annotations, &folded);
    let point = ed.buf(buffer)?.point();
    // The section point is in: the last heading at or before point's line.
    let line_end = {
        let leaf = ed.buf(buffer)?;
        leaf.line_end(leaf.line_of(point))
    };
    let (heading, _) = shown
        .headings
        .iter()
        .rev()
        .find(|(h, _)| h.start <= line_end.max(point))
        .ok_or_else(|| agda_error("No section here"))?
        .clone();
    let folds = state_mut(ed).folds.of_mut(place);
    if !folds.remove(&heading.name) {
        folds.insert(heading.name.clone());
    }
    write(
        ed,
        buffer,
        place,
        &text,
        &annotations,
        Point::Heading(heading.name),
    );
    Ok(())
}

pub(crate) fn install(ed: &mut Ed) {
    ed.define_command(
        Command::new(
            "edom-agda-section-toggle",
            Effect::Local,
            "In the Agda information buffer or the goals panel, fold the section point is in \
             (Goal, Context, Errors, ..., as ragda's --rich-messages marks them), or open \
             it. A section folded stays folded by its name in what Agda shows next.",
            here!(),
        )
        .keys(&[
            (AGDA_INFO_LAYER, "TAB"),
            (AGDA_INFO_NORMAL_LAYER, "TAB"),
            (AGDA_GOALS_LAYER, "TAB"),
            (AGDA_GOALS_NORMAL_LAYER, "TAB"),
        ])
        .run(|ed, inv| toggle(ed, inv.buffer)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(start: usize, end: usize, name: &str) -> AgdaAnnotation {
        AgdaAnnotation {
            start,
            end,
            aspects: vec!["section".to_owned()],
            url: None,
            token_based: true,
            note: Some(name.to_owned()),
            site: None,
        }
    }

    fn bound(start: usize, end: usize) -> AgdaAnnotation {
        AgdaAnnotation {
            aspects: vec!["bound".to_owned()],
            ..section(start, end, "")
        }
    }

    // spec: packages/agda#R92
    #[test]
    fn a_folded_section_keeps_its_heading_line_and_moves_what_follows() {
        let text = "Goal: P\nHave: P\n———— Context ——\np : A\nn : N\n";
        let context = text.chars().position(|c| c == '—').unwrap();
        let p = text.find("p :").map(|b| text[..b].chars().count()).unwrap();
        let annotations = vec![
            section(0, 5, "Goal"),
            section(8, 13, "Have"),
            section(context, context + 14, "Context"),
            bound(p, p + 1),
        ];
        let open = view(text, &annotations, &HashSet::new());
        assert_eq!(open.text, text);
        assert_eq!(open.annotations, annotations);
        // Goal has no line of its own: nothing to fold.
        let folded: HashSet<String> = ["Goal".to_owned(), "Context".to_owned()].into();
        let shut = view(text, &annotations, &folded);
        assert_eq!(shut.text, "Goal: P\nHave: P\n———— Context ——\n");
        assert_eq!(shut.annotations.len(), 3, "the bound name in the body goes");
        assert_eq!(
            shut.headings.iter().map(|(_, f)| *f).collect::<Vec<_>>(),
            [false, false, true]
        );
        // A heading after a folded section moves up with the text.
        let text = "———— Goals ——\n?0 : A\n?1 : B\n———— Errors ——\nbad\n";
        let errors = text
            .find("———— Errors")
            .map(|b| text[..b].chars().count())
            .unwrap();
        let annotations = vec![
            section(0, 13, "Goals"),
            section(errors, errors + 14, "Errors"),
        ];
        let shut = view(text, &annotations, &["Goals".to_owned()].into());
        assert_eq!(shut.text, "———— Goals ——\n———— Errors ——\nbad\n");
        assert_eq!(shut.headings[1].0.start, 14);
        assert_eq!(shut.annotations[1].start, 14);
    }
}

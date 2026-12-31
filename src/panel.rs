//! The goals panel (AGDA-0044), beyond agda2-mode: `edom-agda-goals-panel` shows, beside
//! the file, a buffer `agda-goals` listing the goals of the Agda file with their types, as
//! Agda lists them for agda2-mode's `C-c C-?` (`agda2-show-goals`, `Cmd_metas`), drawn with
//! Agda's annotations. `RET` on a goal (`?N`) goes to it in the file; on a name, to its
//! definition; on a place Agda names, there.
//!
//! It is kept current without getting in the owner's way. A listing Agda sends anyway
//! (`*All Goals*` after a load or a give) is taken as it passes. After a command that
//! changed the goals (or how they are shown) without one, the package asks Agda with
//! `C-c C-?`'s own command, only when Agda is idle (no command running or queued) and never
//! through the queue: the request is not the running command, so a command the owner runs
//! meanwhile is sent at once and Agda answers it after, and the answer to the request goes
//! to the panel, never to `*Agda information*`.

use std::collections::HashMap;
use std::path::Path;

use edom_api::here;
use edom_api::mode_line::{SegmentPlace, SegmentText};
use edom_api::package::{MajorMode, SPECIAL_MODE};
use edom_api::process::ProcessId;
use edom_api::{BufferId, Command, Direction, DisplayAction, Ed, Effect, WireError};

use crate::features::{level, state, state_mut};
use crate::info::{self, Spot};
use crate::protocol::{self, Response};
use crate::sections;
use crate::{
    agda_error, agda_file, agda_goal, agda_mut, agda_ref, agda_stopped, Agda, AgdaAnnotation,
};

/// The panel's buffer.
pub const AGDA_GOALS_BUFFER: &str = "agda-goals";
/// Its major mode, and the mode's layer.
pub const AGDA_GOALS_MODE: &str = "agda-goals-mode";
pub const AGDA_GOALS_LAYER: &str = "agda-goals-mode-map";
pub(crate) const AGDA_GOALS_NORMAL_LAYER: &str = "agda-goals-mode-map/normal";
/// The width of the panel when it is made, in columns.
const PANEL_COLUMNS: usize = 40;
/// The command `C-c C-?` sends without a prefix argument (R9: `AsIs`).
const SHOW_GOALS: &str = "Cmd_metas AsIs";

/// What Agda last said of the goals of a file.
#[derive(Debug, Clone, Default)]
struct Listing {
    title: String,
    text: String,
    annotations: Vec<AgdaAnnotation>,
}

#[derive(Default)]
pub(crate) struct Panel {
    /// The panel's buffer, once made.
    buffer: Option<BufferId>,
    /// The Agda buffer whose goals it lists.
    file: Option<BufferId>,
    /// What Agda last listed of each Agda buffer's goals.
    listings: HashMap<BufferId, Listing>,
    /// The command (its number) that listed the goals as it ran.
    listed: Option<u64>,
    /// The running command changed the goals, or how they are shown.
    touched: bool,
    /// The Agda buffer whose goals are to be asked for when Agda is idle.
    wanted: Option<BufferId>,
    /// The request Agda is answering: its process, its number among the commands sent,
    /// and the Agda buffer it is about.
    asking: Option<(ProcessId, u64, BufferId)>,
}

/// Whether the panel shows in a window of the current workspace.
fn shown(ed: &Ed) -> bool {
    let workspace = ed.current_workspace();
    panel_buffer(ed).is_some_and(|b| {
        ed.buffer_windows(b)
            .into_iter()
            .any(|w| ed.window_workspace(w) == Some(workspace))
    })
}

fn panel_buffer(ed: &Ed) -> Option<BufferId> {
    state(ed)?.panel.buffer.filter(|b| ed.buffer(*b).is_some())
}

/// Whether the panel is open at all: shown in some window.
fn open(ed: &Ed) -> bool {
    panel_buffer(ed).is_some_and(|b| !ed.buffer_windows(b).is_empty())
}

/// The request Agda is answering, while it answers it: its replies come before its
/// prompt, which is the `n`th of the session (R7).
fn answering(ed: &Ed) -> Option<BufferId> {
    let (process, number, file) = state(ed)?.panel.asking?;
    let session = agda_ref(ed).session.as_ref()?;
    (session.process == process && session.prompts <= number).then_some(file)
}

/// Agda changed the goals or how they show: ask again when the command is done.
pub(crate) fn touch(ed: &mut Ed) {
    state_mut(ed).panel.touched = true;
}

/// See a response before it is applied. True when it is the answer to the panel's own
/// request, which goes to the panel only.
pub(crate) fn saw(ed: &mut Ed, response: &Response) -> bool {
    if let Some(file) = answering(ed) {
        return match response {
            Response::Info {
                title,
                text,
                append: false,
                annotations,
                ..
            } => {
                list(ed, file, title, text, annotations, None);
                true
            }
            // Running information of its own, none from `Cmd_metas`.
            Response::Info { append: true, .. } => true,
            _ => false,
        };
    }
    let running = agda_ref(ed)
        .session
        .as_ref()
        .and_then(|s| s.running.as_ref())
        .map(|r| (r.buffer, r.number));
    match response {
        // Agda lists all goals after a load and a give (`*All Goals*`, `*All Goals,
        // Warnings*`, `*All Done*`).
        Response::Info {
            title,
            text,
            append: false,
            annotations,
            ..
        } if title.starts_with("*All ") => {
            if let Some((buffer, number)) = running {
                list(ed, buffer, title, text, annotations, Some(number));
            }
        }
        Response::Goals(_)
        | Response::Give { .. }
        | Response::MakeCase { .. }
        | Response::SolveAll(_)
        | Response::Solve { .. } => touch(ed),
        _ => {}
    }
    false
}

/// Agda listed the goals of `file`: keep it, and show it in the panel, which follows the
/// file Agda last listed.
fn list(
    ed: &mut Ed,
    file: BufferId,
    title: &str,
    text: &str,
    annotations: &[AgdaAnnotation],
    number: Option<u64>,
) {
    let panel = &mut state_mut(ed).panel;
    panel.listings.insert(
        file,
        Listing {
            title: title.to_owned(),
            text: text.to_owned(),
            annotations: annotations.to_vec(),
        },
    );
    if panel.wanted == Some(file) {
        panel.wanted = None;
    }
    if let Some(number) = number {
        panel.listed = Some(number);
    }
    if open(ed) {
        state_mut(ed).panel.file = Some(file);
        draw(ed);
    }
}

/// The command `number` about `buffer` is done: if it changed the goals without listing
/// them, ask for them when Agda is idle.
pub(crate) fn command_done(ed: &mut Ed, buffer: BufferId, number: u64) {
    let open = open(ed);
    let panel = &mut state_mut(ed).panel;
    let touched = std::mem::take(&mut panel.touched);
    if panel.listed.take() == Some(number) || !touched {
        return;
    }
    if open && panel.file == Some(buffer) {
        panel.wanted = Some(buffer);
    }
}

/// The session ended: no answer is coming.
pub(crate) fn stopped(ed: &mut Ed) {
    let panel = &mut state_mut(ed).panel;
    panel.asking = None;
    panel.wanted = None;
    panel.touched = false;
    panel.listed = None;
}

/// A buffer was killed.
pub(crate) fn forget(ed: &mut Ed, buffer: BufferId) {
    let panel = &mut state_mut(ed).panel;
    panel.listings.remove(&buffer);
    if panel.buffer == Some(buffer) {
        panel.buffer = None;
    }
    if panel.file == Some(buffer) {
        panel.file = None;
    }
    if panel.wanted == Some(buffer) {
        panel.wanted = None;
    }
}

/// Ask for the goals wanted when Agda is idle. True when asked.
pub(crate) fn poll(ed: &mut Ed) -> bool {
    let Some(features) = state(ed) else {
        return false;
    };
    // The answer came: the prompt that ends it was counted.
    if let Some((process, number, _)) = features.panel.asking {
        let ended = agda_ref(ed)
            .session
            .as_ref()
            .is_none_or(|s| s.process != process || s.prompts > number);
        if !ended {
            return false;
        }
        state_mut(ed).panel.asking = None;
    }
    let Some(file) = state(ed).and_then(|s| s.panel.wanted) else {
        return false;
    };
    let idle = agda_ref(ed).session.as_ref().is_some_and(|s| {
        s.running.is_none() && s.queue.is_empty() && s.last.is_empty() && s.prompts > s.sent
    });
    if !idle || !open(ed) {
        return false;
    }
    state_mut(ed).panel.wanted = None;
    ask(ed, file);
    true
}

/// Send `C-c C-?`'s command about `file`, as the panel's request: not the running
/// command, so nothing waits for it (R83).
fn ask(ed: &mut Ed, file: BufferId) {
    let Ok(path) = agda_file(ed, file) else {
        return;
    };
    // Only where the owner trusts Agda to run; never asked here (R4).
    let dir = Path::new(&path)
        .parent()
        .unwrap_or(Path::new("/"))
        .to_owned();
    if !ed.is_trusted(&dir) {
        return;
    }
    let line = protocol::iotcm_level(&path, level(ed, true), SHOW_GOALS);
    let Some(session) = agda_mut(ed).session.as_mut() else {
        return;
    };
    session.sent += 1;
    let (process, number) = (session.process, session.sent);
    state_mut(ed).panel.asking = Some((process, number, file));
    if ed.process_send(process, line.as_bytes()).is_err() {
        agda_stopped(ed, None);
    }
}

/// What the panel `buffer` shows, whole (its sections open), and its annotations.
pub(crate) fn listing_text(ed: &Ed, buffer: BufferId) -> Option<(String, Vec<AgdaAnnotation>)> {
    if panel_buffer(ed) != Some(buffer) {
        return None;
    }
    let listing = state(ed).and_then(|s| {
        let file = s.panel.file?;
        s.panel.listings.get(&file).cloned()
    });
    Some(match listing {
        Some(l) if l.text.is_empty() => (String::new(), Vec::new()),
        Some(l) => (format!("{}\n", l.text), l.annotations),
        None => (
            "No goals known: C-c C-l loads the file.\n".to_owned(),
            Vec::new(),
        ),
    })
}

/// Write the panel: what Agda last listed of its file's goals, drawn with Agda's
/// annotations, its sections folded as the owner folded them (R92).
fn draw(ed: &mut Ed) {
    let Some(buffer) = panel_buffer(ed) else {
        return;
    };
    let Some((text, annotations)) = listing_text(ed, buffer) else {
        return;
    };
    sections::write(
        ed,
        buffer,
        sections::Place::Panel,
        &text,
        &annotations,
        sections::Point::Start,
    );
}

/// The goal a line of the panel names: `?N` at its start.
fn goal_on_line(line: &str) -> Option<u64> {
    let rest = line.trim_start().strip_prefix('?')?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// `RET` in the panel.
fn goto(ed: &mut Ed, buffer: BufferId) -> Result<(), WireError> {
    let leaf = ed.buf(buffer)?;
    let line = leaf.line_of(leaf.point());
    let text = leaf
        .substring(leaf.line_start(line), leaf.line_end(line))
        .unwrap_or_default();
    let file = state(ed).and_then(|s| s.panel.file);
    if let (Some(id), Some(file)) = (goal_on_line(&text), file) {
        let goal = agda_goal(ed, file, id).ok_or_else(|| {
            agda_error(format!(
                "Goal ?{id} is not in the file now; C-c C-l loads it again"
            ))
        })?;
        return info::jump_to_buffer(ed, buffer, file, Spot::Pos(goal.start + 2));
    }
    info::goto(ed, buffer)
}

/// `edom-agda-goals-panel`: show the panel of the goals of the file of `buffer` (or of
/// the file it showed), or hide it where it shows.
fn toggle(ed: &mut Ed, buffer: BufferId) -> Result<(), WireError> {
    let workspace = ed.current_workspace();
    if shown(ed) {
        let panel = panel_buffer(ed).expect("shown");
        for window in ed.buffer_windows(panel) {
            if ed.window_workspace(window) == Some(workspace) {
                ed.delete_window(window)?;
            }
        }
        return Ok(());
    }
    let file = if ed.is_agda_buffer(buffer) {
        buffer
    } else {
        state(ed)
            .and_then(|s| s.panel.file)
            .filter(|b| ed.buffer(*b).is_some())
            .ok_or_else(|| agda_error("This buffer does not visit an Agda file"))?
    };
    let panel = match panel_buffer(ed) {
        Some(panel) => panel,
        None => {
            let panel = ed
                .create_text_node(workspace, AGDA_GOALS_BUFFER, "")
                .unwrap_or_else(|_| ed.create_buffer(AGDA_GOALS_BUFFER));
            let _ = ed.set_buffer_read_only(panel, true);
            ed.set_major_mode(panel, AGDA_GOALS_MODE)?;
            state_mut(ed).panel.buffer = Some(panel);
            panel
        }
    };
    state_mut(ed).panel.file = Some(file);
    draw(ed);
    // Beside the file's window, on its left; the information window is on its right.
    let selected = ed.selected_window();
    let base = if ed.window_buffer(selected) == Some(file) {
        Some(selected)
    } else {
        ed.buffer_windows(file)
            .into_iter()
            .find(|w| ed.window_workspace(*w) == Some(workspace))
    };
    let action = DisplayAction::new()
        .from(base.unwrap_or(selected))
        .side(Direction::Left)
        .cells(PANEL_COLUMNS);
    ed.display_buffer(panel, &action)?;
    // Ask Agda, if it runs, for the goals as they are now.
    if ed.agda_running() {
        state_mut(ed).panel.wanted = Some(file);
        poll(ed);
    }
    Ok(())
}

pub(crate) fn install(ed: &mut Ed) -> Result<(), WireError> {
    ed.define_major_mode(
        MajorMode::new(
            AGDA_GOALS_MODE,
            "The mode of agda-goals, the goals of an Agda file as Agda lists them.",
            here!(),
        )
        .parent(SPECIAL_MODE)
        .mode_name("AgdaGoals")
        .layer(AGDA_GOALS_LAYER),
    )?;
    ed.define_command(
        Command::new(
            "edom-agda-goals-panel",
            // It asks Agda for the goals.
            Effect::External,
            "Show the goals of this Agda file, with their types, in a panel beside it, kept \
             current as Agda works (asked of Agda as C-c C-? asks, when it is idle); hide the \
             panel if it shows. RET on a goal there goes to it.",
            here!(),
        )
        .run(|ed, inv| toggle(ed, inv.buffer)),
    );
    ed.define_command(
        Command::new(
            "edom-agda-goals-goto",
            Effect::Local,
            "In the goals panel, go to the goal on this line in the file; on a name, to its \
             definition; on a place Agda names, there.",
            here!(),
        )
        .keys(&[(AGDA_GOALS_LAYER, "RET"), (AGDA_GOALS_NORMAL_LAYER, "RET")])
        .run(|ed, inv| goto(ed, inv.buffer)),
    );
    ed.define_mode_line_segment(
        "agda-goals-file",
        SegmentPlace::Left,
        0,
        100,
        |ed, buffer| {
            if panel_buffer(ed) != Some(buffer) {
                return Vec::new();
            }
            let Some(panel) = state(ed).map(|s| &s.panel) else {
                return Vec::new();
            };
            let name = panel
                .file
                .and_then(|f| ed.buffer_file(f))
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let title = panel
                .file
                .and_then(|f| panel.listings.get(&f))
                .map(|l| l.title.clone())
                .unwrap_or_default();
            vec![
                SegmentText::new(format!("{name} {title}").trim().to_owned())
                    .face(info::AGDA_INFO_TITLE_FACE),
            ]
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: packages/agda#R88
    #[test]
    fn a_line_of_the_listing_names_its_goal() {
        assert_eq!(goal_on_line("?0 : ℕ"), Some(0));
        assert_eq!(goal_on_line("?12 : A → A"), Some(12));
        assert_eq!(goal_on_line("_23 : ℕ  [ at /proj/A.agda:3.5-6 ]"), None);
        assert_eq!(goal_on_line("———— Warnings ——"), None);
    }
}

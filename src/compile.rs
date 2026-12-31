//! Compiling (AGDA-0042): agda2-mode's `agda2-compile` (`C-c C-x C-c`) sends `Cmd_compile
//! BACKEND "FILE" ARGS` (ARGS the owner's `edom-agda-program-args`, as for a load) and `agda2-backend-cmd` (`C-c C-i`) `Cmd_backend_hole` in a goal or
//! `Cmd_backend_top` outside one, the backend being `edom-agda-backend` (agda2-mode's
//! `agda2-backend`) or asked for, as `agda2-read-backend` does. What Agda answers is shown
//! as any answer is; a port that refuses a backend says so there.

use edom_api::here;
use edom_api::{AfterPrompt, BufferId, Candidate, Command, Ed, Effect, Prompt, WireError};

use crate::{
    agda_error, agda_file, agda_go, agda_goal_range, agda_goal_text, busy, protocol, Agda,
};

/// The setting of the backend: agda2-mode's `agda2-backend`.
pub const AGDA_BACKEND_SETTING: &str = "edom-agda-backend";
/// The setting of the payload of `agda2-backend-cmd`: agda2-mode's
/// `agda2-backend-default-payload`.
pub const AGDA_PAYLOAD_SETTING: &str = "edom-agda-backend-default-payload";

/// The backends offered when one is asked for: agda2-mode's `agda2-backends`.
pub const AGDA_BACKENDS: &[&str] = &["GHC", "GHCNoMain", "JS", "LaTeX", "QuickLaTeX", "HTML"];

/// `name` as a backend Agda's command takes: agda2-mode's old names made the new
/// (`MAlonzo` is `GHC`), and only a word of letters, digits, `_` and `-`, which is sent
/// as it is (unquoted, as agda2-mode sends it), so nothing else gets into the command
/// line (R51).
pub(crate) fn backend_name(name: &str) -> Result<String, WireError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(agda_error("No backend chosen"));
    }
    let name = match name {
        "MAlonzo" => "GHC",
        "MAlonzoNoMain" => "GHCNoMain",
        other => other,
    };
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(agda_error(format!("Not a backend's name: {name}")));
    }
    Ok(name.to_owned())
}

/// A setting that is a string, unless nil or blank.
fn set(ed: &Ed, setting: &str) -> Option<String> {
    ed.setting::<String>(setting)
        .filter(|s| !s.trim().is_empty())
}

/// Run `then` with the backend: the setting's, else one read in the minibuffer (`Backend:
/// `, agda2-mode's prompt, offering [`AGDA_BACKENDS`]).
fn with_backend(
    ed: &mut Ed,
    then: impl Fn(&mut Ed, String) -> Result<(), WireError> + Send + Sync + 'static,
) -> Result<(), WireError> {
    if let Some(name) = set(ed, AGDA_BACKEND_SETTING) {
        return then(ed, backend_name(&name)?);
    }
    let candidates = AGDA_BACKENDS.iter().map(|b| Candidate::new(*b)).collect();
    ed.prompt(
        Prompt::call("Backend: ", move |ed, answer| {
            then(ed, backend_name(answer)?)?;
            Ok(AfterPrompt::Done)
        })
        .candidates(candidates)
        .keep_order(),
    )
}

/// `agda2-compile`: compile the file of `buffer` with the backend.
pub(crate) fn compile(ed: &mut Ed, buffer: BufferId) -> Result<(), WireError> {
    agda_file(ed, buffer)?;
    if ed.agda_busy() {
        return Err(busy());
    }
    with_backend(ed, move |ed, backend| {
        let file = agda_file(ed, buffer)?;
        // The owner's arguments, as agda2-mode's `(agda2-list-quote agda2-program-args)`.
        let command = format!(
            "Cmd_compile {backend} {} {}",
            protocol::quote(&file),
            crate::editing::list_quote(&crate::editing::program_args(ed))
        );
        agda_go(ed, buffer, true, true, &command)
    })
}

/// `agda2-backend-cmd`: the backend's interaction with a payload, at the goal at point
/// (with the goal's text and range) or at the top level.
pub(crate) fn backend_cmd(ed: &mut Ed, buffer: BufferId) -> Result<(), WireError> {
    agda_file(ed, buffer)?;
    if ed.agda_busy() {
        return Err(busy());
    }
    with_backend(ed, move |ed, backend| match set(ed, AGDA_PAYLOAD_SETTING) {
        Some(payload) => backend_send(ed, buffer, &backend, &payload),
        None => ed.prompt(Prompt::call("Payload: ", move |ed, payload| {
            backend_send(ed, buffer, &backend, payload)?;
            Ok(AfterPrompt::Done)
        })),
    })
}

fn backend_send(
    ed: &mut Ed,
    buffer: BufferId,
    backend: &str,
    payload: &str,
) -> Result<(), WireError> {
    let file = agda_file(ed, buffer)?;
    let point = ed.buf(buffer)?.point();
    let payload = protocol::quote(payload);
    match ed.agda_goal_at(buffer, point) {
        // agda2-goal-cmd with 'goal: the goal's text and range, not saved.
        Some(goal) => {
            let range = agda_goal_range(ed, buffer, goal);
            let command = format!(
                "Cmd_backend_hole {} {} {} {backend} {payload}",
                goal.id,
                protocol::range(&file, range),
                protocol::quote(&agda_goal_text(ed, buffer, goal)),
            );
            agda_go(ed, buffer, false, true, &command)
        }
        None => agda_go(
            ed,
            buffer,
            true,
            true,
            &format!("Cmd_backend_top {backend} {payload}"),
        ),
    }
}

pub(crate) fn install(ed: &mut Ed) {
    const A: &str = crate::AGDA_LAYER;
    ed.define_command(
        Command::new(
            "agda2-compile",
            Effect::External,
            "Save and compile the Agda file with a backend: edom-agda-backend (agda2-backend), \
             else one read in the minibuffer (GHC, GHCNoMain, JS, LaTeX, QuickLaTeX, HTML).",
            here!(),
        )
        .keys(&[(A, "C-c C-x C-c")])
        .run(|ed, inv| compile(ed, inv.buffer)),
    );
    ed.define_command(
        Command::new(
            "agda2-backend-cmd",
            Effect::External,
            "Run the interaction command of a backend (edom-agda-backend, else asked) with a \
             payload (edom-agda-backend-default-payload, else asked): on the goal at point, \
             with its text, or at the top level.",
            here!(),
        )
        .keys(&[(A, "C-c C-i")])
        .run(|ed, inv| backend_cmd(ed, inv.buffer)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: packages/agda#R82
    #[test]
    fn a_backend_is_one_word_and_agda2_modes_old_names_are_the_new() {
        assert_eq!(backend_name(" HTML ").unwrap(), "HTML");
        assert_eq!(backend_name("MAlonzo").unwrap(), "GHC");
        assert_eq!(backend_name("MAlonzoNoMain").unwrap(), "GHCNoMain");
        assert_eq!(backend_name("").unwrap_err().message, "No backend chosen");
        assert_eq!(
            backend_name("HTML) (Cmd_exit").unwrap_err().message,
            "Not a backend's name: HTML) (Cmd_exit"
        );
    }
}

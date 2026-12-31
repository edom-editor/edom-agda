//! What the package adds on top of agda2-mode's protocol, and where it hooks into the
//! session (AGDA-0040 on): the settings `edom-agda-highlight-level` (agda2-mode's
//! `agda2-highlight-level`), `edom-agda-backend` and `edom-agda-backend-default-payload`;
//! Agda's status in an Agda buffer's mode line (agda2-mode's `agda2-buffer-external-status`);
//! and the state of the progress reporter and the goals panel.

use std::collections::HashMap;

use edom_api::mode_line::{SegmentPlace, SegmentText};
use edom_api::package::{event, Feature, Manifest, SettingKind, SettingSpec};
use edom_api::{BufferId, Ed, Value, WireError};

use crate::protocol::Response;
use crate::{agda_ref, compile, info, menus, panel, progress, sections, Agda};

/// The setting of the highlighting level of the commands that highlight: agda2-mode's
/// `agda2-highlight-level`.
pub const AGDA_LEVEL_SETTING: &str = "edom-agda-highlight-level";
/// The values it takes, as agda2-mode's.
pub const AGDA_LEVELS: &[&str] = &["none", "non-interactive", "interactive"];

/// The setting of ragda's rich information (`--rich-messages`, R90): `auto` (the
/// default) when the program is ragda, `t` always, nil never.
pub const AGDA_RICH_SETTING: &str = "edom-agda-rich-messages";

/// What the setting takes: a boolean, or `auto`.
const RICH_KINDS: &[SettingKind] = &[SettingKind::Bool, SettingKind::Choice(&["auto"])];

/// Whether `program` (the setting `edom-agda-program-name`) is ragda, the owner's port of
/// Agda: its file name starts with `ragda` (`ragda`, `/opt/bin/ragda-dev`). Agda itself
/// refuses an argument it does not know, so only ragda is given `--rich-messages` unasked.
pub fn is_ragda(program: &str) -> bool {
    let name = program.rsplit('/').next().unwrap_or(program);
    name.starts_with("ragda")
}

/// Whether Agda, run as `program`, is started with `--rich-messages` (R90).
pub(crate) fn rich_messages(ed: &Ed, program: &str) -> bool {
    match ed.setting::<Value>(AGDA_RICH_SETTING) {
        Some(Value::Bool(on)) => on,
        Some(Value::Str(s)) if s == "auto" => is_ragda(program),
        Some(value) if value.is_nil() => false,
        _ => is_ragda(program),
    }
}

/// What the package keeps beyond the session (its own state type, so that the session's
/// stays as it was).
#[derive(Default)]
pub(crate) struct Features {
    /// Agda's status of each Agda buffer, as agda2-mode's `agda2-status-action` sets the
    /// buffer's `agda2-buffer-external-status`: the buffer of the command sent last.
    pub(crate) status: HashMap<BufferId, String>,
    pub(crate) progress: progress::Progress,
    pub(crate) panel: panel::Panel,
    /// The sections folded in the information buffer and the goals panel (R92).
    pub(crate) folds: sections::Folds,
}

pub(crate) fn state<'e>(ed: &'e Ed<'_>) -> Option<&'e Features> {
    ed.package_state::<Features>()
}

pub(crate) fn state_mut<'e>(ed: &'e mut Ed<'_>) -> &'e mut Features {
    ed.package_state_or_default::<Features>()
}

/// The settings the manifest lists besides the session's.
fn settings() -> Vec<SettingSpec> {
    vec![
        SettingSpec::new(
            "highlight-level",
            SettingKind::Choice(AGDA_LEVELS),
            Value::Str("non-interactive".to_owned()),
            "How much highlighting Agda sends with the commands that highlight, as agda2-mode's \
             agda2-highlight-level: none; non-interactive, the file's highlighting when a \
             command is done; interactive, also the expression being checked, while Agda \
             checks it.",
        ),
        SettingSpec::new(
            "rich-messages",
            SettingKind::Or(RICH_KINDS),
            Value::Str("auto".to_owned()),
            "Whether Agda is started with --rich-messages, ragda's richer information: every \
             name in goals, contexts and errors coloured by its kind, where the two sides of \
             a type mismatch differ, and sections (Goal, Context, Errors, ...) that TAB \
             folds. auto (the default): when the program's name starts with ragda; t: \
             always (Agda itself refuses the argument); nil: never. Read when Agda starts: \
             after a change, agda2-restart.",
        ),
        SettingSpec::new(
            "backend",
            SettingKind::Str,
            Value::nil(),
            "The backend agda2-compile and agda2-backend-cmd use (GHC, GHCNoMain, JS, LaTeX, \
             QuickLaTeX, HTML, or another Agda has), as agda2-mode's agda2-backend; nil asks \
             each time.",
        ),
        SettingSpec::new(
            "backend-default-payload",
            SettingKind::Str,
            Value::nil(),
            "The payload agda2-backend-cmd sends, as agda2-mode's \
             agda2-backend-default-payload; nil asks each time.",
        ),
    ]
}

/// Add the settings, and the names agda2-mode gives them, to the manifest.
pub(crate) fn manifest(m: &mut Manifest) {
    m.settings.extend(settings());
    let names = [
        ("agda2-backend", "edom-agda-backend"),
        (
            "agda2-backend-default-payload",
            "edom-agda-backend-default-payload",
        ),
    ];
    match m.provides.iter_mut().find(|f| f.name == "agda2-mode") {
        Some(feature) => feature.settings.extend(names),
        None => m.provides.push(Feature::new("agda2-mode").settings(&names)),
    }
    m.provides.push(
        Feature::new("agda2-highlight").settings(&[("agda2-highlight-level", AGDA_LEVEL_SETTING)]),
    );
}

/// The highlighting level of a command, sent with highlighting wanted or not (R6, R84).
pub(crate) fn level(ed: &Ed, highlight: bool) -> &'static str {
    if !highlight {
        return "None";
    }
    match ed.setting::<String>(AGDA_LEVEL_SETTING).as_deref() {
        Some("none") => "None",
        Some("interactive") => "Interactive",
        _ => "NonInteractive",
    }
}

pub(crate) fn install(ed: &mut Ed) -> Result<(), WireError> {
    ed.set_package_state(Features::default());
    info::install(ed)?;
    menus::install(ed);
    compile::install(ed);
    panel::install(ed)?;
    sections::install(ed);
    ed.add_hook::<event::KillBuffer>(|ed, buffer| {
        state_mut(ed).status.remove(&buffer);
        panel::forget(ed, buffer);
    })?;
    // agda2-mode's `mode-line-process`: `:STATUS` after the mode's name.
    ed.define_mode_line_segment("agda-status", SegmentPlace::Right, 0, 40, |ed, buffer| {
        if !ed.is_agda_buffer(buffer) {
            return Vec::new();
        }
        match state(ed).and_then(|s| s.status.get(&buffer)) {
            Some(status) if !status.is_empty() => vec![SegmentText::new(status.clone())],
            _ => Vec::new(),
        }
    });
    Ok(())
}

/// A response is about to be applied: keep Agda's status for the buffer's mode line, and
/// let the goals panel see it. True when the panel took it (its own refresh's answer),
/// which then goes nowhere else.
pub(crate) fn saw(ed: &mut Ed, response: &Response) -> bool {
    if let Response::Status(status) = response {
        // agda2-mode's `agda2-file-buffer`: the file of the command sent last.
        if let Some((buffer, _)) = agda_ref(ed).last {
            let status = status.join(",");
            let before = state_mut(ed).status.insert(buffer, status.clone());
            if before.is_some_and(|b| b != status) {
                // Types are shown otherwise now (implicit arguments).
                panel::touch(ed);
            }
        }
    }
    panel::saw(ed, response)
}

/// The command numbered `number`, about `buffer`, is done.
pub(crate) fn command_done(ed: &mut Ed, buffer: BufferId, number: u64) {
    progress::done(ed);
    panel::command_done(ed, buffer, number);
}

/// The session ended.
pub(crate) fn stopped(ed: &mut Ed) {
    progress::done(ed);
    panel::stopped(ed);
}

/// On each poll: a cancelled progress reporter aborts Agda; a refresh of the goals panel
/// is sent when Agda is idle. True when something was done.
pub(crate) fn poll(ed: &mut Ed) -> bool {
    let cancelled = progress::poll(ed);
    panel::poll(ed) || cancelled
}

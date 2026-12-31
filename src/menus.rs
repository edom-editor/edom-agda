//! agda2-mode's menus (AGDA-0041): the goal menu `agda2-popup-menu-3` pops up on
//! `down-mouse-3` in a goal, of the commands `agda2-command-table` marks `local`, and the
//! menu bar's `Agda` menu of those it marks `global`, each with the table's description.
//! edom has transient menus and neither a menu bar nor a mouse menu, so both are
//! transients: `agda2-popup-menu-3` opens the goal menu for the goal at point, and
//! `agda2-menu` the main one. A transient needs keys; each entry's is agda2-mode's key for
//! the command without `C-c` and without `C-` (`C-c C-x C-c` is `x c`).

use edom_api::here;
use edom_api::transient::{Group, Menu};
use edom_api::{BufferId, Command, Ed, Effect, WireError};

use crate::{agda_error, Agda};

/// The goal menu's transient.
pub const AGDA_GOAL_MENU: &str = "agda2-goal-menu";
/// The main menu's, and its command.
pub const AGDA_MENU: &str = "agda2-menu";

/// agda2-mode's `agda2-command-table` entries marked `local`, in its order: the key in the
/// menu, the description and the command.
pub const GOAL_ENTRIES: &[(&str, &str, &str)] = &[
    ("s", "Solve constraints", "agda2-solve-maybe-all"),
    ("SPC", "Give", "agda2-give"),
    ("m", "Elaborate and Give", "agda2-elaborate-give"),
    ("r", "Refine", "agda2-refine"),
    ("a", "Auto", "agda2-mimer-maybe-all"),
    ("c", "Case", "agda2-make-case"),
    ("t", "Goal type", "agda2-goal-type"),
    ("e", "Context (environment)", "agda2-show-context"),
    ("h", "Helper function type", "agda2-helper-function-type"),
    (
        "d",
        "Infer (deduce) type",
        "agda2-infer-type-maybe-toplevel",
    ),
    (
        "w",
        "Explain why a particular name is in scope",
        "agda2-why-in-scope-maybe-toplevel",
    ),
    (",", "Goal type and context", "agda2-goal-and-context"),
    (
        ".",
        "Goal type, context and inferred type",
        "agda2-goal-and-context-and-inferred",
    ),
    (
        ";",
        "Goal type, context and checked type",
        "agda2-goal-and-context-and-checked",
    ),
    ("z", "Search About", "agda2-search-about-toplevel"),
    (
        "o",
        "Module contents",
        "agda2-module-contents-maybe-toplevel",
    ),
    (
        "n",
        "Evaluate term to normal form",
        "agda2-compute-normalised-maybe-toplevel",
    ),
];

/// agda2-mode's entries marked `global`, in its order.
pub const MAIN_ENTRIES: &[(&str, &str, &str)] = &[
    ("l", "Load", "agda2-load"),
    ("x c", "Compile", "agda2-compile"),
    ("i", "Run backend interaction", "agda2-backend-cmd"),
    ("x q", "Quit", "agda2-quit"),
    ("x r", "Kill and restart Agda", "agda2-restart"),
    ("x a", "Abort a command", "agda2-abort"),
    (
        "x d",
        "Remove goals and highlighting (\"deactivate\")",
        "agda2-remove-annotations",
    ),
    (
        "x h",
        "Toggle display of hidden arguments",
        "agda2-display-implicit-arguments",
    ),
    (
        "x i",
        "Toggle display of irrelevant arguments",
        "agda2-display-irrelevant-arguments",
    ),
    ("=", "Show constraints", "agda2-show-constraints"),
    ("s", "Solve constraints", "agda2-solve-maybe-all"),
    ("?", "Show goals", "agda2-show-goals"),
    ("f", "Next goal", "agda2-next-goal"),
    ("b", "Previous goal", "agda2-previous-goal"),
    ("a", "Auto", "agda2-mimer-maybe-all"),
    (
        "d",
        "Infer (deduce) type",
        "agda2-infer-type-maybe-toplevel",
    ),
    (
        "w",
        "Explain why a particular name is in scope",
        "agda2-why-in-scope-maybe-toplevel",
    ),
    ("z", "Search About", "agda2-search-about-toplevel"),
    (
        "o",
        "Module contents",
        "agda2-module-contents-maybe-toplevel",
    ),
    (
        "n",
        "Evaluate term to normal form",
        "agda2-compute-normalised-maybe-toplevel",
    ),
    (
        "u",
        "Information about the character at point",
        "describe-char",
    ),
    (
        "x M-;",
        "Comment/uncomment the rest of the buffer",
        "agda2-comment-dwim-rest-of-buffer",
    ),
    ("v", "Version", "agda2-display-program-version"),
    (
        "x s",
        "Switch to another version of Agda",
        "agda2-set-program-version",
    ),
];

/// The menu `name` titled `title` of those of `entries` whose command is defined now (one
/// of a package this one is built without is left out), made known again each time it
/// opens.
fn open(
    ed: &mut Ed,
    name: &str,
    title: &str,
    entries: &[(&str, &str, &str)],
    buffer: BufferId,
) -> Result<(), WireError> {
    let defined: Vec<(&str, &str, &str)> = entries
        .iter()
        .copied()
        .filter(|(_, _, command)| ed.command(command).is_some())
        .collect();
    ed.register_transient(Menu::new(name).group(Group::new(title, &defined)));
    ed.transient_open(name, buffer, None)
}

pub(crate) fn install(ed: &mut Ed) {
    ed.define_command(
        Command::new(
            "agda2-popup-menu-3",
            Effect::Local,
            "Open the menu of the commands for the goal at point (agda2-mode's goal menu, which \
             it pops up on mouse-3 in a goal).",
            here!(),
        )
        .run(|ed, inv| {
            let point = ed.buf(inv.buffer)?.point();
            if !ed.is_agda_buffer(inv.buffer) || ed.agda_goal_at(inv.buffer, point).is_none() {
                return Err(agda_error("This command needs point in a goal"));
            }
            open(ed, AGDA_GOAL_MENU, "Agda goal", GOAL_ENTRIES, inv.buffer)
        }),
    );
    ed.define_command(
        Command::new(
            AGDA_MENU,
            Effect::Local,
            "Open the menu of Agda's commands (agda2-mode's Agda menu of the menu bar).",
            here!(),
        )
        .run(|ed, inv| {
            if !ed.is_agda_buffer(inv.buffer) {
                return Err(agda_error("This buffer does not visit an Agda file"));
            }
            open(ed, AGDA_MENU, "Agda", MAIN_ENTRIES, inv.buffer)
        }),
    );
}

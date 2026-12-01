//! The information window stays with the Agda file while the owner is in another
//! workspace (spec/packages/agda R20, R26, R58; the owner's report of 2026-11-23: "I
//! loaded (C-c C-l) or ran a goal command in workspace A, switched to workspace B
//! (Cmd+h/l) before Agda finished, and the info window appeared in B").
//!
//! Each test opens `Tiny.agda` in workspace A, makes a workspace B to its right with two
//! windows of its own, runs a command in A, steps to B with `workspace-right` (the
//! owner's `s-l`) before any reply is applied, and only then lets the replies in. B's
//! windows must be as they were, none of them showing `*Agda information*`, and A must
//! show it beside the file. Agda is a fake that answers as Agda 2.9 does (its prompt
//! printed when it starts and after every command's replies, as `agda --interaction-json`
//! printed them when run by hand), and, where it is installed, the real Agda.

use edom_api::host::Host;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use edom_agda::{Agda, AGDA_INFO_BUFFER};
use edom_core::{
    BufferId, Direction, Editor, FakePipeReply, FakePiped, KeyOutcome, KeySeq, MemFs, MemProcesses,
    NodeId, ProcessRunner, RealFs, RealProcesses, WindowId,
};
use edom_test_support::type_str;

const TINY: &str = "module Tiny where

data ℕ : Set where
  zero : ℕ
  suc  : ℕ → ℕ

_+_ : ℕ → ℕ → ℕ
m + n = {! !}

postulate P : Set

id : {A : Set} → A → A
id x = ?

three : ℕ
three = ?
";

const SESSION: &str = include_str!("fixtures/agda-session.jsonl");

/// The replies to each command of the recorded session, each with Agda's prompt after it.
fn replies() -> Vec<String> {
    SESSION
        .split("JSON> ")
        .skip(1)
        .filter(|block| !block.is_empty())
        .map(|block| format!("{block}JSON> "))
        .collect()
}

pub(crate) fn says(text: &str) -> FakePipeReply {
    FakePipeReply {
        stdout: text.as_bytes().to_vec(),
        ..FakePipeReply::default()
    }
}

/// What the fake Agda does with each command line it is sent.
pub(crate) type Script = Arc<dyn Fn(&str) -> FakePipeReply + Send + Sync>;

/// An Agda that replays the recorded session, one reply per command, in order.
fn recorded() -> Script {
    let replies = std::sync::Mutex::new(replies().into_iter());
    Arc::new(move |_: &str| {
        let next = replies.lock().unwrap().next().unwrap_or_default();
        says(&next)
    })
}

pub(crate) fn keys(ed: &mut Editor, seq: &str) -> KeyOutcome {
    let seq: KeySeq = seq.parse().unwrap();
    let mut last = KeyOutcome::Pending;
    for chord in seq.chords() {
        last = ed.handle_key(*chord);
    }
    last
}

pub(crate) fn wait_until(ed: &mut Editor, what: &str, secs: u64, done: impl Fn(&Editor) -> bool) {
    let started = Instant::now();
    loop {
        ed.poll_background();
        if done(ed) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(secs),
            "timed out waiting for {what}; message {:?}",
            ed.message()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub(crate) fn idle(ed: &Editor) -> bool {
    !ed.view().agda_busy()
}

fn agda_editor() -> Editor {
    let mut ed = Editor::new();
    ed.register_package(edom_api::host::native(edom_lsp::package()));
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda")
        .expect("the agda package enables");
    ed
}

/// `/proj/Tiny.agda` open in a trusted directory, Agda answering as `script` says.
pub(crate) fn fake(script: Script) -> (Editor, BufferId) {
    let mut ed = agda_editor();
    let fs = Arc::new(MemFs::new());
    fs.add_file("/proj/Tiny.agda", TINY);
    ed.set_file_system(fs);
    let processes = Arc::new(MemProcesses::new());
    processes.piped_program("agda", move |_| {
        let script = script.clone();
        let mut piped = FakePiped::new(move |input| script(&String::from_utf8_lossy(input)));
        // Agda prints its prompt when it starts, before any command.
        piped.start = b"JSON> ".to_vec();
        piped
    });
    ed.set_process_runner(processes);
    ed.trust_directory(Path::new("/proj"), false).unwrap();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    (ed, buffer)
}

/// The two workspaces: A, which shows the Agda file, and B to its right, with two
/// windows of its own.
pub(crate) struct Places {
    pub(crate) a: NodeId,
    pub(crate) b: NodeId,
    /// B's windows and what each shows, before anything was sent to Agda.
    pub(crate) b_layout: Vec<(WindowId, Option<BufferId>)>,
}

pub(crate) fn layout(ed: &Editor, workspace: NodeId) -> Vec<(WindowId, Option<BufferId>)> {
    ed.workspace_windows(workspace)
        .into_iter()
        .map(|w| (w, ed.window_buffer(w)))
        .collect()
}

/// Make B (two windows) to the right of A and come back to A.
pub(crate) fn places(ed: &mut Editor) -> Places {
    let a = ed.current_workspace();
    assert!(matches!(
        ed.run_command_with_args("workspace-new", None, vec![]),
        KeyOutcome::Ran { .. }
    ));
    let b = ed.current_workspace();
    assert_ne!(a, b);
    ed.split_window(ed.selected_window(), Direction::Down, None)
        .unwrap();
    let b_layout = layout(ed, b);
    assert_eq!(b_layout.len(), 2);
    to(ed, "workspace-left", a);
    Places { a, b, b_layout }
}

/// Step to the workspace on one side with the owner's command, and check it is `want`.
pub(crate) fn to(ed: &mut Editor, command: &str, want: NodeId) {
    assert!(matches!(
        ed.run_command_with_args(command, None, vec![]),
        KeyOutcome::Ran { .. }
    ));
    assert_eq!(ed.current_workspace(), want, "{command}");
}

pub(crate) fn info_buffers(ed: &Editor) -> Vec<BufferId> {
    ed.buffers()
        .into_iter()
        .filter(|b| ed.buffer_name(*b) == Some(AGDA_INFO_BUFFER))
        .collect()
}

/// B is as it was and shows no information; A has the one information buffer, beside the
/// file.
fn information_stayed_in_a(ed: &Editor, places: &Places, file: BufferId, after: &str) {
    assert_eq!(ed.current_workspace(), places.b, "{after}: still in B");
    assert_eq!(
        layout(ed, places.b),
        places.b_layout,
        "{after}: B's windows are as they were"
    );
    let infos = info_buffers(ed);
    assert_eq!(infos.len(), 1, "{after}: one information buffer");
    let info = infos[0];
    assert_eq!(
        ed.buffer_workspace(info),
        Some(places.a),
        "{after}: the information buffer is A's"
    );
    let shown_in: Vec<_> = ed
        .buffer_windows(info)
        .into_iter()
        .map(|w| ed.window_workspace(w))
        .collect();
    assert_eq!(shown_in, [Some(places.a)], "{after}: shown in A only");
    assert!(
        ed.workspace_windows(places.a)
            .into_iter()
            .any(|w| ed.window_buffer(w) == Some(file)),
        "{after}: A still shows the file"
    );
}

/// Load, goal and context, case split (and the load after it), and give, each run in A
/// and answered while the owner is in B, with the replies of the recorded session.
// spec: packages/agda#R20, packages/agda#R26, packages/agda#R58
#[test]
fn information_stays_in_the_files_workspace_while_the_owner_is_in_another() {
    let (mut ed, file) = fake(recorded());
    let places = places(&mut ed);

    keys(&mut ed, "C-c C-l");
    to(&mut ed, "workspace-right", places.b);
    wait_until(&mut ed, "the load", 10, |ed| {
        idle(ed) && ed.view().agda_goals(file).len() == 3
    });
    information_stayed_in_a(&ed, &places, file, "C-c C-l");

    to(&mut ed, "workspace-left", places.a);
    let goals = ed.api().agda_goals(file);
    ed.set_point(file, goals[0].start + 2).unwrap();
    keys(&mut ed, "C-c C-,");
    to(&mut ed, "workspace-right", places.b);
    wait_until(&mut ed, "the goal and context", 10, |ed| {
        idle(ed) && ed.view().agda_info_title() == "*Goal type etc.*"
    });
    information_stayed_in_a(&ed, &places, file, "C-c C-,");

    // The case split, and the load the front end sends after it from the queue, while
    // the owner is in B.
    to(&mut ed, "workspace-left", places.a);
    ed.set_point(file, goals[0].start + 3).unwrap();
    type_str(&mut ed, "m");
    keys(&mut ed, "C-c C-c");
    to(&mut ed, "workspace-right", places.b);
    wait_until(&mut ed, "the case split and the load after it", 10, |ed| {
        idle(ed) && ed.view().agda_goals(file).len() == 4
    });
    information_stayed_in_a(&ed, &places, file, "C-c C-c");

    to(&mut ed, "workspace-left", places.a);
    let goals = ed.api().agda_goals(file);
    ed.set_point(file, goals[2].start + 2).unwrap();
    type_str(&mut ed, "x");
    keys(&mut ed, "C-c C-SPC");
    to(&mut ed, "workspace-right", places.b);
    wait_until(&mut ed, "the give", 10, |ed| {
        idle(ed) && ed.view().agda_goals(file).len() == 3
    });
    information_stayed_in_a(&ed, &places, file, "C-c C-SPC");
}

/// What Agda says when no command of the front end's is running (here the load's goals,
/// printed after its prompt) goes to the workspace of the last command's file, never to
/// the one on screen.
// spec: packages/agda#R58
#[test]
fn information_after_the_prompt_goes_to_the_last_commands_workspace() {
    let late: Script = Arc::new(|input: &str| {
        if !input.contains("Cmd_load") {
            return FakePipeReply::default();
        }
        let load = replies().swap_remove(0);
        let lines: Vec<&str> = load.trim_end_matches("JSON> ").lines().collect();
        let (goals, rest): (Vec<&str>, Vec<&str>) = lines
            .into_iter()
            .partition(|line| line.contains("\"AllGoalsWarnings\""));
        assert_eq!(goals.len(), 1);
        says(&format!("{}\nJSON> {}\n", rest.join("\n"), goals[0]))
    });
    let (mut ed, file) = fake(late);
    let places = places(&mut ed);
    keys(&mut ed, "C-c C-l");
    to(&mut ed, "workspace-right", places.b);
    wait_until(&mut ed, "the goals", 10, |ed| {
        idle(ed) && ed.view().agda_info_title() == "*All Goals*"
    });
    information_stayed_in_a(&ed, &places, file, "a late reply");
}

/// A command the front end queues (here the gives of `C-c C-s`, sent one after another
/// from the queue while the owner is in B) is about the workspace of the command that
/// queued it.
// spec: packages/agda#R58
#[test]
fn a_queued_command_answers_in_the_files_workspace() {
    let script: Script = Arc::new(|input: &str| {
        if input.contains("Cmd_load") {
            says(&replies().swap_remove(0))
        } else if input.contains("Cmd_solveAll") {
            says(concat!(
                r#"{"kind":"SolveAll","solutions":[{"interactionPoint":2,"#,
                r#""expression":"zero"}]}"#,
                "\nJSON> "
            ))
        } else if input.contains("Cmd_give") {
            says(concat!(
                r#"{"giveResult":{"paren":false},"interactionPoint":{"id":2,"range":[]},"kind":"GiveAction"}"#,
                "\n",
                r#"{"kind":"Status","status":{"checked":false,"showImplicitArguments":false,"showIrrelevantArguments":false}}"#,
                "\n",
                r#"{"info":{"errors":[],"invisibleGoals":[],"kind":"AllGoalsWarnings","visibleGoals":[],"warnings":[]},"kind":"DisplayInfo"}"#,
                "\nJSON> "
            ))
        } else {
            FakePipeReply::default()
        }
    });
    let (mut ed, file) = fake(script);
    let places = places(&mut ed);
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "the load", 10, |ed| {
        idle(ed) && ed.view().agda_goals(file).len() == 3
    });
    ed.set_point(file, 0).unwrap();
    keys(&mut ed, "C-c C-s");
    to(&mut ed, "workspace-right", places.b);
    wait_until(&mut ed, "the solve and the give after it", 10, |ed| {
        idle(ed) && ed.buffer(file).unwrap().text().contains("three = zero\n")
    });
    information_stayed_in_a(&ed, &places, file, "C-c C-s");
}

/// Agda ending with an error during a load, while the owner is in B: its error goes to
/// A, B is left alone, and the end is said.
// spec: packages/agda#R58
#[test]
fn agda_ending_with_an_error_while_the_owner_is_elsewhere_leaves_that_workspace_alone() {
    let dies: Script = Arc::new(|input: &str| {
        if !input.contains("Cmd_load") {
            return FakePipeReply::default();
        }
        FakePipeReply {
            stdout: concat!(
                r#"{"kind":"Status","status":{"checked":false,"showImplicitArguments":false,"showIrrelevantArguments":false}}"#,
                "\n",
                r#"{"kind":"ClearRunningInfo"}"#,
                "\n",
                r#"{"debugLevel":1,"kind":"RunningInfo","message":"Checking Tiny (/proj/Tiny.agda)."}"#,
                "\n",
                r#"{"info":{"error":{"message":"/proj/Tiny.agda:1.1-7: error: [InternalError]"},"kind":"Error","warnings":[]},"kind":"DisplayInfo"}"#,
                "\n"
            )
            .as_bytes()
            .to_vec(),
            stderr: b"agda: An internal error has occurred.\n".to_vec(),
            exit: Some(1),
        }
    });
    let (mut ed, file) = fake(dies);
    let places = places(&mut ed);
    keys(&mut ed, "C-c C-l");
    to(&mut ed, "workspace-right", places.b);
    wait_until(&mut ed, "Agda's end", 10, |ed| {
        !ed.view().agda_running() && ed.message().is_some_and(|m| m.contains("Agda ended"))
    });
    assert_eq!(ed.view().agda_info_title(), "*Error*");
    information_stayed_in_a(&ed, &places, file, "Agda's end");
}

fn have_agda() -> bool {
    RealProcesses
        .spawn(&edom_core::ProcessCommand::new("agda").arg("--version"))
        .is_ok()
}

/// The owner's report with the real Agda: a load (Agda started by it), goal and
/// context, goal type, a case split and its load, and solving with `C-c C-a`, each run
/// in A and answered while the owner is in B.
// spec: packages/agda#R20, packages/agda#R58
#[test]
fn information_stays_in_the_files_workspace_with_the_real_agda() {
    if !have_agda() {
        edom_test_support::skip("agda", "agda is not on PATH");
        return;
    }
    let dir = std::env::temp_dir().join(format!("edom-agda-workspaces-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Tiny.agda"), TINY).unwrap();
    let mut ed = agda_editor();
    ed.set_file_system(Arc::new(RealFs));
    ed.set_process_runner(Arc::new(RealProcesses));
    ed.trust_directory(&dir, false).unwrap();
    let file = ed.open_file(dir.join("Tiny.agda")).unwrap();
    let places = places(&mut ed);

    keys(&mut ed, "C-c C-l");
    to(&mut ed, "workspace-right", places.b);
    wait_until(&mut ed, "Agda's load", 180, |ed| {
        idle(ed) && ed.view().agda_goals(file).len() == 3
    });
    information_stayed_in_a(&ed, &places, file, "C-c C-l");

    for (key, title) in [
        ("C-c C-,", "*Goal type etc.*"),
        ("C-c C-t", "*Current Goal*"),
    ] {
        to(&mut ed, "workspace-left", places.a);
        let goal = ed.api().agda_goals(file)[0];
        ed.set_point(file, goal.start + 2).unwrap();
        keys(&mut ed, key);
        to(&mut ed, "workspace-right", places.b);
        wait_until(&mut ed, key, 60, |ed| {
            idle(ed) && ed.view().agda_info_title() == title
        });
        information_stayed_in_a(&ed, &places, file, key);
    }

    to(&mut ed, "workspace-left", places.a);
    let goal = ed.api().agda_goals(file)[0];
    ed.set_point(file, goal.start + 3).unwrap();
    type_str(&mut ed, "m");
    keys(&mut ed, "C-c C-c");
    to(&mut ed, "workspace-right", places.b);
    wait_until(&mut ed, "the case split and the load after it", 180, |ed| {
        idle(ed) && ed.view().agda_goals(file).len() == 4
    });
    information_stayed_in_a(&ed, &places, file, "C-c C-c");

    to(&mut ed, "workspace-left", places.a);
    ed.set_point(file, 0).unwrap();
    keys(&mut ed, "C-c C-a");
    to(&mut ed, "workspace-right", places.b);
    wait_until(&mut ed, "C-c C-a", 60, |ed| {
        idle(ed) && ed.view().agda_goals(file).len() < 4
    });
    information_stayed_in_a(&ed, &places, file, "C-c C-a");

    ed.api().agda_quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The file shown in B as well, as a guest of a frame made from A (the owner's `alt-c`):
/// a load run in A answers in A, beside the window that ran it, whether the owner then
/// goes to B's frame or, with that frame closed, steps to B with `workspace-right`. B's
/// window of the file is never split (R20 used to prefer it, being on screen).
// spec: packages/agda#R20, packages/agda#R58
#[test]
fn a_frame_showing_the_file_elsewhere_does_not_take_the_information() {
    for close_the_frame in [false, true] {
        let (mut ed, file) = fake(recorded());
        let a = ed.current_workspace();
        let first = ed.focused_frame();
        let second = ed.make_frame().unwrap();
        let b = ed.current_workspace();
        assert_ne!(a, b);
        assert_eq!(
            ed.window_buffer(ed.selected_window()),
            Some(file),
            "B shows the file as a guest"
        );
        let b_layout = layout(&ed, b);
        let places = Places { a, b, b_layout };
        let ran_in = if close_the_frame {
            // The frame goes; B stays in the row, its window still on the file.
            ed.delete_frame(second).unwrap();
            assert_eq!(ed.current_workspace(), a);
            ed.selected_window()
        } else {
            ed.focus_frame(first).unwrap();
            assert_eq!(ed.current_workspace(), a);
            ed.selected_window()
        };
        assert_eq!(ed.window_buffer(ran_in), Some(file));

        keys(&mut ed, "C-c C-l");
        if close_the_frame {
            to(&mut ed, "workspace-right", b);
        } else {
            ed.focus_frame(second).unwrap();
            assert_eq!(ed.current_workspace(), b);
        }
        wait_until(&mut ed, "the load", 10, |ed| {
            idle(ed) && ed.view().agda_goals(file).len() == 3
        });
        let after = format!("C-c C-l, frame closed: {close_the_frame}");
        information_stayed_in_a(&ed, &places, file, &after);
        assert!(
            ed.workspace_windows(a).contains(&ran_in),
            "{after}: the window that ran it is still there"
        );

        // A goal command run in A, answered while the owner is in B.
        if close_the_frame {
            to(&mut ed, "workspace-left", a);
        } else {
            ed.focus_frame(first).unwrap();
        }
        let goal = ed.api().agda_goals(file)[0];
        ed.set_point(file, goal.start + 2).unwrap();
        keys(&mut ed, "C-c C-,");
        if close_the_frame {
            to(&mut ed, "workspace-right", b);
        } else {
            ed.focus_frame(second).unwrap();
        }
        wait_until(&mut ed, "the goal and context", 10, |ed| {
            idle(ed) && ed.view().agda_info_title() == "*Goal type etc.*"
        });
        information_stayed_in_a(&ed, &places, file, "C-c C-,");
    }
}

/// A load run from B's window of the file (a guest of B's frame) answers in B, beside
/// that window, even when the owner has gone back to A's frame: the information belongs
/// with the workspace the command was run in, not the file's.
// spec: packages/agda#R20, packages/agda#R58
#[test]
fn a_command_run_from_a_guest_window_answers_beside_it() {
    let (mut ed, file) = fake(recorded());
    let a = ed.current_workspace();
    let first = ed.focused_frame();
    ed.make_frame().unwrap();
    let b = ed.current_workspace();
    let guest = ed.selected_window();
    assert_eq!(ed.window_buffer(guest), Some(file));
    assert_eq!(ed.buffer_workspace(file), Some(a), "the file stays A's");
    keys(&mut ed, "C-c C-l");
    ed.focus_frame(first).unwrap();
    let a_layout = layout(&ed, a);
    wait_until(&mut ed, "the load", 10, |ed| {
        idle(ed) && ed.view().agda_goals(file).len() == 3
    });
    assert_eq!(ed.current_workspace(), a);
    assert_eq!(layout(&ed, a), a_layout, "A's windows are as they were");
    let infos = info_buffers(&ed);
    assert_eq!(infos.len(), 1);
    assert_eq!(ed.buffer_workspace(infos[0]), Some(b));
    let shown_in: Vec<_> = ed
        .buffer_windows(infos[0])
        .into_iter()
        .map(|w| ed.window_workspace(w))
        .collect();
    assert_eq!(shown_in, [Some(b)], "beside the guest window, in B");
    assert!(ed.workspace_windows(b).contains(&guest));
}

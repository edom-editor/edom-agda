//! The Agda session settled (spec/packages/agda R40 to R48): what ends it, what a restart
//! keeps, and replies about goals the owner has since edited. The first Agda started
//! answers as each test scripts it; every later one replays the recorded session
//! (`fixtures/agda-session.jsonl`), whose first reply is a load's.

use edom_api::host::Host;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use edom_agda::{Agda, AGDA_HIGHLIGHT_OWNER};
use edom_core::{
    BufferId, Editor, Effect, FakePipeReply, FakePiped, MemFs, MemProcesses, TxnSource,
};
use edom_test_support::{char_at, keys, wait_until};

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

/// The recorded session's reply to its load.
fn load_reply() -> FakePipeReply {
    FakePipeReply {
        stdout: replies().swap_remove(0).into_bytes(),
        ..FakePipeReply::default()
    }
}

fn says(text: &str) -> FakePipeReply {
    FakePipeReply {
        stdout: text.as_bytes().to_vec(),
        ..FakePipeReply::default()
    }
}

/// What the first Agda does with each command line it is sent.
type Script = Arc<dyn Fn(&str) -> FakePipeReply + Send + Sync>;

struct Fixture {
    ed: Editor,
    buffer: BufferId,
    /// How many Agdas were started.
    starts: Arc<AtomicUsize>,
}

/// `/proj/Tiny.agda` open in a trusted directory; the first Agda answers as `first`
/// says, every later one replays the recorded session.
fn fixture(first: Script) -> Fixture {
    let mut ed = Editor::new();
    ed.register_package(edom_api::host::native(edom_lsp::package()));
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda")
        .expect("the agda package enables");
    let fs = Arc::new(MemFs::new());
    fs.add_file("/proj/Tiny.agda", TINY);
    ed.set_file_system(fs);
    let processes = Arc::new(MemProcesses::new());
    let starts = Arc::new(AtomicUsize::new(0));
    let started = starts.clone();
    processes.piped_program("agda", move |_| {
        let mut piped = if started.fetch_add(1, Ordering::SeqCst) == 0 {
            let first = first.clone();
            FakePiped::new(move |input| first(&String::from_utf8_lossy(input)))
        } else {
            let mut replies = replies().into_iter();
            FakePiped::new(move |_| FakePipeReply {
                stdout: replies.next().unwrap_or_default().into_bytes(),
                ..FakePipeReply::default()
            })
        };
        piped.start = b"JSON> ".to_vec();
        piped
    });
    ed.set_process_runner(processes);
    ed.trust_directory(Path::new("/proj"), false).unwrap();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    Fixture { ed, buffer, starts }
}

/// An Agda that never answers.
fn silent() -> Script {
    Arc::new(|_: &str| FakePipeReply::default())
}

/// `C-u M-.` on the `ℕ` of `zero : ℕ` (a load first), then `then`, then a load from the
/// start of the text in a new Agda: the jump `C-u M-.` waited for is not made.
fn pending_goto_is_dropped_by(first: Script, then: impl FnOnce(&mut Editor)) {
    let Fixture { mut ed, buffer, .. } = fixture(first);
    let text = ed.buffer(buffer).unwrap().text();
    ed.set_point(buffer, char_at(&text, "zero : ℕ", 0, 7))
        .unwrap();
    keys(&mut ed, "C-u M-.");
    assert_eq!(
        ed.message(),
        Some("Loading the file to find the definition…")
    );
    then(&mut ed);
    ed.set_point(buffer, 0).unwrap();
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "the later load", |ed| {
        !ed.view().agda_busy() && ed.view().agda_goals(buffer).len() == 3
    });
    assert_eq!(
        ed.buffer(buffer).unwrap().point(),
        0,
        "no jump for the dropped C-u M-."
    );
}

// spec: packages/agda#R40
#[test]
fn quitting_drops_a_pending_goto() {
    pending_goto_is_dropped_by(silent(), |ed| {
        keys(ed, "C-c C-x C-q");
        assert!(!ed.view().agda_running());
    });
}

// spec: packages/agda#R40
#[test]
fn restarting_drops_a_pending_goto() {
    pending_goto_is_dropped_by(silent(), |ed| {
        keys(ed, "C-c C-x C-r");
        assert!(!ed.view().agda_running());
    });
}

// spec: packages/agda#R40
#[test]
fn the_end_of_agda_drops_a_pending_goto() {
    // It exits with status 1 when sent the load.
    let first: Script = Arc::new(|_: &str| FakePipeReply {
        exit: Some(1),
        ..FakePipeReply::default()
    });
    pending_goto_is_dropped_by(first, |ed| {
        wait_until(ed, "the end of Agda", |ed| !ed.view().agda_running());
        assert_eq!(ed.message(), Some("Agda ended with status 1"));
    });
}

// spec: packages/agda#R40
#[test]
fn an_abort_drops_a_pending_goto() {
    // The first load is never answered; the abort is; a later load is.
    let loads = Arc::new(AtomicUsize::new(0));
    let first: Script = Arc::new(move |input: &str| {
        if input.contains("Cmd_abort") {
            says("{\"kind\":\"DoneAborting\"}\nJSON> ")
        } else if input.contains("Cmd_load") && loads.fetch_add(1, Ordering::SeqCst) > 0 {
            load_reply()
        } else {
            FakePipeReply::default()
        }
    });
    pending_goto_is_dropped_by(first, |ed| {
        keys(ed, "C-c C-x C-a");
        wait_until(ed, "the abort", |ed| !ed.view().agda_busy());
        // Not a failed jump after it: the jump is not tried.
        assert_eq!(ed.message(), Some("Aborted"));
    });
}

/// `agda2-restart` stops Agda, keeps goals and highlighting, and the next command starts
/// Agda again.
// spec: packages/agda#R48, packages/agda#R10
#[test]
fn a_restart_stops_agda_keeps_the_goals_and_the_next_command_starts_it() {
    let replies = Mutex::new(replies().into_iter());
    let first: Script = Arc::new(move |_: &str| FakePipeReply {
        stdout: replies
            .lock()
            .unwrap()
            .next()
            .unwrap_or_default()
            .into_bytes(),
        ..FakePipeReply::default()
    });
    let Fixture {
        mut ed,
        buffer,
        starts,
    } = fixture(first);
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "the load", |ed| {
        !ed.view().agda_busy() && ed.view().agda_goals(buffer).len() == 3
    });
    let highlighted = |ed: &Editor| {
        ed.ranges(buffer)
            .iter()
            .filter(|r| &*r.owner == AGDA_HIGHLIGHT_OWNER)
            .count()
    };
    let before = highlighted(&ed);
    assert!(before > 0);

    keys(&mut ed, "C-c C-x C-r");
    assert_eq!(
        ed.message(),
        Some("Agda will be started again by the next command")
    );
    assert!(!ed.view().agda_running());
    assert_eq!(ed.view().agda_goals(buffer).len(), 3);
    assert_eq!(highlighted(&ed), before);
    assert_eq!(starts.load(Ordering::SeqCst), 1);

    keys(&mut ed, "C-c C-l");
    assert!(ed.view().agda_running());
    assert_eq!(starts.load(Ordering::SeqCst), 2);
    wait_until(&mut ed, "the load in the new Agda", |ed| {
        !ed.view().agda_busy()
    });
}

/// A reply about a goal whose `{! !}` the owner has broken meanwhile is dropped: here a
/// `SolveAll` for goal 0 after its closing `}` was deleted.
// spec: packages/agda#R44
#[test]
fn a_reply_about_a_goal_no_longer_intact_is_dropped() {
    let first: Script = Arc::new(|input: &str| {
        if input.contains("Cmd_load") {
            load_reply()
        } else if input.contains("Cmd_solveAll") {
            says(concat!(
                r#"{"kind":"SolveAll","solutions":[{"interactionPoint":0,"#,
                r#""expression":"zero"}]}"#,
                "\nJSON> "
            ))
        } else {
            FakePipeReply::default()
        }
    });
    let Fixture { mut ed, buffer, .. } = fixture(first);
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "the load", |ed| {
        !ed.view().agda_busy() && ed.view().agda_goals(buffer).len() == 3
    });
    let goal = ed.view().agda_goals(buffer)[0];
    assert_eq!(goal.id, 0);
    ed.edit(buffer, TxnSource::Native, None, |rec| {
        rec.delete(goal.end - 1, goal.end)
    })
    .unwrap();
    assert!(ed.buffer(buffer).unwrap().text().contains("m + n = {! !\n"));

    // Outside every goal, `C-c C-s` solves them all.
    ed.set_point(buffer, 0).unwrap();
    keys(&mut ed, "C-c C-s");
    wait_until(&mut ed, "the solve", |ed| !ed.view().agda_busy());
    let text = ed.buffer(buffer).unwrap().text();
    assert!(text.contains("m + n = {! !\n"), "{text}");
    assert!(!text.contains("zero !"), "{text}");
}

/// `g d` with a prefix argument runs Agda, so the command is `external`; showing the
/// information buffer makes a buffer and splits a window, so it is `local`.
// spec: packages/agda#R17
#[test]
fn the_effect_classes_say_what_the_commands_may_do() {
    let Fixture { ed, .. } = fixture(silent());
    assert_eq!(
        ed.command("agda2-goto-definition-keyboard").unwrap().effect,
        Effect::External
    );
    assert_eq!(
        ed.command("agda2-display-information-buffer")
            .unwrap()
            .effect,
        Effect::Local
    );
}

/// An editor over `/proj` (trusted when `trusted`) with `files`, whose Agda answers nothing
/// and records the command lines it is sent.
fn opened_with(
    files: &[(&str, &str)],
    trusted: bool,
    open: &str,
) -> (Editor, Arc<Mutex<Vec<String>>>) {
    let mut ed = Editor::new();
    ed.register_package(edom_api::host::native(edom_lsp::package()));
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda")
        .expect("the agda package enables");
    let fs = Arc::new(MemFs::new());
    for (path, text) in files {
        fs.add_file(path, text);
    }
    ed.set_file_system(fs);
    let sent: Arc<Mutex<Vec<String>>> = Arc::default();
    let record = sent.clone();
    let processes = Arc::new(MemProcesses::new());
    processes.piped_program("agda", move |_| {
        let record = record.clone();
        let mut piped = FakePiped::new(move |input| {
            record
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(input).into_owned());
            says("JSON> ")
        });
        piped.start = b"JSON> ".to_vec();
        piped
    });
    ed.set_process_runner(processes);
    if trusted {
        ed.trust_directory(Path::new("/proj"), false).unwrap();
    }
    ed.open_file(open).unwrap();
    (ed, sent)
}

// spec: packages/agda#R60
#[test]
fn opening_a_checked_file_loads_its_highlighting() {
    // Checked before: its interface is where Agda writes it, beside the file without a
    // library, under the library's `_build/VERSION/agda` with one.
    for (files, open) in [
        (
            vec![("/proj/Tiny.agda", TINY), ("/proj/Tiny.agdai", "")],
            "/proj/Tiny.agda",
        ),
        (
            vec![
                ("/proj/proj.agda-lib", "name: proj\ninclude: src\n"),
                ("/proj/src/Tiny.agda", TINY),
                ("/proj/_build/2.9.0/agda/src/Tiny.agdai", ""),
            ],
            "/proj/src/Tiny.agda",
        ),
    ] {
        let (mut ed, sent) = opened_with(&files, true, open);
        wait_until(&mut ed, "the highlighting asked for", |_| {
            sent.lock()
                .unwrap()
                .iter()
                .any(|line| line.contains(&format!("Cmd_load_highlighting_info \"{open}\"")))
        });
        assert!(sent
            .lock()
            .unwrap()
            .iter()
            .all(|l| !l.contains("Cmd_load ")));
    }
}

// spec: packages/agda#R60
#[test]
fn opening_an_unchecked_or_untrusted_file_starts_no_agda() {
    let checked = [("/proj/Tiny.agda", TINY), ("/proj/Tiny.agdai", "")];
    for (files, trusted) in [(&checked[..1], true), (&checked[..], false)] {
        let (mut ed, sent) = opened_with(files, trusted, "/proj/Tiny.agda");
        for _ in 0..20 {
            ed.poll_background();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!ed.view().agda_running());
        assert!(sent.lock().unwrap().is_empty());
    }
}

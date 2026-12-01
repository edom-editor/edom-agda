//! The agda package: Agda's front end against a fake Agda (a scripted piped program of `MemProcesses` that
//! replays a recorded `agda --interaction-json` session, `fixtures/agda-session.jsonl`), and
//! against the real Agda on a tiny file when it is installed (skipped, saying so, when it is
//! not). Also the Agda input method, with a table given here and with the installed Agda's.

use edom_api::host::Host;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The Agda input method, as the package defines it.
const AGDA: edom_core::InputMethod =
    edom_core::InputMethod::new(edom_agda::input::AGDA_INPUT_METHOD);

use edom_agda::{Agda, AGDA_GOAL_OWNER, AGDA_HIGHLIGHT_OWNER, AGDA_INFO_BUFFER, AGDA_SYNTAX_OWNER};
use edom_core::{
    Editor, FakePipeReply, FakePiped, InputTable, KeyChord, KeyOutcome, KeySeq, MemFs,
    MemProcesses, ProcessRunner, RealFs, RealProcesses, INPUT_METHOD_POPUP,
};
use edom_test_support::{char_at, keys};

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

fn type_str(ed: &mut Editor, text: &str) {
    for c in text.chars() {
        ed.handle_key(KeyChord::char(c));
    }
}

fn wait_until(ed: &mut Editor, what: &str, secs: u64, done: impl Fn(&Editor) -> bool) {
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

/// The replies to each command, in order, as Agda printed them (with its prompt after
/// each).
fn replies() -> Vec<String> {
    SESSION
        .split("JSON> ")
        .skip(1)
        .filter(|block| !block.is_empty())
        .map(|block| format!("{block}JSON> "))
        .collect()
}

struct Fixture {
    ed: Editor,
    sent: Arc<Mutex<Vec<String>>>,
}

/// An editor with the agda package (off by default, so enabled here as an init file's
/// `(use-package edom-agda)` does, decision 0128), and the lsp package, whose `M-.` and `g d`
/// are the ones outside Agda buffers and whose `M-,` goes back from Agda's jumps too.
fn agda_editor() -> Editor {
    let mut ed = Editor::new();
    ed.register_package(edom_api::host::native(edom_lsp::package()));
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda")
        .expect("the agda package enables");
    ed
}

fn fixture() -> Fixture {
    let mut ed = agda_editor();
    let fs = Arc::new(MemFs::new());
    fs.add_file("/proj/Tiny.agda", TINY);
    fs.add_file("/proj/Two.agda", TINY);
    ed.set_file_system(fs);
    let processes = Arc::new(MemProcesses::new());
    let sent: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = sent.clone();
    processes.piped_program("agda", move |command| {
        assert_eq!(command.args, ["--interaction-json"]);
        let log = log.clone();
        let mut replies = replies().into_iter();
        let mut piped = FakePiped::new(move |input| {
            log.lock()
                .unwrap()
                .push(String::from_utf8_lossy(input).into_owned());
            FakePipeReply {
                stdout: replies.next().unwrap_or_default().into_bytes(),
                stderr: Vec::new(),
                exit: None,
            }
        });
        piped.start = b"JSON> ".to_vec();
        piped
    });
    ed.set_process_runner(processes);
    ed.trust_directory(Path::new("/proj"), false).unwrap();
    Fixture { ed, sent }
}

fn sent_commands(sent: &Mutex<Vec<String>>) -> Vec<String> {
    sent.lock()
        .unwrap()
        .iter()
        .map(|line| {
            let command = line.split(" Direct (").nth(1).unwrap_or(line);
            command.split(' ').next().unwrap_or("").to_owned()
        })
        .collect()
}

fn idle(ed: &Editor) -> bool {
    !ed.view().agda_busy()
}

fn info_text(ed: &Editor) -> String {
    ed.view()
        .agda_info_buffer()
        .and_then(|b| ed.buffer(b))
        .map(|b| b.text())
        .unwrap_or_default()
}

// spec: packages/agda#R1
#[test]
fn the_keys_are_agda2_modes_in_agda_buffers_only() {
    let Fixture { mut ed, .. } = fixture();
    let scratch = ed.current_buffer();
    let agda = ed.open_file("/proj/Tiny.agda").unwrap();
    assert!(ed.api().is_agda_buffer(agda));
    for (key, command) in [
        ("C-c C-l", "agda2-load"),
        ("C-c C-f", "agda2-next-goal"),
        ("C-c C-b", "agda2-previous-goal"),
        ("C-c C-SPC", "agda2-give"),
        ("C-c C-r", "agda2-refine"),
        ("C-c C-c", "agda2-make-case"),
        ("C-c C-a", "agda2-mimer-maybe-all"),
        ("C-c C-,", "agda2-goal-and-context"),
        ("C-c C-.", "agda2-goal-and-context-and-inferred"),
        ("C-c C-t", "agda2-goal-type"),
        ("C-c C-e", "agda2-show-context"),
        ("C-c C-d", "agda2-infer-type-maybe-toplevel"),
        ("C-c C-n", "agda2-compute-normalised-maybe-toplevel"),
        ("C-c C-x C-l", "agda2-load"),
        ("M-.", "agda2-goto-definition-keyboard"),
    ] {
        let seq: KeySeq = key.parse().unwrap();
        let described = ed.describe_key(&seq).map(|d| d.command);
        assert_eq!(described.as_deref(), Some(command), "{key}");
    }
    // Elsewhere agda2-mode's `C-c` keys are not there and `M-.` asks the language server.
    ed.switch_to_buffer(scratch).unwrap();
    assert!(ed.key_bindings(&"C-c C-x C-l".parse().unwrap()).is_empty());
    let seq: KeySeq = "M-.".parse().unwrap();
    assert_eq!(
        ed.describe_key(&seq).map(|d| d.command).as_deref(),
        Some("lsp-find-definition")
    );
}

// spec: packages/agda#R17
#[test]
fn g_d_is_agdas_in_normal_state_and_typing_elsewhere() {
    let Fixture { mut ed, .. } = fixture();
    ed.set_evil(true);
    let scratch = ed.current_buffer();
    let agda = ed.open_file("/proj/Tiny.agda").unwrap();
    let gd: KeySeq = "g d".parse().unwrap();
    assert_eq!(
        ed.describe_key(&gd).map(|d| d.command).as_deref(),
        Some("agda2-goto-definition-keyboard")
    );
    // In insert state `g` is typed, and agda2-mode's keys still work.
    keys(&mut ed, "i");
    type_str(&mut ed, "gd");
    assert!(ed.buffer(agda).unwrap().text().starts_with("gdmodule"));
    let load: KeySeq = "C-c C-l".parse().unwrap();
    assert_eq!(
        ed.describe_key(&load).map(|d| d.command).as_deref(),
        Some("agda2-load")
    );
    keys(&mut ed, "ESC");
    ed.switch_to_buffer(scratch).unwrap();
    assert_eq!(
        ed.describe_key(&gd).map(|d| d.command).as_deref(),
        Some("lsp-find-definition")
    );
}

// spec: packages/agda#R5, packages/agda#R11, packages/agda#R12, packages/agda#R13, packages/agda#R44
// spec: packages/agda#R19
#[test]
fn load_goals_case_split_give_refine_and_the_information_window() {
    let Fixture { mut ed, sent } = fixture();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();

    // Load: highlighting, goals numbered, `?` made `{!!}`, all goals shown on the right.
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "the load", 10, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 3
    });
    let text = ed.buffer(buffer).unwrap().text();
    assert!(text.contains("m + n = {! !}\n"), "{text}");
    assert!(text.contains("id x = {!!}\n"), "{text}");
    assert!(text.contains("three = {!!}\n"), "{text}");
    let goals = ed.api().agda_goals(buffer);
    assert_eq!(goals.iter().map(|g| g.id).collect::<Vec<_>>(), [0, 1, 2]);
    let goal_ranges: Vec<_> = ed
        .ranges(buffer)
        .iter()
        .filter(|r| &*r.owner == AGDA_GOAL_OWNER)
        .map(|r| r.after.as_deref().map(str::to_owned))
        .collect();
    assert_eq!(
        goal_ranges,
        [Some("0".into()), Some("1".into()), Some("2".into())]
    );
    // `ℕ` of `data ℕ` is a datatype; `zero` a constructor.
    let n = char_at(&text, "ℕ", 0, 0);
    let faces: Vec<String> = ed
        .ranges_at(buffer, n)
        .iter()
        .filter(|r| &*r.owner == AGDA_HIGHLIGHT_OWNER)
        .filter_map(|r| r.face.as_deref().map(str::to_owned))
        .collect();
    assert!(faces.contains(&"agda-datatype".to_owned()), "{faces:?}");
    let zero = char_at(&text, "zero", 0, 0);
    assert!(ed
        .ranges_at(buffer, zero)
        .iter()
        .any(|r| r.face.as_deref() == Some("agda-inductiveconstructor")));
    assert_eq!(ed.api().agda_info_title(), "*All Goals*");
    assert_eq!(info_text(&ed), "*All Goals*\n?0 : ℕ\n?1 : A\n?2 : ℕ\n");
    let info = ed.find_buffer(AGDA_INFO_BUFFER).unwrap();
    assert_eq!(ed.major_mode(info), Some("agda2-info-mode"));
    assert!(ed.derived_mode_p(info, "special-mode"));
    let windows = ed.windows();
    assert_eq!(windows.len(), 2);
    assert_eq!(ed.window_buffer(windows[0]), Some(buffer));
    assert_eq!(ed.window_buffer(windows[1]), Some(info));
    assert_eq!(ed.window_buffer(ed.selected_window()), Some(buffer));

    // Go to the definition of the `ℕ` in `zero : ℕ`, and back.
    let use_site = char_at(&text, "zero : ℕ", 0, 7);
    ed.set_point(buffer, use_site).unwrap();
    keys(&mut ed, "M-.");
    assert_eq!(ed.buffer(buffer).unwrap().point(), n);
    keys(&mut ed, "M-,");
    assert_eq!(ed.buffer(buffer).unwrap().point(), use_site);

    // Next and previous goal, wrapping.
    ed.set_point(buffer, 0).unwrap();
    keys(&mut ed, "C-c C-f");
    assert_eq!(ed.buffer(buffer).unwrap().point(), goals[0].start + 2);
    keys(&mut ed, "C-c C-f");
    assert_eq!(ed.buffer(buffer).unwrap().point(), goals[1].start + 2);
    keys(&mut ed, "C-c C-b");
    assert_eq!(ed.buffer(buffer).unwrap().point(), goals[0].end - 2);
    keys(&mut ed, "C-c C-b");
    assert_eq!(ed.buffer(buffer).unwrap().point(), goals[2].end - 2);

    // The goal's type and its context.
    ed.set_point(buffer, goals[0].start + 2).unwrap();
    keys(&mut ed, "C-c C-,");
    wait_until(&mut ed, "the context", 10, |ed| {
        idle(ed) && ed.view().agda_info_title() == "*Goal type etc.*"
    });
    let shown = info_text(&ed);
    assert!(
        shown.starts_with("*Goal type etc.*\nGoal: ℕ\n———— Context"),
        "{shown}"
    );
    assert!(shown.ends_with("\nn : ℕ\nm : ℕ\n"), "{shown}");
    assert_eq!(ed.windows().len(), 2, "the information window is reused");

    // Case split on `m`: the clause is rewritten and the file loaded again.
    ed.set_point(buffer, goals[0].start + 3).unwrap();
    type_str(&mut ed, "m");
    keys(&mut ed, "C-c C-c");
    wait_until(&mut ed, "the case split and the load after it", 10, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 4
    });
    let text = ed.buffer(buffer).unwrap().text();
    assert!(
        text.contains("_+_ : ℕ → ℕ → ℕ\nzero + n = {!!}\nsuc m + n = {!!}\n"),
        "{text}"
    );
    let goals = ed.api().agda_goals(buffer);
    assert_eq!(goals.iter().map(|g| g.id).collect::<Vec<_>>(), [0, 1, 2, 3]);

    // Give `x` to goal 2.
    ed.set_point(buffer, goals[2].start + 2).unwrap();
    type_str(&mut ed, "x");
    keys(&mut ed, "C-c C-SPC");
    wait_until(&mut ed, "the give", 10, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 3
    });
    let text = ed.buffer(buffer).unwrap().text();
    assert!(text.contains("\nid x = x\n"), "{text}");

    // Refine goal 3 with `suc`: its new goal is numbered 4.
    let goal = ed
        .api()
        .agda_goals(buffer)
        .into_iter()
        .find(|g| g.id == 3)
        .unwrap();
    ed.set_point(buffer, goal.start + 2).unwrap();
    type_str(&mut ed, "suc");
    keys(&mut ed, "C-c C-r");
    wait_until(&mut ed, "the refine", 10, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).iter().any(|g| g.id == 4)
    });
    let text = ed.buffer(buffer).unwrap().text();
    assert!(text.contains("\nthree = suc {!!}\n"), "{text}");

    // Infer and normalise outside a goal, reading the expression in the minibuffer.
    ed.set_point(buffer, 0).unwrap();
    keys(&mut ed, "C-c C-d");
    type_str(&mut ed, "suc zero");
    keys(&mut ed, "RET");
    wait_until(&mut ed, "the inferred type", 10, |ed| {
        idle(ed) && ed.view().agda_info_title() == "*Inferred Type*"
    });
    assert_eq!(info_text(&ed), "*Inferred Type*\nℕ\n");
    keys(&mut ed, "C-c C-n");
    type_str(&mut ed, "id (suc zero)");
    keys(&mut ed, "RET");
    wait_until(&mut ed, "the normal form", 10, |ed| {
        idle(ed) && ed.view().agda_info_title() == "*Normal Form*"
    });
    assert_eq!(info_text(&ed), "*Normal Form*\nsuc zero\n");

    assert_eq!(
        sent_commands(&sent),
        [
            "Cmd_load",
            "Cmd_goal_type_context",
            "Cmd_make_case",
            "Cmd_load",
            "Cmd_give",
            "Cmd_refine_or_intro",
            "Cmd_infer_toplevel",
            "Cmd_compute_toplevel",
        ]
    );
    let lines = sent.lock().unwrap().clone();
    assert!(lines[0].starts_with(
        "IOTCM \"/proj/Tiny.agda\" NonInteractive Direct (Cmd_load \"/proj/Tiny.agda\" [])"
    ));
    assert!(
        lines[2]
            .contains("(Cmd_make_case 0 (intervalsToRange (Just (mkAbsolute \"/proj/Tiny.agda\"))"),
        "{}",
        lines[2]
    );
    assert!(lines[2].ends_with(" \" m\")\n"), "{}", lines[2]);
    assert!(lines[6].ends_with("(Cmd_infer_toplevel Simplified \"suc zero\")\n"));
}

/// A load that finishes while another workspace is on screen splits nothing there: the
/// information buffer goes beside the file, in the file's workspace (AGDA-0016), and
/// belongs to that workspace alone (AGDA-0017).
// spec: packages/agda#R20
#[test]
fn a_load_in_a_hidden_workspace_leaves_the_visible_one_alone() {
    let Fixture { mut ed, sent: _ } = fixture();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    let home = ed.current_workspace();
    keys(&mut ed, "C-c C-l");
    assert!(matches!(
        ed.run_command_with_args("workspace-new", None, vec![]),
        KeyOutcome::Ran { .. }
    ));
    let other = ed.current_workspace();
    assert_ne!(other, home);
    wait_until(&mut ed, "the load", 10, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 3
    });
    assert_eq!(
        ed.current_workspace(),
        other,
        "still on the other workspace"
    );
    assert_eq!(ed.windows().len(), 1, "nothing split on screen");
    let info = ed.find_buffer(AGDA_INFO_BUFFER).unwrap();
    assert_eq!(
        ed.buffer_workspace(info),
        Some(home),
        "in the file's workspace"
    );
    assert!(
        !ed.workspace_buffers(other).contains(&info),
        "not offered in the other workspace"
    );
    let beside: Vec<_> = ed
        .buffer_windows(info)
        .into_iter()
        .map(|w| ed.window_workspace(w))
        .collect();
    assert_eq!(beside, [Some(home)], "shown beside the file");
}

/// A load from a second workspace takes the information buffer there: the first
/// workspace's information window closes, and only one information buffer is left
/// (AGDA-0017).
// spec: packages/agda#R20, packages/agda#R26
#[test]
fn the_information_buffer_follows_the_load_to_another_workspace() {
    let Fixture { mut ed, sent: _ } = fixture();
    let tiny = ed.open_file("/proj/Tiny.agda").unwrap();
    let home = ed.current_workspace();
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "the first load", 10, |ed| {
        idle(ed) && ed.view().agda_goals(tiny).len() == 3
    });
    assert_eq!(
        ed.windows().len(),
        2,
        "the information window in the first workspace"
    );
    assert!(matches!(
        ed.run_command_with_args("workspace-new", None, vec![]),
        KeyOutcome::Ran { .. }
    ));
    let other = ed.current_workspace();
    let two = ed.open_file("/proj/Two.agda").unwrap();
    ed.switch_to_buffer(two).unwrap();
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "the second load", 10, |ed| {
        idle(ed)
            && ed
                .view()
                .agda_info_buffer()
                .is_some_and(|b| ed.buffer_workspace(b) == Some(other))
    });
    let infos: Vec<_> = ed
        .buffers()
        .into_iter()
        .filter(|b| ed.buffer_name(*b) == Some(AGDA_INFO_BUFFER))
        .collect();
    assert_eq!(infos.len(), 1, "one information buffer");
    let info = infos[0];
    assert_eq!(ed.buffer_workspace(info), Some(other));
    let beside: Vec<_> = ed
        .buffer_windows(info)
        .into_iter()
        .map(|w| ed.window_workspace(w))
        .collect();
    assert_eq!(beside, [Some(other)], "shown only where the load was");
    assert_eq!(ed.windows().len(), 2);
    ed.switch_to_buffer(tiny).unwrap();
    assert_eq!(ed.current_workspace(), home);
    assert_eq!(
        ed.windows().len(),
        1,
        "the first workspace's information window closed"
    );
}

// spec: packages/agda#R7
#[test]
fn a_busy_agda_refuses_another_command() {
    let Fixture { mut ed, .. } = fixture();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    ed.api().agda_load(buffer).unwrap();
    assert!(ed.api().agda_busy());
    let error = ed.api().agda_load(buffer).unwrap_err();
    assert!(
        error.message.contains("has not finished"),
        "{}",
        error.message
    );
    wait_until(&mut ed, "the load", 10, idle);
    // Outside a goal, a goal command says so.
    ed.set_point(buffer, 0).unwrap();
    keys(&mut ed, "C-c C-,");
    assert!(
        ed.message().unwrap_or("").contains("goal"),
        "{:?}",
        ed.message()
    );
}

/// The program is the setting `agda-program-name` (agda2-mode's `agda2-program-name`), and
/// the package may run what the owner names there.
// spec: packages/agda#R24
#[test]
fn the_program_is_the_owners_setting() {
    let mut ed = agda_editor();
    let fs = Arc::new(MemFs::new());
    fs.add_file("/proj/Tiny.agda", TINY);
    ed.set_file_system(fs);
    ed.set_process_runner(Arc::new(MemProcesses::new()));
    ed.trust_directory(Path::new("/proj"), false).unwrap();
    assert_eq!(
        ed.setting::<String>("edom-agda-program-name").as_deref(),
        Some("agda")
    );
    ed.package_set(
        "edom-agda",
        "program-name",
        edom_core::Value::Str("agda-2.7".into()),
    )
    .unwrap();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    let error = ed.api().agda_load(buffer).unwrap_err();
    assert_eq!(error.message, "Cannot run Agda: agda-2.7 is not on PATH");
}

// spec: packages/agda#R3
#[test]
fn a_missing_agda_is_reported() {
    let mut ed = agda_editor();
    let fs = Arc::new(MemFs::new());
    fs.add_file("/proj/Tiny.agda", TINY);
    ed.set_file_system(fs);
    ed.set_process_runner(Arc::new(MemProcesses::new()));
    ed.trust_directory(Path::new("/proj"), false).unwrap();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    let error = ed.api().agda_load(buffer).unwrap_err();
    assert!(error.message.contains("not on PATH"), "{}", error.message);
    assert!(!ed.api().agda_running());
}

fn table() -> InputTable {
    InputTable::from_pairs([
        ("\\to", vec!["→"]),
        ("\\top", vec!["⊤"]),
        ("\\bN", vec!["ℕ"]),
        ("\\r", vec!["→", "⇒", "⇛"]),
        ("\\==", vec!["≡"]),
        ("\\==n", vec!["≢"]),
    ])
}

// spec: packages/agda#R21
#[test]
fn the_input_method_translates_as_quail_does() {
    let Fixture { mut ed, .. } = fixture();
    ed.set_input_table_of(AGDA, table());
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    assert!(ed.input_method_on(buffer));
    let end = ed.buffer(buffer).unwrap().len_chars();
    ed.set_point(buffer, end).unwrap();
    let text = |ed: &Editor| {
        let t = ed.buffer(buffer).unwrap().text();
        t[TINY.len()..].to_owned()
    };
    // A sequence that can go on waits; the next key puts it in and is typed.
    type_str(&mut ed, "a \\to");
    assert_eq!(text(&ed), "a \\to");
    assert_eq!(ed.input_method_pending().unwrap().0, "\\to");
    let popup = ed.popup().expect("the translations are shown at the keys");
    assert_eq!(
        popup.anchor,
        char_at(&ed.buffer(buffer).unwrap().text(), "\\to", 0, 0)
    );
    assert_eq!(popup.rows[0].text, "→");
    assert_eq!(popup.selected, Some(0));
    type_str(&mut ed, " ");
    assert_eq!(text(&ed), "a → ");
    assert!(ed.popup_of(INPUT_METHOD_POPUP).is_none());
    // One that cannot go on is put in at once.
    type_str(&mut ed, "\\bN");
    assert_eq!(text(&ed), "a → ℕ");
    assert!(ed.input_method_pending().is_none());
    // Choosing among several: with a key, or with a digit.
    type_str(&mut ed, " \\r");
    keys(&mut ed, "C-f");
    let popup = ed.popup_of(INPUT_METHOD_POPUP).unwrap();
    let texts: Vec<&str> = popup.rows.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["→", "⇒", "⇛"]);
    assert_eq!(popup.rows[1].annotation, "2  rightwards double arrow");
    assert_eq!(popup.selected, Some(1));
    keys(&mut ed, "RET");
    assert_eq!(text(&ed), "a → ℕ ⇒\n");
    type_str(&mut ed, "\\r3");
    assert_eq!(text(&ed), "a → ℕ ⇒\n⇛");
    // `DEL` takes back a key; a key that goes nowhere leaves the keys as typed.
    type_str(&mut ed, "\\==");
    assert_eq!(ed.input_method_pending().unwrap().0, "\\==");
    keys(&mut ed, "DEL");
    type_str(&mut ed, "x");
    assert_eq!(text(&ed), "a → ℕ ⇒\n⇛\\=x");
    // Turned off, `\` is a backslash.
    keys(&mut ed, "C-\\");
    assert!(!ed.input_method_on(buffer));
    type_str(&mut ed, "\\to ");
    assert!(text(&ed).ends_with("\\to "));
}

// spec: packages/agda#R22
#[test]
fn the_input_method_is_for_insert_state_and_one_undo_step() {
    let Fixture { mut ed, .. } = fixture();
    ed.set_evil(true);
    ed.set_input_table_of(AGDA, table());
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    keys(&mut ed, "G O");
    type_str(&mut ed, "f : \\bN \\to");
    // Leaving insert state puts the pending translation in.
    keys(&mut ed, "ESC");
    let text = ed.buffer(buffer).unwrap().text();
    assert!(text.contains("\nf : ℕ →"), "{text:?}");
    assert!(!text.contains("\\bN") && !text.contains("\\to"), "{text:?}");
    // In normal state `\` is not typed (it is not bound to typing at all).
    assert!(ed.input_method_pending().is_none());
    keys(&mut ed, "u");
    assert_eq!(ed.buffer(buffer).unwrap().text(), TINY);
}

// spec: packages/agda#R22
#[test]
fn the_input_method_is_opt_in_elsewhere() {
    let mut ed = agda_editor();
    ed.set_input_table_of(AGDA, table());
    let buffer = ed.current_buffer();
    type_str(&mut ed, "\\to ");
    assert_eq!(ed.buffer(buffer).unwrap().text(), "\\to ");
    // With no default method yet, C-\ asks for one (set-input-method's prompt).
    keys(&mut ed, "C-\\");
    type_str(&mut ed, "Agda");
    keys(&mut ed, "RET");
    type_str(&mut ed, "\\to ");
    assert_eq!(ed.buffer(buffer).unwrap().text(), "\\to → ");
}

fn have_agda() -> bool {
    RealProcesses
        .spawn(&edom_core::ProcessCommand::new("agda").arg("--version"))
        .is_ok()
}

/// The installed Agda's input table: read, then taken from the cache.
// spec: packages/agda#R21
#[test]
fn the_installed_agdas_input_table() {
    if !have_agda() {
        edom_test_support::skip("agda", "agda is not on PATH");
        return;
    }
    let cache = std::env::temp_dir().join(format!("edom-agda-input-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    for round in 0..2 {
        let mut ed = agda_editor();
        ed.set_file_system(Arc::new(RealFs));
        ed.set_process_runner(Arc::new(RealProcesses));
        ed.set_input_method_cache_dir(Some(cache.clone()));
        ed.input_table_load();
        wait_until(&mut ed, "the input table", 60, |ed| {
            !ed.input_table_loading()
        });
        let source = ed.input_table_source(AGDA).unwrap_or("").to_owned();
        let table = ed
            .input_table_of(AGDA)
            .unwrap_or_else(|| panic!("no table: {source}"));
        assert_eq!(table.lookup("\\bN").unwrap().translations, ["ℕ"]);
        assert_eq!(table.lookup("\\all").unwrap().translations, ["∀"]);
        assert!(table.lookup("\\r").unwrap().translations.len() > 10);
        assert!(table.len() > 1000, "{}", table.len());
        if source.contains("latin-ltx") {
            // The TeX translations, where an Emacs is installed.
            let to = table.lookup("\\to").expect("\\to from TeX");
            assert!(to.translations.contains(&"→".to_owned()));
            // And the TeX method on its own, cached beside it.
            let tex = ed
                .input_table_of(edom_core::InputMethod::TEX)
                .expect("the TeX method's table");
            assert_eq!(tex.lookup("\\to").unwrap().translations, ["→"]);
            assert!(
                tex.lookup("\\bN").is_none(),
                "Agda's own keys are not TeX's"
            );
            assert!(tex.len() > 300, "{}", tex.len());
            if cfg!(target_os = "macos") {
                // The rules latin-ltx.el computes from character names: macOS has the
                // names in its Perl (AGDA-0013).
                for (key, want) in [
                    ("\\alpha", "α"),
                    ("\\lambda", "λ"),
                    ("\\Gamma", "Γ"),
                    ("\\'e", "é"),
                    ("_1", "₁"),
                    ("^2", "²"),
                    ("\\Bbb{N}", "ℕ"),
                    ("\\to", "→"),
                ] {
                    let found = tex.lookup(key).map(|l| l.translations.to_vec());
                    assert_eq!(found, Some(vec![want.to_owned()]), "{key}");
                }
                assert!(tex.len() > 1500, "{}", tex.len());
                let alpha = table.lookup("\\alpha").expect("\\alpha in Agda's table");
                assert!(alpha.translations.contains(&"α".to_owned()));
            }
        }
        assert_eq!(round == 1, source.contains("(cached)"), "{source}");
        eprintln!("round {round}: {} keys from {source}", table.len());
    }
    let _ = std::fs::remove_dir_all(&cache);
}

/// The real Agda on a tiny file: load, goals, give, case split.
// spec: packages/agda#R15
#[test]
fn agda_on_a_tiny_file() {
    if !have_agda() {
        edom_test_support::skip("agda", "agda is not on PATH");
        return;
    }
    let dir = std::env::temp_dir().join(format!("edom-agda-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Tiny.agda"), TINY).unwrap();
    let mut ed = agda_editor();
    ed.set_file_system(Arc::new(RealFs));
    ed.set_process_runner(Arc::new(RealProcesses));
    ed.trust_directory(&dir, false).unwrap();
    let buffer = ed.open_file(dir.join("Tiny.agda")).unwrap();
    ed.api().agda_load(buffer).unwrap();
    wait_until(&mut ed, "Agda's load", 180, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 3
    });
    assert_eq!(ed.api().agda_info_title(), "*All Goals*");
    assert!(ed
        .ranges(buffer)
        .iter()
        .any(|r| r.face.as_deref() == Some("agda-datatype")));
    // Give `x` to `id x = {!!}`.
    let goal = ed.api().agda_goals(buffer)[1];
    ed.set_point(buffer, goal.start + 2).unwrap();
    type_str(&mut ed, "x");
    keys(&mut ed, "C-c C-SPC");
    wait_until(&mut ed, "the give", 60, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 2
    });
    assert!(ed.buffer(buffer).unwrap().text().contains("\nid x = x\n"));
    // Split `m + n` on `m`.
    let goal = ed.api().agda_goals(buffer)[0];
    ed.set_point(buffer, goal.start + 3).unwrap();
    type_str(&mut ed, "m");
    keys(&mut ed, "C-c C-c");
    wait_until(&mut ed, "the case split", 180, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 3
    });
    let text = ed.buffer(buffer).unwrap().text();
    assert!(
        text.contains("\nzero + n = {!!}\nsuc m + n = {!!}\n"),
        "{text}"
    );
    ed.api().agda_quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// `g d` (and `M-.`) on a file not loaded yet goes to the definition at once, read from the
/// file, and asks nothing of Agda (AGDA-0018).
// spec: packages/agda#R17, packages/agda#R27
#[test]
fn goto_definition_before_a_load_reads_the_file() {
    let Fixture { mut ed, sent } = fixture();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    let text = ed.buffer(buffer).unwrap().text();
    let use_site = char_at(&text, "zero : ℕ", 0, 7);
    ed.set_point(buffer, use_site).unwrap();
    keys(&mut ed, "M-.");
    let n = char_at(&text, "ℕ", 0, 0);
    wait_until(&mut ed, "the jump", 10, |ed| {
        ed.buffer(buffer).unwrap().point() == n
    });
    assert!(sent.lock().unwrap().is_empty(), "nothing is sent to Agda");
    assert!(!ed.view().agda_running());
    // Back to where it started.
    keys(&mut ed, "M-,");
    assert_eq!(ed.buffer(buffer).unwrap().point(), use_site);
    // With a prefix argument it loads first and goes as Agda says.
    keys(&mut ed, "C-u M-.");
    assert_eq!(
        ed.message(),
        Some("Loading the file to find the definition…")
    );
    wait_until(&mut ed, "the jump after the load", 10, |ed| {
        idle(ed) && ed.buffer(buffer).unwrap().point() == n
    });
    assert_eq!(sent_commands(&sent), ["Cmd_load"]);
}

/// Once loaded, and while the text is as Agda saw it, `g d` goes where Agda's highlighting
/// says; after an edit a site in the file itself is no longer believed, and the file is
/// read instead.
// spec: packages/agda#R27
#[test]
fn goto_definition_follows_agda_while_its_highlighting_is_current() {
    let Fixture { mut ed, .. } = fixture();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "the load", 10, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 3
    });
    let text = ed.buffer(buffer).unwrap().text();
    let use_site = char_at(&text, "zero : ℕ", 0, 7);
    // A site only Agda could say: `three`, made so for the test.
    let three = char_at(&text, "three : ℕ", 0, 0);
    let agdas: Vec<u64> = ed
        .ranges_at(buffer, use_site)
        .into_iter()
        .filter(|r| &*r.owner == AGDA_HIGHLIGHT_OWNER)
        .map(|r| r.id)
        .collect();
    for id in agdas {
        ed.remove_range(buffer, id);
    }
    ed.add_range(
        buffer,
        use_site,
        use_site + 1,
        AGDA_HIGHLIGHT_OWNER,
        None,
        edom_core::Value::List(vec![
            edom_core::Value::Str("/proj/Tiny.agda".into()),
            edom_core::Value::Int(i64::try_from(three + 1).unwrap()),
        ]),
    )
    .unwrap();
    ed.set_point(buffer, use_site).unwrap();
    keys(&mut ed, "M-.");
    assert_eq!(ed.buffer(buffer).unwrap().point(), three);
    // An edit: the file is read instead.
    ed.set_point(buffer, 0).unwrap();
    type_str(&mut ed, " ");
    let text = ed.buffer(buffer).unwrap().text();
    let use_site = char_at(&text, "zero : ℕ", 0, 7);
    let n = char_at(&text, "ℕ", 0, 0);
    ed.set_point(buffer, use_site).unwrap();
    keys(&mut ed, "M-.");
    wait_until(&mut ed, "the jump", 10, |ed| {
        ed.buffer(buffer).unwrap().point() == n
    });
}

/// Before a load the names are coloured from the file with Agda's faces; the load's
/// highlighting replaces those colours, and stays after an edit as it did before.
// spec: packages/agda#R31
#[test]
fn agdas_highlighting_replaces_the_colours_found_without_it() {
    let Fixture { mut ed, .. } = fixture();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    wait_until(&mut ed, "the scan", 10, |ed| ed.view().agda_scanned(buffer));
    let text = ed.buffer(buffer).unwrap().text();
    let syntactic = |ed: &Editor, pos: usize| {
        ed.ranges_at(buffer, pos)
            .into_iter()
            .filter(|r| &*r.owner == AGDA_SYNTAX_OWNER)
            .find_map(|r| r.face.as_deref().map(str::to_owned))
    };
    let at = |needle: &str| char_at(&text, needle, 0, 0);
    assert_eq!(
        syntactic(&ed, at("ℕ → ℕ")).as_deref(),
        Some("agda-datatype")
    );
    assert_eq!(
        syntactic(&ed, at("zero :")).as_deref(),
        Some("agda-inductiveconstructor")
    );
    assert_eq!(
        syntactic(&ed, at("P : Set")).as_deref(),
        Some("agda-postulate")
    );
    assert_eq!(syntactic(&ed, at("id x")).as_deref(), Some("agda-function"));
    assert_eq!(syntactic(&ed, at("{! !}")).as_deref(), Some("agda-goal"));
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "the load", 10, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 3
    });
    let ranges = |ed: &Editor, owner: &str| {
        ed.ranges(buffer)
            .iter()
            .filter(|r| &*r.owner == owner)
            .count()
    };
    assert_eq!(ranges(&ed, AGDA_SYNTAX_OWNER), 0);
    assert!(ranges(&ed, AGDA_HIGHLIGHT_OWNER) > 0);
    // An edit: Agda's colours stay, stale, and none found without it come back.
    let end = ed.buffer(buffer).unwrap().len_chars();
    ed.set_point(buffer, end).unwrap();
    type_str(&mut ed, "x = zero\n");
    wait_until(&mut ed, "the scan", 10, |ed| ed.view().agda_scanned(buffer));
    assert_eq!(ranges(&ed, AGDA_SYNTAX_OWNER), 0);
    assert!(ranges(&ed, AGDA_HIGHLIGHT_OWNER) > 0);
    // Removing Agda's annotations brings them back.
    keys(&mut ed, "C-c C-x C-d");
    wait_until(&mut ed, "the colours", 10, |ed| {
        ranges(ed, AGDA_SYNTAX_OWNER) > 0
    });
}

/// The real Agda: `g d` on a file not loaded yet goes to the definition read from the file;
/// once loaded, as Agda says.
// spec: packages/agda#R17
#[test]
fn goto_definition_with_the_real_agda() {
    if !have_agda() {
        edom_test_support::skip("agda", "agda is not on PATH");
        return;
    }
    let dir = std::env::temp_dir().join(format!("edom-agda-gd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Tiny.agda"), TINY).unwrap();
    let mut ed = agda_editor();
    ed.set_evil(true);
    ed.set_file_system(Arc::new(RealFs));
    ed.set_process_runner(Arc::new(RealProcesses));
    ed.trust_directory(&dir, false).unwrap();
    let buffer = ed.open_file(dir.join("Tiny.agda")).unwrap();
    let text = ed.buffer(buffer).unwrap().text();
    let use_site = char_at(&text, "zero : ℕ", 0, 7);
    ed.set_point(buffer, use_site).unwrap();
    keys(&mut ed, "g d");
    let n = char_at(&text, "ℕ", 0, 0);
    wait_until(&mut ed, "the jump without a load", 10, |ed| {
        ed.buffer(buffer).unwrap().point() == n
    });
    assert!(!ed.view().agda_running());
    // Once loaded, `g d` jumps at once, as Agda says.
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "Agda's load", 180, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 3
    });
    ed.set_point(buffer, use_site).unwrap();
    keys(&mut ed, "g d");
    assert_eq!(ed.buffer(buffer).unwrap().point(), n);
    ed.api().agda_quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The real Agda: `C-u M-.` in a file with a type error loads it and goes to the
/// definition of what is at point, not of what is at the error the load moved point to.
// spec: packages/agda#R17
#[test]
fn goto_definition_past_an_error_with_the_real_agda() {
    if !have_agda() {
        edom_test_support::skip("agda", "agda is not on PATH");
        return;
    }
    let dir = std::env::temp_dir().join(format!("edom-agda-gd-err-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = "module Err where\n\ndata N : Set where\n  zero : N\n\nbad : N\nbad = Set\n\nlater : N\nlater = zero\n";
    std::fs::write(dir.join("Err.agda"), source).unwrap();
    let mut ed = agda_editor();
    ed.set_evil(true);
    ed.set_file_system(Arc::new(RealFs));
    ed.set_process_runner(Arc::new(RealProcesses));
    ed.trust_directory(&dir, false).unwrap();
    let buffer = ed.open_file(dir.join("Err.agda")).unwrap();
    let text = ed.buffer(buffer).unwrap().text();
    // `zero` in `later = zero`.
    let use_site = char_at(&text, "= zero", 0, 2);
    ed.set_point(buffer, use_site).unwrap();
    ed.set_evil(false);
    keys(&mut ed, "C-u M-.");
    // Pressed again during the load: still the one jump.
    keys(&mut ed, "C-u M-.");
    assert_eq!(
        ed.message(),
        Some("Still loading the file to find the definition…")
    );
    let zero = char_at(&text, "zero : N", 0, 0);
    wait_until(&mut ed, "the jump after the load", 180, |ed| {
        idle(ed) && ed.buffer(buffer).unwrap().point() == zero
    });
    assert_eq!(ed.current_buffer(), buffer);
    ed.api().agda_quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// `M-,` is the core's `xref-go-back` (decision 0051): with the lsp package disabled, `g d`
/// in an Agda buffer still goes to the definition and `M-,` comes back.
// spec: packages/agda#R17
#[test]
fn g_d_and_back_work_with_the_lsp_package_disabled() {
    let Fixture { mut ed, .. } = fixture();
    ed.package_disable("edom-lsp").unwrap();
    ed.set_evil(true);
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "the load", 10, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 3
    });
    let back: KeySeq = "M-,".parse().unwrap();
    assert_eq!(
        ed.describe_key(&back).map(|d| d.command).as_deref(),
        Some("xref-go-back")
    );
    let text = ed.buffer(buffer).unwrap().text();
    let n = char_at(&text, "ℕ", 0, 0);
    let use_site = char_at(&text, "zero : ℕ", 0, 7);
    ed.set_point(buffer, use_site).unwrap();
    keys(&mut ed, "g d");
    assert_eq!(ed.buffer(buffer).unwrap().point(), n);
    keys(&mut ed, "M-,");
    assert_eq!(ed.buffer(buffer).unwrap().point(), use_site);
    // Nothing left to go back to.
    keys(&mut ed, "M-,");
    let said = ed.message().unwrap_or_default();
    assert!(said.contains("Nowhere to go back to"), "{said}");
}

// spec: packages/agda#R2
#[test]
fn a_literate_agda_file_is_agda2_mode_with_its_keys_and_markdown_highlighting() {
    let Fixture { mut ed, .. } = fixture();
    let fs = Arc::new(MemFs::new());
    fs.add_file(
        "/proj/Cat.lagda.md",
        "# Cat\n\n```agda\nmodule Cat where\n```\n",
    );
    ed.set_file_system(fs);
    let literate = ed.open_file("/proj/Cat.lagda.md").unwrap();
    assert!(ed.api().is_agda_buffer(literate));
    assert_eq!(ed.major_mode(literate), Some("agda2-mode"));
    assert_eq!(ed.buffer_mode_name(literate), "Agda");
    assert_eq!(
        ed.buffer_language(literate),
        Some(edom_api::syntax::Language::Markdown)
    );
    let seq: KeySeq = "C-c C-l".parse().unwrap();
    assert_eq!(
        ed.describe_key(&seq).map(|d| d.command).as_deref(),
        Some("agda2-load")
    );
}

/// The Agda input method is the package's (decision 0152): defined over the core's TeX while
/// the package is enabled, with its title on the mode line; disabled, it is gone, and
/// buffers that had it on have none.
// spec: packages/agda#R23
#[test]
fn the_agda_input_method_comes_and_goes_with_the_package() {
    let mut ed = agda_editor();
    assert_eq!(ed.input_method_named("agda"), Some(AGDA));
    assert_eq!(ed.input_method_title(AGDA), "\u{220F}");
    // A package's first: what set-input-method offers first.
    assert_eq!(ed.input_methods(), [AGDA, edom_core::InputMethod::TEX]);
    let buffer = ed.current_buffer();
    ed.activate_input_method(buffer, AGDA).unwrap();
    ed.package_disable("edom-agda").unwrap();
    assert_eq!(ed.input_method_named("agda"), None);
    assert_eq!(ed.input_method_of(buffer), None);
    ed.package_enable("edom-agda").unwrap();
    assert_eq!(ed.input_method_named("Agda"), Some(AGDA));
}

/// Written for this test in the shape of the file the table is read from; not taken from it.
const FAKE_AGDA_INPUT: &str = r#"
(defcustom agda-input-tweak-all
  '(agda-input-compose (agda-input-prepend "\\") (agda-input-nonempty))
  "Doc.")

(defcustom agda-input-translations
  (let ((max-lisp-eval-depth 2800)) `(
  ("bN" . ("ℕ"))
  ))
  "Doc.")
"#;

/// A program named in `agda-program-name` that runs `--interaction-json` but cannot say
/// where its Emacs mode is (the owner's ragda, a port of Agda, answers `unimplemented`):
/// the table is read from the agda-input.el of `agda`, the manifest's program.
// spec: packages/agda#R61
#[test]
fn the_input_method_falls_back_to_agda_when_the_owners_program_cannot_locate() {
    let mut ed = agda_editor();
    let fs = Arc::new(MemFs::new());
    fs.add_file("/opt/agda/emacs-mode/agda2.el", "");
    fs.add_file("/opt/agda/emacs-mode/agda-input.el", FAKE_AGDA_INPUT);
    ed.set_file_system(fs);
    let processes = Arc::new(MemProcesses::new());
    processes.program("ragda", |command| {
        edom_core::FakeRun::fails(
            1,
            format!("ragda: unimplemented: {}", command.args.join(" ")),
        )
    });
    processes.program("agda", |command| {
        if command.args == ["--emacs-mode", "locate"] {
            edom_core::FakeRun::prints("/opt/agda/emacs-mode/agda2.el\n")
        } else {
            edom_core::FakeRun::fails(1, "unexpected")
        }
    });
    ed.set_process_runner(processes.clone());
    ed.package_set(
        "edom-agda",
        "program-name",
        edom_core::Value::Str("ragda".into()),
    )
    .unwrap();
    ed.input_table_load();
    wait_until(&mut ed, "the input table", 30, |ed| {
        !ed.input_table_loading()
    });
    let source = ed.input_table_source(AGDA).unwrap_or("").to_owned();
    assert!(
        source.contains("/opt/agda/emacs-mode/agda-input.el"),
        "{source}"
    );
    let table = ed.input_table_of(AGDA).expect("the fallback's table");
    assert_eq!(table.lookup("\\bN").unwrap().translations, ["ℕ"]);
    // The owner's program was asked first.
    let programs: Vec<String> = processes
        .spawned()
        .into_iter()
        .filter(|c| c.args == ["--emacs-mode", "locate"])
        .map(|c| c.program)
        .collect();
    assert_eq!(programs, ["ragda", "agda"]);
}

/// An Agda that answers `Cmd_show_version` as ragda does (Agda's version, 2.9.0) and
/// nothing else, run as `program`; `--version` of `program` runs as `version` says.
fn version_editor(program: &str, version: edom_core::FakeRun) -> (Editor, Arc<MemProcesses>) {
    let mut ed = agda_editor();
    let fs = Arc::new(MemFs::new());
    fs.add_file("/proj/Tiny.agda", TINY);
    // Where the package finds it: the first absolute directory of `PATH`.
    let bin = found_at(program);
    fs.add_file(&bin, "");
    fs.set_mode(&bin, 0o755);
    ed.set_file_system(fs);
    let processes = Arc::new(MemProcesses::new());
    processes.piped_program(program, |command| {
        assert_eq!(command.args, ["--interaction-json"]);
        let mut piped = FakePiped::new(|input| FakePipeReply {
            stdout: if String::from_utf8_lossy(input).contains("Cmd_show_version") {
                concat!(
                    r#"{"kind":"DisplayInfo","info":{"kind":"Version","version":"2.9.0"}}"#,
                    "\nJSON> "
                )
                .as_bytes()
                .to_vec()
            } else {
                b"JSON> ".to_vec()
            },
            ..FakePipeReply::default()
        });
        piped.start = b"JSON> ".to_vec();
        piped
    });
    processes.program(program, move |command| {
        if command.args == ["--version"] {
            version.clone()
        } else {
            edom_core::FakeRun::fails(1, "unimplemented")
        }
    });
    ed.set_process_runner(processes.clone());
    ed.trust_directory(Path::new("/proj"), false).unwrap();
    if program != "agda" {
        ed.package_set(
            "edom-agda",
            "program-name",
            edom_core::Value::Str(program.into()),
        )
        .unwrap();
    }
    ed.open_file("/proj/Tiny.agda").unwrap();
    (ed, processes)
}

/// Where `program` is put for [`version_editor`]: in the first absolute directory of the
/// test's `PATH`, which the package looks in first.
fn found_at(program: &str) -> String {
    let path = std::env::var_os("PATH").expect("a PATH");
    let dir = std::env::split_paths(&path)
        .find(|d| d.is_absolute())
        .expect("an absolute directory on PATH");
    dir.join(program).display().to_string()
}

fn show_version(ed: &mut Editor) {
    let outcome = ed.run_command_with_args("agda2-display-program-version", None, vec![]);
    assert!(
        matches!(outcome, KeyOutcome::Ran { .. }),
        "{outcome:?}; message {:?}",
        ed.message()
    );
}

/// The owner's ragda says Agda's version, 2.9.0: `*Agda Version*` says ragda runs it,
/// where it was found, and the first line of its `--version`, read once when it started.
// spec: packages/agda#R62
#[test]
fn the_version_says_which_program_runs_agda() {
    let (mut ed, processes) = version_editor(
        "ragda",
        edom_core::FakeRun::prints("Ragda version 0.1.0\nbuilt from abc\n"),
    );
    show_version(&mut ed);
    let full = format!(
        "*Agda Version*\nAgda version 2.9.0\nRun by ragda ({}): Ragda version 0.1.0\n",
        found_at("ragda")
    );
    wait_until(&mut ed, "the version", 10, |ed| info_text(ed) == full);
    // Asked again, it is not run again.
    show_version(&mut ed);
    wait_until(&mut ed, "the version again", 10, idle);
    assert_eq!(info_text(&ed), full);
    let asked = processes
        .spawned()
        .into_iter()
        .filter(|c| c.args == ["--version"])
        .count();
    assert_eq!(asked, 1);
}

/// A `--version` that has not answered does not hold the information back: it names the
/// program and where it is only.
// spec: packages/agda#R62
#[test]
fn a_version_not_answered_yet_names_the_program_only() {
    let (mut ed, processes) = version_editor(
        "ragda",
        edom_core::FakeRun::prints("Ragda version 0.1.0\n").held(),
    );
    show_version(&mut ed);
    let shown = format!(
        "*Agda Version*\nAgda version 2.9.0\nRun by ragda ({})\n",
        found_at("ragda")
    );
    wait_until(&mut ed, "the version", 10, |ed| info_text(ed) == shown);
    assert!(ed.view().agda_running());
    processes.release();
}

/// With plain `agda` nothing is added, and its `--version` is not run.
// spec: packages/agda#R62
#[test]
fn plain_agdas_version_is_as_agda_says_it() {
    let (mut ed, processes) =
        version_editor("agda", edom_core::FakeRun::prints("Agda version 2.9.0\n"));
    show_version(&mut ed);
    wait_until(&mut ed, "the version", 10, |ed| {
        info_text(ed).starts_with("*Agda Version*")
    });
    for _ in 0..20 {
        ed.poll_background();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(info_text(&ed), "*Agda Version*\nAgda version 2.9.0\n");
    assert!(processes.spawned().iter().all(|c| c.args != ["--version"]));
}

/// Call the registry's function `name` with `args` through `Ed::call`, as another package
/// would, and return what it answered.
fn call(
    ed: &mut Editor,
    name: &str,
    args: Vec<edom_core::Value>,
) -> Result<edom_core::Value, String> {
    let answer = Arc::new(Mutex::new(None));
    let keep = answer.clone();
    ed.api().call(name, args, move |_, value| {
        *keep.lock().unwrap() = Some(value.map_err(|e| e.message));
    });
    let value = answer.lock().unwrap().take();
    value.expect("a native function answers at once")
}

// spec: packages/agda#R63, packages/agda#R64
#[test]
fn the_goals_and_the_goal_at_point_are_registry_functions() {
    use edom_core::Value;
    let Fixture { mut ed, sent: _ } = fixture();
    let scratch = ed.current_buffer();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    // Before a load: no goals, and point in none.
    assert_eq!(call(&mut ed, "edom-agda-goals", vec![]), Ok(Value::nil()));
    assert_eq!(
        call(&mut ed, "edom-agda-goal-at-point", vec![]),
        Ok(Value::nil())
    );
    keys(&mut ed, "C-c C-l");
    wait_until(&mut ed, "the load", 10, |ed| {
        idle(ed) && ed.view().agda_goals(buffer).len() == 3
    });
    assert_eq!(
        call(&mut ed, "edom-agda-goals", vec![]),
        Ok(Value::List(vec![
            Value::Int(0),
            Value::Int(1),
            Value::Int(2)
        ]))
    );
    let goals = ed.view().agda_goals(buffer);
    ed.set_point(buffer, goals[1].start + 1).unwrap();
    assert_eq!(
        call(&mut ed, "edom-agda-goal-at-point", vec![]),
        Ok(Value::Int(1))
    );
    ed.set_point(buffer, 0).unwrap();
    assert_eq!(
        call(&mut ed, "edom-agda-goal-at-point", vec![]),
        Ok(Value::nil())
    );
    assert!(call(&mut ed, "edom-agda-goals", vec![Value::Int(1)]).is_err());
    // Outside an Agda buffer they fail as the commands do.
    ed.switch_to_buffer(scratch).unwrap();
    assert_eq!(
        call(&mut ed, "edom-agda-goals", vec![]),
        Err("This buffer does not visit an Agda file".to_owned())
    );
}

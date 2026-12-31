//! The editing side of agda2-mode (`src/editing.rs`): eri.el's `TAB` and `S-TAB`, commenting
//! the rest of the buffer, a goal deleted whole, the owner's translations for the input
//! method and arguments for Agda, `agda2-set-program-version`, and what a prefix argument
//! makes a command send.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use edom_agda::{Agda, AGDA_GOAL_OWNER};
use edom_api::host::Host;
use edom_core::{BufferId, Editor, FakePipeReply, FakePiped, KeySeq, MemFs, MemProcesses, Value};
use edom_test_support::keys;

const AGDA: edom_core::InputMethod =
    edom_core::InputMethod::new(edom_agda::input::AGDA_INPUT_METHOD);

/// An editor with the agda package and `/proj/A.agda` holding `text`, visited.
fn editor_with(text: &str) -> (Editor, BufferId, Arc<MemFs>) {
    let mut ed = Editor::new();
    for package in crate::packages() {
        ed.register_package(edom_api::host::native(package));
    }
    ed.package_enable("edom-agda").unwrap();
    let fs = Arc::new(MemFs::new());
    fs.add_file("/proj/A.agda", text);
    ed.set_file_system(fs.clone());
    ed.trust_directory(Path::new("/proj"), false).unwrap();
    let buffer = ed.open_file("/proj/A.agda").unwrap();
    (ed, buffer, fs)
}

fn command_of(ed: &Editor, key: &str) -> Option<String> {
    let seq: KeySeq = key.parse().unwrap();
    ed.describe_key(&seq).map(|d| d.command)
}

fn text(ed: &Editor, buffer: BufferId) -> String {
    ed.buffer(buffer).unwrap().text()
}

fn point(ed: &Editor, buffer: BufferId) -> usize {
    ed.buffer(buffer).unwrap().point()
}

fn type_str(ed: &mut Editor, text: &str) {
    for c in text.chars() {
        ed.handle_key(edom_core::KeyChord::char(c));
    }
}

fn wait_until(ed: &mut Editor, what: &str, done: impl Fn(&Editor) -> bool) {
    let started = Instant::now();
    loop {
        ed.poll_background();
        if done(ed) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "timed out waiting for {what}; message {:?}",
            ed.message()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// agda2-mode binds `TAB` to `eri-indent` and `S-TAB` to `eri-indent-reverse` in its
/// keymap; with evil, `TAB` is `C-i` to Emacs, which evil's motion state takes for
/// `evil-jump-forward`, so it indents in insert state only, while `S-TAB` indents in
/// every state.
// spec: packages/agda#R70
#[test]
fn tab_and_s_tab_indent_in_the_states_agda2_mode_has_them() {
    let (mut ed, buffer, _) = editor_with("f x = y\n");
    let scratch = ed.create_buffer("*scratch-2*");
    assert_eq!(command_of(&ed, "TAB").as_deref(), Some("eri-indent"));
    assert_eq!(
        command_of(&ed, "S-TAB").as_deref(),
        Some("eri-indent-reverse")
    );
    ed.set_evil(true);
    ed.switch_to_buffer(buffer).unwrap();
    assert_ne!(command_of(&ed, "TAB").as_deref(), Some("eri-indent"));
    assert_eq!(
        command_of(&ed, "S-TAB").as_deref(),
        Some("eri-indent-reverse")
    );
    keys(&mut ed, "i");
    assert_eq!(command_of(&ed, "TAB").as_deref(), Some("eri-indent"));
    assert_eq!(
        command_of(&ed, "S-TAB").as_deref(),
        Some("eri-indent-reverse")
    );
    keys(&mut ed, "ESC");
    // Not in other buffers.
    ed.set_evil(false);
    ed.switch_to_buffer(scratch).unwrap();
    assert_ne!(command_of(&ed, "TAB").as_deref(), Some("eri-indent"));
    assert_ne!(
        command_of(&ed, "S-TAB").as_deref(),
        Some("eri-indent-reverse")
    );
}

// spec: packages/agda#R71
#[test]
fn tab_cycles_the_indentation_and_keeps_point_in_the_text() {
    let (mut ed, buffer, _) = editor_with("foo = f a b\n  where\nx");
    let line = "foo = f a b\n  where\n".chars().count();
    ed.set_point(buffer, line).unwrap();
    // The points: 2 (where), 4 (two in from `where`), and 0 (foo), in that order.
    keys(&mut ed, "TAB");
    assert_eq!(text(&ed, buffer), "foo = f a b\n  where\n  x");
    assert_eq!(point(&ed, buffer), line + 2);
    keys(&mut ed, "TAB");
    assert_eq!(text(&ed, buffer), "foo = f a b\n  where\n    x");
    assert_eq!(point(&ed, buffer), line + 4);
    keys(&mut ed, "TAB");
    assert_eq!(text(&ed, buffer), "foo = f a b\n  where\nx");
    assert_eq!(point(&ed, buffer), line);
    // In reverse, from 0 the last point comes first.
    keys(&mut ed, "S-TAB");
    assert_eq!(text(&ed, buffer), "foo = f a b\n  where\n    x");
    // C-u TAB cycles in reverse too.
    keys(&mut ed, "C-u TAB");
    assert_eq!(text(&ed, buffer), "foo = f a b\n  where\n  x");
    // Point after the indentation stays on its character.
    ed.set_point(buffer, line + 3).unwrap();
    keys(&mut ed, "TAB");
    assert_eq!(text(&ed, buffer), "foo = f a b\n  where\n    x");
    assert_eq!(point(&ed, buffer), line + 5);
    // Each is one undo step.
    keys(&mut ed, "C-/");
    assert_eq!(text(&ed, buffer), "foo = f a b\n  where\n  x");
}

// spec: packages/agda#R72
#[test]
fn the_rest_of_the_buffer_is_commented_out_and_in_again() {
    let original = "module A where\n\nf : Set\nf = Set\n  where\n";
    let (mut ed, buffer, _) = editor_with(original);
    let line = "module A where\n\n".chars().count();
    ed.set_point(buffer, line + 2).unwrap();
    keys(&mut ed, "C-c C-x M-;");
    let commented = "module A where\n\n-- f : Set\n-- f = Set\n--   where\n";
    assert_eq!(text(&ed, buffer), commented);
    assert_eq!(point(&ed, buffer), line + 5);
    keys(&mut ed, "C-c C-x M-;");
    assert_eq!(text(&ed, buffer), original);
    assert_eq!(point(&ed, buffer), line + 2);
    keys(&mut ed, "C-/");
    assert_eq!(text(&ed, buffer), commented);
}

/// agda2-mode's `agda2-protect-goal-markers` deletes the overlay of a goal deleted whole.
// spec: packages/agda#R73
#[test]
fn a_goal_deleted_whole_goes_with_its_number() {
    let (mut ed, _, buffer) = crate::agda::loaded_tiny();
    let goals = ed.view().agda_goals(buffer);
    assert_eq!(goals.len(), 3);
    // `{!!}` of `id x = {!!}`, deleted a character at a time.
    ed.set_point(buffer, goals[1].start).unwrap();
    for _ in 0..3 {
        keys(&mut ed, "C-d");
    }
    assert_eq!(ed.view().agda_goals(buffer).len(), 3, "not yet whole");
    keys(&mut ed, "C-d");
    let numbers: Vec<u64> = ed.view().agda_goals(buffer).iter().map(|g| g.id).collect();
    assert_eq!(numbers, [0, 2]);
    assert!(ed
        .ranges(buffer)
        .iter()
        .filter(|r| &*r.owner == AGDA_GOAL_OWNER)
        .all(|r| r.start < r.end && r.after.as_deref() != Some("1")));
}

const FAKE_AGDA_INPUT: &str = r#"
(defcustom agda-input-tweak-all
  '(agda-input-compose (agda-input-prepend "\\") (agda-input-nonempty))
  "Doc.")

(defcustom agda-input-translations
  (let ((max-lisp-eval-depth 2800)) `(
  ("bN" . ("ℕ"))
  ))
  "Doc.")

(defcustom agda-input-user-translations nil "Doc.")
"#;

// spec: packages/agda#R74
#[test]
fn the_owners_translations_come_first_in_the_agda_input_method() {
    let mut ed = Editor::new();
    for package in crate::packages() {
        ed.register_package(edom_api::host::native(package));
    }
    ed.package_enable("edom-agda").unwrap();
    let fs = Arc::new(MemFs::new());
    fs.add_file("/opt/agda/emacs-mode/agda2.el", "");
    fs.add_file("/opt/agda/emacs-mode/agda-input.el", FAKE_AGDA_INPUT);
    ed.set_file_system(fs);
    let processes = Arc::new(MemProcesses::new());
    processes.program("agda", |command| {
        if command.args == ["--emacs-mode", "locate"] {
            edom_core::FakeRun::prints("/opt/agda/emacs-mode/agda2.el\n")
        } else {
            edom_core::FakeRun::fails(1, "unexpected")
        }
    });
    ed.set_process_runner(processes);
    // As an init file's (setopt agda-input-user-translations '(("bN" . ("𝔹")) ...)).
    let pair = |key: &str, translations: &[&str]| {
        let mut items = vec![Value::Str(key.into())];
        items.extend(translations.iter().map(|t| Value::Str((*t).into())));
        Value::List(items)
    };
    ed.package_set(
        "edom-agda",
        "input-user-translations",
        Value::List(vec![pair("bN", &["𝔹"]), pair("ok", &["✓", "✔"])]),
    )
    .unwrap();
    ed.input_table_load();
    wait_until(&mut ed, "the input table", |ed| !ed.input_table_loading());
    let table = ed.input_table_of(AGDA).expect("the table");
    assert_eq!(table.lookup("\\bN").unwrap().translations, ["𝔹", "ℕ"]);
    assert_eq!(table.lookup("\\ok").unwrap().translations, ["✓", "✔"]);
    // The name agda-input.el's users set.
    assert_eq!(
        ed.split_setting_name("agda-input-user-translations"),
        ("edom-agda", "input-user-translations")
    );
}

/// The arguments of each Agda started, in order.
type Started = Arc<Mutex<Vec<Vec<String>>>>;

/// The fake Agda for the arguments: it records each command line it is started with and
/// each line sent to it, and answers nothing.
fn recording_agda() -> (Arc<MemProcesses>, Started, Arc<Mutex<Vec<String>>>) {
    let processes = Arc::new(MemProcesses::new());
    let started: Started = Arc::default();
    let sent: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = started.clone();
    let lines = sent.clone();
    processes.piped_program("agda", move |command| {
        log.lock().unwrap().push(command.args.clone());
        let lines = lines.clone();
        FakePiped::new(move |input| {
            lines
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(input).into_owned());
            FakePipeReply::default()
        })
    });
    (processes, started, sent)
}

/// agda2-mode starts Agda with `(cons "--interaction" agda2-program-args)` and sends the
/// arguments again in every `Cmd_load`, as `(agda2-list-quote agda2-program-args)`.
// spec: packages/agda#R75, packages/agda#R24
#[test]
fn the_owners_arguments_follow_agdas_own_and_go_with_each_load() {
    let (mut ed, _, _) = editor_with("module A where\n");
    let (processes, started, sent) = recording_agda();
    ed.set_process_runner(processes);
    // As (setopt agda2-program-args '("-j8" "--include-path=../lib")).
    ed.package_set(
        "edom-agda",
        "program-args",
        Value::List(vec![
            Value::Str("-j8".into()),
            Value::Str("--include-path=../lib".into()),
        ]),
    )
    .unwrap();
    keys(&mut ed, "C-c C-l");
    let args = started.lock().unwrap().clone();
    assert_eq!(args.len(), 1, "{:?}", ed.message());
    assert_eq!(args[0], ["--interaction", "-j8", "--include-path=../lib"]);
    wait_until(&mut ed, "the load sent", |_| {
        !sent.lock().unwrap().is_empty()
    });
    let line = sent.lock().unwrap()[0].clone();
    assert!(
        line.ends_with("(Cmd_load \"/proj/A.agda\" [\"-j8\", \"--include-path=../lib\"])\n"),
        "{line}"
    );
    // Unset, Agda's own argument alone, and an empty list.
    keys(&mut ed, "C-c C-x C-r");
    ed.package_set("edom-agda", "program-args", Value::nil())
        .unwrap();
    keys(&mut ed, "C-c C-l");
    let args = started.lock().unwrap().clone();
    assert_eq!(args.len(), 2);
    assert_eq!(args[1], ["--interaction"]);
    wait_until(&mut ed, "the second load sent", |_| {
        sent.lock().unwrap().len() > 1
    });
    let line = sent.lock().unwrap()[1].clone();
    assert!(line.ends_with("(Cmd_load \"/proj/A.agda\" [])\n"), "{line}");
    // agda2-mode's name for it.
    assert_eq!(
        ed.split_setting_name("agda2-program-args"),
        ("edom-agda", "program-args")
    );
    // What Agda is told is the owner's to say: a guarded package cannot set it.
    let refused = ed.with_principal(
        edom_core::principal::Principal::Package("evil".to_owned()),
        |ed| {
            ed.package_set(
                "edom-agda",
                "program-args",
                Value::List(vec![Value::Str("--allow-exec".into())]),
            )
        },
    );
    assert!(refused.is_err(), "{refused:?}");
}

/// The first absolute directory of `PATH`, where the package looks first.
fn first_path_dir() -> std::path::PathBuf {
    let path = std::env::var_os("PATH").expect("a PATH");
    std::env::split_paths(&path)
        .find(|d| d.is_absolute())
        .expect("an absolute directory on PATH")
}

// spec: packages/agda#R76
#[test]
fn the_versions_offered_are_the_agda_programs_on_path() {
    let (mut ed, buffer, fs) = editor_with("module A where\n");
    let dir = first_path_dir();
    for (name, mode) in [
        ("agda-2.6.4", 0o755),
        ("agda-mode", 0o755),
        ("agda-fast", 0o644),
        ("agda", 0o755),
        ("other", 0o755),
    ] {
        let file = dir.join(name);
        fs.add_file(&file, "");
        fs.set_mode(&file, mode);
    }
    keys(&mut ed, "C-c C-x C-s");
    let offered: Vec<String> = ed
        .minibuffer()
        .expect("the version is read")
        .candidates()
        .iter()
        .map(|c| c.text.clone())
        .collect();
    // agda2-mode's agda2-get-agda-program-versions: every executable agda-*, agda-mode's
    // too; not one that cannot be run.
    assert_eq!(offered, ["2.6.4", "mode"]);
    // Another program than the current one: the owner is told how, with the line in the
    // kill ring; the package cannot set it.
    type_str(&mut ed, "agda-2.6.4");
    keys(&mut ed, "RET");
    let message = ed.message().unwrap_or_default().to_owned();
    assert!(
        message.contains("Only the owner sets the program"),
        "{message}"
    );
    assert!(
        message.contains("(setopt edom-agda-program-name \"agda-2.6.4\")"),
        "{message}"
    );
    assert_eq!(
        ed.setting::<String>("edom-agda-program-name").as_deref(),
        Some("agda")
    );
    // One not on PATH.
    keys(&mut ed, "C-c C-x C-s");
    type_str(&mut ed, "9.9");
    keys(&mut ed, "RET");
    let message = ed.message().unwrap_or_default().to_owned();
    assert!(message.ends_with("Could not find agda-9.9"), "{message}");
    // The current one: Agda stops, to start again with the next command.
    let (processes, started, _) = recording_agda();
    ed.set_process_runner(processes);
    keys(&mut ed, "C-c C-l");
    assert!(ed.view().agda_running());
    keys(&mut ed, "C-c C-x C-s");
    keys(&mut ed, "RET");
    assert!(!ed.view().agda_running(), "{:?}", ed.message());
    assert_eq!(
        ed.message(),
        Some("Agda is agda; the next command starts it again")
    );
    assert_eq!(started.lock().unwrap().len(), 1);
    assert_eq!(ed.current_buffer(), buffer);
}

/// What `C-u` makes each command send, as agda2-mode's commands read their prefix
/// argument: give with force, refine to a pattern-matching lambda, the normalisation of
/// auto and the goal queries, and showing or hiding arguments.
// spec: packages/agda#R77, packages/agda#R9, packages/agda#R45
#[test]
fn prefix_arguments_choose_what_agda2_mode_sends() {
    let (mut ed, sent, buffer) = crate::agda::loaded_tiny();
    let goals = ed.view().agda_goals(buffer);
    ed.set_point(buffer, goals[1].start + 2).unwrap();
    type_str(&mut ed, "x");
    let goals = ed.view().agda_goals(buffer);
    for (goal, key, expected) in [
        (1, "C-u C-c C-SPC", "(Cmd_give WithForce 1 "),
        (1, "C-c C-SPC", "(Cmd_give WithoutForce 1 "),
        (1, "C-u C-c C-r", "(Cmd_refine_or_intro True 1 "),
        (1, "C-c C-r", "(Cmd_refine_or_intro False 1 "),
        (0, "C-c C-a", "(Cmd_autoOne AsIs 0 "),
        (0, "C-u C-c C-a", "(Cmd_autoOne Simplified 0 "),
        (0, "C-u C-u C-c C-a", "(Cmd_autoOne Normalised 0 "),
        (0, "C-u C-u C-u C-c C-a", "(Cmd_autoOne HeadNormal 0 "),
        (0, "C-c C-,", "(Cmd_goal_type_context Simplified 0 "),
        (0, "C-u C-c C-,", "(Cmd_goal_type_context Instantiated 0 "),
        (1, "C-u C-c C-h", "(Cmd_helper_function Simplified 1 "),
        (0, "C-c C-x C-h", "(ToggleImplicitArgs)"),
        (0, "C-u C-c C-x C-h", "(ShowImplicitArgs False)"),
        (0, "C-u 1 C-c C-x C-h", "(ShowImplicitArgs True)"),
        (0, "C-u C-c C-x C-i", "(ShowIrrelevantArgs False)"),
        (0, "C-u 2 C-c C-x C-i", "(ShowIrrelevantArgs True)"),
    ] {
        let goal = goals.iter().find(|g| g.id == goal).unwrap();
        ed.set_point(buffer, goal.start + 2).unwrap();
        let before = sent.lock().unwrap().len();
        keys(&mut ed, key);
        // The fake Agda reads what is sent on a thread of its own.
        wait_until(&mut ed, key, |_| sent.lock().unwrap().len() > before);
        let lines = sent.lock().unwrap().clone();
        assert_eq!(lines.len(), before + 1, "{key}");
        assert!(lines[before].contains(expected), "{key}: {}", lines[before]);
        // A new Agda for the next one, so that what this one answers changes nothing.
        keys(&mut ed, "C-c C-x C-r");
    }
}

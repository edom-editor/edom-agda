//! Beyond agda2-mode's protocol (spec/packages/agda R80 to R89): the information buffer
//! drawn and followed, the menus, compiling, the highlighting level, Agda's status and
//! progress in the mode line, the goals panel, and the keys the README and `C-h m` list.
//! Against sessions recorded from Agda 2.9.0 (`fixtures/agda/{tiny,error,features}.*`):
//! `features` loads `Feat.agda`, which imports `FeatB`, which imports `FeatC`, at the
//! `Interactive` level.

use edom_api::host::Host;
use std::path::Path;
use std::sync::{Arc, Mutex};

use edom_agda::{Agda, AGDA_INFO_OWNER};
use edom_core::{BufferId, Editor, FakePipeReply, FakePiped, MemFs, MemProcesses, Value};
use edom_test_support::{char_at, keys, type_str};

use crate::transcript::{transcript, PROMPT};
use crate::workspaces::{idle, wait_until};

const FEAT: &str = "module Feat where

open import FeatB

four : ℕ
four = double (suc (suc zero))

half : ℕ → ℕ
half n = ?

id : {A : Set} → A → A
id x = {! !}
";

const ERR: &str = "module Err where

data ℕ : Set where
  zero : ℕ
  suc  : ℕ → ℕ

postulate

x : ℕ
x = suc
";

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

struct Fixture {
    ed: Editor,
    buffer: BufferId,
    /// The lines sent to Agda.
    sent: Arc<Mutex<Vec<String>>>,
}

/// `/proj/FILE` (with `text`) open in a trusted directory, Agda replaying the session
/// `name` recorded from `agda`, `@TMP@` its temporary directory.
fn session(name: &str, file: &str, text: &str) -> Fixture {
    let mut ed = Editor::new();
    ed.register_package(edom_api::host::native(edom_lsp::package()));
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda").unwrap();
    let fs = Arc::new(MemFs::new());
    let path = format!("/proj/{file}");
    fs.add_file(&path, text);
    let recorded = transcript("agda", name);
    recorded.add_files(&fs);
    ed.set_file_system(fs);
    let processes = Arc::new(MemProcesses::new());
    let sent: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = sent.clone();
    processes.piped_program("agda", move |_| recorded.replay(Some(log.clone())));
    ed.set_process_runner(processes);
    ed.trust_directory(Path::new("/proj"), false).unwrap();
    let buffer = ed.open_file(&path).unwrap();
    Fixture { ed, buffer, sent }
}

/// `/proj/Feat.agda` open, Agda scripted by `answer` (each line sent, its answer).
fn scripted(answer: impl Fn(&str) -> String + Send + Sync + 'static) -> Fixture {
    let mut ed = Editor::new();
    ed.register_package(edom_api::host::native(edom_lsp::package()));
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda").unwrap();
    let fs = Arc::new(MemFs::new());
    fs.add_file("/proj/Feat.agda", FEAT);
    ed.set_file_system(fs);
    let processes = Arc::new(MemProcesses::new());
    let sent: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = sent.clone();
    let answer = Arc::new(answer);
    processes.piped_program("agda", move |_| {
        let log = log.clone();
        let answer = answer.clone();
        let mut piped = FakePiped::new(move |input| {
            let line = String::from_utf8_lossy(input).into_owned();
            log.lock().unwrap().push(line.clone());
            FakePipeReply {
                stdout: answer(&line).into_bytes(),
                ..FakePipeReply::default()
            }
        });
        piped.start = PROMPT.as_bytes().to_vec();
        piped
    });
    ed.set_process_runner(processes);
    ed.trust_directory(Path::new("/proj"), false).unwrap();
    let buffer = ed.open_file("/proj/Feat.agda").unwrap();
    Fixture { ed, buffer, sent }
}

fn sent(fixture: &Fixture) -> Vec<String> {
    fixture.sent.lock().unwrap().clone()
}

/// The recorded lines of session `name`, with `/proj` as it is.
fn recorded_in(name: &str) -> Vec<String> {
    transcript("agda", name).sent
}

fn info_text(ed: &Editor) -> String {
    ed.view()
        .agda_info_buffer()
        .and_then(|b| ed.buffer(b))
        .map(|b| b.text())
        .unwrap_or_default()
}

/// What segment `name` shows in `buffer`'s mode line.
fn segment(ed: &Editor, buffer: BufferId, name: &str) -> Vec<String> {
    ed.mode_line_segments(buffer)
        .into_iter()
        .filter(|s| s.name == name)
        .map(|s| s.text.text)
        .collect()
}

fn load(ed: &mut Editor) {
    keys(ed, "C-c C-l");
    wait_until(ed, "the load", 10, idle);
}

/// Select the window showing the information buffer.
fn into_info(ed: &mut Editor) -> BufferId {
    let info = ed.view().agda_info_buffer().unwrap();
    let window = ed.buffer_windows(info)[0];
    ed.select_window(window).unwrap();
    info
}

// spec: packages/agda#R80
#[test]
fn the_information_buffer_is_drawn_with_agdas_annotations_under_its_title() {
    let Fixture { mut ed, .. } = session("tiny", "Tiny.agda", TINY);
    load(&mut ed);
    let info = ed.view().agda_info_buffer().unwrap();
    assert_eq!(info_text(&ed), "?0 : ℕ\n?1 : A\n?2 : ℕ\n");
    assert_eq!(segment(&ed, info, "agda-info-title"), ["*All Goals*"]);
    let faces: Vec<(usize, usize, String)> = ed
        .ranges(info)
        .iter()
        .filter(|r| &*r.owner == AGDA_INFO_OWNER)
        .map(|r| (r.start, r.end, r.face.as_deref().unwrap_or("").to_owned()))
        .collect();
    // `?0 : ℕ`: the `?` a symbol, `ℕ` a function (Agda's aspect for a data type's name
    // given by `data`, here), `A` bound.
    assert!(
        faces.contains(&(0, 1, "agda-symbol".to_owned())),
        "{faces:?}"
    );
    assert!(
        faces.contains(&(5, 6, "agda-function".to_owned())),
        "{faces:?}"
    );
    assert!(
        faces.contains(&(12, 13, "agda-bound".to_owned())),
        "{faces:?}"
    );
    // In no other buffer's mode line.
    let file = ed.find_buffer("Tiny.agda").unwrap_or(info);
    if file != info {
        assert!(segment(&ed, file, "agda-info-title").is_empty());
    }
}

// spec: packages/agda#R81
#[test]
fn a_name_in_the_information_buffer_goes_to_its_definition() {
    let Fixture { mut ed, buffer, .. } = session("tiny", "Tiny.agda", TINY);
    load(&mut ed);
    let info = into_info(&mut ed);
    // On the `ℕ` of `?0 : ℕ`: Agda's site is offset 25 of Tiny.agda.
    ed.set_point(info, 5).unwrap();
    keys(&mut ed, "RET");
    assert_eq!(ed.current_buffer(), buffer);
    assert_eq!(ed.buffer(buffer).unwrap().point(), 24);
    let text = ed.buffer(buffer).unwrap().text();
    assert_eq!(char_at(&text, "ℕ : Set", 0, 0), 24);
    // The information window still shows the information.
    assert!(!ed.buffer_windows(info).is_empty());
    // M-. there too, and g d in evil's normal state.
    let info = into_info(&mut ed);
    ed.set_point(info, 19).unwrap();
    keys(&mut ed, "M-.");
    assert_eq!(ed.current_buffer(), buffer);
    // Nothing to follow: said.
    let info = into_info(&mut ed);
    ed.set_point(info, 3).unwrap();
    keys(&mut ed, "RET");
    assert_eq!(ed.current_buffer(), info);
    assert!(ed
        .message()
        .is_some_and(|m| m.ends_with("No definition or place named here")));
}

// spec: packages/agda#R81
#[test]
fn a_place_agda_names_in_its_answer_is_gone_to() {
    let Fixture { mut ed, buffer, .. } = session("error", "Err.agda", ERR);
    load(&mut ed);
    let info = into_info(&mut ed);
    let text = info_text(&ed);
    // `/proj/Err.agda:10.5-8: error: [UnequalTypes]`, the second line.
    let at = char_at(&text, "/proj/Err.agda:10.5-8", 0, 3);
    ed.set_point(info, at).unwrap();
    keys(&mut ed, "RET");
    assert_eq!(ed.current_buffer(), buffer);
    let file = ed.buffer(buffer).unwrap().text();
    assert_eq!(
        ed.buffer(buffer).unwrap().point(),
        char_at(&file, "x = suc", 0, 4)
    );
}

// spec: packages/agda#R82
#[test]
fn compile_sends_the_backend_set_or_asked_for() {
    let mut fixture = session("features", "Feat.agda", FEAT);
    let recorded = recorded_in("features");
    // The backend asked for, agda2-mode's prompt and list.
    keys(&mut fixture.ed, "C-c C-x C-c");
    assert_eq!(
        fixture.ed.minibuffer().map(|m| m.prompt().to_owned()),
        Some("Backend: ".to_owned())
    );
    type_str(&mut fixture.ed, "HTML");
    keys(&mut fixture.ed, "RET");
    wait_until(&mut fixture.ed, "the compile", 10, idle);
    // Recorded with a load first; the replay answers the compile with the load's reply.
    assert_eq!(sent(&fixture)[0], recorded[4]);
    // The setting (agda2-backend's alias), and the payload asked for at the top level.
    fixture
        .ed
        .api()
        .set_setting("agda2-backend", Value::Str("HTML".to_owned()))
        .unwrap();
    fixture
        .ed
        .api()
        .set_setting(
            "edom-agda-backend-default-payload",
            Value::Str("payload".to_owned()),
        )
        .unwrap();
    fixture.ed.set_point(fixture.buffer, 0).unwrap();
    keys(&mut fixture.ed, "C-c C-i");
    wait_until(&mut fixture.ed, "the backend command", 10, idle);
    assert_eq!(sent(&fixture)[1], recorded[5]);
    // A name that is not one word is refused.
    fixture
        .ed
        .api()
        .set_setting(
            "edom-agda-backend",
            Value::Str("HTML) (Cmd_exit".to_owned()),
        )
        .unwrap();
    keys(&mut fixture.ed, "C-c C-x C-c");
    assert!(fixture
        .ed
        .message()
        .is_some_and(|m| m.ends_with("Not a backend's name: HTML) (Cmd_exit")));
    assert_eq!(sent(&fixture).len(), 2);
}

// spec: packages/agda#R82
#[test]
fn the_backend_command_in_a_goal_sends_the_goal() {
    let mut fixture = session("features", "Feat.agda", FEAT);
    let recorded = recorded_in("features");
    load(&mut fixture.ed);
    for (setting, value) in [
        ("edom-agda-backend", "HTML"),
        ("agda2-backend-default-payload", "payload"),
    ] {
        fixture
            .ed
            .api()
            .set_setting(setting, Value::Str(value.to_owned()))
            .unwrap();
    }
    let goal = fixture.ed.view().agda_goals(fixture.buffer)[0];
    fixture
        .ed
        .set_point(fixture.buffer, goal.start + 2)
        .unwrap();
    keys(&mut fixture.ed, "C-c C-i");
    wait_until(&mut fixture.ed, "the backend command", 10, idle);
    assert_eq!(sent(&fixture)[1], recorded[6]);
}

// spec: packages/agda#R84, packages/agda#R85
#[test]
fn interactive_highlighting_comes_while_agda_checks_and_goes_when_it_is_done() {
    let mut fixture = session("features", "Feat.agda", FEAT);
    fixture
        .ed
        .api()
        .set_setting(
            "agda2-highlight-level",
            Value::Str("interactive".to_owned()),
        )
        .unwrap();
    load(&mut fixture.ed);
    assert_eq!(sent(&fixture)[0], recorded_in("features")[0]);
    let ranges = fixture.ed.ranges(fixture.buffer);
    // Agda's own highlighting is there; what it highlighted as being checked is gone, as
    // Agda took each `typechecks` away with an annotation of no aspects.
    assert!(ranges
        .iter()
        .any(|r| r.face.as_deref() == Some("agda-keyword")));
    let checking: Vec<_> = ranges
        .iter()
        .filter(|r| r.face.as_deref() == Some("agda-typechecks"))
        .map(|r| (r.start, r.end))
        .collect();
    assert!(checking.is_empty(), "{checking:?}");
    // `none`: the commands that highlight say None.
    fixture
        .ed
        .api()
        .set_setting("edom-agda-highlight-level", Value::Str("none".to_owned()))
        .unwrap();
    load(&mut fixture.ed);
    assert!(sent(&fixture)[1].starts_with("IOTCM \"/proj/Feat.agda\" None Indirect (Cmd_load"));
}

/// The ranges Agda's highlighting leaves of `(start end aspects)` items, in order.
// spec: packages/agda#R85
#[test]
fn an_annotation_without_aspects_takes_away_what_is_under_it() {
    let lines = [
        "(agda2-highlight-add-annotations 'nil '(1 13 (keyword)) '(20 30 (function)))",
        "(agda2-highlight-add-annotations 'nil '(5 25 (typechecks)))",
        "(agda2-highlight-add-annotations 'nil '(8 22 () t))",
    ];
    let reply: String = lines.iter().map(|l| format!("{l}\n")).collect::<String>() + PROMPT;
    let mut fixture = scripted(move |_| reply.clone());
    load(&mut fixture.ed);
    let mut ranges: Vec<(usize, usize, String)> = fixture
        .ed
        .ranges(fixture.buffer)
        .iter()
        .filter(|r| &*r.owner == edom_agda::AGDA_HIGHLIGHT_OWNER)
        .map(|r| (r.start, r.end, r.face.as_deref().unwrap_or("").to_owned()))
        .collect();
    ranges.sort();
    assert_eq!(
        ranges,
        [
            (0, 7, "agda-keyword".to_owned()),
            (4, 7, "agda-typechecks".to_owned()),
            (21, 24, "agda-typechecks".to_owned()),
            (21, 29, "agda-function".to_owned()),
        ]
    );
}

// spec: packages/agda#R86
#[test]
fn agdas_status_is_in_the_files_mode_line() {
    let mut fixture = session("features", "Feat.agda", FEAT);
    load(&mut fixture.ed);
    assert!(segment(&fixture.ed, fixture.buffer, "agda-status").is_empty());
    keys(&mut fixture.ed, "C-c C-?");
    wait_until(&mut fixture.ed, "the goals", 10, idle);
    keys(&mut fixture.ed, "C-c C-x C-h");
    wait_until(&mut fixture.ed, "the toggle", 10, idle);
    assert_eq!(
        segment(&fixture.ed, fixture.buffer, "agda-status"),
        ["ShowImplicit"]
    );
    let info = fixture.ed.view().agda_info_buffer().unwrap();
    assert!(segment(&fixture.ed, info, "agda-status").is_empty());
}

// spec: packages/agda#R87
#[test]
fn the_modules_checked_show_while_agda_loads_and_a_cancel_aborts() {
    // The load's running information, and no prompt: Agda is still at it.
    let mut fixture = scripted(|line| {
        if line.contains("Cmd_abort") {
            return format!("(agda2-abort-done)\n{PROMPT}{PROMPT}");
        }
        [
            r#"(agda2-info-action "*Type-checking*" "" nil)"#,
            r#"(agda2-info-action "*Type-checking*" "Checking Feat (/proj/Feat.agda)." t)"#,
            r#"(agda2-info-action "*Type-checking*" " Checking FeatB (/proj/FeatB.agda)." t)"#,
            r#"(agda2-info-action "*Type-checking*" "  Checking FeatC (/proj/FeatC.agda)." t)"#,
            r#"(agda2-info-action "*Type-checking*" " Checking FeatD (/proj/FeatD.agda)." t)"#,
        ]
        .iter()
        .map(|l| format!("{l}\n"))
        .collect()
    });
    keys(&mut fixture.ed, "C-c C-l");
    let buffer = fixture.buffer;
    wait_until(&mut fixture.ed, "the running information", 10, |ed| {
        ed.buffer_job(buffer)
            .is_some_and(|j| j.text.contains("FeatD"))
    });
    assert_eq!(
        fixture.ed.buffer_job(buffer).unwrap().text,
        "checking FeatD (2 done)"
    );
    let reporters = fixture.ed.progress_reporters();
    assert_eq!(reporters.len(), 1);
    assert_eq!(reporters[0].message, "Agda: checking FeatD (2 done)");
    // Cancelled from edom's progress list: Agda is asked to abort.
    assert!(fixture.ed.cancel_progress(reporters[0].id));
    wait_until(&mut fixture.ed, "the abort", 10, idle);
    assert!(sent(&fixture)[1].contains("Cmd_abort"));
    assert!(fixture.ed.progress_reporters().is_empty());
    assert_eq!(fixture.ed.buffer_job(buffer), None);
}

// spec: packages/agda#R89
#[test]
fn the_goal_menu_and_the_main_menu_are_agda2_modes() {
    let mut fixture = session("features", "Feat.agda", FEAT);
    // Outside a goal there is no goal menu.
    fixture.ed.run_command("agda2-popup-menu-3", None);
    assert_eq!(fixture.ed.transient_menu(), None);
    load(&mut fixture.ed);
    let goal = fixture.ed.view().agda_goals(fixture.buffer)[0];
    fixture
        .ed
        .set_point(fixture.buffer, goal.start + 2)
        .unwrap();
    fixture.ed.run_command("agda2-popup-menu-3", None);
    assert_eq!(fixture.ed.transient_menu(), Some(edom_agda::AGDA_GOAL_MENU));
    keys(&mut fixture.ed, "q");
    fixture.ed.run_command("agda2-menu", None);
    assert_eq!(fixture.ed.transient_menu(), Some(edom_agda::AGDA_MENU));
    // A key of the menu runs its command in the file: `?` shows the goals.
    keys(&mut fixture.ed, "?");
    wait_until(&mut fixture.ed, "the goals", 10, idle);
    assert!(sent(&fixture)[1].contains("(Cmd_metas AsIs)"));
    // Every entry names a command the editor has, agda2-mode's description beside it.
    for (_, desc, command) in edom_agda::GOAL_ENTRIES
        .iter()
        .chain(edom_agda::MAIN_ENTRIES)
    {
        assert!(fixture.ed.command(command).is_some(), "{command} ({desc})");
    }
}

/// Open the goals panel from the file and wait until it lists what Agda says.
fn open_panel(ed: &mut Editor, buffer: BufferId) -> BufferId {
    ed.switch_to_buffer(buffer).unwrap();
    ed.run_command("edom-agda-goals-panel", None);
    ed.find_buffer(edom_agda::AGDA_GOALS_BUFFER).unwrap()
}

// spec: packages/agda#R88, packages/agda#R83, packages/agda#R86
#[test]
fn the_goals_panel_lists_the_goals_and_keeps_them_current() {
    let mut fixture = session("features", "Feat.agda", FEAT);
    load(&mut fixture.ed);
    let buffer = fixture.buffer;
    let panel = open_panel(&mut fixture.ed, buffer);
    // At once what the load listed; then, asked as C-c C-? asks, what Agda says now.
    assert_eq!(fixture.ed.buffer(panel).unwrap().text(), "?0 : ℕ\n?1 : A\n");
    assert_eq!(
        segment(&fixture.ed, panel, "agda-goals-file"),
        ["Feat.agda *All Goals*"]
    );
    let log = fixture.sent.clone();
    wait_until(&mut fixture.ed, "the panel's request", 10, |_| {
        log.lock().unwrap().len() == 2
    });
    // The owner's command goes at once, while Agda answers the panel.
    keys(&mut fixture.ed, "C-c C-x C-h");
    assert_ne!(
        fixture.ed.message(),
        Some("Agda has not finished the last command (agda2-abort stops it, agda2-restart starts Agda again)")
    );
    wait_until(&mut fixture.ed, "the toggle", 10, |ed| {
        idle(ed) && segment(ed, buffer, "agda-status") == ["ShowImplicit"]
    });
    // Its status changed how goals show: the panel asks again, once Agda is idle.
    wait_until(&mut fixture.ed, "the second request", 10, |_| {
        log.lock().unwrap().len() == 4
    });
    let recorded = recorded_in("features");
    // As recorded, but for the load, recorded at the Interactive level.
    assert_eq!(sent(&fixture)[1..], recorded[1..4]);
    // The panel's answers never went to the information buffer: it still shows the load's.
    let info = fixture.ed.view().agda_info_buffer().unwrap();
    assert_eq!(
        segment(&fixture.ed, info, "agda-info-title"),
        ["*All Goals*"]
    );
    // Drawn with Agda's annotations, as the information buffer is.
    assert!(fixture
        .ed
        .ranges(panel)
        .iter()
        .any(|r| &*r.owner == AGDA_INFO_OWNER && r.face.as_deref() == Some("agda-function")));
    // RET on `?1` goes to that goal in the file.
    let window = fixture.ed.buffer_windows(panel)[0];
    fixture.ed.select_window(window).unwrap();
    fixture.ed.set_point(panel, 7).unwrap();
    keys(&mut fixture.ed, "RET");
    assert_eq!(fixture.ed.current_buffer(), buffer);
    let goal = fixture.ed.view().agda_goals(buffer)[1];
    assert_eq!(fixture.ed.buffer(buffer).unwrap().point(), goal.start + 2);
    // The command again hides it.
    fixture.ed.run_command("edom-agda-goals-panel", None);
    assert!(fixture.ed.buffer_windows(panel).is_empty());
}

/// The README's table of keys and `C-h m` in an Agda buffer say the same, and both are
/// what the keys do: every key of the package's layers is in the README, bound as it says.
// spec: packages/agda#R89
#[test]
fn the_readmes_keys_are_the_keys() {
    let readme =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md")).unwrap();
    let mut table: Vec<(String, String)> = Vec::new();
    for row in readme.lines().filter(|l| l.starts_with("| `")) {
        let cells: Vec<&str> = row.split(" | ").collect();
        let ticked = |cell: &str| -> Vec<String> {
            cell.split('`')
                .skip(1)
                .step_by(2)
                .map(str::to_owned)
                .collect()
        };
        let keys = ticked(cells[0].trim_start_matches("| "));
        let commands = ticked(cells[1]);
        for (i, key) in keys.iter().enumerate() {
            let command = commands.get(i).or(commands.last()).unwrap();
            table.push((key.clone(), command.clone()));
        }
    }
    let layers = [
        "agda",
        "agda/normal",
        "agda/insert",
        "agda/emacs",
        "agda2-info-mode-map",
        "agda2-info-mode-map/normal",
        "agda-goals-mode-map",
        "agda-goals-mode-map/normal",
    ];
    let mut ed = Editor::new();
    ed.register_package(edom_api::host::native(edom_lsp::package()));
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda").unwrap();
    let mut missing = Vec::new();
    for layer in layers {
        for (key, command) in ed.layer_bindings(layer).unwrap() {
            let key = key.to_string();
            if !table.iter().any(|(k, c)| *k == key && *c == command) {
                missing.push(format!("{layer}: {key} {command}"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "not in the README's table: {missing:#?}"
    );
    // And nothing in the table that is not bound so.
    for (key, command) in &table {
        let bound = layers.iter().any(|layer| {
            ed.layer_bindings(layer)
                .unwrap()
                .iter()
                .any(|(k, c)| k.to_string() == *key && c == command)
        });
        assert!(bound, "the README says {key} runs {command}");
    }
    // C-h m in an Agda buffer lists them.
    let fs = Arc::new(MemFs::new());
    fs.add_file("/proj/Feat.agda", FEAT);
    ed.set_file_system(fs);
    let buffer = ed.open_file("/proj/Feat.agda").unwrap();
    let page = ed.describe_mode_page(buffer);
    for (key, command) in ed.layer_bindings("agda").unwrap() {
        let key = key.to_string();
        assert!(
            page.text().lines().any(|l| {
                let l = l.trim();
                l.starts_with(&key) && l[key.len()..].trim() == command
            }),
            "C-h m lacks {key} {command}: {}",
            page.text()
        );
    }
}

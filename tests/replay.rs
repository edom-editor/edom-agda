//! What Agda says, shown as agda2-mode shows it (spec/packages/agda R18): every session
//! recorded from `agda --interaction` (Agda 2.9.0) and `ragda --interaction`
//! (`fixtures/{agda,ragda}/*.out`) is replayed reply by reply, and after each the
//! information buffer holds what agda2-mode's `agda2-info-action` makes of the same
//! lines: the title Agda sent, then the TEXT Agda sent, byte for byte, with Agda's
//! annotations at their places in it.
//!
//! The expected buffer is worked out here from the recorded lines alone, read with the
//! core's Lisp reader and not with the package's.
//!
//! `fixtures/ragda/rich.*` is ragda run with `--rich-messages` (R90 to R92): a type
//! mismatch, a load's goals, a goal with its context, and `*All Goals*`.

use std::path::Path;
use std::sync::Arc;

use edom_api::host::Host;
use edom_core::elisp_data::{read_all, string, unquote, Sexp};
use edom_core::{Editor, MemFs, MemProcesses};

use edom_agda::{Agda, AGDA_INFO_OWNER};
use edom_core::BufferId;
use edom_test_support::keys;

use crate::transcript::transcript;
use crate::workspaces::{idle, wait_until};

/// The recorded sessions: the program, the scenario and its file.
const SESSIONS: &[(&str, &str, &str)] = &[
    ("agda", "tiny", "Tiny.agda"),
    ("agda", "error", "Err.agda"),
    ("agda", "cubical", "Cub.agda"),
    ("agda", "commands", "Cmds.agda"),
    ("agda", "features", "Feat.agda"),
    ("ragda", "tiny", "Tiny.agda"),
    ("ragda", "error", "Err.agda"),
    ("ragda", "cubical", "Cub.agda"),
    ("ragda", "commands", "Cmds.agda"),
    ("ragda", "features", "Feat.agda"),
    ("ragda", "rich", "Rich.agda"),
];

/// An `agda2-info-action` (or `-and-copy`) line: its title, text, append flag, whether it
/// copies, and the ranges of its annotations.
struct Info {
    title: String,
    text: String,
    append: bool,
    copy: bool,
    ranges: Vec<(usize, usize)>,
}

fn info(line: &str) -> Option<Info> {
    let form = read_all(line).ok()?.pop()?;
    let Sexp::List(items, None) = form else {
        return None;
    };
    let copy = match items.first()?.sym()? {
        "agda2-info-action" => false,
        "agda2-info-action-and-copy" => true,
        _ => return None,
    };
    let ranges = items[4..]
        .iter()
        .filter_map(|a| match unquote(a) {
            Sexp::List(a, _) => match (&a[0], &a[1]) {
                (Sexp::Int(s), Sexp::Int(e)) => Some((*s as usize, *e as usize)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    Some(Info {
        title: string(&items[1])?,
        text: string(&items[2])?,
        append: items[3].sym() == Some("t"),
        copy,
        ranges,
    })
}

/// The information buffer, its title and the ranges of its annotations after agda2-mode's
/// `agda2-info-action` ran on `info`: the title first, as its mode line.
fn after(shown: &mut (String, String, Vec<(usize, usize)>), info: &Info) {
    let (title, body, ranges) = shown;
    let offset = if info.append { body.chars().count() } else { 0 };
    if !info.append {
        body.clear();
        ranges.clear();
    }
    if !info.text.is_empty() {
        body.push_str(&info.text);
        body.push('\n');
    }
    ranges.extend(info.ranges.iter().map(|(s, e)| (s + offset, e + offset)));
    title.clone_from(&info.title);
}

// spec: packages/agda#R18, packages/agda#R8, packages/agda#R65, packages/agda#R80
#[test]
fn every_recorded_reply_is_shown_as_agda2_mode_shows_it() {
    let mut checked = 0;
    for (program, name, file) in SESSIONS {
        let session = transcript(program, name);
        let path = format!("/proj/{file}");
        let mut ed = Editor::new();
        ed.register_package(edom_api::host::native(edom_lsp::package()));
        ed.register_package(edom_api::host::native(edom_agda::package()));
        ed.package_enable("edom-agda").unwrap();
        let fs = Arc::new(MemFs::new());
        fs.add_file(&path, "module M where\n");
        session.add_files(&fs);
        ed.set_file_system(fs.clone());
        let processes = Arc::new(MemProcesses::new());
        let replay = session.replay(None);
        let replay = std::sync::Mutex::new(Some(replay));
        processes.piped_program("agda", move |_| replay.lock().unwrap().take().unwrap());
        ed.set_process_runner(processes);
        ed.trust_directory(Path::new("/proj"), false).unwrap();
        let buffer = ed.open_file(&path).unwrap();

        let mut shown = (String::new(), String::new(), Vec::new());
        for (n, reply) in session.replies.iter().enumerate() {
            // Each reply is the answer to one command; a load stands for every one of them.
            ed.api().agda_load(buffer).unwrap();
            wait_until(&mut ed, "the reply", 10, idle);
            let mut copied = None;
            for line in reply.lines() {
                if let Some(info) = info(line) {
                    if info.copy {
                        copied = Some(info.text.clone());
                    }
                    after(&mut shown, &info);
                    checked += 1;
                }
            }
            if shown.0.is_empty() {
                continue;
            }
            let at = format!("{program}/{name}.out, reply {n}");
            assert_eq!(ed.view().agda_info_title(), shown.0, "{at}");
            let buffer = ed.view().agda_info_buffer().unwrap();
            let text = ed.buffer(buffer).unwrap().text();
            assert_eq!(text, shown.1, "{at}");
            // The title is in the buffer's mode line, as agda2-mode's
            // `mode-line-buffer-identification` (R80).
            let title: Vec<String> = ed
                .mode_line_segments(buffer)
                .into_iter()
                .filter(|s| s.name == "agda-info-title")
                .map(|s| s.text.text)
                .collect();
            assert_eq!(title, [shown.0.clone()], "{at}");
            // Agda's annotations, where it put them in its text, and drawn there: each with a
            // face or a definition site is a range of its own (R80).
            let annotations = ed.view().agda_info_annotations();
            let ranges: Vec<(usize, usize)> =
                annotations.iter().map(|a| (a.start, a.end)).collect();
            let drawn: Vec<(usize, usize)> = ed
                .ranges(buffer)
                .iter()
                .filter(|r| &*r.owner == edom_agda::AGDA_INFO_OWNER)
                .map(|r| (r.start, r.end))
                .collect();
            let length = text.chars().count();
            for a in annotations
                .iter()
                .filter(|a| !a.aspects.is_empty() && a.start < a.end && a.end <= length)
            {
                assert!(drawn.contains(&(a.start, a.end)), "{at}: {a:?} not drawn");
            }
            assert_eq!(ranges, shown.2, "{at}");
            if let Some(copied) = copied {
                assert_eq!(ed.kill_ring().last(), Some(&copied), "{at}");
            }
        }
        // Agda's highlighting files are taken in, and deleted, as agda2-mode deletes them.
        for (file, _) in &session.files {
            assert!(
                !fs.files().contains(file),
                "{program}/{name}: {} is left",
                file.display()
            );
        }
        ed.api().agda_quit();
    }
    assert!(checked > 60, "{checked} information replies");
}

/// Agda's highlighting file is read and deleted only when it is a regular file directly in
/// Agda's temporary directory with a name of Agda's; any other path Agda names is left
/// alone, and nothing of it is applied.
// spec: packages/agda#R65
#[test]
fn only_agdas_own_highlighting_files_are_read_and_deleted() {
    let tmp = crate::transcript::tmp();
    let content = "(nil (1 7 (keyword) t))";
    let ours = tmp.join("agda2-mode1-0");
    let refused = [
        Path::new("/proj/agda2-mode1-1").to_path_buf(),
        tmp.join("sub/agda2-mode1-2"),
        tmp.join("notes.txt"),
        tmp.join("agda2-dir"),
        // Not absolute.
        Path::new("agda2-mode1-3").to_path_buf(),
    ];
    let fs = Arc::new(MemFs::new());
    fs.add_file("/proj/Tiny.agda", "module Tiny where\n");
    fs.add_file(&ours, content);
    for path in &refused {
        if path.ends_with("agda2-dir") {
            fs.add_dir(path);
        } else if path.is_absolute() {
            fs.add_file(path, content);
        }
    }
    let mut lines: Vec<String> = refused
        .iter()
        .map(|p| {
            format!(
                "(agda2-highlight-load-and-delete-action {:?})",
                p.display().to_string()
            )
        })
        .collect();
    lines.push(format!(
        "(agda2-highlight-load-and-delete-action {:?})",
        ours.display().to_string()
    ));
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let reply = crate::transcript::answer(&lines);

    let mut ed = Editor::new();
    ed.register_package(edom_api::host::native(edom_lsp::package()));
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda").unwrap();
    ed.set_file_system(fs.clone());
    let processes = Arc::new(MemProcesses::new());
    processes.piped_program("agda", move |_| {
        let reply = reply.clone();
        let mut piped = edom_core::FakePiped::new(move |_| edom_core::FakePipeReply {
            stdout: reply.clone().into_bytes(),
            ..edom_core::FakePipeReply::default()
        });
        piped.start = crate::transcript::PROMPT.as_bytes().to_vec();
        piped
    });
    ed.set_process_runner(processes);
    ed.trust_directory(Path::new("/proj"), false).unwrap();
    let buffer = ed.open_file("/proj/Tiny.agda").unwrap();
    ed.api().agda_load(buffer).unwrap();
    wait_until(&mut ed, "the load", 10, idle);

    let files = fs.files();
    assert!(!files.contains(&ours), "Agda's own file is deleted");
    for path in refused
        .iter()
        .filter(|p| p.is_absolute() && !p.ends_with("agda2-dir"))
    {
        assert!(files.contains(path), "{} is left alone", path.display());
    }
    // Only the one file's highlighting is applied: `module` as a keyword, once.
    let keywords: Vec<_> = ed
        .ranges(buffer)
        .iter()
        .filter(|r| &*r.owner == edom_agda::AGDA_HIGHLIGHT_OWNER)
        .map(|r| (r.start, r.end))
        .collect();
    assert_eq!(keywords, [(0, 6)]);
}

/// The faces drawn on `[start, end)` of `buffer` by the information buffer's owner, and
/// what is drawn after each.
fn faces_on(ed: &Editor, buffer: BufferId, start: usize, end: usize) -> Vec<String> {
    ed.ranges(buffer)
        .iter()
        .filter(|r| &*r.owner == AGDA_INFO_OWNER && r.start == start && r.end == end)
        .filter_map(|r| r.face.as_deref().map(str::to_owned))
        .collect()
}

/// The character offset of the `n`th `needle` in `text`, and the offset after it.
fn find(text: &str, needle: &str, n: usize) -> (usize, usize) {
    let byte = text
        .match_indices(needle)
        .nth(n)
        .unwrap_or_else(|| panic!("{needle:?} ({n}) in {text:?}"))
        .0;
    let start = text[..byte].chars().count();
    (start, start + needle.chars().count())
}

/// ragda's `--rich-messages`, on by default for a program named ragda and given next to
/// `--interaction`; what it sends drawn as the file is: each name by its kind, the
/// mismatch marked over that, sections as headings that TAB folds, and every name still
/// a way to its definition.
// spec: packages/agda#R90, packages/agda#R91, packages/agda#R92
#[test]
fn ragdas_rich_messages_are_drawn_by_kind_with_mismatches_and_folding_sections() {
    let session = transcript("ragda", "rich");
    let path = "/proj/Rich.agda";
    let mut ed = Editor::new();
    ed.register_package(edom_api::host::native(edom_lsp::package()));
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda").unwrap();
    ed.package_set(
        "edom-agda",
        "program-name",
        edom_core::Value::Str("ragda".into()),
    )
    .unwrap();
    let fs = Arc::new(MemFs::new());
    fs.add_file(path, "-- Rich\n".repeat(60));
    session.add_files(&fs);
    ed.set_file_system(fs.clone());
    let processes = Arc::new(MemProcesses::new());
    let started: Arc<std::sync::Mutex<Vec<Vec<String>>>> = Arc::default();
    let log = started.clone();
    let replay = std::sync::Mutex::new(Some(session.replay(None)));
    processes.piped_program("ragda", move |command| {
        log.lock().unwrap().push(command.args.clone());
        replay.lock().unwrap().take().unwrap()
    });
    ed.set_process_runner(processes);
    ed.trust_directory(Path::new("/proj"), false).unwrap();
    let buffer = ed.open_file(path).unwrap();
    let next = |ed: &mut Editor| {
        ed.api().agda_load(buffer).unwrap();
        wait_until(ed, "the reply", 10, idle);
        let info = ed.view().agda_info_buffer().unwrap();
        (info, ed.buffer(info).unwrap().text())
    };

    // The mismatch: `A` and `B`, postulates, in agda's lines and in Expected/Actual.
    let (info, text) = next(&mut ed);
    assert_eq!(
        started.lock().unwrap().as_slice(),
        [vec![
            "--interaction".to_owned(),
            "--rich-messages".to_owned()
        ]]
    );
    assert!(text.contains("Expected: B\nActual:   A\n"), "{text}");
    for (needle, n) in [
        ("  A\n", 0),
        ("  B\n", 0),
        ("Expected: B", 0),
        ("Actual:   A", 0),
    ] {
        let (_, end) = find(&text, needle, n);
        let at = if needle.ends_with('\n') {
            end - 2
        } else {
            end - 1
        };
        assert_eq!(
            faces_on(&ed, info, at, at + 1),
            ["agda-postulate", "agda-mismatch"],
            "{needle}"
        );
    }
    for label in ["Expected:", "Actual:"] {
        let (start, end) = find(&text, label, 0);
        assert_eq!(faces_on(&ed, info, start, end), ["agda-section"], "{label}");
    }
    // Kinds the file's highlighting has: Vec a datatype, suc a constructor, Set primitive.
    let (start, end) = find(&text, "Vec", 0);
    assert_eq!(faces_on(&ed, info, start, end), ["agda-datatype"]);
    let (start, end) = find(&text, "suc", 0);
    assert_eq!(
        faces_on(&ed, info, start, end),
        ["agda-inductiveconstructor"]
    );
    let (start, end) = find(&text, "Set", 0);
    assert_eq!(faces_on(&ed, info, start, end), ["agda-primitive"]);
    // A marked name still goes to its definition: B is offset 185 of the file.
    let (_, end) = find(&text, "Expected: B", 0);
    let window = ed.buffer_windows(info)[0];
    ed.select_window(window).unwrap();
    ed.set_point(info, end - 1).unwrap();
    keys(&mut ed, "RET");
    assert_eq!(ed.current_buffer(), buffer);
    assert_eq!(ed.buffer(buffer).unwrap().point(), 184);

    // The load's goals: a heading of ragda's own, and the holes as the file's goals.
    let (info, text) = next(&mut ed);
    assert!(text.starts_with("———— Goals ——"), "{text}");
    let (start, _) = find(&text, "———— Goals", 0);
    let line = text.lines().next().unwrap().chars().count();
    assert_eq!(faces_on(&ed, info, start, start + line), ["agda-section"]);
    for hole in ["?0", "?1"] {
        let (start, end) = find(&text, hole, 0);
        assert_eq!(faces_on(&ed, info, start, end), ["agda-goal"], "{hole}");
    }

    // A goal and its context: Goal, Have and Context headings, the context's names bound.
    let (info, text) = next(&mut ed);
    for label in ["Goal:", "Have:"] {
        let (start, end) = find(&text, label, 0);
        assert_eq!(faces_on(&ed, info, start, end), ["agda-section"], "{label}");
    }
    let (start, end) = find(&text, "p : ", 0);
    assert_eq!(faces_on(&ed, info, start, start + 1), ["agda-bound"]);
    let (pair, _) = find(&text, "Pair", 0);
    assert_eq!(end, pair);
    assert_eq!(faces_on(&ed, info, pair, pair + 4), ["agda-record"]);
    // TAB on the context folds it, its heading's line kept and marked; TAB opens it.
    let whole = text.clone();
    let heading = whole.lines().nth(2).unwrap().to_owned();
    assert!(heading.starts_with("———— Context"), "{heading}");
    let window = ed.buffer_windows(info)[0];
    ed.select_window(window).unwrap();
    let (_, end) = find(&whole, "n : Nat", 0);
    ed.set_point(info, end - 1).unwrap();
    keys(&mut ed, "TAB");
    let folded = ed.buffer(info).unwrap().text();
    assert_eq!(
        folded,
        format!("Goal: P (suc n)\nHave: P (suc n)\n{heading}\n")
    );
    let (start, _) = find(&folded, "———— Context", 0);
    let after: Vec<Option<String>> = ed
        .ranges(info)
        .iter()
        .filter(|r| &*r.owner == AGDA_INFO_OWNER && r.start == start)
        .map(|r| r.after.as_deref().map(str::to_owned))
        .collect();
    assert_eq!(after, [Some(" \u{2026}".to_owned())]);
    // Point on the heading.
    assert_eq!(ed.buffer(info).unwrap().point(), start);
    keys(&mut ed, "TAB");
    assert_eq!(ed.buffer(info).unwrap().text(), whole);
    // A heading with nothing below it of its own (Goal's type is on its line) stays.
    ed.set_point(info, 1).unwrap();
    keys(&mut ed, "TAB");
    assert_eq!(ed.buffer(info).unwrap().text(), whole);
    // Folded again, and kept folded by its name for the next goal's information.
    ed.set_point(info, start).unwrap();
    keys(&mut ed, "TAB");
    assert_ne!(ed.buffer(info).unwrap().text(), whole);

    // *All Goals*: no context in it, so Agda's text as it sent it; its Goals fold.
    let (info, text) = next(&mut ed);
    assert!(text.starts_with("———— Goals"), "{text}");
    assert!(text.ends_with("?1 : Nat\n"), "{text}");
    let window = ed.buffer_windows(info)[0];
    ed.select_window(window).unwrap();
    ed.set_point(info, 0).unwrap();
    keys(&mut ed, "TAB");
    let goals = text.lines().next().unwrap();
    assert_eq!(ed.buffer(info).unwrap().text(), format!("{goals}\n"));
    ed.api().agda_quit();
}

/// Plain Agda refuses arguments it does not know: `--rich-messages` only for ragda,
/// unless the owner says otherwise.
// spec: packages/agda#R90
#[test]
fn rich_messages_are_asked_of_ragda_only_unless_set() {
    assert!(edom_agda::is_ragda("ragda"));
    assert!(edom_agda::is_ragda("/opt/bin/ragda-dev"));
    assert!(!edom_agda::is_ragda("agda"));
    assert!(!edom_agda::is_ragda("/home/ragda/bin/agda"));
    let started = |program: &str, setting: Option<edom_core::Value>| {
        let mut ed = Editor::new();
        ed.register_package(edom_api::host::native(edom_agda::package()));
        ed.package_enable("edom-agda").unwrap();
        ed.package_set(
            "edom-agda",
            "program-name",
            edom_core::Value::Str(program.into()),
        )
        .unwrap();
        if let Some(value) = setting {
            ed.package_set("edom-agda", "rich-messages", value).unwrap();
        }
        let fs = Arc::new(MemFs::new());
        fs.add_file("/proj/A.agda", "module A where\n");
        ed.set_file_system(fs);
        let processes = Arc::new(MemProcesses::new());
        let log: Arc<std::sync::Mutex<Vec<Vec<String>>>> = Arc::default();
        let into = log.clone();
        processes.piped_program(program, move |command| {
            into.lock().unwrap().push(command.args.clone());
            edom_core::FakePiped::new(|_| edom_core::FakePipeReply::default())
        });
        ed.set_process_runner(processes);
        ed.trust_directory(Path::new("/proj"), false).unwrap();
        let buffer = ed.open_file("/proj/A.agda").unwrap();
        ed.api().agda_load(buffer).unwrap();
        let args = log.lock().unwrap().clone();
        args
    };
    let rich = || vec!["--interaction".to_owned(), "--rich-messages".to_owned()];
    let plain = || vec!["--interaction".to_owned()];
    assert_eq!(started("ragda", None), [rich()]);
    assert_eq!(started("agda", None), [plain()]);
    assert_eq!(
        started("ragda", Some(edom_core::Value::Bool(false))),
        [plain()]
    );
    assert_eq!(
        started("agda", Some(edom_core::Value::Bool(true))),
        [rich()]
    );
    assert_eq!(
        started("agda", Some(edom_core::Value::Str("auto".into()))),
        [plain()]
    );
    // agda2-mode's name for it: none; the package's own.
    let mut ed = Editor::new();
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda").unwrap();
    assert_eq!(
        ed.setting::<edom_core::Value>(edom_agda::AGDA_RICH_SETTING),
        Some(edom_core::Value::Str("auto".into()))
    );
}

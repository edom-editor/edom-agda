//! `g d` and colours before a load (AGDA-0018, AGDA-0019): a project in a `MemFs` with an
//! `.agda-lib` that includes `src` and depends on a library Agda's `libraries` file lists,
//! and no Agda at all: nothing is run.

use edom_api::host::Host;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use edom_agda::{Agda, AGDA_SYNTAX_OWNER};
use edom_core::{Editor, KeyChord, MemFs, MemProcesses};
use edom_test_support::{char_at, keys, wait_until};

const NAT: &str = "module Lib.Nat where

data ℕ : Set where
  zero : ℕ
  suc  : ℕ → ℕ

_+_ : ℕ → ℕ → ℕ
zero + n = n
suc m + n = suc (m + n)
";

const PAIR: &str = "module Data.Pair where

open import Lib.Nat public

record _×_ (A B : Set) : Set where
  constructor _,_
  field
    fst : A
    snd : B

open _×_ public

postulate
  Axiom : Set

size : ℕ → ℕ
size n = n
";

const EXTRA: &str = "module Data.Extra where

open import Lib.Nat

size : ℕ → ℕ
size n = suc n
";

const MAIN: &str = "module Main where

open import Data.Pair
open import Data.Extra
import Lib.Nat as N

double : ℕ → ℕ
double n = n + n

two : N.ℕ
two = N.suc (N.suc N.zero)

first : ℕ × ℕ → ℕ
first p = fst p

axiom : Axiom
axiom = ?

triple : ℕ → ℕ
triple n = aux n
  where
    aux : ℕ → ℕ
    aux m = m

id : ℕ → ℕ
id n = helper n
  where
    helper : ℕ → ℕ
    helper m = m

id′ : ℕ → ℕ
id′ n = helper n
  where
    helper : ℕ → ℕ
    helper m = m

sized : ℕ
sized = size zero
";

/// An editor with the agda package over the project, Agda's library list in `~/.agda`,
/// and no programs.
fn project() -> (Editor, Arc<MemFs>) {
    let mut ed = Editor::new();
    ed.register_package(edom_api::host::native(edom_lsp::package()));
    ed.register_package(edom_api::host::native(edom_agda::package()));
    ed.package_enable("edom-agda")
        .expect("the agda package enables");
    let fs = Arc::new(MemFs::new());
    fs.set_home_dir("/home");
    fs.add_file("/home/.agda/libraries", "/libs/nat/nat.agda-lib\n");
    fs.add_file("/libs/nat/nat.agda-lib", "name: nat-1.0\ninclude: .\n");
    fs.add_file("/libs/nat/Lib/Nat.agda", NAT);
    fs.add_file(
        "/proj/proj.agda-lib",
        "name: proj\ninclude: src\ndepend: nat\n",
    );
    fs.add_file("/proj/src/Data/Pair.agda", PAIR);
    fs.add_file("/proj/src/Data/Extra.agda", EXTRA);
    fs.add_file("/proj/src/Main.agda", MAIN);
    ed.set_file_system(fs.clone());
    ed.set_process_runner(Arc::new(MemProcesses::new()));
    (ed, fs)
}

/// Open `path` and wait for its scan.
fn open(ed: &mut Editor, path: &str) -> edom_core::BufferId {
    let buffer = ed.open_file(path).unwrap();
    wait_until(ed, "the scan", |ed| ed.view().agda_scanned(buffer));
    buffer
}

/// Where point is: the buffer's file and the line and column.
fn place(ed: &Editor) -> (String, usize, usize) {
    let buffer = ed.current_buffer();
    let leaf = ed.buffer(buffer).unwrap();
    let rope = leaf.rope();
    let line = rope.char_to_line(leaf.point());
    let col = leaf.point() - rope.line_to_char(line);
    let file = ed.buffer_file(buffer).unwrap().display().to_string();
    (file, line, col)
}

/// `M-.` at the `nth` `needle` (plus `offset`) of Main, and where it went.
fn goto_from(
    ed: &mut Editor,
    main: edom_core::BufferId,
    needle: &str,
    nth: usize,
    offset: usize,
) -> (String, usize, usize) {
    ed.switch_to_buffer(main).unwrap();
    let at = char_at(MAIN, needle, nth, offset);
    ed.set_point(main, at).unwrap();
    keys(ed, "M-.");
    place(ed)
}

fn line_of(text: &str, needle: &str) -> usize {
    text[..text.find(needle).expect("found")]
        .matches('\n')
        .count()
}

// spec: packages/agda#R27
#[test]
fn goto_definitions_in_the_file_without_agda() {
    let (mut ed, _) = project();
    let main = open(&mut ed, "/proj/src/Main.agda");
    // A definition of the file, from a use of it.
    assert_eq!(
        goto_from(&mut ed, main, "double n =", 0, 0),
        ("/proj/src/Main.agda".into(), line_of(MAIN, "double : "), 0)
    );
    // A definition in a `where` block.
    assert_eq!(
        goto_from(&mut ed, main, "aux n", 0, 0),
        ("/proj/src/Main.agda".into(), line_of(MAIN, "aux : "), 4)
    );
    // Two `where` blocks define `helper`: each clause has its own.
    assert_eq!(
        goto_from(&mut ed, main, "helper n", 0, 0).1,
        line_of(MAIN, "id n =") + 2
    );
    assert_eq!(
        goto_from(&mut ed, main, "helper n", 1, 0).1,
        line_of(MAIN, "id′ n =") + 2
    );
    // Nothing was asked of Agda.
    assert!(!ed.view().agda_running());
}

// spec: packages/agda#R27, packages/agda#R28, packages/agda#R32, packages/agda#R33
#[test]
fn goto_definitions_in_imported_modules() {
    let (mut ed, _) = project();
    let main = open(&mut ed, "/proj/src/Main.agda");
    // A record's field, through `open _×_ public` of the module the `.agda-lib`'s
    // `include: src` finds.
    assert_eq!(
        goto_from(&mut ed, main, "fst p", 0, 0),
        (
            "/proj/src/Data/Pair.agda".into(),
            line_of(PAIR, "fst : "),
            4
        )
    );
    // A postulate there.
    assert_eq!(
        goto_from(&mut ed, main, "Axiom\n", 0, 0),
        (
            "/proj/src/Data/Pair.agda".into(),
            line_of(PAIR, "Axiom : "),
            2
        )
    );
    // A data type of the library it depends on, re-exported by `open import ... public`.
    assert_eq!(
        goto_from(&mut ed, main, "ℕ", 0, 0),
        ("/libs/nat/Lib/Nat.agda".into(), line_of(NAT, "data ℕ"), 5)
    );
    // A constructor, by a qualified name through `import ... as N`.
    assert_eq!(
        goto_from(&mut ed, main, "N.zero", 0, 2),
        ("/libs/nat/Lib/Nat.agda".into(), line_of(NAT, "zero : "), 2)
    );
    // On the qualifier: the module it names.
    assert_eq!(
        goto_from(&mut ed, main, "N.zero", 0, 0),
        ("/libs/nat/Lib/Nat.agda".into(), 0, 0)
    );
    // An operator, by a part of its name.
    assert_eq!(
        goto_from(&mut ed, main, "+ n", 0, 0),
        ("/libs/nat/Lib/Nat.agda".into(), line_of(NAT, "_+_ :"), 0)
    );
    // The module of an import.
    assert_eq!(
        goto_from(&mut ed, main, "Data.Pair", 0, 0),
        ("/proj/src/Data/Pair.agda".into(), 0, 0)
    );
    assert!(!ed.view().agda_running());
}

// spec: packages/agda#R27
#[test]
fn goto_comes_back_with_m_comma() {
    let (mut ed, _) = project();
    let main = open(&mut ed, "/proj/src/Main.agda");
    let at = char_at(MAIN, "fst p", 0, 0);
    goto_from(&mut ed, main, "fst p", 0, 0);
    assert_ne!(ed.current_buffer(), main);
    keys(&mut ed, "M-,");
    assert_eq!(ed.current_buffer(), main);
    assert_eq!(ed.buffer(main).unwrap().point(), at);
}

// spec: packages/agda#R27
#[test]
fn goto_with_g_d_in_evils_normal_state() {
    let (mut ed, _) = project();
    ed.set_evil(true);
    let main = open(&mut ed, "/proj/src/Main.agda");
    ed.set_point(main, char_at(MAIN, "N.suc", 0, 3)).unwrap();
    keys(&mut ed, "g d");
    assert_eq!(
        place(&ed),
        ("/libs/nat/Lib/Nat.agda".into(), line_of(NAT, "suc  : "), 2)
    );
}

// spec: packages/agda#R27
#[test]
fn several_definitions_are_offered_in_a_list() {
    let (mut ed, _) = project();
    let main = open(&mut ed, "/proj/src/Main.agda");
    // `size` of both modules it opens.
    let at = char_at(MAIN, "size zero", 0, 0);
    ed.set_point(main, at).unwrap();
    keys(&mut ed, "M-.");
    let minibuffer = ed.minibuffer().expect("a list of the definitions");
    assert_eq!(minibuffer.prompt(), "Definitions of size: ");
    wait_until(&mut ed, "the places", |ed| {
        ed.minibuffer().is_some_and(|m| m.matches().len() == 2)
    });
    // Picking one goes there.
    keys(&mut ed, "C-n");
    keys(&mut ed, "RET");
    assert_eq!(
        place(&ed),
        (
            "/proj/src/Data/Extra.agda".into(),
            line_of(EXTRA, "size :"),
            0
        )
    );
    keys(&mut ed, "M-,");
    assert_eq!(ed.current_buffer(), main);
    assert_eq!(ed.buffer(main).unwrap().point(), at);
}

// spec: packages/agda#R27
#[test]
fn a_name_not_found_says_how_to_find_it() {
    let (mut ed, _) = project();
    let main = open(&mut ed, "/proj/src/Main.agda");
    // A bound variable: Agda would know it, a scan does not.
    let at = char_at(MAIN, "n + n", 0, 0);
    ed.set_point(main, at).unwrap();
    keys(&mut ed, "M-.");
    let said = ed.message().unwrap_or_default().to_owned();
    assert!(
        said.contains("No definition of n found without loading"),
        "{said}"
    );
    assert!(said.contains("C-c C-l"), "{said}");
    assert_eq!(ed.buffer(main).unwrap().point(), at);
    assert!(!ed.view().agda_running());
}

/// A buffer over 8 MiB is not scanned: no colours, and `g d` says at once that it finds
/// nothing without loading.
// spec: packages/agda#R35
#[test]
fn a_buffer_over_8_mib_is_not_scanned() {
    let (mut ed, fs) = project();
    let big = format!("{MAIN}-- {}\n", "x".repeat(8 * 1024 * 1024));
    fs.add_file("/proj/src/Big.agda", &big);
    // Visiting is held to 8 MiB too (spec/core/files#R4): raised, to make such a buffer.
    ed.set_max_file_size(64 * 1024 * 1024);
    let buffer = ed.open_file("/proj/src/Big.agda").unwrap();
    for _ in 0..50 {
        ed.poll_background();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!ed.view().agda_scanned(buffer));
    assert!(!ed
        .ranges(buffer)
        .iter()
        .any(|r| &*r.owner == AGDA_SYNTAX_OWNER));
    ed.set_point(buffer, char_at(MAIN, "fst p", 0, 0)).unwrap();
    keys(&mut ed, "M-.");
    let said = ed.message().unwrap_or_default().to_owned();
    assert!(
        said.contains("No definition of fst found without loading"),
        "{said}"
    );
    assert_eq!(ed.current_buffer(), buffer);
}

// spec: packages/agda#R29
#[test]
fn goto_before_the_scan_waits_for_it() {
    let (mut ed, _) = project();
    let main = ed.open_file("/proj/src/Main.agda").unwrap();
    // At once, before any scan is done.
    ed.set_point(main, char_at(MAIN, "fst p", 0, 0)).unwrap();
    keys(&mut ed, "M-.");
    wait_until(&mut ed, "the jump", |ed| ed.current_buffer() != main);
    assert_eq!(place(&ed).0, "/proj/src/Data/Pair.agda");
}

/// The face of the syntactic colour over `pos` of `buffer`.
fn face_at(ed: &Editor, buffer: edom_core::BufferId, pos: usize) -> Option<String> {
    ed.ranges_at(buffer, pos)
        .into_iter()
        .filter(|r| &*r.owner == AGDA_SYNTAX_OWNER)
        .find_map(|r| r.face.as_deref().map(str::to_owned))
}

// spec: packages/agda#R30
#[test]
fn names_are_coloured_by_kind_before_a_load() {
    let (mut ed, _) = project();
    let main = open(&mut ed, "/proj/src/Main.agda");
    let face = |ed: &Editor, needle: &str, nth: usize, offset: usize| {
        face_at(ed, main, char_at(MAIN, needle, nth, offset))
    };
    assert_eq!(face(&ed, "ℕ → ℕ", 0, 0).as_deref(), Some("agda-datatype"));
    assert_eq!(
        face(&ed, "N.zero", 0, 2).as_deref(),
        Some("agda-inductiveconstructor")
    );
    assert_eq!(face(&ed, "N.zero", 0, 0).as_deref(), Some("agda-module"));
    assert_eq!(face(&ed, "fst p", 0, 0).as_deref(), Some("agda-field"));
    assert_eq!(
        face(&ed, "double n", 0, 0).as_deref(),
        Some("agda-function")
    );
    assert_eq!(
        face(&ed, "Axiom\n", 0, 0).as_deref(),
        Some("agda-postulate")
    );
    assert_eq!(face(&ed, "+ n", 0, 0).as_deref(), Some("agda-function"));
    assert_eq!(face(&ed, "Data.Pair", 0, 0).as_deref(), Some("agda-module"));
    assert_eq!(face(&ed, "×", 0, 0).as_deref(), Some("agda-record"));
    // A hole, and a bound variable (not coloured).
    assert_eq!(face(&ed, "?", 0, 0).as_deref(), Some("agda-goal"));
    assert_eq!(face(&ed, "n + n", 0, 0), None);
}

// spec: packages/agda#R30
#[test]
fn colours_follow_edits() {
    let (mut ed, _) = project();
    let main = open(&mut ed, "/proj/src/Main.agda");
    ed.switch_to_buffer(main).unwrap();
    // A new use of a constructor, typed at the end.
    let end = ed.buffer(main).unwrap().len_chars();
    ed.set_point(main, end).unwrap();
    for c in "zz = N.suc".chars() {
        ed.handle_key(KeyChord::char(c));
    }
    let suc = end + "zz = N.".chars().count();
    wait_until(&mut ed, "the colours of the edit", |ed| {
        ed.view().agda_scanned(main) && face_at(ed, main, suc).is_some()
    });
    assert_eq!(
        face_at(&ed, main, suc).as_deref(),
        Some("agda-inductiveconstructor")
    );
    // What was there keeps its colour.
    assert_eq!(
        face_at(&ed, main, char_at(MAIN, "fst p", 0, 0)).as_deref(),
        Some("agda-field")
    );
}

// spec: packages/agda#R37
#[test]
fn library_files_are_read_in_an_untrusted_directory() {
    let (mut ed, _) = project();
    assert!(!ed.is_trusted(Path::new("/proj")));
    let main = open(&mut ed, "/proj/src/Main.agda");
    assert_eq!(
        goto_from(&mut ed, main, "N.zero", 0, 2).0,
        "/libs/nat/Lib/Nat.agda"
    );
}

const PRIM: &str = "module Agda.Primitive where

postulate
  Level : Set
";

const USES: &str = "module Uses where

open import Agda.Primitive

top : Level
top = top
";

// spec: packages/agda#R32
#[test]
fn agdas_own_library_is_where_agda_says_its_data_is() {
    let (mut ed, fs) = project();
    // Agda's data where nix puts it, which only Agda can say: nothing under `$AGDA_DIR`.
    let processes = Arc::new(MemProcesses::new());
    processes.program("agda", |command| {
        if command.args == ["--print-agda-data-dir"] {
            edom_core::FakeRun::prints("/nix/store/x-Agda-2.9.0-data/share/Agda-2.9.0\n")
        } else {
            edom_core::FakeRun::fails(1, "unknown option")
        }
    });
    ed.set_process_runner(processes);
    fs.add_file(
        "/nix/store/x-Agda-2.9.0-data/share/Agda-2.9.0/lib/prim/Agda/Primitive.agda",
        PRIM,
    );
    fs.add_file("/proj/src/Uses.agda", USES);
    let uses = open(&mut ed, "/proj/src/Uses.agda");
    ed.switch_to_buffer(uses).unwrap();
    ed.set_point(uses, char_at(USES, "Level\n", 0, 0)).unwrap();
    keys(&mut ed, "M-.");
    assert_eq!(
        place(&ed),
        (
            "/nix/store/x-Agda-2.9.0-data/share/Agda-2.9.0/lib/prim/Agda/Primitive.agda".into(),
            line_of(PRIM, "Level :"),
            2
        ),
        "{:?}",
        ed.message()
    );
    assert!(!ed.view().agda_running());
}

/// A program named in `agda-program-name` that cannot say where its data is (the owner's
/// ragda answers `unimplemented`): Agda's own library is where `agda`, the manifest's
/// program, says its data is.
// spec: packages/agda#R61
#[test]
fn agdas_own_library_falls_back_to_agda_when_the_owners_program_cannot_say() {
    let (mut ed, fs) = project();
    let processes = Arc::new(MemProcesses::new());
    processes.program("ragda", |command| {
        edom_core::FakeRun::fails(
            1,
            format!("ragda: unimplemented: {}", command.args.join(" ")),
        )
    });
    processes.program("agda", |command| {
        if command.args == ["--print-agda-data-dir"] {
            edom_core::FakeRun::prints("/nix/store/y-Agda-2.9.0-data/share/Agda-2.9.0\n")
        } else {
            edom_core::FakeRun::fails(1, "unknown option")
        }
    });
    ed.set_process_runner(processes.clone());
    ed.package_set(
        "edom-agda",
        "program-name",
        edom_core::Value::Str("ragda".into()),
    )
    .unwrap();
    fs.add_file(
        "/nix/store/y-Agda-2.9.0-data/share/Agda-2.9.0/lib/prim/Agda/Primitive.agda",
        PRIM,
    );
    fs.add_file("/proj/src/Uses.agda", USES);
    let uses = open(&mut ed, "/proj/src/Uses.agda");
    ed.switch_to_buffer(uses).unwrap();
    ed.set_point(uses, char_at(USES, "Level\n", 0, 0)).unwrap();
    keys(&mut ed, "M-.");
    assert_eq!(
        place(&ed),
        (
            "/nix/store/y-Agda-2.9.0-data/share/Agda-2.9.0/lib/prim/Agda/Primitive.agda".into(),
            line_of(PRIM, "Level :"),
            2
        ),
        "{:?}",
        ed.message()
    );
    let programs: Vec<String> = processes
        .spawned()
        .into_iter()
        .filter(|c| c.args == ["--print-agda-data-dir"])
        .map(|c| c.program)
        .collect();
    assert_eq!(programs, ["ragda", "agda"]);
}

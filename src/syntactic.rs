//! `g d` and colours before Agda has loaded a file (AGDA-0018, AGDA-0019).
//!
//! Each Agda buffer's text is scanned ([`crate::scan`]) on a thread of its own, its
//! imports found and scanned too ([`crate::library`]), into a [`Scope`]: what the file
//! sees. From it come
//!
//! - the **colours** of the names it uses (ranges of owner [`AGDA_SYNTAX_OWNER`], with
//!   Agda's faces: a constructor as `agda-inductiveconstructor`, a field as `agda-field`),
//!   and of its holes (`agda-goal`), drawn over the tree-sitter colours until Agda's own
//!   highlighting arrives with a load, which replaces them;
//! - **`g d`** without a load: the definitions the name at point may mean, jumped to at
//!   once when there is one, offered in a list of places when there are several.
//!
//! The scan runs again after the text changes, a little after the typing stops, one at a
//! time; its result applies only to the text it was made from, and only the ranges that
//! differ are added or removed on the editor's thread. Nothing here runs a program: it
//! reads the project's files and its libraries', as a file prompt would.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use edom_api::diagnostics::RangeSpec;
use edom_api::process::{Principal, ProcessCommand};
use edom_api::progress::ProgressReporter;
use edom_api::ProcessAccess;
use edom_api::{BufferId, Ed, FilePlace, LinePos, WireError};

use crate::goals::{self, FileKind};
use crate::library::{Cache, Candidate, Scope};
use crate::locals;
use crate::scan::{self, DeclKind, Token};
use crate::{agda_error, agda_mut, agda_ref, AGDA_GOAL_FACE};

/// The owner of the colours found without Agda.
pub const AGDA_SYNTAX_OWNER: &str = "agda-syntax";

/// How long after a change the scan waits for the next one before it reads the text.
const SETTLE: Duration = Duration::from_millis(150);

/// A buffer whose text is longer than this, in bytes, is not scanned (spec R35).
pub(crate) const MAX_SCAN_TEXT: usize = 8 * 1024 * 1024;

/// Which command asked, for what it says when the scan found nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// `g d` in an Agda buffer, where a load can find more (spec R27).
    Agda,
    /// `agda2-goto-definition-syntactic`, whose caller may know more (spec R93).
    Files,
}

/// What is said when the scan found nothing, or there is none (R35).
fn not_found(asked: Asked, word: &str) -> WireError {
    agda_error(match asked {
        Asked::Agda => format!(
            "No definition of {word} found without loading; C-c C-l loads the file, and then \
             g d asks Agda"
        ),
        Asked::Files => format!("No definition of {word} found in the file and what it imports"),
    })
}

/// The command that goes on where the scans of a LambekD file find nothing, if there is one:
/// the LambekD package's, which runs the project's tools (spec R95).
const LAMD_GOTO: &str = "lamd-goto-definition";

/// The scans of `buffer` say nothing (`error`): in a buffer of LambekD [`LAMD_GOTO`] goes on
/// for `principal`, who asked; else, and for a guarded principal, `error` is the answer. A
/// command of Lisp runs as the rest of the key while the key's command runs (`in_command`).
/// After it, when the scan ended later, none can be run from here: the keys of this package
/// go out of the way until point moves, so that the same key again runs the one LambekD's
/// mode binds, and the error says so.
fn agda_nothing_found(
    ed: &mut Ed,
    buffer: BufferId,
    principal: edom_api::principal::Principal,
    error: WireError,
    in_command: bool,
) -> Result<(), WireError> {
    let lamd = agda_ref(ed)
        .syntactic
        .known
        .get(&buffer)
        .is_some_and(|k| k.lamd);
    if !lamd || principal.is_guarded() || ed.command(LAMD_GOTO).is_none() {
        return Err(error);
    }
    let outcome = ed.run_command_as(principal, LAMD_GOTO, None, Vec::new());
    // The package API gives the outcome's type no name: its variant is read as it is shown.
    let outcome = format!("{outcome:?}");
    if outcome.starts_with("Ran") {
        return Ok(());
    }
    if outcome.starts_with("Failed") {
        // What it said is the answer.
        let said = ed.message().unwrap_or_default().to_owned();
        return Err(agda_error(said));
    }
    if in_command {
        return ed.then_run_lisp(LAMD_GOTO, Vec::new());
    }
    let Some(at) = ed.buffer(buffer).map(|b| (b.point(), b.content_state())) else {
        return Err(error);
    };
    if let Some(known) = agda_mut(ed).syntactic.known.get_mut(&buffer) {
        known.yielded = Some(at);
    }
    lamd_keys(ed, buffer, false);
    Err(agda_error(format!(
        "{}; the same key again asks LambekD",
        error.message
    )))
}

/// Turn the keys of a LambekD buffer (spec R94) on or off.
pub(crate) fn lamd_keys(ed: &mut Ed, buffer: BufferId, on: bool) {
    for layer in [crate::LAMD_LAYER, crate::LAMD_NORMAL_LAYER] {
        let _ = ed.set_layer_enabled_in(layer, buffer, on);
    }
}

/// After a command: the keys that went out of the way in a LambekD buffer
/// ([`agda_nothing_found`]) are back once point or the text is another.
pub(crate) fn lamd_keys_back(ed: &mut Ed) {
    let moved: Vec<BufferId> = agda_ref(ed)
        .syntactic
        .known
        .iter()
        .filter(|(buffer, known)| {
            let now = ed.buffer(**buffer).map(|b| (b.point(), b.content_state()));
            known.yielded.is_some() && known.yielded != now
        })
        .map(|(buffer, _)| *buffer)
        .collect();
    for buffer in moved {
        if let Some(known) = agda_mut(ed).syntactic.known.get_mut(&buffer) {
            known.yielded = None;
        }
        lamd_keys(ed, buffer, true);
    }
}

/// The LambekD buffers, whose keys go with the package.
pub(crate) fn lamd_buffers(ed: &Ed) -> Vec<BufferId> {
    let known = &agda_ref(ed).syntactic.known;
    let lamd = known.iter().filter(|(_, k)| k.lamd);
    lamd.map(|(buffer, _)| *buffer).collect()
}

/// What `g d` says when the scan it waited for failed (spec R36).
fn scan_failed(word: &str) -> String {
    format!("Cannot find {word} without loading: the scan failed")
}

/// The face of a kind of declaration.
fn face(kind: DeclKind) -> &'static str {
    match kind {
        DeclKind::Datatype => "agda-datatype",
        DeclKind::Record => "agda-record",
        DeclKind::Constructor => "agda-inductiveconstructor",
        DeclKind::Field => "agda-field",
        DeclKind::Function => "agda-function",
        DeclKind::Postulate => "agda-postulate",
        DeclKind::Primitive => "agda-primitive",
        DeclKind::Module => "agda-module",
        DeclKind::Generalizable => "agda-generalizable",
        DeclKind::Macro => "agda-macro",
    }
}

/// A buffer's content state as a number (`None` is 0).
fn encode(state: Option<usize>) -> u64 {
    state.map_or(0, |s| s as u64 + 1)
}

/// A colour: characters `start..end` drawn with `face`.
type Colour = (usize, usize, &'static str);

/// What a scan of one buffer gives back.
enum Done {
    Scanned {
        buffer: BufferId,
        state: Option<usize>,
        scope: Arc<Scope>,
        colours: Option<Vec<Colour>>,
    },
    /// The text changed while it waited: nothing was read.
    Stale { buffer: BufferId },
    /// The scan's thread panicked: no result (spec R36).
    Failed {
        buffer: BufferId,
        goto: Option<GotoAsk>,
    },
    Goto {
        ask: GotoAsk,
        scope: Arc<Scope>,
        word: String,
        found: Vec<Candidate>,
    },
}

/// A `g d` waiting for its scan.
#[derive(Debug, Clone)]
struct GotoAsk {
    buffer: BufferId,
    point: usize,
    state: Option<usize>,
    words: Vec<String>,
    asked: Asked,
    /// Who asked.
    principal: edom_api::principal::Principal,
    reporter: ProgressReporter,
}

/// What is known of one buffer.
#[derive(Default)]
struct Known {
    /// Its scope, and the content it was made from.
    scope: Option<(Option<usize>, Arc<Scope>)>,
    /// The content a scan was last started for.
    asked: Option<Option<usize>>,
    /// Its content now, for a waiting scan to see that it changed.
    latest: Arc<AtomicU64>,
    /// Agda's highlighting colours it (its syntactic colours are gone).
    agda: bool,
    /// A buffer of LambekD, scanned for its colours and `agda2-goto-definition-syntactic`
    /// only (spec R94).
    lamd: bool,
    /// Point and content where nothing was found and the keys went out of the way.
    yielded: Option<(usize, Option<usize>)>,
    /// The content Agda's highlighting was made for.
    highlighted: Option<Option<usize>>,
}

/// The package's state of this.
#[derive(Default)]
pub(crate) struct Syntactic {
    cache: Arc<Cache>,
    known: HashMap<BufferId, Known>,
    /// The buffer being scanned for its colours.
    scanning: Option<BufferId>,
    /// The `g d` being looked up.
    goto: Option<GotoAsk>,
}

/// The words at `pos` of `buffer`'s text to look up, best first: the token holding it,
/// or ending at it, if a name. With point on the qualifier of `A.B.x`, the qualifier up
/// to there first (the module), then the whole word (`A.B.C` may be one module's name).
fn words_at(ed: &Ed, buffer: BufferId, pos: usize) -> Vec<String> {
    let Some(rope) = ed.buffer(buffer).map(|b| b.rope()) else {
        return Vec::new();
    };
    let line = rope.char_to_line(pos.min(rope.len_chars()));
    let start = rope.line_to_char(line);
    let chars: Vec<char> = rope.line(line).chars().collect();
    let col = pos - start;
    let tokens = scan::lex(&chars);
    let is_word = |t: &&Token| !t.punct && scan::is_name(t.text.trim_start_matches('.'));
    let Some(token) = tokens
        .iter()
        .filter(is_word)
        .find(|t| t.start <= col && col < t.end)
        .or_else(|| tokens.iter().filter(is_word).find(|t| t.end == col))
    else {
        return Vec::new();
    };
    let text = token.text.trim_start_matches('.');
    let offset = token.text.chars().count() - text.chars().count();
    let at = col.saturating_sub(token.start + offset);
    let chars: Vec<char> = text.chars().collect();
    match chars.iter().rposition(|c| *c == '.') {
        Some(dot) if at < dot && dot + 1 < chars.len() => {
            let end = (at..dot).find(|i| chars[*i] == '.').unwrap_or(dot);
            vec![chars[..end].iter().collect(), text.to_owned()]
        }
        _ => vec![text.to_owned()],
    }
}

/// The definitions the first of `words` that has any may mean, and that word.
fn lookup_first(scope: &Scope, words: &[String], at: usize) -> (String, Vec<Candidate>) {
    for word in words {
        let found = scope.lookup(word, Some(at));
        if !found.is_empty() {
            return (word.clone(), found);
        }
    }
    (words.first().cloned().unwrap_or_default(), Vec::new())
}

/// What LambekD has beside Agda's syntax, for [`colours`].
struct LamdColours<'a> {
    /// The binders of each variable, in the order of the text.
    binders: HashMap<&'a str, Vec<&'a locals::Local>>,
    kinds: &'a crate::library::Kinds,
}

impl<'a> LamdColours<'a> {
    fn new(scope: &'a Scope, kinds: &'a crate::library::Kinds) -> LamdColours<'a> {
        let mut binders: HashMap<&str, Vec<&locals::Local>> = HashMap::new();
        for local in &scope.locals {
            binders.entry(&local.name).or_default().push(local);
        }
        LamdColours { binders, kinds }
    }

    /// The face of `t`, after the token `before`, if it is a connective, a word of LambekD's or
    /// one Agda's grammar leaves plain, or a variable.
    fn face(&self, t: &Token, before: Option<&str>) -> Option<&'static str> {
        let word = t.text.as_str();
        if before == Some("module") && scan::is_name(word) {
            return Some("agda-module");
        }
        if word.chars().all(|c| c.is_ascii_digit()) {
            return Some("agda-number");
        }
        match word {
            "⊗" | "⊸" | "⟜" | "⊕" | "&" | "⇒" | "¬" | "↑" | "⊕[" | "&[" | "]" | "∶" => {
                return Some("agda-symbol")
            }
            "*" | "+" if !self.kinds.is_own(word) => return Some("agda-symbol"),
            "＂" => return Some("agda-string"),
            "L" | "ε" | "⊤" | "⊥" if !self.kinds.is_own(word) => return Some("agda-datatype"),
            "alphabet" if t.col == 0 => return Some("agda-keyword"),
            "using" | "hiding" | "renaming" | "public" | "variable" => return Some("agda-keyword"),
            _ => {}
        }
        let built_in =
            matches!(word, "σ" | "inl" | "inr" | "nil" | "cons") && !self.kinds.is_own(word);
        if built_in {
            return Some("agda-inductiveconstructor");
        }
        let constructor = self.kinds.of(word, t.start) == Some(DeclKind::Constructor);
        let bound = self.binders.get(word).is_some_and(|binders| {
            binders
                .iter()
                .any(|l| l.start <= t.start && t.start < l.until)
        });
        (bound && !constructor).then_some("agda-bound")
    }
}

/// The colours of the file lexed into `tokens`, whose scope is `scope` and whose holes
/// are `holes`; `lamd`: a file of LambekD, with the colours of its own syntax (spec R99).
fn colours(tokens: &[Token], scope: &Scope, holes: Vec<goals::Hole>, lamd: bool) -> Vec<Colour> {
    let own = &scope.own;
    let kinds = scope.kinds();
    let sites: HashMap<usize, DeclKind> = own
        .decls
        .iter()
        .map(|d| match d.kind {
            DeclKind::Function if lamd && d.is_type => (d.start, DeclKind::Datatype),
            kind => (d.start, kind),
        })
        .collect();
    let modules: HashMap<usize, usize> = own.imports.iter().map(|i| (i.start, i.end)).collect();
    // Binders: the names before a `:` in brackets (`{A : Set}`, `(x y : A)`).
    let mut bound = vec![false; tokens.len()];
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate() {
        match t.text.as_str() {
            "(" | "{" | "⦃" if t.punct => depth += 1,
            ")" | "}" | "⦄" if t.punct => depth = depth.saturating_sub(1),
            ":" if !t.punct && depth > 0 => {
                let mut j = i;
                while j > 0 && !tokens[j - 1].punct && scan::is_name(&tokens[j - 1].text) {
                    bound[j - 1] = true;
                    j -= 1;
                }
            }
            _ => {}
        }
    }
    // The lines of clauses (with an `=`): a generalisable variable's name there is a
    // variable the clause binds, not the generalised one.
    let clauses: std::collections::HashSet<u32> = tokens
        .iter()
        .filter(|t| !t.punct && t.text == "=")
        .map(|t| t.line)
        .collect();
    let mut qualified: HashMap<String, Option<DeclKind>> = HashMap::new();
    let mut out = Vec::new();
    let of_lamd = lamd.then(|| LamdColours::new(scope, &kinds));
    for (i, t) in tokens.iter().enumerate() {
        if let Some(of_lamd) = &of_lamd {
            if t.punct {
                continue;
            }
            if !sites.contains_key(&t.start) {
                let before = i.checked_sub(1).map(|i| tokens[i].text.as_str());
                if let Some(face) = of_lamd.face(t, before) {
                    out.push((t.start, t.end, face));
                    continue;
                }
            }
        }
        if t.punct || bound[i] {
            continue;
        }
        let text = t.text.trim_start_matches('.');
        if !scan::is_name(text) {
            continue;
        }
        let start = t.end - text.chars().count();
        if let Some(kind) = sites.get(&t.start) {
            out.push((t.start, t.end, face(*kind)));
            continue;
        }
        if let Some(end) = modules.get(&t.start) {
            out.push((t.start, *end, face(DeclKind::Module)));
            continue;
        }
        let word: Vec<char> = text.chars().collect();
        match word.iter().rposition(|c| *c == '.') {
            Some(dot) if dot > 0 && dot + 1 < word.len() => {
                if kinds.is_module(text) {
                    out.push((start, t.end, face(DeclKind::Module)));
                    continue;
                }
                out.push((start, start + dot, face(DeclKind::Module)));
                let kind = *qualified
                    .entry(text.to_owned())
                    .or_insert_with(|| scope.lookup(text, None).first().and_then(|c| c.kind));
                if let Some(kind) = kind {
                    out.push((start + dot + 1, t.end, face(kind)));
                }
            }
            _ => {
                if kinds.is_module(text) {
                    out.push((start, t.end, face(DeclKind::Module)));
                } else if let Some(kind) = kinds.of(text, t.start) {
                    if kind != DeclKind::Generalizable || !clauses.contains(&t.line) {
                        out.push((start, t.end, face(kind)));
                    }
                }
            }
        }
    }
    out.extend(holes.into_iter().map(|h| (h.start, h.end, AGDA_GOAL_FACE)));
    out
}

/// A scan to run: of one buffer's text.
struct Job {
    buffer: BufferId,
    state: Option<usize>,
    text: String,
    path: PathBuf,
    /// Wait for the typing to stop first, watching this.
    settle: Option<Arc<AtomicU64>>,
    /// Work out its colours too.
    colour: bool,
    goto: Option<GotoAsk>,
    /// The program that runs Agda, and how to run it: asked once where its data is.
    program: String,
    processes: ProcessAccess,
}

/// How long `agda --print-agda-data-dir` may take.
const DATA_DIR_LIMIT: Duration = Duration::from_secs(10);

/// Where Agda keeps its data (its own library is `lib/prim` there), as `program
/// --print-agda-data-dir` says, else `agda` when `program` is another (R60); `None` when
/// neither can be run or says anything usable.
fn data_dir(processes: &ProcessAccess, program: &str) -> Option<PathBuf> {
    crate::lookup_programs(program)
        .into_iter()
        .find_map(|program| {
            let printed = processes
                .output_within(
                    &ProcessCommand::new(program).arg("--print-agda-data-dir"),
                    &Principal::Core(crate::PACKAGE).into(),
                    DATA_DIR_LIMIT,
                )
                .ok()?;
            let dir = PathBuf::from(String::from_utf8_lossy(&printed).trim());
            dir.is_absolute().then_some(dir)
        })
}

/// Run `job` on this thread: scan the text, find its imports, colour it, look the word up.
fn run(job: Job, cache: &Cache, fs: &edom_api::fs::FileAccess) -> Done {
    if let Some(latest) = &job.settle {
        std::thread::sleep(SETTLE);
        if latest.load(Ordering::Relaxed) != encode(job.state) {
            return Done::Stale { buffer: job.buffer };
        }
    }
    let (processes, program) = (job.processes.clone(), job.program.clone());
    cache.learn_data_dir(move || data_dir(&processes, &program));
    let name = job
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let kind = FileKind::of(&name);
    let chars = scan::code_only(&job.text, kind);
    let tokens = scan::lex(&chars);
    let lamd = crate::library::is_lamd_file(&job.path);
    let own = Arc::new(scan::scan_tokens(&chars, &tokens));
    let cancel = job.goto.as_ref().map(|g| g.reporter.token().clone());
    let mut scope = Scope::build(cache, fs, &job.path, own, cancel.as_ref());
    scope.locals = locals::locals(&chars, &tokens);
    let scope = Arc::new(scope);
    if let Some(ask) = job.goto {
        let (word, found) = lookup_first(&scope, &ask.words, ask.point);
        ask.reporter.done();
        return Done::Goto {
            ask,
            scope,
            word,
            found,
        };
    }
    let colours = job.colour.then(|| {
        let holes = goals::holes(&job.text, kind);
        let mut out = colours(&tokens, &scope, holes, lamd);
        if lamd {
            let letters = scan::letters(&chars, &tokens);
            out.extend(letters.into_iter().map(|(s, e)| (s, e, "agda-string")));
        }
        out
    });
    Done::Scanned {
        buffer: job.buffer,
        state: job.state,
        scope,
        colours,
    }
}

/// `scan`, run on a scan's thread; a panic in it gives [`Done::Failed`] instead of no
/// answer at all, which would leave the scan running for good (spec R36).
fn guarded(buffer: BufferId, goto: Option<GotoAsk>, scan: impl FnOnce() -> Done) -> Done {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(scan)) {
        Ok(done) => done,
        Err(_) => Done::Failed { buffer, goto },
    }
}

/// A buffer of an Agda file to scan.
pub(crate) fn agda_syntactic_attach(ed: &mut Ed, buffer: BufferId) {
    agda_mut(ed).syntactic.known.entry(buffer).or_default();
}

/// A buffer of a LambekD file to scan, which is no Agda buffer otherwise (spec R94).
pub(crate) fn lamd_syntactic_attach(ed: &mut Ed, buffer: BufferId) {
    let known = &mut agda_mut(ed).syntactic.known;
    known.entry(buffer).or_default().lamd = true;
    lamd_keys(ed, buffer, true);
}

pub(crate) fn agda_syntactic_forget(ed: &mut Ed, buffer: BufferId) {
    agda_mut(ed).syntactic.known.remove(&buffer);
}

/// Start the scans that are due and apply those done: whether anything changed.
pub(crate) fn agda_syntactic_poll(ed: &mut Ed) -> bool {
    // What scans found comes as their jobs' (spec/packages/model.md#R28).
    let changed = false;
    // Note each buffer's content, and start the scan that is due.
    let buffers: Vec<BufferId> = agda_ref(ed).syntactic.known.keys().copied().collect();
    let mut due: Option<(BufferId, bool)> = None;
    let main = ed.main_buffer();
    for buffer in buffers {
        let Some(state) = ed.buffer(buffer).map(|b| b.content_state()) else {
            continue;
        };
        let known = &agda_ref(ed).syntactic.known[&buffer];
        known.latest.store(encode(state), Ordering::Relaxed);
        if known.asked != Some(state) && (due.is_none() || buffer == main) {
            due = Some((buffer, known.asked.is_some()));
        }
    }
    if let (None, Some((buffer, settle))) = (agda_ref(ed).syntactic.scanning, due) {
        agda_scan_start(ed, buffer, settle, None);
    }
    changed
}

/// Agda's highlighting has come for `buffer` (`text`: it colours text): it replaces
/// the syntactic colours, and `g d` asks it while the text stays as it is.
pub(crate) fn agda_syntactic_highlighted(ed: &mut Ed, buffer: BufferId, text: bool) {
    let state = ed.buffer(buffer).map(|b| b.content_state());
    let Some(known) = agda_mut(ed).syntactic.known.get_mut(&buffer) else {
        return;
    };
    known.highlighted = state;
    if text && !known.agda {
        known.agda = true;
        ed.clear_ranges(buffer, AGDA_SYNTAX_OWNER);
    }
}

/// Agda's highlighting of `buffer` is gone: the syntactic colours come back.
pub(crate) fn agda_syntactic_unhighlighted(ed: &mut Ed, buffer: BufferId) {
    if let Some(known) = agda_mut(ed).syntactic.known.get_mut(&buffer) {
        known.agda = false;
        known.highlighted = None;
        // Coloured again by the next scan.
        known.asked = None;
    }
}

/// Whether Agda's highlighting of `buffer` is of its text as it is now.
pub(crate) fn agda_highlighting_current(ed: &Ed, buffer: BufferId) -> bool {
    let state = ed.buffer(buffer).map(|b| b.content_state());
    agda_ref(ed)
        .syntactic
        .known
        .get(&buffer)
        .is_some_and(|k| k.highlighted.is_some() && k.highlighted == state)
}

/// The front end changed `buffer` the way Agda expects (a `?` became `{!!}`): its
/// highlighting stays as current as it was.
pub(crate) fn agda_syntactic_keep_current(ed: &mut Ed, buffer: BufferId) {
    let state = ed.buffer(buffer).map(|b| b.content_state());
    if let Some(known) = agda_mut(ed).syntactic.known.get_mut(&buffer) {
        known.highlighted = state;
    }
}

/// Whether `buffer`'s scan is of its text as it is now.
pub(crate) fn agda_scanned(ed: &Ed, buffer: BufferId) -> bool {
    let state = ed.buffer(buffer).map(|b| b.content_state());
    agda_ref(ed)
        .syntactic
        .known
        .get(&buffer)
        .and_then(|k| k.scope.as_ref())
        .is_some_and(|(s, _)| Some(*s) == state)
}

/// `g d` without Agda: go to where the name at point is defined, as the scans say. Fails
/// when they say nothing; with no scan of the text as it is yet, goes (or says so) when it
/// is done.
pub(crate) fn agda_goto_syntactic(
    ed: &mut Ed,
    buffer: BufferId,
    asked: Asked,
) -> Result<(), WireError> {
    if !agda_ref(ed).syntactic.known.contains_key(&buffer) {
        return Err(agda_error(
            "This buffer does not visit a file of Agda or LambekD",
        ));
    }
    let leaf = ed.buf(buffer)?;
    let (point, state) = (leaf.point(), leaf.content_state());
    let too_big = leaf.rope().len_bytes() > MAX_SCAN_TEXT;
    let words = words_at(ed, buffer, point);
    if words.is_empty() {
        return Err(agda_error("No name at point"));
    }
    let scope = agda_ref(ed)
        .syntactic
        .known
        .get(&buffer)
        .and_then(|k| k.scope.clone())
        .filter(|(s, _)| *s == state)
        .map(|(_, scope)| scope);
    if let Some(scope) = scope {
        let (word, found) = lookup_first(&scope, &words, point);
        if found.is_empty() {
            let principal = ed.principal();
            return agda_nothing_found(ed, buffer, principal, not_found(asked, &word), true);
        }
        return agda_go_to_found(ed, asked, &word, &scope, found);
    }
    if too_big {
        // Never scanned (spec R35).
        let principal = ed.principal();
        return agda_nothing_found(ed, buffer, principal, not_found(asked, &words[0]), true);
    }
    if let Some(earlier) = agda_mut(ed).syntactic.goto.take() {
        earlier.reporter.token().cancel();
        earlier.reporter.done();
    }
    let reporter = ed.make_progress_reporter(&format!("Finding {}", words[0]), None);
    let first = words[0].clone();
    let ask = GotoAsk {
        buffer,
        point,
        state,
        words,
        asked,
        principal: ed.principal(),
        reporter,
    };
    agda_mut(ed).syntactic.goto = Some(ask.clone());
    if !agda_scan_start(ed, buffer, false, Some(ask)) {
        if let Some(ask) = agda_mut(ed).syntactic.goto.take() {
            ask.reporter.done();
        }
        return Err(agda_error(scan_failed(&first)));
    }
    Ok(())
}

/// Start a scan of `buffer` on a thread: whether one started.
fn agda_scan_start(ed: &mut Ed, buffer: BufferId, settle: bool, goto: Option<GotoAsk>) -> bool {
    let Some(leaf) = ed.buffer(buffer) else {
        return false;
    };
    let state = leaf.content_state();
    let too_big = leaf.rope().len_bytes() > MAX_SCAN_TEXT;
    let rope = leaf.rope().clone();
    let Some(path) = ed.buffer_file(buffer).map(std::path::Path::to_path_buf) else {
        return false;
    };
    if too_big {
        // Not scanned, and no colours of an earlier, smaller text (spec R35).
        if let Some(known) = agda_mut(ed).syntactic.known.get_mut(&buffer) {
            known.asked = Some(state);
            known.scope = None;
        }
        ed.clear_ranges(buffer, AGDA_SYNTAX_OWNER);
        return false;
    }
    let syntactic = &agda_ref(ed).syntactic;
    let Some(known) = syntactic.known.get(&buffer) else {
        return false;
    };
    let colour = !known.agda;
    let latest = known.latest.clone();
    let cache = syntactic.cache.clone();
    let fs = ed.files().clone();
    let (program, processes) = (crate::agda_program(ed), ed.processes().clone());
    let is_goto = goto.is_some();
    let failed_goto = goto.clone();
    let work = move |_: &edom_api::job::JobCtx<'_>| {
        let job = Job {
            buffer,
            state,
            text: rope.to_string(),
            path,
            settle: settle.then_some(latest),
            colour,
            goto,
            program,
            processes,
        };
        guarded(buffer, failed_goto, || run(job, &cache, &fs))
    };
    let started = ed
        .spawn_job(edom_api::job::Job::new("agda-scan"), work, |ed, done| {
            agda_scan_done(ed, done);
        })
        .is_ok();
    if started && !is_goto {
        let syntactic = &mut agda_mut(ed).syntactic;
        syntactic.scanning = Some(buffer);
        if let Some(known) = syntactic.known.get_mut(&buffer) {
            known.asked = Some(state);
        }
    }
    // Not started: the next poll may try again (spec R36).
    started
}

fn agda_scan_done(ed: &mut Ed, done: Done) -> bool {
    match done {
        Done::Failed { buffer, goto: None } => {
            // Later scans go on; this text is not tried again until it changes, so a
            // text that makes the scan panic does not make it panic on every poll.
            let syntactic = &mut agda_mut(ed).syntactic;
            if syntactic.scanning == Some(buffer) {
                syntactic.scanning = None;
            }
            false
        }
        Done::Failed {
            goto: Some(ask), ..
        } => {
            let wanted = agda_ref(ed)
                .syntactic
                .goto
                .as_ref()
                .is_some_and(|g| g.reporter.id() == ask.reporter.id());
            ask.reporter.done();
            if wanted {
                agda_mut(ed).syntactic.goto = None;
                let word = ask.words.first().cloned().unwrap_or_default();
                let error = agda_error(scan_failed(&word));
                let here = ed.main_buffer() == ask.buffer
                    && ed
                        .buffer(ask.buffer)
                        .is_some_and(|b| b.point() == ask.point);
                let outcome = match here {
                    true => agda_nothing_found(ed, ask.buffer, ask.principal, error, false),
                    false => Err(error),
                };
                if let Err(error) = outcome {
                    ed.set_message(error.message);
                }
            }
            wanted
        }
        Done::Stale { buffer } => {
            let syntactic = &mut agda_mut(ed).syntactic;
            syntactic.scanning = None;
            // Asked again by the next poll.
            // Asked again by the next poll, after the typing settles again: no content
            // state is `usize::MAX`.
            if let Some(known) = syntactic.known.get_mut(&buffer) {
                known.asked = Some(Some(usize::MAX));
            }
            false
        }
        Done::Scanned {
            buffer,
            state,
            scope,
            colours,
        } => {
            agda_mut(ed).syntactic.scanning = None;
            let current = ed.buffer(buffer).map(|b| b.content_state());
            if current != Some(state) {
                return false;
            }
            let agda = match agda_mut(ed).syntactic.known.get_mut(&buffer) {
                Some(known) => {
                    known.scope = Some((state, scope));
                    known.agda
                }
                None => return false,
            };
            match colours {
                Some(colours) if !agda => {
                    agda_apply_colours(ed, buffer, colours);
                    true
                }
                _ => false,
            }
        }
        Done::Goto {
            ask,
            scope,
            word,
            found,
        } => {
            let wanted = agda_ref(ed)
                .syntactic
                .goto
                .as_ref()
                .is_some_and(|g| g.reporter.id() == ask.reporter.id());
            if !wanted {
                return false;
            }
            agda_mut(ed).syntactic.goto = None;
            let Some(leaf) = ed.buffer(ask.buffer) else {
                return false;
            };
            let (point, state) = (leaf.point(), leaf.content_state());
            if state == ask.state {
                if let Some(known) = agda_mut(ed).syntactic.known.get_mut(&ask.buffer) {
                    known.scope = Some((state, scope.clone()));
                }
            }
            // Gone elsewhere meanwhile: the owner has moved on.
            if ed.main_buffer() != ask.buffer || point != ask.point || ask.reporter.is_cancelled() {
                return false;
            }
            let outcome = match found.is_empty() {
                true => {
                    let error = not_found(ask.asked, &word);
                    agda_nothing_found(ed, ask.buffer, ask.principal, error, false)
                }
                false => agda_go_to_found(ed, ask.asked, &word, &scope, found),
            };
            if let Err(error) = outcome {
                ed.set_message(error.message);
            }
            true
        }
    }
}

fn agda_apply_colours(ed: &mut Ed, buffer: BufferId, colours: Vec<Colour>) {
    let ranges = colours
        .into_iter()
        .map(|(start, end, face)| RangeSpec::face(start, end, face))
        .collect();
    ed.replace_ranges_of(buffer, AGDA_SYNTAX_OWNER, ranges);
}

fn agda_go_to_found(
    ed: &mut Ed,
    asked: Asked,
    word: &str,
    scope: &Scope,
    found: Vec<Candidate>,
) -> Result<(), WireError> {
    match found.as_slice() {
        [] => Err(not_found(asked, word)),
        [one] => {
            ed.remember_jump();
            let target = ed.open_file(&one.path)?;
            let at = LinePos {
                line: one.line,
                character: one.col16,
            };
            let pos = edom_api::char_pos(ed.buf(target)?.rope(), at);
            ed.set_point(target, pos)?;
            ed.windows_after_command();
            Ok(())
        }
        many => {
            let root = ed
                .project_of(scope.path.parent().unwrap_or(&scope.path))
                .or_else(|| scope.path.parent().map(std::path::Path::to_path_buf))
                .unwrap_or_default();
            let places = many
                .iter()
                .map(|c| FilePlace {
                    path: c.path.clone(),
                    line: c.line,
                    character: c.col16,
                    note: None,
                })
                .collect();
            ed.remember_jump();
            ed.pick_places(root, format!("Definitions of {word}: "), places)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: packages/agda#R36
    #[test]
    fn a_scan_that_panics_gives_a_failure_not_silence() {
        let done = guarded(7, None, || panic!("the scan broke"));
        assert!(matches!(
            done,
            Done::Failed {
                buffer: 7,
                goto: None
            }
        ));
        let done = guarded(7, None, || Done::Stale { buffer: 7 });
        assert!(matches!(done, Done::Stale { buffer: 7 }));
        assert_eq!(
            scan_failed("fst"),
            "Cannot find fst without loading: the scan failed"
        );
    }
}

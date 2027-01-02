//! Agda's front end, the package `agda` (decision 0039, AGDA-0015; it was
//! `core/src/agda/`): what agda2-mode does, over `agda --interaction`, the protocol
//! agda2-mode speaks (AGDA-0025).
//!
//! - **Buffers.** A buffer that visits an Agda file (`.agda`, `.lagda`, `.lagda.md`, ...) gets
//!   the `agda` layer (agda2-mode's `C-c` keys, in every evil state as in agda2-mode, and
//!   `M-.`), the `agda/normal` layer (`g d`, the owner's evil binding) and the Agda input
//!   method, which this package defines ([`input`], decision 0152) over the core's TeX. The
//!   core leaves `C-c` free for Lisp in every other buffer.
//! - **The process.** One `agda --interaction` (the setting `agda-program-name`,
//!   agda2-mode's `agda2-program-name`, names the program), started through the choke point
//!   ([`Ed::start_process_to`], principal `Core("edom-agda")`) by the first command that
//!   needs it. Its output is split into lines and read as Lisp data, never evaluated, on a
//!   thread of its own (`protocol.rs`), which also takes in the highlighting files Agda
//!   names; [`Ed::poll_background`] applies the replies. One command runs at a time, as in
//!   agda2-mode; Agda's prompt says when it is done, and the replies Agda tagged to run
//!   after it run then, in its order. Another program than `agda` is asked its `--version`
//!   once, on a thread, for `*Agda Version*` (spec R62).
//! - **Goals** are found in the text after a load, as agda2-mode finds them (`goals.rs`), and
//!   become ranges that move with edits (the core's ranges, owner `agda-goal`), drawn with a
//!   background and their number after them. A `?` becomes `{!!}`.
//! - **Highlighting** from Agda's replies becomes ranges (owner `agda`) whose faces
//!   (`agda-keyword`, `agda-function`, ...) the renderer colours from the theme, over the
//!   tree-sitter colours, and whose values hold the definition site for `g d` / `M-.`.
//!   Highlighting, and a clearing of it, is dropped when the buffer changed after the
//!   command was sent.
//! - **Before a load** (`syntactic.rs`, AGDA-0018 and AGDA-0019): the file and the modules
//!   it imports are read on a thread and scanned for what they declare (`scan.rs`,
//!   `library.rs`), which colours the names the file uses with the same faces and answers
//!   `g d` until Agda's highlighting is there, and again after the text changed from it.
//! - **The information window**: the `*Agda information*` buffer, Agda's text as Agda sent
//!   it, drawn with Agda's annotations, under the title Agda gives in its mode line (as
//!   agda2-mode's), shown in a window 80
//!   columns wide to the right of the file's window (the owner's `display-buffer-alist`
//!   entry), reused while it shows. It belongs to the workspace of the file Agda last
//!   checked, and moves (closing its window behind it) when a file in another workspace
//!   is checked (AGDA-0017). What Agda says goes to the workspace of the command it
//!   answers, or of the command sent last, never to the one on screen (AGDA-0023).
//!
//! See docs/design/decisions/agda.md.

mod editing;
pub mod faces;
mod functions;
mod goals;
pub mod input;
mod library;
mod locals;
mod protocol;
mod scan;
mod syntactic;

// Beyond the protocol: the information buffer drawn, the menus, compiling, the
// highlighting level, Agda's status and progress, and the goals panel (AGDA-0040 on).
mod compile;
mod features;
mod info;
mod menus;
mod panel;
mod progress;
mod sections;

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use edom_protocol::{BufferId, Effect, TxnSource, Value, WireError};

pub use compile::{AGDA_BACKENDS, AGDA_BACKEND_SETTING, AGDA_PAYLOAD_SETTING};
use edom_api::evil::EVIL_STATE_PRECEDENCE;
use edom_api::here;
use edom_api::job::{Job, JobCtx};
use edom_api::package::{
    event, service, MajorMode, Manifest, NativePackage, SettingKind, SettingSpec, SPECIAL_MODE,
};
use edom_api::process::{Principal, ProcessCommand, ProcessErrorKind};
use edom_api::process::{ProcessEvent, ProcessId, ProcessStream};
use edom_api::Command;
use edom_api::{
    AfterPrompt, Axis, Buffer, Direction, DisplayAction, Ed, InputMethod, ModeLineJob, NodeId,
    Prompt, WindowId,
};
pub use features::{is_ragda, AGDA_LEVELS, AGDA_LEVEL_SETTING, AGDA_RICH_SETTING};
use goals::{FileKind, Hole};
pub use info::{AGDA_INFO_LAYER, AGDA_INFO_OWNER, AGDA_INFO_TITLE_FACE};
pub use menus::{AGDA_GOAL_MENU, AGDA_MENU, GOAL_ENTRIES, MAIN_ENTRIES};
pub use panel::{AGDA_GOALS_BUFFER, AGDA_GOALS_MODE};
pub use protocol::Annotation as AgdaAnnotation;
use protocol::{Given, Line, Lines, Pn, Reply, Response};
pub use syntactic::AGDA_SYNTAX_OWNER;
use syntactic::{
    agda_highlighting_current, agda_syntactic_attach, agda_syntactic_forget,
    agda_syntactic_highlighted, agda_syntactic_keep_current, agda_syntactic_poll,
    agda_syntactic_unhighlighted,
};

/// The package's name, and its principal's: the programs it runs are Agda.
pub const PACKAGE: &str = "edom-agda";

/// The layer of agda2-mode's keys, on in the buffers of Agda files.
pub const AGDA_LAYER: &str = "agda";
/// Its keys for evil's normal state only (`g d`).
pub const AGDA_NORMAL_LAYER: &str = "agda/normal";
/// Above `global` and the per-buffer layers, below evil's state layers: evil binds none of
/// agda2-mode's keys, which therefore work in every state, as in agda2-mode.
pub const AGDA_PRECEDENCE: i32 = 150;
/// Above evil's normal-state layer, whose `g d` it replaces in Agda buffers.
pub const AGDA_NORMAL_PRECEDENCE: i32 = EVIL_STATE_PRECEDENCE + 10;
/// The layer of the keys in a buffer of LambekD: `M-.` only (spec R94). Above its mode's
/// and minor modes' keys, whichever is turned on first.
pub const LAMD_LAYER: &str = "agda-lamd";
/// Its keys for evil's normal state only (`g d`).
pub const LAMD_NORMAL_LAYER: &str = "agda-lamd/normal";
/// Above the evil-state keys of major modes (40 above evil's) and minor modes (50).
const LAMD_NORMAL_PRECEDENCE: i32 = EVIL_STATE_PRECEDENCE + 55;
/// The owner of the highlighting ranges.
pub const AGDA_HIGHLIGHT_OWNER: &str = "agda";
/// The owner of the goal ranges.
pub const AGDA_GOAL_OWNER: &str = "agda-goal";
/// The face of a goal.
pub const AGDA_GOAL_FACE: &str = "agda-goal";
/// The name of the information buffer.
pub const AGDA_INFO_BUFFER: &str = "*Agda information*";
/// The information buffer's major mode (decision 0097).
pub const AGDA_INFO_MODE: &str = "agda2-info-mode";
/// The error kind of the front end's errors.
pub const AGDA_ERROR: &str = "agda-error";
/// The width of the information window when it is made, and the most it is fitted to, in
/// columns.
const INFO_COLUMNS: f64 = 80.0;
/// The least the information window is fitted to beside the file: `*All Done*` and a margin.
const INFO_MIN_COLUMNS: usize = 20;
/// The least the information window is fitted to above or below the file, in lines.
const INFO_MIN_LINES: usize = 2;
/// The most of its frame's lines the information window is fitted to above or below the
/// file, as agda2-mode's `agda2-information-window-max-height` (0.35).
const INFO_MAX_HEIGHT: f64 = 0.35;

/// The aspects whose faces colour text, in the order that decides between two.
const TEXT_ASPECTS: [&str; 22] = [
    "keyword",
    "comment",
    "markup",
    "string",
    "number",
    "symbol",
    "primitivetype",
    "bound",
    "generalizable",
    "inductiveconstructor",
    "coinductiveconstructor",
    "datatype",
    "field",
    "function",
    "module",
    "postulate",
    "pragma",
    "primitive",
    "macro",
    "record",
    "dotted",
    "operator",
];

/// The aspects whose faces are backgrounds: problems, and what is being checked.
const BACKGROUND_ASPECTS: [&str; 16] = [
    "error",
    "errorwarning",
    "unsolvedmeta",
    "unsolvedconstraint",
    "terminationproblem",
    "deadcode",
    "shadowingintelescope",
    "coverageproblem",
    "positivityproblem",
    "incompletepattern",
    "catchallclause",
    "confluenceproblem",
    "cosmeticproblem",
    "instanceproblem",
    "missingdefinition",
    "typechecks",
];

/// Whether `path` names a file of Agda's: `.agda` or a literate `.lagda` of any kind.
pub fn is_agda_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    name.ends_with(".agda") || name.ends_with(".lagda") || name.contains(".lagda.")
}

/// A goal of a buffer: its number and where its `{! !}` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgdaGoal {
    pub id: u64,
    pub start: usize,
    pub end: usize,
}

/// What a session's reader thread found.
#[derive(Debug)]
enum Incoming {
    Reply(Reply),
    Stderr(String),
    Exit(Option<i32>),
    /// A line over [`protocol::MAX_LINE`] was dropped (spec R41).
    TooLong,
}

/// The command Agda is running.
#[derive(Debug, Clone)]
struct Running {
    buffer: BufferId,
    /// Its number among the commands sent: it is done when Agda has printed its prompt
    /// once more than this.
    number: u64,
    /// The buffer's content when it was sent: highlighting applies only to that.
    state: Option<usize>,
    /// Highlighting still applies (a give has not changed the text Agda knows).
    highlight: bool,
    /// Load the file again when it is done (after a case split).
    reload: bool,
    /// Where the command was run (R20, R58).
    origin: Origin,
    /// The goal a goal command runs on: a case split rewrites its clause.
    goal: Option<u64>,
}

/// Where a command was run: the workspace, and the window whose keys ran it if it showed
/// the file. Its information goes there and nowhere else (R20, R58, AGDA-0023).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Origin {
    workspace: NodeId,
    window: Option<WindowId>,
}

/// A command waiting for the one running.
#[derive(Debug, Clone)]
struct Queued {
    buffer: BufferId,
    command: String,
    highlight: bool,
    save: bool,
    /// Where the command that queued it was run (R58).
    origin: Origin,
}

struct Session {
    process: ProcessId,
    /// Prompts seen and commands sent.
    prompts: u64,
    sent: u64,
    running: Option<Running>,
    queue: VecDeque<Queued>,
    /// The end of what it printed on standard error.
    stderr: String,
    /// The directories of the files it was sent commands about: when one stops being
    /// trusted, Agda stops (R52).
    dirs: HashSet<PathBuf>,
    /// The program that runs Agda when it is not plain `agda`, as `*Agda Version*`
    /// names it (R62).
    run_by: Option<RunBy>,
    /// What Agda said of its version last, before the line that names the program.
    version: Option<String>,
    /// The replies Agda tagged `((last . N) . FORM)`, waiting for its prompt, with N.
    last: Vec<(i64, Response)>,
}

/// A program other than `agda` that runs Agda, as `*Agda Version*` names it (R62).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RunBy {
    /// Its name, as the setting gives it.
    name: String,
    /// Where it was found, once looked up: on `PATH`, or the path the setting names.
    path: Option<PathBuf>,
    /// The first line of its `--version`, once it has answered.
    version: Option<String>,
}

impl RunBy {
    /// `Run by NAME (PATH): VERSION`, without what is not known (yet).
    fn line(&self) -> String {
        let mut out = format!("Run by {}", self.name);
        if let Some(path) = &self.path {
            out.push_str(&format!(" ({})", path.display()));
        }
        if let Some(version) = &self.version {
            out.push_str(&format!(": {version}"));
        }
        out
    }
}

/// How long `PROGRAM --version` may take (R62).
const VERSION_LIMIT: Duration = Duration::from_secs(10);

/// The most characters of the first line of `PROGRAM --version` shown (R62).
const VERSION_MAX_CHARS: usize = 200;

/// Where `program` is: the path itself when it names one, else the first executable file
/// of that name in an absolute directory of `path` (the `PATH` it is started with, as
/// the process choke point looks it up; a project's environment is not consulted).
pub(crate) fn program_path(
    fs: &edom_api::fs::FileAccess,
    program: &str,
    path: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    if program.contains('/') {
        return Some(PathBuf::from(program));
    }
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(program))
        .find(|candidate| {
            fs.metadata(candidate).is_ok_and(|m| {
                m.kind == edom_api::fs::FileKind::File
                    && m.mode.is_none_or(|mode| mode & 0o111 != 0)
            })
        })
}

/// The first line `program --version` prints, if it says one within [`VERSION_LIMIT`]
/// and exits with status 0, cut to [`VERSION_MAX_CHARS`] characters.
fn program_version(
    processes: &edom_api::ProcessAccess,
    command: &ProcessCommand,
) -> Option<String> {
    let printed = processes
        .output_within(command, &Principal::Core(PACKAGE).into(), VERSION_LIMIT)
        .ok()?;
    let text = String::from_utf8_lossy(&printed);
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(
        line.chars()
            .filter(|c| !c.is_control())
            .take(VERSION_MAX_CHARS)
            .collect(),
    )
}

#[derive(Default)]
pub(crate) struct AgdaState {
    session: Option<Session>,
    /// The buffers of Agda files.
    buffers: HashSet<BufferId>,
    info: Option<BufferId>,
    /// The title of what the information buffer shows.
    info_title: String,
    /// What the last status said (`agda2-status-action`): `Checked`, `ShowImplicit`,
    /// `ShowIrrelevant`, those that hold.
    status: Vec<String>,
    /// The annotations Agda sent with the text the information buffer shows, their
    /// offsets from the start of its text (R18).
    info_annotations: Vec<AgdaAnnotation>,
    /// The text Agda sent to the information buffer (of this buffer), whole: what the
    /// buffer shows but for the sections folded (R92).
    info_text: (Option<BufferId>, String),
    /// `*Agda debug*`, once Agda said something there (`agda2-verbose`), and the
    /// annotations of its text, their offsets from its start.
    debug: Option<BufferId>,
    debug_annotations: Vec<AgdaAnnotation>,
    /// The file of the command sent last and where it was run: what Agda says when no
    /// command is running goes there, never to the workspace on screen (R58).
    last: Option<(BufferId, Origin)>,
    /// A `C-u g d` that loaded the file first, and where it was pressed: go to the
    /// definition of what is there once that load is done (a load that ends in an error
    /// moves point).
    pending_goto: Option<(BufferId, usize)>,
    /// What is known of the buffers without Agda: their scans, colours and scopes.
    syntactic: syntactic::Syntactic,
}

/// What is said when Agda printed a line over [`protocol::MAX_LINE`] (spec R41).
const TOO_LONG: &str = "Agda printed a line over 256 MiB; it was dropped";

/// The most lines of running information `*Type-checking*` keeps (spec R46).
const MAX_RUNNING_LINES: usize = 10_000;

fn agda_error(message: impl Into<String>) -> WireError {
    WireError::new(AGDA_ERROR, message)
}

fn busy() -> WireError {
    agda_error("Agda has not finished the last command (agda2-abort stops it, agda2-restart starts Agda again)")
}

/// The normalisation a prefix argument asks for: none, `C-u`, `C-u C-u`, anything else.
fn rewrite(prefix: Option<i64>, as_is: bool) -> &'static str {
    match (prefix, as_is) {
        (None, false) => "Simplified",
        (None, true) => "AsIs",
        (Some(4), false) => "Instantiated",
        (Some(4), true) => "Simplified",
        (Some(16), _) => "Normalised",
        _ => "HeadNormal",
    }
}

fn compute_mode(prefix: Option<i64>) -> &'static str {
    match prefix {
        None => "DefaultCompute",
        Some(4) => "IgnoreAbstract",
        Some(16) => "UseShowInstance",
        _ => "HeadCompute",
    }
}

/// Where the input of a goal command comes from.
#[derive(Debug, Clone, Copy)]
enum Want {
    /// No input.
    Nothing,
    /// The goal's text, whatever it is.
    Goal,
    /// The goal's text, or, when it is blank, an answer to this prompt.
    Ask(&'static str),
}

/// Read what the process prints until it ends, as replies, posted to the editor's thread.
/// A highlighting file Agda names in `tmp`, its temporary directory, is read and deleted
/// here, off the editor's thread (R65).
fn read_replies(
    events: Receiver<ProcessEvent>,
    ctx: &JobCtx<'_>,
    process: ProcessId,
    files: edom_api::fs::FileAccess,
    tmp: PathBuf,
) {
    let mut lines = Lines::default();
    for event in events {
        let mut found = Vec::new();
        let mut end = false;
        match event {
            ProcessEvent::Output {
                stream: ProcessStream::Stdout,
                text,
                ..
            } => {
                for line in lines.push(&text) {
                    found.push(match line {
                        Line::Prompt => Incoming::Reply(Reply::now(Response::Ready)),
                        Line::Text(text) => {
                            let mut reply = protocol::parse(&text);
                            if let Response::HighlightFile(path) = &reply.response {
                                reply.response =
                                    protocol::take_highlighting_file(&files, &tmp, path)
                                        .unwrap_or(Response::Other(text));
                            }
                            Incoming::Reply(reply)
                        }
                        Line::TooLong => Incoming::TooLong,
                    });
                }
            }
            ProcessEvent::Output { text, .. } => found.push(Incoming::Stderr(text)),
            ProcessEvent::Exit { code, .. } => {
                found.push(Incoming::Exit(code));
                end = true;
            }
        }
        if !found.is_empty() {
            ctx.post(move |ed| agda_arrived(ed, process, found));
        }
        if end {
            break;
        }
    }
}

/// What the reader of Agda `process` brought, on the editor's thread; nothing once that
/// session has ended (another Agda's replies are not this one's).
fn agda_arrived(ed: &mut Ed, process: ProcessId, arrived: Vec<Incoming>) {
    if agda_ref(ed).session.as_ref().map(|s| s.process) != Some(process) {
        return;
    }
    for incoming in arrived {
        match incoming {
            Incoming::Reply(reply) => agda_reply(ed, reply),
            Incoming::Stderr(text) => {
                if let Some(session) = &mut agda_mut(ed).session {
                    session.stderr.push_str(&text);
                    let keep = session.stderr.len().saturating_sub(16 * 1024);
                    if keep > 0 {
                        let cut = (keep..session.stderr.len())
                            .find(|i| session.stderr.is_char_boundary(*i))
                            .unwrap_or(session.stderr.len());
                        session.stderr.drain(..cut);
                    }
                }
            }
            Incoming::Exit(code) => {
                agda_stopped(ed, Some(code));
                break;
            }
            Incoming::TooLong => {
                ed.set_message(TOO_LONG);
            }
        }
        if agda_ref(ed).session.is_none() {
            break;
        }
    }
    agda_next(ed);
}

/// The setting naming the program Agda is run with: agda2-mode's `agda2-program-name`, under
/// the package's name (decision 0133).
pub const AGDA_PROGRAM_SETTING: &str = "edom-agda-program-name";

/// The setting that says whether the information window is fitted to what it shows (R59),
/// as agda2-mode fits it with `fit-window-to-buffer`; on by default.
pub const AGDA_FIT_SETTING: &str = "edom-agda-information-window-fit";

/// The program that runs Agda: the setting [`AGDA_PROGRAM_SETTING`], else `agda`.
pub(crate) fn agda_program(ed: &Ed<'_>) -> String {
    ed.setting::<String>(AGDA_PROGRAM_SETTING)
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| "agda".to_owned())
}

/// The programs asked where Agda's files are (its Emacs mode, its data directory), in
/// order: `program`, then the manifest's `agda` when `program` is another, for a program
/// that runs `--interaction` but cannot answer those (a port of Agda).
pub(crate) fn lookup_programs(program: &str) -> Vec<&str> {
    if program == "agda" {
        vec![program]
    } else {
        vec![program, "agda"]
    }
}

/// What the package adds to the editor.
pub trait Agda {
    /// Whether Agda is running.
    fn agda_running(&self) -> bool;
    /// Whether a command of Agda's is running or waiting.
    fn agda_busy(&self) -> bool;
    /// What Agda is doing for `buffer`, for its mode line: `checking M` while it says it
    /// checks module `M` (with how many modules it has checked so far when more than one),
    /// `agda` while another command of the buffer's runs. `None` when nothing of the
    /// buffer's runs.
    fn agda_progress(&self, buffer: BufferId) -> Option<String>;
    /// Whether Agda's last status said the file is type-checked.
    fn agda_checked(&self) -> bool;
    /// What Agda's last status said (`agda2-status-action`): those of `Checked`,
    /// `ShowImplicit` and `ShowIrrelevant` that hold.
    fn agda_status(&self) -> &[String];
    /// The annotations Agda sent with the text the information buffer shows, at their
    /// places in the buffer: its aspects (`function`, `bound`, ...) and where the names in
    /// it are defined.
    fn agda_info_annotations(&self) -> Vec<AgdaAnnotation>;
    /// The annotations Agda sent with its debug output (`agda2-verbose`), at their places
    /// in `*Agda debug*`.
    fn agda_debug_annotations(&self) -> &[AgdaAnnotation];
    /// The information buffer, once something was shown in it.
    fn agda_info_buffer(&self) -> Option<BufferId>;
    /// The title of what the information buffer shows (`*All Goals*`).
    fn agda_info_title(&self) -> &str;
    /// The goals of `buffer`, in order.
    fn agda_goals(&self, buffer: BufferId) -> Vec<AgdaGoal>;
    /// The goal at `pos` of `buffer`.
    fn agda_goal_at(&self, buffer: BufferId, pos: usize) -> Option<AgdaGoal>;
    /// Whether `buffer` is an Agda buffer.
    fn is_agda_buffer(&self, buffer: BufferId) -> bool;
    /// Load the file of `buffer` (agda2-load): save it, type-check it, highlight it and
    /// number its goals.
    fn agda_load(&mut self, buffer: BufferId) -> Result<(), WireError>;
    /// Move point into the next goal after it (or before it, `forward` false), wrapping.
    fn agda_move_to_goal(&mut self, buffer: BufferId, forward: bool) -> Result<(), WireError>;
    /// Go to where the name at point is defined: as Agda's highlighting says while it is
    /// of the text as it is, else as the file and its imports say, read without Agda
    /// (AGDA-0018). With `load`, load the file first and go as Agda says.
    fn agda_goto_definition(&mut self, buffer: BufferId, load: bool) -> Result<(), WireError>;
    /// Whether the scan of `buffer` without Agda (for `g d` and its colours) is of its
    /// text as it is now.
    fn agda_scanned(&self, buffer: BufferId) -> bool;
    /// Stop Agda and forget what it said about the buffers (agda2-quit).
    fn agda_quit(&mut self);
    /// Trust was withdrawn: stop Agda if it checked files in a directory no longer
    /// trusted (R52).
    fn agda_trust_changed(&mut self);
    /// Forget the goals and highlighting of `buffer`.
    fn agda_remove_annotations(&mut self, buffer: BufferId);
    /// Ask Agda to stop the command it runs.
    fn agda_abort(&mut self, buffer: BufferId) -> Result<(), WireError>;
}

impl Agda for Ed<'_> {
    fn agda_running(&self) -> bool {
        agda_ref(self).session.is_some()
    }

    fn agda_busy(&self) -> bool {
        agda_ref(self)
            .session
            .as_ref()
            .is_some_and(|s| s.running.is_some() || !s.queue.is_empty())
    }

    fn agda_progress(&self, buffer: BufferId) -> Option<String> {
        let running = agda_ref(self).session.as_ref()?.running.as_ref()?;
        if running.buffer != buffer {
            return None;
        }
        Some(progress::mode_line(self).unwrap_or_else(|| "agda".to_owned()))
    }

    fn agda_checked(&self) -> bool {
        agda_ref(self).status.iter().any(|s| s == "Checked")
    }

    fn agda_debug_annotations(&self) -> &[AgdaAnnotation] {
        &agda_ref(self).debug_annotations
    }

    fn agda_status(&self) -> &[String] {
        &agda_ref(self).status
    }

    fn agda_info_annotations(&self) -> Vec<AgdaAnnotation> {
        agda_ref(self).info_annotations.clone()
    }

    fn agda_info_buffer(&self) -> Option<BufferId> {
        agda_ref(self).info.filter(|b| self.buffer(*b).is_some())
    }

    fn agda_info_title(&self) -> &str {
        &agda_ref(self).info_title
    }

    fn agda_goals(&self, buffer: BufferId) -> Vec<AgdaGoal> {
        let mut goals: Vec<AgdaGoal> = self
            .ranges(buffer)
            .iter()
            .filter(|r| &*r.owner == AGDA_GOAL_OWNER)
            .filter_map(|r| match r.value {
                Value::Int(id) => Some(AgdaGoal {
                    id: u64::try_from(id).ok()?,
                    start: r.start,
                    end: r.end,
                }),
                _ => None,
            })
            .collect();
        goals.sort_by_key(|g| g.start);
        goals
    }

    fn agda_goal_at(&self, buffer: BufferId, pos: usize) -> Option<AgdaGoal> {
        self.agda_goals(buffer)
            .into_iter()
            .find(|g| g.start <= pos && pos < g.end)
    }

    fn is_agda_buffer(&self, buffer: BufferId) -> bool {
        agda_ref(self).buffers.contains(&buffer)
    }

    fn agda_load(&mut self, buffer: BufferId) -> Result<(), WireError> {
        let file = agda_file(self, buffer)?;
        agda_go(
            self,
            buffer,
            true,
            true,
            &editing::load_command(self, &file),
        )
    }

    fn agda_move_to_goal(&mut self, buffer: BufferId, forward: bool) -> Result<(), WireError> {
        let point = self.buf(buffer)?.point();
        let goals = self.agda_goals(buffer);
        let target = if forward {
            goals
                .iter()
                .find(|g| g.start + 2 > point)
                .or_else(|| goals.first())
                .map(|g| g.start + 2)
        } else {
            goals
                .iter()
                .rev()
                .find(|g| g.end.saturating_sub(2) < point)
                .or_else(|| goals.last())
                .map(|g| g.end.saturating_sub(2))
        };
        match target {
            Some(pos) => self.set_point(buffer, pos),
            None => {
                self.set_message("This buffer has no goals");
                Ok(())
            }
        }
    }

    fn agda_goto_definition(&mut self, buffer: BufferId, load: bool) -> Result<(), WireError> {
        if load {
            return agda_goto_definition_or_load(self, buffer, true);
        }
        if agda_precise_site(self, buffer).is_some() {
            return agda_goto_definition_or_load(self, buffer, false);
        }
        syntactic::agda_goto_syntactic(self, buffer, syntactic::Asked::Agda)
    }

    fn agda_scanned(&self, buffer: BufferId) -> bool {
        syntactic::agda_scanned(self, buffer)
    }

    // spec: packages/agda#R52
    fn agda_trust_changed(&mut self) {
        let Some(session) = &agda_ref(self).session else {
            return;
        };
        let Some(dir) = session
            .dirs
            .iter()
            .find(|dir| !self.is_trusted(dir))
            .cloned()
        else {
            return;
        };
        // As agda2-restart stops it: the goals and highlighting stay.
        features::stopped(self);
        agda_mut(self).pending_goto = None;
        if let Some(session) = agda_mut(self).session.take() {
            self.process_forget(session.process);
        }
        self.set_message(format!(
            "Agda stopped: {} is no longer trusted",
            dir.display()
        ));
    }

    fn agda_quit(&mut self) {
        features::stopped(self);
        agda_mut(self).pending_goto = None;
        if let Some(session) = agda_mut(self).session.take() {
            self.process_forget(session.process);
        }
        let buffers: Vec<BufferId> = agda_ref(self).buffers.iter().copied().collect();
        for buffer in buffers {
            self.agda_remove_annotations(buffer);
        }
    }

    fn agda_remove_annotations(&mut self, buffer: BufferId) {
        self.clear_ranges(buffer, AGDA_GOAL_OWNER);
        self.clear_ranges(buffer, AGDA_HIGHLIGHT_OWNER);
        agda_syntactic_unhighlighted(self, buffer);
    }

    fn agda_abort(&mut self, buffer: BufferId) -> Result<(), WireError> {
        let Some(session) = &agda_ref(self).session else {
            return Err(agda_error("Agda is not running"));
        };
        if session.running.is_none() {
            return Err(agda_error("Agda is not busy"));
        }
        let process = session.process;
        let file = agda_file(self, buffer)?;
        let line = protocol::iotcm(&file, false, "Cmd_abort");
        if let Some(session) = &mut agda_mut(self).session {
            session.queue.clear();
        }
        self.process_send(process, line.as_bytes())
            .map_err(|e| agda_error(e.message))
    }
}

/// Goal `id` of `buffer`, if its range still holds a whole `{! ... !}` (at least 4
/// characters): a reply that edits a goal applies only then (spec R44).
fn intact_goal(ed: &Ed, buffer: BufferId, id: u64) -> Option<AgdaGoal> {
    let goal = agda_goal(ed, buffer, id)?;
    if goal.end < goal.start + 4 {
        return None;
    }
    let text = ed.buffer(buffer)?.substring(goal.start, goal.end).ok()?;
    (text.starts_with("{!") && text.ends_with("!}")).then_some(goal)
}

/// The definition site of Agda's highlighting at `pos` of `buffer`, if it gives one.
fn highlighted_site(ed: &Ed, buffer: BufferId, pos: usize) -> Option<(PathBuf, usize)> {
    ed.ranges_at(buffer, pos).into_iter().find_map(|r| {
        if &*r.owner != AGDA_HIGHLIGHT_OWNER {
            return None;
        }
        match &r.value {
            Value::List(items) => match items.as_slice() {
                [Value::Str(file), Value::Int(pos)] => {
                    Some((PathBuf::from(file), usize::try_from(*pos).unwrap_or(1)))
                }
                _ => None,
            },
            _ => None,
        }
    })
}

/// `text` (lines each ending in a break) with at most its last `max` lines, the oldest
/// dropped (spec R46).
fn keep_last_lines(text: String, max: usize) -> String {
    let lines = text.matches('\n').count();
    if lines <= max {
        return text;
    }
    let cut = text
        .match_indices('\n')
        .nth(lines - max - 1)
        .map_or(0, |(i, _)| i + 1);
    text[cut..].to_owned()
}

fn goal_or_toplevel(ed: &Ed, buffer: BufferId) -> bool {
    ed.buffer(buffer)
        .is_some_and(|leaf| ed.agda_goal_at(buffer, leaf.point()).is_some())
}

/// The package `agda`, for [`Ed::register_package`] (decision 0039).
pub fn package() -> NativePackage {
    NativePackage {
        manifest: || {
            let mut m = Manifest::new(
                PACKAGE,
                env!("CARGO_PKG_VERSION"),
                "Agda's front end: agda2-mode's commands, goals, highlighting and information",
            );
            // The Agda libraries and interfaces of the files it is asked about.
            m = m.power(edom_api::package::Power::file(
                "/",
                edom_api::package::Access::Read,
            ));
            m = m.power(edom_api::package::Power::service("buffer-job"));
            // The highlighting files Agda writes in its temporary directory, which the
            // front end reads and deletes as agda2-mode does (R65).
            m = m.power(edom_api::package::Power::file(
                &agda_temp_dir().display().to_string(),
                edom_api::package::Access::Write,
            ));
            // Named edom-agda since decision 0182; the old name works for one version.
            m.formerly = Some("agda");
            m.provides = vec![
                edom_api::package::Feature::new("agda2-mode").settings(&[
                    ("agda2-program-name", "edom-agda-program-name"),
                    ("agda2-program-args", editing::AGDA_ARGS_SETTING),
                ]),
                edom_api::package::Feature::new("agda-input").settings(&[(
                    "agda-input-user-translations",
                    editing::AGDA_USER_TRANSLATIONS_SETTING,
                )]),
            ];
            m = m.power(edom_api::package::Power::process("agda"));
            m.settings = vec![
                SettingSpec::new(
                    "program-name",
                    SettingKind::Program,
                    Value::Str("agda".to_owned()),
                    "The program Agda is run with, a name looked up on PATH or a path, as \
                     agda2-mode's agda2-program-name; --interaction is added to it. Read \
                     when Agda starts: after a change, agda2-restart.",
                ),
                SettingSpec::new(
                    "information-window-fit",
                    SettingKind::Bool,
                    Value::Bool(true),
                    "Whether the *Agda information* window is fitted to what it shows each \
                     time that changes, as agda2-mode fits it: beside the file, as wide as \
                     its widest line (20 to 80 columns, at most half the frame); above or \
                     below it, as high as its lines (at most 35% of the frame). A window \
                     resized by hand keeps its size until it is shown again.",
                ),
            ];
            m.settings.extend(editing::settings());
            // It needs Agda installed: off until an init file asks for it
            // (`(use-package edom-agda)`, decision 0128).
            m.enabled_by_default = false;
            features::manifest(&mut m);
            m
        },
        enable,
        // Agda stops with the package (its state is dropped); its colours and goals go.
        disable: Some(|ed| {
            ed.agda_quit();
            for buffer in syntactic::lamd_buffers(ed) {
                syntactic::lamd_keys(ed, buffer, false);
            }
            let buffers: Vec<BufferId> = agda_ref(ed).buffers.iter().copied().collect();
            for buffer in buffers {
                ed.agda_remove_annotations(buffer);
                ed.clear_ranges(buffer, AGDA_SYNTAX_OWNER);
                for layer in [AGDA_LAYER, AGDA_NORMAL_LAYER] {
                    let _ = ed.set_layer_enabled_in(layer, buffer, false);
                }
            }
        }),
        on_set: None,
    }
}

/// The buffer's file is Agda's: agda2-mode's keys and input method. One of LambekD, whose
/// mode is another package's, is scanned for `agda2-goto-definition-syntactic` only (R94).
fn file_mode(ed: &mut Ed, buffer: BufferId, path: &Path) {
    if is_agda_file(path) {
        agda_attach(ed, buffer);
    } else if library::is_lamd_file(path) {
        syntactic::lamd_syntactic_attach(ed, buffer);
    }
}

/// agda2-mode's `agda2-highlight-reload` on opening a file: `Cmd_load_highlighting_info`,
/// which Agda answers from the file's interface, with exact colours and definition sites
/// and without checking, when the interface is current (spec R60). Only for an unmodified
/// buffer in a trusted directory (Agda is not started for an untrusted one, SEC-0005, nor
/// asked about it) and only when Agda has written an interface for the file, so that a
/// file never checked starts no Agda.
fn reload_highlighting(ed: &mut Ed, buffer: BufferId) {
    if !ed.is_agda_buffer(buffer) {
        return;
    }
    let Some(path) = ed.buffer_file(buffer).map(Path::to_owned) else {
        return;
    };
    let Some(dir) = path.parent() else {
        return;
    };
    if ed.buffer(buffer).is_none_or(Buffer::is_modified)
        || edom_api::file_remote_p(&path.to_string_lossy(), None).is_some()
        || !ed.is_trusted(dir)
        || !library::has_interface(&ed.files(), &path)
    {
        return;
    }
    let file = path.display().to_string();
    let command = format!("Cmd_load_highlighting_info {}", protocol::quote(&file));
    let _ = agda_go(ed, buffer, false, true, &command);
}

fn enable(ed: &mut Ed) -> Result<(), WireError> {
    ed.set_package_state(AgdaState::default());
    for face in faces::faces() {
        ed.define_face(face)?;
    }
    // The input method (decision 0152): agda-input.el of the Agda this package runs, over
    // the TeX method's translations it inherits, read when a method is first turned on.
    ed.define_input_method(
        input::AGDA_INPUT_METHOD,
        "\u{220F}",
        "agda-input.el of the installed Agda (\\to →, \\bN ℕ)",
        Some(InputMethod::TEX),
        |ed| {
            Box::new(input::AgdaSource::new(agda_program(ed)).user(editing::user_translations(ed)))
        },
    );
    ed.add_hook::<event::AutoMode>(file_mode)?;
    ed.add_hook::<event::FindFile>(reload_highlighting)?;

    ed.add_hook::<event::BackgroundPoll>(agda_poll)?;
    ed.add_hook::<event::KillBuffer>(agda_forget)?;
    ed.add_hook::<event::PostCommand>(syntactic::lamd_keys_back)?;
    ed.add_hook::<event::TrustChanged>(|ed| ed.agda_trust_changed())?;
    ed.provide::<service::BufferJob>(|ed, buffer| {
        ed.agda_progress(buffer).map(|text| ModeLineJob {
            text,
            fraction: None,
        })
    })?;
    // The information buffer's mode: special, so q quits its window. Agda's own Emacs mode
    // uses compilation-mode there, named after what it shows.
    ed.define_major_mode(
        MajorMode::new(
            AGDA_INFO_MODE,
            "The mode of *Agda information*: goals, types, errors and what Agda said last.",
            here!(),
        )
        .parent(SPECIAL_MODE)
        .mode_name("AgdaInfo")
        .layer(info::AGDA_INFO_LAYER),
    )?;
    install(ed);
    features::install(ed)?;
    // Buffers of Agda files opened before the package was enabled.
    let visiting: Vec<(BufferId, PathBuf)> = ed
        .buffers()
        .into_iter()
        .filter_map(|b| Some((b, ed.buffer_file(b)?.to_owned())))
        .collect();
    for (buffer, path) in visiting {
        file_mode(ed, buffer, &path);
    }
    editing::install(ed)?;
    functions::define(ed)
}

fn install(ed: &mut Ed) {
    use Effect::{External, Local};
    const A: &str = AGDA_LAYER;
    ed.define_layer(AGDA_LAYER, AGDA_PRECEDENCE);
    ed.define_layer(AGDA_NORMAL_LAYER, AGDA_NORMAL_PRECEDENCE);
    ed.define_layer(LAMD_LAYER, AGDA_PRECEDENCE);
    ed.define_layer(LAMD_NORMAL_LAYER, LAMD_NORMAL_PRECEDENCE);
    // agda2-mode's name of the keymap (decision 0125).
    ed.alias_layer("agda2-mode-map", AGDA_LAYER);

    ed.define_command(
        Command::new(
            "agda2-load",
            External,
            "Save and load the Agda file: type-check it with Agda, highlight it and number its \
             goals.",
            here!(),
        )
        .keys(&[(A, "C-c C-l"), (A, "C-c C-x C-l")])
        .run(|ed, inv| ed.agda_load(inv.buffer)),
    );
    ed.define_command(
        Command::new(
            "agda2-next-goal",
            Local,
            "Move point to the goal after it, if there is one.",
            here!(),
        )
        .keys(&[(A, "C-c C-f")])
        .run(|ed, inv| ed.agda_move_to_goal(inv.buffer, true)),
    );
    ed.define_command(
        Command::new(
            "agda2-previous-goal",
            Local,
            "Move point to the goal before it, if there is one.",
            here!(),
        )
        .keys(&[(A, "C-c C-b")])
        .run(|ed, inv| ed.agda_move_to_goal(inv.buffer, false)),
    );
    ed.define_command(
        Command::new(
            "agda2-give",
            External,
            "Fill the goal at point with the expression typed in it; with a prefix argument, with \
             force (Agda's WithForce).",
            here!(),
        )
        .keys(&[(A, "C-c C-SPC")])
        .run(|ed, inv| {
            let force = if inv.prefix_arg.is_some() {
                "WithForce"
            } else {
                "WithoutForce"
            };
            agda_goal_cmd(
                ed,
                inv.buffer,
                format!("Cmd_give {force}"),
                true,
                Want::Ask("Expression for the goal"),
            )
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-elaborate-give",
            External,
            "Check the expression in the goal against its type and fill the goal with the \
             elaborated term.",
            here!(),
        )
        .keys(&[(A, "C-c C-m"), (A, "C-c RET")])
        .run(|ed, inv| {
            agda_goal_cmd(
                ed,
                inv.buffer,
                format!("Cmd_elaborate_give {}", rewrite(inv.prefix_arg, false)),
                true,
                Want::Ask("Expression to elaborate into the goal"),
            )
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-refine",
            External,
            "Refine the goal at point with the expression in it (or the one constructor of its \
             type, or a lambda). With a prefix argument, a pattern-matching lambda.",
            here!(),
        )
        .keys(&[(A, "C-c C-r")])
        .run(|ed, inv| {
            let lambda = if inv.prefix_arg.is_some() {
                "True"
            } else {
                "False"
            };
            agda_goal_cmd(
                ed,
                inv.buffer,
                format!("Cmd_refine_or_intro {lambda}"),
                true,
                Want::Goal,
            )
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-mimer-maybe-all",
            External,
            "Run proof search (auto) on the goal at point, or on every goal outside one.",
            here!(),
        )
        .keys(&[(A, "C-c C-a")])
        .run(|ed, inv| {
            let rw = rewrite(inv.prefix_arg, true);
            if goal_or_toplevel(ed, inv.buffer) {
                agda_goal_cmd(
                    ed,
                    inv.buffer,
                    format!("Cmd_autoOne {rw}"),
                    false,
                    Want::Goal,
                )
            } else {
                agda_go(ed, inv.buffer, false, true, &format!("Cmd_autoAll {rw}"))
            }
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-make-case",
            External,
            "Split the clause of the goal at point on the pattern variables in the goal (on \
             the result when empty), rewriting the clauses, and load the file again.",
            here!(),
        )
        .keys(&[(A, "C-c C-c")])
        .run(|ed, inv| {
            agda_goal_cmd(
                ed,
                inv.buffer,
                "Cmd_make_case".to_owned(),
                true,
                Want::Ask("Variables to split on (empty: split the result)"),
            )
        }),
    );
    for (name, doc, key, command, want) in [
        (
            "agda2-goal-type",
            "Display the type the goal at point must have.",
            "C-c C-t",
            "Cmd_goal_type",
            Want::Nothing,
        ),
        (
            "agda2-show-context",
            "Display the variables in scope at the goal at point, with their types.",
            "C-c C-e",
            "Cmd_context",
            Want::Nothing,
        ),
        (
            "agda2-goal-and-context",
            "Show the type of the goal at point and its context. With C-u, neither normalised \
             nor simplified; with C-u C-u, normalised.",
            "C-c C-,",
            "Cmd_goal_type_context",
            Want::Nothing,
        ),
        (
            "agda2-goal-and-context-and-inferred",
            "Show the type of the goal at point, its context and the inferred type of the \
             expression in it.",
            "C-c C-.",
            "Cmd_goal_type_context_infer",
            Want::Ask("Expression whose type to show"),
        ),
        (
            "agda2-goal-and-context-and-checked",
            "Show the type of the goal at point, its context, and check the expression in it \
             against the type.",
            "C-c C-;",
            "Cmd_goal_type_context_check",
            Want::Ask("Expression whose type to show"),
        ),
    ] {
        ed.define_command(
            Command::new(name, External, doc, here!())
                .keys(&[(A, key)])
                .run(move |ed, inv| {
                    let line = format!("{command} {}", rewrite(inv.prefix_arg, false));
                    agda_goal_cmd(ed, inv.buffer, line, false, want)
                }),
        );
    }
    ed.define_command(
        Command::new(
            "agda2-helper-function-type",
            External,
            "Show the type of a helper function for the expression in the goal at point.",
            here!(),
        )
        .keys(&[(A, "C-c C-h")])
        .run(|ed, inv| {
            let line = format!("Cmd_helper_function {}", rewrite(inv.prefix_arg, true));
            agda_goal_cmd(ed, inv.buffer, line, false, Want::Ask("Expression"))
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-infer-type-maybe-toplevel",
            External,
            "Infer the type of an expression: the one in the goal at point, in its scope, or \
             one read in the minibuffer, in the scope of the top-level module.",
            here!(),
        )
        .keys(&[(A, "C-c C-d")])
        .run(|ed, inv| {
            let rw = rewrite(inv.prefix_arg, false);
            if goal_or_toplevel(ed, inv.buffer) {
                agda_goal_cmd(
                    ed,
                    inv.buffer,
                    format!("Cmd_infer {rw}"),
                    false,
                    Want::Ask("Expression whose type to show"),
                )
            } else {
                agda_toplevel_ask(
                    ed,
                    inv.buffer,
                    "Expression",
                    format!("Cmd_infer_toplevel {rw}"),
                )
            }
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-compute-normalised-maybe-toplevel",
            External,
            "Compute the normal form of an expression: the one in the goal at point, or one \
             read in the minibuffer. With C-u, ignore abstract; with C-u C-u, show it through \
             its Show instance.",
            here!(),
        )
        .keys(&[(A, "C-c C-n")])
        .run(|ed, inv| {
            let mode = compute_mode(inv.prefix_arg);
            if goal_or_toplevel(ed, inv.buffer) {
                agda_goal_cmd(
                    ed,
                    inv.buffer,
                    format!("Cmd_compute {mode}"),
                    false,
                    Want::Ask("Expression to evaluate"),
                )
            } else {
                agda_toplevel_ask(
                    ed,
                    inv.buffer,
                    "Expression",
                    format!("Cmd_compute_toplevel {mode}"),
                )
            }
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-why-in-scope-maybe-toplevel",
            External,
            "Explain why a name is in scope.",
            here!(),
        )
        .keys(&[(A, "C-c C-w")])
        .run(|ed, inv| {
            if goal_or_toplevel(ed, inv.buffer) {
                agda_goal_cmd(
                    ed,
                    inv.buffer,
                    "Cmd_why_in_scope".to_owned(),
                    false,
                    Want::Ask("Name"),
                )
            } else {
                agda_toplevel_ask(
                    ed,
                    inv.buffer,
                    "Name",
                    "Cmd_why_in_scope_toplevel".to_owned(),
                )
            }
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-module-contents-maybe-toplevel",
            External,
            "Show the names a module defines, with their types.",
            here!(),
        )
        .keys(&[(A, "C-c C-o")])
        .run(|ed, inv| {
            let rw = rewrite(inv.prefix_arg, false);
            if goal_or_toplevel(ed, inv.buffer) {
                agda_goal_cmd(
                    ed,
                    inv.buffer,
                    format!("Cmd_show_module_contents {rw}"),
                    false,
                    Want::Ask("Module to list (empty: the current one)"),
                )
            } else {
                agda_toplevel_ask(
                    ed,
                    inv.buffer,
                    "Module to list (empty: the file's top-level one)",
                    format!("Cmd_show_module_contents_toplevel {rw}"),
                )
            }
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-search-about-toplevel",
            External,
            "Search the definitions in scope about a name.",
            here!(),
        )
        .keys(&[(A, "C-c C-z")])
        .run(|ed, inv| {
            let rw = rewrite(inv.prefix_arg, false);
            agda_toplevel_ask(
                ed,
                inv.buffer,
                "Name",
                format!("Cmd_search_about_toplevel {rw}"),
            )
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-solve-maybe-all",
            External,
            "Solve the goal at point, or every goal outside one, if Agda has solved it already.",
            here!(),
        )
        .keys(&[(A, "C-c C-s")])
        .run(|ed, inv| {
            if goal_or_toplevel(ed, inv.buffer) {
                let line = format!("Cmd_solveOne {}", rewrite(inv.prefix_arg, false));
                agda_goal_cmd(ed, inv.buffer, line, false, Want::Nothing)
            } else {
                let line = format!("Cmd_solveAll {}", rewrite(inv.prefix_arg, true));
                agda_go(ed, inv.buffer, false, true, &line)
            }
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-show-constraints",
            External,
            "Show the constraints and the solutions of metas.",
            here!(),
        )
        .keys(&[(A, "C-c C-=")])
        .run(|ed, inv| {
            let line = format!("Cmd_constraints {}", rewrite(inv.prefix_arg, false));
            agda_go(ed, inv.buffer, false, true, &line)
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-show-goals",
            External,
            "List every goal with its type.",
            here!(),
        )
        .keys(&[(A, "C-c C-?")])
        .run(|ed, inv| {
            let line = format!("Cmd_metas {}", rewrite(inv.prefix_arg, true));
            agda_go(ed, inv.buffer, false, true, &line)
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-display-implicit-arguments",
            External,
            "Toggle the display of hidden arguments. With a prefix argument, show them if it \
             is a positive number, else (C-u) hide them.",
            here!(),
        )
        .keys(&[(A, "C-c C-x C-h")])
        .run(|ed, inv| editing::run_display_arguments(ed, inv.buffer, "Implicit", inv.prefix_arg)),
    );
    ed.define_command(
        Command::new(
            "agda2-display-irrelevant-arguments",
            External,
            "Toggle the display of irrelevant arguments. With a prefix argument, show them if \
             it is a positive number, else (C-u) hide them.",
            here!(),
        )
        .keys(&[(A, "C-c C-x C-i")])
        .run(|ed, inv| {
            editing::run_display_arguments(ed, inv.buffer, "Irrelevant", inv.prefix_arg)
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-display-program-version",
            External,
            "Show the version of Agda.",
            here!(),
        )
        .run(|ed, inv| agda_go(ed, inv.buffer, false, false, "Cmd_show_version")),
    );
    ed.define_command(
        Command::new(
            "agda2-abort",
            External,
            "Abort the command Agda is running.",
            here!(),
        )
        .keys(&[(A, "C-c C-x C-a")])
        .run(|ed, inv| ed.agda_abort(inv.buffer)),
    );
    ed.define_command(
        Command::new(
            "agda2-quit",
            External,
            "Stop Agda, and forget its goals and highlighting.",
            here!(),
        )
        .keys(&[(A, "C-c C-x C-q")])
        .run(|ed, _| {
            ed.agda_quit();
            Ok(())
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-restart",
            External,
            "Stop Agda; the next command starts it again.",
            here!(),
        )
        .keys(&[(A, "C-c C-x C-r")])
        .run(|ed, _| {
            // Stopped as if it had ended, without saying how: goals and highlighting stay,
            // and a pending `C-u g d` goes (spec R40, R48).
            agda_stopped(ed, None);
            ed.set_message("Agda will be started again by the next command");
            Ok(())
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-remove-annotations",
            Local,
            "Remove the goals and highlighting of this buffer.",
            here!(),
        )
        .keys(&[(A, "C-c C-x C-d")])
        .run(|ed, inv| {
            ed.agda_remove_annotations(inv.buffer);
            Ok(())
        }),
    );
    ed.define_command(
        Command::new(
            "agda2-goto-definition-keyboard",
            // With a prefix argument it runs Agda (spec R17), as `lsp-find-definition` runs
            // a server.
            External,
            "Go to the definition of the name at point: as Agda's highlighting says when the \
             file is loaded and unchanged since, else as the file and the modules it imports \
             say, read without loading (several: pick one). With a prefix argument, load the \
             file first and go as Agda says. M-, goes back.",
            here!(),
        )
        .keys(&[(A, "M-."), (AGDA_NORMAL_LAYER, "g d")])
        .run(|ed, inv| ed.agda_goto_definition(inv.buffer, inv.prefix_arg.is_some())),
    );
    ed.define_command(
        Command::new(
            "agda2-goto-definition-syntactic",
            // It opens the file the definition is in, as `find-file` does.
            External,
            "Go to the definition of the name at point in an Agda or LambekD (.lamd) file as \
             the file and the modules it imports say, without loading it or asking Agda \
             (several: pick one). An error when they do not say. M-, goes back.",
            here!(),
        )
        .keys(&[(LAMD_LAYER, "M-."), (LAMD_NORMAL_LAYER, "g d")])
        .run(|ed, inv| syntactic::agda_goto_syntactic(ed, inv.buffer, syntactic::Asked::Files)),
    );
    ed.define_command(
        Command::new(
            "agda2-display-information-buffer",
            // It makes a buffer and splits a window.
            Local,
            "Show the Agda information buffer.",
            here!(),
        )
        .run(|ed, _| {
            let (base, workspace) = agda_info_place(ed, true);
            let info = agda_info_buffer_in(ed, workspace);
            if let Some(base) = base {
                agda_show_info(ed, info, base);
            }
            agda_fit_info(ed, info, workspace);
            Ok(())
        }),
    );
}

fn agda_mut<'e>(ed: &'e mut Ed<'_>) -> &'e mut AgdaState {
    ed.package_state_or_default::<AgdaState>()
}

fn agda_ref<'e>(ed: &'e Ed<'_>) -> &'e AgdaState {
    static NONE: std::sync::OnceLock<AgdaState> = std::sync::OnceLock::new();
    ed.package_state::<AgdaState>()
        .unwrap_or_else(|| NONE.get_or_init(AgdaState::default))
}

/// Make `buffer` an Agda buffer: its keys and its input method.
pub(crate) fn agda_attach(ed: &mut Ed, buffer: BufferId) {
    if !agda_mut(ed).buffers.insert(buffer) {
        return;
    }
    for layer in [AGDA_LAYER, AGDA_NORMAL_LAYER] {
        let _ = ed.set_layer_enabled_in(layer, buffer, true);
    }
    let _ = ed.activate_input_method(buffer, InputMethod::new(input::AGDA_INPUT_METHOD));
    agda_syntactic_attach(ed, buffer);
}

pub(crate) fn agda_forget(ed: &mut Ed, buffer: BufferId) {
    agda_mut(ed).buffers.remove(&buffer);
    agda_syntactic_forget(ed, buffer);
    if agda_ref(ed).info == Some(buffer) {
        agda_mut(ed).info = None;
    }
    if let Some(session) = &mut agda_mut(ed).session {
        session.queue.retain(|q| q.buffer != buffer);
    }
}

pub(crate) fn agda_file(ed: &Ed, buffer: BufferId) -> Result<String, WireError> {
    let path = ed
        .buffer_file(buffer)
        .ok_or_else(|| agda_error("This buffer does not visit an Agda file"))?;
    Ok(path.display().to_string())
}

/// Start Agda for the file of `buffer`.
pub(crate) fn agda_start(ed: &mut Ed, buffer: BufferId) -> Result<(), WireError> {
    let name = agda_program(ed);
    // Agda writes large highlighting to a file in its temporary directory: the editor's,
    // named so that the project's environment cannot move it where the front end does
    // not take files from (R65).
    let tmp = agda_temp_dir();
    let mut command = ProcessCommand::new(name.clone())
        .arg("--interaction")
        .env("TMPDIR", tmp.display().to_string());
    let dir = ed
        .buffer_file(buffer)
        .and_then(Path::parent)
        .map(Path::to_path_buf);
    // ragda's rich information, a switch of the program's and not an option of Agda's:
    // next to `--interaction`, never in a load's arguments (R90).
    if features::rich_messages(ed, &name) {
        command = command.arg("--rich-messages");
    }
    // The owner's arguments, after Agda's own as agda2-mode's
    // `(cons "--interaction" agda2-program-args)` (R75).
    command.args.extend(editing::program_args(ed));
    if let Some(dir) = &dir {
        command = command.dir(dir).runs_code_from(dir);
    }
    let (sink, events) = channel();
    let files = ed.files().clone();
    let process = ed
        .start_process_to(&command, &Principal::Core(PACKAGE), sink)
        .map_err(|error| match error.kind {
            ProcessErrorKind::NotFound => {
                agda_error(format!("Cannot run Agda: {name} is not on PATH"))
            }
            _ => agda_error(format!("Cannot run Agda: {}", error.message)),
        })?;
    let reader = ed.spawn_job(
        Job::new("agda"),
        move |ctx| read_replies(events, ctx, process, files, tmp),
        |_, ()| {},
    );
    if reader.is_err() {
        ed.process_forget(process);
        return Err(agda_error("Cannot start a thread to read Agda's replies"));
    }
    agda_mut(ed).session = Some(Session {
        process,
        prompts: 0,
        sent: 0,
        running: None,
        queue: VecDeque::new(),
        stderr: String::new(),
        dirs: HashSet::new(),
        run_by: (name != "agda").then(|| RunBy {
            name: name.clone(),
            ..RunBy::default()
        }),
        version: None,
        last: Vec::new(),
    });
    if name != "agda" {
        agda_learn_run_by(ed, process, name, dir);
    }
    Ok(())
}

/// The temporary directory Agda is given (`TMPDIR`), where it writes the highlighting
/// files it names: the editor's own (R65).
pub fn agda_temp_dir() -> PathBuf {
    edom_api::fs::normalize(&std::env::temp_dir())
}

/// Look up where `name`, the program Agda `process` runs as, is and ask it its
/// `--version`, once, on a thread: what is learnt goes into the session as it comes, and
/// into `*Agda Version*` if that is shown (R62). Nothing waits for it.
fn agda_learn_run_by(ed: &mut Ed, process: ProcessId, name: String, dir: Option<PathBuf>) {
    let fs = ed.files().clone();
    let processes = ed.processes().clone();
    let mut command = ProcessCommand::new(name.clone()).arg("--version");
    if let Some(dir) = dir {
        command = command.dir(dir);
    }
    let _ = ed.spawn_job(
        Job::new("agda-version"),
        move |ctx| {
            let path = program_path(&fs, &name, std::env::var_os("PATH").as_deref());
            ctx.post(move |ed| agda_run_by(ed, process, |run_by| run_by.path = path));
            program_version(&processes, &command)
        },
        move |ed, version| agda_run_by(ed, process, |run_by| run_by.version = version),
    );
}

/// Change what is known of the program Agda `process` runs as, and say it again in
/// `*Agda Version*` while that shows Agda's version; nothing once that session ended.
fn agda_run_by(ed: &mut Ed, process: ProcessId, learn: impl FnOnce(&mut RunBy)) {
    let Some(session) = agda_mut(ed).session.as_mut() else {
        return;
    };
    if session.process != process {
        return;
    }
    let Some(run_by) = session.run_by.as_mut() else {
        return;
    };
    learn(run_by);
    let text = session
        .version
        .as_ref()
        .map(|said| format!("{said}\n{}", run_by.line()));
    let Some(text) = text else {
        return;
    };
    let agda = agda_ref(ed);
    let Some(info) = agda.info.filter(|_| agda.info_title == VERSION_TITLE) else {
        return;
    };
    ed.draw_buffer(info, |leaf| {
        leaf.replace_all(&format!("{text}\n"));
        leaf.set_point(0);
    });
}

/// The title of what Agda says of its version (`Cmd_show_version`).
const VERSION_TITLE: &str = "*Agda Version*";

/// Send `command` about the file of `buffer`, saving the buffer first if `save`. Fails
/// while another command runs.
pub(crate) fn agda_go(
    ed: &mut Ed,
    buffer: BufferId,
    save: bool,
    highlight: bool,
    command: &str,
) -> Result<(), WireError> {
    if ed.agda_busy() {
        return Err(busy());
    }
    let origin = agda_origin(ed, buffer);
    agda_send(ed, buffer, save, highlight, command, origin)
}

/// Where a command about `buffer` run now is run: the current workspace and its
/// selected window when that window shows the buffer; else the buffer's workspace
/// (the current one for a buffer of none) and no window.
pub(crate) fn agda_origin(ed: &Ed, buffer: BufferId) -> Origin {
    let window = ed.selected_window();
    if ed.window_buffer(window) == Some(buffer) {
        return Origin {
            workspace: ed.current_workspace(),
            window: Some(window),
        };
    }
    Origin {
        workspace: ed
            .buffer_workspace(buffer)
            .unwrap_or_else(|| ed.current_workspace()),
        window: None,
    }
}

pub(crate) fn agda_send(
    ed: &mut Ed,
    buffer: BufferId,
    save: bool,
    highlight: bool,
    command: &str,
    origin: Origin,
) -> Result<(), WireError> {
    let file = agda_file(ed, buffer)?;
    // Checking a file runs its code (macros, tactics; with --allow-exec, programs): not
    // in a directory the owner has not trusted (SEC-0005).
    let dir = Path::new(&file)
        .parent()
        .unwrap_or(Path::new("/"))
        .to_owned();
    if !ed.trusted_or_ask(&dir, "Agda would check its files, which runs their macros") {
        return Err(ed.untrusted_error(&dir, "Agda"));
    }
    if save && ed.buffer(buffer).is_some_and(Buffer::is_modified) {
        ed.save_buffer(buffer)?;
    }
    if agda_ref(ed).session.is_none() {
        agda_start(ed, buffer)?;
    }
    let line = protocol::iotcm_level(&file, features::level(ed, highlight), command);
    let state = ed.buffer(buffer).and_then(Buffer::content_state);
    agda_mut(ed).last = Some((buffer, origin));
    let session = agda_mut(ed).session.as_mut().expect("just started");
    session.dirs.insert(dir);
    let process = session.process;
    session.sent += 1;
    session.running = Some(Running {
        buffer,
        number: session.sent,
        state,
        highlight,
        reload: false,
        origin,
        goal: None,
    });
    if let Err(error) = ed.process_send(process, line.as_bytes()) {
        agda_stopped(ed, None);
        return Err(agda_error(error.message));
    }
    Ok(())
}

/// Run the next waiting command, if nothing runs.
pub(crate) fn agda_next(ed: &mut Ed) {
    loop {
        let Some(session) = &mut agda_mut(ed).session else {
            return;
        };
        if session.running.is_some() {
            return;
        }
        let Some(next) = session.queue.pop_front() else {
            return;
        };
        if ed.buffer(next.buffer).is_none() {
            continue;
        }
        if let Err(error) = agda_send(
            ed,
            next.buffer,
            next.save,
            next.highlight,
            &next.command,
            next.origin,
        ) {
            ed.set_message(error.message);
        }
        return;
    }
}

pub(crate) fn agda_enqueue(
    ed: &mut Ed,
    buffer: BufferId,
    save: bool,
    highlight: bool,
    command: String,
) {
    let origin = agda_ref(ed)
        .session
        .as_ref()
        .and_then(|s| s.running.as_ref())
        .filter(|r| r.buffer == buffer)
        .map(|r| r.origin)
        .unwrap_or_else(|| agda_origin(ed, buffer));
    if let Some(session) = &mut agda_mut(ed).session {
        session.queue.push_back(Queued {
            buffer,
            command,
            highlight,
            save,
            origin,
        });
    }
}

/// The process ended (or could not be written to): forget it, saying why.
pub(crate) fn agda_stopped(ed: &mut Ed, code: Option<Option<i32>>) {
    features::stopped(ed);
    // A `C-u g d` waits for a load that will not end now (spec R40).
    agda_mut(ed).pending_goto = None;
    let Some(session) = agda_mut(ed).session.take() else {
        return;
    };
    ed.process_forget(session.process);
    if let Some(code) = code {
        let tail: String = session
            .stderr
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" ");
        let how = match code {
            Some(code) => format!("with status {code}"),
            None => "by a signal".to_owned(),
        };
        let tail = if tail.is_empty() {
            String::new()
        } else {
            format!(": {tail}")
        };
        ed.set_message(format!("Agda ended {how}{tail}"));
    }
}

/// Apply what Agda answered. Returns whether anything arrived.
pub(crate) fn agda_poll(ed: &mut Ed) -> bool {
    let features = features::poll(ed);
    agda_syntactic_poll(ed) || features
}

/// The definition site Agda's highlighting gives the name at point, when it can be
/// believed: the highlighting is of the text as it is, or the site is in another file
/// (which an edit of this one does not move).
pub(crate) fn agda_precise_site(ed: &Ed, buffer: BufferId) -> Option<(PathBuf, usize)> {
    let point = ed.buffer(buffer)?.point();
    let (file, pos) = highlighted_site(ed, buffer, point)?;
    if agda_highlighting_current(ed, buffer) {
        return Some((file, pos));
    }
    let own = ed.buffer_file(buffer)?;
    let elsewhere = edom_api::fs::normalize(&file) != edom_api::fs::normalize(own);
    elsewhere.then_some((file, pos))
}

/// The buffer the running command is about, and whether its highlighting applies.
pub(crate) fn agda_target(ed: &Ed) -> Option<(BufferId, bool)> {
    let running = agda_ref(ed).session.as_ref()?.running.as_ref()?;
    let leaf = ed.buffer(running.buffer)?;
    Some((
        running.buffer,
        running.highlight && leaf.content_state() == running.state,
    ))
}

/// The title of the running information (`displayRunningInfo`).
const RUNNING_TITLE: &str = "*Type-checking*";

/// A reply of Agda's: one tagged `last` waits for the prompt (agda2-mode's
/// `agda2-last-responses`); the prompt runs them, the lowest priority first and those of
/// one priority in the order they came (`agda2-run-last-commands`), before the command it
/// ends is done.
pub(crate) fn agda_reply(ed: &mut Ed, reply: Reply) {
    let Reply { last, response } = reply;
    match (last, response) {
        (_, Response::Ready) => agda_prompt(ed),
        (Some(priority), response) => match &mut agda_mut(ed).session {
            Some(session) => session.last.push((priority, response)),
            None => agda_apply(ed, response),
        },
        (None, response) => agda_apply(ed, response),
    }
}

/// Agda printed its prompt: run what waited for it, and end the command it ends.
fn agda_prompt(ed: &mut Ed) {
    let Some(session) = &mut agda_mut(ed).session else {
        return;
    };
    session.prompts += 1;
    let mut last = std::mem::take(&mut session.last);
    // Stable: those of one priority keep their order.
    last.sort_by_key(|(priority, _)| *priority);
    for (_, response) in last {
        agda_apply(ed, response);
    }
    let Some(session) = &mut agda_mut(ed).session else {
        return;
    };
    let done = session
        .running
        .as_ref()
        .is_some_and(|r| session.prompts > r.number);
    if !done {
        return;
    }
    let running = session.running.take().expect("checked");
    features::command_done(ed, running.buffer, running.number);
    let goto = agda_ref(ed)
        .pending_goto
        .filter(|(buffer, _)| !running.reload && *buffer == running.buffer);
    if let Some((buffer, at)) = goto {
        agda_mut(ed).pending_goto = None;
        // Back to where `g d` was pressed, which an error in the file moved point away
        // from.
        let len = ed.buffer(buffer).map_or(0, |b| b.len_chars());
        let _ = ed.set_point(buffer, at.min(len));
        if let Err(error) = agda_goto_definition_or_load(ed, buffer, false) {
            ed.set_message(error.message);
        }
    }
    if running.reload {
        if let Ok(file) = agda_file(ed, running.buffer) {
            let load = editing::load_command(ed, &file);
            if let Some(session) = &mut agda_mut(ed).session {
                session.queue.push_front(Queued {
                    buffer: running.buffer,
                    command: load,
                    highlight: true,
                    save: true,
                    origin: running.origin,
                });
            }
        }
    }
}

/// Do what a response asks, as the agda2-mode function it names does.
fn agda_apply(ed: &mut Ed, response: Response) {
    // The goals panel's own refresh, Agda's status for the mode line (R83, R86).
    if features::saw(ed, &response) {
        return;
    }
    let target = agda_target(ed);
    match response {
        Response::Ready => agda_prompt(ed),
        Response::Highlight { items, .. } => {
            if let Some((buffer, true)) = target {
                agda_highlight(ed, buffer, &items);
            }
        }
        Response::ClearHighlighting { token_based } => {
            // Agda clears only all of it (`Resp_ClearHighlighting NotOnlyTokenBased`);
            // token-based highlighting is not kept apart (R8).
            if let (Some((buffer, true)), false) = (target, token_based) {
                ed.clear_ranges(buffer, AGDA_HIGHLIGHT_OWNER);
                agda_syntactic_unhighlighted(ed, buffer);
            }
        }
        Response::Status(status) => agda_mut(ed).status = status,
        Response::Info {
            title,
            text,
            append,
            annotations,
            copy,
        } => {
            if copy {
                ed.kill_new(text.clone());
            }
            if append && title == RUNNING_TITLE {
                progress::checking(ed, &text);
            }
            if title == VERSION_TITLE && !append {
                // Which program runs Agda, when it is not `agda` (R62).
                let text = match agda_mut(ed).session.as_mut() {
                    Some(session) => {
                        session.version = Some(text.clone());
                        match &session.run_by {
                            Some(run_by) => format!("{text}\n{}", run_by.line()),
                            None => text,
                        }
                    }
                    None => text,
                };
                return agda_info(ed, &title, &text, append, annotations);
            }
            agda_info(ed, &title, &text, append, annotations);
        }
        Response::Verbose { text, annotations } => agda_verbose(ed, &text, annotations),
        Response::Goals(ids) => {
            // After a case split the goals are numbered by the load that follows.
            let reloading = agda_ref(ed)
                .session
                .as_ref()
                .and_then(|s| s.running.as_ref())
                .is_some_and(|r| r.reload);
            if let (Some((buffer, _)), false) = (target, reloading) {
                // Its own `?` → `{!!}` keeps Agda's highlighting the text's.
                let current = agda_highlighting_current(ed, buffer);
                agda_goals_action(ed, buffer, &ids);
                if current {
                    agda_syntactic_keep_current(ed, buffer);
                }
            }
        }
        Response::Give { goal, given } => {
            if let Some((buffer, _)) = target {
                agda_give_action(ed, buffer, goal, &given);
            }
        }
        Response::MakeCase {
            extended_lambda,
            clauses,
        } => {
            let goal = agda_ref(ed)
                .session
                .as_ref()
                .and_then(|s| s.running.as_ref())
                .and_then(|r| r.goal);
            if let (Some((buffer, _)), Some(goal)) = (target, goal) {
                agda_make_case_action(ed, buffer, goal, extended_lambda, &clauses);
            }
        }
        Response::SolveAll(solutions) => {
            if let Some((buffer, _)) = target {
                agda_solve_action(ed, buffer, &solutions);
            }
        }
        Response::Solve { goal, text } => {
            if let Some((buffer, _)) = target {
                agda_solve_action(ed, buffer, &[(goal, text)]);
            }
        }
        Response::Goto { file, position } => {
            if let Some(at) = ed.find_file_buffer(&file) {
                let _ = ed.set_point(at, position.saturating_sub(1));
            }
        }
        Response::AbortDone => {
            agda_mut(ed).pending_goto = None;
            if let Some(session) = &mut agda_mut(ed).session {
                session.queue.clear();
            }
            // agda2-mode's `agda2-abort-done`.
            agda_info(ed, "*Aborted*", "Aborted.", true, Vec::new());
            ed.set_message("Aborted");
        }
        Response::HighlightFile(_) | Response::ExitDone | Response::Other(_) => {}
    }
}

/// Apply highlighting Agda sent for the file of `buffer`: its positions are the buffer's,
/// from 1 (R15).
pub(crate) fn agda_highlight(ed: &mut Ed, buffer: BufferId, items: &[AgdaAnnotation]) {
    let Some(len) = ed.buffer(buffer).map(Buffer::len_chars) else {
        return;
    };
    let colours = items.iter().any(|item| {
        item.aspects
            .iter()
            .any(|atom| TEXT_ASPECTS.contains(&atom.as_str()))
    });
    agda_syntactic_highlighted(ed, buffer, colours);
    for item in items {
        let (start, end) = (item.start.saturating_sub(1), item.end.saturating_sub(1));
        if end <= start || start >= len {
            continue;
        }
        let end = end.min(len);
        // No aspects: what was drawn there goes, as agda2-mode's `annotation-annotate`
        // removes it (Agda's interactive highlighting ends a `typechecks` so, R85).
        if item.aspects.is_empty() {
            info::remove_between(ed, buffer, AGDA_HIGHLIGHT_OWNER, start, end);
            continue;
        }
        let site = item.site.as_ref().map_or_else(Value::nil, |(file, pos)| {
            Value::List(vec![
                Value::Str(file.display().to_string()),
                Value::Int(i64::try_from(*pos).unwrap_or(0)),
            ])
        });
        let text = TEXT_ASPECTS
            .iter()
            .find(|a| item.aspects.iter().any(|atom| atom == *a));
        let face = text.map(|a| format!("agda-{a}"));
        if face.is_some() || !site.is_nil() {
            let _ = ed.add_range(
                buffer,
                start,
                end,
                AGDA_HIGHLIGHT_OWNER,
                face.as_deref(),
                site,
            );
        }
        for aspect in BACKGROUND_ASPECTS {
            if item.aspects.iter().any(|atom| atom == aspect) {
                let face = format!("agda-{aspect}");
                let _ = ed.add_range(
                    buffer,
                    start,
                    end,
                    AGDA_HIGHLIGHT_OWNER,
                    Some(&face),
                    Value::nil(),
                );
            }
        }
    }
}

/// Number the holes of the buffer with Agda's goals, in order: a `?` becomes `{!!}`,
/// and each becomes a goal range.
pub(crate) fn agda_goals_action(ed: &mut Ed, buffer: BufferId, ids: &[u64]) {
    ed.clear_ranges(buffer, AGDA_GOAL_OWNER);
    let Some(leaf) = ed.buffer(buffer) else {
        return;
    };
    let kind = ed
        .buffer_file(buffer)
        .and_then(|p| p.file_name())
        .map_or(FileKind::Plain, |n| FileKind::of(&n.to_string_lossy()));
    let found: Vec<Hole> = goals::holes(&leaf.text(), kind)
        .into_iter()
        .take(ids.len())
        .collect();
    // Where each hole is once the `?`s before it have become `{!!}`.
    let mut shift = 0;
    let mut placed = Vec::with_capacity(found.len());
    for hole in &found {
        let start = hole.start + shift;
        if hole.question {
            shift += 3;
            placed.push((start, start + 4));
        } else {
            placed.push((start, hole.end + shift));
        }
    }
    if found.iter().any(|h| h.question) {
        let _ = ed.edit(buffer, TxnSource::Native, None, |rec| {
            for hole in found.iter().rev().filter(|h| h.question) {
                rec.delete(hole.start, hole.end)?;
                rec.insert(hole.start, "{!!}")?;
            }
            Ok(())
        });
    }
    for ((start, end), id) in placed.into_iter().zip(ids) {
        let value = Value::Int(i64::try_from(*id).unwrap_or(0));
        if let Ok(range) = ed.add_range(
            buffer,
            start,
            end,
            AGDA_GOAL_OWNER,
            Some(AGDA_GOAL_FACE),
            value,
        ) {
            ed.set_range_after(buffer, range, Some(&id.to_string()));
        }
    }
}

pub(crate) fn agda_goal(ed: &Ed, buffer: BufferId, id: u64) -> Option<AgdaGoal> {
    ed.agda_goals(buffer).into_iter().find(|g| g.id == id)
}

pub(crate) fn agda_stop_highlighting(ed: &mut Ed) {
    if let Some(running) = agda_mut(ed)
        .session
        .as_mut()
        .and_then(|s| s.running.as_mut())
    {
        running.highlight = false;
    }
}

/// Fill goal `id` as Agda says and take away its braces.
pub(crate) fn agda_give_action(ed: &mut Ed, buffer: BufferId, id: u64, given: &Given) {
    let Some(goal) = intact_goal(ed, buffer, id) else {
        return;
    };
    agda_stop_highlighting(ed);
    let indent = ed.buffer(buffer).map_or(0, |leaf| {
        let inner = goal.start + 2;
        inner - leaf.line_start(leaf.line_of(inner))
    });
    let (start, end) = (goal.start, goal.end);
    let _ = ed.edit(buffer, TxnSource::Native, None, |rec| {
        let mut end = end;
        match given {
            Given::Text(text) => {
                let text = text.replace('\n', &format!("\n{}", " ".repeat(indent)));
                rec.delete(start + 2, end - 2)?;
                rec.insert(start + 2, &text)?;
                end = start + 2 + text.chars().count() + 2;
            }
            Given::Paren => {
                rec.insert(end - 2, ")")?;
                rec.insert(start + 2, "(")?;
                end += 2;
            }
            Given::NoParen => {}
        }
        rec.delete(end - 2, end)?;
        rec.delete(start, start + 2)
    });
    let ranges: Vec<_> = ed
        .ranges(buffer)
        .iter()
        .filter(|r| &*r.owner == AGDA_GOAL_OWNER && r.value == Value::Int(id as i64))
        .map(|r| r.id)
        .collect();
    for range in ranges {
        ed.remove_range(buffer, range);
    }
}

/// Replace the clause of goal `id` by `clauses`; the file is loaded again afterwards.
pub(crate) fn agda_make_case_action(
    ed: &mut Ed,
    buffer: BufferId,
    id: u64,
    extended_lambda: bool,
    clauses: &[String],
) {
    let Some(goal) = intact_goal(ed, buffer, id) else {
        return;
    };
    agda_stop_highlighting(ed);
    let Some(leaf) = ed.buffer(buffer) else {
        return;
    };
    let line = leaf.line_of(goal.start);
    let line_start = leaf.line_start(line);
    let line_end = leaf.line_end(line);
    let text = leaf.substring(line_start, line_end).unwrap_or_default();
    let indent = text.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    let p1 = line_start + indent;
    let pad = " ".repeat(indent);
    let edit = if extended_lambda {
        // From the `;` (or the `{` of the lambda) before the goal to its end.
        let chars: Vec<char> = leaf
            .substring(line_start, goal.start)
            .unwrap_or_default()
            .chars()
            .collect();
        let mut p = goal.start;
        let mut brackets = 0i32;
        while p > p1 && brackets >= 0 && chars[p - line_start - 1] != ';' {
            p -= 1;
            if p == line_start {
                break;
            }
            match chars[p - line_start - 1] {
                '}' => brackets += 1,
                '{' => brackets -= 1,
                _ => {}
            }
        }
        let where_clause = p == p1;
        let joined = if where_clause {
            clauses.join(&format!("\n{pad}"))
        } else {
            format!(" {}", clauses.join(" ; "))
        };
        (p, goal.end, joined)
    } else {
        (p1, line_end, clauses.join(&format!("\n{pad}")))
    };
    let (from, to, replacement) = edit;
    ed.clear_ranges(buffer, AGDA_GOAL_OWNER);
    let _ = ed.edit(buffer, TxnSource::Native, None, |rec| {
        let point = rec.buffer().point();
        rec.delete(from, to)?;
        rec.insert(from, &replacement)?;
        let len = rec.buffer().len_chars();
        rec.set_point(point.min(len))
    });
    if let Some(running) = agda_mut(ed)
        .session
        .as_mut()
        .and_then(|s| s.running.as_mut())
    {
        running.reload = true;
    }
}

/// Put each solution in its goal and give it.
pub(crate) fn agda_solve_action(ed: &mut Ed, buffer: BufferId, solutions: &[(u64, String)]) {
    for (id, text) in solutions {
        let Some(goal) = intact_goal(ed, buffer, *id) else {
            continue;
        };
        let _ = ed.edit(buffer, TxnSource::Native, None, |rec| {
            rec.delete(goal.start + 2, goal.end - 2)?;
            rec.insert(goal.start + 2, text)
        });
        if let Some(goal) = agda_goal(ed, buffer, *id) {
            if let (Ok(file), Some(range)) =
                (agda_file(ed, buffer), agda_goal_range(ed, buffer, goal))
            {
                let command = format!(
                    "Cmd_give WithoutForce {id} {} {}",
                    protocol::range(&file, Some(range)),
                    protocol::quote(text)
                );
                agda_enqueue(ed, buffer, true, true, command);
            }
        }
    }
}

/// The information buffer, in `workspace` (AGDA-0017). The buffer follows the Agda
/// file being checked: one in another workspace (or, from a session brought back from
/// before AGDA-0017, in none) is removed with its windows there, and a new one is made
/// here.
pub(crate) fn agda_info_buffer_in(ed: &mut Ed, workspace: NodeId) -> BufferId {
    if let Some(buffer) = ed.agda_info_buffer() {
        if ed.buffer_workspace(buffer) == Some(workspace) {
            return buffer;
        }
    }
    // Every information buffer elsewhere goes, windows first so that no window of
    // the workspace it left is left showing some other buffer.
    let elsewhere: Vec<BufferId> = ed
        .buffers()
        .into_iter()
        .filter(|b| ed.buffer_name(*b) == Some(AGDA_INFO_BUFFER))
        .filter(|b| ed.buffer_workspace(*b) != Some(workspace))
        .collect();
    for buffer in elsewhere {
        for window in ed.buffer_windows(buffer) {
            let _ = ed.delete_window(window);
        }
        let _ = ed.remove_buffer(buffer);
    }
    let buffer = match ed
        .workspace_buffers(workspace)
        .into_iter()
        .find(|b| ed.buffer_name(*b) == Some(AGDA_INFO_BUFFER))
    {
        Some(buffer) => buffer,
        None => ed
            .create_text_node(workspace, AGDA_INFO_BUFFER, "")
            .unwrap_or_else(|_| ed.create_buffer(AGDA_INFO_BUFFER)),
    };
    let _ = ed.set_buffer_read_only(buffer, true);
    if ed.major_mode(buffer) != Some(AGDA_INFO_MODE) {
        let _ = ed.set_major_mode(buffer, AGDA_INFO_MODE);
    }
    agda_mut(ed).info = Some(buffer);
    buffer
}

/// Where the information buffer goes: the workspace the command running was run in,
/// or else the command sent last (R58), whatever workspace is on screen; beside the
/// window that ran it while that window still shows the file, else beside a window of
/// the file in that workspace, else in no window. A window of another workspace (or
/// frame) is never split (R20). With no command sent yet, the selected window when the
/// owner `asked` for the buffer, and else no window.
pub(crate) fn agda_info_place(ed: &Ed, asked: bool) -> (Option<WindowId>, NodeId) {
    let agda = agda_ref(ed);
    let command = agda
        .session
        .as_ref()
        .and_then(|s| s.running.as_ref())
        .map(|r| (r.buffer, r.origin))
        .or(agda.last);
    let Some((file, origin)) = command else {
        return match asked {
            true => (Some(ed.selected_window()), ed.current_workspace()),
            false => (None, ed.current_workspace()),
        };
    };
    if ed.workspace_index(origin.workspace).is_none() {
        // The workspace was closed since: the file's own, shown nowhere new.
        let home = ed
            .buffer_workspace(file)
            .unwrap_or_else(|| ed.current_workspace());
        return (None, home);
    }
    let in_origin = |w: &WindowId| ed.window_workspace(*w) == Some(origin.workspace);
    let base = origin
        .window
        .filter(|w| in_origin(w) && ed.window_buffer(*w) == Some(file))
        .or_else(|| ed.buffer_windows(file).into_iter().find(in_origin));
    (base, origin.workspace)
}

/// Show `text` under `title` in the information buffer, as agda2-mode's
/// `agda2-info-action` does: the text replaced, or `text` added after it if `append`, a
/// line break after a text that is not empty, and the title in the buffer's mode line in
/// both cases. `annotations` are Agda's for `text`, kept with it and drawn (R18, R80).
/// Then show the buffer.
pub(crate) fn agda_info(
    ed: &mut Ed,
    title: &str,
    text: &str,
    append: bool,
    annotations: Vec<AgdaAnnotation>,
) {
    let (base, workspace) = agda_info_place(ed, false);
    let buffer = agda_info_buffer_in(ed, workspace);
    let Some(leaf) = ed.buffer(buffer) else {
        return;
    };
    // What the buffer held, whole: the text Agda sent it, folded sections and all.
    let before = match &agda_ref(ed).info_text {
        (Some(b), text) if *b == buffer => text.clone(),
        _ => leaf.text(),
    };
    let mut body_before = 0;
    let mut dropped = 0;
    let content = if append {
        let mut body = before;
        body_before = body.chars().count();
        if !text.is_empty() {
            body.push_str(text);
            body.push('\n');
        }
        let all = body.chars().count();
        let kept = keep_last_lines(body, MAX_RUNNING_LINES);
        dropped = all - kept.chars().count();
        kept
    } else if text.is_empty() {
        String::new()
    } else {
        format!("{text}\n")
    };
    let agda = agda_mut(ed);
    agda.info_title = title.to_owned();
    let added = annotations.into_iter().map(|a| AgdaAnnotation {
        start: a.start + body_before,
        end: a.end + body_before,
        ..a
    });
    if append {
        agda.info_annotations.extend(added);
        drop_before(&mut agda.info_annotations, dropped);
    } else {
        agda.info_annotations = added.collect();
    }
    agda.info_text = (Some(buffer), content.clone());
    let annotations = agda.info_annotations.clone();
    let point = if append {
        sections::Point::End
    } else {
        sections::Point::Start
    };
    sections::write(
        ed,
        buffer,
        sections::Place::Info,
        &content,
        &annotations,
        point,
    );
    if let Some(base) = base {
        agda_show_info(ed, buffer, base);
    }
    agda_fit_info(ed, buffer, workspace);
}

/// The annotations of a text whose first `dropped` characters went, at their new places.
fn drop_before(annotations: &mut Vec<AgdaAnnotation>, dropped: usize) {
    if dropped == 0 {
        return;
    }
    annotations.retain(|a| a.start >= dropped);
    for a in annotations {
        a.start -= dropped;
        a.end -= dropped;
    }
}

/// The name of the buffer of Agda's debug output (`agda2-verbose`).
pub const AGDA_DEBUG_BUFFER: &str = "*Agda debug*";

/// Add `text` and a line break to `*Agda debug*`, as agda2-mode's `agda2-verbose` does
/// (nothing for an empty text), keeping its last [`MAX_RUNNING_LINES`] lines. The buffer
/// is not shown.
fn agda_verbose(ed: &mut Ed, text: &str, annotations: Vec<AgdaAnnotation>) {
    if text.is_empty() {
        return;
    }
    let buffer = match agda_ref(ed).debug.filter(|b| ed.buffer(*b).is_some()) {
        Some(buffer) => buffer,
        None => {
            let buffer = ed.create_buffer(AGDA_DEBUG_BUFFER);
            let _ = ed.set_buffer_read_only(buffer, true);
            let agda = agda_mut(ed);
            agda.debug = Some(buffer);
            agda.debug_annotations.clear();
            buffer
        }
    };
    let mut before = 0;
    let mut dropped = 0;
    ed.draw_buffer(buffer, |leaf| {
        let mut all = leaf.text();
        before = all.chars().count();
        all.push_str(text);
        all.push('\n');
        let length = all.chars().count();
        let kept = keep_last_lines(all, MAX_RUNNING_LINES);
        dropped = length - kept.chars().count();
        leaf.replace_all(&kept);
        leaf.set_point(leaf.len_chars());
    });
    let agda = agda_mut(ed);
    agda.debug_annotations
        .extend(annotations.into_iter().map(|a| AgdaAnnotation {
            start: a.start + before,
            end: a.end + before,
            ..a
        }));
    drop_before(&mut agda.debug_annotations, dropped);
    // As agda2-mode's `agda2-verbose` loads them into its text (R80).
    let annotations = agda_ref(ed).debug_annotations.clone();
    info::draw(ed, buffer, &annotations);
}

/// Show the information buffer beside `base`, unless its workspace shows it already.
pub(crate) fn agda_show_info(ed: &mut Ed, info: BufferId, base: WindowId) {
    let beside = DisplayAction::new()
        .from(base)
        .side(Direction::Right)
        .cells(INFO_COLUMNS as usize);
    let _ = ed.display_buffer(info, &beside);
}

/// Fit the window of `workspace` that shows the information buffer to what it shows,
/// as agda2-mode does with `fit-window-to-buffer` (R59).
pub(crate) fn agda_fit_info(ed: &mut Ed, info: BufferId, workspace: NodeId) {
    if !ed.setting::<bool>(AGDA_FIT_SETTING).unwrap_or(true) {
        return;
    }
    // Only the workspace the command was run in: never a window of another (R20).
    let Some(window) = ed
        .buffer_windows(info)
        .into_iter()
        .find(|w| ed.window_workspace(*w) == Some(workspace))
    else {
        return;
    };
    // Resized by the owner since it was fitted, his size stays.
    ed.fit_window_unless_resized(window, |axis, (lines, columns), share| match axis {
        Axis::Columns => {
            let area = (columns as f64 / share).round();
            (
                INFO_MIN_COLUMNS,
                INFO_COLUMNS.min(area / 2.0).floor() as usize,
            )
        }
        Axis::Rows => {
            let area = (lines as f64 / share).round();
            (INFO_MIN_LINES, (area * INFO_MAX_HEIGHT).floor() as usize)
        }
    });
}

pub(crate) fn agda_pn(ed: &Ed, buffer: BufferId, pos: usize) -> Option<Pn> {
    let leaf = ed.buffer(buffer)?;
    let line = leaf.line_of(pos);
    Some(Pn {
        pos: pos + 1,
        line: line + 1,
        col: pos - leaf.line_start(line) + 1,
    })
}

/// The range of the text inside a goal's braces.
pub(crate) fn agda_goal_range(ed: &Ed, buffer: BufferId, goal: AgdaGoal) -> Option<(Pn, Pn)> {
    Some((
        agda_pn(ed, buffer, goal.start + 2)?,
        agda_pn(ed, buffer, goal.end.saturating_sub(2))?,
    ))
}

pub(crate) fn agda_goal_text(ed: &Ed, buffer: BufferId, goal: AgdaGoal) -> String {
    ed.buffer(buffer)
        .and_then(|leaf| {
            leaf.substring(goal.start + 2, goal.end.saturating_sub(2))
                .ok()
        })
        .unwrap_or_default()
}

/// Run `command <goal> <range> <input>` for the goal at point (agda2-goal-cmd).
pub(crate) fn agda_goal_cmd(
    ed: &mut Ed,
    buffer: BufferId,
    command: String,
    save: bool,
    want: Want,
) -> Result<(), WireError> {
    let point = ed.buf(buffer)?.point();
    let goal = ed
        .agda_goal_at(buffer, point)
        .ok_or_else(|| agda_error("This command needs point in a goal"))?;
    if ed.agda_busy() {
        return Err(busy());
    }
    let text = agda_goal_text(ed, buffer, goal);
    match want {
        Want::Nothing => agda_send_goal(ed, buffer, &command, save, goal, None, ""),
        Want::Ask(prompt) if text.trim().is_empty() => {
            let id = goal.id;
            ed.prompt(
                Prompt::call(format!("{prompt}: "), move |ed, answer| {
                    let goal =
                        agda_goal(ed, buffer, id).ok_or_else(|| agda_error("The goal is gone"))?;
                    agda_send_goal(ed, buffer, &command, save, goal, None, answer)?;
                    Ok(AfterPrompt::Done)
                })
                .initial_input(text),
            )
        }
        Want::Ask(_) | Want::Goal => {
            let range = agda_goal_range(ed, buffer, goal);
            agda_send_goal(ed, buffer, &command, save, goal, range, &text)
        }
    }
}

pub(crate) fn agda_send_goal(
    ed: &mut Ed,
    buffer: BufferId,
    command: &str,
    save: bool,
    goal: AgdaGoal,
    range: Option<(Pn, Pn)>,
    input: &str,
) -> Result<(), WireError> {
    let file = agda_file(ed, buffer)?;
    let line = format!(
        "{command} {} {} {}",
        goal.id,
        protocol::range(&file, range),
        protocol::quote(input)
    );
    agda_go(ed, buffer, save, range.is_some(), &line)?;
    // A case split's clauses replace this goal's (agda2-mode: the line at point).
    if let Some(running) = agda_mut(ed)
        .session
        .as_mut()
        .and_then(|s| s.running.as_mut())
    {
        running.goal = Some(goal.id);
    }
    Ok(())
}

/// Run `command` with what the minibuffer reads after `prompt` (quoted) as its last
/// argument.
pub(crate) fn agda_toplevel_ask(
    ed: &mut Ed,
    buffer: BufferId,
    prompt: &str,
    command: String,
) -> Result<(), WireError> {
    agda_file(ed, buffer)?;
    if ed.agda_busy() {
        return Err(busy());
    }
    ed.prompt(Prompt::call(format!("{prompt}: "), move |ed, answer| {
        let line = format!("{command} {}", protocol::quote(answer));
        agda_go(ed, buffer, false, true, &line)?;
        Ok(AfterPrompt::Done)
    }))
}

/// [`Ed::agda_goto_definition`]; with `load`, a file not loaded yet (no definition
/// site known at point) is loaded first, and the jump happens when Agda is done.
pub(crate) fn agda_goto_definition_or_load(
    ed: &mut Ed,
    buffer: BufferId,
    load: bool,
) -> Result<(), WireError> {
    let point = ed.buf(buffer)?.point();
    let site = agda_precise_site(ed, buffer);
    let Some((file, pos)) = site else {
        if load && agda_ref(ed).buffers.contains(&buffer) {
            if agda_ref(ed)
                .pending_goto
                .is_some_and(|(pending, _)| pending == buffer)
            {
                // Pressed again while the load runs: go from here instead.
                agda_mut(ed).pending_goto = Some((buffer, point));
                ed.set_message("Still loading the file to find the definition…");
                return Ok(());
            }
            // Agda's highlighting says where names are defined; it comes with a load.
            ed.agda_load(buffer)?;
            agda_mut(ed).pending_goto = Some((buffer, point));
            ed.set_message("Loading the file to find the definition…");
            return Ok(());
        }
        return Err(agda_error("No definition site known here"));
    };
    ed.remember_jump();
    let target = ed.open_file(&file)?;
    let len = ed.buf(target)?.len_chars();
    ed.set_point(target, pos.saturating_sub(1).min(len))?;
    ed.windows_after_command();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: packages/agda#R1
    #[test]
    fn agda_files_are_known_by_name() {
        for name in [
            "A.agda",
            "B.lagda",
            "C.lagda.md",
            "D.lagda.tex",
            "E.LAGDA.typ",
        ] {
            assert!(is_agda_file(Path::new(name)), "{name}");
        }
        for name in ["A.rs", "agda", "A.agdai"] {
            assert!(!is_agda_file(Path::new(name)), "{name}");
        }
    }

    // spec: packages/agda#R46
    #[test]
    fn running_information_keeps_its_last_lines() {
        let text = "a\nb\nc\nd\n".to_owned();
        assert_eq!(keep_last_lines(text.clone(), 4), text);
        assert_eq!(keep_last_lines(text.clone(), 2), "c\nd\n");
        assert_eq!(keep_last_lines(text, 0), "");
        let many: String = (0..MAX_RUNNING_LINES + 5)
            .map(|i| format!("Checking M{i}\n"))
            .collect();
        let kept = keep_last_lines(many, MAX_RUNNING_LINES);
        assert_eq!(kept.lines().count(), MAX_RUNNING_LINES);
        assert!(kept.starts_with("Checking M5\n"), "{}", &kept[..40]);
        assert!(kept.ends_with(&format!("Checking M{}\n", MAX_RUNNING_LINES + 4)));
    }

    // spec: packages/agda#R9, packages/agda#R45
    #[test]
    fn prefix_arguments_choose_the_normalisation() {
        assert_eq!(rewrite(None, false), "Simplified");
        assert_eq!(rewrite(Some(4), false), "Instantiated");
        assert_eq!(rewrite(Some(16), true), "Normalised");
        assert_eq!(rewrite(Some(64), true), "HeadNormal");
        assert_eq!(rewrite(None, true), "AsIs");
        assert_eq!(compute_mode(Some(4)), "IgnoreAbstract");
    }
}

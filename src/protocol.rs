//! Agda's Emacs protocol, `agda --interaction`, as agda2-mode speaks it: the commands edom
//! sends (`IOTCM` lines), and what Agda prints back, split into lines and read as Lisp data
//! into [`Reply`]s. Nothing Agda prints is evaluated: each line is read with the elisp data
//! reader and taken apart by the names of the functions agda2-mode would call
//! (`agda2-info-action`, `agda2-goals-action`, ...), as `agda2-exec-response` checks them
//! against their declared argument types before it applies them.
//!
//! Agda prints `Agda2> ` when it waits for a command, then one Lisp form per line for each
//! response (`Agda.Interaction.EmacsTop`). A form `((last . N) . FORM)` is run after the
//! prompt, the lowest `N` first (agda2-mode's `agda2-run-last-commands`). The texts of the
//! information buffer are Agda's own, with the annotations it sends for them.
//!
//! The reader runs on a thread of the Agda process's own: it splits lines, reads them, and
//! takes in the highlighting files Agda names (`agda2-highlight-load-and-delete-action`), so
//! the editor's thread only applies them.

use std::path::{Path, PathBuf};

use edom_api::elisp::{read_all, Sexp};

/// The prompt Agda prints when it is ready for a command (agda2-mode's
/// `agda2-output-prompt`).
pub(crate) const PROMPT: &str = "Agda2> ";

/// A Haskell string literal of `s`, as Agda's command parser reads it: quotes, backslashes
/// and control characters escaped, and non-ASCII characters as `\xNNNN\&`, as agda2-mode's
/// `agda2-string-quote` writes them. agda2-mode leaves control characters other than a line
/// break as they are; here they are escaped too (`\t`, `\r`, `\NN\&`), which Agda reads as
/// the same characters, so that one command is always one line (spec R51).
pub(crate) fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_ascii_control() => out.push_str(&format!("\\{}\\&", c as u32)),
            c if c.is_ascii() => out.push(c),
            c => out.push_str(&format!("\\x{:x}\\&", c as u32)),
        }
    }
    out.push('"');
    out
}

/// A position as Agda's ranges take it: the character offset from the start of the file
/// (from 1), the line (from 1) and the column (from 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pn {
    pub(crate) pos: usize,
    pub(crate) line: usize,
    pub(crate) col: usize,
}

/// The range of `file` from `start` to `end`, or `noRange` without positions.
pub(crate) fn range(file: &str, span: Option<(Pn, Pn)>) -> String {
    match span {
        None => "noRange".to_owned(),
        Some((a, b)) => format!(
            "(intervalsToRange (Just (mkAbsolute {})) [Interval () (Pn () {} {} {}) (Pn () {} {} {})])",
            quote(file),
            a.pos,
            a.line,
            a.col,
            b.pos,
            b.line,
            b.col
        ),
    }
}

/// One command line, as agda2-mode's `agda2-go` writes it: `IOTCM "file" <highlighting
/// level> Indirect (<command>)`. `Indirect` lets Agda put large highlighting in a temporary
/// file rather than in one line of its output.
pub(crate) fn iotcm(file: &str, highlight: bool, command: &str) -> String {
    let level = if highlight { "NonInteractive" } else { "None" };
    iotcm_level(file, level, command)
}

/// [`iotcm`] at highlighting level `level`: `None`, `NonInteractive` or `Interactive`, as
/// agda2-mode's `agda2-highlight-level` gives it.
pub(crate) fn iotcm_level(file: &str, level: &str, command: &str) -> String {
    format!("IOTCM {} {level} Indirect ({command})\n", quote(file))
}

/// What came out of Agda, split.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Line {
    /// It is ready for the next command.
    Prompt,
    /// One line of output: a response, or something that is not one.
    Text(String),
    /// A line over the limit was dropped, up to its next line break (spec R41).
    TooLong,
}

/// The longest line of Agda's output kept, in bytes (spec R41); also the largest
/// highlighting file read.
pub(crate) const MAX_LINE: usize = 256 * 1024 * 1024;

/// Splits what Agda prints into prompts and lines.
#[derive(Debug)]
pub(crate) struct Lines {
    carry: String,
    /// The longest line kept, in bytes.
    limit: usize,
    /// A line over the limit is being dropped: everything up to its next break goes.
    dropping: bool,
}

impl Default for Lines {
    fn default() -> Lines {
        Lines::with_limit(MAX_LINE)
    }
}

impl Lines {
    /// Lines of at most `limit` bytes.
    pub(crate) fn with_limit(limit: usize) -> Lines {
        Lines {
            carry: String::new(),
            limit,
            dropping: false,
        }
    }

    pub(crate) fn push(&mut self, text: &str) -> Vec<Line> {
        let mut text = text;
        if self.dropping {
            match text.find('\n') {
                Some(newline) => {
                    self.dropping = false;
                    text = &text[newline + 1..];
                }
                None => return Vec::new(),
            }
        }
        self.carry.push_str(text);
        let mut out = Vec::new();
        loop {
            if let Some(rest) = self.carry.strip_prefix(PROMPT) {
                self.carry = rest.to_owned();
                out.push(Line::Prompt);
                continue;
            }
            if self.carry.is_empty() || PROMPT.starts_with(self.carry.as_str()) {
                // Nothing, or what may be the start of a prompt.
                break;
            }
            let Some(newline) = self.carry.find('\n') else {
                if self.carry.len() > self.limit {
                    // Already too long with no break yet: drop it, and the rest of it as
                    // it comes.
                    self.carry = String::new();
                    self.dropping = true;
                    out.push(Line::TooLong);
                }
                break;
            };
            if newline > self.limit {
                self.carry.drain(..=newline);
                out.push(Line::TooLong);
                continue;
            }
            let line: String = self.carry.drain(..=newline).collect();
            let line = line.trim();
            if !line.is_empty() {
                out.push(Line::Text(line.to_owned()));
            }
        }
        out
    }
}

/// One annotation Agda sends, as annotation.el's `annotation-load` takes it: `(START END
/// ASPECTS [TOKEN-BASED [NOTE [(FILE . POSITION)]]])`. Of the file's highlighting, `start`
/// and `end` are buffer positions (from 1, `end` excluded); of a text for the information
/// buffer, offsets into that text (from 0). The aspects are Agda's names (`keyword`,
/// `function`, `unsolvedmeta`, ...); `url` is the link of an aspect list `(url "...")`,
/// which Agda gives the names of its warnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    pub start: usize,
    pub end: usize,
    pub aspects: Vec<String>,
    pub url: Option<String>,
    /// Whether it is token-based highlighting (from the lexer, not the type checker).
    pub token_based: bool,
    /// The note Agda attaches (shown as a help text by agda2-mode), if any.
    pub note: Option<String>,
    /// Where what it names is defined: the file, and the position in it (from 1).
    pub site: Option<(PathBuf, usize)>,
}

/// What a give did to the goal (`agda2-give-action`'s second argument).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Given {
    /// Keep the goal's text, in parentheses (`'paren`).
    Paren,
    /// Keep the goal's text as it is (`'no-paren`, or nil).
    NoParen,
    /// Replace it by this.
    Text(String),
}

/// One response of Agda's, by the agda2-mode function it calls.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Response {
    /// The prompt: Agda is ready for the next command.
    Ready,
    /// `agda2-status-action`: `Checked`, `ShowImplicit`, `ShowIrrelevant`, those that hold.
    Status(Vec<String>),
    /// `agda2-info-action` (and `-and-copy`, `copy`): show `text` under `title` in the
    /// information buffer, after what it shows if `append`.
    Info {
        title: String,
        text: String,
        append: bool,
        annotations: Vec<Annotation>,
        copy: bool,
    },
    /// `agda2-verbose`: debug output, appended to `*Agda debug*`.
    Verbose {
        text: String,
        annotations: Vec<Annotation>,
    },
    /// `agda2-highlight-add-annotations`, or a highlighting file read: the file's
    /// highlighting. `remove`: Agda asks that the token-based highlighting be replaced.
    Highlight {
        remove: bool,
        items: Vec<Annotation>,
    },
    /// `agda2-highlight-load-and-delete-action`: the highlighting is in this file. The
    /// reader thread takes it in ([`take_highlighting_file`]) before the editor sees it.
    HighlightFile(PathBuf),
    /// `agda2-highlight-clear`: remove the highlighting (only the token-based, if
    /// `token_based`).
    ClearHighlighting { token_based: bool },
    /// `agda2-goals-action`: the goals' numbers, in the order of the holes in the text.
    Goals(Vec<u64>),
    /// `agda2-give-action`.
    Give { goal: u64, given: Given },
    /// `agda2-make-case-action` (`-extendlam`): replace the clause of the goal the command
    /// ran on (of the extended lambda) by `clauses`, and load again.
    MakeCase {
        extended_lambda: bool,
        clauses: Vec<String>,
    },
    /// `agda2-solveAll-action`: each goal and its solution.
    SolveAll(Vec<(u64, String)>),
    /// `agda2-solve-action`: put `text` in the goal and give it.
    Solve { goal: u64, text: String },
    /// `agda2-maybe-goto`: point to this position (from 1) of the file, if a buffer visits
    /// it.
    Goto { file: PathBuf, position: usize },
    /// `agda2-abort-done`.
    AbortDone,
    /// `agda2-exit-done`.
    ExitDone,
    /// A line that is not one form, or a response this front end does not know, or not of
    /// the arguments that function takes; ignored, as agda2-mode ignores what it cannot read
    /// and refuses a function it does not know.
    Other(String),
}

/// A response, and its priority when Agda tagged it to run after the prompt.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reply {
    pub(crate) last: Option<i64>,
    pub(crate) response: Response,
}

impl Reply {
    pub(crate) fn now(response: Response) -> Reply {
        Reply {
            last: None,
            response,
        }
    }
}

/// `(a . (b c))` as `(a b c)`: a list whose tail is a list is that one list.
fn flatten(form: Sexp) -> Sexp {
    match form {
        Sexp::List(mut items, Some(tail)) => match flatten(*tail) {
            Sexp::List(more, rest) => {
                items.extend(more);
                Sexp::List(items, rest)
            }
            tail => Sexp::List(items, Some(Box::new(tail))),
        },
        other => other,
    }
}

/// `form` without a `quote` around it, as `agda2-exec-response` takes its arguments.
fn unquoted(form: &Sexp) -> &Sexp {
    match form {
        Sexp::List(items, None) => match items.as_slice() {
            [Sexp::Sym(q), inner] if q == "quote" => inner,
            _ => form,
        },
        _ => form,
    }
}

fn nil(form: &Sexp) -> bool {
    matches!(form, Sexp::Sym(s) if s == "nil")
        || matches!(form, Sexp::List(items, None) if items.is_empty())
}

/// A proper list's items; nil is the empty list.
fn list(form: &Sexp) -> Option<&[Sexp]> {
    if nil(form) {
        return Some(&[]);
    }
    match form {
        Sexp::List(items, None) => Some(items),
        _ => None,
    }
}

fn string(form: &Sexp) -> Option<String> {
    match form {
        Sexp::Str(s) => Some(s.clone()),
        _ => None,
    }
}

fn int(form: &Sexp) -> Option<i64> {
    match form {
        Sexp::Int(n) => Some(*n),
        _ => None,
    }
}

fn natural(form: &Sexp) -> Option<usize> {
    usize::try_from(int(form)?).ok()
}

fn goal(form: &Sexp) -> Option<u64> {
    u64::try_from(int(form)?).ok()
}

/// One annotation, `(START END ASPECTS [TOKEN-BASED [NOTE [(FILE . POSITION)]]])`.
pub(crate) fn annotation(form: &Sexp) -> Option<Annotation> {
    let items = list(unquoted(form))?;
    let [start, end, aspects, rest @ ..] = items else {
        return None;
    };
    let mut names = Vec::new();
    let mut url = None;
    for aspect in list(aspects)? {
        match aspect {
            Sexp::Sym(name) => names.push(name.clone()),
            Sexp::Str(link) => url = Some(link.clone()),
            _ => return None,
        }
    }
    if names.first().is_some_and(|n| n == "url") && url.is_some() {
        names.remove(0);
    }
    let note = rest.get(1).filter(|n| !nil(n));
    let site = rest.get(2).filter(|s| !nil(s));
    Some(Annotation {
        start: natural(start)?,
        end: natural(end)?,
        aspects: names,
        url,
        token_based: rest.first().is_some_and(|t| !nil(t)),
        note: match note {
            Some(note) => Some(string(note)?),
            None => None,
        },
        site: match site {
            Some(Sexp::List(file, Some(position))) => match file.as_slice() {
                [Sexp::Str(file)] => Some((PathBuf::from(file), natural(position)?)),
                _ => return None,
            },
            Some(_) => return None,
            None => None,
        },
    })
}

fn annotations(forms: &[Sexp]) -> Option<Vec<Annotation>> {
    forms.iter().map(annotation).collect()
}

/// The arguments of a response, unquoted, if there are at least `min` and at most `max`.
fn args(items: &[Sexp], min: usize, max: usize) -> Option<Vec<&Sexp>> {
    (min..=max)
        .contains(&items.len())
        .then(|| items.iter().map(unquoted).collect())
}

/// The response `head` called with `items`, or `None` when they are not the arguments that
/// function takes.
fn response(head: &str, items: &[Sexp]) -> Option<Response> {
    Some(match head {
        "agda2-status-action" => {
            let [status] = args(items, 1, 1)?[..] else {
                return None;
            };
            Response::Status(
                string(status)?
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
            )
        }
        "agda2-info-action" | "agda2-info-action-and-copy" => {
            let copy = head == "agda2-info-action-and-copy";
            let all = args(items, 2, usize::MAX)?;
            let rest: &[Sexp] = items.get(3..).unwrap_or(&[]);
            if copy && !rest.is_empty() {
                return None;
            }
            Response::Info {
                title: string(all[0])?,
                text: string(all[1])?,
                append: all.get(2).is_some_and(|a| !nil(a)),
                annotations: annotations(rest)?,
                copy,
            }
        }
        "agda2-verbose" => {
            let all = args(items, 1, usize::MAX)?;
            Response::Verbose {
                text: string(all[0])?,
                annotations: annotations(&items[1..])?,
            }
        }
        "agda2-highlight-add-annotations" => {
            let all = args(items, 1, usize::MAX)?;
            Response::Highlight {
                remove: !nil(all[0]),
                items: annotations(&items[1..])?,
            }
        }
        "agda2-highlight-load-and-delete-action" => {
            let [file] = args(items, 1, 1)?[..] else {
                return None;
            };
            Response::HighlightFile(PathBuf::from(string(file)?))
        }
        "agda2-highlight-clear" => {
            let all = args(items, 0, 1)?;
            Response::ClearHighlighting {
                token_based: all.first().is_some_and(|t| !nil(t)),
            }
        }
        "agda2-goals-action" => {
            let [goals] = args(items, 1, 1)?[..] else {
                return None;
            };
            Response::Goals(list(goals)?.iter().map(goal).collect::<Option<_>>()?)
        }
        "agda2-give-action" => {
            let [id, given] = args(items, 2, 2)?[..] else {
                return None;
            };
            let given = match given {
                Sexp::Str(text) => Given::Text(text.clone()),
                Sexp::Sym(s) if s == "paren" => Given::Paren,
                Sexp::Sym(s) if s == "no-paren" => Given::NoParen,
                g if nil(g) => Given::NoParen,
                _ => return None,
            };
            Response::Give {
                goal: goal(id)?,
                given,
            }
        }
        "agda2-make-case-action" | "agda2-make-case-action-extendlam" => {
            let [clauses] = args(items, 1, 1)?[..] else {
                return None;
            };
            Response::MakeCase {
                extended_lambda: head.ends_with("extendlam"),
                clauses: list(clauses)?.iter().map(string).collect::<Option<_>>()?,
            }
        }
        "agda2-solveAll-action" => {
            let [solutions] = args(items, 1, 1)?[..] else {
                return None;
            };
            let solutions = list(solutions)?;
            if solutions.len() % 2 != 0 {
                return None;
            }
            Response::SolveAll(
                solutions
                    .chunks(2)
                    .map(|pair| Some((goal(&pair[0])?, string(&pair[1])?)))
                    .collect::<Option<_>>()?,
            )
        }
        "agda2-solve-action" => {
            let [id, text] = args(items, 2, 2)?[..] else {
                return None;
            };
            Response::Solve {
                goal: goal(id)?,
                text: string(text)?,
            }
        }
        "agda2-maybe-goto" | "agda2-goto" => {
            let [place] = args(items, 1, 1)?[..] else {
                return None;
            };
            let Sexp::List(file, Some(position)) = place else {
                return None;
            };
            let [Sexp::Str(file)] = file.as_slice() else {
                return None;
            };
            Response::Goto {
                file: PathBuf::from(file),
                position: natural(position)?,
            }
        }
        "agda2-abort-done" => {
            args(items, 0, 0)?;
            Response::AbortDone
        }
        "agda2-exit-done" => {
            args(items, 0, 0)?;
            Response::ExitDone
        }
        _ => return None,
    })
}

/// Read one line Agda printed: one list, its whole line, as agda2-mode's output filter reads
/// it; a `((last . N) . FORM)` gives its priority.
pub(crate) fn parse(line: &str) -> Reply {
    let other = || Reply::now(Response::Other(line.to_owned()));
    let Ok(mut forms) = read_all(line) else {
        return other();
    };
    if forms.len() != 1 {
        return other();
    }
    let Sexp::List(mut items, None) = flatten(forms.remove(0)) else {
        return other();
    };
    let mut last = None;
    if let Some(Sexp::List(tag, Some(priority))) = items.first() {
        if let ([Sexp::Sym(name)], Sexp::Int(n)) = (tag.as_slice(), priority.as_ref()) {
            if name == "last" {
                last = Some(*n);
                items.remove(0);
            }
        }
    }
    let Some((Sexp::Sym(head), rest)) = items.split_first() else {
        return other();
    };
    match response(head, rest) {
        Some(response) => Reply { last, response },
        None => other(),
    }
}

/// The highlighting of a file Agda wrote (`(REMOVE ANNOTATION...)`).
pub(crate) fn parse_highlighting(text: &str) -> Option<Response> {
    let forms = read_all(text).ok()?;
    let [form] = forms.as_slice() else {
        return None;
    };
    let items = list(form)?;
    let (remove, items) = items.split_first()?;
    Some(Response::Highlight {
        remove: !nil(remove),
        items: annotations(items)?,
    })
}

/// Why a highlighting file Agda named is not read: it is not a file Agda wrote for the
/// front end in its temporary directory `tmp` (spec R65).
pub(crate) fn highlighting_file_refused(
    files: &edom_api::fs::FileAccess,
    tmp: &Path,
    path: &Path,
) -> Option<String> {
    let path = edom_api::fs::normalize(path);
    let in_tmp = path.parent() == Some(edom_api::fs::normalize(tmp).as_path());
    let named = path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("agda2-"));
    if !path.is_absolute() || !in_tmp || !named {
        return Some(format!(
            "{} is not a file of Agda's in {}",
            path.display(),
            tmp.display()
        ));
    }
    match files.link_metadata(&path) {
        Ok(m) if m.kind == edom_api::fs::FileKind::File => None,
        Ok(_) => Some(format!("{} is not a regular file", path.display())),
        Err(e) => Some(e.to_string()),
    }
}

/// Take in the highlighting file `path` Agda named, as agda2-mode's
/// `agda2-highlight-load-and-delete-action` does: read it and delete it. Only a regular file
/// directly in `tmp`, Agda's temporary directory, whose name starts `agda2-` (Agda's
/// `agda2-mode…`, ragda's `agda2-highlighting-…`), is read or deleted; anything else is
/// left alone (spec R65). `None` when it is refused or cannot be read.
pub(crate) fn take_highlighting_file(
    files: &edom_api::fs::FileAccess,
    tmp: &Path,
    path: &Path,
) -> Option<Response> {
    if highlighting_file_refused(files, tmp, path).is_some() {
        return None;
    }
    let path = edom_api::fs::normalize(path);
    let read = files.read_no_follow(&path, MAX_LINE as u64);
    let _ = files.remove_file(&path);
    parse_highlighting(&String::from_utf8_lossy(&read.ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: packages/agda#R6, packages/agda#R51
    #[test]
    fn strings_are_quoted_as_agda2_mode_quotes_them() {
        assert_eq!(quote("a\"b\\c\nd"), r#""a\"b\\c\nd""#);
        assert_eq!(quote("x → ℕ"), r#""x \x2192\& \x2115\&""#);
        assert_eq!(quote("a\rb\tc\u{7}"), r#""a\rb\tc\7\&""#);
    }

    // spec: packages/agda#R6
    #[test]
    fn commands_and_ranges_are_written_as_iotcm_lines() {
        let at = Pn {
            pos: 92,
            line: 8,
            col: 11,
        };
        let to = Pn {
            pos: 93,
            line: 8,
            col: 12,
        };
        assert_eq!(
            range("/t/A.agda", Some((at, to))),
            "(intervalsToRange (Just (mkAbsolute \"/t/A.agda\")) [Interval () (Pn () 92 8 11) (Pn () 93 8 12)])"
        );
        assert_eq!(
            iotcm("/t/A.agda", true, "Cmd_load \"/t/A.agda\" []"),
            "IOTCM \"/t/A.agda\" NonInteractive Indirect (Cmd_load \"/t/A.agda\" [])\n"
        );
        assert_eq!(
            iotcm("/t/A.agda", false, "Cmd_show_version"),
            "IOTCM \"/t/A.agda\" None Indirect (Cmd_show_version)\n"
        );
    }

    // spec: packages/agda#R8
    #[test]
    fn prompts_and_lines_are_split_wherever_the_output_is_cut() {
        let mut lines = Lines::default();
        assert_eq!(lines.push("Agd"), vec![]);
        assert_eq!(
            lines.push("a2> (a 1)\n(b"),
            vec![Line::Prompt, Line::Text("(a 1)".to_owned())]
        );
        assert_eq!(
            lines.push(" 2)\nAgda2> "),
            vec![Line::Text("(b 2)".to_owned()), Line::Prompt]
        );
        assert_eq!(lines.push(""), vec![]);
    }

    // spec: packages/agda#R41
    #[test]
    fn a_line_over_the_limit_is_dropped_up_to_its_break() {
        let mut lines = Lines::with_limit(8);
        assert_eq!(lines.push("Agda2> 0123"), vec![Line::Prompt]);
        // Past the limit with no break: dropped now, and what follows up to the break.
        assert_eq!(lines.push("456789"), vec![Line::TooLong]);
        assert_eq!(lines.push("still the same line"), vec![]);
        assert_eq!(
            lines.push(" end\n(a 1)\nAgda2> "),
            vec![Line::Text("(a 1)".to_owned()), Line::Prompt]
        );
        // A long line that comes whole, break and all, is dropped too.
        assert_eq!(
            lines.push("0123456789abc\n(b)\n"),
            vec![Line::TooLong, Line::Text("(b)".to_owned())]
        );
        assert_eq!(Lines::default().limit, MAX_LINE);
        assert_eq!(MAX_LINE, 256 * 1024 * 1024);
    }

    fn now(response: Response) -> Reply {
        Reply::now(response)
    }

    // spec: packages/agda#R8, packages/agda#R41
    #[test]
    fn responses_are_read_as_data() {
        assert_eq!(
            parse(r#"(agda2-status-action "Checked,ShowImplicit")"#),
            now(Response::Status(vec![
                "Checked".into(),
                "ShowImplicit".into()
            ]))
        );
        assert_eq!(
            parse(r#"(agda2-status-action "")"#),
            now(Response::Status(vec![]))
        );
        // Agda's string escapes: a line break, a quote and a backslash; the rest as it is.
        assert_eq!(
            parse(r#"(agda2-info-action "*Error*" "a\n\"b\" \\ →	x" nil)"#),
            now(Response::Info {
                title: "*Error*".into(),
                text: "a\n\"b\" \\ →\tx".into(),
                append: false,
                annotations: vec![],
                copy: false,
            })
        );
        let info = r#"(agda2-info-action "*All Goals*" "?0 : ℕ" nil '(0 1 (symbol) t) '(5 6 (function) nil nil ("/t/A.agda" . 25)) '(7 9 (url "https://x/y") t))"#;
        let Reply {
            last: None,
            response: Response::Info { annotations, .. },
        } = parse(info)
        else {
            panic!("{:?}", parse(info));
        };
        assert_eq!(
            annotations,
            [
                Annotation {
                    start: 0,
                    end: 1,
                    aspects: vec!["symbol".into()],
                    url: None,
                    token_based: true,
                    note: None,
                    site: None,
                },
                Annotation {
                    start: 5,
                    end: 6,
                    aspects: vec!["function".into()],
                    url: None,
                    token_based: false,
                    note: None,
                    site: Some((PathBuf::from("/t/A.agda"), 25)),
                },
                Annotation {
                    start: 7,
                    end: 9,
                    aspects: vec![],
                    url: Some("https://x/y".into()),
                    token_based: true,
                    note: None,
                    site: None,
                },
            ]
        );
        assert_eq!(
            parse(r#"(agda2-info-action "*Type-checking*" "Checking A." t)"#).response,
            Response::Info {
                title: "*Type-checking*".into(),
                text: "Checking A.".into(),
                append: true,
                annotations: vec![],
                copy: false,
            }
        );
        // Mimer's answer has no third argument.
        assert!(matches!(
            parse(r#"((last . 1) . (agda2-info-action "*Mimer*" "No solution found"))"#),
            Reply {
                last: Some(1),
                response: Response::Info { append: false, .. }
            }
        ));
        assert!(matches!(
            parse(r#"(agda2-info-action-and-copy "*Helper function*" "aux : ℕ\n" nil)"#).response,
            Response::Info { copy: true, .. }
        ));
        assert_eq!(
            parse(r#"((last . 1) . (agda2-goals-action '(0 1 3)))"#),
            Reply {
                last: Some(1),
                response: Response::Goals(vec![0, 1, 3])
            }
        );
        assert_eq!(
            parse("((last . 1) . (agda2-goals-action '()))").response,
            Response::Goals(vec![])
        );
        assert_eq!(
            parse(r#"(agda2-give-action 3 "suc ?")"#).response,
            Response::Give {
                goal: 3,
                given: Given::Text("suc ?".into())
            }
        );
        assert_eq!(
            parse("(agda2-give-action 0 'paren)").response,
            Response::Give {
                goal: 0,
                given: Given::Paren
            }
        );
        assert_eq!(
            parse("(agda2-give-action 2 'no-paren)").response,
            Response::Give {
                goal: 2,
                given: Given::NoParen
            }
        );
        assert_eq!(
            parse(
                r#"((last . 2) . (agda2-make-case-action-extendlam '("zero → ?" "(suc x) → ?")))"#
            ),
            Reply {
                last: Some(2),
                response: Response::MakeCase {
                    extended_lambda: true,
                    clauses: vec!["zero → ?".into(), "(suc x) → ?".into()]
                }
            }
        );
        assert_eq!(
            parse(r#"((last . 2) . (agda2-solveAll-action '(0 "zero" 3 "suc n")))"#).response,
            Response::SolveAll(vec![(0, "zero".into()), (3, "suc n".into())])
        );
        assert_eq!(
            parse(r#"((last . 3) . (agda2-maybe-goto '("/t/A.agda" . 86)))"#),
            Reply {
                last: Some(3),
                response: Response::Goto {
                    file: PathBuf::from("/t/A.agda"),
                    position: 86
                }
            }
        );
        assert_eq!(
            parse(r#"(agda2-highlight-load-and-delete-action "/tmp/agda2-mode1-0")"#).response,
            Response::HighlightFile(PathBuf::from("/tmp/agda2-mode1-0"))
        );
        assert_eq!(
            parse(r#"(agda2-highlight-add-annotations 'nil '(167 168 (bound) nil nil ("/t/A.agda" . 155)))"#)
                .response,
            Response::Highlight {
                remove: false,
                items: vec![Annotation {
                    start: 167,
                    end: 168,
                    aspects: vec!["bound".into()],
                    url: None,
                    token_based: false,
                    note: None,
                    site: Some((PathBuf::from("/t/A.agda"), 155)),
                }]
            }
        );
        assert_eq!(
            parse("(agda2-highlight-clear)").response,
            Response::ClearHighlighting { token_based: false }
        );
        assert_eq!(parse("(agda2-abort-done)").response, Response::AbortDone);
        // Not one form, not a list, a function agda2-mode does not know, arguments of the
        // wrong types: ignored, and never evaluated.
        for line in [
            "not lisp (",
            "(a) (b)",
            "hello",
            "(shell-command \"rm -rf /\")",
            "(agda2-give-action \"x\" 'paren)",
            "(agda2-goals-action '(0 \"1\"))",
            "(agda2-status-action)",
            "(agda2-abort-done 1)",
        ] {
            assert!(
                matches!(parse(line).response, Response::Other(_)),
                "{line}: {:?}",
                parse(line)
            );
        }
    }

    // spec: packages/agda#R65
    #[test]
    fn a_highlighting_file_is_read() {
        assert_eq!(
            parse_highlighting(
                r#"(nil (1 7 (keyword) t) (13 18 (keyword) t) (46 47 (function) nil nil ("/t/A.agda" . 25)))"#
            ),
            Some(Response::Highlight {
                remove: false,
                items: vec![
                    Annotation {
                        start: 1,
                        end: 7,
                        aspects: vec!["keyword".into()],
                        url: None,
                        token_based: true,
                        note: None,
                        site: None,
                    },
                    Annotation {
                        start: 13,
                        end: 18,
                        aspects: vec!["keyword".into()],
                        url: None,
                        token_based: true,
                        note: None,
                        site: None,
                    },
                    Annotation {
                        start: 46,
                        end: 47,
                        aspects: vec!["function".into()],
                        url: None,
                        token_based: false,
                        note: None,
                        site: Some((PathBuf::from("/t/A.agda"), 25)),
                    },
                ]
            })
        );
        assert!(matches!(
            parse_highlighting("(remove)"),
            Some(Response::Highlight { remove: true, .. })
        ));
        assert_eq!(parse_highlighting("(nil (1 2"), None);
    }
}

//! The editing side of agda2-mode (docs/decisions/agda.md, AGDA-0026 to AGDA-0033; spec
//! R70 to R77): eri.el's indentation cycling on `TAB` and `S-TAB`,
//! `agda2-comment-dwim-rest-of-buffer`, a goal that goes with its text, the owner's
//! translations for the Agda input method (`agda-input-user-translations`), the owner's
//! arguments for Agda (`agda2-program-args`), `agda2-set-program-version`, and what a
//! prefix argument means to the commands that show or hide arguments.
//!
//! What agda2-mode has here that edom cannot do through its package API: `repeat-mode`
//! (`agda2-repeatable-commands`), abbreviations (`agda2-mode-abbrevs-use-defaults`),
//! refusing an edit that would break a goal's `{!` or `!}` (an overlay's
//! `modification-hooks`), and setting the program Agda is run with from a command
//! (AGDA-0029, AGDA-0031, AGDA-0033).

use edom_api::package::{event, SettingKind, SettingSpec};
use edom_api::{
    here, AfterPrompt, BufferId, Candidate, Command, Ed, Effect, Prompt, TxnSource, Value,
    WireError,
};

use crate::{agda_error, agda_go, agda_program, Agda, AGDA_GOAL_OWNER, AGDA_LAYER};

/// The layer of the keys agda2-mode's keymap has in insert state only: `TAB`, which evil's
/// motion state takes for `evil-jump-forward` (`C-i`) in every other state (AGDA-0026).
pub const AGDA_INSERT_LAYER: &str = "agda/insert";

/// The same keys with evil off.
pub const AGDA_EMACS_LAYER: &str = "agda/emacs";

/// The owner's arguments for Agda, after `--interaction` and in each `Cmd_load` (R75).
pub const AGDA_ARGS_SETTING: &str = "edom-agda-program-args";

/// The owner's translations for the Agda input method, before agda-input.el's own (R74).
pub const AGDA_USER_TRANSLATIONS_SETTING: &str = "edom-agda-input-user-translations";

/// One translation of `agda-input-user-translations`: a key sequence and its translations,
/// `("bb" . ("𝔹"))` or `("bb" "𝔹")`.
const TRANSLATION: SettingKind =
    SettingKind::Cons(&SettingKind::Str, &SettingKind::ListOf(&SettingKind::Str));

/// The package's settings of this module, for the manifest.
pub(crate) fn settings() -> Vec<SettingSpec> {
    vec![
        SettingSpec::new(
            "program-args",
            SettingKind::ListOf(&SettingKind::Str),
            Value::nil(),
            "Arguments given to Agda after --interaction, one per string, and sent with \
             each load, as agda2-mode's agda2-program-args (\"-j8\", \"--include-path=../lib\"). \
             A load sends the value it finds; the command line takes a change when Agda next \
             starts (agda2-restart). Only the owner sets it.",
        )
        // What Agda is told to do (`--allow-exec`, ...) is the owner's to say, as the
        // program is (spec/packages/api.md#R28).
        .owner_only(),
        SettingSpec::new(
            "input-user-translations",
            SettingKind::ListOf(&TRANSLATION),
            Value::nil(),
            "Translations of the owner's for the Agda input method, as agda-input.el's \
             agda-input-user-translations: a list of (KEY . (TRANSLATION ...)), KEY without \
             the backslash, (\"bb\" . (\"𝔹\")) for \\bb. They come before agda-input.el's \
             own and those it inherits from TeX. Read when the method's table is read: \
             after a change, the next start of edom (or disabling and enabling the package).",
        ),
    ]
}

/// agda2-mode's `agda2-list-quote`: `["-j8", "--safe"]`, each string quoted as
/// `agda2-string-quote` quotes it.
pub(crate) fn list_quote(strings: &[String]) -> String {
    let quoted: Vec<String> = strings.iter().map(|s| crate::protocol::quote(s)).collect();
    format!("[{}]", quoted.join(", "))
}

/// agda2-load's command for `file`: `Cmd_load FILE ARGS`, the owner's arguments as
/// agda2-mode sends them (R75).
pub(crate) fn load_command(ed: &Ed, file: &str) -> String {
    format!(
        "Cmd_load {} {}",
        crate::protocol::quote(file),
        list_quote(&program_args(ed))
    )
}

/// The owner's arguments for Agda (R75).
pub(crate) fn program_args(ed: &Ed) -> Vec<String> {
    ed.setting::<Vec<String>>(AGDA_ARGS_SETTING)
        .unwrap_or_default()
}

/// The owner's translations for the Agda input method (R74): the pairs the setting holds,
/// in its order.
pub(crate) fn user_translations(ed: &Ed) -> Vec<(String, Vec<String>)> {
    let Some(Value::List(items)) = ed.setting::<Value>(AGDA_USER_TRANSLATIONS_SETTING) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let Value::List(parts) = item else {
                return None;
            };
            let (key, rest) = parts.split_first()?;
            let Value::Str(key) = key else {
                return None;
            };
            let translations = rest
                .iter()
                .filter_map(|t| match t {
                    Value::Str(t) => Some(t.clone()),
                    _ => None,
                })
                .collect();
            Some((key.clone(), translations))
        })
        .collect()
}

/// The command agda2-mode's `agda2-display-implicit-arguments` (`kind` `Implicit`) and
/// `agda2-display-irrelevant-arguments` (`Irrelevant`) send (R77): no prefix argument
/// toggles; a positive number shows; any other prefix argument, `C-u` included, hides.
/// The core gives `C-u` as 4 (and `C-u C-u` as 16, ...), which agda2-mode tells from the
/// number 4 by its being a list; here a power of 4 is taken for `C-u`s (AGDA-0032).
pub(crate) fn display_arguments(kind: &str, prefix: Option<i64>) -> String {
    match prefix {
        None => format!("Toggle{kind}Args"),
        Some(n) if n > 0 && !is_universal(n) => format!("Show{kind}Args True"),
        Some(_) => format!("Show{kind}Args False"),
    }
}

/// Whether `n` is what one or more `C-u`s give: 4, 16, 64, ...
fn is_universal(n: i64) -> bool {
    let mut m = 4;
    while m < n {
        m = m.saturating_mul(4);
    }
    m == n
}

// ----- eri.el ------------------------------------------------------------------------

/// The characters `current-indentation` counts: blanks and tabs, each one column (Agda
/// refuses tabs in code, AGDA-0027).
fn is_indent_char(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// `current-indentation`.
fn indentation(line: &str) -> usize {
    line.chars().take_while(|&c| is_indent_char(c)).count()
}

/// `eri-current-line-empty`: nothing but blanks.
fn is_blank(line: &str) -> bool {
    line.chars().all(is_indent_char)
}

/// `eri-calculate-indentation-points-on-line`: the columns of the characters that are not
/// white space and follow white space or the start of the line, left of `max` if given,
/// in ascending order.
fn points_on_line(line: &str, max: Option<usize>) -> Vec<usize> {
    let mut out = Vec::new();
    let mut after_space = true;
    for (column, c) in line.chars().enumerate() {
        let space = c.is_whitespace();
        if !space && after_space {
            if max.is_some_and(|max| column >= max) {
                break;
            }
            out.push(column);
        }
        after_space = space;
    }
    out
}

/// `eri-calculate-indentation-points`: the columns `TAB` cycles through on line `line`,
/// whose text `text` gives (any line before it), the next first, in reverse order with
/// `reverse`. Read from the lines above it up to the first one that is not indented (or the
/// first line): the columns where a word starts that are left of every word start on the
/// lines below, and two columns in from the first line above that is not blank. The
/// current indentation is not among them.
pub(crate) fn indentation_points(
    text: impl Fn(usize) -> String,
    line: usize,
    reverse: bool,
) -> Vec<usize> {
    let current = indentation(&text(line));
    let mut points: Vec<usize> = Vec::new();
    let mut max: Option<usize> = None;
    let mut above = line;
    while above > 0 {
        above -= 1;
        let here = text(above);
        if !is_blank(&here) {
            let mut new = points_on_line(&here, max);
            new.extend(points);
            points = new;
            max = points.first().copied();
        }
        if indentation(&here) == 0 && !here.is_empty() {
            break;
        }
    }
    // `eri-new-indentation-points`: two in from the first line above that is not blank.
    let mut new = Vec::new();
    let mut above = line;
    while above > 0 {
        above -= 1;
        let here = text(above);
        if !is_blank(&here) {
            new.push(indentation(&here) + 2);
            break;
        }
    }
    new.extend(points);
    new.retain(|&p| p != current);
    new.sort_unstable();
    let split = new.iter().position(|&p| p > current).unwrap_or(new.len());
    let mut cycle: Vec<usize> = new[split..].to_vec();
    cycle.extend_from_slice(&new[..split]);
    if reverse {
        cycle.reverse();
    }
    cycle
}

/// `eri-indent`: indent the line of point to the next of its indentation points (the one
/// before, with `reverse`). Point keeps its place in the text, or goes to the
/// indentation when it was in it.
fn eri_indent(ed: &mut Ed, buffer: BufferId, reverse: bool) -> Result<(), WireError> {
    let buf = ed.buf(buffer)?;
    let point = buf.point();
    let line = buf.line_of(point);
    let text_of = |l: usize| {
        buf.substring(buf.line_start(l), buf.line_end(l))
            .unwrap_or_default()
    };
    let Some(&target) = indentation_points(text_of, line, reverse).first() else {
        return Ok(());
    };
    let start = buf.line_start(line);
    let old = indentation(&text_of(line));
    let column = point - start;
    let point = if column <= old {
        start + target
    } else {
        point + target - old
    };
    ed.edit(buffer, TxnSource::User, None, |rec| {
        if target > old {
            rec.insert(start + old, &" ".repeat(target - old))?;
        } else {
            rec.delete(start + target, start + old)?;
        }
        rec.set_point(point)
    })?;
    Ok(())
}

// ----- comments ----------------------------------------------------------------------

/// How a line changes when lines are commented out or in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LineEdit {
    /// `-- ` goes in at this column.
    Comment(usize),
    /// The columns `from..to` go: the `--` and one blank after it.
    Uncomment(usize, usize),
}

/// agda2-mode's `comment-dwim` on whole lines, with its `comment-start` `"-- "`: when every
/// line that is not blank is a comment already, the comments are taken off (`--`, any more
/// dashes after it, and one blank); otherwise every line that is not blank gets `-- ` at
/// the least indentation of those lines. Blank lines are left alone. One edit per line
/// that changes, by its index.
pub(crate) fn toggle_comments(lines: &[String]) -> Vec<(usize, LineEdit)> {
    let text: Vec<(usize, &String)> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !is_blank(line))
        .collect();
    let commented = |line: &str| {
        line.chars()
            .skip(indentation(line))
            .take(2)
            .eq("--".chars())
    };
    if text.iter().all(|(_, line)| commented(line)) {
        return text
            .into_iter()
            .map(|(i, line)| {
                let chars: Vec<char> = line.chars().collect();
                let from = indentation(line);
                let mut to = from + 2;
                while chars.get(to) == Some(&'-') {
                    to += 1;
                }
                if chars.get(to) == Some(&' ') {
                    to += 1;
                }
                (i, LineEdit::Uncomment(from, to))
            })
            .collect();
    }
    let column = text
        .iter()
        .map(|(_, line)| indentation(line))
        .min()
        .unwrap_or(0);
    text.into_iter()
        .map(|(i, _)| (i, LineEdit::Comment(column)))
        .collect()
}

/// `agda2-comment-dwim-rest-of-buffer`: comment or uncomment the lines from point's to the
/// end of the buffer, as one undo step; point keeps its place in the text, as under
/// `save-excursion`.
fn comment_rest_of_buffer(ed: &mut Ed, buffer: BufferId) -> Result<(), WireError> {
    let buf = ed.buf(buffer)?;
    let point = buf.point();
    let first = buf.line_of(point);
    let starts: Vec<usize> = (first..buf.len_lines())
        .map(|l| buf.line_start(l))
        .collect();
    let lines: Vec<String> = (first..buf.len_lines())
        .map(|l| {
            buf.substring(buf.line_start(l), buf.line_end(l))
                .unwrap_or_default()
        })
        .collect();
    let edits = toggle_comments(&lines);
    if edits.is_empty() {
        return Ok(());
    }
    // Point is on the first line: only that line's edit can move it.
    let column = point - starts[0];
    let point = match edits.first() {
        Some((0, LineEdit::Comment(at))) if *at < column => point + 3,
        Some((0, LineEdit::Uncomment(from, to))) if column >= *to => point - (to - from),
        Some((0, LineEdit::Uncomment(from, _))) if column > *from => starts[0] + from,
        _ => point,
    };
    ed.edit(buffer, TxnSource::User, None, |rec| {
        for (i, edit) in edits.iter().rev() {
            match edit {
                LineEdit::Comment(at) => rec.insert(starts[*i] + at, "-- ")?,
                LineEdit::Uncomment(from, to) => rec.delete(starts[*i] + from, starts[*i] + to)?,
            }
        }
        rec.set_point(point)
    })?;
    Ok(())
}

// ----- goals -------------------------------------------------------------------------

/// A goal whose whole text was deleted is no goal any more: its range, empty, goes with
/// its number, as agda2-mode's `agda2-protect-goal-markers` deletes the overlay of a goal
/// deleted whole (R73).
fn drop_deleted_goals(ed: &mut Ed) {
    let buffer = ed.current_buffer();
    if !ed.is_agda_buffer(buffer) {
        return;
    }
    let gone: Vec<u64> = ed
        .ranges(buffer)
        .iter()
        .filter(|r| &*r.owner == AGDA_GOAL_OWNER && r.start == r.end)
        .map(|r| r.id)
        .collect();
    for range in gone {
        ed.remove_range(buffer, range);
    }
}

// ----- agda2-set-program-version -----------------------------------------------------

/// `agda2-get-agda-program-versions`: the names of the executable files whose names start
/// with `agda-` in the absolute directories of `path`, without `agda-`, each once, in the
/// order of the directories and by name within one.
pub(crate) fn program_versions(
    fs: &edom_api::fs::FileAccess,
    path: &std::ffi::OsStr,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for dir in std::env::split_paths(path).filter(|d| d.is_absolute()) {
        let Ok(mut entries) = fs.list(&dir, 10_000) else {
            continue;
        };
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in entries {
            let Some(version) = entry.name.strip_prefix("agda-") else {
                continue;
            };
            if entry.is_dir || out.iter().any(|v| v == version) {
                continue;
            }
            let executable = fs.metadata(&dir.join(&entry.name)).is_ok_and(|m| {
                m.kind == edom_api::fs::FileKind::File
                    && m.mode.is_none_or(|mode| mode & 0o111 != 0)
            });
            if executable {
                out.push(version.to_owned());
            }
        }
    }
    out
}

/// The program `agda2-set-program-version` names for `version`: `agda-VERSION`, or `agda`
/// for an empty version or `agda`; a leading `agda-` is taken off first.
pub(crate) fn versioned_program(version: &str) -> String {
    let version = version.trim();
    let version = version.strip_prefix("agda-").unwrap_or(version);
    if version.is_empty() || version == "agda" {
        "agda".to_owned()
    } else {
        format!("agda-{version}")
    }
}

/// What `agda2-set-program-version` does with the version read (R76).
fn set_program_version(ed: &mut Ed, version: &str) -> Result<AfterPrompt, WireError> {
    let program = versioned_program(version);
    let path = std::env::var_os("PATH");
    if crate::program_path(&ed.files(), &program, path.as_deref()).is_none() {
        return Err(agda_error(format!("Could not find {program}")));
    }
    if program == agda_program(ed) {
        // agda2-mode quits Agda, removes the information buffer and starts its mode
        // again; here the next command starts Agda again.
        ed.agda_quit();
        if let Some(info) = ed.agda_info_buffer() {
            let _ = ed.remove_buffer(info);
        }
        ed.set_message(format!(
            "Agda is {program}; the next command starts it again"
        ));
        return Ok(AfterPrompt::Done);
    }
    let setopt = format!(
        "(setopt edom-agda-program-name {})",
        edom_api::text::lisp_value(&Value::Str(program.clone()))
    );
    ed.kill_new(setopt.clone());
    Err(agda_error(format!(
        "Only the owner sets the program Agda is run with: put {setopt} (now in the kill \
         ring) in an init file, or set edom-agda-program-name with M-x \
         customize-set-variable, then agda2-restart"
    )))
}

// ----- installing --------------------------------------------------------------------

/// Turn this module's layers on in `buffer` if it is an Agda buffer.
fn attach(ed: &mut Ed, buffer: BufferId) {
    if ed.is_agda_buffer(buffer) {
        for layer in [AGDA_INSERT_LAYER, AGDA_EMACS_LAYER] {
            let _ = ed.set_layer_enabled_in(layer, buffer, true);
        }
    }
}

/// The commands, keys and hooks of this module. Run after the package's own `enable`
/// attached the Agda buffers already open.
pub(crate) fn install(ed: &mut Ed) -> Result<(), WireError> {
    use Effect::{External, Reversible};
    ed.define_layer(AGDA_INSERT_LAYER, crate::AGDA_PRECEDENCE);
    ed.define_layer(AGDA_EMACS_LAYER, crate::AGDA_PRECEDENCE);
    ed.define_command(
        Command::new(
            "eri-indent",
            Reversible,
            "Cycle the current line's indentation through the points the lines above it \
             give (eri.el): the columns where their words start, left of the words of the \
             lines below them, up to the first line that is not indented, and two columns \
             in from the line above. With a prefix argument, in reverse order.",
            here!(),
        )
        .keys(&[(AGDA_INSERT_LAYER, "TAB"), (AGDA_EMACS_LAYER, "TAB")])
        .run(|ed, inv| eri_indent(ed, inv.buffer, inv.prefix_arg.is_some())),
    );
    ed.define_command(
        Command::new(
            "eri-indent-reverse",
            Reversible,
            "Cycle the current line's indentation through its indentation points in reverse \
             order (see eri-indent).",
            here!(),
        )
        .keys(&[(AGDA_LAYER, "S-TAB")])
        .run(|ed, inv| eri_indent(ed, inv.buffer, true)),
    );
    ed.define_command(
        Command::new(
            "agda2-comment-dwim-rest-of-buffer",
            Reversible,
            "Comment out the lines from the current one to the end of the buffer with --, \
             or, when they are all comments already, take the comments off.",
            here!(),
        )
        .keys(&[(AGDA_LAYER, "C-c C-x M-;")])
        .run(|ed, inv| comment_rest_of_buffer(ed, inv.buffer)),
    );
    ed.define_command(
        Command::new(
            "agda2-set-program-version",
            External,
            "Switch to another version of Agda, agda-VERSION on PATH (the versions found \
             there are offered). Only the owner sets the program edom runs, so for another \
             program than the current one this says how; for the current one it stops Agda, \
             and the next command starts it again.",
            here!(),
        )
        .keys(&[(AGDA_LAYER, "C-c C-x C-s")])
        .run(|ed, _| {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let candidates = program_versions(&ed.files(), &path)
                .into_iter()
                .map(Candidate::new)
                .collect();
            ed.prompt(
                Prompt::call("Version: ", set_program_version)
                    .candidates(candidates)
                    .takes_input(true),
            )
        }),
    );
    ed.add_hook::<event::AutoMode>(|ed, buffer, _| attach(ed, buffer))?;
    ed.add_hook::<event::PostCommand>(drop_deleted_goals)?;
    for buffer in ed.buffers() {
        attach(ed, buffer);
    }
    Ok(())
}

/// The command `agda2-display-implicit-arguments` and `-irrelevant-arguments` run.
pub(crate) fn run_display_arguments(
    ed: &mut Ed,
    buffer: BufferId,
    kind: &str,
    prefix: Option<i64>,
) -> Result<(), WireError> {
    agda_go(ed, buffer, false, false, &display_arguments(kind, prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(text: &str, reverse: bool) -> Vec<usize> {
        let lines: Vec<&str> = text.split('\n').collect();
        let last = lines.len() - 1;
        indentation_points(|l| lines[l].to_owned(), last, reverse)
    }

    // spec: packages/agda#R75
    #[test]
    fn arguments_are_listed_as_agda2_list_quote_lists_them() {
        assert_eq!(list_quote(&[]), "[]");
        let args = ["-j8".to_owned(), "--include-path=../λ \"x\"".to_owned()];
        assert_eq!(
            list_quote(&args),
            r#"["-j8", "--include-path=../\x3bb\& \"x\""]"#
        );
    }

    // spec: packages/agda#R71
    #[test]
    fn the_indentation_points_are_eris() {
        // eri-indent's own example: the points under `...` are
        //   ^ ^ ^ ^    ^  ^ ^ ^   ^ * ^ ^ ^ ^
        // and the current indentation, 0, is not one of them.
        let text = "frob = loooooooooooooooooooooooooong identifier
foo = f a b
  where
    f (Foo x) y = let bar = x
                      baz = 3 + 5

...";
        assert_eq!(
            points(text, false),
            [2, 4, 6, 11, 14, 16, 18, 22, 24, 26, 28, 30, 32]
        );
        assert_eq!(
            points(text, true),
            [32, 30, 28, 26, 24, 22, 18, 16, 14, 11, 6, 4, 2]
        );
        // From an indentation of 11, the next point after it comes first, then the
        // rest from the start; in reverse, the one before it.
        let indented = text.replace("\n...", "\n           ...");
        assert_eq!(points(&indented, false)[..3], [14, 16, 18]);
        assert_eq!(points(&indented, false).last(), Some(&6));
        assert_eq!(points(&indented, true)[..2], [6, 4]);
        // The first line and a line after only blank lines have no points.
        assert!(points("x", false).is_empty());
        assert!(points("\n  \nx", false).is_empty());
        // Under a line that is not indented: its word starts, and two in.
        // (agda2-mode keeps a point given twice; only the first counts.)
        assert_eq!(points("f x = y\n", false), [2, 2, 4, 6]);
    }

    // spec: packages/agda#R72
    #[test]
    fn comments_go_in_at_the_least_indentation_and_come_out_when_all_are_comments() {
        let lines = |text: &str| text.split('\n').map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(
            toggle_comments(&lines("  f x = y\n\n    where\n-- old")),
            [
                (0, LineEdit::Comment(0)),
                (2, LineEdit::Comment(0)),
                (3, LineEdit::Comment(0))
            ]
        );
        assert_eq!(
            toggle_comments(&lines("  f\n    g")),
            [(0, LineEdit::Comment(2)), (1, LineEdit::Comment(2))]
        );
        assert_eq!(
            toggle_comments(&lines("  -- f\n\n  --- g\n--h")),
            [
                (0, LineEdit::Uncomment(2, 5)),
                (2, LineEdit::Uncomment(2, 6)),
                (3, LineEdit::Uncomment(0, 2))
            ]
        );
        assert!(toggle_comments(&lines("\n  \n")).is_empty());
    }

    // spec: packages/agda#R77
    #[test]
    fn a_prefix_argument_shows_or_hides_arguments() {
        assert_eq!(display_arguments("Implicit", None), "ToggleImplicitArgs");
        assert_eq!(
            display_arguments("Implicit", Some(1)),
            "ShowImplicitArgs True"
        );
        assert_eq!(
            display_arguments("Implicit", Some(3)),
            "ShowImplicitArgs True"
        );
        for universal in [4, 16, 64] {
            assert_eq!(
                display_arguments("Irrelevant", Some(universal)),
                "ShowIrrelevantArgs False"
            );
        }
        assert_eq!(
            display_arguments("Implicit", Some(0)),
            "ShowImplicitArgs False"
        );
        assert_eq!(
            display_arguments("Implicit", Some(-1)),
            "ShowImplicitArgs False"
        );
    }

    // spec: packages/agda#R76
    #[test]
    fn a_version_names_agda_dash_version() {
        assert_eq!(versioned_program("2.6.4"), "agda-2.6.4");
        assert_eq!(versioned_program("agda-2.6.4"), "agda-2.6.4");
        assert_eq!(versioned_program(""), "agda");
        assert_eq!(versioned_program("agda"), "agda");
        assert_eq!(versioned_program("fast"), "agda-fast");
    }
}

//! Agda's `--interaction-json` protocol: the commands edom sends (`IOTCM` lines, the same
//! command language the Emacs mode speaks), the replies split into lines and parsed into
//! [`Response`]s, and the texts of the information window made from them.
//!
//! Agda prints `JSON> ` when it waits for a command, then one JSON object per line for each
//! reply. The reader runs on a thread of the Agda process's own: it splits lines, parses
//! JSON with serde_json and builds the texts, so the editor's thread only applies them.

use std::path::PathBuf;

use serde_json::Value as Json;

/// The prompt Agda prints when it is ready for a command.
pub(crate) const PROMPT: &str = "JSON> ";

/// A Haskell string literal of `s`, as Agda's command parser reads it: quotes, backslashes
/// and control characters escaped, and non-ASCII characters as `\xNNNN\&`, as agda2-mode
/// writes them.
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

/// One command line: `IOTCM "file" <highlighting level> Direct (<command>)`.
pub(crate) fn iotcm(file: &str, highlight: bool, command: &str) -> String {
    let level = if highlight { "NonInteractive" } else { "None" };
    format!("IOTCM {} {level} Direct ({command})\n", quote(file))
}

/// What came out of Agda, split.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Line {
    /// It is ready for the next command.
    Prompt,
    Json(String),
    /// A line over the limit was dropped, up to its next line break (spec R41).
    TooLong,
}

/// The longest line of Agda's output kept, in bytes (spec R41).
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
                out.push(Line::Json(line.to_owned()));
            }
        }
        out
    }
}

/// One stretch of highlighting: characters `start..end` of the file (from 0), its aspects
/// and where what it names is defined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Highlight {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) atoms: Vec<String>,
    pub(crate) site: Option<(PathBuf, usize)>,
}

/// What a give did to the goal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Given {
    /// Keep the goal's text, in parentheses if `true`.
    Keep(bool),
    /// Replace it by this.
    Text(String),
}

/// One reply of Agda's.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Response {
    Ready,
    Highlighting {
        items: Vec<Highlight>,
    },
    ClearHighlighting,
    Status {
        checked: bool,
        implicit: bool,
        irrelevant: bool,
    },
    RunningInfo(String),
    ClearRunningInfo,
    /// Something for the information window.
    Info {
        title: String,
        text: String,
        error: bool,
    },
    InteractionPoints(Vec<u64>),
    Give {
        goal: u64,
        given: Given,
    },
    MakeCase {
        goal: u64,
        extended_lambda: bool,
        clauses: Vec<String>,
    },
    SolveAll(Vec<(u64, String)>),
    JumpToError {
        file: PathBuf,
        position: usize,
    },
    DoneAborting,
    DoneExiting,
    /// A line that is not JSON, or a reply this front end does not know.
    Other(String),
}

fn s<'a>(v: &'a Json, key: &str) -> &'a str {
    v.get(key).and_then(Json::as_str).unwrap_or("")
}

fn goal_id(v: &Json) -> u64 {
    match v.get("interactionPoint") {
        Some(Json::Number(n)) => n.as_u64().unwrap_or(0),
        Some(ip) => ip.get("id").and_then(Json::as_u64).unwrap_or(0),
        None => 0,
    }
}

fn items<'a>(v: &'a Json, key: &str) -> &'a [Json] {
    v.get(key)
        .and_then(Json::as_array)
        .map_or(&[][..], Vec::as_slice)
}

/// Parse one line Agda printed.
pub(crate) fn parse(line: &str) -> Response {
    let Ok(v) = serde_json::from_str::<Json>(line) else {
        return Response::Other(line.to_owned());
    };
    match s(&v, "kind") {
        "HighlightingInfo" => {
            let info = v.get("info").unwrap_or(&Json::Null);
            let items = items(info, "payload")
                .iter()
                .filter_map(|item| {
                    let range = item.get("range")?.as_array()?;
                    let from = range.first()?.as_u64()? as usize;
                    let to = range.get(1)?.as_u64()? as usize;
                    let atoms = items(item, "atoms")
                        .iter()
                        .filter_map(|a| a.as_str().map(str::to_owned))
                        .collect();
                    let site = item.get("definitionSite").and_then(|site| {
                        let file = site.get("filepath")?.as_str()?;
                        let position = site.get("position")?.as_u64()? as usize;
                        Some((PathBuf::from(file), position))
                    });
                    Some(Highlight {
                        start: from.saturating_sub(1),
                        end: to.saturating_sub(1),
                        atoms,
                        site,
                    })
                })
                .collect();
            Response::Highlighting { items }
        }
        "ClearHighlighting" => Response::ClearHighlighting,
        "Status" => {
            let status = v.get("status").unwrap_or(&Json::Null);
            let flag = |k: &str| status.get(k).and_then(Json::as_bool).unwrap_or(false);
            Response::Status {
                checked: flag("checked"),
                implicit: flag("showImplicitArguments"),
                irrelevant: flag("showIrrelevantArguments"),
            }
        }
        "RunningInfo" => Response::RunningInfo(s(&v, "message").to_owned()),
        "ClearRunningInfo" => Response::ClearRunningInfo,
        "DisplayInfo" => {
            let info = v.get("info").unwrap_or(&Json::Null);
            let (title, text) = display_info(info);
            Response::Info {
                error: s(info, "kind") == "Error",
                title,
                text,
            }
        }
        "InteractionPoints" => Response::InteractionPoints(
            items(&v, "interactionPoints")
                .iter()
                .filter_map(|ip| ip.get("id").and_then(Json::as_u64).or_else(|| ip.as_u64()))
                .collect(),
        ),
        "GiveAction" => {
            let result = v.get("giveResult").unwrap_or(&Json::Null);
            let given = match result.get("str").and_then(Json::as_str) {
                Some(text) => Given::Text(text.to_owned()),
                None => Given::Keep(result.get("paren").and_then(Json::as_bool) == Some(true)),
            };
            Response::Give {
                goal: goal_id(&v),
                given,
            }
        }
        "MakeCase" => Response::MakeCase {
            goal: goal_id(&v),
            extended_lambda: s(&v, "variant") == "ExtendedLambda",
            clauses: items(&v, "clauses")
                .iter()
                .filter_map(|c| c.as_str().map(str::to_owned))
                .collect(),
        },
        "SolveAll" => Response::SolveAll(
            items(&v, "solutions")
                .iter()
                .map(|sol| (goal_id(sol), s(sol, "expression").to_owned()))
                .collect(),
        ),
        "JumpToError" => Response::JumpToError {
            file: PathBuf::from(s(&v, "filepath")),
            position: v.get("position").and_then(Json::as_u64).unwrap_or(1) as usize,
        },
        "DoneAborting" => Response::DoneAborting,
        "DoneExiting" => Response::DoneExiting,
        _ => Response::Other(line.to_owned()),
    }
}

// ----- the texts of the information window ----------------------------------------------------

const RULE: usize = 60;

/// `———— name ————…` across the window, as the information window separates sections.
fn rule(name: &str) -> String {
    let head = format!("———— {name} ");
    let n = RULE.saturating_sub(head.chars().count());
    format!("{head}{}", "—".repeat(n))
}

/// Where a range of Agda's starts, as `file:line.col-col`.
fn place(range: &Json) -> String {
    let Some(first) = range.as_array().and_then(|r| r.first()) else {
        return String::new();
    };
    let start = first.get("start").unwrap_or(&Json::Null);
    let end = first.get("end").unwrap_or(&Json::Null);
    let n = |v: &Json, k: &str| v.get(k).and_then(Json::as_u64).unwrap_or(0);
    let file = s(first, "source");
    let file = if file.is_empty() {
        String::new()
    } else {
        format!("{file}:")
    };
    if n(start, "line") == n(end, "line") {
        format!(
            "{file}{}.{}-{}",
            n(start, "line"),
            n(start, "col"),
            n(end, "col")
        )
    } else {
        format!(
            "{file}{}.{}-{}.{}",
            n(start, "line"),
            n(start, "col"),
            n(end, "line"),
            n(end, "col")
        )
    }
}

/// The name of a goal or meta in an output form: `?3` for an interaction point, `_10` for a
/// meta, or the text of whatever else names it.
fn meta_name(obj: &Json) -> String {
    match obj {
        Json::Number(n) => format!("?{n}"),
        Json::String(s) => s.clone(),
        Json::Object(_) => match obj.get("id").and_then(Json::as_u64) {
            Some(id) => format!("?{id}"),
            None => s(obj, "name").to_owned(),
        },
        Json::Array(items) => items.iter().map(meta_name).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    }
}

/// One output form (a goal or a constraint) as a line.
fn output_form(form: &Json) -> String {
    let name = form.get("constraintObj").map(meta_name).unwrap_or_default();
    let ty = s(form, "type");
    match s(form, "kind") {
        "OfType" => format!("{name} : {ty}"),
        "JustType" => format!("Type {name}"),
        "JustSort" => format!("Sort {name}"),
        "Assign" => format!("{name} := {}", s(form, "value")),
        "TypedAssign" => format!("{name} := {} :? {ty}", s(form, "value")),
        "CmpInType" => format!(
            "{} {} {} : {ty}",
            s(form, "constraintObj1"),
            s(form, "comparison"),
            s(form, "constraintObj2")
        ),
        "CmpTypes" | "CmpLevels" | "CmpTeles" | "CmpSorts" | "CmpElim" => format!(
            "{} {} {}",
            form.get("constraintObjs")
                .and_then(|o| o.get(0))
                .map(|o| o.as_str().map_or_else(|| o.to_string(), str::to_owned))
                .unwrap_or_default(),
            s(form, "comparison"),
            form.get("constraintObjs")
                .and_then(|o| o.get(1))
                .map(|o| o.as_str().map_or_else(|| o.to_string(), str::to_owned))
                .unwrap_or_default(),
        ),
        _ if !ty.is_empty() => format!("{name} : {ty}"),
        kind => format!("{name} {kind}"),
    }
}

fn messages(list: &[Json]) -> Vec<String> {
    list.iter()
        .map(|m| match m {
            Json::String(s) => s.clone(),
            m => s(m, "message").to_owned(),
        })
        .collect()
}

/// A context entry as a line: `x : A`, marked when it is not in scope.
fn entry(e: &Json) -> String {
    let name = s(e, "reifiedName");
    let name = if name.is_empty() {
        s(e, "originalName")
    } else {
        name
    };
    let scope = if e.get("inScope").and_then(Json::as_bool) == Some(false) {
        "  (not in scope)"
    } else {
        ""
    };
    format!("{name} : {}{scope}", s(e, "binding"))
}

fn names(list: &[Json]) -> String {
    list.iter()
        .map(|n| match n {
            Json::String(s) => s.clone(),
            n => n.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The title and text of a `DisplayInfo`.
pub(crate) fn display_info(info: &Json) -> (String, String) {
    let text = |k: &str| s(info, k).to_owned();
    match s(info, "kind") {
        "AllGoalsWarnings" => {
            let mut sections: Vec<String> = Vec::new();
            let mut what: Vec<&str> = Vec::new();
            let visible: Vec<String> = items(info, "visibleGoals")
                .iter()
                .map(output_form)
                .collect();
            let invisible: Vec<String> = items(info, "invisibleGoals")
                .iter()
                .map(|g| {
                    let at = g
                        .get("constraintObj")
                        .and_then(|o| o.get("range"))
                        .map(place)
                        .unwrap_or_default();
                    if at.is_empty() {
                        output_form(g)
                    } else {
                        format!("{}  [ at {at} ]", output_form(g))
                    }
                })
                .collect();
            if !visible.is_empty() || !invisible.is_empty() {
                what.push("Goals");
                let mut goals = visible;
                goals.extend(invisible);
                sections.push(goals.join("\n"));
            }
            let errors = messages(items(info, "errors"));
            if !errors.is_empty() {
                what.push("Errors");
                let name = if errors.len() == 1 { "Error" } else { "Errors" };
                sections.push(format!("{}\n{}", rule(name), errors.join("\n\n")));
            }
            let warnings = messages(items(info, "warnings"));
            if !warnings.is_empty() {
                what.push("Warnings");
                let name = if warnings.len() == 1 {
                    "Warning"
                } else {
                    "Warnings"
                };
                sections.push(format!("{}\n{}", rule(name), warnings.join("\n\n")));
            }
            let title = if what.is_empty() {
                "*All Done*".to_owned()
            } else {
                format!("*All {}*", what.join(", "))
            };
            (title, sections.join("\n"))
        }
        "Error" => {
            let error = info.get("error").unwrap_or(&Json::Null);
            let mut out = s(error, "message").to_owned();
            let warnings = messages(items(info, "warnings"));
            if !warnings.is_empty() {
                out.push_str(&format!(
                    "\n{}\n{}",
                    rule("Warnings"),
                    warnings.join("\n\n")
                ));
            }
            ("*Error*".to_owned(), out)
        }
        "GoalSpecific" => {
            let goal = info.get("goalInfo").unwrap_or(&Json::Null);
            let g = |k: &str| s(goal, k).to_owned();
            match s(goal, "kind") {
                "GoalType" => {
                    let mut out = format!("Goal: {}", g("type"));
                    let aux = goal.get("typeAux").unwrap_or(&Json::Null);
                    match s(aux, "kind") {
                        "GoalAndHave" => out.push_str(&format!("\nHave: {}", s(aux, "expr"))),
                        "GoalAndElaboration" => {
                            out.push_str(&format!("\nElaborates to: {}", s(aux, "term")));
                        }
                        _ => {}
                    }
                    let boundary = names(items(goal, "boundary"));
                    if !boundary.is_empty() {
                        out.push_str(&format!("\n{}\n{boundary}", rule("Boundary")));
                    }
                    out.push('\n');
                    out.push_str(&rule("Context"));
                    // Innermost first, as the information window lists them.
                    for e in items(goal, "entries").iter().rev() {
                        out.push('\n');
                        out.push_str(&entry(e));
                    }
                    let forms: Vec<String> =
                        items(goal, "outputForms").iter().map(output_form).collect();
                    if !forms.is_empty() {
                        out.push_str(&format!("\n{}\n{}", rule("Constraints"), forms.join("\n")));
                    }
                    ("*Goal type etc.*".to_owned(), out)
                }
                "CurrentGoal" => ("*Current Goal*".to_owned(), g("type")),
                "InferredType" => ("*Inferred Type*".to_owned(), g("expr")),
                "NormalForm" => ("*Normal Form*".to_owned(), g("expr")),
                "HelperFunction" => ("*Helper function*".to_owned(), g("signature")),
                other => (format!("*{other}*"), goal.to_string()),
            }
        }
        "Context" => (
            "*Context*".to_owned(),
            items(info, "context")
                .iter()
                .map(entry)
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        "InferredType" => ("*Inferred Type*".to_owned(), text("expr")),
        "NormalForm" => ("*Normal Form*".to_owned(), text("expr")),
        "Constraints" => (
            "*Constraints*".to_owned(),
            items(info, "constraints")
                .iter()
                .map(output_form)
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        "IntroNotFound" => (
            "*Intro*".to_owned(),
            "No introduction forms found.".to_owned(),
        ),
        "IntroConstructorUnknown" => (
            "*Intro*".to_owned(),
            format!(
                "Don't know which constructor to introduce of {}",
                items(info, "constructors")
                    .iter()
                    .filter_map(Json::as_str)
                    .collect::<Vec<_>>()
                    .join(" or ")
            ),
        ),
        "Auto" => ("*Auto*".to_owned(), text("info")),
        "ModuleContents" => {
            let mut out = String::from("Modules");
            for name in items(info, "names") {
                out.push_str(&format!("\n  {}", name.as_str().unwrap_or("")));
            }
            out.push_str("\nNames");
            for c in items(info, "contents") {
                out.push_str(&format!("\n  {} : {}", s(c, "name"), s(c, "term")));
            }
            ("*Module contents*".to_owned(), out)
        }
        "SearchAbout" => {
            let mut out = format!("Definitions about {}", text("search"));
            for c in items(info, "results") {
                out.push_str(&format!("\n  {} : {}", s(c, "name"), s(c, "term")));
            }
            ("*Search About*".to_owned(), out)
        }
        "WhyInScope" => ("*Scope Info*".to_owned(), text("message")),
        "Version" => (
            "*Agda Version*".to_owned(),
            format!("Agda version {}", text("version")),
        ),
        "Time" => ("*Time*".to_owned(), text("time")),
        "CompilationOk" => (
            "*Compilation result*".to_owned(),
            "The module was successfully compiled.".to_owned(),
        ),
        other => (format!("*{other}*"), info.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: packages/agda#R6
    #[test]
    fn strings_are_quoted_as_agda2_mode_quotes_them() {
        assert_eq!(quote("a\"b\\c\nd"), r#""a\"b\\c\nd""#);
        assert_eq!(quote("x → ℕ"), r#""x \x2192\& \x2115\&""#);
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
            "IOTCM \"/t/A.agda\" NonInteractive Direct (Cmd_load \"/t/A.agda\" [])\n"
        );
    }

    // spec: packages/agda#R8
    #[test]
    fn prompts_and_lines_are_split_wherever_the_output_is_cut() {
        let mut lines = Lines::default();
        assert_eq!(lines.push("JSO"), vec![]);
        assert_eq!(
            lines.push("N> {\"a\":1}\n{\"b\""),
            vec![Line::Prompt, Line::Json("{\"a\":1}".to_owned())]
        );
        assert_eq!(
            lines.push(":2}\nJSON> "),
            vec![Line::Json("{\"b\":2}".to_owned()), Line::Prompt]
        );
        assert_eq!(lines.push(""), vec![]);
    }

    // spec: packages/agda#R41
    #[test]
    fn a_line_over_the_limit_is_dropped_up_to_its_break() {
        let mut lines = Lines::with_limit(8);
        assert_eq!(lines.push("JSON> 0123"), vec![Line::Prompt]);
        // Past the limit with no break: dropped now, and what follows up to the break.
        assert_eq!(lines.push("456789"), vec![Line::TooLong]);
        assert_eq!(lines.push("still the same line"), vec![]);
        assert_eq!(
            lines.push(" end\n{\"a\":1}\nJSON> "),
            vec![Line::Json("{\"a\":1}".to_owned()), Line::Prompt]
        );
        // A long line that comes whole, break and all, is dropped too.
        assert_eq!(
            lines.push("0123456789abc\n{}\n"),
            vec![Line::TooLong, Line::Json("{}".to_owned())]
        );
        assert_eq!(Lines::default().limit, MAX_LINE);
        assert_eq!(MAX_LINE, 256 * 1024 * 1024);
    }

    // spec: packages/agda#R8, packages/agda#R41
    #[test]
    fn replies_are_parsed() {
        let hl = r#"{"direct":true,"info":{"payload":[{"atoms":["function","operator"],"definitionSite":{"filepath":"/t/A.agda","position":66},"note":"","range":[66,69],"tokenBased":"NotOnlyTokenBased"}],"remove":false},"kind":"HighlightingInfo"}"#;
        assert_eq!(
            parse(hl),
            Response::Highlighting {
                items: vec![Highlight {
                    start: 65,
                    end: 68,
                    atoms: vec!["function".into(), "operator".into()],
                    site: Some((PathBuf::from("/t/A.agda"), 66)),
                }]
            }
        );
        let give = r#"{"giveResult":{"str":"suc ?"},"interactionPoint":{"id":2,"range":[]},"kind":"GiveAction"}"#;
        assert_eq!(
            parse(give),
            Response::Give {
                goal: 2,
                given: Given::Text("suc ?".into())
            }
        );
        let keep = r#"{"giveResult":{"paren":false},"interactionPoint":{"id":1,"range":[]},"kind":"GiveAction"}"#;
        assert_eq!(
            parse(keep),
            Response::Give {
                goal: 1,
                given: Given::Keep(false)
            }
        );
        let case = r#"{"clauses":["zero + n = ?","suc m + n = ?"],"interactionPoint":{"id":0,"range":[]},"kind":"MakeCase","variant":"Function"}"#;
        assert_eq!(
            parse(case),
            Response::MakeCase {
                goal: 0,
                extended_lambda: false,
                clauses: vec!["zero + n = ?".into(), "suc m + n = ?".into()]
            }
        );
        assert_eq!(
            parse(
                r#"{"interactionPoints":[{"id":0,"range":[]},{"id":3,"range":[]}],"kind":"InteractionPoints"}"#
            ),
            Response::InteractionPoints(vec![0, 3])
        );
        assert!(matches!(parse("not json"), Response::Other(_)));
    }

    // spec: packages/agda#R18
    #[test]
    fn the_information_texts_follow_the_emacs_mode() {
        let goals: Json = serde_json::from_str(r#"{"errors":[],"invisibleGoals":[{"constraintObj":{"name":"_10","range":[{"end":{"col":8,"line":14,"pos":139},"start":{"col":7,"line":14,"pos":138}}]},"kind":"OfType","type":"ℕ"}],"kind":"AllGoalsWarnings","visibleGoals":[{"constraintObj":{"id":0,"range":[]},"kind":"OfType","type":"ℕ"},{"constraintObj":{"id":1,"range":[]},"kind":"OfType","type":"A"}],"warnings":[]}"#).unwrap();
        let (title, text) = display_info(&goals);
        assert_eq!(title, "*All Goals*");
        assert_eq!(text, "?0 : ℕ\n?1 : A\n_10 : ℕ  [ at 14.7-8 ]");

        let context: Json = serde_json::from_str(r#"{"goalInfo":{"boundary":[],"entries":[{"binding":"ℕ","inScope":true,"originalName":"m","reifiedName":"m"},{"binding":"ℕ","inScope":true,"originalName":"n","reifiedName":"n"}],"kind":"GoalType","outputForms":[],"rewrite":"Simplified","type":"ℕ","typeAux":{"expr":"ℕ","kind":"GoalAndHave"}},"interactionPoint":{"id":0,"range":[]},"kind":"GoalSpecific"}"#).unwrap();
        let (title, text) = display_info(&context);
        assert_eq!(title, "*Goal type etc.*");
        assert_eq!(
            text,
            format!("Goal: ℕ\nHave: ℕ\n{}\nn : ℕ\nm : ℕ", rule("Context"))
        );

        let done: Json =
            serde_json::from_str(r#"{"errors":[],"invisibleGoals":[],"kind":"AllGoalsWarnings","visibleGoals":[],"warnings":[]}"#)
                .unwrap();
        assert_eq!(display_info(&done).0, "*All Done*");
        let error: Json = serde_json::from_str(
            r#"{"error":{"message":"A.agda:1.1-5: error: [NotInScope]"},"kind":"Error","warnings":[]}"#,
        )
        .unwrap();
        assert_eq!(
            display_info(&error),
            (
                "*Error*".to_owned(),
                "A.agda:1.1-5: error: [NotInScope]".to_owned()
            )
        );
    }
}

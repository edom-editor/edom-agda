//! Finding the holes of an Agda file in its text, as the Emacs mode does after each load:
//! `{! ... !}` and a `?` standing alone, in code (not in comments, strings, or the prose of a
//! literate file), in the order they appear. Agda numbers them in that order, so the `n`th
//! hole is the `n`th interaction point of its reply.

/// What kind of file the text is, which decides where its code is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileKind {
    Plain,
    /// `.lagda`, `.lagda.tex`: code between `\begin{code}` and `\end{code}`.
    Latex,
    /// `.lagda.md`, `.lagda.typ`: code between lines starting with three backquotes.
    Fenced,
    /// `.lagda.org`: code between `#+begin_src agda2` and `#+end_src`.
    Org,
    /// `.lagda.forester`: code in `\agda{...}`.
    Forester,
}

impl FileKind {
    pub(crate) fn of(name: &str) -> FileKind {
        let name = name.to_ascii_lowercase();
        if name.ends_with(".lagda.md") || name.ends_with(".lagda.typ") {
            FileKind::Fenced
        } else if name.ends_with(".lagda.org") {
            FileKind::Org
        } else if name.ends_with(".lagda.forester") || name.ends_with(".lagda.tree") {
            FileKind::Forester
        } else if name.ends_with(".lagda") || name.ends_with(".lagda.tex") {
            FileKind::Latex
        } else {
            FileKind::Plain
        }
    }
}

/// A hole: characters `start..end` of the text. `question` for a `?`, which the front end
/// turns into `{!!}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hole {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) question: bool,
}

/// Characters next to which `?` and `--` stand alone.
fn delimits(c: Option<char>) -> bool {
    c.is_none_or(|c| c.is_whitespace() || ".{}();".contains(c))
}

fn starts_with_at(text: &[char], at: usize, word: &str) -> bool {
    (at..)
        .zip(word.chars())
        .all(|(i, w)| text.get(i).map(char::to_ascii_lowercase) == Some(w))
}

fn line_start(text: &[char], at: usize) -> bool {
    // Only blanks between the start of the line and `at`.
    let mut i = at;
    while i > 0 {
        match text[i - 1] {
            '\n' => return true,
            ' ' | '\t' => i -= 1,
            _ => return false,
        }
    }
    true
}

/// The holes of `text`, in order.
pub(crate) fn holes(text: &str, kind: FileKind) -> Vec<Hole> {
    let t: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let n = t.len();
    // Where the code starts: the first code block of a literate file.
    let open = |i: usize| -> Option<usize> {
        let mut j = i;
        while j < n {
            if line_start(&t, j) {
                let marker = match kind {
                    FileKind::Plain => return Some(j),
                    FileKind::Latex => "\\begin{code}",
                    FileKind::Fenced => "```",
                    FileKind::Org => "#+begin_src agda2",
                    FileKind::Forester => "\\agda{",
                };
                if starts_with_at(&t, j, marker) {
                    // The block's code starts on the next line (or after `\agda{`).
                    let mut k = j + marker.chars().count();
                    if kind != FileKind::Forester {
                        while k < n && t[k] != '\n' {
                            k += 1;
                        }
                    }
                    return Some(k);
                }
            }
            j += 1;
        }
        None
    };
    let closes = |i: usize, brackets: usize| -> Option<usize> {
        let marker = match kind {
            FileKind::Plain => return None,
            FileKind::Latex => "\\end{code}",
            FileKind::Fenced => "```",
            FileKind::Org => "#+end_src",
            FileKind::Forester => {
                return (t[i] == '}' && brackets == 0).then_some(1);
            }
        };
        (line_start(&t, i) && starts_with_at(&t, i, marker)).then(|| marker.chars().count())
    };
    let Some(first) = open(0) else {
        return out;
    };
    let mut i = first;
    // Open holes (where each starts) and `{` brackets, innermost last.
    let mut holes_open: Vec<usize> = Vec::new();
    let mut brackets = 0usize;
    while i < n {
        if let Some(len) = closes(i, brackets) {
            holes_open.clear();
            match open(i + len) {
                Some(next) => {
                    i = next;
                    continue;
                }
                None => break,
            }
        }
        let c = t[i];
        let next = t.get(i + 1).copied();
        let before = if i == 0 { None } else { Some(t[i - 1]) };
        match c {
            '"' if holes_open.is_empty() => {
                i += 1;
                while i < n && t[i] != '"' && t[i] != '\n' {
                    if t[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            '-' if next == Some('-') && delimits(before) && holes_open.is_empty() => {
                // A line comment, unless the dashes are part of an operator (`--->`).
                let mut j = i;
                while j < n && t[j] == '-' {
                    j += 1;
                }
                let after = t.get(j).copied();
                if after.is_none_or(|c| {
                    c.is_alphanumeric() || c.is_whitespace() || "{}();.\"_".contains(c)
                }) {
                    while i < n && t[i] != '\n' {
                        i += 1;
                    }
                } else {
                    i = j;
                }
            }
            '{' if next == Some('-') => {
                // A block comment, nested.
                let mut depth = 1;
                i += 2;
                while i < n && depth > 0 {
                    if t[i] == '{' && t.get(i + 1) == Some(&'-') {
                        depth += 1;
                        i += 2;
                    } else if t[i] == '-' && t.get(i + 1) == Some(&'}') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            '{' if next == Some('!') => {
                holes_open.push(i);
                i += 2;
            }
            '!' if next == Some('}') && !holes_open.is_empty() => {
                let start = holes_open.pop().expect("not empty");
                i += 2;
                if holes_open.is_empty() {
                    out.push(Hole {
                        start,
                        end: i,
                        question: false,
                    });
                }
            }
            '?' if holes_open.is_empty() && delimits(before) && delimits(next) => {
                out.push(Hole {
                    start: i,
                    end: i + 1,
                    question: true,
                });
                i += 1;
            }
            '{' => {
                brackets += 1;
                i += 1;
            }
            '}' => {
                brackets = brackets.saturating_sub(1);
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, kind: FileKind) -> Vec<&str> {
        holes(text, kind)
            .iter()
            .map(|h| {
                let start = text.char_indices().nth(h.start).unwrap().0;
                let end = text
                    .char_indices()
                    .nth(h.end)
                    .map_or(text.len(), |(b, _)| b);
                &text[start..end]
            })
            .collect()
    }

    // spec: packages/agda#R11
    #[test]
    fn holes_outside_comments_and_strings_in_order() {
        let text = "f : ℕ → ℕ\nf x = {! x !}\n-- ? not this\n{- {! nor this !} -}\n\
                    g = ? ; h = \"?\"\nk = a?b ?\nm = {! {! inner !} ? !}\n";
        assert_eq!(
            found(text, FileKind::Plain),
            ["{! x !}", "?", "?", "{! {! inner !} ? !}"]
        );
        let kinds: Vec<bool> = holes(text, FileKind::Plain)
            .iter()
            .map(|h| h.question)
            .collect();
        assert_eq!(kinds, [false, true, true, false]);
    }

    // spec: packages/agda#R11
    #[test]
    fn literate_files_have_holes_in_their_code_only() {
        let md = "# Notes ?\n\n```agda\nf = ?\n```\n\nprose {! !}\n\n```\ng = {! !}\n```\n";
        assert_eq!(found(md, FileKind::Fenced), ["?", "{! !}"]);
        let tex = "\\begin{document} ?\n\\begin{code}\nf = ?\n\\end{code}\n? text\n";
        assert_eq!(found(tex, FileKind::Latex), ["?"]);
        assert_eq!(FileKind::of("A.lagda.md"), FileKind::Fenced);
        assert_eq!(FileKind::of("A.lagda"), FileKind::Latex);
        assert_eq!(FileKind::of("A.agda"), FileKind::Plain);
    }
}

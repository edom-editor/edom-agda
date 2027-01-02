//! Where the variables of terms and types are bound: the patterns of clauses, `λ`, `∀`,
//! `let`, `(x : T)`, `⊕[ x ∶ T ]` and `x ← e` (spec R98). Read off the tokens, with no
//! grammar: what is taken for a binder holds from where it is written to the end of the
//! clause or signature it is in, or of the bracket a `λ` is in.

use crate::scan::{is_name, Token};

/// A variable, and the characters its binder is in scope in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Local {
    pub(crate) name: String,
    pub(crate) start: usize,
    /// Its line from 0, and its column in UTF-16 units.
    pub(crate) line: u32,
    pub(crate) col16: u32,
    pub(crate) until: usize,
}

/// Words that begin a block of lines: the first of them is no continuation of the line above.
const OPENERS: &[&str] = &[
    "where",
    "let",
    "of",
    "do",
    "field",
    "private",
    "variable",
    "postulate",
    "mutual",
    "abstract",
    "instance",
    "opaque",
    "constructor",
    "primitive",
    "macro",
];

/// Whether `token` can be a variable: a name with a letter in it (`∷` and `,` are none).
fn variable(token: &Token) -> bool {
    !token.punct
        && is_name(&token.text)
        && token.text != "_"
        && !token.text.contains('.')
        && token.text.chars().any(char::is_alphabetic)
}

fn opens(token: &Token) -> bool {
    token.punct && matches!(token.text.as_str(), "(" | "{")
}

fn closes(token: &Token) -> bool {
    token.punct && matches!(token.text.as_str(), ")" | "}")
}

fn is(token: &Token, words: &[&str]) -> bool {
    words.contains(&token.text.as_str())
}

/// The index of the first of `words` from `at` up to `end` outside of any bracket opened
/// after `at`; `None` too where the bracket around `at` closes before it.
fn ahead(tokens: &[Token], at: usize, end: usize, words: &[&str]) -> Option<usize> {
    let mut depth = 0i32;
    for (i, token) in tokens.iter().enumerate().take(end).skip(at) {
        if depth == 0 && is(token, words) {
            return Some(i);
        }
        if opens(token) {
            depth += 1;
        } else if closes(token) {
            depth -= 1;
            if depth < 0 {
                return None;
            }
        }
    }
    None
}

/// The first and last token (one past) of each clause, signature or other statement: a line
/// and those to the right of it, blocks in it included. Each statement of a block is one too.
fn statements(tokens: &[Token]) -> Vec<(usize, usize)> {
    let lines: Vec<usize> = (0..tokens.len())
        .filter(|i| *i == 0 || tokens[*i - 1].line != tokens[*i].line)
        .collect();
    let mut out = Vec::new();
    // The statements still open: their columns, and the column their block's lines have.
    let mut open: Vec<(u32, usize)> = Vec::new();
    // The column of the block that the line above opened, known at its first line.
    for &at in &lines {
        let col = tokens[at].col;
        let mut sibling = false;
        while let Some((c, start)) = open.last().copied() {
            if c < col {
                break;
            }
            sibling |= c == col;
            open.pop();
            out.push((start, at));
        }
        let first = at == 0 || open.is_empty() || sibling || is(&tokens[at - 1], OPENERS);
        if first {
            open.push((col, at));
        }
    }
    out.extend(open.into_iter().map(|(_, start)| (start, tokens.len())));
    out.sort_unstable();
    out
}

/// The variables bound in the text lexed into `tokens`, `chars` its characters.
pub(crate) fn locals(chars: &[char], tokens: &[Token]) -> Vec<Local> {
    let mut out = Vec::new();
    let text_end = chars.len();
    for (from, to) in statements(tokens) {
        let until = tokens.get(to).map_or(text_end, |t| t.start);
        let mut bind = |i: usize, until: usize| {
            let token = &tokens[i];
            if variable(token) {
                let line_start = token.start - token.col as usize;
                let col16 = chars[line_start..token.start]
                    .iter()
                    .map(|c| c.len_utf16())
                    .sum::<usize>();
                out.push(Local {
                    name: token.text.clone(),
                    start: token.start,
                    line: token.line,
                    col16: u32::try_from(col16).unwrap_or(u32::MAX),
                    until,
                });
            }
        };
        // A clause: the patterns before its `=`, but for the function and for the
        // constructors that are applied in them.
        if let Some(eq) = ahead(tokens, from, to, &["=", ":", "with", "rewrite", "←"]) {
            let arrow = tokens[eq].text == "←";
            if tokens[eq].text != ":" {
                let head = usize::from(!arrow && variable(&tokens[from]));
                patterns(tokens, from + head, eq, &mut |i| bind(i, until));
            }
        }
        let mut i = from;
        while i < to {
            let token = &tokens[i];
            if is(token, &["λ", "\\"]) {
                // To the end of the bracket it is in.
                let mut depth = 0i32;
                let close = (i..to).find(|j| {
                    depth += i32::from(opens(&tokens[*j])) - i32::from(closes(&tokens[*j]));
                    depth < 0
                });
                let until = close.map_or(until, |j| tokens[j].start);
                if let Some(arrow) = ahead(tokens, i + 1, to, &["→", "->"]) {
                    telescope(tokens, i + 1, arrow, &mut |i| bind(i, until));
                }
            } else if is(token, &["∀", "forall"]) {
                if let Some(arrow) = ahead(tokens, i + 1, to, &["→", "->"]) {
                    telescope(tokens, i + 1, arrow, &mut |i| bind(i, until));
                }
            } else if token.text == "let" {
                for line in let_lines(tokens, i + 1, to) {
                    if let Some(eq) = ahead(tokens, line, to, &["=", ":", "in"]) {
                        if tokens[eq].text == "=" {
                            patterns(tokens, line, eq, &mut |i| bind(i, until));
                        }
                    }
                }
            } else if opens(token) {
                // `(x y : T)`, `{x : T}`.
                let names = (i + 1..to).take_while(|j| variable(&tokens[*j])).count();
                if names > 0 && tokens.get(i + 1 + names).is_some_and(|t| t.text == ":") {
                    (i + 1..i + 1 + names).for_each(|j| bind(j, until));
                }
            } else if token.text == "∶"
                || (token.text == "∈" && i >= 2 && tokens[i - 2].text.ends_with('['))
            {
                // `⊕[ x ∶ T ]`, `Σ[ x ∈ T ]`.
                if i > from {
                    bind(i - 1, until);
                }
            }
            i += 1;
        }
    }
    out.sort_by_key(|l| (l.start, l.until));
    // A block's statement is in that of the block too: the nearest end is the right one.
    out.dedup_by_key(|l| l.start);
    out
}

/// Where the definitions of a `let` start, whose first is at `from`: the lines under it up to
/// its `in`.
fn let_lines(tokens: &[Token], from: usize, to: usize) -> Vec<usize> {
    let Some(col) = tokens.get(from).map(|t| t.col) else {
        return Vec::new();
    };
    let mut lets = 0;
    let mut out = Vec::new();
    for i in from..to {
        let starts = i == from || tokens[i - 1].line != tokens[i].line;
        if starts && tokens[i].col < col {
            break;
        }
        match tokens[i].text.as_str() {
            "let" => lets += 1,
            "in" if lets == 0 => break,
            "in" => lets -= 1,
            _ if starts && tokens[i].col == col => out.push(i),
            _ => {}
        }
    }
    out
}

/// The variables of the patterns from `from` to `to`: not a name right after a bracket with
/// more behind it, which is a constructor (`(cons x xs)`).
fn patterns(tokens: &[Token], from: usize, to: usize, bind: &mut dyn FnMut(usize)) {
    for i in from..to {
        let applied = i > from
            && opens(&tokens[i - 1])
            && tokens[i + 1..to]
                .first()
                .is_some_and(|t| variable(t) || opens(t) || t.text == "_");
        if !applied {
            bind(i);
        }
    }
}

/// The variables of `x {y} (z : T)` from `from` to `to`, without what their types name.
fn telescope(tokens: &[Token], from: usize, to: usize, bind: &mut dyn FnMut(usize)) {
    // How deep in brackets, and the depth of the bracket whose type is being passed over.
    let (mut depth, mut in_type) = (0i32, None);
    for (i, token) in tokens.iter().enumerate().take(to).skip(from) {
        if opens(token) {
            depth += 1;
        } else if closes(token) {
            if in_type == Some(depth) {
                in_type = None;
            }
            depth -= 1;
        } else if token.text == ":" {
            in_type = in_type.or(Some(depth));
        } else if in_type.is_none() {
            bind(i);
        }
    }
}

/// The innermost of `locals` that binds `name` at character `at`.
pub(crate) fn binder<'a>(locals: &'a [Local], name: &str, at: usize) -> Option<&'a Local> {
    locals
        .iter()
        .rev()
        .find(|l| l.name == name && l.start <= at && at < l.until)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::lex;

    /// The line and column of what binds the `nth` `name` (as a token) of `text`.
    fn bound(text: &str, name: &str, nth: usize) -> Option<(u32, u32)> {
        let chars: Vec<char> = text.chars().collect();
        let tokens = lex(&chars);
        let at = tokens.iter().filter(|t| t.text == name).nth(nth).unwrap();
        binder(&locals(&chars, &tokens), name, at.start).map(|l| (l.line, l.col16))
    }

    // spec: packages/agda#R98
    #[test]
    fn a_variable_is_bound_by_the_nearest_binder_around_it() {
        let text = "\
Char = ⊕[ c ∶ Letter ] ＂ c ＂
word (cons (σ c l , s)) = let σ w v = word s in σ (c ∷ w) (l , v)
string (c ∷ w) (l , v) = cons (σ c l , string w v)
sec : ∀ u {v} (p : Word u ⊗ Word v)
  → f u v p
sec (c ∷ u) (l , w) =
  toFront c u l ∙ (l , sec u w)
twice n = aux n
  where
    aux : ℕ → ℕ
    aux m = m
    other n = n
flip f = (λ x y → f y x) x
Kind = Letter
both a = let b = a
             d = b in d Kind
";
        // `⊕[ c ∶ T ]`.
        assert_eq!(bound(text, "c", 1), Some((0, 10)));
        // Patterns, and a `let` in the clause.
        assert_eq!(bound(text, "s", 1), Some((1, 20)));
        assert_eq!(bound(text, "c", 3), Some((1, 14)));
        assert_eq!(bound(text, "w", 1), Some((1, 32)));
        // Another clause has its own.
        assert_eq!(bound(text, "w", 3), Some((2, 12)));
        // A signature's, over its lines; what is in a type binds nothing.
        assert_eq!(bound(text, "p", 1), Some((3, 15)));
        assert_eq!(bound(text, "v", 6), Some((3, 11)));
        assert_eq!(bound(text, "l", 5), Some((5, 13)));
        // A `where` block's clauses are in the clause around them, and have their own.
        assert_eq!(bound(text, "m", 1), Some((10, 8)));
        assert_eq!(bound(text, "n", 1), Some((7, 6)));
        assert_eq!(bound(text, "n", 3), Some((11, 10)));
        // A `λ` holds in its bracket.
        assert_eq!(bound(text, "y", 1), Some((12, 14)));
        assert_eq!(bound(text, "x", 2), None);
        // Constructors, functions and types are no variables.
        assert_eq!(bound(text, "b", 1), Some((14, 13)));
        assert_eq!(bound(text, "d", 1), Some((15, 13)));
        for name in ["cons", "σ", "word", "Word", "Letter", "sec", "Kind"] {
            assert_eq!(bound(text, name, 0), None, "{name}");
        }
    }
}

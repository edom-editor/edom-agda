//! What an Agda file declares, read from its text without Agda (AGDA-0018): a lexer for
//! Agda's tokens, and a scan of the declarations by their layout. It is what `g d` uses
//! before a load, and what colours names before Agda's highlighting arrives (AGDA-0019).
//!
//! The scan knows type signatures (`f g : A`, at any depth: top level, `where` blocks,
//! local modules), `data` and its constructors, `record` and its `constructor` and
//! fields, `postulate`, `primitive`, `variable` (generalisable variables), `macro`,
//! `pattern` synonyms and `module` (with `module M = N ...` remembered as an alias of
//! `N`), and the file's imports: `open import`, `import ... as`, `open M`, with their
//! `using`, `hiding`, `renaming` and `public`. `private` blocks are remembered, for what
//! a module exports. It is pure: the text in, the declarations out.

use crate::goals::FileKind;

/// What a declared name is, as Agda's highlighting would say (its face: `syntactic.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum DeclKind {
    Datatype,
    Record,
    Constructor,
    Field,
    Function,
    Postulate,
    Primitive,
    Module,
    Generalizable,
    Macro,
}

/// A token: a word (a name, a keyword or a symbol such as `:` and `→`) or a bracket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Token {
    /// Characters of the text.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// Its line, from 0, and its column in characters.
    pub(crate) line: u32,
    pub(crate) col: u32,
    pub(crate) text: String,
    /// A bracket, `;` or `@`, rather than a word.
    pub(crate) punct: bool,
}

/// Words Agda reserves: keywords and symbols. `to` and `as` are not among them (`to` is a
/// common field name); they mean something only in an import's directives.
const RESERVED: &[&str] = &[
    "abstract",
    "coinductive",
    "constructor",
    "data",
    "do",
    "eta-equality",
    "field",
    "forall",
    "hiding",
    "import",
    "in",
    "inductive",
    "infix",
    "infixl",
    "infixr",
    "instance",
    "interleaved",
    "let",
    "macro",
    "module",
    "mutual",
    "no-eta-equality",
    "opaque",
    "open",
    "overlap",
    "pattern",
    "postulate",
    "primitive",
    "private",
    "public",
    "quote",
    "quoteTerm",
    "record",
    "renaming",
    "rewrite",
    "syntax",
    "tactic",
    "unfolding",
    "unquote",
    "unquoteDecl",
    "unquoteDef",
    "using",
    "variable",
    "where",
    "with",
    "=",
    "|",
    "->",
    "→",
    ":",
    "?",
    "\\",
    "λ",
    "∀",
    "..",
    "...",
    "…",
    "_",
    ".",
];

/// Whether `word` is reserved (a keyword or a symbol).
pub(crate) fn is_reserved(word: &str) -> bool {
    RESERVED.contains(&word)
}

/// Whether `word` could be a name: not reserved, not a number, not a literal.
pub(crate) fn is_name(word: &str) -> bool {
    !word.is_empty()
        && !is_reserved(word)
        && !word.chars().all(|c| c.is_ascii_digit())
        && !word.starts_with("0x")
        && !word.starts_with('\'')
        && !word.starts_with('"')
}

/// Characters that end a word.
fn breaks(c: char) -> bool {
    c.is_whitespace() || "(){};@\"⦃⦄⦇⦈".contains(c)
}

/// The text with everything that is not code (the prose of a literate file) turned into
/// spaces, line breaks kept: positions stay those of the text.
pub(crate) fn code_only(text: &str, kind: FileKind) -> Vec<char> {
    let chars: Vec<char> = text.chars().collect();
    if kind == FileKind::Plain {
        return chars;
    }
    let mut out = Vec::with_capacity(chars.len());
    if kind == FileKind::Forester {
        // Code in `\agda{...}`, braces nested.
        let mut depth = 0usize;
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if depth == 0 {
                let opens = "\\agda{"
                    .chars()
                    .enumerate()
                    .all(|(k, w)| chars.get(i + k) == Some(&w));
                if opens {
                    out.extend(std::iter::repeat_n(' ', 6));
                    i += 6;
                    depth = 1;
                    continue;
                }
                out.push(if c == '\n' { '\n' } else { ' ' });
            } else {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                out.push(if depth == 0 { ' ' } else { c });
            }
            i += 1;
        }
        return out;
    }
    let (open, close) = match kind {
        FileKind::Latex => ("\\begin{code}", "\\end{code}"),
        FileKind::Fenced => ("```", "```"),
        _ => ("#+begin_src agda2", "#+end_src"),
    };
    let mut code = false;
    let mut rest = &chars[..];
    while !rest.is_empty() {
        let len = rest
            .iter()
            .position(|c| *c == '\n')
            .map_or(rest.len(), |n| n + 1);
        let (line, after) = rest.split_at(len);
        let trimmed: String = line.iter().collect::<String>();
        let trimmed = trimmed.trim_start();
        let marker = if code { close } else { open };
        if trimmed
            .to_ascii_lowercase()
            .starts_with(&marker.to_ascii_lowercase())
        {
            code = !code;
            out.extend(line.iter().map(|c| if *c == '\n' { '\n' } else { ' ' }));
        } else if code {
            out.extend_from_slice(line);
        } else {
            out.extend(line.iter().map(|c| if *c == '\n' { '\n' } else { ' ' }));
        }
        rest = after;
    }
    out
}

/// The tokens of `chars` (code only: see [`code_only`]), skipping comments, pragmas,
/// strings, characters and the insides of holes.
pub(crate) fn lex(chars: &[char]) -> Vec<Token> {
    let n = chars.len();
    let mut out = Vec::new();
    let (mut line, mut line_start) = (0u32, 0usize);
    let mut i = 0;
    // Step over `chars[i]`, counting lines.
    macro_rules! step {
        () => {{
            if chars[i] == '\n' {
                line += 1;
                line_start = i + 1;
            }
            i += 1;
        }};
    }
    while i < n {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c.is_whitespace() {
            step!();
            continue;
        }
        if c == '{' && next == Some('-') {
            // A block comment or a pragma, nested.
            let mut depth = 0usize;
            while i < n {
                if chars[i] == '{' && chars.get(i + 1) == Some(&'-') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '-' && chars.get(i + 1) == Some(&'}') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    step!();
                }
            }
            continue;
        }
        if c == '{' && next == Some('!') {
            // A hole: what is in it is not the file's.
            let mut depth = 0usize;
            while i < n {
                if chars[i] == '{' && chars.get(i + 1) == Some(&'!') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '!' && chars.get(i + 1) == Some(&'}') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    step!();
                }
            }
            continue;
        }
        if c == '"' {
            i += 1;
            while i < n && chars[i] != '"' && chars[i] != '\n' {
                if chars[i] == '\\' {
                    i += 1;
                }
                i += 1;
            }
            i = (i + 1).min(n);
            continue;
        }
        if breaks(c) {
            out.push(Token {
                start: i,
                end: i + 1,
                line,
                col: u32::try_from(i - line_start).unwrap_or(u32::MAX),
                text: c.to_string(),
                punct: true,
            });
            i += 1;
            continue;
        }
        if c == '-' && next == Some('-') {
            // A line comment, unless the dashes begin an operator (`-->`), as goals.rs says.
            let mut j = i;
            while j < n && chars[j] == '-' {
                j += 1;
            }
            let after = chars.get(j).copied();
            if after.is_none_or(|c| {
                c.is_alphanumeric() || c.is_whitespace() || breaks(c) || "._".contains(c)
            }) {
                while i < n && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
        }
        if c == '\'' {
            // A character literal, if it closes: `'a'`, `'\n'`.
            let close = if next == Some('\\') {
                (i + 2..n.min(i + 8)).find(|j| chars[*j] == '\'')
            } else {
                (chars.get(i + 2) == Some(&'\'')).then_some(i + 2)
            };
            if let Some(close) = close {
                i = close + 1;
                continue;
            }
        }
        let start = i;
        while i < n && !breaks(chars[i]) {
            i += 1;
        }
        out.push(Token {
            start,
            end: i,
            line,
            col: u32::try_from(start - line_start).unwrap_or(u32::MAX),
            text: chars[start..i].iter().collect(),
            punct: false,
        });
    }
    out
}

/// A name a file declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Decl {
    pub(crate) name: String,
    pub(crate) kind: DeclKind,
    /// Characters of the file where it is written.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// Its line from 0, and its column in UTF-16 units (for a picker's place).
    pub(crate) line: u32,
    pub(crate) col16: u32,
    /// The local modules (and the record, for a field or a record's constructor) it is
    /// declared in, outermost first: `M.x` names it with `["M"]`.
    pub(crate) scope: Vec<String>,
    /// Declared in a `private` block (not exported).
    pub(crate) private: bool,
    /// For a module, `module M = N ...`: the module it is `N` under another name.
    pub(crate) alias_of: Option<String>,
    /// For a definition of a `where` block: the characters it is in scope in (the
    /// clause the block belongs to, and the block).
    pub(crate) within: Option<(usize, usize)>,
    /// Its signature ends in a universe ([`mark_types`]): a function of this sort is a type.
    pub(crate) is_type: bool,
    /// The `where` block it is in, while scanning.
    local: Option<usize>,
}

/// What an import says of names: which come in, and under what names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Directives {
    /// `using (a ; b)`: only these (and the renamed) come in.
    pub(crate) using: Option<Vec<Named>>,
    pub(crate) hiding: Vec<String>,
    /// `renaming (a to b)`: `a` comes in as `b`.
    pub(crate) renaming: Vec<(String, Named)>,
    pub(crate) public: bool,
}

/// A name written in a directive, and where (for a module that cannot be read: the
/// definition `g d` offers is then the directive that brought the name in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) name: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) line: u32,
    pub(crate) col16: u32,
}

impl Directives {
    /// The names `wanted` is in the module, if it comes in through these directives:
    /// itself unless hidden or not used, and what is renamed to it.
    pub(crate) fn sources(&self, wanted: &str) -> Vec<String> {
        let mut out = Vec::new();
        let renamed_away = self.renaming.iter().any(|(from, _)| from == wanted);
        let used = self
            .using
            .as_ref()
            .is_none_or(|names| names.iter().any(|n| n.name == wanted));
        if used && !renamed_away && !self.hiding.iter().any(|h| h == wanted) {
            out.push(wanted.to_owned());
        }
        for (from, to) in &self.renaming {
            if to.name == wanted {
                out.push(from.clone());
            }
        }
        out
    }

    /// Whether a module's `name` comes in under its own name.
    pub(crate) fn admits(&self, name: &str) -> bool {
        self.sources(name).iter().any(|s| s == name)
    }

    /// The directive entry that brings `wanted` in under that name, if one names it.
    pub(crate) fn entry(&self, wanted: &str) -> Option<&Named> {
        self.renaming
            .iter()
            .map(|(_, to)| to)
            .find(|to| to.name == wanted)
            .or_else(|| self.using.as_ref()?.iter().find(|n| n.name == wanted))
    }
}

/// An `import` or `open` of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Import {
    /// The module named: `A.B.C`, or for an `open` of a module that is not imported in it,
    /// what is written (a local module, an alias).
    pub(crate) module: String,
    /// `import A.B as C`.
    pub(crate) alias: Option<String>,
    /// `import` (else only an `open` of a module named elsewhere).
    pub(crate) import: bool,
    /// Opened: its names come in unqualified.
    pub(crate) open: bool,
    pub(crate) directives: Directives,
    /// Where the module's name is written.
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// What a file declares and imports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileIndex {
    /// The parameters of its modules, data types and records, each with the characters it is
    /// in scope in (`within`). No declarations: nothing is exported or coloured by them.
    pub(crate) params: Vec<Decl>,
    /// The top module's name (`module A.B.C where`), if it says.
    pub(crate) module: Option<String>,
    pub(crate) decls: Vec<Decl>,
    pub(crate) imports: Vec<Import>,
}

/// The context a block of lines is in: what a signature there declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Plain,
    Data,
    Record,
    Fields,
    Postulate,
    Primitive,
    Variable,
    Macro,
}

#[derive(Debug, Clone)]
struct Block {
    /// The column of what opened it: its lines are to the right of it.
    col: u32,
    ctx: Ctx,
    /// A module or record name it is the scope of.
    scope: Option<String>,
    private: bool,
    /// A clause's `where` block: its number among the file's.
    local: Option<usize>,
}

/// The UTF-16 column of character `at` on the line starting at `line_start`.
fn col16(chars: &[char], line_start: usize, at: usize) -> u32 {
    let units: usize = chars[line_start..at].iter().map(|c| c.len_utf16()).sum();
    u32::try_from(units).unwrap_or(u32::MAX)
}

/// Scan `text` (of a file of `kind`) for what it declares and imports.
pub(crate) fn scan(text: &str, kind: FileKind) -> FileIndex {
    let chars = code_only(text, kind);
    let tokens = lex(&chars);
    scan_tokens(&chars, &tokens)
}

/// The character literals of `chars` (`'a'`, `'\n'`), which [`lex`] leaves out of `tokens`:
/// where each starts and ends.
pub(crate) fn letters(chars: &[char], tokens: &[Token]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let starts = tokens.iter().map(|t| t.start).chain([chars.len()]);
    let ends = [0].into_iter().chain(tokens.iter().map(|t| t.end));
    for (mut i, end) in ends.zip(starts) {
        // Between two tokens there are blanks, comments, strings, holes and these.
        while i < end {
            let two = (chars[i], chars.get(i + 1).copied().unwrap_or(' '));
            i = match two {
                ('-', '-') => (i..end).find(|j| chars[*j] == '\n').unwrap_or(end),
                // What is in a pragma, a comment or a hole is not looked at.
                ('{' | '"', _) => end,
                ('\'', _) => {
                    let from = if two.1 == '\\' { i + 3 } else { i + 2 };
                    match (from..end).find(|j| chars[*j] == '\'') {
                        Some(close) => {
                            out.push((i, close + 1));
                            close + 1
                        }
                        None => end,
                    }
                }
                _ => i + 1,
            };
        }
    }
    out
}

/// Mark the declarations whose signature ends in `L`, `Type` or `Set` (at some level), or in
/// `Grammar`, as Agda's side of LambekD says `L`: what they name is a grammar or a type, and a file of LambekD has it in a type's colour.
fn mark_types(decls: &mut [Decl], tokens: &[Token]) {
    let sort = |t: &Token| {
        let word = t.text.trim_end_matches(['₀', '₁', '₂']);
        matches!(word, "L" | "Grammar" | "Type" | "Set")
    };
    for decl in decls {
        let Ok(at) = tokens.binary_search_by_key(&decl.start, |t| t.start) else {
            continue;
        };
        let line = tokens[at].line;
        let first = (0..=at)
            .rev()
            .take_while(|i| tokens[*i].line == line)
            .last();
        let col = first.map_or(0, |i| tokens[i].col);
        // The signature: its line, and those to the right of where it starts.
        let len = tokens[at..]
            .iter()
            .take_while(|t| t.line == line || t.col > col)
            .count();
        let signature = &tokens[at..at + len];
        let typed = signature.iter().any(|t| t.text == ":");
        decl.is_type = typed
            && match signature {
                [.., before, last] => {
                    sort(last) || (sort(before) && !matches!(before.text.as_str(), "L" | "Grammar"))
                }
                _ => false,
            };
    }
}

/// [`scan`] of text already lexed.
pub(crate) fn scan_tokens(chars: &[char], tokens: &[Token]) -> FileIndex {
    let mut index = FileIndex::default();
    // Where each line starts, for UTF-16 columns.
    let mut line_starts = vec![0usize];
    for (i, c) in chars.iter().enumerate() {
        if *c == '\n' {
            line_starts.push(i + 1);
        }
    }
    let mut stack: Vec<Block> = Vec::new();
    // The `where` blocks of clauses: where each starts and ends.
    let mut locals: Vec<(usize, usize)> = Vec::new();
    // The lines that hold the ones after them: their columns and starts.
    let mut heads: Vec<(u32, usize)> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        // The tokens of this line.
        let line = tokens[i].line;
        let mut end = i;
        while end < tokens.len() && tokens[end].line == line {
            end += 1;
        }
        let col = tokens[i].col;
        while stack.last().is_some_and(|b| b.col >= col) {
            if let Some(local) = stack.pop().and_then(|b| b.local) {
                locals[local].1 = tokens[i].start;
            }
        }
        while heads.last().is_some_and(|(c, _)| *c >= col) {
            heads.pop();
        }
        heads.push((col, tokens[i].start));
        let consumed = scan_line(chars, &line_starts, tokens, i, end, &mut stack, &mut index);
        // A clause's `where` (not a module's, a data type's, a record's or `λ where`):
        // its block is in scope in the clause, which starts on this line if it has the
        // `=`, else on the line it goes on from.
        let words = &tokens[i..end];
        let opens_block = words.last().is_some_and(|t| !t.punct && t.text == "where")
            && consumed <= end
            && !words.iter().any(|t| {
                !t.punct && matches!(t.text.as_str(), "module" | "data" | "record" | "λ" | "\\")
            });
        if opens_block {
            let head = if words.iter().any(|t| !t.punct && t.text == "=") {
                heads.last()
            } else {
                heads.iter().rev().nth(1)
            };
            if let Some(&(head_col, head_start)) = head {
                while stack.last().is_some_and(|b| b.col >= head_col) {
                    if let Some(local) = stack.pop().and_then(|b| b.local) {
                        locals[local].1 = tokens[i].start;
                    }
                }
                locals.push((head_start, chars.len()));
                stack.push(Block {
                    col: head_col,
                    ctx: Ctx::Plain,
                    scope: None,
                    private: stack.iter().any(|b| b.private),
                    local: Some(locals.len() - 1),
                });
            }
        }
        i = consumed.max(end);
    }
    for decl in &mut index.decls {
        decl.within = decl.local.map(|l| locals[l]);
    }
    mark_types(&mut index.decls, tokens);
    index.params = params(chars, &line_starts, tokens, index.module.as_deref());
    index
}

/// The parameters in the headers of modules (`own` is the file's own), data types and
/// records: the names before a `:` in a bracket (`{A B : Set}`), or alone in one (`{ℓ}`).
fn params(chars: &[char], line_starts: &[usize], tokens: &[Token], own: Option<&str>) -> Vec<Decl> {
    let mut out = Vec::new();
    let begins_line = |i: usize| i == 0 || tokens[i - 1].line != tokens[i].line;
    let mut own = own;
    for (i, head) in tokens.iter().enumerate() {
        if head.punct || !matches!(head.text.as_str(), "module" | "data" | "record") {
            continue;
        }
        let declares = begins_line(i)
            || matches!(
                tokens[i - 1].text.as_str(),
                "private" | "abstract" | "instance" | "mutual" | "opaque" | "where"
            );
        let Some(name) = tokens.get(i + 1).filter(|n| declares && !n.punct) else {
            continue;
        };
        // What the file's own module holds need not be to the right of it.
        let top = head.text == "module" && head.col == 0 && own == Some(name.text.as_str());
        if top {
            own = None;
        }
        let after = |k: usize| !top && begins_line(k) && tokens[k].col <= head.col;
        let ends = (i + 1..tokens.len())
            .find(|k| after(*k))
            .map_or(chars.len(), |k| tokens[k].start);
        let mut depth = 0usize;
        // The names of the bracket being read, until its `:`.
        let mut names: Option<Vec<&Token>> = None;
        let mut k = i + 2;
        while k < tokens.len() && !after(k) {
            let t = &tokens[k];
            let (mut bound, mut word) = (false, false);
            match t.text.as_str() {
                "(" | "{" | "⦃" if t.punct => {
                    // `{{x : A}}` is one bracket.
                    let doubled = depth == 1
                        && t.text == "{"
                        && tokens[k - 1].text == "{"
                        && tokens[k - 1].end == t.start;
                    names = (depth == 0 || doubled).then(Vec::new);
                    depth += 1;
                }
                ")" | "}" | "⦄" if t.punct => {
                    bound = true;
                    depth = depth.saturating_sub(1);
                }
                ":" if !t.punct && depth > 0 => bound = true,
                "where" | "=" | ":" if depth == 0 && !t.punct => break,
                _ => word = true,
            }
            if bound {
                for n in names.take().unwrap_or_default() {
                    let line_start = line_starts.get(n.line as usize).copied().unwrap_or(0);
                    out.push(Decl {
                        name: n.text.clone(),
                        kind: DeclKind::Generalizable,
                        start: n.start,
                        end: n.end,
                        line: n.line,
                        col16: col16(chars, line_start, n.start),
                        scope: Vec::new(),
                        private: true,
                        alias_of: None,
                        within: Some((head.start, ends)),
                        is_type: false,
                        local: None,
                    });
                }
            } else if word {
                // `(@0 x : A)`, `(.x : A)`: what is no name is passed over.
                if let Some(names) = names.as_mut().filter(|_| !t.punct && is_name(&t.text)) {
                    if !t.text.starts_with('@') {
                        names.push(t);
                    }
                }
            }
            k += 1;
        }
    }
    out
}

/// Scan the declaration that starts at `tokens[at]` (its line ends at `end`). Returns
/// where scanning goes on (past `end` when it read continuation lines: an import's).
fn scan_line(
    chars: &[char],
    line_starts: &[usize],
    tokens: &[Token],
    at: usize,
    end: usize,
    stack: &mut Vec<Block>,
    index: &mut FileIndex,
) -> usize {
    let mut k = at;
    let mut ctx = stack.last().map_or(Ctx::Plain, |b| b.ctx);
    let mut private = stack.iter().any(|b| b.private);
    let scope =
        |stack: &[Block]| -> Vec<String> { stack.iter().filter_map(|b| b.scope.clone()).collect() };
    // The clause's `where` block the line is in (no block this line opens is one).
    let local = stack.iter().rev().find_map(|b| b.local);
    let decl =
        |index: &mut FileIndex, t: &Token, kind: DeclKind, scope: Vec<String>, private: bool| {
            let line_start = line_starts.get(t.line as usize).copied().unwrap_or(0);
            index.decls.push(Decl {
                name: t.text.clone(),
                kind,
                start: t.start,
                end: t.end,
                line: t.line,
                col16: col16(chars, line_start, t.start),
                scope,
                private,
                alias_of: None,
                within: None,
                is_type: false,
                local,
            });
        };
    while k < end {
        let t = &tokens[k];
        if t.punct {
            return end;
        }
        let word = t.text.as_str();
        match word {
            "private" | "abstract" | "instance" | "mutual" | "opaque" | "interleaved" => {
                if word == "private" {
                    private = true;
                }
                stack.push(Block {
                    col: t.col,
                    ctx,
                    scope: None,
                    private,
                    local: None,
                });
                k += 1;
            }
            "macro" | "variable" | "postulate" | "primitive" | "field" => {
                ctx = match word {
                    "macro" => Ctx::Macro,
                    "variable" => Ctx::Variable,
                    "postulate" => Ctx::Postulate,
                    "primitive" => Ctx::Primitive,
                    _ => Ctx::Fields,
                };
                stack.push(Block {
                    col: t.col,
                    ctx,
                    scope: None,
                    private,
                    local: None,
                });
                k += 1;
            }
            "data" | "record" => {
                let Some(name) = tokens.get(k + 1).filter(|n| k + 1 < end && !n.punct) else {
                    return end;
                };
                let kind = if word == "data" {
                    DeclKind::Datatype
                } else {
                    DeclKind::Record
                };
                if is_name(&name.text) {
                    decl(index, name, kind, scope(stack), private);
                }
                stack.push(Block {
                    col: t.col,
                    ctx: if word == "data" {
                        Ctx::Data
                    } else {
                        Ctx::Record
                    },
                    scope: (word == "record").then(|| name.text.clone()),
                    private,
                    local: None,
                });
                return end;
            }
            "constructor" if ctx == Ctx::Record => {
                // A record's constructor is in the record's scope and the one around it.
                for c in tokens[k + 1..end].iter().take_while(|c| !c.punct) {
                    if is_name(&c.text) {
                        let mut s = scope(stack);
                        s.pop();
                        decl(index, c, DeclKind::Constructor, s, private);
                    }
                }
                return end;
            }
            "pattern" => {
                if let Some(name) = tokens
                    .get(k + 1)
                    .filter(|n| k + 1 < end && is_name(&n.text) && !n.punct)
                {
                    decl(index, name, DeclKind::Constructor, scope(stack), private);
                }
                return end;
            }
            "module" => {
                let Some(name) = tokens.get(k + 1).filter(|n| k + 1 < end && !n.punct) else {
                    return end;
                };
                let is_alias = tokens[k + 2..end].first().is_some_and(|e| e.text == "=");
                // The file's own module: the first declaration, at the left margin (only
                // imports may come before it).
                let top = stack.is_empty()
                    && index.module.is_none()
                    && index.decls.is_empty()
                    && t.col == 0
                    && !is_alias;
                if top {
                    index.module = Some(name.text.clone());
                    return end;
                }
                if is_name(&name.text) {
                    decl(index, name, DeclKind::Module, scope(stack), private);
                    if is_alias {
                        let target = tokens[k + 3..end].iter().find(|a| !a.punct);
                        index.decls.last_mut().expect("just pushed").alias_of =
                            target.map(|a| a.text.clone());
                    }
                }
                if !is_alias {
                    stack.push(Block {
                        col: t.col,
                        ctx: Ctx::Plain,
                        scope: is_name(&name.text).then(|| name.text.clone()),
                        private,
                        local: None,
                    });
                }
                return end;
            }
            "open" | "import" => {
                return scan_import(chars, line_starts, tokens, k, index);
            }
            "syntax" | "infix" | "infixl" | "infixr" | "unquoteDecl" | "unquoteDef" => {
                return end;
            }
            _ => {
                // A signature: names, then `:`.
                let colon = tokens[k..end]
                    .iter()
                    .position(|c| c.text == ":" && !c.punct);
                let Some(colon) = colon.map(|c| c + k) else {
                    return end;
                };
                let names = &tokens[k..colon];
                if names.is_empty() || !names.iter().all(|n| !n.punct && is_name(&n.text)) {
                    return end;
                }
                let kind = match ctx {
                    Ctx::Data => DeclKind::Constructor,
                    Ctx::Fields => DeclKind::Field,
                    Ctx::Postulate => DeclKind::Postulate,
                    Ctx::Primitive => DeclKind::Primitive,
                    Ctx::Variable => DeclKind::Generalizable,
                    Ctx::Macro => DeclKind::Macro,
                    Ctx::Plain | Ctx::Record => DeclKind::Function,
                };
                for n in names {
                    // A data type's constructors are in the scope around it.
                    decl(index, n, kind, scope(stack), private);
                }
                return end;
            }
        }
    }
    end
}

/// Scan `open`/`import` at `tokens[at]` with its directives, which may go on over the
/// lines indented under it. Returns the token after it.
fn scan_import(
    chars: &[char],
    line_starts: &[usize],
    tokens: &[Token],
    at: usize,
    index: &mut FileIndex,
) -> usize {
    let first = &tokens[at];
    // The statement: its line and those to the right of where it starts.
    let mut end = at;
    while end < tokens.len() && (tokens[end].line == first.line || tokens[end].col > first.col) {
        end += 1;
    }
    let mut k = at;
    let open = tokens[k].text == "open";
    if open {
        k += 1;
    }
    let import = tokens.get(k).is_some_and(|t| t.text == "import" && k < end);
    if import {
        k += 1;
    }
    if !open && !import {
        return end;
    }
    let Some(module) = tokens.get(k).filter(|t| k < end && !t.punct) else {
        return end;
    };
    if module.text == "module" {
        // `open module M = ...`: not followed.
        return end;
    }
    let mut item = Import {
        module: module.text.clone(),
        alias: None,
        import,
        open,
        directives: Directives::default(),
        start: module.start,
        end: module.end,
    };
    k += 1;
    let named = |t: &Token| Named {
        name: t.text.clone(),
        start: t.start,
        end: t.end,
        line: t.line,
        col16: col16(
            chars,
            line_starts.get(t.line as usize).copied().unwrap_or(0),
            t.start,
        ),
    };
    while k < end {
        let t = &tokens[k];
        match t.text.as_str() {
            "as" if import && !t.punct => {
                item.alias = tokens
                    .get(k + 1)
                    .filter(|_| k + 1 < end)
                    .map(|a| a.text.clone());
                k += 2;
            }
            "public" => {
                item.directives.public = true;
                k += 1;
            }
            "using" | "hiding" | "renaming" => {
                let which = t.text.clone();
                k += 1;
                if tokens.get(k).is_none_or(|p| p.text != "(") {
                    continue;
                }
                k += 1;
                // Entries between `;`, up to `)`.
                let mut entry: Vec<&Token> = Vec::new();
                let mut entries: Vec<Vec<&Token>> = Vec::new();
                while k < end && tokens[k].text != ")" {
                    if tokens[k].text == ";" {
                        entries.push(std::mem::take(&mut entry));
                    } else {
                        entry.push(&tokens[k]);
                    }
                    k += 1;
                }
                entries.push(entry);
                k += 1;
                for entry in entries {
                    // `module M` and `M to N` of modules, as names.
                    let entry: Vec<&Token> =
                        entry.into_iter().filter(|t| t.text != "module").collect();
                    match which.as_str() {
                        "using" => {
                            if let Some(n) = entry.first() {
                                item.directives
                                    .using
                                    .get_or_insert_with(Vec::new)
                                    .push(named(n));
                            }
                        }
                        "hiding" => {
                            if let Some(n) = entry.first() {
                                item.directives.hiding.push(n.text.clone());
                            }
                        }
                        _ => {
                            if let [from, to_word, to, ..] = entry.as_slice() {
                                if to_word.text == "to" {
                                    item.directives
                                        .renaming
                                        .push((from.text.clone(), named(to)));
                                }
                            }
                        }
                    }
                }
            }
            _ => k += 1,
        }
    }
    // `open M` of a module imported earlier in the file opens that import.
    if open && !import {
        if let Some(earlier) = index.imports.iter_mut().find(|i| {
            i.import
                && (i.alias.as_deref() == Some(&item.module)
                    || (i.alias.is_none() && i.module == item.module))
        }) {
            if !earlier.open {
                earlier.open = true;
                earlier.directives = item.directives;
                return end;
            }
        }
    }
    index.imports.push(item);
    end
}

/// The parts of a mixfix name (`if_then_else_`: `if`, `then`, `else`); empty for a name
/// without holes.
pub(crate) fn parts(name: &str) -> Vec<&str> {
    if !name.contains('_') || name == "_" {
        return Vec::new();
    }
    name.split('_').filter(|p| !p.is_empty()).collect()
}

/// Whether `written` (a word of the text) names `declared`: it is that name, or one part
/// of a mixfix name (`+` of `_+_`).
pub(crate) fn names(written: &str, declared: &str) -> bool {
    written == declared || parts(declared).contains(&written)
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: packages/agda#R97
    #[test]
    fn the_parameters_of_modules_and_types_are_in_scope_in_them() {
        let text = "open import X using (module Y)\n\nmodule Own {ℓ : Level}\n  (A B : Set ℓ) (f : (x : A) → B) where\n\n\
                    y = f\n\nmodule _ {{i : I}} {j} where\n  z = i\n\nmodule N (q : Q) = Y q\nr = f\n\
                    data D (P : Set) : (n : N) → Set where\n  c : P → D P\nrecord R (S : Set) : Set where\n  field s : S\n\
                    w = record\n  { s = z }\n";
        let index = scan(text, FileKind::of("Own.agda"));
        let chars: Vec<char> = text.chars().collect();
        let held = |name: &str| -> String {
            let found: Vec<&Decl> = index.params.iter().filter(|p| p.name == name).collect();
            assert_eq!(found.len(), 1, "{name}: {:?}", index.params);
            assert_eq!(
                chars[found[0].start..found[0].end]
                    .iter()
                    .collect::<String>(),
                name
            );
            let (from, to) = found[0].within.unwrap();
            chars[from..to].iter().collect()
        };
        for name in ["ℓ", "A", "B", "f"] {
            assert!(held(name).ends_with("{ s = z }\n"), "{name}");
        }
        for name in ["i", "j"] {
            assert_eq!(held(name), "module _ {{i : I}} {j} where\n  z = i\n\n");
        }
        assert_eq!(held("q"), "module N (q : Q) = Y q\n");
        assert_eq!(
            held("P"),
            "data D (P : Set) : (n : N) → Set where\n  c : P → D P\n"
        );
        assert_eq!(held("S"), "record R (S : Set) : Set where\n  field s : S\n");
        assert_eq!(index.params.len(), 9, "{:?}", index.params);
    }

    fn decls(text: &str) -> Vec<(String, DeclKind, Vec<String>, bool)> {
        scan(text, FileKind::Plain)
            .decls
            .into_iter()
            .map(|d| (d.name, d.kind, d.scope, d.private))
            .collect()
    }

    fn d(name: &str, kind: DeclKind) -> (String, DeclKind, Vec<String>, bool) {
        (name.to_owned(), kind, Vec::new(), false)
    }

    #[test]
    fn signatures_data_records_and_blocks() {
        let text = "module A.B where\n\n\
            open import Lib.Nat as N using (ℕ; _+_) renaming (suc to 1+)\n\
            -- f : not this\n\
            {- g : nor this -}\n\
            data _≡_ {A : Set} (x : A) : A → Set where\n  refl : x ≡ x\n\n\
            record Σ (A : Set) (B : A → Set) : Set where\n  constructor _,_\n  field\n    fst : A\n    snd : B fst\n\n\
            isEven isOdd : ℕ → Bool\nisEven x = helper x\n  where\n    helper : ℕ → Bool\n    helper _ = true\n\n\
            postulate\n  funext : Set\n\
            private\n  secret : Set\n\
            variable\n  ℓ ℓ' : Level\n\
            pattern two = suc (suc zero)\n\
            module M = N\n";
        let index = scan(text, FileKind::Plain);
        assert_eq!(index.module.as_deref(), Some("A.B"));
        let sigma = vec!["Σ".to_owned()];
        assert_eq!(
            decls(text),
            vec![
                d("_≡_", DeclKind::Datatype),
                d("refl", DeclKind::Constructor),
                d("Σ", DeclKind::Record),
                d("_,_", DeclKind::Constructor),
                ("fst".into(), DeclKind::Field, sigma.clone(), false),
                ("snd".into(), DeclKind::Field, sigma, false),
                d("isEven", DeclKind::Function),
                d("isOdd", DeclKind::Function),
                d("helper", DeclKind::Function),
                d("funext", DeclKind::Postulate),
                ("secret".into(), DeclKind::Function, Vec::new(), true),
                d("ℓ", DeclKind::Generalizable),
                d("ℓ'", DeclKind::Generalizable),
                d("two", DeclKind::Constructor),
                d("M", DeclKind::Module),
            ]
        );
        assert_eq!(index.decls.last().unwrap().alias_of.as_deref(), Some("N"));
        let import = &index.imports[0];
        assert_eq!(import.module, "Lib.Nat");
        assert_eq!(import.alias.as_deref(), Some("N"));
        assert!(import.open && import.import);
        assert_eq!(import.directives.sources("1+"), ["suc"]);
        assert_eq!(import.directives.sources("_+_"), ["_+_"]);
        assert!(import.directives.sources("zero").is_empty());
    }

    #[test]
    fn imports_over_several_lines_and_opens_of_imports() {
        let text = "module X where\nopen import A public\n  using (zero; suc)\n  renaming (Nat to ℕ)\nimport B as Bee\nopen Bee hiding (h)\nf : ℕ\n";
        let index = scan(text, FileKind::Plain);
        assert_eq!(index.imports.len(), 2);
        let a = &index.imports[0];
        assert!(a.directives.public);
        assert_eq!(a.directives.sources("ℕ"), ["Nat"]);
        assert_eq!(a.directives.entry("ℕ").unwrap().name, "ℕ");
        let b = &index.imports[1];
        assert!(b.open && b.import);
        assert_eq!(b.directives.hiding, ["h"]);
        assert_eq!(decls(text), vec![d("f", DeclKind::Function)]);
    }

    #[test]
    fn local_modules_scope_their_names() {
        let text = "module T where\nmodule Inner (A : Set) where\n  x : A\n  x = x\ny : Set\n";
        let found = decls(text);
        assert_eq!(found[0], d("Inner", DeclKind::Module));
        assert_eq!(
            found[1],
            ("x".into(), DeclKind::Function, vec!["Inner".into()], false)
        );
        assert_eq!(found[2], d("y", DeclKind::Function));
    }

    #[test]
    fn literate_prose_is_not_code() {
        let md = "# f : Not\n\n```agda\nf : Set\n```\n\ng : prose\n";
        let found: Vec<String> = scan(md, FileKind::Fenced)
            .decls
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(found, ["f"]);
        let tex = "\\begin{code}\nh : Set\n\\end{code}\nk : Set\n";
        let found: Vec<String> = scan(tex, FileKind::Latex)
            .decls
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(found, ["h"]);
    }

    #[test]
    fn tokens_skip_comments_strings_and_holes() {
        let chars: Vec<char> = "f = {! g !} \"h\" 'c' x' -- y\n_-->_ {-# P #-} z"
            .chars()
            .collect();
        let words: Vec<String> = lex(&chars).into_iter().map(|t| t.text).collect();
        assert_eq!(words, ["f", "=", "x'", "_-->_", "z"]);
    }

    #[test]
    fn mixfix_parts() {
        assert!(names("+", "_+_"));
        assert!(names("then", "if_then_else_"));
        assert!(names("_+_", "_+_"));
        assert!(!names("x", "_+_"));
        assert!(parts("_").is_empty());
    }
}

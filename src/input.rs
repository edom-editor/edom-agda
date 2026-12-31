//! The Agda input method (decision 0152; docs/design/decisions/agda.md): agda-input.el's
//! translations, read at run time from the Agda installed on the machine and found with
//! `agda --emacs-mode locate`, with the TeX method's that it inherits. Registered with the
//! core's input methods, which read it on a thread of its own, cache it, and do the typing.
//!
//! agda-input.el is Lisp; what is needed of it is data and a few list functions, so the
//! core's reader of Lisp data stands in for an evaluator:
//!
//! - `agda-input-translations` and `agda-input-user-translations`: a backquoted list of
//!   `("key" . ("a" "b"))` and `("key" . ,(agda-input-to-string-list "ab"))` pairs.
//! - `agda-input-tweak-all` and `agda-input-inherit`: expressions built from the
//!   `agda-input-compose`, `-or`, `-prepend`, `-nonempty`, `-prefix`, `-suffix`, `-drop`,
//!   `-drop-beginning`, `-drop-end`, `-drop-prefix` and `-drop-suffix` combinators, which
//!   [`Tweak`] evaluates.
//!
//! What the reader does not understand it skips, entry by entry.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use edom_api::elisp::{definition, read_forms, string, unquote, Sexp};

use edom_api::input_method::{fingerprint, InputLoad, InputSource, Pair};
use edom_api::process::ProcessCommand;

/// The name of the method, as `set-input-method` reads it.
pub const AGDA_INPUT_METHOD: &str = "Agda";

/// The longest agda-input.el read.
const MAX_INPUT_FILE: u64 = 4 * 1024 * 1024;

/// The value of a form that denotes a list of strings: `("a" "b")`, `["a" "b"]`, `"a"`, or
/// `(agda-input-to-string-list "ab")` (its characters, without spaces and newlines).
fn strings(form: &Sexp) -> Option<Vec<String>> {
    match form {
        Sexp::Str(s) => Some(vec![s.clone()]),
        Sexp::Char(c) => Some(vec![c.to_string()]),
        Sexp::Vector(items) => items.iter().map(string).collect(),
        Sexp::List(items, None) => match items.as_slice() {
            [Sexp::Sym(f), arg] if f == "agda-input-to-string-list" => {
                let Sexp::Str(s) = unquote(arg) else {
                    return None;
                };
                Some(
                    s.chars()
                        .filter(|c| *c != ' ' && *c != '\n')
                        .map(String::from)
                        .collect(),
                )
            }
            [Sexp::Sym(f), arg] if f == "unquote" || f == "quote" || f == "backquote" => {
                strings(arg)
            }
            [Sexp::Sym(f), arg] if f == "vconcat" => strings(arg),
            _ => items.iter().map(string).collect(),
        },
        _ => None,
    }
}

/// The list a translation variable's value denotes: `(let (...) `(...))` takes its body,
/// quoting is looked through, and each element is a `(KEY . TRANSLATIONS)` pair. Elements
/// that are not understood are skipped and counted.
fn translation_list(form: &Sexp, skipped: &mut usize) -> Vec<Pair> {
    let form = unquote(form);
    let items = match form {
        Sexp::List(items, None) => items,
        _ => return Vec::new(),
    };
    if let [Sexp::Sym(head), _, body @ ..] = items.as_slice() {
        if head == "let" || head == "let*" {
            return body
                .last()
                .map(|last| translation_list(last, skipped))
                .unwrap_or_default();
        }
    }
    if items.first().and_then(Sexp::sym).is_some() {
        // A call (`nil` reads as a symbol and is the empty list).
        return Vec::new();
    }
    let mut out = Vec::new();
    for item in items {
        let pair = match item {
            Sexp::List(head, Some(tail)) if head.len() == 1 => string(&head[0]).zip(strings(tail)),
            Sexp::List(items, None) if items.len() >= 2 => string(&items[0])
                .zip(strings(&Sexp::List(items[1..].to_vec(), None)).filter(|t| !t.is_empty())),
            _ => None,
        };
        match pair {
            Some(pair) => out.push(pair),
            None => *skipped += 1,
        }
    }
    out
}

/// A function from a pair to pairs, as `agda-input-tweak-all` and `agda-input-inherit`
/// build them.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tweak {
    Identity,
    Compose(Box<Tweak>, Box<Tweak>),
    Or(Box<Tweak>, Box<Tweak>),
    Prepend(String),
    Nonempty,
    Prefix(String),
    Suffix(String),
    Drop(Vec<String>),
    DropBeginning(usize),
    DropEnd(usize),
}

impl Tweak {
    /// The tweak `form` denotes, or `None` if it is not built of the known combinators.
    fn from_sexp(form: &Sexp) -> Option<Tweak> {
        let form = unquote(form);
        let items = match form {
            Sexp::Sym(s) if s == "nil" => return Some(Tweak::Identity),
            Sexp::List(items, None) => items,
            _ => return None,
        };
        let (head, args) = items.split_first()?;
        let name = head.sym()?.strip_prefix("agda-input-")?;
        let text = |i: usize| string(args.get(i)?);
        let number = |i: usize| match unquote(args.get(i)?) {
            Sexp::Int(n) => usize::try_from(*n).ok(),
            _ => None,
        };
        let sub = |i: usize| Tweak::from_sexp(args.get(i)?).map(Box::new);
        Some(match name {
            "compose" => Tweak::Compose(sub(0)?, sub(1)?),
            "or" => Tweak::Or(sub(0)?, sub(1)?),
            "prepend" => Tweak::Prepend(text(0)?),
            "nonempty" => Tweak::Nonempty,
            "prefix" => Tweak::Prefix(text(0)?),
            "suffix" => Tweak::Suffix(text(0)?),
            "drop" => Tweak::Drop(strings(args.first()?)?),
            "drop-beginning" => Tweak::DropBeginning(number(0)?),
            "drop-end" => Tweak::DropEnd(number(0)?),
            "drop-prefix" => {
                let prefix = text(0)?;
                Tweak::Compose(
                    Box::new(Tweak::DropBeginning(prefix.chars().count())),
                    Box::new(Tweak::Prefix(prefix)),
                )
            }
            "drop-suffix" => {
                let suffix = text(0)?;
                Tweak::Compose(
                    Box::new(Tweak::DropEnd(suffix.chars().count())),
                    Box::new(Tweak::Suffix(suffix)),
                )
            }
            _ => return None,
        })
    }

    fn apply(&self, pair: Pair) -> Vec<Pair> {
        let (key, translations) = pair;
        let chars = || key.chars().count();
        match self {
            Tweak::Identity => vec![(key, translations)],
            Tweak::Compose(f, g) => g
                .apply((key, translations))
                .into_iter()
                .flat_map(|p| f.apply(p))
                .collect(),
            Tweak::Or(f, g) => {
                let mut out = f.apply((key.clone(), translations.clone()));
                out.extend(g.apply((key, translations)));
                out
            }
            Tweak::Prepend(prefix) => vec![(format!("{prefix}{key}"), translations)],
            Tweak::Nonempty => {
                if key.is_empty() {
                    vec![]
                } else {
                    vec![(key, translations)]
                }
            }
            Tweak::Prefix(prefix) => {
                if key.starts_with(prefix.as_str()) {
                    vec![(key, translations)]
                } else {
                    vec![]
                }
            }
            Tweak::Suffix(suffix) => {
                if key.ends_with(suffix.as_str()) {
                    vec![(key, translations)]
                } else {
                    vec![]
                }
            }
            Tweak::Drop(keys) => {
                if keys.contains(&key) {
                    vec![]
                } else {
                    vec![(key, translations)]
                }
            }
            Tweak::DropBeginning(n) => {
                let rest: String = key.chars().skip(*n).collect();
                vec![(rest, translations)]
            }
            Tweak::DropEnd(n) => {
                let rest: String = key.chars().take(chars().saturating_sub(*n)).collect();
                vec![(rest, translations)]
            }
        }
    }
}

/// What `agda-input.el` says: its own translations (user translations first), the tweak
/// applied to every pair, and the input methods it inherits from, with their tweaks.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AgdaInput {
    translations: Vec<Pair>,
    /// How many of `translations`, the first, are the file's `agda-input-user-translations`.
    user: usize,
    tweak_all: Tweak,
    inherit: Vec<(String, Tweak)>,
    /// Entries of the translation lists that were not understood.
    skipped: usize,
}

/// Read the definitions of `agda-input.el`. `None` if it has no translation list.
fn read_agda_input(text: &str) -> Option<AgdaInput> {
    let forms = read_forms(text);
    let mut skipped = 0;
    let mut translations = definition(&forms, "agda-input-user-translations")
        .map(|form| translation_list(form, &mut skipped))
        .unwrap_or_default();
    let user = translations.len();
    let own = definition(&forms, "agda-input-translations")?;
    translations.extend(translation_list(own, &mut skipped));
    if translations.is_empty() {
        return None;
    }
    let tweak_all = definition(&forms, "agda-input-tweak-all")
        .and_then(Tweak::from_sexp)
        .unwrap_or(Tweak::Identity);
    let mut inherit = Vec::new();
    if let Some(Sexp::List(items, None)) = definition(&forms, "agda-input-inherit").map(unquote) {
        for item in items {
            match item {
                Sexp::List(head, Some(tail)) if head.len() == 1 => {
                    if let (Some(name), Some(tweak)) = (string(&head[0]), Tweak::from_sexp(tail)) {
                        inherit.push((name, tweak));
                    }
                }
                _ => skipped += 1,
            }
        }
    }
    Some(AgdaInput {
        translations,
        user,
        tweak_all,
        inherit,
        skipped,
    })
}

/// The Agda input method's pairs, in the order they go into its table: those of `agda`
/// tweaked by its `tweak_all`, then those of each inherited method that is given in
/// `inherited` (by name, such as `"TeX"`), through the inheritance's tweak and then
/// `tweak_all`.
fn build_pairs(agda: &AgdaInput, inherited: &HashMap<String, Vec<Pair>>) -> Vec<Pair> {
    let mut out: Vec<Pair> = Vec::new();
    let mut add = |pair: Pair, tweak: &Tweak| {
        for (key, translations) in tweak.apply(pair) {
            out.extend(agda.tweak_all.apply((key, translations)));
        }
    };
    for pair in &agda.translations {
        add(pair.clone(), &Tweak::Identity);
    }
    for (name, tweak) in &agda.inherit {
        if let Some(pairs) = inherited.get(name) {
            for pair in pairs {
                add(pair.clone(), tweak);
            }
        }
    }
    out
}

/// The Agda method's source: agda-input.el beside the Emacs mode of the Agda that `program`
/// is, found with `agda --emacs-mode locate`, run as the agda package.
pub(crate) struct AgdaSource {
    pub(crate) program: String,
    /// The owner's `agda-input-user-translations` (spec R74), which come first.
    user: Vec<Pair>,
    input: Option<(PathBuf, Vec<u8>)>,
}

impl AgdaSource {
    pub(crate) fn new(program: String) -> AgdaSource {
        AgdaSource {
            program,
            user: Vec::new(),
            input: None,
        }
    }

    /// The same source with the owner's translations `user`, which go before agda-input.el's
    /// own as its `agda-input-user-translations` do (spec R74).
    pub(crate) fn user(self, user: Vec<Pair>) -> AgdaSource {
        AgdaSource { user, ..self }
    }

    /// The owner's translations as bytes, for the stamp: a table read with other ones is
    /// not the one cached.
    fn user_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (key, translations) in &self.user {
            bytes.extend_from_slice(key.as_bytes());
            for t in translations {
                bytes.push(0);
                bytes.extend_from_slice(t.as_bytes());
            }
            bytes.push(1);
        }
        bytes
    }
}

/// agda-input.el beside the Emacs mode `program --emacs-mode locate` prints, and its
/// content.
fn locate_input(load: &InputLoad<'_>, program: &str) -> Result<(PathBuf, Vec<u8>), String> {
    let located =
        load.run_for_output(&ProcessCommand::new(program).args(["--emacs-mode", "locate"]))?;
    let located = String::from_utf8_lossy(&located).trim().to_owned();
    let dir = Path::new(&located)
        .parent()
        .filter(|_| Path::new(&located).is_absolute())
        .ok_or_else(|| format!("{program} --emacs-mode locate printed {located:?}"))?;
    let path = dir.join("agda-input.el");
    let input = load
        .files()
        .read(&path, MAX_INPUT_FILE)
        .map_err(|e| format!("Cannot read {}: {}", path.display(), e.message))?;
    Ok((path, input))
}

impl InputSource for AgdaSource {
    fn stamp(&mut self, load: &InputLoad<'_>) -> Result<String, String> {
        // The configured program first, then the manifest's `agda` (R60); the errors of
        // each, when none has a readable agda-input.el.
        let mut errors = Vec::new();
        for program in crate::lookup_programs(&self.program) {
            match locate_input(load, program) {
                Ok((path, input)) => {
                    let mut stamp = format!(
                        "{} {} {:016x}",
                        path.display(),
                        input.len(),
                        fingerprint(&input)
                    );
                    if !self.user.is_empty() {
                        stamp.push_str(&format!(" user {:016x}", fingerprint(&self.user_bytes())));
                    }
                    self.input = Some((path, input));
                    return Ok(stamp);
                }
                Err(e) => errors.push(e),
            }
        }
        Err(errors.join("; "))
    }

    fn origin(&self) -> Option<String> {
        self.input
            .as_ref()
            .map(|(path, _)| path.display().to_string())
    }

    fn build(&mut self, load: &InputLoad<'_>) -> Result<Vec<Pair>, String> {
        let (path, input) = self
            .input
            .as_ref()
            .ok_or_else(|| "agda-input.el was not found".to_owned())?;
        let mut agda = read_agda_input(&String::from_utf8_lossy(input))
            .ok_or_else(|| format!("No translations found in {}", path.display()))?;
        // The owner's value of agda-input-user-translations replaces the file's (nil), and
        // comes before agda-input-translations (R74).
        if !self.user.is_empty() {
            agda.translations
                .splice(0..agda.user, self.user.iter().cloned());
        }
        let mut inherited: HashMap<String, Vec<Pair>> = HashMap::new();
        if let Some((name, pairs)) = load.parent_pairs() {
            inherited.insert(name.to_owned(), pairs.to_vec());
        }
        Ok(build_pairs(&agda, &inherited))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use edom_api::input_method::InputTable;

    /// Written for this test in the shape of the file the table is read from; not taken from
    /// it.
    const SAMPLE: &str = r#"
(defcustom agda-input-tweak-all
  '(agda-input-compose
    (agda-input-prepend "\\")
    (agda-input-nonempty))
  "Doc." :type 'sexp)

(defcustom agda-input-inherit
  `(("TeX" . (agda-input-compose
              (agda-input-drop '("leq"))
              (agda-input-or
               (agda-input-drop-prefix "\\")
               (agda-input-prefix "_")))))
  "Doc.")

(defcustom agda-input-translations
  (let ((max-lisp-eval-depth 2800)) `(
  ;; A comment.
  ("r"  . ,(agda-input-to-string-list "→⇒ ⇛
   ↦"))
  ("bN" . ("ℕ"))   ("==" . ("≡"))
  ("x" . ,(something-unknown))
  ))
  "Doc.")

(defcustom agda-input-user-translations nil "Doc.")
"#;

    // spec: packages/agda#R21
    #[test]
    fn the_translation_lists_and_tweaks_are_read() {
        let agda = read_agda_input(SAMPLE).unwrap();
        assert_eq!(agda.skipped, 1);
        assert_eq!(
            agda.translations,
            vec![
                (
                    "r".to_owned(),
                    vec!["→".into(), "⇒".into(), "⇛".into(), "↦".into()]
                ),
                ("bN".to_owned(), vec!["ℕ".into()]),
                ("==".to_owned(), vec!["≡".into()]),
            ]
        );
        assert_eq!(agda.inherit.len(), 1);
        let tex = vec![
            ("\\to".to_owned(), vec!["→".to_owned()]),
            ("\\leq".to_owned(), vec!["≤".to_owned()]),
            ("_1".to_owned(), vec!["₁".to_owned()]),
            ("^1".to_owned(), vec!["¹".to_owned()]),
        ];
        let table = InputTable::from_pairs(build_pairs(
            &agda,
            &HashMap::from([("TeX".to_owned(), tex)]),
        ));
        let r = table.lookup("\\r").unwrap();
        assert_eq!(r.translations, ["→", "⇒", "⇛", "↦"]);
        assert!(!r.continues);
        assert_eq!(table.lookup("\\bN").unwrap().translations, ["ℕ"]);
        assert_eq!(table.lookup("\\to").unwrap().translations, ["→"]);
        assert_eq!(table.lookup("\\_1").unwrap().translations, ["₁"]);
        // Dropped by the inheritance's tweak, and not kept by its filter.
        assert!(table.lookup("\\leq").is_none());
        assert!(table.lookup("\\^1").is_none());
        let b = table.lookup("\\b").unwrap();
        assert!(b.translations.is_empty() && b.continues);
        assert_eq!(table.next_chars("\\"), vec!['=', '_', 'b', 'r', 't']);
    }
}

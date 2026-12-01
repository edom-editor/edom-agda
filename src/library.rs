//! Where an Agda file's imports are, and what names are in scope in it, found without
//! Agda (AGDA-0018): the project's `.agda-lib` (`include:`, `depend:`), the libraries
//! Agda knows (`$AGDA_DIR/libraries`, `~/.agda` by default), the file's own root (from
//! its module name), and the files of the modules it imports, scanned ([`crate::scan`])
//! and kept by modification time and length. Everything is read through the editor's
//! file access, on the thread that asks: never the editor's.
//!
//! [`Scope`] is what one file sees: its own declarations, then each import (and the
//! public re-exports of an opened import, one level down), with their directives.
//! [`Scope::lookup`] finds the definitions a name written in the file may mean.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use edom_api::fs::FileAccess;
use edom_api::progress::CancelToken;

use crate::goals::FileKind;
use crate::scan::{self, Decl, DeclKind, Directives, FileIndex, Import};

/// The endings of Agda's source files, in the order Agda looks for them.
const ENDINGS: [&str; 9] = [
    ".agda",
    ".lagda",
    ".lagda.md",
    ".lagda.tex",
    ".lagda.rst",
    ".lagda.org",
    ".lagda.typ",
    ".lagda.tree",
    ".lagda.forester",
];

/// The largest source file read (Agda's largest library files are a few hundred KB).
const MAX_SOURCE: u64 = 8 * 1024 * 1024;

/// How long what was found of libraries and module files is believed.
const LIBRARY_TTL: Duration = Duration::from_secs(20);

/// What jobs share: scanned files, and where libraries and modules are.
#[derive(Default)]
pub(crate) struct Cache {
    inner: Mutex<CacheInner>,
    /// Agda's data directory, as `agda --print-agda-data-dir` says, asked once.
    data_dir: OnceLock<Option<PathBuf>>,
}

#[derive(Default)]
struct CacheInner {
    /// A file's scan, by its modification time and length when read.
    files: HashMap<PathBuf, (Option<i64>, u64, Arc<FileIndex>)>,
    /// The roots modules are looked for under, by the directory of the importing file.
    roots: HashMap<PathBuf, (Instant, Vec<PathBuf>)>,
    /// Where a module is, by the roots' first entry and the module's name.
    modules: HashMap<(PathBuf, String), (Instant, Option<PathBuf>)>,
}

fn lock(cache: &Cache) -> std::sync::MutexGuard<'_, CacheInner> {
    cache.inner.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where Agda keeps its library list: `$AGDA_DIR`, else `~/.agda`.
fn agda_dir(fs: &FileAccess) -> Option<PathBuf> {
    match std::env::var_os("AGDA_DIR") {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => fs.home_dir().map(|h| h.join(".agda")),
    }
}

fn read_text(fs: &FileAccess, path: &Path) -> Option<String> {
    let bytes = fs.read(path, MAX_SOURCE).ok()?;
    Some(String::from_utf8_lossy(&bytes).replace("\r\n", "\n"))
}

/// A `.agda-lib` file's fields: `name`, `include` and `depend` (each may go on over
/// indented lines; `--` begins a comment).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LibFile {
    pub(crate) name: Option<String>,
    pub(crate) include: Vec<String>,
    pub(crate) depend: Vec<String>,
}

pub(crate) fn parse_lib(text: &str) -> LibFile {
    let mut lib = LibFile::default();
    let mut field: Option<String> = None;
    for raw in text.lines() {
        let line = raw.split("--").next().unwrap_or("");
        if line.trim().is_empty() {
            continue;
        }
        let value = if !line.starts_with([' ', '\t']) {
            let Some((key, value)) = line.split_once(':') else {
                field = None;
                continue;
            };
            field = Some(key.trim().to_ascii_lowercase());
            value
        } else {
            line
        };
        let words = value
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|w| !w.is_empty())
            .map(str::to_owned);
        match field.as_deref() {
            Some("name") => lib.name = value.split_whitespace().next().map(str::to_owned),
            Some("include") => lib.include.extend(words),
            Some("depend") => lib.depend.extend(words),
            _ => {}
        }
    }
    lib
}

/// Whether library `name` (`cubical-0.9`) is what `depend: wanted` (`cubical`) names:
/// itself, or it with a version after a dash.
fn lib_matches(name: &str, wanted: &str) -> bool {
    name == wanted
        || name.strip_prefix(wanted).is_some_and(|rest| {
            rest.strip_prefix('-')
                .is_some_and(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()))
        })
}

/// The `.agda-lib` file of the nearest directory from `dir` upwards that has one.
fn nearest_lib(fs: &FileAccess, dir: &Path) -> Option<PathBuf> {
    let mut at = Some(dir);
    while let Some(d) = at {
        if let Ok(entries) = fs.list(d, 10_000) {
            let mut libs: Vec<String> = entries
                .into_iter()
                .filter(|e| !e.is_dir && e.name.ends_with(".agda-lib"))
                .map(|e| e.name)
                .collect();
            libs.sort();
            if let Some(name) = libs.into_iter().next() {
                return Some(d.join(name));
            }
        }
        at = d.parent();
    }
    None
}

/// The libraries Agda knows: the `.agda-lib` files its `libraries` files list.
fn known_libraries(fs: &FileAccess) -> Vec<PathBuf> {
    let Some(dir) = agda_dir(fs) else {
        return Vec::new();
    };
    let mut lists: Vec<PathBuf> = vec![dir.join("libraries")];
    if let Ok(entries) = fs.list(&dir, 1000) {
        let mut more: Vec<PathBuf> = entries
            .into_iter()
            .filter(|e| e.name.starts_with("libraries-"))
            .map(|e| dir.join(e.name))
            .collect();
        more.sort();
        lists.extend(more);
    }
    let home = fs.home_dir();
    let mut out = Vec::new();
    for list in lists {
        let Some(text) = read_text(fs, &list) else {
            continue;
        };
        for line in text.lines() {
            let line = line.split("--").next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let path = match (line.strip_prefix("~/"), &home) {
                (Some(rest), Some(home)) => home.join(rest),
                _ => PathBuf::from(line),
            };
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

/// The include directories of library file `lib` and of the libraries it depends on,
/// all the way down, into `out`.
fn lib_roots(
    fs: &FileAccess,
    lib: &Path,
    known: &mut Option<Vec<PathBuf>>,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
) {
    if !seen.insert(lib.to_owned()) {
        return;
    }
    let Some(text) = read_text(fs, lib) else {
        return;
    };
    let parsed = parse_lib(&text);
    let base = lib.parent().unwrap_or(Path::new("/"));
    for include in &parsed.include {
        let root = edom_api::fs::normalize(&base.join(include));
        if !out.contains(&root) {
            out.push(root);
        }
    }
    for wanted in &parsed.depend {
        let known = known.get_or_insert_with(|| known_libraries(fs));
        let found = known.clone().into_iter().find(|candidate| {
            read_text(fs, candidate)
                .and_then(|t| parse_lib(&t).name)
                .is_some_and(|name| lib_matches(&name, wanted))
        });
        if let Some(found) = found {
            lib_roots(fs, &found, &mut Some(known.clone()), seen, out);
        }
    }
}

/// Agda's own library (`Agda.Builtin.*`, `Agda.Primitive`): `lib/prim` of the data
/// directory Agda says it has (`data_dir`, from `agda --print-agda-data-dir`; a nix
/// Agda's is in the store), then where an Agda built with its data embedded writes it,
/// `$AGDA_DIR/share/<version>/lib/prim`.
fn builtin_roots(fs: &FileAccess, data_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = data_dir
        .map(|dir| dir.join("lib").join("prim"))
        .filter(|p| fs.metadata(p).is_ok())
        .into_iter()
        .collect();
    let Some(share) = agda_dir(fs).map(|d| d.join("share")) else {
        return out;
    };
    let Ok(entries) = fs.list(&share, 100) else {
        return out;
    };
    let mut versions: Vec<String> = entries
        .into_iter()
        .filter(|e| e.is_dir)
        .map(|e| e.name)
        .collect();
    versions.sort();
    for prim in versions
        .into_iter()
        .rev()
        .map(|v| share.join(v).join("lib").join("prim"))
    {
        if fs.metadata(&prim).is_ok() && !out.contains(&prim) {
            out.push(prim);
        }
    }
    out
}

/// The directory a file of module `module` is under, as its name says: `/x` for
/// `/x/A/B.agda` of `A.B`.
pub(crate) fn own_root(file: &Path, module: Option<&str>) -> Option<PathBuf> {
    let module = module?;
    let mut dir = file.parent()?.to_owned();
    let parts: Vec<&str> = module.split('.').collect();
    let stem = file
        .file_name()?
        .to_string_lossy()
        .split('.')
        .next()?
        .to_owned();
    if parts.last() != Some(&stem.as_str()) {
        return None;
    }
    for part in parts[..parts.len() - 1].iter().rev() {
        if dir.file_name()?.to_string_lossy() != *part {
            return None;
        }
        dir = dir.parent()?.to_owned();
    }
    Some(dir)
}

/// Whether Agda has written an interface for `file`, so that it was checked before:
/// `X.agdai` beside it, or, in a library, `_build/VERSION/agda/` of the library's root (the
/// nearest directory up with a `_build`) at the file's path from there. Only file names are
/// looked up, nothing listed but `_build` itself.
pub(crate) fn has_interface(fs: &FileAccess, file: &Path) -> bool {
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else {
        return false;
    };
    let name = name.to_string_lossy();
    let agdai = format!("{}.agdai", name.split('.').next().unwrap_or_default());
    if fs.metadata(&dir.join(&agdai)).is_ok() {
        return true;
    }
    let Some(root) = dir.ancestors().find(|d| {
        fs.metadata(&d.join("_build"))
            .is_ok_and(|m| m.kind == edom_api::fs::FileKind::Dir)
    }) else {
        return false;
    };
    let (Ok(relative), build) = (dir.strip_prefix(root), root.join("_build")) else {
        return false;
    };
    let Ok(versions) = fs.list(&build, 100) else {
        return false;
    };
    versions.into_iter().filter(|v| v.is_dir).any(|v| {
        let interface = build.join(v.name).join("agda").join(relative).join(&agdai);
        fs.metadata(&interface).is_ok()
    })
}

impl Cache {
    /// Ask once where Agda's data is (`ask`, run off the editor's thread), for
    /// [`Cache::roots`]'s `Agda.Builtin.*` and `Agda.Primitive`.
    pub(crate) fn learn_data_dir(&self, ask: impl FnOnce() -> Option<PathBuf>) {
        self.data_dir.get_or_init(ask);
    }

    /// The roots modules imported by `file` are looked for under: its own root, its
    /// library's includes and its dependencies', and Agda's own library.
    pub(crate) fn roots(&self, fs: &FileAccess, file: &Path, module: Option<&str>) -> Vec<PathBuf> {
        let dir = file.parent().unwrap_or(Path::new("/")).to_owned();
        let mut out: Vec<PathBuf> = own_root(file, module).into_iter().collect();
        let cached = lock(self)
            .roots
            .get(&dir)
            .filter(|(at, _)| at.elapsed() < LIBRARY_TTL)
            .map(|(_, roots)| roots.clone());
        let libs = cached.unwrap_or_else(|| {
            let mut roots = Vec::new();
            if let Some(lib) = nearest_lib(fs, &dir) {
                lib_roots(fs, &lib, &mut None, &mut HashSet::new(), &mut roots);
            }
            let data_dir = self.data_dir.get().cloned().flatten();
            roots.extend(builtin_roots(fs, data_dir.as_deref()));
            lock(self)
                .roots
                .insert(dir.clone(), (Instant::now(), roots.clone()));
            roots
        });
        for root in libs {
            if !out.contains(&root) {
                out.push(root);
            }
        }
        if out.is_empty() {
            out.push(dir);
        }
        out
    }

    /// The file of module `module` under `roots`, if there is one. A name that is no path
    /// below a root ([`module_path`]) has none.
    pub(crate) fn module_file(
        &self,
        fs: &FileAccess,
        roots: &[PathBuf],
        module: &str,
    ) -> Option<PathBuf> {
        let key = (
            roots.first().cloned().unwrap_or_default(),
            module.to_owned(),
        );
        if let Some((at, found)) = lock(self).modules.get(&key) {
            if at.elapsed() < LIBRARY_TTL {
                return found.clone();
            }
        }
        // A name that would leave the roots (`import /etc/x`, a part `..`) is not found.
        let found = module_path(module).and_then(|relative| {
            roots.iter().find_map(|root| {
                ENDINGS.iter().find_map(|ending| {
                    let mut name = relative.clone().into_os_string();
                    name.push(ending);
                    let path = root.join(name);
                    fs.metadata(&path).is_ok().then_some(path)
                })
            })
        });
        lock(self)
            .modules
            .insert(key, (Instant::now(), found.clone()));
        found
    }

    /// The scan of the file at `path`, read again only when it changed.
    pub(crate) fn index(&self, fs: &FileAccess, path: &Path) -> Option<Arc<FileIndex>> {
        let meta = fs.metadata(path).ok()?;
        if let Some((modified, len, index)) = lock(self).files.get(path) {
            if *modified == meta.modified && *len == meta.len {
                return Some(index.clone());
            }
        }
        let text = read_text(fs, path)?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let index = Arc::new(scan::scan(&text, FileKind::of(&name)));
        lock(self)
            .files
            .insert(path.to_owned(), (meta.modified, meta.len, index.clone()));
        Some(index)
    }
}

/// A module whose names a file sees.
#[derive(Debug, Clone)]
pub(crate) struct Source {
    /// The module's name, as imported.
    pub(crate) module: String,
    /// Its file, and what it declares, when found.
    pub(crate) path: Option<PathBuf>,
    pub(crate) index: Option<Arc<FileIndex>>,
    /// The declarations of the file that are the module's: those in this scope (a local
    /// module or record of the file opened, or none for the file's top module).
    pub(crate) prefix: Vec<String>,
    /// The file that imports it (the file asked about, or a module re-exporting it).
    pub(crate) from: PathBuf,
    /// How that file brings it in.
    pub(crate) import: Import,
    /// For a module re-exported by others (`open import X public` in them): the
    /// directives of their imports, innermost first, which apply after this one's.
    pub(crate) outer: Vec<Directives>,
}

impl Source {
    /// The declarations it exports.
    fn exported(&self) -> impl Iterator<Item = &Decl> {
        self.index
            .iter()
            .flat_map(|i| i.decls.iter())
            .filter(|d| !d.private && d.within.is_none() && d.scope == self.prefix)
    }

    /// The names declaration `name` of the module is seen under in the file asked about.
    fn visible(&self, name: &str) -> Vec<String> {
        let mut names = visible_under(&self.import.directives, name);
        for outer in &self.outer {
            names = names.iter().flat_map(|n| visible_under(outer, n)).collect();
        }
        names
    }
}

/// The names `name` comes in under through `directives`: itself unless hidden or not
/// used, and what it is renamed to.
fn visible_under(directives: &Directives, name: &str) -> Vec<String> {
    let mut out: Vec<String> = directives
        .renaming
        .iter()
        .filter(|(from, _)| from == name)
        .map(|(_, to)| to.name.clone())
        .collect();
    if directives.admits(name) {
        out.push(name.to_owned());
    }
    out
}

/// How many modules down public re-exports are followed: a library's façade module
/// (`Cubical.Data.Nat`) re-exports its parts (`Cubical.Data.Nat.Base`), which re-export
/// Agda's own (`Agda.Builtin.Nat`).
const REEXPORT_DEPTH: usize = 3;

/// The modules `index` (of `file`) re-exports (`open import X public`, `open M public` of
/// its own module `M`), and theirs, down to [`REEXPORT_DEPTH`]; `chain` is the directives
/// of the imports above, innermost first.
#[allow(clippy::too_many_arguments)]
fn reexports(
    cache: &Cache,
    fs: &FileAccess,
    file: &Path,
    index: &Arc<FileIndex>,
    chain: &[Directives],
    seen: &mut HashSet<PathBuf>,
    sources: &mut Vec<Source>,
    cancelled: &dyn Fn() -> bool,
) {
    let roots = cache.roots(fs, file, index.module.as_deref());
    for inner in index
        .imports
        .iter()
        .filter(|i| i.open && i.directives.public)
    {
        if cancelled() {
            return;
        }
        let (path, found, prefix) = if inner.import {
            let path = cache.module_file(fs, &roots, &inner.module);
            let found = path.as_deref().and_then(|f| cache.index(fs, f));
            (path, found, Vec::new())
        } else {
            (
                Some(file.to_owned()),
                Some(index.clone()),
                vec![inner.module.clone()],
            )
        };
        sources.push(Source {
            module: inner.module.clone(),
            path: path.clone(),
            index: found.clone(),
            prefix,
            from: file.to_owned(),
            import: inner.clone(),
            outer: chain.to_vec(),
        });
        if let (true, Some(path), Some(found)) = (inner.import, path, found) {
            if chain.len() < REEXPORT_DEPTH && seen.insert(path.clone()) {
                let mut deeper = vec![inner.directives.clone()];
                deeper.extend(chain.iter().cloned());
                reexports(cache, fs, &path, &found, &deeper, seen, sources, cancelled);
            }
        }
    }
}

/// A place a name may be defined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    /// The name as declared (`_+_`).
    pub(crate) name: String,
    /// What it is; `None` for the directive of an import that brought it in from a file
    /// that was not found.
    pub(crate) kind: Option<DeclKind>,
    pub(crate) path: PathBuf,
    /// Characters of the file (meaningful for the file asked about, whose text is known).
    pub(crate) start: usize,
    pub(crate) line: u32,
    pub(crate) col16: u32,
}

fn candidate(decl: &Decl, path: &Path) -> Candidate {
    Candidate {
        name: decl.name.clone(),
        kind: Some(decl.kind),
        path: path.to_owned(),
        start: decl.start,
        line: decl.line,
        col16: decl.col16,
    }
}

/// What one file sees: its own declarations and those of what it imports.
#[derive(Debug, Clone)]
pub(crate) struct Scope {
    pub(crate) path: PathBuf,
    pub(crate) own: Arc<FileIndex>,
    pub(crate) sources: Vec<Source>,
}

impl Scope {
    /// The scope of the file at `path` whose text was scanned into `own`: its imports
    /// found and scanned, and the public re-exports of those it opens, one level down.
    /// Stops early (with what it has) when `cancel` is cancelled.
    pub(crate) fn build(
        cache: &Cache,
        fs: &FileAccess,
        path: &Path,
        own: Arc<FileIndex>,
        cancel: Option<&CancelToken>,
    ) -> Scope {
        let roots = cache.roots(fs, path, own.module.as_deref());
        let mut sources: Vec<Source> = Vec::new();
        let cancelled = || cancel.is_some_and(CancelToken::is_cancelled);
        for import in own.imports.iter().filter(|i| i.import) {
            if cancelled() {
                break;
            }
            let file = cache.module_file(fs, &roots, &import.module);
            let index = file.as_deref().and_then(|f| cache.index(fs, f));
            sources.push(Source {
                module: import.module.clone(),
                path: file.clone(),
                index: index.clone(),
                prefix: Vec::new(),
                from: path.to_owned(),
                import: import.clone(),
                outer: Vec::new(),
            });
            if let (Some(index), Some(file), true) = (index, file, import.open) {
                let mut seen = HashSet::from([path.to_owned(), file.clone()]);
                let chain = vec![import.directives.clone()];
                reexports(
                    cache,
                    fs,
                    &file,
                    &index,
                    &chain,
                    &mut seen,
                    &mut sources,
                    &cancelled,
                );
            }
        }
        // `open R` of a module or record that an import exports (`open Category C`).
        let path_buf = path.to_owned();
        for open in own.imports.iter().filter(|i| i.open && !i.import) {
            if own.decls.iter().any(|d| d.name == open.module) {
                continue;
            }
            let found = sources.iter().find_map(|s| {
                let decl = s.exported().find(|d| {
                    d.name == open.module && matches!(d.kind, DeclKind::Module | DeclKind::Record)
                })?;
                Some((
                    s.path.clone(),
                    s.index.clone(),
                    s.prefix.clone(),
                    decl.name.clone(),
                ))
            });
            if let Some((path, index, mut prefix, name)) = found {
                prefix.push(name);
                sources.push(Source {
                    module: open.module.clone(),
                    path,
                    index,
                    prefix,
                    from: path_buf.clone(),
                    import: open.clone(),
                    outer: Vec::new(),
                });
            }
        }
        Scope {
            path: path.to_owned(),
            own,
            sources,
        }
    }

    /// The source a module name written in the file is (an import's alias, or its name).
    fn module_source(&self, written: &str) -> Option<&Source> {
        self.sources.iter().find(|s| {
            s.import.import
                && s.outer.is_empty()
                && (s.import.alias.as_deref() == Some(written)
                    || (s.import.alias.is_none() && s.module == written))
        })
    }

    /// Where `written` (a word of the file, perhaps qualified: `M.x`) may be defined, best
    /// first: the file's own declarations when it has any of that name (an import of the
    /// same name would be ambiguous), else the imports', else the directive that brought
    /// it in from a module whose file was not found. A word that is a module's name (an
    /// import's, or its alias) is that module's file.
    pub(crate) fn lookup(&self, written: &str, at: Option<usize>) -> Vec<Candidate> {
        let written = written.trim_start_matches('.');
        if written.is_empty() {
            return Vec::new();
        }
        if let Some(source) = self.module_source(written) {
            return source
                .path
                .iter()
                .map(|p| Candidate {
                    name: source.module.clone(),
                    kind: Some(DeclKind::Module),
                    path: p.clone(),
                    start: 0,
                    line: 0,
                    col16: 0,
                })
                .collect();
        }
        let mut out = match written.rsplit_once('.') {
            Some((qualifier, name)) if !qualifier.is_empty() && !name.is_empty() => {
                self.qualified(qualifier, name, 0)
            }
            _ => self.unqualified(written, at),
        };
        let mut seen = HashSet::new();
        out.retain(|c| seen.insert((c.path.clone(), c.line, c.col16)));
        out
    }

    fn unqualified(&self, name: &str, at: Option<usize>) -> Vec<Candidate> {
        // A `where` block's definitions are in scope in their clause only.
        let in_scope = |d: &&Decl| match (d.within, at) {
            (Some((from, to)), Some(at)) => from <= at && at < to,
            _ => true,
        };
        let mine = |exact: bool| -> Vec<Candidate> {
            self.own
                .decls
                .iter()
                .filter(in_scope)
                .filter(|d| {
                    if exact {
                        d.name == name
                    } else {
                        scan::names(name, &d.name)
                    }
                })
                .map(|d| candidate(d, &self.path))
                .collect()
        };
        let own = mine(true);
        if !own.is_empty() {
            return own;
        }
        let mut theirs = Vec::new();
        let mut parts = Vec::new();
        for source in self.sources.iter().filter(|s| s.import.open) {
            let Some(path) = &source.path else {
                // Not found: the directive that names it, if one does.
                if let Some(entry) = source.import.directives.entry(name) {
                    theirs.push(Candidate {
                        name: entry.name.clone(),
                        kind: None,
                        path: source.from.clone(),
                        start: entry.start,
                        line: entry.line,
                        col16: entry.col16,
                    });
                }
                continue;
            };
            for decl in source.exported() {
                for seen_as in source.visible(&decl.name) {
                    if seen_as == name {
                        theirs.push(candidate(decl, path));
                    } else if scan::names(name, &seen_as) {
                        parts.push(candidate(decl, path));
                    }
                }
            }
        }
        if !theirs.is_empty() {
            return theirs;
        }
        let own = mine(false);
        if !own.is_empty() {
            return own;
        }
        if !parts.is_empty() {
            return parts;
        }
        // Nothing read declares it: the directive that brought it in, from furthest down
        // (`renaming (Nat to ℕ)` of an import of a module of Agda's own).
        let entries: Vec<(usize, Candidate)> = self
            .sources
            .iter()
            .filter_map(|s| {
                let entry = s.import.directives.entry(name)?;
                Some((
                    s.outer.len(),
                    Candidate {
                        name: entry.name.clone(),
                        kind: None,
                        path: s.from.clone(),
                        start: entry.start,
                        line: entry.line,
                        col16: entry.col16,
                    },
                ))
            })
            .collect();
        let deepest = entries.iter().map(|(d, _)| *d).max().unwrap_or(0);
        entries
            .into_iter()
            .filter(|(d, _)| *d == deepest)
            .map(|(_, c)| c)
            .collect()
    }

    fn qualified(&self, qualifier: &str, name: &str, depth: usize) -> Vec<Candidate> {
        let q: Vec<String> = qualifier.split('.').map(str::to_owned).collect();
        let mut out = Vec::new();
        // An import's alias or name, then modules within it.
        for split in (1..=q.len()).rev() {
            let Some(source) = self.module_source(&q[..split].join(".")) else {
                continue;
            };
            let Some((index, path)) = source.index.as_ref().zip(source.path.as_ref()) else {
                continue;
            };
            let scope = &q[split..];
            out.extend(
                index
                    .decls
                    .iter()
                    .filter(|d| !d.private && d.scope == scope && scan::names(name, &d.name))
                    .map(|d| candidate(d, path)),
            );
            if !out.is_empty() {
                return out;
            }
        }
        // A module or record of the file itself, or of what it opens.
        out.extend(
            self.own
                .decls
                .iter()
                .filter(|d| d.scope.ends_with(&q) && scan::names(name, &d.name))
                .map(|d| candidate(d, &self.path)),
        );
        for source in self.sources.iter().filter(|s| s.import.open) {
            let (Some(index), Some(path)) = (&source.index, &source.path) else {
                continue;
            };
            let mut scope = source.prefix.clone();
            scope.extend(q.iter().cloned());
            out.extend(
                index
                    .decls
                    .iter()
                    .filter(|d| !d.private && d.scope == scope && scan::names(name, &d.name))
                    .map(|d| candidate(d, path)),
            );
        }
        if out.is_empty() && depth < 4 {
            // `module M = N ...`: `M.x` is `N.x`.
            let alias = self
                .own
                .decls
                .iter()
                .find(|d| d.kind == DeclKind::Module && d.name == q[0])
                .and_then(|d| d.alias_of.clone());
            if let Some(target) = alias {
                let mut rest = vec![target];
                rest.extend(q[1..].iter().cloned());
                return self.qualified(&rest.join("."), name, depth + 1);
            }
        }
        out
    }

    /// What every name the file sees is, for colouring its uses: by the name it is seen
    /// under, and by the parts of mixfix names (weaker: a name of that spelling wins).
    pub(crate) fn kinds(&self) -> Kinds {
        let mut kinds = Kinds::default();
        let mut add = |name: &str, kind: DeclKind, own: bool| {
            let table = if own {
                &mut kinds.own
            } else {
                &mut kinds.names
            };
            table.entry(name.to_owned()).or_insert(kind);
            for part in scan::parts(name) {
                kinds.parts.entry(part.to_owned()).or_insert(kind);
            }
        };
        for decl in &self.own.decls {
            match decl.within {
                Some(within) => kinds
                    .locals
                    .entry(decl.name.clone())
                    .or_default()
                    .push((within, decl.kind)),
                None => add(&decl.name, decl.kind, true),
            }
        }
        for source in self.sources.iter().filter(|s| s.import.open) {
            for decl in source.exported() {
                for seen_as in source.visible(&decl.name) {
                    add(&seen_as, decl.kind, false);
                }
            }
        }
        for source in &self.sources {
            if let Some(alias) = &source.import.alias {
                kinds.modules.insert(alias.clone());
            } else if source.import.import {
                kinds.modules.insert(source.module.clone());
            }
        }
        kinds
    }
}

/// A `where` block's definition: the characters it is in scope in, and what it is.
type Local = ((usize, usize), DeclKind);

/// What names are, for colouring: see [`Scope::kinds`].
#[derive(Debug, Default)]
pub(crate) struct Kinds {
    own: HashMap<String, DeclKind>,
    names: HashMap<String, DeclKind>,
    parts: HashMap<String, DeclKind>,
    /// The definitions of `where` blocks, and where each is in scope.
    locals: HashMap<String, Vec<Local>>,
    /// The names imported modules are written by.
    modules: HashSet<String>,
}

impl Kinds {
    /// What the unqualified `name` at character `at` is.
    pub(crate) fn of(&self, name: &str, at: usize) -> Option<DeclKind> {
        let local = self.locals.get(name).and_then(|defs| {
            defs.iter()
                .filter(|((from, to), _)| *from <= at && at < *to)
                .min_by_key(|((from, to), _)| to - from)
                .map(|(_, kind)| *kind)
        });
        local
            .or_else(|| self.own.get(name).copied())
            .or_else(|| self.names.get(name).copied())
            .or_else(|| self.parts.get(name).copied())
    }

    /// Whether `name` is the name an imported module is written by.
    pub(crate) fn is_module(&self, name: &str) -> bool {
        self.modules.contains(name)
    }
}

/// Module `module`'s path relative to a root, without its ending: its parts as
/// directories. `None` for a name with a part that is empty, `.` or `..`, or that holds `/`,
/// `\` or NUL (R37): it would name a file outside every root.
fn module_path(module: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = module.split('.').collect();
    let fine = parts
        .iter()
        .all(|part| !part.is_empty() && *part != ".." && !part.contains(['/', '\\', '\0']));
    fine.then(|| parts.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A module name resolves only below a root: `/`, `..`, an empty part or NUL in it
    /// name no file.
    // spec: packages/agda#R37
    #[test]
    fn a_module_name_names_a_path_only_below_a_root() {
        assert_eq!(module_path("A.B.C"), Some(PathBuf::from("A/B/C")));
        for bad in ["/etc/x", "A./etc", "A..B", "", ".A", "A.", "A.b\0c", "a\\b"] {
            assert_eq!(module_path(bad), None, "{bad:?}");
        }
    }

    // spec: packages/agda#R32
    #[test]
    fn library_files() {
        let lib = parse_lib("name: cubical-0.9\ninclude: . src\n  more -- comment\ndepend:\n  standard-library\n  cubical\nflags: --safe\n");
        assert_eq!(lib.name.as_deref(), Some("cubical-0.9"));
        assert_eq!(lib.include, [".", "src", "more"]);
        assert_eq!(lib.depend, ["standard-library", "cubical"]);
        assert!(lib_matches("cubical-0.9", "cubical"));
        assert!(lib_matches("cubical", "cubical"));
        assert!(!lib_matches("cubical-categorical-logic", "cubical"));
    }

    // spec: packages/agda#R32
    #[test]
    fn a_files_root_is_where_its_module_name_says() {
        assert_eq!(
            own_root(Path::new("/x/A/B/C.agda"), Some("A.B.C")),
            Some(PathBuf::from("/x"))
        );
        assert_eq!(
            own_root(Path::new("/x/C.lagda.md"), Some("C")),
            Some(PathBuf::from("/x"))
        );
        assert_eq!(own_root(Path::new("/x/D.agda"), Some("A.C")), None);
    }
}

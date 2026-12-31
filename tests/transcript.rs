//! Sessions recorded from a real Agda run with `--interaction`, as agda2-mode runs it
//! (`fixtures/recorder/record.py`): `fixtures/PROGRAM/NAME.out` is what the program printed,
//! prompts and all, with the file's directory made `/proj` and Agda's temporary directory
//! `@TMP@`; `NAME.in` the command lines sent; `NAME.hl` each highlighting file Agda wrote,
//! `NAME<TAB>CONTENT` a line. PROGRAM is `agda` (Agda 2.9.0) or `ragda` (the owner's port).

use std::path::PathBuf;

use edom_core::{FakePipeReply, FakePiped, MemFs};

/// Agda's prompt.
pub(crate) const PROMPT: &str = "Agda2> ";

fn fixture(program: &str, file: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/{program}/{file}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Agda's temporary directory as the package gives it to Agda.
pub(crate) fn tmp() -> PathBuf {
    edom_agda::agda_temp_dir()
}

/// `text` with `@TMP@` made [`tmp`].
pub(crate) fn here(text: &str) -> String {
    text.replace("@TMP@", &tmp().display().to_string())
}

/// A recorded session.
pub(crate) struct Transcript {
    /// What Agda printed for each command, its prompt after it.
    pub(crate) replies: Vec<String>,
    /// The command lines sent, each with its line break.
    pub(crate) sent: Vec<String>,
    /// The highlighting files Agda wrote: their paths and contents.
    pub(crate) files: Vec<(PathBuf, String)>,
}

pub(crate) fn transcript(program: &str, name: &str) -> Transcript {
    let out = here(&fixture(program, &format!("{name}.out")));
    let replies = out
        .split(PROMPT)
        .skip(1)
        .filter(|block| !block.is_empty())
        .map(|block| format!("{block}{PROMPT}"))
        .collect();
    let sent = fixture(program, &format!("{name}.in"))
        .lines()
        .map(|l| format!("{l}\n"))
        .collect();
    let files = fixture(program, &format!("{name}.hl"))
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(file, content)| (tmp().join(file), content.to_owned()))
        .collect();
    Transcript {
        replies,
        sent,
        files,
    }
}

impl Transcript {
    /// Put the highlighting files where Agda wrote them, for the package to take in.
    pub(crate) fn add_files(&self, fs: &MemFs) {
        for (path, content) in &self.files {
            fs.add_file(path, content);
        }
    }

    /// A fake Agda that answers the `n`th line it is sent with the `n`th reply, its prompt
    /// first.
    pub(crate) fn replay(
        &self,
        log: Option<std::sync::Arc<std::sync::Mutex<Vec<String>>>>,
    ) -> FakePiped {
        let mut replies = self.replies.clone().into_iter();
        let mut piped = FakePiped::new(move |input| {
            if let Some(log) = &log {
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(input).into_owned());
            }
            FakePipeReply {
                stdout: replies.next().unwrap_or_default().into_bytes(),
                stderr: Vec::new(),
                exit: None,
            }
        });
        piped.start = PROMPT.as_bytes().to_vec();
        piped
    }
}

/// What a fake Agda prints for one command: `lines`, each with a line break, then its
/// prompt.
pub(crate) fn answer(lines: &[&str]) -> String {
    let mut out: String = lines.iter().map(|l| format!("{l}\n")).collect();
    out.push_str(PROMPT);
    out
}

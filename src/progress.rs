//! How far a load has come (AGDA-0043): Agda's running information says `Checking M
//! (/path/M.agda).` when it starts on a module, indented by how deep in the imports it is,
//! and nothing when it is done with one; a module is done when Agda starts another at its
//! depth or above. What it checks and how many modules it is done with go to the Agda
//! buffer's mode line (the `BufferJob` service) and to a progress reporter, which
//! `progress-cancel` (or `C-g`) cancels by aborting the command, as agda2-abort does.

use edom_api::progress::ProgressReporter;
use edom_api::Ed;

use crate::features::{state, state_mut};
use crate::{agda_ref, Agda};

/// The modules of the load running.
#[derive(Default)]
pub(crate) struct Progress {
    /// The modules Agda is checking, the outermost first: each one imports the next.
    stack: Vec<String>,
    /// How many modules it is done with.
    done: usize,
    /// What the progress UI shows of it, while a command checks modules.
    reporter: Option<ProgressReporter>,
}

/// One line of running information: the module it starts on and how deep it is, if it
/// says `Checking M (PATH).`.
fn checking_line(line: &str) -> Option<(usize, String)> {
    let depth = line.chars().take_while(|c| *c == ' ').count();
    let rest = line.trim().strip_prefix("Checking ")?;
    let module = rest
        .split([' ', '('])
        .next()
        .unwrap_or("")
        .trim_end_matches('.');
    (!module.is_empty()).then(|| (depth, module.to_owned()))
}

impl Progress {
    /// Take in a line of running information.
    fn line(&mut self, line: &str) -> bool {
        let Some((depth, module)) = checking_line(line) else {
            return false;
        };
        // Those as deep or deeper are done: Agda went back up from them.
        while self.stack.len() > depth {
            self.stack.pop();
            self.done += 1;
        }
        self.stack.push(module);
        true
    }

    /// `checking M`, with how many modules are done when any is: `checking M (2 done)`.
    fn text(&self) -> Option<String> {
        let module = self.stack.last()?;
        Some(match self.done {
            0 => format!("checking {module}"),
            n => format!("checking {module} ({n} done)"),
        })
    }
}

/// Agda said `text` under `*Type-checking*` while a command runs.
pub(crate) fn checking(ed: &mut Ed, text: &str) {
    if agda_ref(ed)
        .session
        .as_ref()
        .is_none_or(|s| s.running.is_none())
    {
        return;
    }
    let progress = &mut state_mut(ed).progress;
    let mut changed = false;
    for line in text.lines() {
        changed |= progress.line(line);
    }
    if !changed {
        return;
    }
    let message = format!("Agda: {}", progress.text().unwrap_or_default());
    match &state_mut(ed).progress.reporter {
        Some(reporter) => reporter.set_message(message),
        None => {
            let reporter = ed.make_progress_reporter(&message, None);
            // For the buffer being checked: other buffers' mode lines do not show it.
            let buffer = agda_ref(ed)
                .session
                .as_ref()
                .and_then(|s| s.running.as_ref())
                .map(|running| running.buffer);
            if let Some(buffer) = buffer {
                reporter.set_buffer(buffer);
            }
            state_mut(ed).progress.reporter = Some(reporter);
        }
    }
}

/// What the mode line of the buffer of the running command says: what Agda checks, if it
/// said.
pub(crate) fn mode_line(ed: &Ed) -> Option<String> {
    state(ed)?.progress.text()
}

/// The command is done, or the session ended: so is the progress.
pub(crate) fn done(ed: &mut Ed) {
    let progress = std::mem::take(&mut state_mut(ed).progress);
    if let Some(reporter) = progress.reporter {
        reporter.done();
    }
}

/// The owner cancelled the progress: abort the command (agda2-abort). True when so.
pub(crate) fn poll(ed: &mut Ed) -> bool {
    let cancelled = state(ed)
        .and_then(|s| s.progress.reporter.as_ref())
        .is_some_and(ProgressReporter::is_cancelled);
    if !cancelled {
        return false;
    }
    if let Some(reporter) = state_mut(ed).progress.reporter.take() {
        reporter.done();
    }
    let running = agda_ref(ed)
        .session
        .as_ref()
        .and_then(|s| s.running.as_ref())
        .map(|r| r.buffer);
    if let Some(buffer) = running {
        if let Err(error) = ed.agda_abort(buffer) {
            ed.set_message(error.message);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: packages/agda#R87
    #[test]
    fn modules_are_done_when_agda_goes_back_up_from_them() {
        let mut p = Progress::default();
        assert_eq!(p.text(), None);
        assert!(p.line("Checking Feat (/proj/Feat.agda)."));
        assert_eq!(p.text().as_deref(), Some("checking Feat"));
        assert!(p.line(" Checking FeatB (/proj/FeatB.agda)."));
        assert!(p.line("  Checking FeatC (/proj/FeatC.agda)."));
        assert_eq!(p.text().as_deref(), Some("checking FeatC"));
        // FeatC and FeatB are done when another module of FeatB's depth starts.
        assert!(p.line(" Checking FeatD (/proj/FeatD.agda)."));
        assert_eq!(p.text().as_deref(), Some("checking FeatD (2 done)"));
        assert!(!p.line("/proj/Feat.agda:3.1-5: warning: -W[no]EmptyPostulate"));
        assert_eq!(p.text().as_deref(), Some("checking FeatD (2 done)"));
    }
}

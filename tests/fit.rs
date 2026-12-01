//! The information window fits what it shows (spec/packages/agda R59, AGDA-0024; the
//! owner: "when agda is all done, it should shrink the size of the buffer, bc it wastes
//! visual space"), as agda2-mode fits it with `fit-window-to-buffer`.
//!
//! Each test opens `Tiny.agda` in a frame 200 columns wide and 40 lines high and loads
//! it with a fake Agda whose next answer the test chooses: goals, `*All Done*` or an
//! error.

use std::sync::{Arc, Mutex};

use edom_api::host::Host;
use edom_core::{Axis, BufferId, Direction, Editor, WindowId};
use edom_protocol::Value;

use edom_agda::{Agda, AGDA_INFO_BUFFER};

use crate::workspaces::{fake, idle, keys, layout, places, says, to, wait_until, Script};

const STATUS: &str = r#"{"kind":"Status","status":{"checked":false,"showImplicitArguments":false,"showIrrelevantArguments":false}}"#;

/// What the fake Agda answers to the next load.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Answer {
    /// Five goals, each `?N : ℕ → ℕ → ... → ℕ` (38 characters).
    Goals,
    /// One goal whose type is 150 characters.
    Wide,
    /// Thirty short goals.
    Many,
    /// No goals, no warnings: `*All Done*`.
    Done,
    /// A type error over three lines, the longest 59 characters.
    Error,
}

/// The goal type of every goal of [`Answer::Goals`].
const GOAL_TYPE: &str = "ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → ℕ";

fn answer(what: Answer) -> String {
    let info = match what {
        Answer::Goals | Answer::Wide | Answer::Many => {
            let wide = "x".repeat(150);
            let (count, ty) = match what {
                Answer::Goals => (5, GOAL_TYPE),
                Answer::Wide => (1, wide.as_str()),
                _ => (30, "ℕ"),
            };
            let goals: Vec<String> = (0..count)
                .map(|id| {
                    format!(
                        r#"{{"constraintObj":{{"id":{id},"range":[]}},"kind":"OfType","type":"{ty}"}}"#
                    )
                })
                .collect();
            format!(
                r#"{{"info":{{"errors":[],"invisibleGoals":[],"kind":"AllGoalsWarnings","visibleGoals":[{}],"warnings":[]}},"kind":"DisplayInfo"}}"#,
                goals.join(",")
            )
        }
        Answer::Done => r#"{"info":{"errors":[],"invisibleGoals":[],"kind":"AllGoalsWarnings","visibleGoals":[],"warnings":[]},"kind":"DisplayInfo"}"#.to_owned(),
        Answer::Error => concat!(
            r#"{"info":{"error":{"message":"/proj/Tiny.agda:8.9-14: error: [UnequalTerms]\n"#,
            r#"ℕ !=< ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → ℕ\n"#,
            r#"when checking that the expression m has type ℕ"},"kind":"Error","warnings":[]},"kind":"DisplayInfo"}"#
        )
        .to_owned(),
    };
    format!("{STATUS}\n{info}\nJSON> ")
}

/// The title of the information after a load answered `what`.
fn title(what: Answer) -> &'static str {
    match what {
        Answer::Goals | Answer::Wide | Answer::Many => "*All Goals*",
        Answer::Done => "*All Done*",
        Answer::Error => "*Error*",
    }
}

/// A fake Agda that answers each load as `next` says when it is sent.
fn agda(next: Arc<Mutex<Answer>>) -> Script {
    Arc::new(move |input: &str| {
        if input.contains("Cmd_load") {
            says(&answer(*next.lock().unwrap()))
        } else {
            says("JSON> ")
        }
    })
}

struct Fit {
    ed: Editor,
    file: BufferId,
    next: Arc<Mutex<Answer>>,
}

/// `Tiny.agda` shown in one window of a frame 200 columns wide and 40 lines high.
fn setup() -> Fit {
    let next = Arc::new(Mutex::new(Answer::Goals));
    let (mut ed, file) = fake(agda(next.clone()));
    let window = ed.selected_window();
    ed.set_window_size(window, 40, 200).unwrap();
    Fit { ed, file, next }
}

impl Fit {
    /// Load the file in the selected window, Agda answering `what`, and wait for it.
    fn load(&mut self, what: Answer) {
        *self.next.lock().unwrap() = what;
        let title = title(what);
        keys(&mut self.ed, "C-c C-l");
        wait_until(&mut self.ed, title, 10, |ed| {
            idle(ed) && ed.view().agda_info_title() == title
        });
    }

    fn info(&self) -> BufferId {
        self.ed
            .find_buffer(AGDA_INFO_BUFFER)
            .expect("the information buffer")
    }

    /// The window of the current workspace that shows the information.
    fn info_window(&self) -> WindowId {
        let info = self.info();
        let windows: Vec<WindowId> = self
            .ed
            .windows()
            .into_iter()
            .filter(|w| self.ed.window_buffer(*w) == Some(info))
            .collect();
        assert_eq!(windows.len(), 1, "one window shows the information");
        windows[0]
    }

    fn columns(&self, window: WindowId) -> usize {
        self.ed.window_size(window).unwrap().1
    }

    fn lines(&self, window: WindowId) -> usize {
        self.ed.window_size(window).unwrap().0
    }

    /// The widest line of the information, in characters.
    fn widest(&self) -> usize {
        let text = self.ed.buffer(self.info()).unwrap().text();
        text.lines().map(|l| l.chars().count()).max().unwrap_or(0)
    }

    /// The lines of the information, a final newline starting none.
    fn text_lines(&self) -> usize {
        self.ed.buffer(self.info()).unwrap().text().lines().count()
    }
}

/// After a load with goals, the window beside the file is as wide as the widest goal and
/// a column; after `*All Done*` it shrinks to the least, 20 columns; an error makes it
/// grow again to fit the error; goals again, and it fits them.
// spec: packages/agda#R59
#[test]
fn the_information_window_fits_goals_all_done_and_errors() {
    let mut fit = setup();
    fit.load(Answer::Goals);
    let window = fit.info_window();
    assert_eq!(fit.widest(), 38, "?0 : {GOAL_TYPE}");
    assert_eq!(fit.columns(window), 39, "the goals and a column");
    let file_window = fit.ed.windows()[0];
    assert_eq!(fit.ed.window_buffer(file_window), Some(fit.file));
    assert_eq!(fit.columns(file_window), 200 - 39, "the file has the rest");

    fit.load(Answer::Done);
    assert_eq!(fit.info_window(), window, "the same window");
    assert_eq!(
        fit.columns(window),
        20,
        "*All Done* shrinks it to the least"
    );

    fit.load(Answer::Error);
    assert_eq!(fit.widest(), 59);
    assert_eq!(fit.columns(window), 60, "the error grows it again");

    fit.load(Answer::Goals);
    assert_eq!(fit.columns(window), 39);
}

/// Information wider than 80 columns makes the window no wider than 80, the width it is
/// made with.
// spec: packages/agda#R59
#[test]
fn the_information_window_is_at_most_80_columns() {
    let mut fit = setup();
    fit.load(Answer::Done);
    let window = fit.info_window();
    assert_eq!(fit.columns(window), 20);
    fit.load(Answer::Wide);
    assert_eq!(fit.columns(window), 80);
}

/// A window above or below the file is fitted in lines: as high as the information, at
/// most 35% of the frame's lines, at least 2.
// spec: packages/agda#R59
#[test]
fn an_information_window_below_the_file_fits_its_lines() {
    let mut fit = setup();
    fit.load(Answer::Done);
    let beside = fit.info_window();
    fit.ed.delete_window(beside).unwrap();
    let file_window = fit.ed.selected_window();
    let below = fit
        .ed
        .split_window(file_window, Direction::Down, None)
        .unwrap();
    let info = fit.info();
    fit.ed.set_window_buffer(below, info).unwrap();
    assert_eq!(fit.lines(below), 20, "half the frame");

    fit.load(Answer::Goals);
    assert_eq!(fit.info_window(), below, "no new window");
    assert_eq!(fit.text_lines(), 6);
    assert_eq!(fit.lines(below), 6, "the title and five goals");

    fit.load(Answer::Done);
    assert_eq!(fit.lines(below), 2, "the least");

    fit.load(Answer::Many);
    assert_eq!(fit.lines(below), 14, "35% of 40 lines");
}

/// A window the owner resized since edom fitted it keeps his size, whatever Agda says,
/// until the information is shown in a window afresh.
// spec: packages/agda#R59
#[test]
fn a_window_resized_by_hand_is_left_alone() {
    let mut fit = setup();
    fit.load(Answer::Goals);
    let window = fit.info_window();
    assert_eq!(fit.columns(window), 39);
    fit.ed.resize_window(window, Axis::Columns, 0.1).unwrap();
    let his = fit.columns(window);
    assert_eq!(his, 59);

    fit.load(Answer::Done);
    assert_eq!(fit.columns(window), his, "*All Done* leaves his size");
    fit.load(Answer::Error);
    assert_eq!(fit.columns(window), his, "an error leaves his size");

    // Shown afresh: fitted again.
    fit.ed.delete_window(window).unwrap();
    fit.load(Answer::Goals);
    let again = fit.info_window();
    assert_ne!(again, window);
    assert_eq!(fit.columns(again), 39);
}

/// `agda-information-window-fit` off: the window keeps the 80 columns it is made with.
// spec: packages/agda#R59
#[test]
fn the_fit_can_be_turned_off() {
    let mut fit = setup();
    fit.ed
        .api()
        .set_setting("edom-agda-information-window-fit", Value::Bool(false))
        .unwrap();
    fit.load(Answer::Done);
    let window = fit.info_window();
    assert_eq!(fit.columns(window), 80);
    fit.load(Answer::Goals);
    assert_eq!(fit.columns(window), 80);
}

/// A load run in A and answered while the owner is in B fits A's information window and
/// touches none of B's windows.
// spec: packages/agda#R59, packages/agda#R20
#[test]
fn another_workspaces_windows_are_never_resized() {
    let mut fit = setup();
    let places = places(&mut fit.ed);
    let rects = |ed: &Editor| -> Vec<_> {
        ed.workspace_windows(places.b)
            .into_iter()
            .map(|w| (w, ed.window_rect(w), ed.window_size(w)))
            .collect()
    };
    let b_before = rects(&fit.ed);

    for what in [Answer::Goals, Answer::Done, Answer::Error] {
        *fit.next.lock().unwrap() = what;
        keys(&mut fit.ed, "C-c C-l");
        to(&mut fit.ed, "workspace-right", places.b);
        let title = title(what);
        wait_until(&mut fit.ed, title, 10, |ed| {
            idle(ed) && ed.view().agda_info_title() == title
        });
        assert_eq!(layout(&fit.ed, places.b), places.b_layout, "{what:?}");
        assert_eq!(
            rects(&fit.ed),
            b_before,
            "{what:?}: B's sizes are as they were"
        );
        let info = fit.info();
        let in_a: Vec<WindowId> = fit
            .ed
            .workspace_windows(places.a)
            .into_iter()
            .filter(|w| fit.ed.window_buffer(*w) == Some(info))
            .collect();
        assert_eq!(in_a.len(), 1, "{what:?}");
        let want = (fit.widest() + 1).clamp(20, 80);
        assert_eq!(fit.columns(in_a[0]), want, "{what:?}: A's window fits");
        to(&mut fit.ed, "workspace-left", places.a);
    }
}

//! What the package knows of a buffer's goals, exported to the registry (edom decision
//! 0184, docs/spec/packages/agda.md R63 and R64) for the code of other packages and of the
//! owner. agda2-mode has no public function its users call for this (its goals are
//! overlays, read through its internals), so the names are the package's own. Both act on
//! the current buffer and give goal numbers, never positions, so that Rust and Lisp read
//! them alike.

use edom_api::{here, BufferId, Ed, Effect, Function, Value, WireError, BAD_INPUT};

use crate::{agda_error, Agda};

fn agda_buffer(ed: &Ed, name: &str, args: &[Value]) -> Result<BufferId, WireError> {
    if !args.is_empty() {
        return Err(WireError::new(
            BAD_INPUT,
            format!("{name} takes no arguments"),
        ));
    }
    let buffer = ed.current_buffer();
    match ed.is_agda_buffer(buffer) {
        true => Ok(buffer),
        false => Err(agda_error("This buffer does not visit an Agda file")),
    }
}

pub(crate) fn define(ed: &mut Ed) -> Result<(), WireError> {
    ed.define_function(
        Function::new(
            "edom-agda-goals",
            "The numbers of the current Agda buffer's goals, in the order they appear in the \
             text: those of Agda's last load that are still intact. Nil before a load.",
            here!(),
        )
        .effect(Effect::Pure)
        .run(|ed, args| {
            let buffer = agda_buffer(ed, "edom-agda-goals", args)?;
            Ok(Value::List(
                ed.agda_goals(buffer)
                    .into_iter()
                    .map(|g| Value::Int(g.id as i64))
                    .collect(),
            ))
        }),
    )?;
    ed.define_function(
        Function::new(
            "edom-agda-goal-at-point",
            "The number of the goal point is in, in the current Agda buffer, or nil when point \
             is in none: the goal agda2-give and the other goal commands act on.",
            here!(),
        )
        .effect(Effect::Pure)
        .run(|ed, args| {
            let buffer = agda_buffer(ed, "edom-agda-goal-at-point", args)?;
            let point = ed.buf(buffer)?.point();
            Ok(ed
                .agda_goal_at(buffer, point)
                .map_or_else(Value::nil, |g| Value::Int(g.id as i64)))
        }),
    )?;
    Ok(())
}

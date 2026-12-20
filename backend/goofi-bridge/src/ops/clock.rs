//! The patch clock: play, pause and place the position that every `t` reads.

use serde_json::{json, Value};

use super::{op, EffectOp};
use crate::machines::Msg;
use crate::{AppState, Caller};
use goofi_core::Data;

op!(Set, "clock set", 0, SetArgs {
    pub playing: Option<bool>,
    pub time: Option<f64>,
    pub section: Option<[f64; 2]>,
},
    "Steer the patch clock's position: what `t` is in every expression, and what the machines and the timeline step by. `playing` false pauses it and true resumes it; `time` puts it at that second, so a stop is `{playing: false, time: 0}`, and every machine starts over from there. The engines run on through a pause, and a stamp or a recording never stops: those read the run time. `section` is `[from, to]` in seconds: it stands in the timeline's length's place, so the position plays up to it and loops in it from the moment it is inside, whatever else the clock does, until a section of no length, `[0, 0]`, clears it; it is the clock's own, a patch never carries it, and `clock.from` and `clock.to` say where it stands (0 and 0 where there is none). The tempo and the timeline's length are the variables `clock.bpm` and `clock.length`: with a length the position restarts from 0 when it reaches that many beats; `clock.time` and `clock.playing` say where it stands. Not undoable, and no change to the patch.",
    "{playing, time, section: [from, to] | null}");

impl EffectOp for Set {
    fn run(state: &AppState, a: SetArgs, caller: &Caller) -> Result<Value, String> {
        crate::guest::may_steer(state, caller)?;
        if a.time.is_some_and(|t| !(t.is_finite() && t >= 0.0)) {
            return Err("`time` is seconds of at least 0".into());
        }
        let g = state.graph.lock();
        let time = g.time();
        if let Some([from, to]) = a.section {
            if !(from.is_finite() && to.is_finite() && from >= 0.0) {
                return Err("`section` is `[from, to]` in seconds of at least 0".into());
            }
            let length = (to - from).max(0.0);
            if length > 0.0 && length < 1e-3 {
                return Err("a `section` lasts a millisecond or more, or nothing".into());
            }
            time.set_section(from, length);
            let [from, to] = time.section().unwrap_or_default();
            let mut variables = g.variables();
            variables.publish("clock.from", Data::number(from));
            variables.publish("clock.to", Data::number(to));
        }
        time.steer(a.playing.unwrap_or(time.playing()), a.time);
        g.variables().publish("clock.playing", Data::number(f64::from(u8::from(time.playing()))));
        state.machines.send(Msg::Clock { restart: a.time.is_some() });
        Ok(json!({ "playing": time.playing(), "time": time.position(), "section": time.section() }))
    }
}

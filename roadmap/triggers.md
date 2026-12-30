# Triggers

A trigger is an event a node acts on: it happened once, at an instant. The first part shipped.
A pulse param is a level that its one reader takes for one run, a param's `trigger` makes its
move run a signal node, a frame can be an event, and a playhead fires
`<machine>.<playhead>_trigger` each time a state plays. Read `goofi_runtime` (`raise`, `land`),
`goofi_core::Data::as_event`, `goofi_graph::machine` and the `running::`, `machine::` and
`nodes::` situations for what the code says.

## Decisions

- A trigger is a raised param cell, and the one reader of the cell takes it: the next `process`
  of a signal node, one block of the audio thread, one tick of a shader. Nothing is timed.
- The level merges. Two fires before one run are one `true`. This reverses the earlier decision
  of a queue per listener ("once per trigger it was sent"): an engine with a clock of its own
  cannot run once per trigger, and one rule for all three engines was worth more than a count.
  A node that needs the count reads a counter, not a trigger.
- An event is a frame with the `event` meta, never a new slot kind. The gate of a pulse param
  takes it at each read; a value param and a variable's expression read it at rest; no store
  holds it, and a subscriber that comes later reads it at rest.
- A run is asked for, never implied: `autotrigger`, a triggering input, `common.trigger`, or a
  param whose `trigger` is on. The flag is per instance, on the source record.
- A machine says what happened as an event that carries the state's name, so one expression
  fires on every play (`sm('m').p_trigger`) or on one state (`sm('m').p_trigger == 'kick'`).
- An event is one instant, and it is heard by the readers that are there at that instant. A
  node whose build ends after a load does not hear the play of the start state at that load, as
  it does not sound a note at beat 0: nothing waits on a build. A restart of the position plays
  the state again for every reader.
- An event rides the wire every frame rides: one cell, the newest frame. A machine writes its
  bus once per advance, the trigger with the state and last, so a state that came and went
  inside one advance is on neither. A reader slower than two plays reads the later one.
- A gate reads an event twice: as it arrives, and at rest for the level the next rise is
  measured from. The sweep that takes an event is made once more first, so the gate reads the
  event beside what its writer wrote with it, in any order the text names them. An expression
  that keeps state (`gte`) steps at both reads, and one that fails at rest shows that error and
  holds low between the events it can read.
- An input a variable feeds holds an event for the one run that reads it, then its rest.
- A value param reads an event at rest: a value for one state is an attribute of the machine,
  and the trigger carries the state's name and no values. A listener reads the values off the
  bus, which are written before the trigger.
- A raised pulse waits for its reader with no time limit: a node with a required input missing,
  a shader nobody views and an audio node out of the plan take it at their first run.
- A source on a pulse param is a gate on every engine, read by the runtime. An audio pulse
  param is never a plan edge and never a ramp: an audio output or a functional on it raises the
  scalar for one block at its rise. A node that reads the param per sample sees one rise, one
  block long.
- A param told to run its node runs it while it holds a value the node's last run did not read:
  for each move, and for a move made before the flag was turned on. The rule is on what is
  held, so it gives one answer whether an edit and a flag reach the node apart or as one. An
  expression of the time alone (`sin(t)`) moves when a run or a settle reads it, and at no time
  between.
- A view shows what the wire last carried: one open at an event shows it until the next, and
  one opened later, and `variable list`, show the rest.

## Remaining work

1. A machine reads a trigger: `event {name}` and `always` transitions with a `machine event` op
   (`roadmap/state-machine.md`). The op fires an event variable by the path a playhead does.
2. An op and a CLI word that fire an event on a variable. Today only a playhead makes one.
3. A trigger output on a node: a slot whose frame is an event, with the Rust and Python SDK
   form, so a threshold edge (`rising`, `falling`) or a MIDI note is a source too.
4. A trigger per transition and per departure, and one a state's attribute sets. Today the one
   trigger is the play of a state: an arrival, a jump, a reset, a beat of a state with no way
   out, and the load or a restart of the position.
5. The run flag in a declaration and from Python (`ParamDecl`, `goofi.PulseParam(trigger=True)`),
   for a node whose pulse always runs it.
6. The bundle nodes that keep a flag set in `on_pulse` read the level in `process` instead. The
   hook stays for a node that must act at the instant of the fire.
7. Each delivery is observable: a fire counts in `node stats`, and the recorder can arm an
   event stream.

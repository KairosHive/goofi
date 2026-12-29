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

## Open

- An event on a value param reads at rest. A patch that wants "set this param for one run" has
  no form: decide whether that is a pulse param with a value, or not a thing.
- The audio thread takes a pulse at the block. A node that reads the param per sample sees it
  high for one block's length, across the boundary of two blocks. A sample-exact onset is the
  state machine's "exact step onsets" question, not a new one.
- A sparse walk of the machine thread merges the plays inside one advance into one event, named
  by the last state that played. A machine faster than its thread's wakes loses plays to the
  merge, and so does a reader slower than the plays: the wire is latest-wins, so `kick` then
  `snare` before one receive is `snare` alone, and a gate on `== 'kick'` does not rise.
- An event is heard by the readers that exist when it happens. At a load the machines' first
  look and each node's birth are separate threads, so the play of a start state there is heard
  by the nodes that were born first and by no other. A restart of the position is heard by all.
- A variable's feed into a node input (`VariableString`) is a fourth reader of the wire, and it
  holds an event as a level: the node emits the state's name and keeps it. The trigger output
  of remaining work 3 decides what an input does with an event.
- A raised pulse waits for its reader with no time limit: a node with a required input missing,
  a shader nobody views and an audio node out of the plan fire when they first run. An audio
  pulse param whose source is a functional is not taken while the ramp fills its region.
- A view of an event variable that is open at an event shows it until the next one; a view
  opened later, and `variable list`, say the rest value.
- A gate that names an event beside a level reads them in the order the text names them: name
  the event first, or a reader woken between the two frames reads the event beside the old
  level. A gate that fails at rest (`sm('m').p_trigger[0]`) shows its error until the first
  event it can read, and holds low between events. A gate that holds state (`gte`) is stepped
  by both reads of an event.
- A flagged param whose expression moves with no input (`sin(t)`) runs its node each time it is
  read, and a re-sent node reads it once more.
- Whether a trigger carries a payload (the machine's attribute values at the instant) or only
  the state's name, with the listener reading values off the bus as it runs.

# Triggers

A trigger is an event a node acts on: it happened once, at an instant. The first part shipped.
Read `goofi_runtime` (`raise`, `receive`), `goofi_core::Data::as_event`, `goofi_graph::machine`
and the `running::`, `machine::` and `nodes::` situations for what the code says.

## Decisions

- A trigger is a raised pulse param, and its one reader takes it: the next `process` of a signal
  node, one audio block, one shader tick. Fires before that run merge into one, because an
  engine with a clock of its own cannot run once per trigger. This reverses the earlier queue
  per listener. A node that needs the count reads a counter.
- An event is a frame with the `event` meta, on the wire every frame rides: one cell, the newest
  frame. The gate of a pulse param reads it once and then at rest. A value param, a variable,
  the store and a gate bound after it have it at rest. An input takes the frame as it comes, so
  a triggering input runs its node once per event. A reader slower than two events reads the
  later one.
- A run is asked for, never implied: `autotrigger`, a triggering input, `common.trigger`, or a
  param whose `trigger` is on while it holds a value the last run did not read.
- A machine's trigger carries the name of the state that played and no values. The machine
  writes the values on its bus before the trigger, and a listener reads them there.
- A source on a pulse param is a gate the runtime reads, on every engine. An audio pulse param
  is never a plan edge or a ramp: its rise is one block.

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

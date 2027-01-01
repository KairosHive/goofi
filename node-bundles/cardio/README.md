# Cardio

Heart signals: beat-to-beat features of an ECG and a finger PPG, and a simulated person to build a
cardiac patch without a sensor.

## CardiacFeatures

Connect each input directly to its source, `LslIn` or `CardiacSignal`. Do not put a `Buffer` before
it: the filters keep their state from chunk to chunk, and a buffer gives them the same samples again.
`ecg` and `ppg` name the channel by its label or by its position, so one stream with two channels can
feed the two inputs.

`features` comes once for each heartbeat:

| Entry | Unit | Meaning |
| --- | --- | --- |
| `hr` | beats/min | Median of the last 5 clean intervals. |
| `rmssd` | ms | Successive interval differences over `window` seconds. It follows vagal tone and the breath. |
| `ppg_amp` | source units | Pulse peak above its foot. It increases with vasodilation and decreases a few seconds after a sympathetic burst. |
| `pat` | ms | R wave to the steepest rise of the pulse. It increases when the sympathetic drive decreases. |
| `ibi` | ms | The last clean interval. |

`pat` needs the two streams on one clock. Two `LslIn` streams are on one clock. `pat` is measured to
the steepest rise, not to the foot, so it is approximately 100 ms longer than a foot-based value.

### Probes

Connect a `Clock`'s `count` (or `pulse`) to `probe`. Each increase of the value is one probe. Play a
sound or show an event at the same time. 7.5 s after each probe, `response` gives:

| Entry | Meaning |
| --- | --- |
| `decel` | Mean heart rate over the 3 s before the probe, minus the mean over 1–5 s after it, in beats/min. A person who takes the probe in slows the heart (the cardiac orienting response): the value is positive. A drowsy person gives a value near zero. A defensive or effortful reaction gives a negative value. |
| `ppg_change` | Pulse amplitude over 2–7 s after the probe, relative to the 4 s before it, minus one. A value below zero is a vasoconstriction. |

The breath moves the heart rate as much as a probe does. Thus one response is noisy: use a median
over several probes (`Buffer` in `updates`, then `Reduce` with `median`). Use intervals of at least
10 s, so that the window before a probe does not contain the response to the probe before it. A
`Noise` and a `Hold` on the `Clock`'s `rate` make the intervals random, so the person cannot expect
the next probe.

On cardiac tone alone, drowsiness looks like relaxation: the heart slows and the hands become warm.
The response to probes shows the difference.

## CardiacSignal

A synthetic ECG and PPG, `[2, samples]` with the labels `ECG` and `PPG`. Each sample has its time
on the patch clock, as `LslIn` gives each sample its LSL time. The simulated person has three
states:

- `release`, from tense (0) to let go (1). Release slows the heart, increases the respiratory sinus
  arrhythmia, increases the pulse amplitude and makes the pulse arrive later.
- `engagement`, from drowsy (0) to present (1). It sets how much the heart slows after a probe.
  Drowsiness also slows the heart and the breath, and decreases the sympathetic drive.
- `grasps`, the number of sympathetic bursts each minute. Each burst makes the heart faster, the
  pulse smaller and earlier, and decreases in approximately 15 s.

Connect the same `Clock` to its `probe` input and to the `probe` input of `CardiacFeatures`. The
simulated heart then answers each probe. This model is for building and checking a patch. It is not
a model of real physiology.

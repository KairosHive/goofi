use goofi_sdk::audio::goofi_core::SlotType;
use goofi_sdk::audio::{Face, band, hz_of, AudioNode, Block, Lanes, Manifest, OutputDecl, ParamDecl, ParamSpec, SlotDecl, Svf, Tag,
    BLOCK,
};

goofi_sdk::audio::params! {
    GAINS = ParamDecl {
        doc: Some("what each band is worth; an audio reference is one band per channel, and one number opens them all"),
        ..ParamDecl::new("band", "gains", ParamSpec::Num { default: &[1.0], min: 0.0, max: 4.0, int: false, options: &[], face: Face::Plain })
    },
    PITCH = band::PITCH,
    GATE = band::GATE,
    BANDS = ParamDecl {
        doc: Some("how many bands the input is split into, while nothing drives `gains`; a shape that does is as wide as it is"),
        ..ParamDecl::new("band", "bands", ParamSpec::Num { default: &[16.0], min: 2.0, max: 128.0, int: true, options: &[], face: Face::Plain })
    },
    LOW = band::LOW,
    HIGH = band::HIGH,
    Q = band::Q,
    LAYOUT = band::LAYOUT,
}

static INS: &[SlotDecl] =
    &[SlotDecl { name: "input", kind: SlotType::Audio, trigger_process: false, multi: true, required: false }];
static OUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Audio }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Transform],
    doc: "Its input split into bands, each one at its own gain, added back up.\n\
          The half of a vocoder that speaks: `gains` from a `BandFollow` puts that signal's shape \
          on this one, and a shape is as many bands wide as it says, so the two banks cannot \
          disagree about the count. With nothing behind `gains` every band is open, which is a \
          few dB louder than the input rather than equal to it, because neighbouring bands \
          overlap and add. One voice per channel of \
          the input, so a chord goes through as a chord. In `harmonic` the bands stand on the \
          partials of `pitch` and take its voices in turn, so what passes is a chord rather than \
          a spread.",
    inputs: INS,
    outputs: OUTS,
    params: PARAMS,
};

#[derive(Default)]
struct BandFilter {
    rate: f32,
    /// One state-variable filter per band per channel, channel-major.
    svf: Lanes<Svf>,
}

impl AudioNode for BandFilter {
    /// The bands are the gains' axis, never the output's: what leaves is what arrived, per voice.
    fn channels(&self, ins: &[u16], _params: &[f64], outs: usize) -> Vec<u16> {
        vec![ins.first().copied().unwrap_or(1).max(1); outs]
    }

    fn audio_params(&self, _declared: usize) -> usize {
        3
    }

    fn prepare(&mut self, rate: f64) {
        self.rate = rate as f32;
    }

    fn process(&mut self, b: &mut Block<'_>) {
        let rate = self.rate;
        let (low, high) = (b.scalars[P::LOW], b.scalars[P::HIGH]);
        let k = 1.0 / b.scalars[P::Q].max(0.5);
        let (input, gains, pitch) = (&b.ins[0], &b.params[P::GAINS], &b.params[P::PITCH]);
        let gate = &b.params[P::GATE];
        // A shape says how many bands it holds, so a driven bank cannot disagree with its follower.
        let bands = match gains.channels() > 1 {
            true => gains.channels() as usize,
            false => (b.scalars[P::BANDS] as usize).max(1),
        };
        let harmonic = b.scalars[P::LAYOUT] as u8 == 1;
        let out = &mut b.outs[0];
        let width = out.channels() as usize;
        let svfs = self.svf.fit(bands * width);
        for c in 0..width {
            let x = input.chan(c);
            let svfs = &mut svfs[c * bands..(c + 1) * bands];
            let y = out.chan_mut(c);
            y.fill(0.0);
            for band in 0..bands {
                // The bank re-tunes once a block: a note lands on a block edge, and a tan per
                // sample per band buys nothing for it.
                let (volts, voiced) = band::centre(band, bands, harmonic, low, high, pitch, gate);
                let a = Svf::tune(hz_of(volts), k, rate);
                let (svf, gain) = (&mut svfs[band], gains.chan(band));
                for i in 0..BLOCK {
                    let (v1, _) = svf.step(a, x[i]);
                    // `k * v1` is the band at unity, where `Filter`'s own band output peaks at `q`.
                    y[i] += k * v1 * gain[i] * voiced;
                }
            }
        }
    }
}

goofi_sdk::audio::export!(BandFilter, MANIFEST);

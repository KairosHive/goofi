use goofi_sdk::audio::goofi_core::SlotType;
use goofi_sdk::audio::{Face, band, hz_of, AudioNode, Block, Lanes, Manifest, OutputDecl, ParamDecl, ParamSpec, SlotDecl, Svf, Tag,
    BLOCK,
};

goofi_sdk::audio::params! {
    PITCH = band::PITCH,
    GATE = band::GATE,
    BANDS = ParamDecl {
        doc: Some("how many bands leave, one per channel; `BandFilter` needs the same count"),
        ..ParamDecl::new("band", "bands", ParamSpec::Num { default: &[16.0], min: 2.0, max: 128.0, int: true, options: &[], face: Face::Plain })
    },
    LOW = band::LOW,
    HIGH = band::HIGH,
    Q = band::Q,
    ATTACK = ParamDecl {
        doc: Some("seconds to follow a band that gets louder; short keeps the consonants"),
        ..ParamDecl::new("band", "attack", ParamSpec::Num { default: &[0.005], min: 0.0, max: 1.0, int: false, options: &[], face: Face::Plain })
    },
    RELEASE = ParamDecl {
        doc: Some("seconds to follow a band that gets quieter; long smears one word into the next"),
        ..ParamDecl::new("band", "release", ParamSpec::Num { default: &[0.05], min: 0.0, max: 1.0, int: false, options: &[], face: Face::Plain })
    },
    LAYOUT = band::LAYOUT,
}

static INS: &[SlotDecl] =
    &[SlotDecl { name: "input", kind: SlotType::Audio, trigger_process: false, multi: true, required: false }];
static OUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Audio }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Analysis],
    doc: "How loud its input is in each band, one band per channel.\n\
          The half of a vocoder that listens: wire `out` to `BandFilter.gains` and the shape of \
          this signal lands on that one. Every channel of the input is heard as one signal. In \
          `harmonic` the bands stand on the partials of `pitch` and take its voices in turn, so \
          what it measures is a chord rather than a spread.",
    inputs: INS,
    outputs: OUTS,
    params: PARAMS,
};

#[derive(Default)]
struct BandFollow {
    rate: f32,
    svf: Lanes<Svf>,
    level: Lanes<f32>,
}

/// The one-pole step for a time constant; a zero time is a wire.
fn coef(seconds: f32, rate: f32) -> f32 {
    match seconds > 0.0 {
        true => 1.0 - (-1.0 / (seconds * rate)).exp(),
        false => 1.0,
    }
}

impl AudioNode for BandFollow {
    fn channels(&self, _ins: &[u16], params: &[f64], outs: usize) -> Vec<u16> {
        vec![(params[P::BANDS] as u16).max(1); outs]
    }

    fn audio_params(&self, _declared: usize) -> usize {
        2
    }

    fn prepare(&mut self, rate: f64) {
        self.rate = rate as f32;
    }

    fn process(&mut self, b: &mut Block<'_>) {
        let rate = self.rate;
        let (low, high) = (b.scalars[P::LOW], b.scalars[P::HIGH]);
        let k = 1.0 / b.scalars[P::Q].max(0.5);
        let (attack, release) = (coef(b.scalars[P::ATTACK], rate), coef(b.scalars[P::RELEASE], rate));

        let input = &b.ins[0];
        let mut heard = [0.0f32; BLOCK];
        for c in 0..input.channels() as usize {
            let x = input.chan(c);
            for i in 0..BLOCK {
                heard[i] += x[i];
            }
        }

        let (pitch, gate) = (&b.params[P::PITCH], &b.params[P::GATE]);
        let harmonic = b.scalars[P::LAYOUT] as u8 == 1;
        let out = &mut b.outs[0];
        let bands = out.channels() as usize;
        let (svfs, levels) = (self.svf.fit(bands), self.level.fit(bands));
        for band in 0..bands {
            // The bank re-tunes once a block: a note lands on a block edge, and a tan per sample
            // per band buys nothing for it.
            let (volts, voiced) = band::centre(band, bands, harmonic, low, high, pitch, gate);
            let a = Svf::tune(hz_of(volts), k, rate);
            let (svf, level) = (&mut svfs[band], &mut levels[band]);
            let y = out.chan_mut(band);
            for i in 0..BLOCK {
                let (v1, _) = svf.step(a, heard[i]);
                // `k * v1` is the band at unity, where `Filter`'s own band output peaks at `q`.
                let magnitude = (k * v1).abs();
                *level += (magnitude - *level) * if magnitude > *level { attack } else { release };
                y[i] = *level * voiced;
            }
        }
    }
}

goofi_sdk::audio::export!(BandFollow, MANIFEST);

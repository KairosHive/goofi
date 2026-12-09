//! Resample: halves the rate of the last axis with `rubato` (a synchronous FFT resampler): a
//! dependency that the runtime library does not hold, whose own dependencies (realfft, rustfft,
//! num-complex, num-integer, num-traits) it all holds.
use goofi_core::{stream, Data, SlotType};
use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, Params, SlotDecl, Tag};
use rubato::{FftFixedInOut, Resampler};

#[derive(Default)]
struct Resample {
    fft: Option<FftFixedInOut<f32>>,
}

impl Node for Resample {
    fn process(&mut self, inp: &Inputs<'_>, out: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult {
        let d = inp.get("input").ok_or("`input` is required")?;
        let a = d.assert_ndims().at_least(1)?;
        let sfreq = d.meta().sfreq().ok_or("no sfreq")? as usize;
        let dim = a.shape().len() - 1;
        let lanes = stream::lanes(a.shape(), dim, a.as_bytes());
        let n = a.shape()[dim];
        if self.fft.as_ref().is_none_or(|f| f.nbr_channels() != lanes.len() || f.input_frames_next() != n) {
            self.fft = Some(FftFixedInOut::<f32>::new(sfreq, sfreq / 2, n, lanes.len()).map_err(|e| e.to_string())?);
        }
        let fft = self.fft.as_mut().expect("made above");
        if fft.input_frames_next() != n {
            return Err(format!("the resampler takes {} frames, not {n}", fft.input_frames_next()).into());
        }
        let halved = fft.process(&lanes, None).map_err(|e| e.to_string())?;
        let mut shape = a.shape().to_vec();
        shape[dim] = halved.first().map_or(0, Vec::len);
        out.set("out", Data::array_f32(shape.clone(), stream::unlanes(&shape, dim, &halved), d.meta().clone().with_sfreq(Some((sfreq / 2) as f64)))?);
        Ok(())
    }
}

static INPUTS: &[SlotDecl] = &[SlotDecl { name: "input", kind: SlotType::Array, trigger_process: true, multi: false, required: true }];
static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Array }];
static MANIFEST: Manifest = Manifest { tags: &[Tag::Control], doc: "Halves the rate with rubato.", inputs: INPUTS, outputs: OUTPUTS, params: &[], producer: false };

goofi_sdk::signal::export!(Resample, MANIFEST);

//! BiquadDep: a causal low-pass over the last axis, by the `biquad` crate: a dependency that the
//! runtime library does not hold, which itself depends on `num-traits`, which it does.
use biquad::{Biquad, Coefficients, DirectForm2Transposed, ToHertz, Type, Q_BUTTERWORTH_F32};
use goofi_core::{stream, Data, SlotType};
use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, Params, SlotDecl, Tag};

#[derive(Default)]
struct BiquadDep {
    lanes: Vec<DirectForm2Transposed<f32>>,
}

impl Node for BiquadDep {
    fn process(&mut self, inp: &Inputs<'_>, out: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult {
        let d = inp.get("input").ok_or("`input` is required")?;
        let a = d.assert_ndims().at_least(1)?;
        let sfreq = d.meta().sfreq().ok_or("no sfreq")? as f32;
        let dim = a.shape().len() - 1;
        let lanes = stream::lanes(a.shape(), dim, a.as_bytes());
        if self.lanes.len() != lanes.len() {
            let c = Coefficients::<f32>::from_params(Type::LowPass, sfreq.hz(), 20.0.hz(), Q_BUTTERWORTH_F32).map_err(|e| format!("{e:?}"))?;
            self.lanes = vec![DirectForm2Transposed::<f32>::new(c); lanes.len()];
        }
        let filtered: Vec<Vec<f32>> = lanes.iter().zip(&mut self.lanes).map(|(lane, f)| lane.iter().map(|x| f.run(*x)).collect()).collect();
        out.set("out", Data::array_f32(a.shape().to_vec(), stream::unlanes(a.shape(), dim, &filtered), d.meta().clone())?);
        Ok(())
    }
}

static INPUTS: &[SlotDecl] = &[SlotDecl { name: "input", kind: SlotType::Array, trigger_process: true, multi: false, required: true }];
static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Array }];
static MANIFEST: Manifest = Manifest { tags: &[Tag::Control], doc: "A low-pass by the biquad crate.", inputs: INPUTS, outputs: OUTPUTS, params: &[], producer: false };

goofi_sdk::signal::export!(BiquadDep, MANIFEST);

//! GraphicsIn — a texture as numbers. A tap reads a frame back at the size its readers draw, and
//! nothing else in the patch asks for pixels, so the whole render lands here: `size` is what
//! keeps a 4K frame from becoming four million numbers the rest of the patch has to carry.

use goofi_core::reduce::{note_reduced, origin_of};
use goofi_core::{Data, Meta, SlotType};
use goofi_sdk::signal::{Face, Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, Params, ParamSpec, SlotDecl, Tag};

/// Rec. 709 luminance, over R, G and B.
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

#[derive(Default)]
struct GraphicsIn;

impl Node for GraphicsIn {
    fn process(
        &mut self,
        inp: &Inputs<'_>,
        out: &mut Outputs<'_>,
        _c: &mut NodeCtx,
        p: &Params<'_>,
    ) -> NodeResult {
        let d = inp.get("input").ok_or("`input` is required")?;
        let whole = d.as_texture()?.pixels()?;
        // Both picture axes to the same bound, so a shrunk frame keeps the shape it had. The cut
        // comes before any number is made: a frame nothing cuts crosses as the texture's own pixels.
        let size = p.i64("graphics", "size").unwrap_or(256).clamp(0, 16384) as usize;
        let cut = whole.within(size);
        let axes = [(0, whole.height, cut.height), (1, whole.width, cut.width)];
        let noted: Vec<_> = axes.iter().filter(|(_, was, is)| is < was).map(|(dim, was, _)| (*dim, origin_of(d.meta(), *dim, *was as usize))).collect();
        let mut meta = d.meta().clone();
        note_reduced(&mut meta, &noted);
        let numbers = cut.to_array(meta)?;
        let mode = p.str("graphics", "mode").unwrap_or("pixels");
        if mode == "pixels" {
            out.set("out", numbers);
            return Ok(());
        }
        let (h, w, c) = (cut.height as usize, cut.width as usize, cut.format.channels());
        // Every reduction below is over brightness, so the channel axis is spent and its labels
        // with it; the picture axes keep the note that says what they were rendered from.
        let values: Vec<f32> = numbers.as_array()?.values().collect();
        let gray: Vec<f32> = values.chunks_exact(c).map(|texel| LUMA.iter().zip(texel).map(|(weight, v)| weight * v).sum()).collect();
        let (shape, values) = match mode {
            "rows" => (vec![h], (0..h).map(|y| gray[y * w..(y + 1) * w].iter().sum::<f32>() / w as f32).collect()),
            "columns" => {
                (vec![w], (0..w).map(|x| (0..h).map(|y| gray[y * w + x]).sum::<f32>() / h as f32).collect())
            }
            _ => (vec![h, w], gray),
        };
        let mut meta = Meta::new();
        note_reduced(&mut meta, &noted);
        let buf: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        out.set("out", Data::array_f32(shape, buf, meta)?);
        Ok(())
    }
}

static PARAMS: &[ParamDecl] = &[
    ParamDecl {
        doc: Some(
            "The texels as they came, their brightness, or the profile that brightness draws \
             down the frame or across it.",
        ),
        ..ParamDecl::new("graphics", "mode", ParamSpec::Str { default: "pixels", options: &["pixels", "gray", "rows", "columns"], refresh: false, })
    },
    ParamDecl {
        doc: Some(
            "The most texels either picture axis keeps, evenly spaced. Zero takes the frame as it \
             was rendered, which is every texel of it.",
        ),
        ..ParamDecl::new("graphics", "size", ParamSpec::Num { default: &[256.0], min: 0.0, max: 16384.0, int: true, options: &[], face: Face::Plain })
    },
];
static INPUTS: &[SlotDecl] =
    &[SlotDecl { name: "input", kind: SlotType::Texture, trigger_process: true, multi: false, required: true }];
static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Array }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Transform],
    doc: "The graphics plane crossing into the signal plane.\n\
          A render is more numbers than the rest of a patch wants to carry, so `size` bounds each \
          picture axis and the frame still says what it was rendered from. `mode` is what a \
          picture is usually wanted for: its texels, its brightness, or the profile that \
          brightness draws across the frame or down it.",
    inputs: INPUTS,
    outputs: OUTPUTS,
    params: PARAMS,
    producer: false,
};

goofi_sdk::signal::export!(GraphicsIn, MANIFEST);

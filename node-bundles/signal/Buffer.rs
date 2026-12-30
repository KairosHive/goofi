//! Buffer — a rolling window along one axis, one window per position along the other axes.
//! An axis past the rank is a new trailing one, and each frame is one entry along it.

use goofi_core::{resolve_axis, Axes, Axis, Coord, Data, SlotType};
use goofi_sdk::signal::{Face, Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, Params, ParamSpec, SlotDecl, Tag};

#[derive(Default)]
struct Buffer {
    /// One window per position along the axes OUTSIDE the buffered one, as raw f32-LE bytes.
    windows: Vec<std::collections::VecDeque<u8>>,
    /// The shape the windows were filled from, with the buffered axis set to 0.
    layout: Vec<usize>,
    /// The coords of the newest entries along the buffered axis, back to the last frame without.
    coords: std::collections::VecDeque<Coord>,
    /// The labels of the frame before: an axis outside the buffered one must hold them to keep them.
    before: Axes,
}

impl Node for Buffer {
    fn process(
        &mut self,
        inp: &Inputs<'_>,
        out: &mut Outputs<'_>,
        _c: &mut NodeCtx,
        p: &Params<'_>,
    ) -> NodeResult {
        let d = inp.get("input").ok_or("`input` is required")?;
        let unit = p.str("buffer", "unit").unwrap_or("seconds");
        let size = goofi_core::stream::window_count(p.f64("buffer", "size").unwrap_or(2.0), unit, d.meta())?.max(1);
        let a = d.assert_ndims().at_least(1)?;
        let along = if matches!(unit, "updates" | "seconds (ufreq)") {
            a.shape().len() as i64
        } else {
            p.i64("buffer", "axis").unwrap_or(-1)
        };
        if along >= 255 { return Err("buffer axis must be less than 255".into()); }
        let mut shape = a.shape().to_vec();
        if along >= 0 {
            shape.resize(shape.len().max(along as usize + 1), 1);
        }
        let axis = resolve_axis(along, shape.len())?;

        let stride: usize = shape[axis + 1..].iter().product::<usize>() * 4;
        let outer: usize = shape[..axis].iter().product();
        let block = shape[axis] * stride;

        let mut layout = shape.to_vec();
        layout[axis] = 0;
        if layout != self.layout {
            self.windows = vec![Default::default(); outer];
            self.layout = layout;
            self.coords.clear();
            self.before = d.meta().channels().clone();
        }

        if stride == 0 { return Err("buffer needs nonempty dimensions outside its axis".into()); }
        let cap = size.checked_mul(stride).filter(|n| *n <= isize::MAX as usize)
            .ok_or("buffer size exceeds the supported allocation")?;
        let src = a.as_bytes();
        for (o, window) in self.windows.iter_mut().enumerate() {
            window.extend(&src[o * block..(o + 1) * block]);
            if window.len() > cap {
                window.drain(..window.len() - cap);
            }
        }

        // An entry's coord rolls with it; after a frame without coords the count falls short.
        match d.meta().channels().get(axis).and_then(|x| x.coords.as_ref()) {
            Some(new) => self.coords.extend(new.iter().cloned()),
            None => self.coords.clear(),
        }
        if self.coords.len() > size {
            self.coords.drain(..self.coords.len() - size);
        }

        let kept = self.windows.first().map_or(0, |w| w.len() / stride);
        let mut buf = Vec::with_capacity(outer * kept * stride);
        for window in &self.windows {
            let (old, new) = window.as_slices();
            buf.extend_from_slice(old);
            buf.extend_from_slice(new);
        }

        let mut shape_out = shape.clone();
        shape_out[axis] = kept;
        // The buffered axis is labeled only while every entry in the window has its coord. Another
        // axis is one for all entries: it is labeled only while its coords hold from frame to frame.
        let mut meta = d.meta().clone();
        let last = std::mem::replace(&mut self.before, meta.channels().clone());
        let coords_of = |axes: &Axes, dim: usize| axes.get(dim).and_then(|x| x.coords.clone());
        let mut axes = meta.channels().clone();
        for dim in 0..axes.0.len() {
            if dim != axis && coords_of(&axes, dim) != coords_of(&last, dim) {
                axes = axes.with(dim, Axis::default());
            }
        }
        if kept > 0 && self.coords.len() == kept {
            axes = axes.with(axis, Axis::coords(self.coords.iter().cloned().collect::<Vec<_>>()));
        } else if axes.get(axis).is_some_and(|x| !x.is_empty()) {
            axes = axes.with(axis, Axis::default());
        }
        meta.set_channels(axes);
        out.set("out", Data::array_f32(shape_out, buf, meta)?);
        Ok(())
    }
}

static PARAMS: &[ParamDecl] = &[
    ParamDecl {
        doc: Some("Seconds uses sfreq, or ufreq if no sample rate is set, along the selected axis. Updates and seconds (ufreq) stack whole frames on a new trailing axis."),
        ..ParamDecl::new("buffer", "unit", ParamSpec::Str { default: "seconds", options: &["seconds", "samples", "seconds (ufreq)", "updates"], refresh: false })
    },
    ParamDecl {
        doc: Some("How much recent data to keep, in the selected unit."),
        ..ParamDecl::new("buffer", "size", ParamSpec::Num { default: &[2.0], min: 0.001, max: 60.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some(
            "Which axis to roll along, negative from the end. -1 is time, the default and the \
             one a signal is usually buffered over; -2 is channels. An axis past the rank is a \
             new one, so a 1-D frame buffered along axis 1 becomes channels by time.",
        ),
        ..ParamDecl::new("buffer", "axis", ParamSpec::Num { default: &[-1.0], min: -8.0, max: 7.0, int: true, options: &[-2, -1, 0, 1, 2], face: Face::Plain })
    },
];
static INPUTS: &[SlotDecl] = &[SlotDecl {
    name: "input",
    kind: SlotType::Array,
    trigger_process: true,
    multi: false,
    required: true,
}];
static OUTPUTS: &[OutputDecl] = &[OutputDecl {
    name: "out",
    kind: SlotType::Array,
}];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Transform],
    doc: "A rolling window along one axis.\n\
          Keeps the most recent `size` entries; an axis past the rank is a new one.",
    inputs: INPUTS,
    outputs: OUTPUTS,
    params: PARAMS,
    producer: false,
};

goofi_sdk::signal::export!(Buffer, MANIFEST);

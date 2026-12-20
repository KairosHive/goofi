//! What a node type can reach beyond its own inputs and params, as the guest door asks it: a
//! `pure` type computes from its inputs and params alone, and touches no file, socket, device,
//! interpreter or output of the host's. Only a pure type is a guest's to add, remove or rewire into.
//!
//! The list is a REVIEWED table of shipped types, read from their source (roadmap/sharing.md,
//! Table C). A type it does not name is not pure: a workspace or custom node is the host's code,
//! a plugin's is native code, and a type shipped later is pure only once someone reads it.

use goofi_graph::{Graph, Origin, Uid};

use crate::AppState;

/// The shipped types that are pure, by qualified name.
pub static PURE: &[&str] = &[
    // signal: `Text` runs Python only in expression mode, which a guest never writes
    "signal:Attractor", "signal:AudioIn", "signal:Autocorrelation", "signal:BioColors", "signal:BioElements",
    "signal:Boolean", "signal:Branching", "signal:Buffer", "signal:Clock", "signal:Connectivity",
    "signal:Constant", "signal:Cycle", "signal:Delay", "signal:DetrendedFluctuation", "signal:EEGReference",
    "signal:EegPowerBands", "signal:EegPreprocess", "signal:Eigen", "signal:Emd", "signal:EuclidRhythm",
    "signal:Fft", "signal:Filter", "signal:Flow", "signal:FmSignal", "signal:Format", "signal:FractalDimension",
    "signal:FreqShift", "signal:FromJson", "signal:Function", "signal:GeometryBlend", "signal:GeometryMetrics",
    "signal:GeometryView", "signal:GraphMetrics", "signal:GraphicsIn", "signal:HarmonicGeometry",
    "signal:HarmonicModes", "signal:HarmonicMorph", "signal:HarmonicObservatory", "signal:HarmonicSpectrum",
    "signal:HarmonicTransport", "signal:HarmonicVoices", "signal:Harmonicity", "signal:Hilbert",
    "signal:Hjorth", "signal:Hold", "signal:Hopfield", "signal:Join", "signal:Kuramoto", "signal:LFO",
    "signal:LempelZiv", "signal:Math", "signal:Meta", "signal:MicrotonalKeys", "signal:Morph",
    "signal:NeuralMass", "signal:Noise", "signal:Normalize", "signal:NullArray", "signal:NullString",
    "signal:NullTable", "signal:Operation", "signal:Oscillator", "signal:PaletteView", "signal:Peaks",
    "signal:PermutationEntropy", "signal:Physarum", "signal:Polyrhythm", "signal:Population", "signal:Psd",
    "signal:Quantize", "signal:Quantum", "signal:RandomMap", "signal:RatioSequence", "signal:Readout",
    "signal:Reduce", "signal:ReinforcementLearning", "signal:Resample", "signal:Reservoir", "signal:Reshape",
    "signal:RhythmPlayer", "signal:SampleEntropy", "signal:ScaleForaging", "signal:Select", "signal:Smoothing",
    "signal:Specparam", "signal:SpectralEntropy", "signal:Spiking", "signal:Splice", "signal:SvdEntropy",
    "signal:Swarm", "signal:Switch", "signal:Table", "signal:TableNormalize", "signal:TableSelect",
    "signal:Text", "signal:TextureTransfer", "signal:Threshold", "signal:TimbreControls", "signal:ToJson",
    "signal:Tuning", "signal:TuningMatrix", "signal:TuningReduction", "signal:VariableArray",
    "signal:VariableString", "signal:VariableTexture", "signal:Vectorize", "signal:Wavelet",
    "signal:WaveletLeaders", "signal:ZeroCrossings",
    // audio: every shipped one but the device doors, in and out
    "audio:BandFilter", "audio:BandFollow", "audio:BioFilter", "audio:Delay", "audio:Env", "audio:Feedback",
    "audio:Filter", "audio:FreqShift", "audio:Gain", "audio:GraphicsIn", "audio:Limiter", "audio:Mixdown",
    "audio:Noise", "audio:Null", "audio:Osc", "audio:Quantize", "audio:Reverb", "audio:SignalIn", "audio:Slew",
    "audio:Variable",
    // graphics: every shipped shader but `Window`, and the camera, depth, NDI and video doors
    "graphics:Attractor", "graphics:AudioIn", "graphics:Blur", "graphics:Boolean", "graphics:Branching",
    "graphics:ColorMap", "graphics:Composite", "graphics:Constant", "graphics:Displace", "graphics:Edge",
    "graphics:Elementary", "graphics:Feedback", "graphics:FluidPigments", "graphics:FractalJewelry",
    "graphics:GeometryRender", "graphics:Gradient", "graphics:HarmonicChladni", "graphics:HarmonicFlow",
    "graphics:HarmonicInk", "graphics:HarmonicLissajous", "graphics:HarmonicRelief", "graphics:Hopfield",
    "graphics:Ising", "graphics:Kuramoto", "graphics:Lenia", "graphics:Level", "graphics:Life",
    "graphics:Lookup", "graphics:Lut3D", "graphics:Math", "graphics:NeuralCA", "graphics:Noise",
    "graphics:Physarum", "graphics:Quantum", "graphics:Reaction", "graphics:Reservoir", "graphics:RibbonSpace",
    "graphics:Sandpile", "graphics:Shade", "graphics:Shape", "graphics:SignalIn", "graphics:Skeleton",
    "graphics:Spiking", "graphics:Swarm", "graphics:Tessellate", "graphics:ThoughtField", "graphics:Threshold",
    "graphics:TimeWarpFbm", "graphics:Transform", "graphics:Upscale", "graphics:Wave",
];

/// The shipped types that reach past the patch, as read: a file, a device, a socket, a model's
/// weights, another process, a window. Every shipped type is in this list or in [`PURE`], and a
/// type shipped later is read before it joins either.
pub static REACHES: &[&str] = &[
    "signal:AdaptiveMask", "signal:Agent", "signal:ArrayPlayback", "signal:ColorLut", "signal:DINO",
    "signal:Decision", "signal:Decoder", "signal:DinoDecode", "signal:EegPlayback", "signal:FluxRt",
    "signal:ImageFile", "signal:LLM", "signal:LslIn", "signal:LslOut", "signal:MaterialEncoder",
    "signal:MaterialSpace", "signal:MidiOut", "signal:NdiOut", "signal:Objects", "signal:Onnx", "signal:OscIn",
    "signal:OscOut", "signal:PoseEstimation", "signal:PromptMask", "signal:RealEsrgan", "signal:Segment",
    "signal:SpaceDraw", "signal:SpeechToText", "signal:StringPlayback", "signal:TablePlayback",
    "signal:TextToSpeech", "signal:VitalPreset", "signal:VoiceAgent", "signal:WebrtcIn", "signal:WebrtcOut",
    "signal:WebsocketIn", "signal:WebsocketOut", "signal:Weights",
    "audio:AudioIn", "audio:AudioOut", "audio:AudioPlayback", "audio:MidiIn",
    "graphics:Camera", "graphics:Depth", "graphics:NdiIn", "graphics:VideoFile", "graphics:Window",
];

/// The shipped types a guest may not touch at all, not even their knobs: what they send leaves
/// the host's machine, or speaks for its owner — its speakers and screen, its network, its agents
/// and the accounts they spend.
pub static HOST_ONLY: &[&str] = &[
    "audio:AudioOut", "graphics:Window", "graphics:NdiIn", "signal:NdiOut", "signal:OscOut", "signal:WebsocketOut",
    "signal:LslOut", "signal:MidiOut", "signal:WebrtcOut", "signal:TextToSpeech", "signal:Agent",
    "signal:VoiceAgent", "signal:LLM", "signal:Decision", "signal:VitalPreset",
];

/// What a guest may do with a node, by what its type reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Computes from its inputs and params alone: a guest's to add, wire, tune and remove.
    Pure,
    /// A plugin binary — a VST3 class, the patch's own or installed on the host: native code a
    /// guest plays, by its knobs and by what it wires into it, and neither adds nor removes.
    Instrument,
    /// Reaches a file, a device, a socket or a process of the host's: a guest turns its knobs.
    Reaches,
    /// What it sends leaves the host's machine or speaks for its owner: the host's alone.
    HostOnly,
    /// Pure, but what it makes reaches a node that speaks for the host (see [`steered`]): a guest
    /// turns its knobs, and neither rewrites, rewires nor removes it.
    Steered,
}

impl Reach {
    /// Whether a guest may set this node's numbers, switches and choices.
    pub fn knobs(self) -> bool {
        self != Reach::HostOnly
    }

    /// Whether a guest may wire into it, or take a wire into it away.
    pub fn inputs(self) -> bool {
        matches!(self, Reach::Pure | Reach::Instrument)
    }

    /// Why a guest may not do more with it, as a refusal ends.
    pub fn why(self) -> &'static str {
        match self {
            Reach::Steered => "it feeds what speaks for the host (an agent, a model, the network)",
            _ => "it reaches the host's machine",
        }
    }
}

/// The folders the shipped bundles were laid into: what a shipped type's [`Origin::Root`] names.
fn shipped_bundles() -> Vec<String> {
    let mut names: Vec<String> = crate::SHIPPED_SOURCES.iter().filter_map(|(rel, _)| rel.split('/').next()).map(str::to_string).collect();
    names.sort();
    names.dedup();
    names
}

/// What `ty` (qualified) reaches, as this instance resolves it. A shipped name the patch's own
/// workspace, the private library, a plugin package or an `--extra-nodes` folder overrides is that
/// folder's code, and reaches; a workspace shader is pure unless it opens a window.
pub fn reach_type(state: &AppState, g: &Graph, ty: &str) -> Reach {
    let listed = || match () {
        _ if PURE.contains(&ty) => Reach::Pure,
        _ if HOST_ONLY.contains(&ty) => Reach::HostOnly,
        _ => Reach::Reaches,
    };
    match g.origin(ty) {
        Some(Origin::Root(bundle)) => {
            // A plugin package, or an `--extra-nodes` folder, spelled like a shipped bundle is not one.
            let named = |n: &std::ffi::OsStr| n.to_string_lossy() == **bundle;
            let extra = state.roots.iter().filter(|r| r.file_name().is_some_and(named)).count() > 1;
            let plugin = state.plugins.node_roots().any(|(_, o)| o == Origin::Root(bundle.clone()));
            if shipped_bundles().contains(bundle) && !extra && !plugin {
                listed()
            } else if HOST_ONLY.contains(&ty) {
                Reach::HostOnly
            } else {
                Reach::Reaches
            }
        }
        Some(Origin::Patch) if workspace_shader(state, ty) => Reach::Pure,
        // A plugin binary the patch carries, or one installed here: an instrument.
        Some(Origin::Patch | Origin::Plugin) if g.hosts_plugin(ty) => Reach::Instrument,
        Some(Origin::Patch | Origin::Custom) => Reach::Reaches,
        // An engine's own find that hosts no plugin binary is the engine's code, read nowhere.
        Some(Origin::Plugin) => Reach::Reaches,
        // Compiled into this binary: what the table says.
        None => listed(),
    }
}

/// Whether `ty` is a shader in the patch's own workspace that opens no window, and the only file of
/// that name there: a WGSL stage runs on the GPU and reaches nothing else.
fn workspace_shader(state: &AppState, ty: &str) -> bool {
    let Some(name) = ty.strip_prefix("graphics:") else { return false };
    let folder = state.mount().join(goofi_core::node::folder_of("graphics"));
    let Ok(entries) = std::fs::read_dir(&folder) else { return false };
    let same_stem: Vec<_> = entries.flatten().map(|e| e.path()).filter(|p| p.file_stem().is_some_and(|s| s == name)).collect();
    if same_stem.len() != 1 || same_stem[0].extension().is_none_or(|e| e != "wgsl") {
        return false;
    }
    let Ok(source) = std::fs::read_to_string(&same_stem[0]) else { return false };
    let Some(start) = source.find("/*") else { return false };
    let Some(end) = source[start + 2..].find("*/") else { return false };
    let Some(json) = source[start + 2..start + 2 + end].trim_start().strip_prefix("goofi") else { return false };
    goofi_core::node::parse_introspection(json.trim()).is_ok_and(|intro| !intro.window)
}

/// What the node at `uid` reaches. A facade or a port is pure: it holds no code of its own.
pub fn reach_node(state: &AppState, g: &Graph, uid: Uid) -> Reach {
    // What the host keeps from guests, a guest does not touch: not a knob, not a wire into it.
    if g.hidden(uid) {
        return Reach::HostOnly;
    }
    match g.node_type(uid) {
        Some(ty) if g.is_leaf(uid) => reach_type(state, g, &ty),
        _ => Reach::Pure,
    }
}

/// The host-only types whose output is the host's own media — its speakers, its screen, its MIDI
/// gear — and which a jam plays through: what feeds them stays a guest's to shape.
pub static MEDIA: &[&str] = &["audio:AudioOut", "graphics:Window", "graphics:NdiIn", "signal:MidiOut"];

/// Whether the node at `uid` speaks for the host: it sends to the network, drives an agent or a
/// model on the host's account, or is the host's own code, whose reach no one has read.
fn speaks(state: &AppState, g: &Graph, uid: Uid) -> bool {
    let Some(ty) = g.node_type(uid).filter(|_| g.is_leaf(uid)) else { return false };
    match reach_type(state, g, &ty) {
        Reach::HostOnly => !MEDIA.contains(&ty.as_str()),
        Reach::Reaches => !REACHES.contains(&ty.as_str()),
        _ => false,
    }
}

/// What feeds the nodes that speak for the host, read off the patch as it stands.
#[derive(Default)]
pub struct Steered {
    /// Every node whose output, by a wire or an expression, reaches one that speaks.
    pub nodes: std::collections::HashSet<Uid>,
    /// Whether what speaks reads a variable or a machine, which a guest then leaves alone.
    pub shared: bool,
}

/// What reaches the host's speaking nodes: walked back from each, over wires, the references its
/// params' expressions make, and through sub-patches whole. When the walk reads a variable or a
/// machine, every node a variable's, machine's or track's expression reads joins it.
pub fn steered(state: &AppState, g: &Graph) -> Steered {
    use goofi_graph::expr_rewrite::{rewrite, rewrite_machine, Target};
    let all = g.all_uids();
    let mut todo: Vec<Uid> = all.iter().copied().filter(|u| speaks(state, g, *u)).collect();
    let mut out = Steered::default();
    if todo.is_empty() {
        return out;
    }
    let links = g.links_view();
    let targets = |site: goofi_graph::ExprSite, text: &str| -> Vec<Target> {
        let parsed = match site {
            goofi_graph::ExprSite::Machine => rewrite_machine(text),
            _ => rewrite(text),
        };
        parsed.map(|(_, refs)| refs.into_iter().map(|r| r.target).collect()).unwrap_or_default()
    };
    let mut widened = false;
    loop {
        while let Some(u) = todo.pop() {
            if !out.nodes.insert(u) {
                continue;
            }
            todo.extend(links.iter().filter(|l| l.node_in == u).map(|l| l.node_out));
            if g.is_facade(u) {
                todo.extend(all.iter().copied().filter(|m| g.scope_of(*m) == Some(u)));
            } else if !g.is_leaf(u) {
                // A port: what feeds it is what feeds the sub-patch it sits in.
                todo.extend(g.scope_of(u));
            }
            // A feed reads a variable by name, with no expression: the variables are the host's.
            if !g.feed_names(u).is_empty() {
                out.shared = true;
            }
            for (_, _, source) in g.param_sources(u) {
                for t in targets(goofi_graph::ExprSite::Param, &source.expression) {
                    match t {
                        Target::Node { name, .. } | Target::NodeParam { name, .. } => todo.extend(g.resolve_ref(&name)),
                        Target::MeOut { .. } | Target::MeParam { .. } => {}
                        _ => out.shared = true,
                    }
                }
            }
        }
        if !out.shared || widened {
            return out;
        }
        widened = true;
        for (site, text) in g.expression_texts() {
            if site == goofi_graph::ExprSite::Param {
                continue;
            }
            for t in targets(site, &text) {
                if let Target::Node { name, .. } | Target::NodeParam { name, .. } = t {
                    todo.extend(g.resolve_ref(&name));
                }
            }
        }
    }
}

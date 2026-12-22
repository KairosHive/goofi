//! The call a node answers across a process boundary: `[now]` then a codec request, and
//! the response. Hosted Rust and subprocess Python children speak exactly this.

use std::borrow::Cow;
use std::sync::Arc;

use goofi_core::node::ParamGroups;
use goofi_core::Data;

use crate::{decode_at, decode_owned, encode_into, encoded_len, packed, u16_of, u32_of, Cursor, EncodeError, Out, Segments};

/// A call frame as the child reads it: `[f64 now LE]`, then the request, which says what it asks.
pub fn split_call(frame: &[u8]) -> Result<(f64, &[u8]), String> {
    let (now, request) = frame.split_first_chunk::<8>().ok_or("a call with no clock")?;
    Ok((f64::from_le_bytes(*now), request))
}

/// The request a node's last call is: the child releases what it holds, answers, and exits.
pub const STOP: &[u8] = &[5];

/// Whether `request` is the [`STOP`] one.
pub fn is_stop(request: &[&[u8]]) -> bool {
    request.first().and_then(|run| run.first()) == Some(&STOP[0])
}

/// The reply to a request that answers nothing.
pub fn done() -> Vec<u8> {
    let mut out = Vec::new();
    encode_response(&[], &[], &mut out).expect("an empty response encodes");
    out
}

/// The slot entries of a run request: `(slot, source, frame)`, the source empty on a single slot.
pub type SourcedSlots = Vec<(String, String, Data)>;

/// One named slot's head: `[u16 name_len][name][u16 src_len][src][u32 frame_len]`.
fn slot_head(name: &str, source: &str, frame_len: usize) -> Result<Vec<u8>, EncodeError> {
    let mut out = Vec::with_capacity(8 + name.len() + source.len());
    for (what, text) in [("slot name", name), ("slot source", source)] {
        out.extend_from_slice(&u16_of(what, text.len())?);
        out.extend_from_slice(text.as_bytes());
    }
    out.extend_from_slice(&u32_of("slot frame", frame_len)?);
    Ok(out)
}

fn read_slot_head<'a>(cur: &mut Cursor<'_, 'a>) -> std::result::Result<(String, String, usize), String> {
    let nlen = cur.u16("slot name length")?;
    let name = std::str::from_utf8(cur.take(nlen, "slot name")?).map_err(|e| e.to_string())?.to_string();
    let slen = cur.u16("slot source length")?;
    let source = std::str::from_utf8(cur.take(slen, "slot source")?).map_err(|e| e.to_string())?.to_string();
    let flen = cur.u32("slot frame length")?;
    Ok((name, source, flen))
}

/// Decode the named-slot list written by [`encode_request`], each frame copied out of the request.
fn decode_slots(cur: &mut Cursor<'_, '_>) -> std::result::Result<SourcedSlots, String> {
    let n = cur.u16("slot count")?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let (name, source, flen) = read_slot_head(cur)?;
        let data = decode_owned(cur.gather(flen, "slot frame")?)?;
        out.push((name, source, data));
    }
    Ok(out)
}

/// A decoded request. The params cross ONCE, on the setup, and then only as the one that moved:
/// the child keeps the map, so a ⟳ and a pulse carry no params at all, and a tick only the pulse
/// params it reads true, by group and name.
pub enum Request {
    Setup { params: ParamGroups },
    Process { slots: SourcedSlots, raised: Vec<(String, String)> },
    Param { group: String, name: String, value: goofi_core::Param },
    Refresh { group: String, name: String },
    Pulse { group: String, name: String },
    Stop,
}

/// Encode a setup request: `[3][params msgpack]` — the whole map the child seeds from.
pub fn encode_setup_request(params: &ParamGroups) -> Result<Vec<u8>, EncodeError> {
    tagged(3, "params", params)
}

/// Encode a tick request: `[0][u16 n]` then n × `[u16 name_len][name][u16 src_len][src]
/// [u32 frame_len][GOOF frame]`; `src` is the `node.slot` a multi-slot frame came from, else empty.
/// Then `[u16 m]` and m × `[u16 len][group][u16 len][name]`: the pulse params raised for this call.
/// The request is runs of copied bytes around samples handed on by reference.
pub fn encode_request<'a>(slots: &[(&str, &str, &'a Data)], raised: &[(&str, &str)]) -> Result<Vec<Cow<'a, [u8]>>, EncodeError> {
    let count = u16_of("slot count", slots.len())?;
    let mut heads = Vec::with_capacity(slots.len());
    for (name, source, d) in slots {
        heads.push(slot_head(name, source, encoded_len(d)?)?);
    }
    let mut out = Segments::default();
    out.put(&[0u8]);
    out.put(&count);
    for (head, (_, _, d)) in heads.iter().zip(slots) {
        out.put(head);
        encode_into(d, &mut out)?;
    }
    out.put(&u16_of("raised count", raised.len())?);
    for text in raised.iter().flat_map(|(group, name)| [group, name]) {
        out.put(&u16_of("param key", text.len())?);
        out.put(text.as_bytes());
    }
    Ok(out.finish())
}

/// Encode one moved param: `[4][(group, name, Param) msgpack]`.
pub fn encode_param_request(group: &str, name: &str, value: &goofi_core::Param) -> Result<Vec<u8>, EncodeError> {
    tagged(4, "param", &(group, name, value))
}

/// Encode a refresh request: `[1][(group, name) msgpack]`.
pub fn encode_refresh_request(group: &str, name: &str) -> Result<Vec<u8>, EncodeError> {
    tagged(1, "param key", &(group, name))
}

/// Encode a pulse request: `[2][(group, name) msgpack]`.
pub fn encode_pulse_request(group: &str, name: &str) -> Result<Vec<u8>, EncodeError> {
    tagged(2, "param key", &(group, name))
}

/// `[tag][value msgpack]`.
fn tagged<T: serde::Serialize + ?Sized>(tag: u8, what: &str, value: &T) -> Result<Vec<u8>, EncodeError> {
    let mut out = vec![tag];
    out.extend_from_slice(&packed(what, value)?);
    Ok(out)
}

/// Decode a request one of the `encode_*_request` functions wrote, from the segments it crossed as.
pub fn decode_request(segments: &[&[u8]]) -> std::result::Result<Request, String> {
    let mut cur = Cursor::new(segments);
    let tag = cur.u8("request tag")? as u8;
    match tag {
        0 => {
            let slots = decode_slots(&mut cur)?;
            let text = |cur: &mut Cursor<'_, '_>| -> std::result::Result<String, String> {
                let len = cur.u16("param key length")?;
                Ok(std::str::from_utf8(cur.take(len, "param key")?).map_err(|e| e.to_string())?.to_string())
            };
            let mut raised = Vec::new();
            for _ in 0..cur.u16("raised count")? {
                raised.push((text(&mut cur)?, text(&mut cur)?));
            }
            match cur.done() {
                true => Ok(Request::Process { slots, raised }),
                false => Err("bytes after the last raised param".into()),
            }
        }
        1 | 2 => {
            let (group, name): (String, String) =
                rmp_serde::from_slice(cur.rest()?).map_err(|e| e.to_string())?;
            Ok(if tag == 1 { Request::Refresh { group, name } } else { Request::Pulse { group, name } })
        }
        3 => Ok(Request::Setup { params: rmp_serde::from_slice(cur.rest()?).map_err(|e| e.to_string())? }),
        4 => {
            let (group, name, value) = rmp_serde::from_slice(cur.rest()?).map_err(|e| e.to_string())?;
            Ok(Request::Param { group, name, value })
        }
        5 => Ok(Request::Stop),
        other => Err(format!("unknown request tag {other}")),
    }
}

/// What a node emits on one output: a frame of its own, or one of its inputs unchanged, which
/// crosses back as that input's NAME since the host still holds the frame it sent.
pub enum Emitted<'a> {
    Frame(&'a Data),
    Input { slot: &'a str, index: usize },
}

/// [`Emitted`] as the host reads it back.
pub enum Output {
    Frame(Data),
    Input { slot: String, index: usize },
}

/// Outputs and input clears from a successful process call.
pub struct ProcessOutput {
    pub outputs: Vec<(String, Output)>,
    pub clear_inputs: Vec<String>,
}

pub enum Response {
    Process(ProcessOutput),
    NodeError(String),
    Options(Option<Vec<String>>),
}

/// `[0][u32 clears_len][clears msgpack]`, then the slot list, where an input handed back unchanged
/// is a slot whose `src` names it (`slot`, or `slot#index` on a multi slot) over an empty frame.
pub fn encode_response<'a>(outputs: &[(&str, Emitted<'a>)], clear_inputs: &[String], out: &mut impl Out<'a>) -> Result<(), EncodeError> {
    let clears = packed("input clears", clear_inputs)?;
    let clears_len = u32_of("input clears", clears.len())?;
    let count = u16_of("output count", outputs.len())?;
    let mut heads = Vec::with_capacity(outputs.len());
    for (name, emitted) in outputs {
        heads.push(match emitted {
            Emitted::Frame(d) => slot_head(name, "", encoded_len(d)?)?,
            Emitted::Input { slot, index: 0 } => slot_head(name, slot, 0)?,
            Emitted::Input { slot, index } => slot_head(name, &format!("{slot}#{index}"), 0)?,
        });
    }
    out.put(&[0u8]);
    out.put(&clears_len);
    out.put(&clears);
    out.put(&count);
    for (head, (_, emitted)) in heads.iter().zip(outputs) {
        out.put(head);
        if let Emitted::Frame(d) = emitted {
            encode_into(d, out)?;
        }
    }
    Ok(())
}

/// Encode a node-error response: `[1][utf8 message]`.
pub fn encode_error_response(msg: &str) -> Vec<u8> {
    let mut out = vec![1u8];
    out.extend_from_slice(msg.as_bytes());
    out
}

/// Encode a refresh response: `[2][Option<Vec<String>> msgpack]`.
pub fn encode_options_response(options: &Option<Vec<String>>) -> Result<Vec<u8>, EncodeError> {
    tagged(2, "options", options)
}

/// Decode a response, which the outputs then keep: each frame is a view of the reply it came in.
/// The outer `Err` is a malformed reply, never a node-reported one.
pub fn decode_response(reply: Vec<u8>) -> std::result::Result<Response, String> {
    let (&tag, rest) = reply.split_first().ok_or("empty response frame")?;
    match tag {
        0 => {
            let buf = Arc::new(reply);
            let outputs = {
                let segments = [&buf[1..]];
                let mut cur = Cursor::new(&segments);
                let len = cur.u32("input clears length")?;
                let clear_inputs = rmp_serde::from_slice(cur.take(len, "input clears")?).map_err(|e| e.to_string())?;
                let n = cur.u16("slot count")?;
                let mut outputs = Vec::with_capacity(n);
                for _ in 0..n {
                    let (name, source, flen) = read_slot_head(&mut cur)?;
                    let start = 1 + cur.off;
                    cur.take(flen, "slot frame")?;
                    let output = match (flen, source.split_once('#')) {
                        (0, Some((slot, index))) => {
                            Output::Input { slot: slot.to_string(), index: index.parse().map_err(|_| "a bad input index")? }
                        }
                        (0, None) if !source.is_empty() => Output::Input { slot: source, index: 0 },
                        _ => Output::Frame(decode_at(&buf, start..start + flen, 0)?),
                    };
                    outputs.push((name, output));
                }
                ProcessOutput { outputs, clear_inputs }
            };
            Ok(Response::Process(outputs))
        },
        1 => Ok(Response::NodeError(String::from_utf8_lossy(rest).into_owned())),
        2 => Ok(Response::Options(rmp_serde::from_slice(rest).map_err(|e| e.to_string())?)),
        other => Err(format!("unknown response tag {other}")),
    }
}

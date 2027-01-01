//! The call a node answers across a process boundary: `[now]` then a codec request, and
//! the response. Hosted Rust and subprocess Python children speak exactly this.

use std::borrow::Cow;
use std::sync::Arc;

use goofi_core::node::ParamGroups;
use goofi_core::{Carrier, Copied, Data, Memory};

use crate::{aligned, decode_at, packed, u16_of, u32_of, Cursor, EncodeError, Frame, Out, Segments};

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
    encode_response(&[], &[], &mut out, &Copied).expect("an empty response encodes");
    out
}

/// The slot entries of a run request: `(slot, source, frame)`, the source empty on a single slot.
pub type SourcedSlots = Vec<(String, String, Data)>;

/// One named slot's head, `at` bytes into its message: `[u16 name_len][name][u16 src_len][src]
/// [u32 frame_len][pad]`. The pad brings the frame onto a four-byte boundary of the message, so
/// its samples are read where they lie.
fn slot_head(name: &str, source: &str, frame_len: usize, at: usize) -> Result<Vec<u8>, EncodeError> {
    let mut out = Vec::with_capacity(12 + name.len() + source.len());
    for (what, text) in [("slot name", name), ("slot source", source)] {
        out.extend_from_slice(&u16_of(what, text.len())?);
        out.extend_from_slice(text.as_bytes());
    }
    out.extend_from_slice(&u32_of("slot frame", frame_len)?);
    out.resize(aligned(at + out.len()) - at, 0);
    Ok(out)
}

fn read_slot_head(cur: &mut Cursor<'_>) -> std::result::Result<(String, String, usize), String> {
    let nlen = cur.u16("slot name length")?;
    let name = std::str::from_utf8(cur.take(nlen, "slot name")?).map_err(|e| e.to_string())?.to_string();
    let slen = cur.u16("slot source length")?;
    let source = std::str::from_utf8(cur.take(slen, "slot source")?).map_err(|e| e.to_string())?.to_string();
    let flen = cur.u32("slot frame length")?;
    cur.take(aligned(cur.off) - cur.off, "slot head pad")?;
    Ok((name, source, flen))
}

/// A decoded request. The params cross ONCE, on the setup, and then only as the one that moved:
/// the child keeps the map, so a tick, a ⟳ and a pulse carry no params at all.
pub enum Request {
    Setup { params: ParamGroups },
    Process { slots: SourcedSlots },
    Param { group: String, name: String, value: goofi_core::Param },
    Refresh { group: String, name: String },
    Pulse { group: String, name: String },
    Stop,
}

/// Encode a setup request: `[3][params msgpack]` — the whole map the child seeds from.
pub fn encode_setup_request(params: &ParamGroups) -> Result<Vec<u8>, EncodeError> {
    tagged(3, "params", params)
}

/// Encode a tick request: `[0][u16 n]` then n × `[slot head][GOOF frame]`; a head's `src` is the
/// `node.slot` a multi-slot frame came from, else empty. The request is runs of copied bytes
/// around samples handed on by reference; a frame `carrier` holds, or whose bytes it places,
/// crosses as its place.
pub fn encode_request<'a>(slots: &[(&str, &str, &'a Data)], carrier: &dyn Carrier) -> Result<Vec<Cow<'a, [u8]>>, EncodeError> {
    let count = u16_of("slot count", slots.len())?;
    let mut framed = Vec::with_capacity(slots.len());
    let mut at = 1 + count.len();
    for (name, source, d) in slots {
        let frame = Frame::of(d, carrier)?;
        let head = slot_head(name, source, frame.len, at)?;
        at += head.len() + frame.len;
        framed.push((head, frame));
    }
    let mut out = Segments::default();
    out.put(&[0u8]);
    out.put(&count);
    for (head, frame) in framed {
        out.put(&head);
        frame.write(&mut out)?;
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

/// Decode the request that starts `at` bytes into `buf`, one of the `encode_*_request`
/// functions wrote. Its frames keep `buf`: their samples and pixels are read where they arrived, or
/// where `carrier` opens the place they were sent as; a frame sent as a place is `carrier`'s.
pub fn decode_request(buf: &Arc<dyn Memory>, at: usize, carrier: &dyn Carrier) -> std::result::Result<Request, String> {
    let mut cur = Cursor::new(buf.bytes().get(at..).ok_or("a request beyond its buffer")?);
    let tag = cur.u8("request tag")? as u8;
    match tag {
        0 => {
            let n = cur.u16("slot count")?;
            let mut slots = Vec::with_capacity(n);
            for _ in 0..n {
                let (name, source, flen) = read_slot_head(&mut cur)?;
                let start = at + cur.off;
                cur.take(flen, "slot frame")?;
                slots.push((name, source, decode_at(buf, start..start + flen, 0, carrier)?));
            }
            match cur.done() {
                true => Ok(Request::Process { slots }),
                false => Err("bytes after the last slot".into()),
            }
        }
        1 | 2 => {
            let (group, name): (String, String) = rmp_serde::from_slice(cur.rest()).map_err(|e| e.to_string())?;
            Ok(if tag == 1 { Request::Refresh { group, name } } else { Request::Pulse { group, name } })
        }
        3 => Ok(Request::Setup { params: rmp_serde::from_slice(cur.rest()).map_err(|e| e.to_string())? }),
        4 => {
            let (group, name, value) = rmp_serde::from_slice(cur.rest()).map_err(|e| e.to_string())?;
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
pub fn encode_response<'a>(outputs: &[(&str, Emitted<'a>)], clear_inputs: &[String], out: &mut impl Out<'a>, carrier: &dyn Carrier) -> Result<(), EncodeError> {
    let clears = packed("input clears", clear_inputs)?;
    let clears_len = u32_of("input clears", clears.len())?;
    let count = u16_of("output count", outputs.len())?;
    let mut framed = Vec::with_capacity(outputs.len());
    let mut at = 1 + clears_len.len() + clears.len() + count.len();
    for (name, emitted) in outputs {
        let (source, frame) = match emitted {
            Emitted::Frame(d) => (String::new(), Some(Frame::of(d, carrier)?)),
            Emitted::Input { slot, index: 0 } => (slot.to_string(), None),
            Emitted::Input { slot, index } => (format!("{slot}#{index}"), None),
        };
        let len = frame.as_ref().map_or(0, |frame| frame.len);
        let head = slot_head(name, &source, len, at)?;
        at += head.len() + len;
        framed.push((head, frame));
    }
    out.put(&[0u8]);
    out.put(&clears_len);
    out.put(&clears);
    out.put(&count);
    for (head, frame) in framed {
        out.put(&head);
        if let Some(frame) = frame {
            frame.write(out)?;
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

/// Decode a response, which the outputs then keep: each frame is a view of the reply it came in,
/// or of the place `carrier` opens. The outer `Err` is a malformed reply, never a node-reported one.
pub fn decode_response(reply: Vec<u8>, carrier: &dyn Carrier) -> std::result::Result<Response, String> {
    let (&tag, rest) = reply.split_first().ok_or("empty response frame")?;
    match tag {
        0 => {
            let buf: Arc<dyn Memory> = Arc::new(reply);
            let outputs = {
                let mut cur = Cursor::new(buf.bytes());
                cur.u8("response tag")?;
                let len = cur.u32("input clears length")?;
                let clear_inputs = rmp_serde::from_slice(cur.take(len, "input clears")?).map_err(|e| e.to_string())?;
                let n = cur.u16("slot count")?;
                let mut outputs = Vec::with_capacity(n);
                for _ in 0..n {
                    let (name, source, flen) = read_slot_head(&mut cur)?;
                    let start = cur.off;
                    cur.take(flen, "slot frame")?;
                    let output = match (flen, source.split_once('#')) {
                        (0, Some((slot, index))) => {
                            Output::Input { slot: slot.to_string(), index: index.parse().map_err(|_| "a bad input index")? }
                        }
                        (0, None) if !source.is_empty() => Output::Input { slot: source, index: 0 },
                        _ => Output::Frame(decode_at(&buf, start..start + flen, 0, carrier)?),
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

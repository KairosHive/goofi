//! A probe node whose bundle cargo builds through the wrapper: one value from each dependency.
//! Answer: [sum of the doubled input (smallvec), 1 when smallvec spilled to the heap, the input
//! length (crossbeam-utils), the length of the JSON text and 1 when it reads back equal (serde,
//! serde_json)]. Input [1.0] parses a bad document: the panic is caught at the node boundary.
use crossbeam_utils::CachePadded;
use probe_sdk::Node;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Frame {
    gain: f32,
    values: Vec<f32>,
}

#[derive(Default)]
pub struct Build;

impl Node for Build {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let small: SmallVec<[f32; 4]> = input.iter().map(|v| v * 2.0).collect();
        let padded = CachePadded::new(input.len() as f32);
        let frame = Frame { gain: 2.0, values: input.to_vec() };
        let text = serde_json::to_string(&frame).expect("serialize");
        let back: Frame = serde_json::from_str(&text).expect("deserialize");
        if input.first() == Some(&1.0) {
            let _: Frame = serde_json::from_str("{not json").expect("a bad document");
        }
        vec![small.iter().sum(), small.spilled() as u8 as f32, *padded, text.len() as f32, (back == frame) as u8 as f32]
    }
}

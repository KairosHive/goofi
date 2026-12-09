//! A probe node that derives serde's traits (a proc macro) and round-trips through serde_json.
use probe_sdk::Node;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Frame {
    gain: f32,
    values: Vec<f32>,
}

#[derive(Default)]
pub struct Serde;

impl Node for Serde {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let f = Frame { gain: 2.0, values: input.to_vec() };
        let text = serde_json::to_string(&f).expect("serialize");
        let back: Frame = serde_json::from_str(&text).expect("deserialize");
        if input.first() == Some(&1.0) {
            let _: Frame = serde_json::from_str("{not json").expect("a bad document");
        }
        vec![text.len() as f32, (back == f) as u8 as f32, back.values.iter().sum::<f32>() * back.gain]
    }
}

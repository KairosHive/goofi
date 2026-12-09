//! A probe node with one dependency that has a build script: [the input length, kept in a
//! cache-padded cell of crossbeam-utils].
use crossbeam_utils::CachePadded;
use probe_sdk::Node;

#[derive(Default)]
pub struct Script;

impl Node for Script {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        vec![*CachePadded::new(input.len() as f32)]
    }
}

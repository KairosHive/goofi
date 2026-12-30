//! The closed tag vocabulary. The engine and the bundle are facets the palette derives, never tags.

crate::vocabulary! {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    Tag {
        Input => "input",
        Output => "output",
        Generator => "generator",
        Transform => "transform",
        Analysis => "analysis",
        Control => "control",
        Image => "image",
        Text => "text",
        Midi => "midi",
        Eeg => "eeg",
        Cardio => "cardio",
        Motion => "motion",
        Music => "music",
        Ml => "ml",
        Connectivity => "connectivity",
        Simulation => "simulation",
    }
}

impl Tag {
    pub fn parse(s: &str) -> Option<Tag> {
        Tag::ALL.iter().copied().find(|t| t.as_str() == s)
    }

    pub fn vocabulary() -> String {
        Tag::ALL.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(", ")
    }
}

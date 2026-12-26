use std::time::Duration;

/// Resource limits applied while reading an untrusted document.
///
/// Exceeding one returns [`Error::LimitExceeded`](crate::Error::LimitExceeded).
#[derive(Clone, Debug)]
pub struct Limits {
    /// Size of the input file in bytes.
    pub max_input_bytes: u64,
    /// Bytes decompressed from the container, summed over every part read.
    pub max_expanded_bytes: u64,
    /// Entries in the container.
    pub max_container_entries: usize,
    /// Nodes in one XML part.
    pub max_xml_nodes: u32,
    /// Element nesting depth in one XML part.
    pub max_xml_depth: usize,
    /// Pages produced by layout.
    pub max_pages: usize,
    /// Pixels in one raster image.
    pub max_image_pixels: u64,
    /// Time for page layout, checked before every paragraph and table.
    pub max_duration: Option<Duration>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_input_bytes: 256 << 20,
            max_expanded_bytes: 1 << 30,
            max_container_entries: 20_000,
            max_xml_nodes: 20_000_000,
            max_xml_depth: 256,
            max_pages: 20_000,
            max_image_pixels: 100_000_000,
            max_duration: None,
        }
    }
}

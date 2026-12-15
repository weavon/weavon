/// The limits of one [`CosDocument`](crate::CosDocument).
///
/// The default limits accept each normal PDF file.
/// [`CosLimits::restricted`] gives smaller limits for a server that reads
/// files from the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CosLimits {
    /// The largest size of the source, in bytes.
    pub max_file_bytes: u64,
    /// The largest object count, the `/Size` of a trailer and the `/N` of
    /// an object stream.
    pub max_objects: u32,
    /// The largest number of entries in all cross-reference sections
    /// together.
    pub max_xref_entries: u64,
    /// The largest number of revisions in the `/Prev` chain.
    pub max_xref_revisions: usize,
    /// The largest nesting depth of arrays and dictionaries, of a reference
    /// chain and of the page tree.
    pub max_nesting_depth: usize,
    /// The largest number of entries in one dictionary.
    pub max_dict_entries: usize,
    /// The largest number of items in one array.
    pub max_array_items: usize,
    /// The largest size of one token in bytes. A token is a name, a
    /// string, a number or a keyword.
    pub max_token_bytes: usize,
    /// The largest size of one stream, in bytes, before and after each
    /// filter.
    pub max_stream_bytes: u64,
    /// The largest size of all decoded object streams that the document
    /// keeps in memory, in bytes. A larger object stream is an error.
    pub max_objstm_bytes: u64,
    /// The largest number of bytes that all reads of the source take
    /// together.
    pub max_read_bytes: u64,
}

impl Default for CosLimits {
    fn default() -> Self {
        CosLimits {
            max_file_bytes: 4 << 30,
            max_objects: 8_388_607,
            max_xref_entries: 16 << 20,
            max_xref_revisions: 4096,
            max_nesting_depth: 64,
            max_dict_entries: 1 << 16,
            max_array_items: 1 << 20,
            max_token_bytes: 16 << 20,
            max_stream_bytes: 256 << 20,
            max_objstm_bytes: 64 << 20,
            max_read_bytes: 16 << 30,
        }
    }
}

impl CosLimits {
    /// Returns small limits for input from the network.
    pub fn restricted() -> Self {
        CosLimits {
            max_file_bytes: 64 << 20,
            max_objects: 1_000_000,
            max_xref_entries: 2_000_000,
            max_xref_revisions: 256,
            max_nesting_depth: 32,
            max_dict_entries: 4096,
            max_array_items: 1 << 16,
            max_token_bytes: 1 << 20,
            max_stream_bytes: 16 << 20,
            max_objstm_bytes: 8 << 20,
            max_read_bytes: 256 << 20,
        }
    }
}

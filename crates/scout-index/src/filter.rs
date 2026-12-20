//! Content-based skip rules. Every text file is indexed, whatever its size;
//! only binaries are skipped. Search caps matches per file instead, so one
//! huge file can't take over the results.

/// No limit. Kept as a knob for `BuildOptions::max_file_size`.
pub const DEFAULT_MAX_FILE_SIZE: u64 = u64::MAX;
const BINARY_SNIFF: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    TooLarge,
    Binary,
}

impl Skip {
    pub fn describe(self, max: u64) -> String {
        match self {
            Skip::TooLarge => format!("larger than {} bytes", max),
            Skip::Binary => "binary (NUL byte in the first 8 KB)".to_string(),
        }
    }
}

pub fn check_size(size: u64, max: u64) -> Option<Skip> {
    if size > max {
        Some(Skip::TooLarge)
    } else {
        None
    }
}

pub fn check_content(data: &[u8]) -> Option<Skip> {
    let sniff = &data[..data.len().min(BINARY_SNIFF)];
    if memchr0(sniff) {
        return Some(Skip::Binary);
    }
    None
}

fn memchr0(b: &[u8]) -> bool {
    b.contains(&0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        assert_eq!(check_content(b"hello\nworld\n"), None);
        assert_eq!(check_content(b"ab\0cd"), Some(Skip::Binary));
        // Long lines (minified, generated) and big files are text too.
        let long = vec![b'x'; 4 << 20];
        assert_eq!(check_content(&long), None);
        assert_eq!(check_size(4 << 30, DEFAULT_MAX_FILE_SIZE), None);
        assert_eq!(check_size(2 << 20, 1 << 20), Some(Skip::TooLarge));
    }
}

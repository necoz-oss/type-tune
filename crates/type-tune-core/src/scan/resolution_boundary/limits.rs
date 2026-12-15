//! Deterministic resource bounds for declaration-mediated traversal.

/// Maximum reachable declaration files in one Native scan.
pub(super) const MAX_DECLARATIONS: usize = 10_000;
/// Maximum bytes read from one declaration file.
pub(super) const MAX_DECLARATION_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum total declaration bytes read in one Native scan.
pub(super) const MAX_TOTAL_DECLARATION_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum DeclarationLimit {
    Count,
    FileBytes,
    TotalBytes,
}

pub(super) fn declaration_limit(
    declaration_count: usize,
    file_bytes: u64,
    total_bytes: u64,
) -> Option<DeclarationLimit> {
    if declaration_count >= MAX_DECLARATIONS {
        Some(DeclarationLimit::Count)
    } else if file_bytes > MAX_DECLARATION_BYTES {
        Some(DeclarationLimit::FileBytes)
    } else if total_bytes.saturating_add(file_bytes) > MAX_TOTAL_DECLARATION_BYTES {
        Some(DeclarationLimit::TotalBytes)
    } else {
        None
    }
}

impl DeclarationLimit {
    pub(super) fn message(self) -> String {
        match self {
            Self::Count => {
                format!("declaration traversal exceeds the {MAX_DECLARATIONS}-declaration limit")
            }
            Self::FileBytes => {
                format!("declaration exceeds the {MAX_DECLARATION_BYTES}-byte limit")
            }
            Self::TotalBytes => format!(
                "declaration traversal exceeds the {MAX_TOTAL_DECLARATION_BYTES}-byte total limit"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DeclarationLimit, MAX_DECLARATION_BYTES, MAX_DECLARATIONS, MAX_TOTAL_DECLARATION_BYTES,
        declaration_limit,
    };

    #[test]
    fn declaration_limits_are_fail_closed_and_ordered() {
        assert_eq!(
            declaration_limit(MAX_DECLARATIONS, 1, 0),
            Some(DeclarationLimit::Count)
        );
        assert_eq!(
            declaration_limit(0, MAX_DECLARATION_BYTES + 1, 0),
            Some(DeclarationLimit::FileBytes)
        );
        assert_eq!(
            declaration_limit(0, 1, MAX_TOTAL_DECLARATION_BYTES),
            Some(DeclarationLimit::TotalBytes)
        );
        assert_eq!(declaration_limit(0, MAX_DECLARATION_BYTES, 0), None);
    }
}

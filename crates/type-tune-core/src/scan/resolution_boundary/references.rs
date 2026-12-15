//! Narrow classification of triple-slash reference directives in declarations.

/// How Native treats one source line that may contain a triple-slash directive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReferenceDirective {
    /// Not a triple-slash reference directive.
    None,
    /// A recognized dependency-free directive Native can ignore.
    Supported,
    /// A dependency-bearing or ambiguous directive that needs compiler evidence.
    Unsupported,
}

/// Classify a single line for Native declaration traversal.
///
/// Supported without compiler evidence:
/// - `/// <reference lib="..." />`
/// - `/// <reference no-default-lib="..." />`
///
/// Any `path` or `types` attribute, missing values, unknown attribute names, or
/// otherwise ambiguous directive shapes are unsupported. This is not a full
/// TypeScript directive parser.
pub(super) fn classify_reference_directive(line: &str) -> ReferenceDirective {
    let Some(comment) = line.trim_start().strip_prefix("///") else {
        return ReferenceDirective::None;
    };
    let comment = comment.trim_start();
    let Some(attributes) = comment.strip_prefix("<reference") else {
        return ReferenceDirective::None;
    };
    // Require a delimiter after `reference` so `/// <referencepath=` stays None.
    let attributes = match attributes.chars().next() {
        Some(ch) if ch.is_whitespace() => attributes.trim_start(),
        Some('/') | Some('>') => attributes,
        _ => return ReferenceDirective::None,
    };
    let body = attributes
        .trim_end()
        .trim_end_matches('>')
        .trim_end()
        .trim_end_matches('/')
        .trim_end();
    if body.is_empty() {
        return ReferenceDirective::Unsupported;
    }

    let mut saw_supported = false;
    let mut rest = body;
    while !rest.is_empty() {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let Some((name, after_name)) = split_attribute_name(rest) else {
            return ReferenceDirective::Unsupported;
        };
        let after_name = after_name.trim_start();
        let Some(after_eq) = after_name.strip_prefix('=') else {
            return ReferenceDirective::Unsupported;
        };
        let after_eq = after_eq.trim_start();
        let Some((_value, remaining)) = split_attribute_value(after_eq) else {
            return ReferenceDirective::Unsupported;
        };
        match name {
            "lib" | "no-default-lib" => saw_supported = true,
            "path" | "types" => return ReferenceDirective::Unsupported,
            _ => return ReferenceDirective::Unsupported,
        }
        rest = remaining;
    }
    if saw_supported {
        ReferenceDirective::Supported
    } else {
        ReferenceDirective::Unsupported
    }
}

fn split_attribute_name(input: &str) -> Option<(&str, &str)> {
    let end = input
        .char_indices()
        .find(|(_, ch)| ch.is_whitespace() || *ch == '=')
        .map(|(index, _)| index)
        .unwrap_or(input.len());
    if end == 0 {
        return None;
    }
    Some((&input[..end], &input[end..]))
}

fn split_attribute_value(input: &str) -> Option<(&str, &str)> {
    if input.is_empty() {
        return None;
    }
    if let Some(quote) = ['"', '\'']
        .into_iter()
        .find(|quote| input.starts_with(*quote))
    {
        let rest = &input[quote.len_utf8()..];
        let end = rest.find(quote)?;
        return Some((&rest[..end], &rest[end + quote.len_utf8()..]));
    }
    let end = input
        .char_indices()
        .find(|(_, ch)| ch.is_whitespace() || *ch == '/' || *ch == '>')
        .map(|(index, _)| index)
        .unwrap_or(input.len());
    if end == 0 {
        return None;
    }
    Some((&input[..end], &input[end..]))
}

pub(super) fn declaration_has_unsupported_reference(text: &str) -> bool {
    text.lines()
        .any(|line| classify_reference_directive(line) == ReferenceDirective::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::{ReferenceDirective, classify_reference_directive};

    #[test]
    fn classifies_supported_lib_and_no_default_lib_directives() {
        assert_eq!(
            classify_reference_directive(r#"/// <reference lib="es2022" />"#),
            ReferenceDirective::Supported
        );
        assert_eq!(
            classify_reference_directive(r#"  ///   <reference   no-default-lib = "true" />"#),
            ReferenceDirective::Supported
        );
        assert_eq!(
            classify_reference_directive(r#"/// <reference lib="dom" no-default-lib="true" />"#),
            ReferenceDirective::Supported
        );
        assert_eq!(
            classify_reference_directive(r#"/// <reference no-default-lib="true" lib="es2022" />"#),
            ReferenceDirective::Supported
        );
    }

    #[test]
    fn rejects_dependency_bearing_and_ambiguous_directives() {
        for line in [
            r#"/// <reference path="./other.d.ts" />"#,
            r#"/// <reference types="node" />"#,
            r#"/// <reference lib="es2022" path="./other.d.ts" />"#,
            r#"/// <reference path="./other.d.ts" lib="es2022" />"#,
            r#"/// <reference />"#,
            r#"/// <reference lib />"#,
            r#"/// <reference foo="bar" />"#,
            r#"/// <reference LIB="es2022" />"#,
        ] {
            assert_eq!(
                classify_reference_directive(line),
                ReferenceDirective::Unsupported,
                "{line}"
            );
        }
    }

    #[test]
    fn ignores_non_directive_comments() {
        for line in [
            r#"// <reference path="./other.d.ts" />"#,
            r#"/* <reference path="./other.d.ts" /> */"#,
            r#"/// reference path="./other.d.ts""#,
            r#"/// <referencepath="./other.d.ts" />"#,
            r#"export type X = string;"#,
        ] {
            assert_eq!(
                classify_reference_directive(line),
                ReferenceDirective::None,
                "{line}"
            );
        }
    }
}

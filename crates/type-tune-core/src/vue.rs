//! Read-only extraction of TypeScript from Vue single-file components.
//!
//! The extractor walks top-level SFC blocks and keeps only supported `<script>` bodies. Template
//! and style contents stay out of the TypeScript parser. Script byte offsets match the original
//! file so a later rewrite can map edits without reparsing the component.

use crate::{
    Result,
    model::{ANALYSIS_LIMITATION_UNRESOLVED_VUE, AnalysisLimitation},
    parser::{ParsedSource, TypeScriptDialect, is_inert_vue_javascript, parse_exact_dialect},
    source_role::{SourceRole, source_role},
};

/// A project file parsed for referrer analysis.
pub(crate) struct AnalyzedSource {
    /// Project-relative path.
    pub(crate) path: String,
    /// TypeScript analysis. Vue script offsets are positions in the original file.
    pub(crate) parsed: ParsedSource,
    /// Inclusive-exclusive byte ranges of supported Vue script bodies in the original file.
    pub(crate) script_ranges: Vec<(usize, usize)>,
    /// Inclusive-exclusive byte ranges of supported `<script setup lang="ts">` bodies.
    pub(crate) script_setup_ranges: Vec<(usize, usize)>,
    /// Whether the rewrite pipeline may edit this file.
    pub(crate) role: SourceRole,
    /// Template content that cannot be proven independent of project types.
    pub(crate) template_uncertain: bool,
    /// Style content may contain typechecked CSS v-bind expressions.
    pub(crate) style_uncertain: bool,
}

/// Result of reading one discovered project file.
pub(crate) enum SourceParse {
    /// TypeScript or a supported Vue script block.
    Analyzed(AnalyzedSource),
    /// Vue component with no inline TypeScript to analyze.
    NoTypeScript,
    /// Vue component whose script content cannot be trusted.
    Unsupported(AnalysisLimitation),
}

/// Parses a project file, extracting Vue script blocks instead of treating `.vue` as TypeScript.
///
/// # Errors
///
/// Returns an error when the TypeScript parser cannot be initialized.
pub(crate) fn parse_analysis_source(path: &str, source: &str) -> Result<SourceParse> {
    if source_role(path) != SourceRole::ReadOnlyVue {
        return Ok(SourceParse::Analyzed(AnalyzedSource {
            path: path.to_owned(),
            parsed: crate::parser::parse_source(source)?,
            script_ranges: Vec::new(),
            script_setup_ranges: Vec::new(),
            role: SourceRole::WritableTypeScript,
            template_uncertain: false,
            style_uncertain: false,
        }));
    }
    Ok(match extract_vue_typescript(path, source) {
        VueExtract::NoTypeScript => SourceParse::NoTypeScript,
        VueExtract::JavaScript(start, end, other_content) => {
            if !is_inert_vue_javascript(&source[start..end])? {
                SourceParse::Unsupported(limitation(
                    path,
                    "it has a JavaScript <script> block whose dependencies cannot be established safely; only a static default export with an optional literal name is supported",
                ))
            } else if other_content {
                SourceParse::Unsupported(content_limitation(path))
            } else {
                SourceParse::NoTypeScript
            }
        }
        VueExtract::Unsupported(limitation) => SourceParse::Unsupported(limitation),
        VueExtract::TypeScript {
            embedded,
            dialect,
            script_ranges,
            script_setup_ranges,
            template_uncertain,
            style_uncertain,
        } => match parse_exact_dialect(&embedded, dialect)? {
            Some(parsed) => SourceParse::Analyzed(AnalyzedSource {
                path: path.to_owned(),
                parsed,
                script_ranges,
                script_setup_ranges,
                role: SourceRole::ReadOnlyVue,
                template_uncertain,
                style_uncertain,
            }),
            None => SourceParse::Unsupported(limitation(
                path,
                "its TypeScript script block has syntax errors, so its imports cannot be counted safely",
            )),
        },
    })
}

enum VueExtract {
    NoTypeScript,
    JavaScript(usize, usize, bool),
    Unsupported(AnalysisLimitation),
    TypeScript {
        embedded: String,
        dialect: TypeScriptDialect,
        script_ranges: Vec<(usize, usize)>,
        script_setup_ranges: Vec<(usize, usize)>,
        template_uncertain: bool,
        style_uncertain: bool,
    },
}

struct StartTag {
    name: String,
    attributes: Vec<(String, Option<String>)>,
    open_end: usize,
    self_closing: bool,
}

struct ScriptBlock {
    lang: ScriptLang,
    content_start: usize,
    content_end: usize,
    setup: bool,
}

enum ScriptLang {
    Ts,
    Tsx,
}

fn extract_vue_typescript(path: &str, source: &str) -> VueExtract {
    let bytes = source.as_bytes();
    let mut index = if source.starts_with('\u{feff}') { 3 } else { 0 };
    let mut scripts = Vec::new();
    let mut javascript = None;
    let mut javascript_other_content = false;
    let mut saw_template = false;
    let mut template_uncertain = false;
    let mut style_uncertain = false;
    let mut saw_script = false;
    let mut saw_script_setup = false;
    while index < bytes.len() {
        index = skip_whitespace(bytes, index);
        if index >= bytes.len() {
            break;
        }
        if bytes[index] != b'<' {
            return VueExtract::Unsupported(limitation(
                path,
                "it has text outside a top-level block, so the component structure is ambiguous",
            ));
        }
        if source[index..].starts_with("<!--") {
            let Some(comment_end) = find_comment_end(source, index) else {
                return VueExtract::Unsupported(limitation(
                    path,
                    "it has an unclosed HTML comment",
                ));
            };
            index = comment_end;
            continue;
        }
        if source[index..].starts_with("<!") || source[index..].starts_with("<?") {
            return VueExtract::Unsupported(limitation(
                path,
                "it has an unsupported top-level markup declaration",
            ));
        }
        if source[index..].starts_with("</") {
            return VueExtract::Unsupported(limitation(path, "it has an unexpected closing tag"));
        }
        let Some(tag) = parse_start_tag(source, index) else {
            return VueExtract::Unsupported(limitation(
                path,
                "it has a top-level tag that could not be parsed",
            ));
        };
        if tag.self_closing {
            if tag.name == "script"
                && let Some(unsupported) =
                    note_script(path, &tag, &mut saw_script, &mut saw_script_setup)
            {
                return VueExtract::Unsupported(unsupported);
            }
            if tag.name == "script" && supported_script(&tag, tag.open_end, tag.open_end).is_none()
            {
                return VueExtract::Unsupported(limitation(
                    path,
                    "it has a self-closing <script> block",
                ));
            }
            if tag.name == "template" {
                if saw_template {
                    return VueExtract::Unsupported(limitation(
                        path,
                        "it has more than one <template> block",
                    ));
                }
                saw_template = true;
                template_uncertain = true;
            }
            if tag.name != "script" {
                javascript_other_content = true;
            }
            if tag.name == "style" {
                style_uncertain = true;
            }
            index = tag.open_end;
            continue;
        }
        let close = if tag.name == "template" {
            if saw_template {
                return VueExtract::Unsupported(limitation(
                    path,
                    "it has more than one <template> block",
                ));
            }
            saw_template = true;
            find_nested_end(source, tag.open_end, "template")
        } else {
            find_raw_end(source, tag.open_end, &tag.name)
        };
        let Some((content_end, after)) = close else {
            return VueExtract::Unsupported(limitation(
                path,
                &format!("it has an unclosed <{}> block", tag.name),
            ));
        };
        if tag.name == "script" {
            if let Some(unsupported) =
                note_script(path, &tag, &mut saw_script, &mut saw_script_setup)
            {
                return VueExtract::Unsupported(unsupported);
            }
            if let Some(block) = supported_script(&tag, tag.open_end, content_end) {
                scripts.push(block);
            } else {
                javascript = Some((tag.open_end, content_end));
            }
        } else if tag.name != "template"
            || !tag.attributes.is_empty()
            || !static_vue_template(&source[tag.open_end..content_end])
        {
            javascript_other_content = true;
            if tag.name == "template" {
                template_uncertain = true;
            }
            if tag.name == "style" {
                style_uncertain |= !static_vue_style(&tag, &source[tag.open_end..content_end]);
            }
        }
        index = after;
    }
    if let Some((start, end)) = javascript {
        if !scripts.is_empty() || saw_script_setup {
            return VueExtract::Unsupported(limitation(
                path,
                "it mixes JavaScript and TypeScript script blocks, which cannot be analyzed safely",
            ));
        }
        return VueExtract::JavaScript(start, end, javascript_other_content);
    }
    if scripts.is_empty() {
        if javascript_other_content {
            return VueExtract::Unsupported(content_limitation(path));
        }
        return VueExtract::NoTypeScript;
    }
    let dialect = if scripts
        .iter()
        .any(|script| matches!(script.lang, ScriptLang::Tsx))
    {
        TypeScriptDialect::Tsx
    } else {
        TypeScriptDialect::TypeScript
    };
    let Some(embedded) = embed_scripts(source, &scripts) else {
        return VueExtract::Unsupported(limitation(
            path,
            "its script block could not be embedded without splitting a character",
        ));
    };
    VueExtract::TypeScript {
        embedded,
        dialect,
        template_uncertain,
        style_uncertain,
        script_ranges: scripts
            .iter()
            .map(|script| (script.content_start, script.content_end))
            .collect(),
        script_setup_ranges: scripts
            .iter()
            .filter(|script| script.setup)
            .map(|script| (script.content_start, script.content_end))
            .collect(),
    }
}

// Only accept a deliberately small, structurally complete CSS grammar: simple selectors and
// identifier-valued declarations. It excludes functions, escapes, comments, strings, custom
// properties, at-rules and preprocessors, so Vue cannot find a CSS v-bind expression in it.
fn static_vue_style(tag: &StartTag, source: &str) -> bool {
    if !tag.attributes.is_empty()
        && !(tag.attributes.len() == 1 && tag.attributes[0] == ("scoped".into(), None))
    {
        return false;
    }
    let bytes = source.as_bytes();
    let mut i = 0;
    fn ident(bytes: &[u8], i: &mut usize) -> bool {
        if !bytes.get(*i).is_some_and(u8::is_ascii_alphabetic) {
            return false;
        }
        *i += 1;
        while bytes
            .get(*i)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'-')
        {
            *i += 1;
        }
        true
    }
    loop {
        i = skip_whitespace(bytes, i);
        if i == bytes.len() {
            return true;
        }
        if matches!(bytes[i], b'.' | b'#') {
            i += 1;
        }
        if !ident(bytes, &mut i) {
            return false;
        }
        i = skip_whitespace(bytes, i);
        if bytes.get(i) != Some(&b'{') {
            return false;
        }
        i += 1;
        loop {
            i = skip_whitespace(bytes, i);
            if bytes.get(i) == Some(&b'}') {
                i += 1;
                break;
            }
            if !ident(bytes, &mut i) {
                return false;
            }
            i = skip_whitespace(bytes, i);
            if bytes.get(i) != Some(&b':') {
                return false;
            }
            i = skip_whitespace(bytes, i + 1);
            if !ident(bytes, &mut i) {
                return false;
            }
            i = skip_whitespace(bytes, i);
            match bytes.get(i) {
                Some(b';') => i += 1,
                Some(b'}') => {
                    i += 1;
                    break;
                }
                _ => return false,
            }
        }
    }
}

// This is deliberately a whitelist, not a general HTML or Vue template parser. Vue allows
// arbitrary custom interpolation delimiters, so ordinary words are only independent of project
// bindings when a root v-pre explicitly disables interpolation for the whole subtree.
fn static_vue_template(source: &str) -> bool {
    let mut index = 0;
    let mut tags: Vec<String> = Vec::new();
    let mut root_count = 0;
    let mut root_v_pre = false;
    let bytes = source.as_bytes();
    while index < bytes.len() {
        if source[index..].starts_with("<!--") {
            let Some(end) = find_comment_end(source, index) else {
                return false;
            };
            let comment = &source[index + 4..end - 3];
            if comment.contains("--") || !comment.chars().all(static_literal_char) {
                return false;
            }
            index = end;
        } else if bytes[index] == b'<' {
            if source[index..].starts_with("</") {
                let Some((name, end)) = parse_end_tag(source, index) else {
                    return false;
                };
                if source.get(index + 2..index + 2 + name.len()) != Some(name.as_str())
                    || tags.pop().as_deref() != Some(name.as_str())
                {
                    return false;
                }
                index = end;
            } else {
                let Some(tag) = parse_start_tag(source, index) else {
                    return false;
                };
                if tag.self_closing
                    || !matches!(
                        tag.name.as_str(),
                        "div"
                            | "span"
                            | "p"
                            | "section"
                            | "article"
                            | "main"
                            | "header"
                            | "footer"
                            | "ul"
                            | "ol"
                            | "li"
                            | "strong"
                            | "em"
                    )
                    || source.get(index + 1..index + 1 + tag.name.len()) != Some(tag.name.as_str())
                {
                    return false;
                }
                if let Some(parent) = tags.last() {
                    if matches!(parent.as_str(), "p" | "span" | "strong" | "em")
                        && !matches!(tag.name.as_str(), "span" | "strong" | "em")
                    {
                        return false;
                    }
                    if matches!(parent.as_str(), "ul" | "ol") && tag.name != "li" {
                        return false;
                    }
                }
                if tag.name == "li"
                    && !tags
                        .last()
                        .is_some_and(|parent| matches!(parent.as_str(), "ul" | "ol"))
                {
                    return false;
                }
                let Some(v_pre) = static_template_attributes(source, index, &tag, tags.is_empty())
                else {
                    return false;
                };
                if tags.is_empty() {
                    root_count += 1;
                    if root_count > 1 {
                        return false;
                    }
                    root_v_pre = v_pre;
                }
                tags.push(tag.name);
                index = tag.open_end;
            }
        } else {
            let next = source[index..]
                .find('<')
                .map_or(source.len(), |n| index + n);
            let text = &source[index..next];
            let literal = root_v_pre && !tags.is_empty();
            if !text.chars().all(|ch| {
                if literal {
                    static_literal_char(ch)
                } else {
                    ch.is_ascii_digit() || ch.is_ascii_whitespace()
                }
            }) {
                return false;
            }
            index = next;
        }
    }
    tags.is_empty()
}

fn static_template_attributes(
    source: &str,
    start: usize,
    tag: &StartTag,
    root: bool,
) -> Option<bool> {
    let bytes = source.as_bytes();
    let mut index = start + 1 + tag.name.len();
    let limit = tag.open_end - 1;
    let mut names = std::collections::BTreeSet::new();
    let mut v_pre = false;
    while index < limit {
        if !bytes[index].is_ascii_whitespace() {
            return None;
        }
        index = skip_whitespace(bytes, index);
        if index == limit {
            break;
        }
        let name_start = index;
        while index < limit && is_attribute_char(bytes[index]) {
            index += 1;
        }
        let name = source.get(name_start..index)?;
        if name.is_empty() || !names.insert(name) {
            return None;
        }
        if name == "v-pre" && root {
            v_pre = true;
            continue;
        }
        if !matches!(name, "class" | "id" | "title" | "role" | "aria-label") {
            return None;
        }
        index = skip_whitespace(bytes, index);
        if index >= limit || bytes[index] != b'=' {
            return None;
        }
        index = skip_whitespace(bytes, index + 1);
        if index >= limit || !matches!(bytes[index], b'\'' | b'"') {
            return None;
        }
        let quote = bytes[index];
        let value_start = index + 1;
        index = value_start;
        while index < limit && bytes[index] != quote {
            index += 1;
        }
        if index == limit
            || !source
                .get(value_start..index)?
                .chars()
                .all(static_literal_char)
        {
            return None;
        }
        index += 1;
    }
    Some(v_pre)
}

fn static_literal_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch.is_whitespace() || matches!(ch, '.' | ',' | '!' | '?' | '-' | '_')
}

fn note_script(
    path: &str,
    tag: &StartTag,
    saw_script: &mut bool,
    saw_script_setup: &mut bool,
) -> Option<AnalysisLimitation> {
    if let Some(limitation) = script_limitation(path, tag) {
        return Some(limitation);
    }
    let setup = tag.attributes.iter().any(|(name, _)| name == "setup");
    if setup {
        if *saw_script_setup {
            return Some(limitation(
                path,
                "it has more than one <script setup> block",
            ));
        }
        *saw_script_setup = true;
    } else if *saw_script {
        return Some(limitation(path, "it has more than one <script> block"));
    } else {
        *saw_script = true;
    }
    None
}

fn script_limitation(path: &str, tag: &StartTag) -> Option<AnalysisLimitation> {
    if tag.attributes.iter().any(|(name, _)| name == "src") {
        return Some(limitation(
            path,
            "it uses an external <script src> block, which type-tune does not inline",
        ));
    }
    let langs = tag
        .attributes
        .iter()
        .filter(|(name, _)| name == "lang")
        .count();
    if langs > 1 {
        return Some(limitation(
            path,
            "it has conflicting lang attributes on one <script> block",
        ));
    }
    let lang = tag
        .attributes
        .iter()
        .find_map(|(name, value)| (name == "lang").then_some(value.as_deref()).flatten());
    if matches!(lang, Some("ts" | "tsx")) {
        return None;
    }
    if matches!(lang, None | Some("js"))
        && !tag
            .attributes
            .iter()
            .any(|(name, value)| name == "lang" && value.is_none())
        && !tag.attributes.iter().any(|(name, _)| name == "setup")
    {
        return None;
    }
    let detail = match lang {
        Some(value) => {
            format!("it has <script lang=\"{value}\">, which is not a supported TypeScript block")
        }
        None => "it has a <script> block without lang=\"ts\" or lang=\"tsx\"".to_owned(),
    };
    Some(limitation(path, &detail))
}

fn supported_script(
    tag: &StartTag,
    content_start: usize,
    content_end: usize,
) -> Option<ScriptBlock> {
    if tag.attributes.iter().any(|(name, _)| name == "src") {
        return None;
    }
    let lang = tag
        .attributes
        .iter()
        .find_map(|(name, value)| (name == "lang").then_some(value.as_deref()).flatten())?;
    let lang = match lang {
        "ts" => ScriptLang::Ts,
        "tsx" => ScriptLang::Tsx,
        _ => return None,
    };
    Some(ScriptBlock {
        lang,
        content_start,
        content_end,
        setup: tag.attributes.iter().any(|(name, _)| name == "setup"),
    })
}

fn embed_scripts(source: &str, scripts: &[ScriptBlock]) -> Option<String> {
    let mut embedded = vec![b' '; source.len()];
    for script in scripts {
        if !source.is_char_boundary(script.content_start)
            || !source.is_char_boundary(script.content_end)
        {
            return None;
        }
        embedded[script.content_start..script.content_end]
            .copy_from_slice(&source.as_bytes()[script.content_start..script.content_end]);
    }
    String::from_utf8(embedded).ok()
}

fn limitation(path: &str, detail: &str) -> AnalysisLimitation {
    AnalysisLimitation {
        path: path.to_owned(),
        reason: ANALYSIS_LIMITATION_UNRESOLVED_VUE.to_owned(),
        message: format!(
            "{path} could not be analyzed: {detail}. type-tune did not treat this component as a non-referrer. The component stays unresolved, so this scan cannot safely move any candidate. Correct the unsupported script, or exclude the component from the project and regenerate the plan."
        ),
    }
}

fn content_limitation(path: &str) -> AnalysisLimitation {
    AnalysisLimitation {
        path: path.to_owned(),
        reason: ANALYSIS_LIMITATION_UNRESOLVED_VUE.to_owned(),
        message: format!(
            "{path} could not be analyzed: its component has template, style, or custom-block content whose dependencies cannot be established safely. The component stays unresolved, so this scan cannot safely move any candidate. Correct or exclude the component from the project and regenerate the plan."
        ),
    }
}

pub(crate) fn content_analysis_limitation(
    path: &str,
    template: bool,
    style: bool,
) -> AnalysisLimitation {
    let detail = match (template, style) {
        (true, true) => {
            "its template and style may contain type references that cannot be analyzed safely"
        }
        (true, false) => {
            "its template may contain type references that cannot be analyzed safely, including with custom interpolation delimiters"
        }
        (false, true) => {
            "its style may contain typechecked CSS v-bind expressions that cannot be analyzed safely"
        }
        (false, false) => unreachable!("a limitation requires uncertain content"),
    };
    AnalysisLimitation {
        path: path.to_owned(),
        reason: ANALYSIS_LIMITATION_UNRESOLVED_VUE.to_owned(),
        message: format!(
            "{path} could not be analyzed: {detail}. The component stays unresolved, so this scan cannot safely move any candidate. Correct or exclude the component and regenerate the plan."
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TemplateTypeImport {
    pub module_specifier: String,
    pub imported_name: String,
}

pub(crate) fn template_type_imports(
    file: &AnalyzedSource,
    source: &str,
    analysis: &crate::vue_compiler_evidence::VueTemplateAnalysis,
) -> Option<Vec<TemplateTypeImport>> {
    if !analysis.complete {
        return None;
    }
    let mut dependencies = Vec::new();
    for expression in &analysis.expressions {
        let binding = crate::parser::simple_member_access_root(&expression.source)?;
        let mut matches = file.script_setup_ranges.iter().filter_map(|(start, end)| {
            let script = source.get(*start..*end)?;
            let local_range = (0, script.len());
            let type_name = crate::parser::top_level_binding_type(script, local_range, &binding)?;
            let imported = file.parsed.import_analysis.imports.iter().filter(|import| {
                import.is_type_only
                    && import.local_name == type_name
                    && import.statement_start >= *start
                    && import.statement_end <= *end
            });
            let mut imported = imported;
            let first = imported.next()?;
            imported.next().is_none().then(|| TemplateTypeImport {
                module_specifier: first.module_specifier.clone(),
                imported_name: first.imported_name.clone(),
            })
        });
        let dependency = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        dependencies.push(dependency);
    }
    dependencies.sort_by(|left, right| {
        left.module_specifier
            .cmp(&right.module_specifier)
            .then(left.imported_name.cmp(&right.imported_name))
    });
    dependencies.dedup();
    Some(dependencies)
}

/// Template and preprocessing constraints required by the controlled Vue compiler integration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ControlledCompilerSfc {
    /// Inline template text that the pinned compiler can compile without preprocessing.
    Compilable {
        template: String,
        template_start: Option<usize>,
    },
    /// The SFC cannot be compiled under the supported integration.
    Unsupported { reason: String },
}

/// Extracts an inline, unpreprocessed template for the Type Tune-controlled Vue compiler.
///
/// Script and style blocks are ignored except that preprocessors and external sources are rejected.
/// Custom blocks are unsupported because they can change SFC compilation.
pub(crate) fn extract_controlled_compiler_sfc(path: &str, source: &str) -> ControlledCompilerSfc {
    let bytes = source.as_bytes();
    let mut index = if source.starts_with('\u{feff}') { 3 } else { 0 };
    let mut saw_template = false;
    let mut template = String::new();
    let mut template_start = None;
    while index < bytes.len() {
        index = skip_whitespace(bytes, index);
        if index >= bytes.len() {
            break;
        }
        if bytes[index] != b'<' {
            return ControlledCompilerSfc::Unsupported {
                reason: format!(
                    "{path} has text outside a top-level block, so the component structure is ambiguous"
                ),
            };
        }
        if source[index..].starts_with("<!--") {
            let Some(comment_end) = find_comment_end(source, index) else {
                return ControlledCompilerSfc::Unsupported {
                    reason: format!("{path} has an unclosed HTML comment"),
                };
            };
            index = comment_end;
            continue;
        }
        if source[index..].starts_with("<!") || source[index..].starts_with("<?") {
            return ControlledCompilerSfc::Unsupported {
                reason: format!("{path} has an unsupported top-level markup declaration"),
            };
        }
        if source[index..].starts_with("</") {
            return ControlledCompilerSfc::Unsupported {
                reason: format!("{path} has an unexpected closing tag"),
            };
        }
        let Some(tag) = parse_start_tag(source, index) else {
            return ControlledCompilerSfc::Unsupported {
                reason: format!("{path} has a top-level tag that could not be parsed"),
            };
        };
        if let Some(reason) = unsupported_controlled_block(path, &tag) {
            return ControlledCompilerSfc::Unsupported { reason };
        }
        if tag.self_closing {
            if tag.name == "template" {
                if saw_template {
                    return ControlledCompilerSfc::Unsupported {
                        reason: format!("{path} has more than one <template> block"),
                    };
                }
                saw_template = true;
            }
            index = tag.open_end;
            continue;
        }
        let close = if tag.name == "template" {
            if saw_template {
                return ControlledCompilerSfc::Unsupported {
                    reason: format!("{path} has more than one <template> block"),
                };
            }
            saw_template = true;
            find_nested_end(source, tag.open_end, "template")
        } else {
            find_raw_end(source, tag.open_end, &tag.name)
        };
        let Some((content_end, after)) = close else {
            return ControlledCompilerSfc::Unsupported {
                reason: format!("{path} has an unclosed <{}> block", tag.name),
            };
        };
        if tag.name == "template" {
            template = source[tag.open_end..content_end].to_owned();
            template_start = Some(tag.open_end);
        }
        index = after;
    }
    ControlledCompilerSfc::Compilable {
        template,
        template_start,
    }
}

fn unsupported_controlled_block(path: &str, tag: &StartTag) -> Option<String> {
    if !matches!(tag.name.as_str(), "script" | "template" | "style") {
        return Some(format!(
            "{path} has a custom <{}> block that the controlled Vue compiler integration does not compile",
            tag.name
        ));
    }
    if tag.attributes.iter().any(|(name, _)| name == "src") {
        return Some(format!(
            "{path} has an external <{} src> block; the controlled Vue compiler integration compiles only inline SFC sources",
            tag.name
        ));
    }
    let langs = tag
        .attributes
        .iter()
        .filter(|(name, _)| name == "lang")
        .count();
    if langs > 1 {
        return Some(format!(
            "{path} has conflicting lang attributes on one <{}> block",
            tag.name
        ));
    }
    let lang = tag
        .attributes
        .iter()
        .find_map(|(name, value)| (name == "lang").then_some(value.as_deref()).flatten());
    match tag.name.as_str() {
        "template" => {
            if tag.attributes.iter().any(|(name, _)| name != "lang") {
                return Some(format!(
                    "{path} has unsupported <template> attributes; only an optional lang=\"html\" is accepted"
                ));
            }
            if !matches!(lang, None | Some("html")) {
                return Some(format!(
                    "{path} uses template preprocessing ({}); the controlled Vue compiler integration accepts only unpreprocessed HTML templates",
                    lang.unwrap_or("unknown")
                ));
            }
        }
        "style" => {
            if !matches!(lang, None | Some("css")) {
                return Some(format!(
                    "{path} uses style preprocessing ({}); SFC preprocessors are unsupported",
                    lang.unwrap_or("unknown")
                ));
            }
        }
        "script" if !matches!(lang, None | Some("js" | "ts" | "tsx")) => {
            return Some(format!(
                "{path} uses script preprocessing ({}); SFC preprocessors are unsupported",
                lang.unwrap_or("unknown")
            ));
        }
        _ => {}
    }
    None
}

fn skip_whitespace(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}

fn ascii_prefix_eq_ignore_case(bytes: &[u8], prefix: &[u8]) -> bool {
    bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn find_comment_end(source: &str, start: usize) -> Option<usize> {
    source[start + 4..]
        .find("-->")
        .map(|relative| start + 4 + relative + 3)
}

fn find_raw_end(source: &str, from: usize, name: &str) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let closing = format!("</{name}");
    let mut index = from;
    while index < bytes.len() {
        if bytes[index] == b'<' && ascii_prefix_eq_ignore_case(&bytes[index..], closing.as_bytes())
        {
            let mut cursor = index + closing.len();
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < bytes.len() && bytes[cursor] == b'>' {
                return Some((index, cursor + 1));
            }
        }
        index += 1;
    }
    None
}

fn find_nested_end(source: &str, from: usize, name: &str) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut index = from;
    let mut depth = 1i32;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        if source[index..].starts_with("<!--") {
            index = find_comment_end(source, index)?;
            continue;
        }
        if source[index..].starts_with("</") {
            if let Some((tag_name, after)) = parse_end_tag(source, index) {
                if tag_name == name {
                    depth -= 1;
                    if depth == 0 {
                        return Some((index, after));
                    }
                }
                index = after;
                continue;
            }
            index += 1;
            continue;
        }
        if let Some(tag) = parse_start_tag(source, index) {
            if tag.name == name && !tag.self_closing {
                depth += 1;
            }
            index = tag.open_end;
            continue;
        }
        index += 1;
    }
    None
}

fn parse_end_tag(source: &str, start: usize) -> Option<(String, usize)> {
    let bytes = source.as_bytes();
    if !source[start..].starts_with("</") {
        return None;
    }
    let mut index = start + 2;
    let name_start = index;
    if index >= bytes.len() || !is_name_start(bytes[index]) {
        return None;
    }
    index += 1;
    while index < bytes.len() && is_name_char(bytes[index]) {
        index += 1;
    }
    let name = source[name_start..index].to_ascii_lowercase();
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if index < bytes.len() && bytes[index] == b'>' {
        Some((name, index + 1))
    } else {
        None
    }
}

fn parse_start_tag(source: &str, start: usize) -> Option<StartTag> {
    let bytes = source.as_bytes();
    if start >= bytes.len() || bytes[start] != b'<' || source[start..].starts_with("</") {
        return None;
    }
    let mut index = start + 1;
    let name_start = index;
    if index >= bytes.len() || !is_name_start(bytes[index]) {
        return None;
    }
    index += 1;
    while index < bytes.len() && is_name_char(bytes[index]) {
        index += 1;
    }
    let name = source[name_start..index].to_ascii_lowercase();
    let mut attributes = Vec::new();
    loop {
        index = skip_whitespace(bytes, index);
        if index >= bytes.len() {
            return None;
        }
        if source[index..].starts_with("/>") {
            return Some(StartTag {
                name,
                attributes,
                open_end: index + 2,
                self_closing: true,
            });
        }
        if bytes[index] == b'>' {
            return Some(StartTag {
                name,
                attributes,
                open_end: index + 1,
                self_closing: false,
            });
        }
        let attribute_start = index;
        while index < bytes.len() && is_attribute_char(bytes[index]) {
            index += 1;
        }
        if index == attribute_start {
            return None;
        }
        let attribute_name = source[attribute_start..index].to_ascii_lowercase();
        index = skip_whitespace(bytes, index);
        let value = if index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            index = skip_whitespace(bytes, index);
            let (parsed, next) = parse_attribute_value(source, index)?;
            index = next;
            Some(parsed)
        } else {
            None
        };
        attributes.push((attribute_name, value));
    }
}

fn parse_attribute_value(source: &str, start: usize) -> Option<(String, usize)> {
    let bytes = source.as_bytes();
    if start >= bytes.len() {
        return None;
    }
    let quote = bytes[start];
    if quote == b'"' || quote == b'\'' {
        let mut index = start + 1;
        while index < bytes.len() && bytes[index] != quote {
            index += 1;
        }
        if index >= bytes.len() {
            return None;
        }
        let value = source[start + 1..index].to_ascii_lowercase();
        Some((value, index + 1))
    } else {
        let mut index = start;
        while index < bytes.len() && !bytes[index].is_ascii_whitespace() && bytes[index] != b'>' {
            index += 1;
        }
        if index == start {
            return None;
        }
        Some((source[start..index].to_ascii_lowercase(), index))
    }
}

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic()
}

fn is_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b':'
}

fn is_attribute_char(byte: u8) -> bool {
    !byte.is_ascii_whitespace() && !matches!(byte, b'"' | b'\'' | b'=' | b'>' | b'/')
}

#[cfg(test)]
mod tests {
    use super::{ControlledCompilerSfc, extract_controlled_compiler_sfc, parse_analysis_source};
    use crate::vue::SourceParse;

    #[test]
    fn controlled_compiler_extracts_inline_html_templates_and_rejects_preprocessors() {
        let source =
            "<script setup lang=\"ts\">const x = 1</script>\n<template><p v-pre>x</p></template>\n";
        assert_eq!(
            extract_controlled_compiler_sfc("Card.vue", source),
            ControlledCompilerSfc::Compilable {
                template: "<p v-pre>x</p>".into(),
                template_start: source.find("<p v-pre>")
            }
        );
        match extract_controlled_compiler_sfc("Card.vue", "<template lang=\"pug\">p hi</template>")
        {
            ControlledCompilerSfc::Unsupported { reason } => {
                assert!(reason.contains("preprocessing"), "{reason}");
            }
            other => panic!("expected unsupported preprocessor, got {other:?}"),
        }
        match extract_controlled_compiler_sfc("Card.vue", "<i18n>{}</i18n>") {
            ControlledCompilerSfc::Unsupported { reason } => {
                assert!(reason.contains("custom"), "{reason}");
            }
            other => panic!("expected unsupported custom block, got {other:?}"),
        }
    }

    #[test]
    fn static_css_whitelist_rejects_expressions_and_unknown_syntax() {
        for css in [
            "p { color: red; }",
            ".card { color: red; background: blue }",
            "",
        ] {
            let source = format!(
                "<script setup lang=\"ts\">const x = 1</script><style scoped>{css}</style>"
            );
            let SourceParse::Analyzed(file) = parse_analysis_source("Card.vue", &source).unwrap()
            else {
                panic!("expected analyzed")
            };
            assert!(!file.style_uncertain, "{css}");
        }
        for css in [
            "p { color: v-bind(color); }",
            "p { color: v-bind(\"({} as import('./x').T).name\"); }",
            "p { --color: red; }",
            "p { color: red",
            "p { color: red; }}",
            "p { color: /*x*/ red; }",
            r"p { color: \76-bind(x); }",
            "@import 'x.css';",
            ".card { color: $x; }",
            ".card { color: #{x}; }",
        ] {
            let source =
                format!("<script setup lang=\"ts\">const x = 1</script><style>{css}</style>");
            match parse_analysis_source("Card.vue", &source).unwrap() {
                SourceParse::Analyzed(file) => assert!(file.style_uncertain, "{css}"),
                SourceParse::Unsupported(_) => {}
                SourceParse::NoTypeScript => panic!("missing script"),
            }
        }
        for attrs in [
            "lang=\"scss\"",
            "lang=\"css\"",
            "src=\"./x.css\"",
            "module",
            "scoped scoped",
        ] {
            let source = format!(
                "<script setup lang=\"ts\">const x = 1</script><style {attrs}>p {{ color: red; }}</style>"
            );
            match parse_analysis_source("Card.vue", &source).unwrap() {
                SourceParse::Analyzed(file) => assert!(file.style_uncertain, "{attrs}"),
                SourceParse::Unsupported(_) => {}
                SourceParse::NoTypeScript => panic!("missing script"),
            }
        }
    }

    fn script_of(source: &str) -> String {
        match parse_analysis_source("src/Card.vue", source).expect("parses") {
            SourceParse::Analyzed(analyzed) => analyzed
                .parsed
                .import_analysis
                .imports
                .iter()
                .map(|import| import.imported_name.clone())
                .collect::<Vec<_>>()
                .join(","),
            other => panic!(
                "expected analyzed script, got {}",
                unsupported_message(other)
            ),
        }
    }

    fn unsupported_message(parsed: SourceParse) -> String {
        match parsed {
            SourceParse::Unsupported(limitation) => limitation.message,
            SourceParse::NoTypeScript => "no typescript".into(),
            SourceParse::Analyzed(_) => "analyzed".into(),
        }
    }

    #[test]
    fn parses_japanese_text_around_short_tags() {
        let source = "<template><p>へへへ</p></template>\n<script setup lang=\"ts\">\nimport type { User } from \"./types\";\n</script>\n";
        assert_eq!(script_of(source), "User");
    }

    #[test]
    fn preserves_script_offsets_in_the_original_file() {
        let source = "<template><div>{{ User }}</div></template>\n<script setup lang=\"ts\">\nimport type { User } from \"./types\";\n</script>\n";
        let SourceParse::Analyzed(analyzed) =
            parse_analysis_source("src/Card.vue", source).unwrap()
        else {
            panic!("expected script");
        };
        let import = &analyzed.parsed.import_analysis.imports[0];
        let quoted = &source[import.module_specifier_start..import.module_specifier_end];
        assert_eq!(quoted, "\"./types\"");
        assert!(
            analyzed
                .parsed
                .import_analysis
                .usage
                .binding_names
                .is_empty()
        );
    }

    #[test]
    fn ignores_typescript_looking_template_and_style_text() {
        let source = r#"
<template>
import type { User } from "./types";
const user: User = null;
</template>
<style>
import type { User } from "./types";
</style>
<script setup lang="ts">
const title = "User";
</script>
"#;
        match parse_analysis_source("src/Card.vue", source).unwrap() {
            SourceParse::Analyzed(analyzed) => {
                assert!(analyzed.parsed.import_analysis.imports.is_empty());
                assert!(
                    !analyzed
                        .parsed
                        .import_analysis
                        .usage
                        .binding_names
                        .contains("User")
                );
            }
            other => panic!("{}", unsupported_message(other)),
        }
    }

    #[test]
    fn reports_malformed_and_unsupported_scripts() {
        for source in [
            "<script setup lang=\"ts\">\nimport type { User } from './types';\n",
            "<script>\nimport type { User } from './types';\n</script>\n",
            "<script setup lang=\"js\">\nexport default {}\n</script>\n",
            "<script src=\"./card.ts\" lang=\"ts\"></script>\n",
            "<script lang=\"ts\"></script><script lang=\"ts\"></script>\n",
        ] {
            let parsed = parse_analysis_source("src/Card.vue", source).unwrap();
            assert!(
                matches!(parsed, SourceParse::Unsupported(_)),
                "{}",
                unsupported_message(parsed)
            );
        }
    }

    #[test]
    fn accepts_only_static_javascript_component_names() {
        for script in [
            "export default {}",
            "export default { name: 'Plain' };",
            "export default { name: \"日本語\", };",
        ] {
            let source = format!("<template></template><script>{script}</script>");
            assert!(
                matches!(
                    parse_analysis_source("Plain.vue", &source).unwrap(),
                    SourceParse::NoTypeScript
                ),
                "{script}"
            );
        }
        for script in [
            "import { User } from '@/model'; export default {}",
            "import { User } from '@/barrel'; export default {}",
            "export { User } from './barrel';",
            "/** @typedef {import('./model').User} User */ export default {}",
            "export default /** @type {import('./model').User} */ ({})",
            "export default { name: require('./model') }",
            "export default { name: import('./model') }",
            "export default { name: `Plain` }",
            "export default { name: '\\xZZ' }",
            "export default { name: 'Pl\\u0061in' }",
            "export default { name: value }",
            "export default { ...options }",
            "export default { ['name']: 'Plain' }",
            "export default { name: 'Plain', props: {} }",
            "export default { /* @typedef {import('./x').X} X */ name: 'Plain' }",
            "export default { name /* @type {import('./x').X} */: 'Plain' }",
            "export default { name: 'Plain' }; /* @typedef {import('./x').X} X */",
            "export default { name: 'Plain'",
        ] {
            let source = format!("<script lang=\"js\">{script}</script>");
            assert!(
                matches!(
                    parse_analysis_source("Plain.vue", &source).unwrap(),
                    SourceParse::Unsupported(_)
                ),
                "{script}"
            );
        }
        for source in [
            "<script setup>export default {}</script>",
            "<script lang>export default {}</script>",
            "<script>export default {}</script><script setup lang=\"ts\">const x = 1</script>",
            "<script src=\"./plain.js\"></script>",
            "<template>{{ (/** @type {import('./model').User} */ ({})).id }}</template><script>export default {}</script>",
            "<template><p>Plain</p></template><script>export default {}</script>",
            "<template src=\"./view.html\"></template><script>export default {}</script>",
            "<template lang=\"pug\"></template><script>export default {}</script>",
            "<template>{{ item }}</template><script>export default {}</script>",
            "<template><p :title=\"item\"></p></template><script>export default {}</script>",
            "<script>export default {}</script><style>.x { color: v-bind(color) }</style>",
            "<script>export default {}</script><custom src=\"./content\"></custom>",
            "<template>{{ (/** @type {import('./model').User} */ ({})).id }}</template>",
            "<template>{{ (/** @type {import('./model').User} */ ({})).id }}</template><script lang=\"ts\"/>",
        ] {
            assert!(
                matches!(
                    parse_analysis_source("Plain.vue", source).unwrap(),
                    SourceParse::Unsupported(_)
                ),
                "{source}"
            );
        }
    }

    #[test]
    fn recognizes_only_provably_static_template_markup() {
        for template in [
            "<div class=\"card\"><p>123</p></div>",
            "\r\n<div v-pre class=\"card\"><!-- static text --><p title='Greeting'>Hello World!</p></div>\r\n",
            "<section v-pre><div><span>日本語</span></div></section>",
        ] {
            let source = format!(
                "<template>{template}</template><script>export default {{ name: 'Plain' }}</script>"
            );
            assert!(
                matches!(
                    parse_analysis_source("Plain.vue", &source).unwrap(),
                    SourceParse::NoTypeScript
                ),
                "{template}"
            );
        }
        for template in [
            "<div>Hello World!</div>",
            "<div V-PRE>Hello World!</div>",
            "<div v-pre=\"true\">Hello World!</div>",
            "<div v-pre>{{ item }}</div>",
            "<div v-pre>{{ (/** @type {import('./model').User} */ ({})).id }}</div>",
            "<div :class=\"item\">123</div>",
            "<div @click=\"save\">123</div>",
            "<div v-bind=\"item\">123</div>",
            "<div v-pre><SomeComponent>text</SomeComponent></div>",
            "<div v-pre><p>unclosed</div>",
            "<div v-pre><!-- broken</div>",
            "<div v-pre class=\"x\" class=\"y\">text</div>",
            "<div v-pre><p title=\"{{foo}}\">text</p></div>",
        ] {
            let source =
                format!("<template>{template}</template><script>export default {{}}</script>");
            assert!(
                matches!(
                    parse_analysis_source("Plain.vue", &source).unwrap(),
                    SourceParse::Unsupported(_)
                ),
                "{template}"
            );
        }
    }

    #[test]
    fn shares_scope_between_script_and_script_setup() {
        let source = r#"
<script lang="ts">
import type { User } from "./types";
</script>
<script setup lang="ts">
defineProps<{ user: User }>();
</script>
"#;
        assert_eq!(script_of(source), "User");
        let SourceParse::Analyzed(analyzed) =
            parse_analysis_source("src/Card.vue", source).unwrap()
        else {
            panic!("expected script");
        };
        assert!(
            analyzed
                .parsed
                .import_analysis
                .usage
                .binding_names
                .contains("User")
        );
    }
}

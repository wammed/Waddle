use crate::ai_backend::error::{AiBackendError, AiResult};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Upper bound on raw model output accepted by the sanitizer to guard against pathological inputs.
pub const MAX_MODEL_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
const MAX_JSON_NESTING_DEPTH: usize = 256;

/// Supported reasoning block tag names (§6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThinkTagKind {
    Think,
    Thought,
}

impl ThinkTagKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Think => "think",
            Self::Thought => "thought",
        }
    }
}

/// Structural anomaly detected during stateful parsing of model output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SanitizeAnomaly {
    UnclosedThinkTag {
        tag: ThinkTagKind,
    },
    UnmatchedClosingThinkTag {
        tag: ThinkTagKind,
    },
    MismatchedClosingThinkTag {
        expected: ThinkTagKind,
        found: ThinkTagKind,
    },
    UnclosedCodeFence {
        fence_char: char,
        language: Option<String>,
    },
    InputTooLarge {
        bytes: usize,
        limit: usize,
    },
}

/// Extracted Markdown fenced code block outside `<think>` blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeFenceBlock {
    pub language: Option<String>,
    pub content: String,
}

/// Segment produced by the stateful lexical scanner without discarding unclosed content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OutputSegment {
    Text {
        content: String,
    },
    Thinking {
        tag: ThinkTagKind,
        content: String,
    },
    CodeFence {
        language: Option<String>,
        content: String,
    },
    UnclosedThinking {
        tag: ThinkTagKind,
        content: String,
    },
    UnclosedCodeFence {
        language: Option<String>,
        content: String,
    },
}

/// Full diagnostic output of the stateful parser.
/// Preserves unclosed/ambiguous segments for inspection instead of blindly deleting remaining text (§6.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelOutputDiagnostics {
    pub segments: Vec<OutputSegment>,
    pub anomalies: Vec<SanitizeAnomaly>,
}

impl ModelOutputDiagnostics {
    pub fn has_anomalies(&self) -> bool {
        !self.anomalies.is_empty()
    }
}

/// Clean model output after balanced `<think>` extraction and fence parsing (§6.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizedOutput {
    /// Visible non-thinking text (prose + code fence contents in order).
    pub visible_text: String,
    /// Prose segments outside both `<think>` blocks and code fences.
    pub prose_segments: Vec<String>,
    /// Extracted `<think>` / `<thought>` contents.
    pub thinking_blocks: Vec<String>,
    /// Extracted balanced code fences outside thinking blocks.
    pub code_fence_blocks: Vec<CodeFenceBlock>,
}

/// Validated structured output produced by unique JSON extraction + schema deserialization (§6.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedModelOutput<T> {
    pub value: T,
    pub raw_json: String,
    pub sanitized: SanitizedOutput,
}

#[derive(Debug, Clone)]
struct OpenThinking {
    tag: ThinkTagKind,
    buffer: String,
}

#[derive(Debug, Clone)]
struct OpenFence {
    fence_char: u8,
    fence_len: usize,
    language: Option<String>,
    content: String,
}

/// Parses raw model output with a stateful scanner tracking `<think>`/`<thought>` nesting,
/// Markdown code fences, and JSON string literals inside JSON objects.
///
/// Never blindly deletes remaining text when tags or fences are unclosed; instead records
/// anomalies and preserves the unclosed segments in `ModelOutputDiagnostics`.
pub fn parse_model_output_diagnostics(raw: &str) -> ModelOutputDiagnostics {
    if raw.len() > MAX_MODEL_OUTPUT_BYTES {
        return ModelOutputDiagnostics {
            segments: Vec::new(),
            anomalies: vec![SanitizeAnomaly::InputTooLarge {
                bytes: raw.len(),
                limit: MAX_MODEL_OUTPUT_BYTES,
            }],
        };
    }

    let bytes = raw.as_bytes();
    let mut segments: Vec<OutputSegment> = Vec::new();
    let mut anomalies: Vec<SanitizeAnomaly> = Vec::new();

    let mut text_buf = String::new();
    let mut think_stack: Vec<OpenThinking> = Vec::new();
    let mut fence_state: Option<OpenFence> = None;

    let mut pos = 0usize;
    while pos < bytes.len() {
        // 1. Inside <think>/<thought> block (outermost frame holds accumulated content)
        if !think_stack.is_empty() {
            // Skip valid JSON objects atomically so "</think>" inside a JSON string
            // does not prematurely terminate the thinking block.
            if bytes[pos] == b'{' {
                if let Some(json_len) = scan_valid_json_object_end(&raw[pos..]) {
                    think_stack[0].buffer.push_str(&raw[pos..pos + json_len]);
                    pos += json_len;
                    continue;
                }
            }

            if let Some((is_closing, tag, tag_len)) = parse_think_tag(&raw[pos..]) {
                if !is_closing {
                    think_stack.push(OpenThinking {
                        tag,
                        buffer: String::new(),
                    });
                    if think_stack.len() > 1 {
                        think_stack[0].buffer.push_str(&raw[pos..pos + tag_len]);
                    }
                    pos += tag_len;
                    continue;
                } else {
                    let top_tag = think_stack.last().map(|t| t.tag);
                    if top_tag == Some(tag) {
                        let popped = think_stack.pop().expect("non-empty think_stack");
                        pos += tag_len;
                        if think_stack.is_empty() {
                            segments.push(OutputSegment::Thinking {
                                tag: popped.tag,
                                content: popped.buffer,
                            });
                        } else {
                            think_stack[0].buffer.push_str(&raw[pos - tag_len..pos]);
                        }
                        continue;
                    } else if let Some(expected) = top_tag {
                        anomalies.push(SanitizeAnomaly::MismatchedClosingThinkTag {
                            expected,
                            found: tag,
                        });
                        think_stack[0].buffer.push_str(&raw[pos..pos + tag_len]);
                        pos += tag_len;
                        continue;
                    }
                }
            }

            let ch = raw[pos..].chars().next().expect("valid utf8 char");
            think_stack[0].buffer.push(ch);
            pos += ch.len_utf8();
            continue;
        }

        // 2. Inside Markdown code fence (outside <think>)
        if let Some(mut open_fence) = fence_state.take() {
            if is_line_start(bytes, pos) {
                if let Some(close_len) = match_closing_fence_line(
                    &raw[pos..],
                    open_fence.fence_char,
                    open_fence.fence_len,
                ) {
                    segments.push(OutputSegment::CodeFence {
                        language: open_fence.language,
                        content: open_fence.content,
                    });
                    pos += close_len;
                    continue;
                }
            }

            // Atomic JSON object consumption ensures ``` or <think> inside JSON string literals
            // cannot prematurely close the fence or confuse tag parsing.
            if bytes[pos] == b'{' {
                if let Some(json_len) = scan_valid_json_object_end(&raw[pos..]) {
                    open_fence.content.push_str(&raw[pos..pos + json_len]);
                    pos += json_len;
                    fence_state = Some(open_fence);
                    continue;
                }
            }

            let ch = raw[pos..].chars().next().expect("valid utf8 char");
            open_fence.content.push(ch);
            pos += ch.len_utf8();
            fence_state = Some(open_fence);
            continue;
        }

        // 3. Normal mode (outside both <think> and Markdown code fences)
        if bytes[pos] == b'{' {
            if let Some(json_len) = scan_valid_json_object_end(&raw[pos..]) {
                text_buf.push_str(&raw[pos..pos + json_len]);
                pos += json_len;
                continue;
            }
        }

        if let Some((is_closing, tag, tag_len)) = parse_think_tag(&raw[pos..]) {
            if !is_closing {
                flush_text_segment(&mut text_buf, &mut segments);
                think_stack.push(OpenThinking {
                    tag,
                    buffer: String::new(),
                });
                pos += tag_len;
                continue;
            } else {
                // Unmatched closing tag: record anomaly and preserve surrounding output.
                anomalies.push(SanitizeAnomaly::UnmatchedClosingThinkTag { tag });
                text_buf.push_str(&raw[pos..pos + tag_len]);
                pos += tag_len;
                continue;
            }
        }

        if let Some(fence_open) = try_open_code_fence(raw, pos) {
            flush_text_segment(&mut text_buf, &mut segments);
            match fence_open {
                FenceOpenResult::SingleLine {
                    language,
                    content,
                    consumed,
                } => {
                    segments.push(OutputSegment::CodeFence { language, content });
                    pos += consumed;
                }
                FenceOpenResult::MultiLine {
                    fence_char,
                    fence_len,
                    language,
                    consumed,
                } => {
                    fence_state = Some(OpenFence {
                        fence_char,
                        fence_len,
                        language,
                        content: String::new(),
                    });
                    pos += consumed;
                }
            }
            continue;
        }

        let ch = raw[pos..].chars().next().expect("valid utf8 char");
        text_buf.push(ch);
        pos += ch.len_utf8();
    }

    flush_text_segment(&mut text_buf, &mut segments);

    // Handle any unclosed structures at EOF without discarding their content.
    if let Some(open_fence) = fence_state {
        anomalies.push(SanitizeAnomaly::UnclosedCodeFence {
            fence_char: open_fence.fence_char as char,
            language: open_fence.language.clone(),
        });
        segments.push(OutputSegment::UnclosedCodeFence {
            language: open_fence.language,
            content: open_fence.content,
        });
    }

    if !think_stack.is_empty() {
        let outermost = think_stack.remove(0);
        // Report outermost (or deepest) unclosed think tag; if nested, report each unclosed tag.
        anomalies.push(SanitizeAnomaly::UnclosedThinkTag { tag: outermost.tag });
        for inner in think_stack {
            anomalies.push(SanitizeAnomaly::UnclosedThinkTag { tag: inner.tag });
        }
        segments.push(OutputSegment::UnclosedThinking {
            tag: outermost.tag,
            content: outermost.buffer,
        });
    }

    ModelOutputDiagnostics {
        segments,
        anomalies,
    }
}

fn flush_text_segment(text_buf: &mut String, segments: &mut Vec<OutputSegment>) {
    if !text_buf.is_empty() {
        segments.push(OutputSegment::Text {
            content: std::mem::take(text_buf),
        });
    }
}

fn is_line_start(bytes: &[u8], pos: usize) -> bool {
    pos == 0 || bytes[pos - 1] == b'\n'
}

/// Parses `<think>`, `</think>`, `<thought>`, `</thought>` (ASCII case-insensitive, optional
/// trailing horizontal whitespace before `>`).
fn parse_think_tag(slice: &str) -> Option<(bool, ThinkTagKind, usize)> {
    let bytes = slice.as_bytes();
    if bytes.first() != Some(&b'<') {
        return None;
    }

    let mut idx = 1usize;
    let is_closing = if bytes.get(idx) == Some(&b'/') {
        idx += 1;
        true
    } else {
        false
    };

    // Allow optional spaces immediately after `</` or `<`? Strict XML-style `<think>` or `</ think >`:
    // Reject `< think>` to avoid prose `<` comparisons, allow optional spaces after `/` or before `>`.
    if is_closing {
        while matches!(bytes.get(idx), Some(b' ' | b'\t')) {
            idx += 1;
        }
    }

    let rest = slice.get(idx..)?;
    let (kind, name_len) = if starts_with_ignore_ascii_case(rest, "thought") {
        (ThinkTagKind::Thought, 7)
    } else if starts_with_ignore_ascii_case(rest, "think") {
        (ThinkTagKind::Think, 5)
    } else {
        return None;
    };
    idx += name_len;

    // Must be followed by optional horizontal whitespace then '>' (prevents matching <thinking>).
    while matches!(bytes.get(idx), Some(b' ' | b'\t')) {
        idx += 1;
    }
    if bytes.get(idx) == Some(&b'>') {
        Some((is_closing, kind, idx + 1))
    } else {
        None
    }
}

fn starts_with_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    haystack
        .get(..needle.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(needle))
}

enum FenceOpenResult {
    SingleLine {
        language: Option<String>,
        content: String,
        consumed: usize,
    },
    MultiLine {
        fence_char: u8,
        fence_len: usize,
        language: Option<String>,
        consumed: usize,
    },
}

fn try_open_code_fence(raw: &str, pos: usize) -> Option<FenceOpenResult> {
    let bytes = raw.as_bytes();
    let line_start = is_line_start(bytes, pos);

    let mut idx = pos;
    if line_start {
        // CommonMark allows 0..=3 leading spaces before a fenced code block.
        let mut spaces = 0usize;
        while spaces < 3 && bytes.get(idx) == Some(&b' ') {
            idx += 1;
            spaces += 1;
        }
    }

    let fence_char = *bytes.get(idx)?;
    if fence_char != b'`' && (fence_char != b'~' || !line_start) {
        return None;
    }

    let fence_start = idx;
    while bytes.get(idx) == Some(&fence_char) {
        idx += 1;
    }
    let fence_len = idx - fence_start;
    if fence_len < 3 {
        return None;
    }

    // Read until end of current line
    let line_end = raw[idx..]
        .find('\n')
        .map(|rel| idx + rel)
        .unwrap_or(raw.len());
    let after_open = raw[idx..line_end].trim_end_matches('\r');

    // Check for single-line fenced block (backticks only), e.g.:
    // ```json {"command": "ls"} ```  or  ```{"command": "ls"}```
    if fence_char == b'`' {
        if let Some((lang, single_content)) = try_split_single_line_fence(after_open, fence_len) {
            let consumed = if line_end < raw.len() {
                line_end + 1 - pos
            } else {
                raw.len() - pos
            };
            return Some(FenceOpenResult::SingleLine {
                language: lang,
                content: single_content,
                consumed,
            });
        }
    }

    // Standard multi-line fence opener: info string must not contain backticks for backtick fences
    // unless it's a single-line unclosed fence like ```json {"command": "ls"} (caught on EOF!).
    let language = extract_fence_language(after_open);
    let consumed = if line_end < raw.len() {
        line_end + 1 - pos
    } else {
        raw.len() - pos
    };

    // Preserve any inline payload on the same line if model wrote ```json {"a": 1}\n...
    let inline_tail = strip_language_prefix(after_open, language.as_deref());
    if !inline_tail.is_empty() {
        // Rewind consumed so the inline tail becomes part of the fence body!
        let tail_offset = raw[idx..line_end]
            .find(inline_tail)
            .map(|rel| idx + rel - pos)
            .unwrap_or(consumed);
        return Some(FenceOpenResult::MultiLine {
            fence_char,
            fence_len,
            language,
            consumed: tail_offset,
        });
    }

    Some(FenceOpenResult::MultiLine {
        fence_char,
        fence_len,
        language,
        consumed,
    })
}

fn try_split_single_line_fence(
    after_open: &str,
    fence_len: usize,
) -> Option<(Option<String>, String)> {
    let trimmed_end = after_open.trim_end_matches([' ', '\t']);
    let trailing_ticks = trimmed_end
        .as_bytes()
        .iter()
        .rev()
        .take_while(|&&b| b == b'`')
        .count();

    if trailing_ticks < fence_len || trailing_ticks == trimmed_end.len() {
        return None;
    }

    let inner = &trimmed_end[..trimmed_end.len() - trailing_ticks];
    // Ensure the opening part wasn't just empty or overlapping
    let trimmed_inner = inner.trim();
    if trimmed_inner.is_empty() {
        return Some((None, String::new()));
    }

    // Extract optional language tag if followed by whitespace or '{'
    if let Some(lang) = extract_fence_language(trimmed_inner) {
        let rest = strip_language_prefix(trimmed_inner, Some(&lang));
        if !rest.is_empty() {
            return Some((Some(lang), rest.to_string()));
        }
    }

    Some((None, trimmed_inner.to_string()))
}

fn extract_fence_language(after_open: &str) -> Option<String> {
    let trimmed = after_open.trim_start_matches([' ', '\t']);
    if trimmed.is_empty() || trimmed.starts_with('{') || trimmed.starts_with('[') {
        return None;
    }
    let token_end = trimmed
        .find(|c: char| c.is_whitespace() || c == '{' || c == '[' || c == '`')
        .unwrap_or(trimmed.len());
    let candidate = &trimmed[..token_end];
    if !candidate.is_empty()
        && candidate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '+')
    {
        Some(candidate.to_ascii_lowercase())
    } else {
        None
    }
}

fn strip_language_prefix<'a>(after_open: &'a str, language: Option<&str>) -> &'a str {
    let trimmed = after_open.trim_start_matches([' ', '\t']);
    match language {
        Some(lang) if trimmed.len() >= lang.len() => trimmed[lang.len()..].trim(),
        _ => trimmed.trim(),
    }
}

fn match_closing_fence_line(slice: &str, fence_char: u8, min_len: usize) -> Option<usize> {
    let bytes = slice.as_bytes();
    let mut idx = 0usize;
    let mut spaces = 0usize;
    while spaces < 3 && bytes.get(idx) == Some(&b' ') {
        idx += 1;
        spaces += 1;
    }
    let fence_start = idx;
    while bytes.get(idx) == Some(&fence_char) {
        idx += 1;
    }
    if idx - fence_start < min_len {
        return None;
    }
    while matches!(bytes.get(idx), Some(b' ' | b'\t')) {
        idx += 1;
    }
    match bytes.get(idx) {
        None => Some(idx),
        Some(b'\n') => Some(idx + 1),
        Some(b'\r') if bytes.get(idx + 1) == Some(&b'\n') => Some(idx + 2),
        _ => None,
    }
}

/// Scans a balanced JSON object `{...}` or array `[...]` starting at `slice[0]`, respecting JSON
/// string escapes, and verifies with `serde_json` that it parses as a valid `Object` or `Array`.
fn scan_valid_json_value_end(slice: &str, allow_array: bool) -> Option<(usize, bool)> {
    let bytes = slice.as_bytes();
    let (open_ch, close_ch, expect_object) = match bytes.first() {
        Some(&b'{') => (b'{', b'}', true),
        Some(&b'[') if allow_array => (b'[', b']', false),
        _ => return None,
    };

    let mut depth = 0usize;
    let mut in_string = false;
    let mut escape_next = false;

    for (idx, &b) in bytes.iter().enumerate() {
        if in_string {
            if escape_next {
                escape_next = false;
                continue;
            }
            match b {
                b'\\' => escape_next = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }

        if b == b'"' {
            in_string = true;
        } else if b == open_ch {
            depth += 1;
            if depth > MAX_JSON_NESTING_DEPTH {
                return None;
            }
        } else if b == close_ch {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                let candidate = &slice[..=idx];
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(candidate) {
                    let is_expected = if expect_object {
                        val.is_object()
                    } else {
                        val.is_array()
                    };
                    if is_expected {
                        return Some((idx + 1, expect_object));
                    }
                }
                return None;
            }
        }
    }

    None
}

fn scan_valid_json_object_end(slice: &str) -> Option<usize> {
    scan_valid_json_value_end(slice, false).map(|(len, _)| len)
}

/// Sanitizes model output using the common stateful parser (§6.4).
///
/// Rejects unclosed/unmatched/mismatched `<think>` tags or unclosed Markdown code fences
/// with `AiBackendError::MalformedModelOutput` instead of deleting remaining text.
pub fn sanitize_model_output(raw: &str) -> AiResult<SanitizedOutput> {
    let diagnostics = parse_model_output_diagnostics(raw);
    if let Some(anomaly) = diagnostics.anomalies.first() {
        return Err(anomaly_to_error(anomaly, raw));
    }

    let mut visible_parts: Vec<String> = Vec::new();
    let mut prose_segments: Vec<String> = Vec::new();
    let mut thinking_blocks: Vec<String> = Vec::new();
    let mut code_fence_blocks: Vec<CodeFenceBlock> = Vec::new();

    for segment in diagnostics.segments {
        match segment {
            OutputSegment::Text { content } => {
                let trimmed = content.trim();
                if !trimmed.is_empty() {
                    prose_segments.push(trimmed.to_string());
                    visible_parts.push(trimmed.to_string());
                }
            }
            OutputSegment::Thinking { content, .. } => {
                thinking_blocks.push(content.trim().to_string());
            }
            OutputSegment::CodeFence { language, content } => {
                let trimmed = content.trim().to_string();
                if !trimmed.is_empty() {
                    visible_parts.push(trimmed.clone());
                }
                code_fence_blocks.push(CodeFenceBlock {
                    language,
                    content: trimmed,
                });
            }
            OutputSegment::UnclosedThinking { .. } | OutputSegment::UnclosedCodeFence { .. } => {
                return Err(AiBackendError::malformed_model_output(
                    "unclosed block encountered during sanitization",
                    raw,
                ));
            }
        }
    }

    Ok(SanitizedOutput {
        visible_text: visible_parts.join("\n"),
        prose_segments,
        thinking_blocks,
        code_fence_blocks,
    })
}

fn anomaly_to_error(anomaly: &SanitizeAnomaly, raw: &str) -> AiBackendError {
    let reason = match anomaly {
        SanitizeAnomaly::UnclosedThinkTag { tag } => {
            format!("unclosed <{}> block in model output", tag.as_str())
        }
        SanitizeAnomaly::UnmatchedClosingThinkTag { tag } => {
            format!("unmatched </{}> closing tag in model output", tag.as_str())
        }
        SanitizeAnomaly::MismatchedClosingThinkTag { expected, found } => format!(
            "mismatched closing tag </{}> while <{}> was open",
            found.as_str(),
            expected.as_str()
        ),
        SanitizeAnomaly::UnclosedCodeFence {
            fence_char,
            language,
        } => match language {
            Some(lang) => {
                format!("unclosed markdown code fence ({fence_char}{fence_char}{fence_char}{lang})")
            }
            None => format!("unclosed markdown code fence ({fence_char}{fence_char}{fence_char})"),
        },
        SanitizeAnomaly::InputTooLarge { bytes, limit } => {
            format!("model output size ({bytes} bytes) exceeded limit ({limit} bytes)")
        }
    };
    AiBackendError::malformed_model_output(reason, raw)
}

fn is_json_compatible_fence(language: Option<&str>) -> bool {
    matches!(
        language,
        None | Some("json" | "jsonc" | "json5" | "javascript" | "js" | "text" | "txt")
    )
}

#[derive(Debug, Default)]
struct JsonScanResult {
    objects: Vec<String>,
    broken_detected: bool,
}

fn scan_json_objects_in_slice(slice: &str, strict_fence: bool) -> JsonScanResult {
    let bytes = slice.as_bytes();
    let mut result = JsonScanResult::default();
    let mut pos = 0usize;

    while pos < bytes.len() {
        if bytes[pos] == b'{' || bytes[pos] == b'[' {
            if let Some((len, is_object)) = scan_valid_json_value_end(&slice[pos..], true) {
                if is_object {
                    result.objects.push(slice[pos..pos + len].to_string());
                } else if strict_fence {
                    // Explicit JSON fence containing an array instead of an object is a schema error.
                    result.broken_detected = true;
                }
                pos += len;
                continue;
            }
            if bytes[pos] == b'{' && (strict_fence || looks_like_json_object_start(&slice[pos..])) {
                result.broken_detected = true;
            }
        }
        let ch = slice[pos..].chars().next().expect("valid utf8 char");
        pos += ch.len_utf8();
    }

    if strict_fence && result.objects.is_empty() && !slice.trim().is_empty() {
        result.broken_detected = true;
    }

    result
}

fn looks_like_json_object_start(slice: &str) -> bool {
    let after_brace = slice[1..].trim_start();
    after_brace.starts_with('"') || after_brace.starts_with('}')
}

/// Extracts a unique JSON object candidate outside `<think>` blocks and deserializes it into `T` (§6.4).
///
/// Fails closed with `AiBackendError::MalformedModelOutput` when:
/// - `<think>` tags or code fences are unbalanced/unclosed
/// - zero JSON object candidates exist
/// - multiple ambiguous JSON object candidates exist (no automatic selection)
/// - any broken JSON candidate is detected
/// - schema deserialization into `T` fails
pub fn extract_structured_output<T: DeserializeOwned>(
    raw: &str,
) -> AiResult<ValidatedModelOutput<T>> {
    extract_structured_output_with(raw, |_| Ok(()))
}

/// Same as `extract_structured_output`, plus an additional domain validator closure.
pub fn extract_structured_output_with<T, F>(
    raw: &str,
    validator: F,
) -> AiResult<ValidatedModelOutput<T>>
where
    T: DeserializeOwned,
    F: Fn(&T) -> Result<(), String>,
{
    let sanitized = sanitize_model_output(raw)?;
    let mut candidates: Vec<String> = Vec::new();
    let mut broken_detected = false;

    for fence in &sanitized.code_fence_blocks {
        if is_json_compatible_fence(fence.language.as_deref()) {
            let strict = matches!(fence.language.as_deref(), Some("json" | "jsonc" | "json5"));
            let scan = scan_json_objects_in_slice(&fence.content, strict);
            if scan.broken_detected {
                broken_detected = true;
            }
            candidates.extend(scan.objects);
        }
    }

    for prose in &sanitized.prose_segments {
        let scan = scan_json_objects_in_slice(prose, false);
        if scan.broken_detected {
            broken_detected = true;
        }
        candidates.extend(scan.objects);
    }

    if broken_detected {
        return Err(AiBackendError::malformed_model_output(
            "broken or incomplete JSON object candidate in model output",
            raw,
        ));
    }

    if candidates.is_empty() {
        return Err(AiBackendError::malformed_model_output(
            "no valid JSON object candidate found in model output",
            raw,
        ));
    }

    if candidates.len() > 1 {
        return Err(AiBackendError::malformed_model_output(
            format!(
                "multiple ambiguous JSON object candidates ({}) found; automatic selection refused",
                candidates.len()
            ),
            raw,
        ));
    }

    let raw_json = candidates.into_iter().next().expect("single candidate");
    let value = serde_json::from_str::<T>(&raw_json).map_err(|err| {
        AiBackendError::malformed_model_output(
            format!("JSON candidate failed expected schema validation: {err}"),
            raw,
        )
    })?;

    if let Err(reason) = validator(&value) {
        return Err(AiBackendError::malformed_model_output(
            format!("JSON candidate failed domain validation: {reason}"),
            raw,
        ));
    }

    Ok(ValidatedModelOutput {
        value,
        raw_json,
        sanitized,
    })
}

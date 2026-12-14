use crate::ai_backend::types::{
    ModelContextInfo, CONTEXT_INPUT_BUDGET_PERCENT, UNKNOWN_CONTEXT_INPUT_TOKEN_LIMIT,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Origin of the computed input token budget (§6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetSource {
    /// Computed as 65% of the model's reported context window.
    KnownContextRatio,
    /// Model context limit was `Unknown`; applied the fixed 8,192-token input fallback cap.
    UnknownFallbackLimit,
}

/// Dynamic input token budget computed per §6.4.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenBudget {
    pub model: String,
    pub known_context_limit: Option<u32>,
    pub input_limit: u32,
    pub reserved_tokens: Option<u32>,
    pub source: BudgetSource,
}

impl TokenBudget {
    /// Calculates the input token budget from `ModelContextInfo` using the fixed §6.4 constants:
    /// - Known `context_length`: 65% for input, remaining 35% strictly reserved (never diverted to input).
    ///   If `context_length < 8192`, the smaller 65% budget is used (never raised to 8192).
    /// - Unknown (`None` or `0`): independent input cap of `8192` tokens.
    pub fn from_context_info(info: &ModelContextInfo) -> Self {
        match info.context_length.filter(|&len| len > 0) {
            Some(ctx_len) => {
                let raw_65 =
                    (u64::from(ctx_len) * u64::from(CONTEXT_INPUT_BUDGET_PERCENT)) / 100;
                let input_limit = u32::try_from(raw_65)
                    .unwrap_or(ctx_len)
                    .min(ctx_len);
                let reserved = ctx_len.saturating_sub(input_limit);
                Self {
                    model: info.model.clone(),
                    known_context_limit: Some(ctx_len),
                    input_limit,
                    reserved_tokens: Some(reserved),
                    source: BudgetSource::KnownContextRatio,
                }
            }
            None => Self {
                model: info.model.clone(),
                known_context_limit: None,
                input_limit: UNKNOWN_CONTEXT_INPUT_TOKEN_LIMIT,
                reserved_tokens: None,
                source: BudgetSource::UnknownFallbackLimit,
            },
        }
    }
}

/// Eviction/retention priority for prompt context segments when input exceeds `TokenBudget` (§6.4).
/// Lower ordinal = higher priority; `SafetyPolicy` is non-droppable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextSegmentPriority {
    /// Safety guardrails and Rust policy constraints (must never be cut to fit budget).
    SafetyPolicy = 0,
    /// User task instructions, system framing, and required output schema.
    TaskInstruction = 1,
    /// Current step state, active command, or immediate error context.
    CurrentStepContext = 2,
    /// Recent command/step history.
    RecentHistory = 3,
    /// Older summarized history.
    OlderHistory = 4,
    /// Low-priority verbose outputs.
    LowPriorityOutput = 5,
}

/// Candidate input segment considered during budget allocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetSegment {
    pub id: String,
    pub priority: ContextSegmentPriority,
    pub estimated_tokens: u32,
    /// Higher value indicates newer / more recent item within the same priority tier.
    pub recency_order: u64,
}

impl BudgetSegment {
    pub fn from_text(
        id: impl Into<String>,
        priority: ContextSegmentPriority,
        text: &str,
        recency_order: u64,
    ) -> Self {
        Self {
            id: id.into(),
            priority,
            estimated_tokens: estimate_tokens(text),
            recency_order,
        }
    }
}

/// Result of allocating segments against a `TokenBudget` (§6.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetAllocation {
    pub budget: TokenBudget,
    pub included_ids: Vec<String>,
    pub dropped_ids: Vec<String>,
    pub used_tokens: u32,
    pub remaining_tokens: u32,
    pub safety_policy_tokens: u32,
    pub budget_exceeded_by_safety_policy: bool,
}

/// Conservative local token estimator (handles both ASCII code and multi-byte/CJK text safely).
pub fn estimate_tokens(text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    let mut ascii_bytes = 0u64;
    let mut non_ascii_chars = 0u64;
    for ch in text.chars() {
        if ch.is_ascii() {
            ascii_bytes += 1;
        } else {
            non_ascii_chars += 1;
        }
    }
    // ~4 ASCII chars/token (ceiling) + ~1 token per non-ASCII char (conservative for Japanese/CJK).
    let ascii_tokens = ascii_bytes.div_ceil(4);
    let total = ascii_tokens.saturating_add(non_ascii_chars).max(1);
    u32::try_from(total).unwrap_or(u32::MAX)
}

/// Allocates segments within `budget.input_limit` following §6.4 priority order:
/// 1. `SafetyPolicy` segments are ALWAYS included and NEVER trimmed/dropped.
/// 2. Remaining tiers are filled in order: `TaskInstruction` -> `CurrentStepContext` ->
///    `RecentHistory` -> `OlderHistory` -> `LowPriorityOutput` (newest `recency_order` first).
pub fn allocate_token_budget(
    budget: &TokenBudget,
    segments: &[BudgetSegment],
) -> BudgetAllocation {
    let mut safety_policy_tokens = 0u32;
    let mut used_tokens = 0u32;
    let mut included_set: HashSet<usize> = HashSet::new();

    // 1. Unconditionally reserve all SafetyPolicy segments first.
    for (idx, seg) in segments.iter().enumerate() {
        if seg.priority == ContextSegmentPriority::SafetyPolicy {
            included_set.insert(idx);
            safety_policy_tokens = safety_policy_tokens.saturating_add(seg.estimated_tokens);
            used_tokens = used_tokens.saturating_add(seg.estimated_tokens);
        }
    }

    let budget_exceeded_by_safety_policy = used_tokens > budget.input_limit;

    // 2. Sort remaining optional segments by (priority asc, recency_order desc, original idx asc).
    let mut optional_indices: Vec<usize> = (0..segments.len())
        .filter(|idx| !included_set.contains(idx))
        .collect();
    optional_indices.sort_by(|&a, &b| {
        let sa = &segments[a];
        let sb = &segments[b];
        sa.priority
            .cmp(&sb.priority)
            .then_with(|| sb.recency_order.cmp(&sa.recency_order))
            .then_with(|| a.cmp(&b))
    });

    for idx in optional_indices {
        let seg = &segments[idx];
        let candidate_total = used_tokens.saturating_add(seg.estimated_tokens);
        if candidate_total <= budget.input_limit {
            included_set.insert(idx);
            used_tokens = candidate_total;
        }
    }

    let mut included_ids = Vec::new();
    let mut dropped_ids = Vec::new();
    for (idx, seg) in segments.iter().enumerate() {
        if included_set.contains(&idx) {
            included_ids.push(seg.id.clone());
        } else {
            dropped_ids.push(seg.id.clone());
        }
    }

    BudgetAllocation {
        budget: budget.clone(),
        included_ids,
        dropped_ids,
        used_tokens,
        remaining_tokens: budget.input_limit.saturating_sub(used_tokens),
        safety_policy_tokens,
        budget_exceeded_by_safety_policy,
    }
}

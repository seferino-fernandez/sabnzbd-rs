//! Bounds the text sent in a completed read.

use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock};

/// Argument names a caller can pass to shrink an oversized read result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Narrowing {
    primary: &'static [&'static str],
    filters: &'static [&'static str],
}

impl Narrowing {
    /// Narrowing arguments without a separate filter group.
    pub(super) const fn new(primary: &'static [&'static str]) -> Self {
        Self {
            primary,
            filters: &[],
        }
    }

    /// Primary narrowing arguments followed by a filter group.
    pub(super) const fn with_filters(
        primary: &'static [&'static str],
        filters: &'static [&'static str],
    ) -> Self {
        Self { primary, filters }
    }

    /// Every declared argument name referenced by this narrowing guidance.
    #[cfg(test)]
    pub(super) fn arguments(self) -> impl Iterator<Item = &'static str> {
        self.primary.iter().chain(self.filters).copied()
    }

    /// Formats the narrowing clause used in `response_too_large:` diagnostics.
    pub(super) fn render(self) -> String {
        if self.filters.is_empty() {
            return match self.primary {
                [] => String::new(),
                [only] => (*only).to_owned(),
                [first, second] => format!("{first} and {second}"),
                [head @ .., last] => format!("{}, and {last}", head.join(", ")),
            };
        }
        format!(
            "{}, and the filters {}",
            self.primary.join(", "),
            self.filters.join(", ")
        )
    }
}

pub(super) fn min_response_bytes_for(
    narrowings: impl IntoIterator<Item = Option<Narrowing>>,
) -> usize {
    narrowings
        .into_iter()
        .map(|narrowing| overflow_text(usize::MAX, usize::MAX - 1, narrowing).len())
        .max()
        .unwrap_or_else(|| overflow_text(usize::MAX, usize::MAX - 1, None).len())
}

pub(super) fn enforce(
    response: CallToolResponse,
    max_bytes: usize,
    narrowing: Option<Narrowing>,
) -> CallToolResponse {
    let CallToolResponse::Complete(result) = &response else {
        return response;
    };
    // The compact text already contains any masks applied by core.
    let size = result
        .content
        .iter()
        .filter_map(ContentBlock::as_text)
        .map(|block| block.text.len())
        .sum::<usize>();
    if size <= max_bytes {
        return response;
    }

    CallToolResult::error(vec![ContentBlock::text(overflow_text(
        size, max_bytes, narrowing,
    ))])
    .into()
}

fn overflow_text(size: usize, max_bytes: usize, narrowing: Option<Narrowing>) -> String {
    let guidance = match narrowing {
        Some(arguments) => format!("Narrow the result with {}.", arguments.render()),
        None => "This tool has no narrowing arguments. The operator can raise max_response_bytes."
            .to_owned(),
    };
    format!("response_too_large: result is {size} bytes, budget is {max_bytes} bytes. {guidance}")
}

#[cfg(test)]
mod tests {
    use super::{Narrowing, min_response_bytes_for, overflow_text};
    use crate::tools::{all_tools, min_response_bytes};

    #[test]
    fn longest_read_overflow_text_fits_the_floor_exactly() {
        let longest = all_tools()
            .entries()
            .filter(|entry| entry.call.is_read())
            .map(|entry| overflow_text(usize::MAX, usize::MAX - 1, entry.narrowing).len())
            .max();
        assert_eq!(longest, Some(min_response_bytes()));
    }

    #[test]
    fn narrowing_renders_exact_prose_for_single_pair_and_filtered_lists() {
        assert_eq!(Narrowing::new(&["days"]).render(), "days");
        assert_eq!(
            Narrowing::new(&["limit", "start"]).render(),
            "limit and start"
        );
        assert_eq!(
            Narrowing::new(&["limit", "start", "include_stage_log"]).render(),
            "limit, start, and include_stage_log"
        );
        assert_eq!(
            Narrowing::with_filters(
                &["limit", "start"],
                &["search", "categories", "priorities", "job_ids"],
            )
            .render(),
            "limit, start, and the filters search, categories, priorities, job_ids"
        );
        assert_eq!(
            Narrowing::with_filters(
                &["limit", "start", "include_stage_log"],
                &["search", "categories", "statuses", "failed_only", "job_ids"],
            )
            .render(),
            "limit, start, include_stage_log, and the filters search, categories, statuses, failed_only, job_ids"
        );
    }

    #[test]
    fn narrowing_exposes_argument_names_directly() {
        let narrowing = Narrowing::with_filters(
            &["limit", "start"],
            &["search", "categories", "priorities", "job_ids"],
        );
        let args: Vec<_> = narrowing.arguments().collect();
        assert_eq!(
            args,
            [
                "limit",
                "start",
                "search",
                "categories",
                "priorities",
                "job_ids"
            ]
        );
    }

    #[test]
    fn min_response_bytes_for_computes_worst_case_overflow_length() {
        let floor = min_response_bytes_for([
            None,
            Some(Narrowing::new(&["days"])),
            Some(Narrowing::with_filters(
                &["limit", "start", "include_stage_log"],
                &["search", "categories", "statuses", "failed_only", "job_ids"],
            )),
        ]);
        assert_eq!(floor, min_response_bytes());
    }
}

//! Selected reference text is independent of whether the source accepts input.
use super::policy::Reason;
use serde::{Deserialize, Serialize};

pub const MAX_SELECTION_UTF16: usize = 12_000;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionStatus {
    Selected,
    Empty,
    Unavailable,
    Protected,
    TooLong,
    Multiple,
    FocusChanged,
    Timeout,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SelectionContext {
    pub status: SelectionStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl SelectionContext {
    pub fn status(status: SelectionStatus) -> Self {
        Self { status, text: None }
    }

    pub fn selected(text: String) -> Self {
        if text.encode_utf16().count() > MAX_SELECTION_UTF16 {
            Self::status(SelectionStatus::TooLong)
        } else if text.trim().is_empty() {
            Self::status(SelectionStatus::Empty)
        } else {
            Self {
                status: SelectionStatus::Selected,
                text: Some(text),
            }
        }
    }

    pub fn normalized(self) -> Self {
        if self.status == SelectionStatus::Selected {
            self.text.map(Self::selected)
                .unwrap_or_else(|| Self::status(SelectionStatus::Unavailable))
        } else {
            Self::status(self.status)
        }
    }

    pub fn from_reason(reason: Reason) -> Self {
        Self::status(match reason {
            Reason::Password => SelectionStatus::Protected,
            Reason::CaptureTimeout => SelectionStatus::Timeout,
            Reason::FocusChanged => SelectionStatus::FocusChanged,
            _ => SelectionStatus::Unavailable,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_preserves_whitespace_newlines_and_unicode() {
        let text = "  中文🙂\r\n second\t ";
        let value = SelectionContext::selected(text.into());
        assert_eq!(value.status, SelectionStatus::Selected);
        assert_eq!(value.text.as_deref(), Some(text));
        assert_eq!(
            serde_json::to_value(&value).unwrap(),
            serde_json::json!({ "status": "selected", "text": text })
        );
    }

    #[test]
    fn empty_or_whitespace_selection_has_no_text() {
        for text in ["", " \r\n\t", "\u{3000}"] {
            assert_eq!(
                SelectionContext::selected(text.into()),
                SelectionContext::status(SelectionStatus::Empty)
            );
        }
    }

    #[test]
    fn limit_counts_utf16_units_and_rejects_without_truncation() {
        let at_limit = "🙂".repeat(MAX_SELECTION_UTF16 / 2);
        assert_eq!(
            SelectionContext::selected(at_limit.clone()).text,
            Some(at_limit.clone())
        );
        assert_eq!(
            SelectionContext::selected(format!("{at_limit}x")),
            SelectionContext::status(SelectionStatus::TooLong)
        );
    }

    #[test]
    fn external_card_payload_cannot_attach_text_to_failure_states() {
        for status in [
            "empty", "unavailable", "protected", "too_long", "multiple", "focus_changed", "timeout",
        ] {
            let value: SelectionContext = serde_json::from_value(serde_json::json!({
                "status":status, "text":"must not be retained"
            }))
            .unwrap();
            assert!(value.normalized().text.is_none(), "{status}");
        }
        let missing: SelectionContext =
            serde_json::from_value(serde_json::json!({"status":"selected"})).unwrap();
        assert_eq!(missing.normalized().status, SelectionStatus::Unavailable);
        let oversized: SelectionContext = serde_json::from_value(serde_json::json!({
            "status":"selected", "text":"x".repeat(MAX_SELECTION_UTF16 + 1)
        }))
        .unwrap();
        assert_eq!(oversized.normalized().status, SelectionStatus::TooLong);
    }

    #[test]
    fn failed_capture_never_claims_an_empty_selection() {
        for (reason, status) in [
            (Reason::ProviderUnsupported, SelectionStatus::Unavailable),
            (Reason::Password, SelectionStatus::Protected),
            (Reason::CaptureTimeout, SelectionStatus::Timeout),
            (Reason::FocusChanged, SelectionStatus::FocusChanged),
        ] {
            assert_eq!(SelectionContext::from_reason(reason).status, status);
        }
    }
}

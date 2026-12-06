use batterysight_win::trace::ui_line;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayReason {
    UserChoice,

    TrayOnlyFlag,

    Watchdog,

    CreateFailed,

    NoAnchor,
}

pub fn should_retry_widget(reason: TrayReason) -> bool {
    matches!(reason, TrayReason::CreateFailed | TrayReason::NoAnchor)
}

pub fn next_self_retry(attempts_done: u8) -> Option<u32> {
    match attempts_done {
        0 => Some(15_000),
        1 => Some(60_000),
        2 => Some(300_000),
        _ => None,
    }
}

pub fn self_retry_delay(attempts_done: u8, elapsed_ms: u64) -> Option<u32> {
    let elapsed = u32::try_from(elapsed_ms).unwrap_or(u32::MAX);
    next_self_retry(attempts_done).map(|at| at.saturating_sub(elapsed))
}

pub fn start_reason(tray_only: bool, takeover: bool, user_tray: bool) -> Option<TrayReason> {
    match (tray_only, takeover) {
        (false, _) => user_tray.then_some(TrayReason::UserChoice),
        (true, false) => Some(TrayReason::TrayOnlyFlag),
        (true, true) => Some(TrayReason::Watchdog),
    }
}

pub fn trace(reason: TrayReason) {
    ui_line(&trace_text(reason));
}

fn trace_text(reason: TrayReason) -> String {
    format!("fallback {reason:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_only_after_create_failed_or_no_anchor() {
        assert!(should_retry_widget(TrayReason::CreateFailed));
        assert!(should_retry_widget(TrayReason::NoAnchor));
        assert!(!should_retry_widget(TrayReason::UserChoice));
        assert!(!should_retry_widget(TrayReason::TrayOnlyFlag));
        assert!(!should_retry_widget(TrayReason::Watchdog));
    }

    #[test]
    fn start_reason_from_flags() {
        assert_eq!(start_reason(false, false, false), None);
        assert_eq!(start_reason(false, true, false), None);
        assert_eq!(
            start_reason(true, false, false),
            Some(TrayReason::TrayOnlyFlag)
        );

        assert_eq!(start_reason(true, true, false), Some(TrayReason::Watchdog));
    }

    #[test]
    fn start_reason_from_the_user_choice() {
        assert_eq!(
            start_reason(false, false, true),
            Some(TrayReason::UserChoice)
        );

        assert_eq!(start_reason(true, true, true), Some(TrayReason::Watchdog));
        assert_eq!(
            start_reason(true, false, true),
            Some(TrayReason::TrayOnlyFlag)
        );
    }

    #[test]
    fn trace_text_names_the_reason() {
        assert_eq!(trace_text(TrayReason::NoAnchor), "fallback NoAnchor");
        assert_eq!(
            trace_text(TrayReason::CreateFailed),
            "fallback CreateFailed"
        );
    }

    #[test]
    fn self_retries_at_15_60_and_300_s_then_stop() {
        assert_eq!(next_self_retry(0), Some(15_000));
        assert_eq!(next_self_retry(1), Some(60_000));
        assert_eq!(next_self_retry(2), Some(300_000));
        assert_eq!(next_self_retry(3), None);
        assert_eq!(next_self_retry(u8::MAX), None);
    }

    #[test]
    fn self_retry_delay_counts_from_the_fallback() {
        assert_eq!(self_retry_delay(0, 0), Some(15_000));

        assert_eq!(self_retry_delay(1, 15_000), Some(45_000));
        assert_eq!(self_retry_delay(2, 61_000), Some(239_000));

        assert_eq!(self_retry_delay(1, 90_000), Some(0));
        assert_eq!(self_retry_delay(2, u64::MAX), Some(0));
        assert_eq!(self_retry_delay(3, 0), None);
    }
}

use std::ffi::OsString;
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::thread;
use std::time::Duration;

use batterysight_core::time::Ms;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::ExitProcess;
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_NULL,
};
use windows::core::{PCWSTR, w};

pub const INTERVAL_MS: u32 = 500;

const ON_TIME_GAP_MS: Ms = 2 * INTERVAL_MS as Ms;

const EXPLORER_ANSWER_MS: u32 = 200;

const PING_AFTER_MS: Ms = 1_000;

const HEALTHY_RESET_MS: Ms = 300_000;

const FULLSCREEN_CACHE_MS: Ms = 5_000;

const TRIPPED_EXIT_CODE: u32 = 3;

const WATCHDOG: Watchdog = Watchdog {
    limit_ms: 3_000,
    hard_limit_ms: 8_000,
    fullscreen_limit_ms: 10_000,
    fullscreen_hard_limit_ms: 20_000,
};

static HEARTBEAT: AtomicU64 = AtomicU64::new(0);

static ARMED: AtomicBool = AtomicBool::new(false);

static EXITING: AtomicBool = AtomicBool::new(false);

static TRIPS: AtomicU8 = AtomicU8::new(0);

static FULLSCREEN_ACTIVE: AtomicBool = AtomicBool::new(false);

static FULLSCREEN_UPDATED_MS: AtomicU64 = AtomicU64::new(0);

static FULLSCREEN_PROBE: OnceLock<Option<SyncSender<()>>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Trip,
}

pub struct Watchdog {
    pub limit_ms: Ms,
    pub hard_limit_ms: Ms,
    pub fullscreen_limit_ms: Ms,
    pub fullscreen_hard_limit_ms: Ms,
}

impl Watchdog {
    pub fn check(
        &self,
        stale_ms: Ms,
        fullscreen: impl FnOnce() -> bool,
        explorer_responsive: impl FnOnce() -> bool,
    ) -> Verdict {
        if stale_ms <= self.limit_ms {
            return Verdict::Ok;
        }
        if stale_ms > self.fullscreen_hard_limit_ms {
            return Verdict::Trip;
        }
        let (limit, hard) = if fullscreen() {
            (self.fullscreen_limit_ms, self.fullscreen_hard_limit_ms)
        } else {
            (self.limit_ms, self.hard_limit_ms)
        };
        if stale_ms > hard || (stale_ms > limit && explorer_responsive()) {
            Verdict::Trip
        } else {
            Verdict::Ok
        }
    }
}

pub fn fullscreen_app_active() -> bool {
    let Ok(state) = (unsafe { SHQueryUserNotificationState() }) else {
        return false;
    };
    matches!(
        state,
        QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
    )
}

pub fn set_trips(n: u8) {
    TRIPS.store(n, Ordering::Relaxed);
}

pub fn trips() -> u8 {
    TRIPS.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TripDetail {
    pub stale_ms: Ms,
    pub fullscreen: Option<bool>,
    pub explorer_ok: Option<bool>,
}

fn parse_opt_bool(s: &str) -> Option<Option<bool>> {
    match s {
        "1" => Some(Some(true)),
        "0" => Some(Some(false)),
        "?" => Some(None),
        _ => None,
    }
}

fn format_opt_bool(v: Option<bool>) -> char {
    match v {
        Some(true) => '1',
        Some(false) => '0',
        None => '?',
    }
}

pub fn parse_trip_detail_arg(args: &[OsString]) -> Option<TripDetail> {
    args.iter().find_map(|arg| {
        let rest = arg.to_str()?.strip_prefix("--watchdog-detail=")?;
        let mut parts = rest.split(',');
        let stale_ms = parts.next()?.parse::<Ms>().ok()?;
        let fullscreen = parse_opt_bool(parts.next()?)?;
        let explorer_ok = parse_opt_bool(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(TripDetail {
            stale_ms,
            fullscreen,
            explorer_ok,
        })
    })
}

pub fn parse_trips_arg(args: &[OsString], tray_only: bool, takeover: bool) -> u8 {
    let parsed = args.iter().find_map(|arg| {
        arg.to_str()?
            .strip_prefix("--watchdog-trips=")?
            .parse::<u8>()
            .ok()
    });
    if tray_only && takeover {
        parsed.unwrap_or(1).max(1)
    } else {
        parsed.unwrap_or(0)
    }
}

pub struct Staleness {
    last_check: Ms,
    beat: Ms,
    stale_ms: Ms,
}

impl Staleness {
    pub fn new(now: Ms, beat: Ms) -> Self {
        Staleness {
            last_check: now,
            beat,
            stale_ms: now.saturating_sub(beat),
        }
    }

    pub fn observe(&mut self, now: Ms, beat: Ms) -> Ms {
        let gap = now.saturating_sub(self.last_check);
        self.last_check = now;
        let on_time = gap <= ON_TIME_GAP_MS;
        if beat != self.beat {
            self.beat = beat;

            self.stale_ms = if on_time {
                now.saturating_sub(beat).min(gap)
            } else {
                0
            };
        } else if on_time {
            self.stale_ms += gap;
        }
        self.stale_ms
    }
}

fn now_ms() -> Ms {
    unsafe { GetTickCount64() }
}

pub fn beat() {
    HEARTBEAT.store(now_ms(), Ordering::Relaxed);
}

pub fn arm(armed: bool) {
    beat();
    ARMED.store(armed, Ordering::Release);
}

pub fn set_exiting() {
    EXITING.store(true, Ordering::Release);
}

fn should_relaunch_on_trip(exiting: bool) -> bool {
    !exiting
}

pub fn spawn() -> bool {
    const STOPPED: u8 = 0;
    const STARTING: u8 = 1;
    const RUNNING: u8 = 2;
    static STATE: AtomicU8 = AtomicU8::new(STOPPED);
    loop {
        match STATE.load(Ordering::Acquire) {
            RUNNING => return true,
            STARTING => {
                thread::yield_now();
            }
            _ => {
                if STATE
                    .compare_exchange(STOPPED, STARTING, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    continue;
                }
                match thread::Builder::new()
                    .name("batterysight-watchdog".into())
                    .spawn(watch)
                {
                    Ok(_) => {
                        STATE.store(RUNNING, Ordering::Release);
                        return true;
                    }
                    Err(_) => {
                        STATE.store(STOPPED, Ordering::Release);
                        return false;
                    }
                }
            }
        }
    }
}

fn fullscreen_from_cache(now: Ms, updated_at: Ms, active: bool) -> bool {
    updated_at != 0 && now.saturating_sub(updated_at) <= FULLSCREEN_CACHE_MS && active
}

fn cached_fullscreen(now: Ms) -> bool {
    let updated_at = FULLSCREEN_UPDATED_MS.load(Ordering::Acquire);
    let active = FULLSCREEN_ACTIVE.load(Ordering::Acquire);
    fullscreen_from_cache(now, updated_at, active)
}

fn request_fullscreen_probe() {
    let sender = FULLSCREEN_PROBE.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<()>(1);
        thread::Builder::new()
            .name("batterysight-fullscreen".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    let active = fullscreen_app_active();
                    FULLSCREEN_ACTIVE.store(active, Ordering::Release);
                    FULLSCREEN_UPDATED_MS.store(now_ms(), Ordering::Release);
                }
            })
            .ok()?;
        Some(tx)
    });
    if let Some(tx) = sender {
        let _ = tx.try_send(());
    }
}

fn still_stalled_for_trip(armed: bool, sampled_beat: Ms, fresh_beat: Ms) -> bool {
    armed && fresh_beat == sampled_beat
}

fn watch() {
    let mut staleness = Staleness::new(now_ms(), HEARTBEAT.load(Ordering::Relaxed));
    let mut healthy_ms: Ms = 0;
    loop {
        thread::sleep(Duration::from_millis(Ms::from(INTERVAL_MS)));

        let now = now_ms();
        let elapsed = now.saturating_sub(staleness.last_check);
        let armed = ARMED.load(Ordering::Acquire);
        let sampled_beat = HEARTBEAT.load(Ordering::Relaxed);
        let stale = staleness.observe(now, sampled_beat);
        if !armed {
            healthy_ms = 0;
            continue;
        }
        if stale >= PING_AFTER_MS {
            super::post(super::WM_APP_PING);
            request_fullscreen_probe();
        }
        let mut fs_cached = None;
        let mut exp_cached = None;
        let verdict = WATCHDOG.check(
            stale,
            || *fs_cached.get_or_insert_with(|| cached_fullscreen(now)),
            || *exp_cached.get_or_insert_with(explorer_answers),
        );
        if verdict == Verdict::Trip {
            let fresh_beat = HEARTBEAT.load(Ordering::Relaxed);
            if still_stalled_for_trip(ARMED.load(Ordering::Acquire), sampled_beat, fresh_beat) {
                trip(stale, fs_cached, exp_cached);
            }
            if fresh_beat != sampled_beat {
                staleness.observe(now_ms(), fresh_beat);
            }
        }
        if stale <= WATCHDOG.limit_ms {
            if elapsed <= ON_TIME_GAP_MS {
                healthy_ms = healthy_ms.saturating_add(elapsed);
                if healthy_ms >= HEALTHY_RESET_MS {
                    TRIPS.store(0, Ordering::Relaxed);
                }
            }
        } else {
            healthy_ms = 0;
        }
    }
}

fn explorer_answers() -> bool {
    unsafe {
        let Ok(taskbar) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) else {
            return false;
        };
        let mut result = 0usize;
        SendMessageTimeoutW(
            taskbar,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            EXPLORER_ANSWER_MS,
            Some(&mut result),
        )
        .0 != 0
    }
}

fn trip(stale_ms: Ms, fullscreen: Option<bool>, explorer_ok: Option<bool>) -> ! {
    super::stop_store();

    super::notify::delete_on_trip(super::host(), explorer_answers);
    if should_relaunch_on_trip(EXITING.load(Ordering::Acquire)) {
        let next_trips = TRIPS.load(Ordering::Relaxed).saturating_add(1);
        if let Ok(exe) = std::env::current_exe() {
            let fs = format_opt_bool(fullscreen);
            let exp = format_opt_bool(explorer_ok);
            let _ = Command::new(exe)
                .args([
                    "--tray-only",
                    "--takeover",
                    &format!("--watchdog-trips={next_trips}"),
                    &format!("--watchdog-detail={stale_ms},{fs},{exp}"),
                ])
                .spawn();
        }
    }

    unsafe { ExitProcess(TRIPPED_EXIT_CODE) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOG: Watchdog = Watchdog {
        limit_ms: 3_000,
        hard_limit_ms: 8_000,
        fullscreen_limit_ms: 10_000,
        fullscreen_hard_limit_ms: 20_000,
    };

    fn desktop() -> bool {
        false
    }

    fn fullscreen() -> bool {
        true
    }

    fn responsive() -> bool {
        true
    }

    fn unresponsive() -> bool {
        false
    }

    #[test]
    fn no_trip_within_limit() {
        assert_eq!(DOG.check(1_400, desktop, responsive), Verdict::Ok);
        assert_eq!(DOG.check(3_000, desktop, responsive), Verdict::Ok);
    }

    #[test]
    fn trips_after_limit() {
        assert_eq!(DOG.check(3_001, desktop, responsive), Verdict::Trip);
    }

    #[test]
    fn stale_but_explorer_unresponsive_is_ok() {
        assert_eq!(DOG.check(3_001, desktop, unresponsive), Verdict::Ok);
        assert_eq!(DOG.check(8_000, desktop, unresponsive), Verdict::Ok);
    }

    #[test]
    fn trips_after_hard_limit_whatever_explorer_does() {
        assert_eq!(DOG.check(8_001, desktop, unresponsive), Verdict::Trip);
    }

    #[test]
    fn fullscreen_relaxes_thresholds() {
        assert_eq!(DOG.check(3_500, fullscreen, responsive), Verdict::Ok);
        assert_eq!(DOG.check(10_000, fullscreen, responsive), Verdict::Ok);
        assert_eq!(DOG.check(10_001, fullscreen, responsive), Verdict::Trip);
        assert_eq!(DOG.check(10_001, fullscreen, unresponsive), Verdict::Ok);
        assert_eq!(DOG.check(20_000, fullscreen, unresponsive), Verdict::Ok);
        assert_eq!(DOG.check(20_001, fullscreen, unresponsive), Verdict::Trip);
    }

    #[test]
    fn queries_are_lazy() {
        let no_fs = || -> bool { panic!("queried fullscreen while within soft limit") };
        let no_exp = || -> bool { panic!("queried Explorer unexpectedly") };
        assert_eq!(DOG.check(3_000, no_fs, no_exp), Verdict::Ok);
        assert_eq!(DOG.check(5_000, fullscreen, no_exp), Verdict::Ok);
        assert_eq!(DOG.check(8_001, desktop, no_exp), Verdict::Trip);
        assert_eq!(DOG.check(20_001, no_fs, no_exp), Verdict::Trip);
    }

    #[test]
    fn parses_watchdog_trips_arg() {
        let args = |xs: &[&str]| xs.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(parse_trips_arg(&args(&[]), false, false), 0);
        assert_eq!(
            parse_trips_arg(&args(&["--tray-only", "--takeover"]), true, true),
            1
        );
        assert_eq!(
            parse_trips_arg(
                &args(&["--tray-only", "--takeover", "--watchdog-trips=2"]),
                true,
                true
            ),
            2
        );
        assert_eq!(
            parse_trips_arg(
                &args(&["--tray-only", "--takeover", "--watchdog-trips=0"]),
                true,
                true
            ),
            1
        );
        assert_eq!(
            parse_trips_arg(&args(&["--tray-only", "--watchdog-trips=2"]), true, false),
            2
        );
    }

    #[test]
    fn parses_trip_detail_arg() {
        let args = |xs: &[&str]| xs.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(parse_trip_detail_arg(&args(&[])), None);
        assert_eq!(
            parse_trip_detail_arg(&args(&["--watchdog-detail=3200,1,0"])),
            Some(TripDetail {
                stale_ms: 3200,
                fullscreen: Some(true),
                explorer_ok: Some(false),
            })
        );
        assert_eq!(
            parse_trip_detail_arg(&args(&["--watchdog-detail=20500,?,?"])),
            Some(TripDetail {
                stale_ms: 20500,
                fullscreen: None,
                explorer_ok: None,
            })
        );
        assert_eq!(
            parse_trip_detail_arg(&args(&["--watchdog-detail=bad,1,0"])),
            None
        );
        assert_eq!(
            parse_trip_detail_arg(&args(&["--watchdog-detail=3200,2,0"])),
            None
        );
        assert_eq!(
            parse_trip_detail_arg(&args(&["--watchdog-detail=3200,1,0,extra"])),
            None
        );
    }

    #[test]
    fn suppresses_relaunch_when_exiting() {
        assert!(should_relaunch_on_trip(false));
        assert!(!should_relaunch_on_trip(true));
    }

    #[test]
    fn skips_trip_if_disarmed_or_heartbeat_advanced() {
        assert!(still_stalled_for_trip(true, 1_000, 1_000));
        assert!(!still_stalled_for_trip(false, 1_000, 1_000));
        assert!(!still_stalled_for_trip(true, 1_000, 1_500));
    }

    #[test]
    fn beat_after_now_is_fresh() {
        assert_eq!(Staleness::new(0, 0).observe(600, 2_000), 0);
    }

    fn run(staleness: &mut Staleness, checks: &[Ms], beat: Ms) -> Vec<Ms> {
        checks
            .iter()
            .map(|&now| staleness.observe(now, beat))
            .collect()
    }

    #[test]
    fn on_time_checks_count_the_unchanged_beat_as_its_age() {
        let mut s = Staleness::new(1_000, 600);
        assert_eq!(
            run(&mut s, &[1_500, 2_000, 2_500, 3_000, 3_500], 600),
            [900, 1_400, 1_900, 2_400, 2_900]
        );
        assert_eq!(DOG.check(2_900, desktop, responsive), Verdict::Ok);
        assert_eq!(s.observe(4_000, 600), 3_400);
        assert_eq!(DOG.check(3_400, desktop, responsive), Verdict::Trip);
    }

    #[test]
    fn a_new_beat_restarts_the_count() {
        let mut s = Staleness::new(1_000, 600);
        assert_eq!(s.observe(1_500, 600), 900);
        assert_eq!(s.observe(2_000, 1_800), 200);
        assert_eq!(s.observe(2_500, 1_800), 700);
    }

    #[test]
    fn sleep_between_checks_is_not_counted() {
        let mut s = Staleness::new(500, 500);
        assert_eq!(s.observe(1_000, 500), 500);
        let resumed = 3_601_000;
        assert_eq!(s.observe(resumed, 500), 500);
        assert_eq!(DOG.check(500, desktop, unresponsive), Verdict::Ok);

        assert_eq!(s.observe(resumed + 500, 500), 1_000);
        assert_eq!(DOG.check(1_000, desktop, responsive), Verdict::Ok);

        let later = run(
            &mut s,
            &[
                resumed + 1_000,
                resumed + 1_500,
                resumed + 2_000,
                resumed + 2_500,
                resumed + 3_000,
            ],
            500,
        );
        assert_eq!(later, [1_500, 2_000, 2_500, 3_000, 3_500]);
        assert_eq!(DOG.check(3_500, desktop, responsive), Verdict::Trip);
    }

    #[test]
    fn starved_checks_are_not_counted() {
        let mut s = Staleness::new(0, 0);
        assert_eq!(s.observe(500, 0), 500);

        assert_eq!(s.observe(1_700, 0), 500);
        assert_eq!(s.observe(2_200, 0), 1_000);
    }

    #[test]
    fn a_beat_during_a_long_gap_restarts_from_zero() {
        let mut s = Staleness::new(0, 0);

        assert_eq!(s.observe(3_600_000, 100), 0);
        assert_eq!(s.observe(3_600_500, 100), 500);
    }

    #[test]
    fn fullscreen_cache_expires_and_fails_closed() {
        assert!(!fullscreen_from_cache(10_000, 0, true));
        assert!(fullscreen_from_cache(10_000, 10_000, true));
        assert!(fullscreen_from_cache(10_000, 5_000, true));
        assert!(!fullscreen_from_cache(10_000, 4_999, true));
        assert!(!fullscreen_from_cache(10_000, 10_000, false));
    }
}

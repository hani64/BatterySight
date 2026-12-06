use std::collections::HashMap;
use std::str::FromStr;
use std::time::Duration;

use crate::model::{Charge, CoarseLevel, DeviceKey, DeviceState, Level, Presence, Source};

pub const RECORD_EVERY_MS: u64 = 30 * 60 * 1000;

pub const KEEP_MS: u64 = 30 * 24 * 60 * 60 * 1000;

pub const FUTURE_SLACK_MS: u64 = 24 * 60 * 60 * 1000;

const MIN_SPAN_MS: u64 = 2 * 60 * 60 * 1000;

const MIN_POINTS: usize = 3;

const PROVISIONAL_MS: u64 = 10 * 60 * 1000;

const MAX_UNIX_MS: u64 = 9_999_999_999_999;

const COARSE: [(CoarseLevel, &str); 4] = [
    (CoarseLevel::Critical, "critical"),
    (CoarseLevel::Low, "low"),
    (CoarseLevel::Good, "good"),
    (CoarseLevel::Full, "full"),
];
const CHARGES: [(Charge, &str); 5] = [
    (Charge::Discharging, "discharging"),
    (Charge::Charging, "charging"),
    (Charge::Full, "full"),
    (Charge::NotCharging, "not-charging"),
    (Charge::Unknown, "unknown"),
];
const PRESENCES: [(Presence, &str); 3] = [
    (Presence::Online, "online"),
    (Presence::Asleep, "asleep"),
    (Presence::Offline, "offline"),
];
const SOURCES: [(Source, &str); 3] = [
    (Source::Push, "push"),
    (Source::Query, "query"),
    (Source::Os, "os"),
];

const NONE: &str = "-";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    pub at_unix_ms: u64,
    pub key: DeviceKey,
    pub level: Option<Level>,
    pub charge: Charge,
    pub presence: Presence,
    pub millivolts: Option<u16>,
    pub source: Source,
}

impl Sample {
    pub fn of(state: &DeviceState, at_unix_ms: u64) -> Sample {
        Sample {
            at_unix_ms,
            key: state.key.clone(),
            level: state.level,
            charge: state.charge,
            presence: state.presence,
            millivolts: state.millivolts,
            source: state.source,
        }
    }

    pub fn to_line(&self) -> String {
        let level = match self.level {
            None => NONE.to_owned(),
            Some(Level::Percent(p)) => p.to_string(),
            Some(Level::Coarse(c)) => name(&COARSE, c).to_owned(),
        };
        let millivolts = self
            .millivolts
            .map_or_else(|| NONE.to_owned(), |mv| mv.to_string());
        format!(
            "{}\t{}\t{level}\t{}\t{}\t{millivolts}\t{}",
            self.at_unix_ms,
            self.key.0,
            name(&CHARGES, self.charge),
            name(&PRESENCES, self.presence),
            name(&SOURCES, self.source),
        )
    }

    pub fn parse(line: &str) -> Option<Sample> {
        let mut fields = line.split('\t');
        let mut next = || fields.next();
        let at_unix_ms = number(next()?).filter(|at| *at <= MAX_UNIX_MS)?;
        let key = next().filter(|key| !key.is_empty())?;
        let level = match next()? {
            NONE => None,
            text => Some(match number(text) {
                Some(p) if p <= 100 => Level::Percent(p),
                Some(_) => return None,
                None => Level::Coarse(value(&COARSE, text)?),
            }),
        };
        let charge = value(&CHARGES, next()?)?;
        let presence = value(&PRESENCES, next()?)?;
        let millivolts = match next()? {
            NONE => None,
            text => Some(number(text)?),
        };
        let source = value(&SOURCES, next()?)?;
        if next().is_some() {
            return None;
        }
        Some(Sample {
            at_unix_ms,
            key: DeviceKey(key.to_owned()),
            level,
            charge,
            presence,
            millivolts,
            source,
        })
    }

    fn same_reading(&self, other: &Sample) -> bool {
        self.level == other.level && self.charge == other.charge && self.presence == other.presence
    }

    pub fn session_break(key: DeviceKey, at_unix_ms: u64) -> Sample {
        Sample {
            at_unix_ms,
            key,
            level: None,
            charge: Charge::Unknown,
            presence: Presence::Offline,
            millivolts: None,
            source: Source::Os,
        }
    }

    pub fn is_break(&self) -> bool {
        self.level.is_none()
            && self.charge == Charge::Unknown
            && self.presence == Presence::Offline
            && self.millivolts.is_none()
            && self.source == Source::Os
    }
}

fn name<T: PartialEq + Copy>(table: &[(T, &'static str)], of: T) -> &'static str {
    table
        .iter()
        .find(|(v, _)| *v == of)
        .map_or(NONE, |(_, n)| n)
}

fn value<T: Copy>(table: &[(T, &str)], text: &str) -> Option<T> {
    table.iter().find(|(_, n)| *n == text).map(|(v, _)| *v)
}

fn number<T: FromStr>(text: &str) -> Option<T> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

#[derive(Debug, Default)]
pub struct Recorder {
    last: HashMap<DeviceKey, (Sample, u64)>,
}

impl Recorder {
    pub fn observe(&mut self, states: &[DeviceState], now_unix_ms: u64) -> Vec<Sample> {
        let mut samples = Vec::new();
        for state in states {
            if state.key.0.is_empty() || state.key.0.contains(['\t', '\n', '\r']) {
                continue;
            }
            let sample = Sample::of(state, now_unix_ms);
            let record = match self.last.get_mut(&state.key) {
                None => true,
                Some((last, seen)) => {
                    let fresh = std::mem::replace(seen, state.updated_ms) != state.updated_ms;
                    if last.is_break() {
                        fresh
                    } else {
                        !last.same_reading(&sample)
                            || (fresh && now_unix_ms.abs_diff(last.at_unix_ms) >= RECORD_EVERY_MS)
                    }
                }
            };
            if record {
                self.last
                    .insert(state.key.clone(), (sample.clone(), state.updated_ms));
                samples.push(sample);
            }
        }
        samples
    }

    pub fn session_break(
        &mut self,
        history: &HashMap<DeviceKey, Vec<Sample>>,
        now_unix_ms: u64,
    ) -> Vec<Sample> {
        let read = |sample: Option<&Sample>| sample.is_some_and(|s| !s.is_break());
        let mut keys: Vec<&DeviceKey> = history
            .iter()
            .filter(|(_, samples)| read(samples.last()))
            .map(|(key, _)| key)
            .chain(
                self.last
                    .iter()
                    .filter(|(_, (last, _))| read(Some(last)))
                    .map(|(key, _)| key),
            )
            .collect();
        keys.sort();
        keys.dedup();
        let breaks = keys
            .into_iter()
            .map(|key| Sample::session_break(key.clone(), now_unix_ms))
            .collect();
        for (last, _) in self.last.values_mut() {
            *last = Sample::session_break(last.key.clone(), now_unix_ms);
        }
        breaks
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    pub samples: Vec<Sample>,

    pub dirty: bool,

    pub suspect: bool,
}

pub fn read(text: &str, now_unix_ms: u64) -> Parsed {
    let since = now_unix_ms.saturating_sub(KEEP_MS);
    let until = now_unix_ms.saturating_add(FUTURE_SLACK_MS);
    let mut parsed = Parsed {
        samples: Vec::new(),
        dirty: false,
        suspect: false,
    };
    for chunk in text.split_inclusive('\n') {
        let (line, complete) = match chunk.strip_suffix('\n') {
            Some(line) => (line.strip_suffix('\r').unwrap_or(line), true),
            None => (chunk, false),
        };
        parsed.dirty |= !complete;
        match Sample::parse(line) {
            Some(s) if s.at_unix_ms < since => parsed.dirty = true,
            Some(s) if s.at_unix_ms > until => {
                parsed.dirty = true;
                parsed.suspect = true;
            }
            Some(s) => parsed.samples.push(s),
            None => {
                parsed.dirty = true;
                parsed.suspect |= complete;
            }
        }
    }
    parsed
}

pub fn add(
    history: &mut HashMap<DeviceKey, Vec<Sample>>,
    samples: impl IntoIterator<Item = Sample>,
    now_unix_ms: u64,
) {
    for sample in samples {
        let list = history.entry(sample.key.clone()).or_default();

        let at = list.partition_point(|s| s.at_unix_ms <= sample.at_unix_ms);
        list.insert(at, sample);
    }
    let since = now_unix_ms.saturating_sub(KEEP_MS);
    history.retain(|_, list| {
        let old = list.partition_point(|s| s.at_unix_ms < since);
        list.drain(..old);
        list.iter().any(|s| !s.is_break())
    });
}

pub fn time_left(samples: &[Sample], now_unix_ms: u64) -> Option<Duration> {
    let samples = &samples[..samples.partition_point(|s| s.at_unix_ms <= now_unix_ms)];
    let samples = &samples[..samples.iter().rposition(|s| !s.is_break())? + 1];
    let latest = samples.last()?;
    let Some(Level::Percent(level)) = latest.level else {
        return None;
    };
    if matches!(
        latest.charge,
        Charge::Charging | Charge::Full | Charge::NotCharging
    ) {
        return None;
    }

    let percent = |i: usize| {
        let s = &samples[i];
        match s.level {
            Some(Level::Percent(p))
                if s.presence == Presence::Online
                    && s.charge == Charge::Discharging
                    && !provisional(samples, i) =>
            {
                Some(p)
            }
            _ => None,
        }
    };

    let mut end = samples.len();
    while end > 0 {
        let Some(last) = percent(end - 1) else {
            end -= 1;
            continue;
        };
        let mut start = end - 1;
        let mut first = last;
        while start > 0 {
            match percent(start - 1) {
                Some(p) if p >= first => {
                    first = p;
                    start -= 1;
                }
                _ => break,
            }
        }
        let span_ms = samples[end - 1].at_unix_ms - samples[start].at_unix_ms;
        if end - start >= MIN_POINTS && span_ms >= MIN_SPAN_MS {
            let drop = u64::from(first - last);
            return (drop > 0).then(|| Duration::from_millis(u64::from(level) * span_ms / drop));
        }
        end = start;
    }
    None
}

pub fn provisional(samples: &[Sample], i: usize) -> bool {
    let push_after_gap = |i: usize| {
        let s = &samples[i];
        s.presence == Presence::Online
            && s.source == Source::Push
            && s.millivolts.is_some()
            && s.level.is_some()
            && i.checked_sub(1)
                .is_none_or(|p| samples[p].presence != Presence::Online)
    };
    if !push_after_gap(i) || i.checked_sub(1).is_some_and(|p| samples[p].is_break()) {
        return false;
    }
    let at = samples[i].at_unix_ms;
    samples
        .iter()
        .enumerate()
        .skip(i + 1)
        .take_while(|(_, s)| s.at_unix_ms.abs_diff(at) <= PROVISIONAL_MS)
        .any(|(j, s)| s.presence == Presence::Online && s.level.is_some() && !push_after_gap(j))
}

pub fn time_left_text(left: Option<Duration>) -> String {
    match left.map(left_hours) {
        None => "Time left: not enough data".to_owned(),
        Some(0) => "Time left: less than 1 h".to_owned(),
        Some(hours) => format!("Time left: about {hours} h"),
    }
}

pub fn left_hours(left: Duration) -> u64 {
    (left.as_secs() + 1800) / 3600
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CoarseLevel, DeviceKind, Verification, Via};

    const MIN: u64 = 60 * 1000;
    const HOUR: u64 = 60 * MIN;

    const T0: u64 = 1_795_478_400_000;

    const _: () = assert!(crate::engines::hidpp::engine::ACTIVITY_GAP_MS <= PROVISIONAL_MS);

    fn sample(at: u64, percent: u8) -> Sample {
        Sample {
            at_unix_ms: at,
            key: DeviceKey("logi:4082:1".into()),
            level: Some(Level::Percent(percent)),
            charge: Charge::Discharging,
            presence: Presence::Online,
            millivolts: None,
            source: Source::Query,
        }
    }

    fn state(percent: u8, updated_ms: u64) -> DeviceState {
        DeviceState {
            key: DeviceKey("logi:4082:1".into()),
            name: "G305".into(),
            kind: DeviceKind::Mouse,
            via: Via::Receiver,
            level: Some(Level::Percent(percent)),
            millivolts: Some(3900),
            charge: Charge::Discharging,
            presence: Presence::Online,
            updated_ms,
            source: Source::Query,
            verification: Verification::HardwareTested,
            poll_min_ms: None,
            reports_changes: false,
        }
    }

    #[test]
    fn line_round_trip() {
        let full = Sample {
            millivolts: Some(3_912),
            source: Source::Push,
            ..sample(T0, 87)
        };
        assert_eq!(
            full.to_line(),
            format!("{T0}\tlogi:4082:1\t87\tdischarging\tonline\t3912\tpush")
        );
        let others = [
            full.clone(),
            Sample {
                level: None,
                charge: Charge::Unknown,
                presence: Presence::Offline,
                source: Source::Os,
                ..sample(T0 + 1, 0)
            },
            Sample {
                level: Some(Level::Coarse(CoarseLevel::Critical)),
                charge: Charge::NotCharging,
                presence: Presence::Asleep,
                ..sample(T0 + 2, 0)
            },
            Sample {
                level: Some(Level::Coarse(CoarseLevel::Full)),
                charge: Charge::Full,
                ..sample(T0 + 3, 0)
            },
            Sample {
                charge: Charge::Charging,
                ..sample(T0 + 4, 100)
            },
        ];
        for s in others {
            let line = s.to_line();
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(Sample::parse(&line), Some(s), "{line}");
        }
    }

    #[test]
    fn malformed_lines_are_rejected() {
        let good = sample(T0, 80).to_line();
        assert!(Sample::parse(&good).is_some());
        for bad in [
            String::new(),
            format!("{good}\textra"),
            good.replace("\tquery", ""),
            good.replace("\t80\t", "\t101x\t"),
            good.replace("\t80\t", "\t101\t"),
            good.replace("\t80\t", "\t255\t"),
            good.replace("\t80\t", "\t+80\t"),
            good.replace("discharging", "draining"),
            good.replace("online", "Online"),
            good.replace(&T0.to_string(), "-1"),
            good.replace("logi:4082:1", ""),
        ] {
            assert_eq!(Sample::parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn torn_last_line_is_skipped() {
        let lines: Vec<String> = (0..3)
            .map(|i| sample(T0 + i * HOUR, 90).to_line())
            .collect();

        let torn = &lines[2][..lines[2].len() / 2];
        let text = format!("{}\n{}\n{torn}", lines[0], lines[1]);
        let now = T0 + 2 * HOUR;
        let parsed = read(&text, now);
        assert_eq!(parsed.samples, [sample(T0, 90), sample(T0 + HOUR, 90)]);
        assert!(parsed.dirty, "the torn line is to be dropped from the file");
        assert!(!parsed.suspect, "a torn last line is no reason for a copy");

        for cut in [3, 15, lines[2].len() - 1] {
            let merged = format!("{}{}", &lines[2][..cut], lines[1]);
            assert_eq!(Sample::parse(&merged), None, "{merged}");
        }

        let clean = format!("{}\n{}\n", lines[0], lines[1]);
        let parsed = read(&clean, now);
        assert_eq!(parsed.samples, [sample(T0, 90), sample(T0 + HOUR, 90)]);
        assert!(!parsed.dirty);

        let parsed = read(&clean, T0 + KEEP_MS + 1);
        assert_eq!(parsed.samples, [sample(T0 + HOUR, 90)]);
        assert!(parsed.dirty && !parsed.suspect);
    }

    #[test]
    fn unparseable_or_future_lines_are_suspect() {
        let now = T0;
        let good = sample(now, 90).to_line();

        let parsed = read(&format!("{good}\nfrom a later version\n"), now);
        assert_eq!(parsed.samples, [sample(now, 90)]);
        assert!(parsed.dirty && parsed.suspect);

        let ahead = sample(now + FUTURE_SLACK_MS, 80);
        let future = sample(now + FUTURE_SLACK_MS + 1, 70);
        let parsed = read(&format!("{}\n{}\n", ahead.to_line(), future.to_line()), now);
        assert_eq!(parsed.samples, std::slice::from_ref(&ahead));
        assert!(parsed.dirty && parsed.suspect);
        let parsed = read(&format!("{}\n", ahead.to_line()), now);
        assert!(!parsed.dirty && !parsed.suspect);
    }

    #[test]
    fn samples_on_change_and_every_30_min() {
        let mut r = Recorder::default();

        assert_eq!(
            r.observe(&[state(80, 1)], T0),
            [Sample {
                millivolts: Some(3900),
                ..sample(T0, 80)
            }]
        );

        assert!(r.observe(&[state(80, 2)], T0 + 29 * MIN).is_empty());

        assert!(r.observe(&[state(80, 2)], T0 + 40 * MIN).is_empty());

        assert_eq!(r.observe(&[state(80, 3)], T0 + 40 * MIN).len(), 1);

        let s = r.observe(&[state(79, 4)], T0 + 41 * MIN);
        assert_eq!(
            s.iter().map(|s| s.level).collect::<Vec<_>>(),
            [Some(Level::Percent(79))]
        );
        let asleep = DeviceState {
            presence: Presence::Asleep,
            ..state(79, 5)
        };
        assert_eq!(
            r.observe(std::slice::from_ref(&asleep), T0 + 42 * MIN)
                .len(),
            1
        );
        let charging = DeviceState {
            charge: Charge::Charging,
            ..asleep
        };
        assert_eq!(r.observe(&[charging], T0 + 43 * MIN).len(), 1);

        let other = DeviceState {
            charge: Charge::Charging,
            presence: Presence::Asleep,
            millivolts: Some(3700),
            source: Source::Push,
            ..state(79, 6)
        };
        assert!(r.observe(&[other], T0 + 44 * MIN).is_empty());

        let mut b = state(50, 1);
        b.key = DeviceKey("logi:4082:2".into());
        assert_eq!(r.observe(&[b.clone()], T0 + 45 * MIN).len(), 1);
        b.updated_ms = 2;
        assert_eq!(r.observe(&[b], T0 + 10 * MIN).len(), 1);
    }

    fn discharge(points: &[(u64, u8)]) -> Vec<Sample> {
        points
            .iter()
            .map(|&(h, p)| sample(T0 + h * HOUR, p))
            .collect()
    }

    #[test]
    fn time_left_needs_two_hours_and_three_points() {
        let two = discharge(&[(0, 100), (5, 90)]);
        assert_eq!(time_left(&two, T0 + 5 * HOUR), None);

        let mut short = discharge(&[(0, 100), (1, 98)]);
        short.push(sample(T0 + 2 * HOUR - MIN, 96));
        assert_eq!(time_left(&short, T0 + 2 * HOUR), None);

        let enough = discharge(&[(0, 100), (1, 98), (2, 96)]);
        assert!(time_left(&enough, T0 + 2 * HOUR).is_some());

        let mut split = enough.clone();
        split[1].presence = Presence::Asleep;
        assert_eq!(time_left(&split, T0 + 2 * HOUR), None);

        assert_eq!(time_left(&[], T0), None);
        assert_eq!(
            time_left(&discharge(&[(0, 90), (1, 90), (2, 90)]), T0 + 2 * HOUR),
            None
        );
    }

    #[test]
    fn time_left_ignores_charging_spans() {
        let charging = |h: u64, p| Sample {
            charge: Charge::Charging,
            ..sample(T0 + h * HOUR, p)
        };

        let mut s = vec![charging(0, 40), charging(2, 70), charging(4, 100)];
        s.extend(discharge(&[(5, 100), (6, 99)]));
        assert_eq!(time_left(&s, T0 + 6 * HOUR), None);

        let mut s = discharge(&[(0, 80), (1, 78)]);
        s.push(charging(2, 79));
        s.extend(discharge(&[(3, 79), (4, 77)]));
        assert_eq!(time_left(&s, T0 + 4 * HOUR), None);

        let s = discharge(&[(0, 60), (1, 58), (2, 90), (3, 88)]);
        assert_eq!(time_left(&s, T0 + 3 * HOUR), None);

        let mut s = discharge(&[(0, 100), (2, 95), (5, 90)]);
        s.push(charging(6, 90));
        assert_eq!(time_left(&s, T0 + 6 * HOUR), None);
    }

    #[test]
    fn time_left_estimate() {
        let s = discharge(&[(0, 100), (2, 95), (5, 90)]);
        assert_eq!(
            time_left(&s, T0 + 5 * HOUR),
            Some(Duration::from_secs(45 * 3600))
        );

        let mut s = discharge(&[(0, 100), (1, 90), (2, 80)]);
        s.push(Sample {
            presence: Presence::Asleep,
            ..sample(T0 + 3 * HOUR, 80)
        });
        s.extend(discharge(&[(10, 80), (12, 78), (15, 75), (16, 75)]));
        s.push(Sample {
            presence: Presence::Asleep,
            ..sample(T0 + 17 * HOUR, 74)
        });

        let left = time_left(&s, T0 + 18 * HOUR).unwrap();
        assert_eq!(left, Duration::from_millis(74 * 6 * HOUR / 5));

        assert_eq!(
            time_left(&s, T0 + 5 * HOUR),
            Some(Duration::from_millis(80 * 2 * HOUR / 20))
        );
    }

    #[test]
    fn add_keeps_time_order_and_30_days() {
        let mut other = sample(T0, 50);
        other.key = DeviceKey("logi:4082:2".into());
        let mut history = HashMap::new();
        let now = T0 + 31 * 24 * HOUR;
        add(
            &mut history,
            [
                sample(now - 2 * HOUR, 80),
                other,
                sample(now - 3 * HOUR, 81),
                sample(T0 + 12 * HOUR, 90),
            ],
            now,
        );
        assert_eq!(
            history[&DeviceKey("logi:4082:1".into())],
            [sample(now - 3 * HOUR, 81), sample(now - 2 * HOUR, 80)]
        );

        assert!(!history.contains_key(&DeviceKey("logi:4082:2".into())));

        let later = now + 30 * 24 * HOUR - HOUR;
        add(&mut history, [sample(later, 70)], later);
        assert_eq!(
            history[&DeviceKey("logi:4082:1".into())],
            [sample(later, 70)]
        );
    }

    #[test]
    fn time_left_text_rounds_to_hours() {
        assert_eq!(time_left_text(None), "Time left: not enough data");
        let h = |m: u64| Some(Duration::from_secs(m * 60));
        assert_eq!(time_left_text(h(45 * 60 + 10)), "Time left: about 45 h");
        assert_eq!(time_left_text(h(45 * 60 + 30)), "Time left: about 46 h");
        assert_eq!(time_left_text(h(20)), "Time left: less than 1 h");
    }

    #[test]
    fn left_hours_rounds_to_the_nearest_hour() {
        let m = |m: u64| Duration::from_secs(m * 60);
        assert_eq!(left_hours(m(29)), 0);
        assert_eq!(left_hours(m(30)), 1);
        assert_eq!(left_hours(m(9 * 60 + 29)), 9);
        assert_eq!(left_hours(m(9 * 60 + 30)), 10);
    }

    fn key(k: &str) -> DeviceKey {
        DeviceKey(k.into())
    }

    #[test]
    fn session_break_round_trips() {
        let b = Sample::session_break(key("logi:4082:1"), T0);
        assert_eq!(
            b.to_line(),
            format!("{T0}\tlogi:4082:1\t-\tunknown\toffline\t-\tos")
        );
        assert_eq!(Sample::parse(&b.to_line()), Some(b.clone()));
        assert!(b.is_break());
        assert!(!sample(T0, 80).is_break());
        let offline = Sample {
            presence: Presence::Offline,
            ..sample(T0, 80)
        };
        assert!(!offline.is_break(), "an offline device that kept its level");
    }

    #[test]
    fn session_breaks_for_known_devices_once() {
        let mut r = Recorder::default();
        let mut c = state(60, 1);
        c.key = key("c");
        r.observe(&[c], T0);
        let a = Sample {
            key: key("a"),
            ..sample(T0, 80)
        };
        let mut history = HashMap::new();
        add(
            &mut history,
            [
                a,
                Sample {
                    key: key("b"),
                    ..sample(T0 - MIN, 50)
                },
                Sample::session_break(key("b"), T0),
            ],
            T0 + MIN,
        );

        let breaks = r.session_break(&history, T0 + MIN);
        assert_eq!(
            breaks,
            [
                Sample::session_break(key("a"), T0 + MIN),
                Sample::session_break(key("c"), T0 + MIN)
            ]
        );
        add(&mut history, breaks, T0 + MIN);
        assert!(r.session_break(&history, T0 + 2 * MIN).is_empty());
    }

    #[test]
    fn recording_after_a_break_waits_for_a_fresh_reading() {
        let mut r = Recorder::default();
        assert_eq!(r.observe(&[state(80, 1)], T0).len(), 1);
        let mut history = HashMap::new();
        add(&mut history, [sample(T0, 80)], T0);
        assert_eq!(r.session_break(&history, T0 + MIN).len(), 1);

        assert!(r.observe(&[state(80, 1)], T0 + 2 * MIN).is_empty());

        let s = r.observe(&[state(80, 2)], T0 + 3 * MIN);
        assert_eq!(
            s.iter().map(|s| s.at_unix_ms).collect::<Vec<_>>(),
            [T0 + 3 * MIN]
        );

        assert!(r.observe(&[state(80, 3)], T0 + 4 * MIN).is_empty());
    }

    #[test]
    fn time_left_never_spans_a_session_break() {
        let night = discharge(&[(22, 82), (23, 80), (32, 80), (33, 78)]);

        assert_eq!(
            time_left(&night, T0 + 33 * HOUR),
            Some(Duration::from_millis(78 * 11 * HOUR / 4))
        );
        let mut s = night.clone();
        s.insert(2, Sample::session_break(key("logi:4082:1"), T0 + 32 * HOUR));
        assert_eq!(time_left(&s, T0 + 33 * HOUR), None);

        s.extend(discharge(&[(34, 76)]));
        assert_eq!(
            time_left(&s, T0 + 34 * HOUR),
            Some(Duration::from_millis(76 * 2 * HOUR / 4))
        );
    }

    #[test]
    fn suspend_break_precedes_the_resume_reading() {
        let mut r = Recorder::default();
        let mut history = HashMap::new();
        add(&mut history, r.observe(&[state(80, 1)], T0), T0);

        let suspend = T0 + HOUR;
        let breaks = r.session_break(&history, suspend);
        add(&mut history, breaks, suspend);

        let resume = T0 + 10 * HOUR;
        let read = r.observe(&[state(80, 2)], resume);
        assert_eq!(read.len(), 1);
        add(&mut history, read, resume);
        let at: Vec<(u64, bool)> = history[&key("logi:4082:1")]
            .iter()
            .map(|s| (s.at_unix_ms, s.is_break()))
            .collect();
        assert_eq!(at, [(T0, false), (suspend, true), (resume, false)]);

        let breaks = r.session_break(&history, resume + HOUR);
        assert_eq!(breaks.len(), 1);
        add(&mut history, breaks, resume + HOUR);
        assert!(r.session_break(&history, resume + 2 * HOUR).is_empty());
    }

    #[test]
    fn resume_break_separates_a_reading_taken_as_the_pc_went_to_sleep() {
        let mut r = Recorder::default();
        let mut history = HashMap::new();
        add(&mut history, r.observe(&[state(80, 1)], T0), T0);

        let suspend = T0 + HOUR;
        let breaks = r.session_break(&history, suspend);
        add(&mut history, breaks, suspend);
        let late = suspend + 1_000;
        let read = r.observe(&[state(80, 2)], late);
        assert_eq!(read.len(), 1);
        add(&mut history, read, late);

        let resume = T0 + 10 * HOUR;
        let breaks = r.session_break(&history, resume);
        assert_eq!(breaks.len(), 1);
        add(&mut history, breaks, resume);
        let read = r.observe(&[state(80, 3)], resume);
        add(&mut history, read, resume);
        let at: Vec<(u64, bool)> = history[&key("logi:4082:1")]
            .iter()
            .map(|s| (s.at_unix_ms, s.is_break()))
            .collect();
        assert_eq!(
            at,
            [
                (T0, false),
                (suspend, true),
                (late, false),
                (resume, true),
                (resume, false)
            ]
        );
    }

    #[test]
    fn time_left_skips_trailing_breaks() {
        let mut s = discharge(&[(0, 100), (2, 95), (5, 90)]);
        s.push(Sample {
            presence: Presence::Asleep,
            ..sample(T0 + 6 * HOUR, 90)
        });
        let before = time_left(&s, T0 + 6 * HOUR);
        assert_eq!(before, Some(Duration::from_secs(45 * 3600)));

        s.push(Sample::session_break(key("logi:4082:1"), T0 + 7 * HOUR));
        s.push(Sample::session_break(key("logi:4082:1"), T0 + 9 * HOUR));
        assert_eq!(time_left(&s, T0 + 9 * HOUR), before);
    }

    #[test]
    fn devices_with_only_breaks_are_dropped() {
        let mut history = HashMap::new();
        add(
            &mut history,
            [
                Sample::session_break(key("gone"), T0),
                Sample::session_break(key("gone"), T0 + HOUR),
                sample(T0, 80),
                Sample::session_break(key("logi:4082:1"), T0 + HOUR),
            ],
            T0 + HOUR,
        );
        assert!(!history.contains_key(&key("gone")));
        assert_eq!(history[&key("logi:4082:1")].len(), 2);

        let later = T0 + KEEP_MS + 1;
        add(&mut history, [], later);
        assert!(history.is_empty());
    }

    #[test]
    fn time_left_ignores_provisional_wake_readings() {
        let asleep = Sample {
            presence: Presence::Asleep,
            ..sample(T0, 61)
        };

        let wake = Sample {
            millivolts: Some(3_805),
            source: Source::Push,
            ..sample(T0 + 10 * MIN, 64)
        };
        let mut s = vec![asleep, wake];
        s.push(sample(T0 + 11 * MIN, 61));
        s.push(sample(T0 + 71 * MIN, 60));
        s.push(sample(T0 + 131 * MIN, 59));

        assert_eq!(
            time_left(&s, T0 + 131 * MIN),
            Some(Duration::from_millis(59 * 120 * MIN / 2))
        );
        assert!(provisional(&s, 1));
        assert!(!provisional(&s, 2));
    }

    #[test]
    fn provisional_within_ten_minutes_inclusive() {
        let wake_then_use = |gap_ms: u64| {
            vec![
                Sample {
                    presence: Presence::Asleep,
                    ..sample(T0, 61)
                },
                Sample {
                    millivolts: Some(3_805),
                    source: Source::Push,
                    ..sample(T0 + MIN, 64)
                },
                sample(T0 + MIN + gap_ms, 61),
            ]
        };
        assert!(provisional(&wake_then_use(10 * MIN), 1));
        assert!(!provisional(&wake_then_use(10 * MIN + 1), 1));
    }

    #[test]
    fn session_break_before_voltage_push_is_not_provisional() {
        let s = vec![
            sample(T0, 80),
            Sample::session_break(DeviceKey("logi:4082:1".into()), T0 + 30 * MIN),
            Sample {
                millivolts: Some(3_850),
                source: Source::Push,
                ..sample(T0 + 31 * MIN, 79)
            },
            sample(T0 + 32 * MIN, 79),
        ];
        assert!(!provisional(&s, 2));

        let wake_before_break = vec![
            Sample {
                presence: Presence::Asleep,
                ..sample(T0, 61)
            },
            Sample {
                millivolts: Some(3_805),
                source: Source::Push,
                ..sample(T0 + MIN, 64)
            },
            Sample::session_break(DeviceKey("logi:4082:1".into()), T0 + 2 * MIN),
            Sample {
                millivolts: Some(3_790),
                source: Source::Push,
                ..sample(T0 + 3 * MIN, 62)
            },
        ];
        assert!(!provisional(&wake_before_break, 1));
    }
}

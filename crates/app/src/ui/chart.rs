use std::time::Duration;

use batterysight_core::history::{Sample, provisional};
use batterysight_core::model::{Charge, CoarseLevel, Level, Presence};
use windows::Win32::Foundation::{COLORREF, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    COLOR_WINDOW, COLOR_WINDOWTEXT, CreatePen, CreateSolidBrush, DeleteObject, Ellipse, FillRect,
    GetSysColor, GetTextExtentPoint32W, GetTextMetricsW, HDC, IntersectClipRect, LineTo, MoveToEx,
    PS_DOT, PS_SOLID, Polyline, RestoreDC, SaveDC, SelectObject, SetBkMode, SetTextColor,
    TEXTMETRICW, TRANSPARENT, TextOutW,
};

use super::dwrite::{Stroke, StrokeKind};

const GRID: [u8; 5] = [0, 25, 50, 75, 100];
const NO_DATA: &str = "No readings in this period";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BridgeKind {
    Sleep,

    Rise,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bridge<X> {
    kind: BridgeKind,
    from: (X, u8),
    to: (X, u8),
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Line {
    points: Vec<(u64, u8)>,

    bridge: Option<BridgeKind>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Plot {
    lines: Vec<Line>,

    charging: Vec<(u64, u64)>,

    drawn: bool,
}

impl Plot {
    #[cfg(test)]
    fn bridges(&self) -> Vec<Bridge<u64>> {
        self.lines
            .windows(2)
            .filter_map(|w| {
                Some(Bridge {
                    kind: w[1].bridge?,
                    from: *w[0].points.last()?,
                    to: *w[1].points.first()?,
                })
            })
            .collect()
    }
}

const SHORT_GAP_MS: u64 = 5 * 60_000;

const BRIDGE_MAX_CHANGE: u8 = 5;

const MIN_BRIDGE_PX: f32 = 3.0;

const COLUMN_JITTER: u8 = 3;

const MIN_CHARGE_WIDEN_MS: u64 = 60_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ended {
    Asleep,

    Unobserved,
}

fn plot(samples: &[Sample], from: u64, now: u64) -> Plot {
    let end = samples.partition_point(|s| s.at_unix_ms <= now);
    let start = samples[..end]
        .partition_point(|s| s.at_unix_ms < from)
        .saturating_sub(1);
    let shown = &samples[start..end];
    let mut plot = Plot::default();
    let mut line = Line::default();

    let mut ended: Option<Ended> = None;
    for (i, s) in shown.iter().enumerate() {
        let awake = s.presence == Presence::Online;
        let point = if provisional(&samples[..end], start + i) {
            None
        } else {
            s.level.map(height)
        };
        match point {
            Some(h) if awake || !line.points.is_empty() => {
                if line.points.is_empty() {
                    let last = plot.lines.last().and_then(|l| l.points.last()).copied();
                    match (ended.take(), last) {
                        (Some(Ended::Asleep), Some(last))
                            if last.1.abs_diff(h) <= BRIDGE_MAX_CHANGE =>
                        {
                            line.bridge = Some(BridgeKind::Sleep);
                        }
                        (Some(Ended::Unobserved), Some(last))
                            if s.at_unix_ms.saturating_sub(last.0) <= SHORT_GAP_MS
                                && last.1.abs_diff(h) <= BRIDGE_MAX_CHANGE =>
                        {
                            line = plot.lines.pop().unwrap_or_default();
                        }
                        (Some(Ended::Asleep | Ended::Unobserved), Some(last))
                            if h > last.1.saturating_add(BRIDGE_MAX_CHANGE) =>
                        {
                            line.bridge = Some(BridgeKind::Rise);
                        }
                        _ => {}
                    }
                }
                line.points.push((s.at_unix_ms, h));
            }
            _ => {}
        }
        if !awake || s.level.is_none() {
            let why = if s.presence == Presence::Asleep && s.level.is_some() {
                Ended::Asleep
            } else {
                Ended::Unobserved
            };
            if !line.points.is_empty() {
                plot.lines.push(std::mem::take(&mut line));
                ended = Some(why);
            } else if ended.is_some() && why == Ended::Unobserved {
                ended = Some(Ended::Unobserved);
            }
        }
        if awake && s.charge == Charge::Charging {
            let to = shown.get(i + 1).map_or(now, |next| next.at_unix_ms);
            match plot.charging.last_mut() {
                Some(last) if last.1 == s.at_unix_ms => last.1 = to,
                _ => plot.charging.push((s.at_unix_ms, to)),
            }
        }
    }
    if !line.points.is_empty() {
        plot.lines.push(line);
    }
    plot.drawn = plot
        .lines
        .iter()
        .flat_map(|l| &l.points)
        .any(|&(t, _)| t >= from)
        || plot.charging.iter().any(|&(_, to)| to > from);
    plot
}

fn height(level: Level) -> u8 {
    match level {
        Level::Percent(p) => p.min(100),
        Level::Coarse(CoarseLevel::Critical) => 5,
        Level::Coarse(CoarseLevel::Low) => 20,
        Level::Coarse(CoarseLevel::Good) => 60,
        Level::Coarse(CoarseLevel::Full) => 100,
    }
}

#[derive(Debug, Default, PartialEq)]
struct PixelLine {
    points: Vec<(f32, u8)>,

    bridged: bool,
}

fn columns(
    plot: &Plot,
    x: impl Fn(u64) -> f32,
    left: i32,
    right: i32,
    min_charge_px: i32,
) -> Columns {
    struct Group {
        points: Vec<(f32, u8)>,
        bridge: Option<BridgeKind>,
    }
    let mut groups: Vec<Group> = Vec::new();
    for line in &plot.lines {
        if line.points.is_empty() {
            continue;
        }
        let mapped: Vec<(f32, u8)> = line.points.iter().map(|&(t, p)| (x(t), p)).collect();
        let collapses_bridge = line.bridge == Some(BridgeKind::Sleep)
            && groups
                .last()
                .and_then(|g| g.points.last())
                .is_some_and(|&(prev_x, _)| mapped[0].0 - prev_x < MIN_BRIDGE_PX);
        if collapses_bridge {
            if let Some(g) = groups.last_mut() {
                g.points.extend(mapped);
            }
        } else {
            groups.push(Group {
                points: mapped,
                bridge: line.bridge,
            });
        }
    }

    let mut out = Columns::default();
    for group in groups {
        let reduced = reduce_line(&group.points);
        if reduced.is_empty() {
            continue;
        }
        let mut attached = false;
        if let Some(kind) = group.bridge
            && let Some(prev) = out.lines.last_mut()
            && let (Some(&from), Some(&to)) = (prev.points.last(), reduced.first())
        {
            out.bridges.push(Bridge { kind, from, to });
            prev.bridged = true;
            attached = true;
        }
        out.lines.push(PixelLine {
            points: reduced,
            bridged: attached,
        });
    }

    let min_w = min_charge_px.max(1);
    let mut bands: Vec<(i32, i32)> = Vec::new();
    for &(a, b) in &plot.charging {
        if b <= a {
            continue;
        }
        let (xf, xt) = (x(a), x(b));
        if xt <= left as f32 || xf >= right as f32 {
            continue;
        }
        let mut from = (xf.floor() as i32).clamp(left, right);
        let mut to = (xt.ceil() as i32).clamp(left, right);
        if b - a >= MIN_CHARGE_WIDEN_MS && to - from < min_w {
            let mid = ((xf + xt) * 0.5).round() as i32;
            from = (mid - min_w / 2).clamp(left, (right - min_w).max(left));
            to = (from + min_w).min(right);
        } else if b - a < MIN_CHARGE_WIDEN_MS {
            from = (xf.round() as i32).clamp(left, right);
            to = (xt.round() as i32).clamp(left, right);
        }
        if to > from {
            bands.push((from, to));
        }
    }

    bands.sort_unstable();
    for (from, to) in bands {
        match out.charging.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => out.charging.push((from, to)),
        }
    }
    out
}

fn reduce_line(raw: &[(f32, u8)]) -> Vec<(f32, u8)> {
    let mut out = Vec::new();
    let mut bucket: Vec<(f32, u8)> = Vec::new();
    let mut current_col: Option<i32> = None;
    for &(px, p) in raw {
        let col = px.floor() as i32;
        if let Some(c) = current_col {
            if col < c {
                continue;
            }
            if col > c {
                flush_column(&bucket, &mut out);
                bucket.clear();
                current_col = Some(col);
            }
        } else {
            current_col = Some(col);
        }
        bucket.push((px, p));
    }
    if !bucket.is_empty() {
        flush_column(&bucket, &mut out);
    }
    out
}

fn flush_column(bucket: &[(f32, u8)], out: &mut Vec<(f32, u8)>) {
    if bucket.len() == 1 {
        out.push(bucket[0]);
        return;
    }
    let (mut min_i, mut max_i) = (0, 0);
    for (i, &(_, p)) in bucket.iter().enumerate() {
        if p < bucket[min_i].1 {
            min_i = i;
        }
        if p > bucket[max_i].1 {
            max_i = i;
        }
    }
    let spread = bucket[max_i].1 - bucket[min_i].1;
    if spread <= COLUMN_JITTER {
        let sum: u32 = bucket.iter().map(|&(_, p)| u32::from(p)).sum();
        let len = bucket.len() as u32;
        let mean = ((sum + len / 2) / len) as u8;
        let mid_x = (bucket[0].0 + bucket[bucket.len() - 1].0) * 0.5;
        out.push((mid_x, mean));
        return;
    }

    let last_i = bucket.len() - 1;
    let mut indices = [0, min_i, max_i, last_i];
    indices.sort_unstable();
    let mut prev_idx = None;
    let mut prev_p = None;
    for idx in indices {
        if prev_idx == Some(idx) {
            continue;
        }
        prev_idx = Some(idx);
        let pt = bucket[idx];
        if prev_p == Some(pt.1) && idx != last_i {
            continue;
        }
        if prev_p == Some(pt.1) && idx == last_i {
            continue;
        }
        prev_p = Some(pt.1);
        out.push(pt);
    }
}

#[derive(Debug, Default, PartialEq)]
struct Columns {
    lines: Vec<PixelLine>,

    bridges: Vec<Bridge<f32>>,

    charging: Vec<(i32, i32)>,
}

fn start_label(span_ms: u64) -> String {
    const HOUR: u64 = 3_600_000;
    let hours = span_ms / HOUR;
    if hours > 48 {
        format!("{} days ago", hours / 24)
    } else {
        format!("{hours} h ago")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Colors {
    background: COLORREF,
    grid: COLORREF,
    text: COLORREF,
    line: COLORREF,
    line_rgb: [u8; 3],
    charging: COLORREF,
}

const LIGHT_COLORS: Colors = Colors {
    background: rgb(255, 255, 255),
    grid: rgb(229, 229, 229),
    text: rgb(96, 96, 96),
    line: rgb(LINE_RGB[0], LINE_RGB[1], LINE_RGB[2]),
    line_rgb: LINE_RGB,
    charging: rgb(223, 246, 221),
};

const LINE_RGB: [u8; 3] = [0, 103, 192];
const DARK_LINE_RGB: [u8; 3] = [96, 205, 255];

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}

fn colors_for(window_bg: COLORREF, window_text: COLORREF) -> Colors {
    let r = window_bg.0 & 0xFF;
    let g = (window_bg.0 >> 8) & 0xFF;
    let b = (window_bg.0 >> 16) & 0xFF;
    let luma = (r * 299 + g * 587 + b * 114) / 1000;
    if luma >= 128 {
        LIGHT_COLORS
    } else {
        Colors {
            background: window_bg,
            grid: rgb(64, 64, 64),
            text: window_text,
            line: rgb(DARK_LINE_RGB[0], DARK_LINE_RGB[1], DARK_LINE_RGB[2]),
            line_rgb: DARK_LINE_RGB,
            charging: rgb(27, 58, 35),
        }
    }
}

fn system_colors() -> Colors {
    let (bg, fg) = unsafe {
        (
            COLORREF(GetSysColor(COLOR_WINDOW)),
            COLORREF(GetSysColor(COLOR_WINDOWTEXT)),
        )
    };
    colors_for(bg, fg)
}

pub fn paint(dc: HDC, rect: RECT, samples: &[Sample], window: Duration) {
    let now = super::unix_now_ms();
    let span = u64::try_from(window.as_millis()).unwrap_or(u64::MAX).max(1);
    let from = now.saturating_sub(span);
    let plot = plot(samples, from, now);
    let colors = system_colors();

    unsafe {
        let saved = SaveDC(dc);
        fill(dc, &rect, colors.background);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, colors.text);
        let mut metrics = TEXTMETRICW::default();
        let _ = GetTextMetricsW(dc, &mut metrics);
        let text_h = metrics.tmHeight.max(1);

        let thick = (text_h / 7).max(1);
        let area = RECT {
            left: rect.left + text_width(dc, "100 %") + text_h / 2,
            top: rect.top + text_h / 2,
            right: rect.right - text_h / 2,
            bottom: rect.bottom - text_h - text_h / 4,
        };
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        if width < 2 || height < 2 {
            let _ = RestoreDC(dc, saved);
            return;
        }
        let x = |t: u64| {
            let offset = (t as f64 - from as f64) * f64::from(width) / (span as f64);
            area.left as f32 + offset.clamp(-1_000_000.0, 1_000_000.0) as f32
        };
        let y = |p: u8| area.bottom - i32::from(p) * height / 100;
        let min_charge_px = (thick + 1).max(3);
        let columns = columns(&plot, x, area.left, area.right, min_charge_px);

        for &(left, right) in &columns.charging {
            let band = RECT {
                left,
                top: area.top,
                right,
                bottom: area.bottom,
            };
            fill(dc, &band, colors.charging);
        }
        let grid_pen = CreatePen(PS_SOLID, 1, colors.grid);
        SelectObject(dc, grid_pen.into());
        for p in GRID {
            let _ = MoveToEx(dc, area.left, y(p), None);
            let _ = LineTo(dc, area.right, y(p));
            if p % 50 == 0 {
                let label = format!("{p} %");
                let w = text_width(dc, &label);
                text(dc, area.left - text_h / 4 - w, y(p) - text_h / 2, &label);
            }
        }
        let below = area.bottom + text_h / 8;
        text(dc, area.left, below, &start_label(span));
        text(dc, area.right - text_width(dc, "now"), below, "now");
        if !plot.drawn {
            let w = text_width(dc, NO_DATA);
            text(
                dc,
                area.left + (width - w) / 2,
                area.top + (height - text_h) / 2,
                NO_DATA,
            );
        }

        let bounds = RECT {
            left: area.left,
            top: area.top - thick,
            right: area.right + thick,
            bottom: area.bottom + thick,
        };
        let at = |x: f32, p: u8| (x - bounds.left as f32, (y(p) - bounds.top) as f32);
        let strokes: Vec<Stroke> = columns
            .bridges
            .iter()
            .map(|b| Stroke {
                points: vec![at(b.from.0, b.from.1), at(b.to.0, b.to.1)],
                kind: match b.kind {
                    BridgeKind::Sleep => StrokeKind::Dashed,
                    BridgeKind::Rise => StrokeKind::Dotted,
                },
            })
            .chain(columns.lines.iter().map(|line| {
                let points = match &line.points[..] {
                    [(px, p)] if line.bridged => vec![at(*px, *p), at(*px, *p)],
                    pts => pts.iter().map(|&(px, p)| at(px, p)).collect(),
                };
                Stroke {
                    points,
                    kind: StrokeKind::Solid,
                }
            }))
            .collect();

        let width = text_h as f32 / 7.0;
        let smooth = super::dwrite::with(|e| {
            e.stroke(dc, bounds, &strokes, colors.line_rgb, width)
                .map(Some)
        })
        .is_some();
        IntersectClipRect(dc, bounds.left, bounds.top, bounds.right, bounds.bottom);
        let line_pen = CreatePen(PS_SOLID, thick, colors.line);
        let bridge_pen = CreatePen(PS_DOT, 1, colors.line);
        let dot_brush = CreateSolidBrush(colors.line);
        if !smooth {
            SelectObject(dc, bridge_pen.into());
            for b in &columns.bridges {
                let _ = MoveToEx(dc, b.from.0.round() as i32, y(b.from.1), None);
                let _ = LineTo(dc, b.to.0.round() as i32, y(b.to.1));
            }
            SelectObject(dc, line_pen.into());
            SelectObject(dc, dot_brush.into());
            for line in &columns.lines {
                let points: Vec<POINT> = line
                    .points
                    .iter()
                    .map(|&(px, p)| POINT {
                        x: px.round() as i32,
                        y: y(p),
                    })
                    .collect();
                if let [dot] = points[..] {
                    let r = if line.bridged {
                        (thick / 2).max(1)
                    } else {
                        thick
                    };
                    let _ = Ellipse(dc, dot.x - r, dot.y - r, dot.x + r + 1, dot.y + r + 1);
                } else {
                    let _ = Polyline(dc, &points);
                }
            }
        }
        let _ = RestoreDC(dc, saved);
        let _ = DeleteObject(grid_pen.into());
        let _ = DeleteObject(line_pen.into());
        let _ = DeleteObject(bridge_pen.into());
        let _ = DeleteObject(dot_brush.into());
    }
}

unsafe fn fill(dc: HDC, rect: &RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

unsafe fn text(dc: HDC, x: i32, y: i32, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().collect();

    let _ = unsafe { TextOutW(dc, x, y, &wide) };
}

unsafe fn text_width(dc: HDC, text: &str) -> i32 {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();

    let _ = unsafe { GetTextExtentPoint32W(dc, &wide, &mut size) };
    size.cx
}

#[cfg(test)]
mod tests {
    use super::*;
    use batterysight_core::model::{Charge, DeviceKey, Presence, Source};

    const T: u64 = 1_795_478_400_000;
    const MIN: u64 = 60_000;

    fn s(at: u64, level: Option<Level>, presence: Presence, charge: Charge) -> Sample {
        Sample {
            at_unix_ms: T + at * MIN,
            key: DeviceKey("logi:4082:1".into()),
            level,
            charge,
            presence,
            millivolts: None,
            source: Source::Query,
        }
    }

    fn on(at: u64, p: u8) -> Sample {
        s(
            at,
            Some(Level::Percent(p)),
            Presence::Online,
            Charge::Discharging,
        )
    }

    fn at(m: u64) -> u64 {
        T + m * MIN
    }

    fn line_points(plot: &Plot) -> Vec<Vec<(u64, u8)>> {
        plot.lines.iter().map(|l| l.points.clone()).collect()
    }

    #[test]
    fn lines_break_where_the_device_slept() {
        let samples = [
            on(10, 90),
            on(20, 88),
            s(
                30,
                Some(Level::Percent(86)),
                Presence::Asleep,
                Charge::Discharging,
            ),
            s(
                40,
                Some(Level::Percent(86)),
                Presence::Offline,
                Charge::Discharging,
            ),
            on(50, 85),
            s(55, None, Presence::Online, Charge::Unknown),
            on(60, 84),
        ];
        assert_eq!(
            line_points(&plot(&samples, at(0), at(70))),
            [
                vec![(at(10), 90), (at(20), 88), (at(30), 86)],
                vec![(at(50), 85)],
                vec![(at(60), 84)],
            ]
        );
    }

    fn restart(at: u64) -> Sample {
        Sample::session_break(DeviceKey("logi:4082:1".into()), T + at * MIN)
    }

    #[test]
    fn a_sleep_is_bridged_to_the_next_wake() {
        let samples = [on(10, 90), asleep(30, 88), on(60, 87), on(70, 86)];
        let p = plot(&samples, at(0), at(80));
        assert_eq!(
            line_points(&p),
            [
                vec![(at(10), 90), (at(30), 88)],
                vec![(at(60), 87), (at(70), 86)],
            ]
        );
        assert_eq!(
            p.bridges(),
            [Bridge {
                kind: BridgeKind::Sleep,
                from: (at(30), 88),
                to: (at(60), 87),
            }]
        );
    }

    #[test]
    fn a_rising_gap_is_bridged_dotted_as_inferred_charging() {
        let samples = [on(10, 78), asleep(20, 78), on(600, 100)];
        let p = plot(&samples, at(0), at(610));
        assert_eq!(p.lines.len(), 2);
        assert_eq!(
            p.bridges(),
            [Bridge {
                kind: BridgeKind::Rise,
                from: (at(20), 78),
                to: (at(600), 100),
            }]
        );

        let dropped = [on(10, 78), asleep(20, 78), on(600, 60)];
        assert!(plot(&dropped, at(0), at(610)).bridges().is_empty());
    }

    #[test]
    fn a_quick_restart_does_not_break_the_line() {
        let samples = [on(10, 90), on(20, 89), restart(23), on(23, 89), on(30, 88)];
        let p = plot(&samples, at(0), at(40));
        assert_eq!(
            line_points(&p),
            [vec![(at(10), 90), (at(20), 89), (at(23), 89), (at(30), 88)]]
        );
        assert!(p.bridges().is_empty());
    }

    #[test]
    fn a_quick_restart_across_a_large_jump_stays_open() {
        let charging = |m, p| {
            s(
                m,
                Some(Level::Percent(p)),
                Presence::Online,
                Charge::Charging,
            )
        };
        let samples = [on(10, 18), restart(12), charging(12, 50), charging(18, 57)];
        let p = plot(&samples, at(0), at(30));
        assert_eq!(
            line_points(&p),
            [vec![(at(10), 18)], vec![(at(12), 50), (at(18), 57)]]
        );
        assert_eq!(
            p.bridges(),
            [Bridge {
                kind: BridgeKind::Rise,
                from: (at(10), 18),
                to: (at(12), 50),
            }]
        );
    }

    #[test]
    fn unobserved_stretches_stay_gaps() {
        let off = [on(10, 90), restart(11), on(70, 85)];
        let p = plot(&off, at(0), at(80));
        assert_eq!(line_points(&p), [vec![(at(10), 90)], vec![(at(70), 85)]]);
        assert!(p.bridges().is_empty());

        let slept_then_off = [on(10, 90), asleep(20, 89), restart(30), on(90, 80)];
        let p = plot(&slept_then_off, at(0), at(100));
        assert_eq!(p.lines.len(), 2);
        assert!(p.bridges().is_empty());
    }

    #[test]
    fn line_enters_from_the_sample_before_the_window() {
        let samples = [on(0, 95), on(10, 94), on(30, 93), on(40, 92)];
        let p = plot(&samples, at(20), at(50));
        assert_eq!(
            line_points(&p),
            [vec![(at(10), 94), (at(30), 93), (at(40), 92)]]
        );

        assert_eq!(
            line_points(&plot(&samples, at(0), at(15))),
            [vec![(at(0), 95), (at(10), 94)]]
        );
    }

    #[test]
    fn charging_is_shaded_until_the_next_sample_or_now() {
        let charging = |m, p| {
            s(
                m,
                Some(Level::Percent(p)),
                Presence::Online,
                Charge::Charging,
            )
        };
        let samples = [
            on(0, 20),
            charging(10, 25),
            charging(20, 40),
            on(30, 60),
            charging(40, 61),
        ];
        let p = plot(&samples, at(0), at(50));
        assert_eq!(p.charging, [(at(10), at(30)), (at(40), at(50))]);
        assert_eq!(p.lines.len(), 1, "charging does not break the line");
    }

    #[test]
    fn coarse_levels_are_plotted_at_fixed_heights() {
        let coarse = |m, c| {
            s(
                m,
                Some(Level::Coarse(c)),
                Presence::Online,
                Charge::Discharging,
            )
        };
        let samples = [
            coarse(0, CoarseLevel::Full),
            coarse(1, CoarseLevel::Good),
            coarse(2, CoarseLevel::Low),
            coarse(3, CoarseLevel::Critical),
        ];
        let heights: Vec<u8> = plot(&samples, at(0), at(5)).lines[0]
            .points
            .iter()
            .map(|p| p.1)
            .collect();
        assert_eq!(heights, [100, 60, 20, 5]);
    }

    #[test]
    fn session_break_leaves_a_gap() {
        let samples = [
            on(0, 82),
            on(60, 80),
            Sample::session_break(DeviceKey("logi:4082:1".into()), at(600)),
            on(600, 80),
            on(660, 78),
        ];
        assert_eq!(
            line_points(&plot(&samples, at(0), at(700))),
            [
                vec![(at(0), 82), (at(60), 80)],
                vec![(at(600), 80), (at(660), 78)]
            ]
        );
    }

    #[test]
    fn a_session_gap_stays_open_within_one_column() {
        let charging = |m, p| {
            s(
                m,
                Some(Level::Percent(p)),
                Presence::Online,
                Charge::Charging,
            )
        };
        let samples = [
            on(0, 24),
            on(19, 18),
            Sample::session_break(DeviceKey("logi:4082:1".into()), at(25)),
            charging(25, 50),
            charging(31, 57),
        ];
        let p = plot(&samples, at(0), at(40));
        let c = columns(&p, |t| (t - T) as f32 / (17 * MIN) as f32, 0, 2, 1);

        assert_eq!(c.lines.len(), 2);
        assert_eq!(c.lines[0].points.last().unwrap().1, 18);
        assert_eq!(
            c.lines[1]
                .points
                .iter()
                .map(|&(_, p)| p)
                .collect::<Vec<_>>(),
            [50, 57]
        );
        assert_eq!(c.bridges.len(), 1);
        assert_eq!(c.bridges[0].kind, BridgeKind::Rise);
        assert!(c.lines[0].bridged && c.lines[1].bridged);
    }

    #[test]
    fn no_data_whenever_nothing_is_drawn() {
        let samples = [on(0, 90)];
        assert!(!plot(&samples, at(10), at(20)).drawn);

        let samples = [
            on(0, 90),
            Sample::session_break(DeviceKey("logi:4082:1".into()), at(15)),
        ];
        assert!(!plot(&samples, at(10), at(20)).drawn);
        assert!(plot(&[on(0, 90), on(15, 89)], at(10), at(20)).drawn);
        assert!(!plot(&[], at(10), at(20)).drawn);

        let samples = [
            s(
                12,
                Some(Level::Percent(50)),
                Presence::Asleep,
                Charge::Discharging,
            ),
            s(
                14,
                Some(Level::Percent(50)),
                Presence::Offline,
                Charge::Discharging,
            ),
            s(16, None, Presence::Online, Charge::Unknown),
        ];
        assert!(!plot(&samples, at(10), at(20)).drawn);

        let charging = [s(12, None, Presence::Online, Charge::Charging)];
        assert!(plot(&charging, at(10), at(20)).drawn);

        let samples = [
            on(0, 90),
            s(
                15,
                Some(Level::Percent(89)),
                Presence::Asleep,
                Charge::Discharging,
            ),
        ];
        assert!(plot(&samples, at(10), at(20)).drawn);
    }

    #[test]
    fn charging_is_shaded_only_while_online() {
        let charging = |m, presence| s(m, Some(Level::Percent(50)), presence, Charge::Charging);

        let samples = [
            charging(0, Presence::Offline),
            charging(10, Presence::Asleep),
        ];
        assert!(plot(&samples, at(0), at(50)).charging.is_empty());

        let samples = [
            charging(10, Presence::Online),
            charging(30, Presence::Offline),
        ];
        assert_eq!(plot(&samples, at(0), at(50)).charging, [(at(10), at(30))]);
    }

    #[test]
    fn columns_smooth_small_jitter_and_preserve_large_swings_and_narrow_charges() {
        let plot = Plot {
            lines: vec![
                Line {
                    points: vec![
                        (0, 90),
                        (MIN, 89),
                        (4 * MIN, 91),
                        (10 * MIN, 80),
                        (14 * MIN, 70),
                    ],
                    bridge: None,
                },
                Line {
                    points: vec![(21 * MIN, 69)],
                    bridge: None,
                },
            ],

            charging: vec![
                (0, 10_000),
                (0, 3 * MIN),
                (5 * MIN, 12 * MIN),
                (14 * MIN, 16 * MIN),
                (30 * MIN, 200 * MIN),
            ],
            drawn: true,
        };
        let c = columns(&plot, |t| t as f32 / (5 * MIN) as f32, 0, 20, 3);
        assert_eq!(c.lines.len(), 2);

        assert_eq!(
            c.lines[0]
                .points
                .iter()
                .map(|&(_, p)| p)
                .collect::<Vec<_>>(),
            [90, 80, 70]
        );
        assert_eq!(c.lines[1].points.len(), 1);

        assert_eq!(c.charging, [(0, 5), (6, 20)]);

        let blip = Plot {
            charging: vec![(5 * MIN, 5 * MIN + 5_000)],
            ..Plot::default()
        };
        assert!(
            columns(&blip, |t| t as f32 / (5 * MIN) as f32, 0, 20, 3)
                .charging
                .is_empty()
        );

        let span = 30 * 24 * 60 * MIN;
        let now = T + span;
        let right_edge = Plot {
            charging: vec![
                (now - 36 * MIN - 1_000, now - 36 * MIN + 1_000),
                (now - 35 * MIN, now - 25 * MIN),
            ],
            ..Plot::default()
        };
        let c = columns(
            &right_edge,
            |t| (t - T) as f32 * 600.0 / span as f32,
            0,
            600,
            3,
        );
        assert_eq!(c.charging, [(597, 600)]);
    }

    #[test]
    fn a_level_change_during_sleep_does_not_draw_a_solid_step() {
        let samples = [
            on(0, 67),
            s(
                230,
                Some(Level::Percent(67)),
                Presence::Asleep,
                Charge::Discharging,
            ),
            on(231, 61),
        ];
        let p = plot(&samples, at(0), at(240));
        let c = columns(&p, |t| (t - at(0)) as f32 / (2 * MIN) as f32, 0, 120, 1);
        assert_eq!(c.lines.len(), 2);
        assert_eq!(c.lines[0].points.last().unwrap().1, 67);
        assert_eq!(c.lines[1].points[0].1, 61);
        assert!(c.bridges.is_empty());
    }

    fn wake_push(at: u64, p: u8) -> Sample {
        Sample {
            millivolts: Some(3_800),
            source: Source::Push,
            ..on(at, p)
        }
    }

    fn asleep(at: u64, p: u8) -> Sample {
        s(
            at,
            Some(Level::Percent(p)),
            Presence::Asleep,
            Charge::Discharging,
        )
    }

    #[test]
    fn a_wake_reading_gives_way_to_a_reading_soon_after() {
        let brk = |m| Sample::session_break(DeviceKey("logi:4082:1".into()), at(m));

        let samples = [
            asleep(0, 61),
            wake_push(10, 64),
            brk(11),
            on(11, 61),
            on(20, 60),
        ];
        assert_eq!(
            line_points(&plot(&samples, at(0), at(30))),
            [vec![(at(11), 61), (at(20), 60)]]
        );

        let samples = [
            asleep(0, 50),
            wake_push(10, 58),
            asleep(12, 58),
            wake_push(14, 58),
            on(15, 50),
        ];
        assert_eq!(
            line_points(&plot(&samples, at(0), at(30))),
            [vec![(at(15), 50)]]
        );

        let samples = [asleep(0, 50), wake_push(10, 58)];
        assert_eq!(
            line_points(&plot(&samples, at(0), at(30))),
            [vec![(at(10), 58)]]
        );
        let samples = [asleep(0, 50), wake_push(10, 58), on(21, 50)];
        assert_eq!(
            line_points(&plot(&samples, at(0), at(30))),
            [vec![(at(10), 58), (at(21), 50)]]
        );

        let samples = [on(0, 60), wake_push(10, 64), on(11, 61)];
        assert_eq!(plot(&samples, at(0), at(30)).lines[0].points.len(), 3);
        let pushed = Sample {
            source: Source::Push,
            ..on(10, 64)
        };
        let samples = [asleep(0, 61), pushed, on(11, 61)];
        assert_eq!(
            line_points(&plot(&samples, at(0), at(30))),
            [vec![(at(10), 64), (at(11), 61)]]
        );
    }

    #[test]
    fn a_short_nap_collapses_instead_of_splitting_into_dots() {
        let samples = [
            on(0, 90),
            on(8, 89),
            asleep(10, 89),
            on(11, 89),
            asleep(42, 89),
        ];
        let p = plot(&samples, at(0), at(60));
        let c = columns(&p, |t| (t - at(0)) as f32 / (2 * MIN) as f32, 0, 30, 1);
        assert_eq!(c.lines.len(), 1);
        assert!(c.bridges.is_empty());
    }

    #[test]
    fn a_brief_wake_between_long_sleeps_is_marked_bridged() {
        let samples = [
            on(0, 80),
            asleep(4, 80),
            on(20, 79),
            asleep(21, 79),
            on(40, 78),
            on(50, 77),
        ];
        let p = plot(&samples, at(0), at(60));
        let c = columns(&p, |t| (t - at(0)) as f32 / (2 * MIN) as f32, 0, 30, 1);
        assert_eq!(c.lines.len(), 3);
        assert_eq!(c.bridges.len(), 2);
        assert_eq!(c.lines[1].points.len(), 1);
        assert!(c.lines[1].bridged, "bridged 1-point vertex is not a 2x dot");
    }

    #[test]
    fn chart_palette_keeps_light_defaults_and_adapts_to_dark_system_theme() {
        assert_eq!(colors_for(rgb(255, 255, 255), rgb(0, 0, 0)), LIGHT_COLORS);
        let dark = colors_for(rgb(0, 0, 0), rgb(255, 255, 255));
        assert_eq!(dark.background, rgb(0, 0, 0));
        assert_eq!(dark.text, rgb(255, 255, 255));
        assert_eq!(dark.line_rgb, DARK_LINE_RGB);
        assert_ne!(dark.charging, LIGHT_COLORS.charging);
    }
}

use crate::models::{LyricsData, LyricsTheme, SyncKind};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CubicBezier {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl CubicBezier {
    pub const fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Self { x1, y1, x2, y2 }
    }

    #[inline]
    fn sample_x(self, u: f32) -> f32 {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * self.x1 + 3.0 * inv * u * u * self.x2 + u * u * u
    }

    #[inline]
    fn sample_x_deriv(self, u: f32) -> f32 {
        let inv = 1.0 - u;
        3.0 * inv * inv * self.x1
            + 6.0 * inv * u * (self.x2 - self.x1)
            + 3.0 * u * u * (1.0 - self.x2)
    }

    #[inline]
    fn sample_y(self, u: f32) -> f32 {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * self.y1 + 3.0 * inv * u * u * self.y2 + u * u * u
    }

    pub fn ease(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }

        let mut u = t;
        let mut converged = false;
        for _ in 0..8 {
            let err = self.sample_x(u) - t;
            if err.abs() < 1e-5 {
                converged = true;
                break;
            }
            let d = self.sample_x_deriv(u);
            if d.abs() < 1e-6 {
                break;
            }
            let next = u - err / d;
            if !(0.0..=1.0).contains(&next) {
                break;
            }
            u = next;
        }

        if !converged {
            let mut lo = 0.0f32;
            let mut hi = 1.0f32;
            u = t;
            for _ in 0..16 {
                let x = self.sample_x(u);
                if (x - t).abs() < 1e-5 {
                    break;
                }
                if x < t {
                    lo = u;
                } else {
                    hi = u;
                }
                u = 0.5 * (lo + hi);
            }
        }

        self.sample_y(u).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Depth {
    pub alpha: f32,
    pub blur: f32,
    pub scale: f32,
}

impl Depth {
    pub const fn new(alpha: f32, blur: f32, scale: f32) -> Self {
        Self { alpha, blur, scale }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            alpha: self.alpha + (other.alpha - self.alpha) * t,
            blur: self.blur + (other.blur - self.blur) * t,
            scale: self.scale + (other.scale - self.scale) * t,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ThemeMotion {
    pub scroll_ms: f32,
    pub scroll_curve: CubicBezier,
    pub focus_ms: f32,
    pub focus_curve: CubicBezier,
    pub anchor: f32,
    pub unswept_alpha: f32,
    pub past: [Depth; 4],
    pub upcoming: [Depth; 4],
    pub active_scale: f32,
    pub glow_alpha: f32,
    pub glow_radius: f32,
    pub lift_px: f32,
    pub word_push: bool,
    pub sweep: bool,
    pub crossfade_ms: f32,
    pub stagger_ms: f32,
    pub edge_top: f32,
    pub edge_bottom: f32,
}

pub fn theme_motion(theme: LyricsTheme) -> ThemeMotion {
    let default_curve = CubicBezier::new(0.785, 0.14, 0.11, 0.945);
    match theme {
        LyricsTheme::Default => ThemeMotion {
            scroll_ms: 490.0,
            scroll_curve: default_curve,
            focus_ms: 490.0,
            focus_curve: default_curve,
            anchor: 0.39,
            unswept_alpha: 0.44,
            past: [Depth::new(0.42, 0.0, 1.0); 4],
            upcoming: [Depth::new(0.42, 0.0, 1.0); 4],
            active_scale: 1.0,
            glow_alpha: 0.10,
            glow_radius: 8.0,
            lift_px: 2.2,
            word_push: true,
            sweep: true,
            crossfade_ms: 0.0,
            stagger_ms: 0.0,
            edge_top: 0.08,
            edge_bottom: 0.88,
        },
        LyricsTheme::AppleMusic => {
            let curve = CubicBezier::new(0.22, 1.0, 0.36, 1.0);
            ThemeMotion {
                scroll_ms: 370.0,
                scroll_curve: curve,
                focus_ms: 380.0,
                focus_curve: curve,
                anchor: 0.27,
                unswept_alpha: 0.42,
                past: [
                    Depth::new(0.28, 2.0, 0.98),
                    Depth::new(0.22, 3.2, 0.98),
                    Depth::new(0.16, 4.5, 0.98),
                    Depth::new(0.10, 4.5, 0.98),
                ],
                upcoming: [
                    Depth::new(0.28, 1.25, 0.98),
                    Depth::new(0.24, 2.75, 0.97),
                    Depth::new(0.18, 5.0, 0.96),
                    Depth::new(0.16, 5.0, 0.96),
                ],
                active_scale: 1.0,
                glow_alpha: 0.32,
                glow_radius: 18.0,
                lift_px: 2.8,
                word_push: true,
                sweep: true,
                crossfade_ms: 0.0,
                stagger_ms: 30.0,
                edge_top: 0.10,
                edge_bottom: 0.88,
            }
        }
        LyricsTheme::DynamicBackground => {
            let curve = CubicBezier::new(0.80, 0.22, 0.085, 0.835);
            ThemeMotion {
                scroll_ms: 400.0,
                scroll_curve: curve,
                focus_ms: 400.0,
                focus_curve: curve,
                anchor: 0.37,
                unswept_alpha: 0.42,
                past: [Depth::new(0.40, 0.0, 1.0); 4],
                upcoming: [Depth::new(0.41, 0.0, 1.0); 4],
                active_scale: 1.0,
                glow_alpha: 0.10,
                glow_radius: 10.0,
                lift_px: 1.8,
                word_push: true,
                sweep: true,
                crossfade_ms: 0.0,
                stagger_ms: 0.0,
                edge_top: 0.14,
                edge_bottom: 0.82,
            }
        }
        LyricsTheme::Hdr => {
            let curve = CubicBezier::new(1.0, 0.135, 0.20, 0.89);
            ThemeMotion {
                scroll_ms: 466.0,
                scroll_curve: curve,
                focus_ms: 450.0,
                focus_curve: curve,
                anchor: 0.33,
                unswept_alpha: 0.29,
                past: [
                    Depth::new(0.15, 3.0, 0.98),
                    Depth::new(0.13, 3.0, 0.98),
                    Depth::new(0.10, 3.5, 0.98),
                    Depth::new(0.06, 3.5, 0.98),
                ],
                upcoming: [Depth::new(0.25, 0.0, 1.0); 4],
                active_scale: 1.0,
                glow_alpha: 0.20,
                glow_radius: 12.0,
                lift_px: 3.0,
                word_push: true,
                sweep: true,
                crossfade_ms: 0.0,
                stagger_ms: 0.0,
                edge_top: 0.10,
                edge_bottom: 0.88,
            }
        }
        LyricsTheme::Minimal => ThemeMotion {
            scroll_ms: 370.0,
            scroll_curve: CubicBezier::new(0.35, 0.30, 0.25, 0.90),
            focus_ms: 215.0,
            focus_curve: CubicBezier::new(0.25, 0.1, 0.25, 1.0),
            anchor: 0.405,
            unswept_alpha: 0.10,
            past: [
                Depth::new(0.55, 0.0, 1.0),
                Depth::new(0.45, 0.0, 1.0),
                Depth::new(0.40, 0.0, 1.0),
                Depth::new(0.40, 0.0, 1.0),
            ],
            upcoming: [
                Depth::new(0.10, 0.0, 1.0),
                Depth::new(0.08, 0.0, 1.0),
                Depth::new(0.06, 0.0, 1.0),
                Depth::new(0.06, 0.0, 1.0),
            ],
            active_scale: 1.0,
            glow_alpha: 0.0,
            glow_radius: 0.0,
            lift_px: 0.0,
            word_push: false,
            sweep: false,
            crossfade_ms: 215.0,
            stagger_ms: 0.0,
            edge_top: 0.0,
            edge_bottom: 1.0,
        },
        LyricsTheme::Spotlight => {
            let curve = CubicBezier::new(0.80, 0.11, 0.08, 0.90);
            ThemeMotion {
                scroll_ms: 517.0,
                scroll_curve: curve,
                focus_ms: 517.0,
                focus_curve: curve,
                anchor: 0.388,
                unswept_alpha: 0.30,
                past: [
                    Depth::new(0.20, 2.5, 0.98),
                    Depth::new(0.17, 3.0, 0.98),
                    Depth::new(0.14, 3.5, 0.98),
                    Depth::new(0.10, 3.5, 0.98),
                ],
                upcoming: [
                    Depth::new(0.31, 0.0, 1.0),
                    Depth::new(0.23, 0.0, 1.0),
                    Depth::new(0.23, 0.0, 1.0),
                    Depth::new(0.23, 0.0, 1.0),
                ],
                active_scale: 1.0,
                glow_alpha: 0.24,
                glow_radius: 14.0,
                lift_px: 2.0,
                word_push: true,
                sweep: true,
                crossfade_ms: 0.0,
                stagger_ms: 0.0,
                edge_top: 0.06,
                edge_bottom: 0.94,
            }
        }
        LyricsTheme::Lucid => ThemeMotion {
            scroll_ms: 450.0,
            scroll_curve: default_curve,
            focus_ms: 280.0,
            focus_curve: CubicBezier::new(0.33, 1.0, 0.68, 1.0),
            anchor: 0.50,
            unswept_alpha: 0.28,
            past: [
                Depth::new(0.42, 0.0, 1.0),
                Depth::new(0.28, 0.0, 1.0),
                Depth::new(0.18, 0.0, 1.0),
                Depth::new(0.18, 0.0, 1.0),
            ],
            upcoming: [
                Depth::new(0.42, 0.0, 1.0),
                Depth::new(0.28, 0.0, 1.0),
                Depth::new(0.18, 0.0, 1.0),
                Depth::new(0.18, 0.0, 1.0),
            ],
            active_scale: 1.06,
            glow_alpha: 0.13,
            glow_radius: 8.0,
            lift_px: 2.6,
            word_push: true,
            sweep: true,
            crossfade_ms: 0.0,
            stagger_ms: 0.0,
            edge_top: 0.0,
            edge_bottom: 1.0,
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveSet {
    pub focus: Option<usize>,
    pub active: Vec<usize>,
}

pub fn compute_active(data: &LyricsData, pos_ms: u64) -> ActiveSet {
    if data.sync_kind == SyncKind::Plain || data.lines.is_empty() {
        return ActiveSet {
            focus: None,
            active: Vec::new(),
        };
    }
    let idx = data.lines.partition_point(|l| l.start_ms <= pos_ms);
    if idx == 0 {
        return ActiveSet {
            focus: None,
            active: Vec::new(),
        };
    }
    let focus_idx = idx - 1;
    let start_scan = focus_idx.saturating_sub(8);
    let mut active = Vec::new();
    for i in start_scan..=focus_idx {
        let line = &data.lines[i];
        if i == focus_idx || (line.start_ms <= pos_ms && pos_ms < line.end_ms) {
            active.push(i);
        }
    }
    ActiveSet {
        focus: Some(focus_idx),
        active,
    }
}

pub fn row_fills(row_widths: &[f32], frac: f32) -> Vec<f32> {
    let total: f32 = row_widths.iter().sum();
    let mut remaining = frac.clamp(0.0, 1.0) * total;
    row_widths
        .iter()
        .map(|&w| {
            let fill = remaining.clamp(0.0, w.max(0.0));
            remaining = (remaining - w.max(0.0)).max(0.0);
            fill
        })
        .collect()
}

pub fn depth_for(m: &ThemeMotion, dist: isize, focus_fade: bool) -> Depth {
    if dist == 0 {
        return Depth::new(1.0, 0.0, m.active_scale);
    }
    if !focus_fade {
        return Depth::new(0.60, 0.0, 1.0);
    }
    let slot = dist.unsigned_abs().saturating_sub(1).min(3);
    if dist < 0 {
        m.past[slot]
    } else {
        m.upcoming[slot]
    }
}

pub const BOUNCE_TAIL_MS: f64 = 200.0;

pub fn word_bounce_envelope(pos_ms: f64, start_ms: u64, end_ms: u64) -> f32 {
    let start = start_ms as f64;
    let end = end_ms.max(start_ms.saturating_add(120)) as f64;
    if pos_ms <= start || pos_ms >= end + BOUNCE_TAIL_MS {
        return 0.0;
    }
    let dur = end - start;
    let attack = (dur * 0.35).clamp(60.0, 180.0).min(dur * 0.8);
    if pos_ms < start + attack {
        let t = ((pos_ms - start) / attack).clamp(0.0, 1.0) as f32;
        (t * std::f32::consts::FRAC_PI_2).sin()
    } else if pos_ms <= end {
        let hold_dur = (dur - attack).max(1.0);
        let t = ((pos_ms - (start + attack)) / hold_dur).clamp(0.0, 1.0) as f32;
        1.0 - 0.18 * (1.0 - (t * std::f32::consts::FRAC_PI_2).cos())
    } else {
        let t = ((pos_ms - end) / BOUNCE_TAIL_MS).clamp(0.0, 1.0) as f32;
        0.82 * (1.0 - t * t * (3.0 - 2.0 * t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{LyricLine, LyricsSource};

    fn dummy_line(start_ms: u64, end_ms: u64) -> LyricLine {
        LyricLine {
            start_ms,
            end_ms,
            text: "line".to_string(),
            words: Vec::new(),
            background_text: None,
            translation_text: None,
            romanization_text: None,
            secondary_voice: false,
            background_start_ms: None,
            background_end_ms: None,
            background_words: Vec::new(),
        }
    }

    #[test]
    fn bezier_endpoints() {
        for theme in LyricsTheme::all() {
            let m = theme_motion(theme);
            for curve in [m.scroll_curve, m.focus_curve] {
                assert!((curve.ease(0.0) - 0.0).abs() < 1e-4);
                assert!((curve.ease(1.0) - 1.0).abs() < 1e-4);
                let mut prev = 0.0f32;
                for i in 1..=20 {
                    let y = curve.ease(i as f32 / 20.0);
                    assert!(y >= prev - 1e-4, "non-monotonic for {:?}", theme);
                    prev = y;
                }
            }
        }
    }

    #[test]
    fn row_fills_sequential() {
        let f1 = row_fills(&[100.0, 50.0], 0.5);
        assert!((f1[0] - 75.0).abs() < 1e-3);
        assert!((f1[1] - 0.0).abs() < 1e-3);

        let f2 = row_fills(&[100.0, 50.0], 0.8);
        assert!((f2[0] - 100.0).abs() < 1e-3);
        assert!((f2[1] - 20.0).abs() < 1e-3);
    }

    #[test]
    fn compute_active_overlap() {
        let data = LyricsData {
            source: LyricsSource::BetterLyricsUnison,
            sync_kind: SyncKind::Line,
            lines: vec![dummy_line(0, 5000), dummy_line(3000, 7000)],
        };
        let active = compute_active(&data, 4000);
        assert_eq!(active.active, vec![0, 1]);
        assert_eq!(active.focus, Some(1));
    }

    #[test]
    fn word_bounce_envelope_continuous() {
        assert_eq!(word_bounce_envelope(999.0, 1000, 1400), 0.0);
        assert_eq!(word_bounce_envelope(1000.0, 1000, 1400), 0.0);
        let peak = word_bounce_envelope(1140.0, 1000, 1400);
        assert!((peak - 1.0).abs() < 1e-3);
        let at_end = word_bounce_envelope(1400.0, 1000, 1400);
        assert!((at_end - 0.82).abs() < 1e-3);
        let in_tail = word_bounce_envelope(1500.0, 1000, 1400);
        assert!(in_tail > 0.35 && in_tail < at_end);
        assert_eq!(word_bounce_envelope(1600.0, 1000, 1400), 0.0);
    }
}

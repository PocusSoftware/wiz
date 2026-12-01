use wiz_core::stats::{Os, Sample, Stats};

use super::*;

const TICK: Duration = Duration::from_millis(250);
const EVERY: Duration = Duration::from_secs(3);
const WARMUP: Duration = Duration::from_secs(1);
const DISK_EVERY: Duration = Duration::from_secs(60);
const BUSY: f32 = 90.;

fn size(bytes: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1024. && unit + 1 < units.len() {
        v /= 1024.;
        unit += 1;
    }
    if unit > 0 && v < 9.95 {
        format!("{v:.1} {}", units[unit])
    } else {
        format!("{v:.0} {}", units[unit])
    }
}

fn cpu(percent: f32) -> String {
    format!("{:.0}%", percent.clamp(0., 100.))
}

fn used((used, total): (u64, u64)) -> String {
    format!("{} / {}", size(used), size(total))
}

fn rate(bytes: u64) -> String {
    format!("{}/s", size(bytes))
}

fn uptime(d: Duration) -> String {
    let mins = d.as_secs() / 60;
    match mins {
        m if m >= 2 * 60 * 24 => format!("{} days", m / (60 * 24)),
        m if m >= 60 * 24 => "1 day".into(),
        m if m >= 60 => format!("{} h", m / 60),
        m => format!("{m} min"),
    }
}

const BAR_H: f32 = 20.;
const CHAR_W: f32 = 7.3;
const GAP: f32 = 16.;
const LABEL_GAP: f32 = 6.;
const PAD: f32 = 20.;
const BLANK: &str = "-";

/// One label and its value. The value keeps room for `chars` characters, so the bar doesn't
/// shift as numbers change.
struct Cell {
    label: &'static str,
    value: String,
    chars: usize,
    warn: bool,
}

impl Cell {
    fn new(label: &'static str, value: Option<String>, chars: usize, warn: bool) -> Self {
        Self {
            label,
            value: value.unwrap_or_else(|| BLANK.into()),
            chars,
            warn,
        }
    }

    fn width(&self) -> f32 {
        (self.label.len() + self.chars) as f32 * CHAR_W + LABEL_GAP
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Slot {
    Cpu,
    Memory,
    Disk,
    Network,
    Uptime,
}

const SLOTS: [Slot; 5] = [
    Slot::Cpu,
    Slot::Memory,
    Slot::Disk,
    Slot::Network,
    Slot::Uptime,
];

impl Slot {
    fn enabled(self, s: &wiz_core::config::Settings) -> bool {
        match self {
            Self::Cpu => s.stats_cpu(),
            Self::Memory => s.stats_memory(),
            Self::Disk => s.stats_disk(),
            Self::Network => s.stats_network(),
            Self::Uptime => s.stats_uptime(),
        }
    }

    fn cells(self, st: Option<&Stats>) -> Vec<Cell> {
        let used_of =
            |label, v: Option<(u64, u64)>| Cell::new(label, v.map(used), 17, v.is_some_and(high));
        match self {
            Self::Cpu => {
                let p = st.and_then(|s| s.cpu);
                vec![Cell::new(
                    "CPU",
                    p.map(cpu),
                    4,
                    p.is_some_and(|p| p >= BUSY),
                )]
            }
            Self::Memory => vec![used_of("RAM", st.and_then(|s| s.mem))],
            Self::Disk => vec![used_of("Disk", st.and_then(|s| s.disk))],
            Self::Network => {
                let net = st.and_then(|s| s.net);
                vec![
                    Cell::new("In", net.map(|(rx, _)| rate(rx)), 9, false),
                    Cell::new("Out", net.map(|(_, tx)| rate(tx)), 9, false),
                ]
            }
            Self::Uptime => {
                let up = st.and_then(|s| s.uptime).map(uptime);
                vec![Cell::new("Up", up, 7, false)]
            }
        }
    }

    fn width(self) -> f32 {
        let cells = self.cells(None);
        cells.iter().map(Cell::width).sum::<f32>() + GAP * (cells.len() - 1) as f32
    }
}

fn fitting(slots: &[Slot], width: f32) -> usize {
    (0..=slots.len())
        .rev()
        .find(|&n| {
            let text: f32 = slots[..n].iter().map(|s| s.width()).sum();
            n == 0 || text + GAP * (n - 1) as f32 + PAD <= width
        })
        .unwrap_or(0)
}

pub(super) struct ServerStats {
    conn: Weak<Connection>,
    at: Option<Instant>,
    sample: Option<Sample>,
    warm: bool,
    disk_at: Option<Instant>,
    os: Option<Os>,
    busy: bool,
    failed: bool,
    shown: Option<Stats>,
}

impl ServerStats {
    fn new(conn: Weak<Connection>) -> Self {
        Self {
            conn,
            at: None,
            sample: None,
            warm: false,
            disk_at: None,
            os: None,
            busy: false,
            failed: false,
            shown: None,
        }
    }

    fn due(&self, now: Instant) -> bool {
        let wait = match (&self.sample, self.warm) {
            (Some(_), false) => WARMUP,
            _ => EVERY,
        };
        !self.busy && self.at.is_none_or(|at| now.duration_since(at) >= wait)
    }

    fn stale(&self, now: Instant) -> bool {
        self.at.is_some_and(|at| now.duration_since(at) > EVERY * 3)
    }

    fn disk_due(&self, now: Instant) -> bool {
        self.disk_at
            .is_none_or(|at| now.duration_since(at) >= DISK_EVERY)
    }

    fn forget_readings(&mut self) {
        self.sample = None;
        self.warm = false;
        self.disk_at = None;
    }

    fn finish(&mut self, os: Option<Os>, sample: Option<Sample>, disk: bool, now: Instant) -> bool {
        let elapsed = self.at.map_or(Duration::ZERO, |at| now.duration_since(at));
        self.at = Some(now);
        self.busy = false;
        self.os = os;
        let before = self.shown;
        if os.is_none() {
            self.failed = true;
            self.forget_readings();
            self.shown = None;
            return before.is_some();
        }
        self.failed = false;
        let Some(sample) = sample else {
            return false;
        };
        let sample = Some(sample.keep_disk(self.sample.as_ref()));
        let shown = sample.as_ref().map(|s| {
            let new = s.stats(self.sample.as_ref(), elapsed);
            let old = self.shown.unwrap_or_default();
            Stats {
                cpu: new.cpu.or(old.cpu),
                net: new.net.or(old.net),
                ..new
            }
        });
        if sample.as_ref().is_some_and(|s| disk && s.has_disk()) {
            self.disk_at = Some(now);
        }
        self.warm = self.sample.is_some();
        self.sample = sample;
        self.shown = shown;
        shown != before
    }
}

fn same(w: &Weak<Connection>, c: &Arc<Connection>) -> bool {
    std::ptr::eq(w.as_ptr(), Arc::as_ptr(c))
}

fn high((used, total): (u64, u64)) -> bool {
    total > 0 && used as f32 / total as f32 * 100. >= BUSY
}

impl Workspace {
    fn tab_conns(&self) -> Vec<Arc<Connection>> {
        if self.page != Page::Tab {
            return Vec::new();
        }
        let Some(TabKind::Terminal(t)) = self.tabs.get(self.active).map(|t| &t.kind) else {
            return Vec::new();
        };
        let mut out: Vec<Arc<Connection>> = Vec::new();
        for c in t
            .panes
            .iter()
            .filter_map(PaneView::shell)
            .filter_map(|p| p.conn.as_ref())
        {
            if !out.iter().any(|o| Arc::ptr_eq(o, c)) {
                out.push(c.clone());
            }
        }
        out
    }

    pub(super) fn watch_stats(window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let polled = this.update_in(cx, |t, window, cx| {
                    if window.is_window_active() && crate::prefs::get().stats_shown() {
                        t.poll_stats(cx);
                    }
                });
                if polled.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn poll_stats(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.stats.retain(|s| s.conn.strong_count() > 0);
        let with_disk = crate::prefs::get().stats_disk();
        for conn in self.tab_conns() {
            let ix = match self.stats.iter().position(|s| same(&s.conn, &conn)) {
                Some(ix) => ix,
                None => {
                    self.stats.push(ServerStats::new(Arc::downgrade(&conn)));
                    self.stats.len() - 1
                }
            };
            let entry = &mut self.stats[ix];
            if entry.stale(now) {
                entry.forget_readings();
            }
            if !entry.due(now) {
                continue;
            }
            entry.busy = true;
            let disk = with_disk && entry.disk_due(now);
            let known = entry.os;
            let weak = entry.conn.clone();
            cx.spawn(async move |this, cx| {
                let (os, sample) = runtime::spawn(async move {
                    let os = match known {
                        Some(os) => Some(os),
                        None => wiz_core::stats::detect(&conn).await,
                    };
                    let sample = match os {
                        Some(os) => wiz_core::stats::sample(&conn, os, disk).await,
                        None => None,
                    };
                    (os, sample)
                })
                .await;
                this.update(cx, |t, cx| {
                    let Some(entry) = t
                        .stats
                        .iter_mut()
                        .find(|s| std::ptr::eq(s.conn.as_ptr(), weak.as_ptr()))
                    else {
                        return;
                    };
                    if entry.finish(os, sample, disk, Instant::now()) {
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    pub(super) fn content_width(&self) -> f32 {
        f32::from(self.content_bounds.get().0.size.width)
    }

    pub(super) fn pane_stats_bar(&self, conn: &Arc<Connection>, width: f32) -> Option<Div> {
        let prefs = crate::prefs::get();
        if !prefs.stats_shown() {
            return None;
        }
        let entry = self.stats.iter().find(|s| same(&s.conn, conn));
        let bar = div()
            .h(px(BAR_H))
            .flex_none()
            .overflow_hidden()
            .flex()
            .justify_end()
            .items_center()
            .gap(px(GAP))
            .px_2()
            .border_t_1()
            .border_color(c(palette().border_variant))
            .bg(bg_fill())
            .text_xs()
            .font_family(mono())
            .whitespace_nowrap()
            .text_color(c(palette().muted));
        if entry.is_some_and(|e| e.failed) {
            return Some(bar.child("No stats for this server"));
        }
        let st = entry.and_then(|e| e.shown);
        let slots: Vec<Slot> = SLOTS.into_iter().filter(|s| s.enabled(&prefs)).collect();
        let shown = &slots[..fitting(&slots, width)];
        Some(
            bar.children(
                shown
                    .iter()
                    .flat_map(|slot| slot.cells(st.as_ref()))
                    .map(|cell| {
                        div()
                            .flex_none()
                            .flex()
                            .gap(px(LABEL_GAP))
                            .child(cell.label)
                            .child(
                                div()
                                    .min_w(px(cell.chars as f32 * CHAR_W))
                                    .text_color(c(if cell.warn {
                                        palette().yellow
                                    } else {
                                        palette().text
                                    }))
                                    .child(cell.value),
                            )
                    }),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_uptime_read_short() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(1023 * 1024 + 1000), "1024 KB");
        assert_eq!(size(20 * 1024 * 1024), "20 MB");
        assert_eq!(size(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
        assert_eq!(size(9_990 * 1024 * 1024), "9.8 GB");
        assert_eq!(size(10_200 * 1024 * 1024), "10 GB");
        assert_eq!(cpu(5.), "5%");
        assert_eq!(cpu(100.), "100%");
        assert_eq!(rate(2048), "2.0 KB/s");
        assert_eq!(uptime(Duration::from_secs(59)), "0 min");
        assert_eq!(uptime(Duration::from_secs(7200)), "2 h");
        assert_eq!(uptime(Duration::from_secs(86400 + 5)), "1 day");
        assert_eq!(uptime(Duration::from_secs(3 * 86400 + 5)), "3 days");
        assert!(high((95, 100)) && !high((50, 100)) && !high((0, 0)));
    }

    #[test]
    fn second_reading_comes_soon_and_disk_rarely() {
        let t0 = Instant::now();
        let mut st = ServerStats::new(Weak::new());
        assert!(st.due(t0) && st.disk_due(t0) && !st.stale(t0));
        st.busy = true;
        assert!(!st.due(t0));
        assert!(!st.finish(Some(Os::Linux), None, true, t0));
        assert!(!st.failed && !st.busy && st.disk_at.is_none());
        assert!(!st.due(t0 + WARMUP) && st.due(t0 + EVERY));
        let first = wiz_core::stats::parse(
            Os::Linux,
            "@stat\ncpu 1 0 1 8 0\n@net\neth0: 0 0 0 0 0 0 0 0 0\n@disk\n/dev/sda 100 50 50 50% /\n",
        );
        assert!(st.finish(Some(Os::Linux), first, true, t0));
        assert!(!st.failed && !st.warm && st.disk_at == Some(t0));
        assert!(!st.due(t0) && st.due(t0 + WARMUP));
        let second = wiz_core::stats::parse(
            Os::Linux,
            "@stat\ncpu 2 0 2 16 0\n@net\neth0: 0 0 0 0 0 0 0 0 0\n",
        );
        let t1 = t0 + WARMUP;
        st.finish(Some(Os::Linux), second, false, t1);
        assert!(st.warm);
        assert_eq!(st.shown.and_then(|s| s.cpu), Some(20.));
        assert_eq!(st.shown.and_then(|s| s.net), Some((0, 0)));
        assert_eq!(st.shown.and_then(|s| s.disk), Some((50 * 1024, 100 * 1024)));
        assert!(!st.due(t1 + WARMUP) && st.due(t1 + EVERY));
        assert!(!st.disk_due(t0 + EVERY) && st.disk_due(t0 + DISK_EVERY));
        assert!(!st.stale(t1 + EVERY) && st.stale(t1 + EVERY * 4));
        st.forget_readings();
        assert!(st.sample.is_none() && st.disk_due(t1) && st.os == Some(Os::Linux));
        let after = wiz_core::stats::parse(Os::Linux, "@stat\ncpu 9 0 9 90 0\n");
        st.finish(Some(Os::Linux), after, false, t1 + EVERY * 4);
        assert_eq!(st.shown.and_then(|s| s.cpu), Some(20.));
        assert!(!st.finish(Some(Os::Linux), None, false, t1 + EVERY * 5));
        assert_eq!(st.shown.and_then(|s| s.cpu), Some(20.));
        assert!(st.finish(None, None, false, t1 + EVERY * 6));
        assert!(st.failed && st.shown.is_none());
    }

    #[test]
    fn values_fit_their_room() {
        let big = 1023 * 1024 * 1024 * 1024 * 1024;
        let full = Stats {
            cpu: Some(100.),
            mem: Some((big, big)),
            disk: Some((big, big)),
            net: Some((big, big)),
            uptime: Some(Duration::from_secs(86400 * 99)),
        };
        let low = Stats {
            cpu: Some(1.),
            mem: Some((0, 1)),
            disk: Some((0, 0)),
            net: Some((0, 0)),
            uptime: Some(Duration::from_secs(1)),
        };
        for slot in SLOTS {
            for st in [None, Some(&full), Some(&low), Some(&Stats::default())] {
                for cell in slot.cells(st) {
                    assert!(cell.value.chars().count() <= cell.chars, "{}", cell.value);
                }
            }
        }
        let warn = |st| Slot::Cpu.cells(Some(st))[0].warn;
        assert!(warn(&full) && !warn(&low));
    }

    #[test]
    fn narrow_panes_drop_uptime_then_network() {
        let all = SLOTS.to_vec();
        let need = |n: usize| -> f32 {
            all[..n].iter().map(|s| s.width()).sum::<f32>() + GAP * (n - 1) as f32 + PAD
        };
        assert_eq!(fitting(&all, 5000.), 5);
        assert_eq!(fitting(&all, need(5)), 5);
        assert_eq!(fitting(&all, need(5) - 1.), 4);
        assert_eq!(fitting(&all, need(4) - 1.), 3);
        assert_eq!(fitting(&all, need(1) - 1.), 0);
        assert_eq!(fitting(&all, 0.), 0);
        let some = [Slot::Cpu, Slot::Uptime];
        assert_eq!(fitting(&some, need(1) + GAP + Slot::Uptime.width()), 2);
    }
}

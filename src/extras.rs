// Small pure pieces of the Player that carry rules worth testing on their own: the sleep timer, the A-B loop, the speed that is
// remembered per folder, chapters and the subtitle delay. No mpv and no window here: the app feeds them times and applies the answer.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// ───────────────────────── sleep timer ─────────────────────────

/// minutes in the order the button steps through them; 0 is "off"
pub const SLEEP_STEPS: &[u32] = &[0, 15, 30, 45, 60, 90];

/// "stop playback after N minutes". The minutes chosen last are remembered for the rest of the run, so after it has fired
/// one press starts the same time again.
#[derive(Debug, Clone, Default)]
pub struct Sleep {
    deadline: Option<Instant>,
    minutes: u32,
    last: u32,
    fired: bool,
}

impl Sleep {
    pub fn active(&self) -> bool {
        self.deadline.is_some()
    }

    /// one press of the button: off -> 15 -> 30 -> 45 -> 60 -> 90 -> off; right after the timer fired, the first press starts the same time again
    pub fn press(&mut self, now: Instant) -> u32 {
        let next = if self.minutes == 0 {
            if self.fired && self.last > 0 {
                self.last
            } else {
                SLEEP_STEPS[1]
            }
        } else {
            let i = SLEEP_STEPS.iter().position(|m| *m == self.minutes).unwrap_or(0);
            SLEEP_STEPS[(i + 1) % SLEEP_STEPS.len()]
        };
        self.fired = false;
        self.minutes = next;
        self.deadline = (next > 0).then(|| now + Duration::from_secs(next as u64 * 60));
        if next > 0 {
            self.last = next;
        }
        next
    }

    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        self.deadline.map(|d| d.saturating_duration_since(now))
    }

    /// true exactly once, when the time is up; the timer is then off
    pub fn fire(&mut self, now: Instant) -> bool {
        match self.deadline {
            Some(d) if now >= d => {
                self.deadline = None;
                self.minutes = 0;
                self.fired = true;
                true
            }
            _ => false,
        }
    }
}

/// whole minutes left, rounded up (so the last minute reads "1", never "0" while it still runs)
pub fn minutes_left(d: Duration) -> u64 {
    d.as_secs().div_ceil(60)
}

// ───────────────────────── A-B loop ─────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum AbLoop {
    #[default]
    Off,
    /// the start is set, the end not yet
    A(f64),
    Both(f64, f64),
}

impl AbLoop {
    /// one press at the playback position `pos`: A, then B, then off. A B that is not after A is refused (None) and nothing changes.
    pub fn press(self, pos: f64) -> Option<AbLoop> {
        match self {
            AbLoop::Off => Some(AbLoop::A(pos.max(0.0))),
            AbLoop::A(a) if pos > a + 0.2 => Some(AbLoop::Both(a, pos)),
            AbLoop::A(_) => None,
            AbLoop::Both(..) => Some(AbLoop::Off),
        }
    }

    /// what mpv is told: the values of `ab-loop-a` and `ab-loop-b` ("no" clears one)
    pub fn mpv_values(self) -> (String, String) {
        let t = |x: f64| format!("{x:.3}");
        match self {
            AbLoop::Off => ("no".into(), "no".into()),
            AbLoop::A(a) => (t(a), "no".into()),
            AbLoop::Both(a, b) => (t(a), t(b)),
        }
    }
}

// ───────────────────────── speed per folder ─────────────────────────

pub const SPEED_MIN: f64 = 0.25;
pub const SPEED_MAX: f64 = 4.0;
const SPEED_KEEP: usize = 200;

/// the speed of a folder, remembered between runs: lines "speed<TAB>folder", the most recently changed last.
/// A speed of exactly 1 is the normal one and is not stored.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Speeds {
    rows: Vec<(PathBuf, f64)>,
}

impl Speeds {
    pub fn parse(text: &str) -> Speeds {
        let mut s = Speeds::default();
        for line in text.lines() {
            let Some((v, dir)) = line.split_once('\t') else { continue };
            let Ok(v) = v.trim().parse::<f64>() else { continue };
            if dir.is_empty() || !v.is_finite() || !(SPEED_MIN..=SPEED_MAX).contains(&v) {
                continue;
            }
            s.set(Path::new(dir), v);
        }
        s
    }

    pub fn render(&self) -> String {
        self.rows.iter().map(|(d, v)| format!("{v}\t{}\n", d.to_string_lossy())).collect()
    }

    pub fn get(&self, dir: &Path) -> Option<f64> {
        self.rows.iter().find(|(d, _)| d == dir).map(|r| r.1)
    }

    pub fn set(&mut self, dir: &Path, v: f64) {
        self.rows.retain(|(d, _)| d != dir);
        if v.is_finite() && (v - 1.0).abs() > 0.001 {
            self.rows.push((dir.to_path_buf(), v.clamp(SPEED_MIN, SPEED_MAX)));
        }
        if self.rows.len() > SPEED_KEEP {
            let extra = self.rows.len() - SPEED_KEEP;
            self.rows.drain(..extra);
        }
    }

    pub fn load(path: &Path) -> Speeds {
        std::fs::read_to_string(path).map(|t| Speeds::parse(&t)).unwrap_or_default()
    }

    /// an error is returned as a sentence the caller can show
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        neri_px::paths::write_atomic(path, &self.render()).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// the folder a file belongs to for the speed memory (a link has none)
pub fn speed_dir(file: &Path) -> Option<PathBuf> {
    if file.to_string_lossy().contains("://") {
        return None;
    }
    file.parent().map(|d| d.to_path_buf())
}

// ───────────────────────── chapters ─────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub t: f64,
    pub title: String,
}

/// the chapter that plays at `pos`: the last one that has begun
pub fn chapter_at(list: &[Chapter], pos: f64) -> Option<usize> {
    list.iter().rposition(|c| c.t <= pos + 0.05)
}

/// where "next chapter" goes (None at the last one)
pub fn next_chapter(list: &[Chapter], pos: f64) -> Option<f64> {
    list.iter().map(|c| c.t).find(|t| *t > pos + 0.05)
}

/// where "previous chapter" goes: the start of this one when more than 3 seconds into it, else the one before (None at the very start)
pub fn prev_chapter(list: &[Chapter], pos: f64) -> Option<f64> {
    let i = chapter_at(list, pos)?;
    if pos - list[i].t > 3.0 || i == 0 {
        // the first chapter's own start is the start of the file
        return if pos > 0.05 { Some(list[i].t) } else { None };
    }
    Some(list[i - 1].t)
}

// ───────────────────────── subtitle delay ─────────────────────────

/// the delay after a step, kept on tenths of a second (no 0.30000000000000004)
pub fn step_delay(cur: f64, d: f64) -> f64 {
    (((cur + d) * 10.0).round() / 10.0).clamp(-600.0, 600.0)
}

/// "+0.3", "-1.2", "0.0": a sign only when there is a delay
pub fn delay_text(d: f64) -> String {
    let d = (d * 10.0).round() / 10.0;
    if d > 0.0 {
        format!("+{d:.1}")
    } else {
        format!("{:.1}", if d == 0.0 { 0.0 } else { d })
    }
}

// ───────────────────────── equalizer presets ─────────────────────────

/// a plain list of sound presets, done with ffmpeg audio filters inside mpv
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Eq {
    #[default]
    Flat,
    Bass,
    Treble,
    Voice,
}

impl Eq {
    pub const ALL: [Eq; 4] = [Eq::Flat, Eq::Bass, Eq::Treble, Eq::Voice];

    /// the value of mpv's `af` property ("" removes every filter)
    pub fn mpv_af(self) -> &'static str {
        match self {
            Eq::Flat => "",
            Eq::Bass => "lavfi=[bass=g=6:f=110]",
            Eq::Treble => "lavfi=[treble=g=5:f=4000]",
            Eq::Voice => "lavfi=[highpass=f=120,lowpass=f=7500,equalizer=f=2800:t=h:w=1800:g=4]",
        }
    }

    /// the Russian label (the key of the translation tables)
    pub fn label(self) -> &'static str {
        match self {
            Eq::Flat => "ровный звук",
            Eq::Bass => "басы",
            Eq::Treble => "высокие",
            Eq::Voice => "голос",
        }
    }
}

// ───────────────────────── small preferences ─────────────────────────

/// what the person set that stays between runs: lines `key=value` in `~/.local/state/neri/play/prefs`
#[derive(Debug, Clone, PartialEq)]
pub struct Prefs {
    /// no gap between tracks (mpv `gapless-audio=yes`, which also joins tracks of different formats)
    pub gapless: bool,
    /// the music library folders (local ones)
    pub library: Vec<PathBuf>,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs { gapless: true, library: vec![] }
    }
}

impl Prefs {
    pub fn parse(text: &str) -> Prefs {
        let mut p = Prefs::default();
        for l in text.lines() {
            if let Some((k, v)) = l.split_once('=') {
                match k.trim() {
                    "gapless" => p.gapless = !matches!(v.trim(), "no" | "false" | "0"),
                    "library" if v.trim().starts_with('/') && !p.library.iter().any(|d| d.as_os_str() == v.trim()) => p.library.push(PathBuf::from(v.trim())),
                    _ => {}
                }
            }
        }
        p
    }

    pub fn render(&self) -> String {
        let mut s = format!("gapless={}\n", if self.gapless { "yes" } else { "no" });
        for d in &self.library {
            s.push_str(&format!("library={}\n", d.to_string_lossy()));
        }
        s
    }

    /// the value of mpv's `gapless-audio` option
    pub fn mpv_gapless(&self) -> &'static str {
        if self.gapless {
            "yes"
        } else {
            "no"
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_equalizer_list_is_flat_first_and_each_preset_has_its_own_filter() {
        use super::Eq;
        assert_eq!(Eq::ALL[0], Eq::Flat);
        assert_eq!(Eq::Flat.mpv_af(), "", "flat removes the filters");
        let mut seen = std::collections::HashSet::new();
        for e in Eq::ALL {
            assert!(seen.insert(e.mpv_af()), "{e:?} is its own sound");
            let af = e.mpv_af();
            assert!(af.is_empty() || (af.starts_with("lavfi=[") && af.ends_with(']')), "{af}");
            assert!(!e.label().is_empty());
        }
    }

    #[test]
    fn the_preferences_file_round_trips_and_a_bad_one_means_the_defaults() {
        use super::Prefs;
        assert!(Prefs::default().gapless);
        for p in [Prefs { gapless: true, library: vec![] }, Prefs { gapless: false, library: vec!["/m/My Music".into(), "/mnt/disk/music".into()] }] {
            assert_eq!(Prefs::parse(&p.render()), p);
        }
        let dup = Prefs::parse("library=/a\nlibrary=/a\nlibrary=relative\nlibrary=\nlibrary=/b\n");
        assert_eq!(dup.library, [std::path::PathBuf::from("/a"), std::path::PathBuf::from("/b")], "twice is once, and only absolute folders count");
        assert_eq!(Prefs::parse(""), Prefs::default());
        assert_eq!(Prefs::parse("junk\n=\ngapless\n"), Prefs::default());
        assert!(!Prefs::parse("gapless = no").gapless);
        assert_eq!(Prefs { gapless: false, ..Default::default() }.mpv_gapless(), "no");
        assert_eq!(Prefs::default().mpv_gapless(), "yes");
    }
}

#[cfg(test)]
mod tests_more {
    use super::*;

    fn at(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn the_sleep_button_steps_through_the_times_and_ends_off() {
        let t0 = Instant::now();
        let mut s = Sleep::default();
        assert!(!s.active() && s.remaining(t0).is_none());
        let got: Vec<u32> = (0..7).map(|_| s.press(t0)).collect();
        assert_eq!(got, [15, 30, 45, 60, 90, 0, 15], "the cycle ends in off");
        assert!(s.active());
        assert_eq!(s.remaining(t0), Some(at(15 * 60)));
    }

    #[test]
    fn the_time_chosen_last_is_remembered_after_the_timer_fired() {
        let t0 = Instant::now();
        let mut s = Sleep::default();
        s.press(t0); // 15
        s.press(t0); // 30
        s.press(t0); // 45
        assert!(!s.fire(t0 + at(44 * 60)), "not yet");
        assert!(s.fire(t0 + at(45 * 60)), "it fires when the time is up");
        assert!(!s.fire(t0 + at(46 * 60)), "and only once");
        assert!(!s.active());
        assert_eq!(s.press(t0 + at(50 * 60)), 45, "one press starts the remembered time again");
    }

    #[test]
    fn turned_off_by_hand_the_next_press_starts_the_cycle_again() {
        let t0 = Instant::now();
        let mut s = Sleep::default();
        for _ in 0..6 {
            s.press(t0); // 15 30 45 60 90 off
        }
        assert!(!s.active());
        assert_eq!(s.press(t0), 15);
    }

    #[test]
    fn minutes_left_round_up() {
        assert_eq!(minutes_left(at(0)), 0);
        assert_eq!(minutes_left(at(1)), 1);
        assert_eq!(minutes_left(at(60)), 1);
        assert_eq!(minutes_left(at(61)), 2);
        assert_eq!(minutes_left(at(90 * 60)), 90);
    }

    #[test]
    fn the_ab_loop_goes_a_then_b_then_off_and_refuses_a_b_before_a() {
        let l = AbLoop::Off;
        let l = l.press(10.0).unwrap();
        assert_eq!(l, AbLoop::A(10.0));
        assert_eq!(l.press(10.1), None, "B must be later than A");
        assert_eq!(l.press(4.0), None);
        let l = l.press(25.5).unwrap();
        assert_eq!(l, AbLoop::Both(10.0, 25.5));
        assert_eq!(l.press(30.0), Some(AbLoop::Off));
        assert_eq!(AbLoop::Off.press(-3.0), Some(AbLoop::A(0.0)), "a negative position is the start");
    }

    #[test]
    fn mpv_is_told_both_ends_and_a_cleared_end_is_no() {
        assert_eq!(AbLoop::Off.mpv_values(), ("no".into(), "no".into()));
        assert_eq!(AbLoop::A(1.5).mpv_values(), ("1.500".into(), "no".into()));
        assert_eq!(AbLoop::Both(1.5, 9.0).mpv_values(), ("1.500".into(), "9.000".into()));
    }

    #[test]
    fn speeds_are_per_folder_and_normal_speed_is_not_stored() {
        let mut s = Speeds::default();
        s.set(Path::new("/v/lectures"), 1.5);
        s.set(Path::new("/v/films"), 1.0);
        assert_eq!(s.get(Path::new("/v/lectures")), Some(1.5));
        assert_eq!(s.get(Path::new("/v/films")), None);
        s.set(Path::new("/v/lectures"), 1.0);
        assert_eq!(s.get(Path::new("/v/lectures")), None, "back to normal forgets the folder");
        assert_eq!(s.render(), "");
    }

    #[test]
    fn the_speed_file_round_trips_and_survives_bad_lines() {
        let mut s = Speeds::default();
        s.set(Path::new("/a b/c"), 2.0);
        s.set(Path::new("/x"), 0.75);
        let again = Speeds::parse(&s.render());
        assert_eq!(again, s);
        let junk = "garbage\n\t/nodir\nnan\t/n\n9\t/too-fast\n0\t/zero\n1.25\t\n1.25\t/ok\nabc\t/d\n";
        let p = Speeds::parse(junk);
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.get(Path::new("/ok")), Some(1.25));
    }

    #[test]
    fn the_speed_memory_is_bounded_and_forgets_the_oldest() {
        let mut s = Speeds::default();
        for i in 0..SPEED_KEEP + 30 {
            s.set(Path::new(&format!("/d/{i}")), 1.5);
        }
        assert_eq!(s.rows.len(), SPEED_KEEP);
        assert_eq!(s.get(Path::new("/d/0")), None);
        assert_eq!(s.get(Path::new(&format!("/d/{}", SPEED_KEEP + 29))), Some(1.5));
        // touching a folder makes it the newest
        s.set(Path::new("/d/40"), 2.0);
        assert_eq!(s.rows.last().unwrap().0, Path::new("/d/40"));
    }

    #[test]
    fn the_speed_file_is_saved_and_read_back_and_a_bad_place_gives_a_sentence() {
        let d = std::env::temp_dir().join(format!("neri-play-speeds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let f = d.join("sub").join("speeds.tsv");
        let mut s = Speeds::default();
        s.set(Path::new("/m"), 1.75);
        s.save(&f).expect("saves, making the folder");
        assert_eq!(Speeds::load(&f).get(Path::new("/m")), Some(1.75));
        assert_eq!(Speeds::load(&d.join("nothing")), Speeds::default(), "a missing file is an empty memory");
        // a file where a folder should be
        let err = s.save(&f.join("inside")).unwrap_err();
        assert!(err.contains("speeds.tsv"), "{err}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_link_has_no_folder_for_the_speed() {
        assert_eq!(speed_dir(Path::new("/v/a/b.mkv")), Some(PathBuf::from("/v/a")));
        assert_eq!(speed_dir(Path::new("https://x.org/a.mp4")), None);
    }

    fn ch() -> Vec<Chapter> {
        [(0.0, "Intro"), (60.0, ""), (180.0, "End")].iter().map(|(t, s)| Chapter { t: *t, title: s.to_string() }).collect()
    }

    #[test]
    fn the_current_chapter_is_the_last_one_that_has_begun() {
        let l = ch();
        assert_eq!(chapter_at(&l, 0.0), Some(0));
        assert_eq!(chapter_at(&l, 59.99), Some(1), "a hair before the start counts as inside");
        assert_eq!(chapter_at(&l, 100.0), Some(1));
        assert_eq!(chapter_at(&l, 9999.0), Some(2));
        assert_eq!(chapter_at(&[], 5.0), None);
        // chapters that begin after 0: before the first there is none
        let late = vec![Chapter { t: 30.0, title: "x".into() }];
        assert_eq!(chapter_at(&late, 5.0), None);
    }

    #[test]
    fn next_and_previous_chapter_go_where_a_viewer_expects() {
        let l = ch();
        assert_eq!(next_chapter(&l, 10.0), Some(60.0));
        assert_eq!(next_chapter(&l, 60.0), Some(180.0), "at a start, next is the following one");
        assert_eq!(next_chapter(&l, 200.0), None, "nothing after the last");
        assert_eq!(prev_chapter(&l, 100.0), Some(60.0), "far into a chapter: its own start");
        assert_eq!(prev_chapter(&l, 61.0), Some(0.0), "just after a start: the one before");
        assert_eq!(prev_chapter(&l, 10.0), Some(0.0));
        assert_eq!(prev_chapter(&l, 1.0), Some(0.0), "first chapter, a moment in: back to the start");
        assert_eq!(prev_chapter(&l, 0.0), None, "already at the start");
        assert_eq!(next_chapter(&[], 1.0), None);
        assert_eq!(prev_chapter(&[], 1.0), None);
    }

    #[test]
    fn the_subtitle_delay_moves_by_tenths_without_drift() {
        let mut d = 0.0;
        for _ in 0..3 {
            d = step_delay(d, 0.1);
        }
        assert_eq!(d, 0.3, "three steps of 0.1 are 0.3 exactly");
        assert_eq!(step_delay(0.3, -0.5), -0.2);
        assert_eq!(step_delay(599.95, 5.0), 600.0, "bounded");
        assert_eq!(delay_text(0.3), "+0.3");
        assert_eq!(delay_text(-1.2), "-1.2");
        assert_eq!(delay_text(0.0), "0.0");
        assert_eq!(delay_text(-0.04), "0.0", "a tiny negative is not shown as -0.0");
    }
}

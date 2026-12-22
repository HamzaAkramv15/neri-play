// MPRIS: the Player shows up on the session bus as `org.mpris.MediaPlayer2.neri-play`, so the shell's media widget, `playerctl`, headphone keys
// and any other controller can see what plays and pause, skip and seek it. Local D-Bus only: nothing here touches the network.
// The bus thread reads a snapshot the app keeps current and sends commands to the app through a channel; the app does everything with mpv.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use zbus::interface;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

pub const PATH: &str = "/org/mpris/MediaPlayer2";
const NAME: &str = "org.mpris.MediaPlayer2.neri-play";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const TRACK: &str = "/org/neri/play/track";

/// what a controller may ask for
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Prev,
    /// seconds, forward or back
    SeekRel(f64),
    /// seconds from the start
    SeekAbs(f64),
    /// 0.0 .. 1.3
    Volume(f64),
    Quit,
}

/// what the app tells the bus
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snap {
    pub has_file: bool,
    pub paused: bool,
    pub title: String,
    pub artist: String,
    pub url: String,
    pub length_s: f64,
    pub volume: f64,
    pub can_next: bool,
    pub can_prev: bool,
}

impl Snap {
    pub fn status(&self) -> &'static str {
        match (self.has_file, self.paused) {
            (false, _) => "Stopped",
            (true, true) => "Paused",
            (true, false) => "Playing",
        }
    }

    /// the MPRIS metadata map (a{sv}); an empty one when nothing is loaded
    pub fn metadata(&self) -> HashMap<String, OwnedValue> {
        let mut m: HashMap<String, OwnedValue> = HashMap::new();
        let mut put = |k: &str, v: Value<'_>| {
            if let Ok(o) = v.try_to_owned() {
                m.insert(k.to_string(), o);
            }
        };
        if !self.has_file {
            return m;
        }
        put("mpris:trackid", Value::ObjectPath(ObjectPath::from_static_str_unchecked(TRACK)));
        if self.length_s > 0.0 {
            put("mpris:length", Value::I64((self.length_s * 1e6) as i64));
        }
        if !self.title.is_empty() {
            put("xesam:title", Value::from(self.title.clone()));
        }
        if !self.artist.is_empty() {
            put("xesam:artist", Value::from(vec![self.artist.clone()]));
        }
        if !self.url.is_empty() {
            put("xesam:url", Value::from(self.url.clone()));
        }
        m
    }
}

/// `file:///…` for a path (what `xesam:url` expects); anything that already has a scheme stays as it is
pub fn url_of(path: &str) -> String {
    if path.contains("://") {
        return path.to_string();
    }
    let mut out = String::from("file://");
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(Clone)]
struct Shared {
    snap: Arc<Mutex<Snap>>,
    pos_us: Arc<AtomicI64>,
    tx: calloop::channel::Sender<Cmd>,
}

impl Shared {
    fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
    fn snap(&self) -> Snap {
        self.snap.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

struct Root(Shared);

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {}
    fn quit(&self) {
        self.0.send(Cmd::Quit);
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> String {
        "Neri Play".into()
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> String {
        "neri-play".into()
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["file".into(), "http".into(), "https".into()]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        vec![]
    }
}

struct Player(Shared);

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        self.0.send(Cmd::Next);
    }
    fn previous(&self) {
        self.0.send(Cmd::Prev);
    }
    fn pause(&self) {
        self.0.send(Cmd::Pause);
    }
    fn play_pause(&self) {
        self.0.send(Cmd::PlayPause);
    }
    fn stop(&self) {
        self.0.send(Cmd::Stop);
    }
    fn play(&self) {
        self.0.send(Cmd::Play);
    }
    /// microseconds, forward or back
    fn seek(&self, offset: i64) {
        self.0.send(Cmd::SeekRel(offset as f64 / 1e6));
    }
    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        // a controller that holds an older track id must not seek the new track
        if track_id.as_str() == TRACK && position >= 0 {
            self.0.send(Cmd::SeekAbs(position as f64 / 1e6));
        }
    }
    fn open_uri(&self, _uri: String) {}
    #[zbus(property)]
    fn playback_status(&self) -> String {
        self.0.snap().status().into()
    }
    #[zbus(property)]
    fn loop_status(&self) -> String {
        "None".into()
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        self.0.snap().metadata()
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.0.snap().volume
    }
    #[zbus(property)]
    fn set_volume(&self, v: f64) {
        self.0.send(Cmd::Volume(v.clamp(0.0, 1.3)));
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        self.0.pos_us.load(Ordering::Relaxed)
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.0.snap().can_next
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.0.snap().can_prev
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.0.snap().has_file
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.0.snap().has_file
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.0.snap().has_file
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

pub struct Server {
    conn: zbus::blocking::Connection,
    shared: Shared,
    last: Snap,
}

impl Server {
    /// start serving; None (and a line on stderr) when there is no session bus or the name is taken: the Player then works as before
    pub fn start(tx: calloop::channel::Sender<Cmd>) -> Option<Server> {
        Self::start_named(tx, NAME)
    }

    fn start_named(tx: calloop::channel::Sender<Cmd>, name: &str) -> Option<Server> {
        let shared = Shared { snap: Arc::new(Mutex::new(Snap::default())), pos_us: Arc::new(AtomicI64::new(0)), tx };
        let conn = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.serve_at(PATH, Root(shared.clone())))
            .and_then(|b| b.serve_at(PATH, Player(shared.clone())))
            .and_then(|b| b.name(name.to_string()))
            .and_then(|b| b.build());
        match conn {
            Ok(conn) => Some(Server { conn, shared, last: Snap::default() }),
            Err(e) => {
                eprintln!("neri-play: no MPRIS ({e}): other programs cannot control the player");
                None
            }
        }
    }

    /// the app calls this after every pass of its loop: the position is stored as it is, a change of anything else is announced
    pub fn publish(&mut self, s: Snap, pos_s: f64) {
        self.shared.pos_us.store((pos_s.max(0.0) * 1e6) as i64, Ordering::Relaxed);
        if s == self.last {
            return;
        }
        let mut changed: HashMap<&str, Value<'_>> = HashMap::new();
        let md = s.metadata();
        if s.status() != self.last.status() {
            changed.insert("PlaybackStatus", Value::from(s.status()));
        }
        if md != self.last.metadata() {
            let dict: HashMap<String, Value<'_>> = md.iter().map(|(k, v)| (k.clone(), Value::from(v.try_clone().unwrap_or_else(|_| Value::from(false).try_to_owned().unwrap())))).collect();
            changed.insert("Metadata", Value::from(dict));
        }
        if (s.volume - self.last.volume).abs() > 1e-6 {
            changed.insert("Volume", Value::from(s.volume));
        }
        if s.can_next != self.last.can_next {
            changed.insert("CanGoNext", Value::from(s.can_next));
        }
        if s.can_prev != self.last.can_prev {
            changed.insert("CanGoPrevious", Value::from(s.can_prev));
        }
        if s.has_file != self.last.has_file {
            for k in ["CanPlay", "CanPause", "CanSeek"] {
                changed.insert(k, Value::from(s.has_file));
            }
        }
        if let Ok(mut g) = self.shared.snap.lock() {
            *g = s.clone();
        }
        if !changed.is_empty() {
            let invalid: Vec<&str> = vec![];
            let _ = self.conn.emit_signal(None::<&str>, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", &(PLAYER, changed, invalid));
        }
        self.last = s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_follows_the_file_and_the_pause() {
        let mut s = Snap::default();
        assert_eq!(s.status(), "Stopped");
        s.has_file = true;
        assert_eq!(s.status(), "Playing");
        s.paused = true;
        assert_eq!(s.status(), "Paused");
    }

    #[test]
    fn metadata_has_what_controllers_read_and_nothing_empty() {
        assert!(Snap::default().metadata().is_empty(), "nothing loaded: no metadata");
        let s = Snap { has_file: true, title: "Song".into(), artist: "Band".into(), url: url_of("/music/a b.flac"), length_s: 2.5, ..Default::default() };
        let m = s.metadata();
        for k in ["mpris:trackid", "mpris:length", "xesam:title", "xesam:artist", "xesam:url"] {
            assert!(m.contains_key(k), "{k}");
        }
        assert_eq!(i64::try_from(m["mpris:length"].try_clone().unwrap()).unwrap(), 2_500_000, "length is in microseconds");
        let bare = Snap { has_file: true, ..Default::default() };
        let m = bare.metadata();
        assert!(m.contains_key("mpris:trackid") && !m.contains_key("xesam:title") && !m.contains_key("mpris:length"));
    }

    #[test]
    fn a_path_becomes_a_file_url() {
        assert_eq!(url_of("/music/a b.flac"), "file:///music/a%20b.flac");
        assert_eq!(url_of("/home/x/Музыка.mp3"), "file:///home/x/%D0%9C%D1%83%D0%B7%D1%8B%D0%BA%D0%B0.mp3"); // i18n-ok
        assert_eq!(url_of("https://example.org/a.mp3"), "https://example.org/a.mp3");
    }

    /// the whole thing on a private session bus: a client reads the state, presses buttons and the app side receives them
    #[test]
    fn a_controller_sees_the_player_and_its_requests_arrive() {
        use std::io::BufRead;
        let Ok(mut daemon) = std::process::Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1"]).stdout(std::process::Stdio::piped()).spawn() else {
            eprintln!("no dbus-daemon: the bus test is skipped");
            return;
        };
        let mut addr = String::new();
        std::io::BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut addr).unwrap();
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", addr.trim());
        let (tx, rx) = calloop::channel::channel::<Cmd>();
        // a calloop channel is read by a loop; here a plain thread drains it through a std channel
        let (seen_tx, seen) = std::sync::mpsc::channel();
        let mut lp: calloop::EventLoop<'static, ()> = calloop::EventLoop::try_new().unwrap();
        lp.handle().insert_source(rx, move |e, _, _| if let calloop::channel::Event::Msg(c) = e { let _ = seen_tx.send(c); }).unwrap();
        let mut server = Server::start_named(tx, "org.mpris.MediaPlayer2.neri-play-test").expect("the server starts on the private bus");
        server.publish(Snap { has_file: true, title: "Song".into(), artist: "Band".into(), url: url_of("/m/a.flac"), length_s: 10.0, volume: 0.5, can_next: true, ..Default::default() }, 3.0);
        let c = zbus::blocking::Connection::session().unwrap();
        let prop = |iface: &str, name: &str| -> zbus::zvariant::OwnedValue {
            let r = c.call_method(Some("org.mpris.MediaPlayer2.neri-play-test"), PATH, Some("org.freedesktop.DBus.Properties"), "Get", &(iface, name)).unwrap();
            let v: zbus::zvariant::OwnedValue = r.body().deserialize().unwrap();
            v
        };
        assert_eq!(String::try_from(prop(PLAYER, "PlaybackStatus")).unwrap(), "Playing");
        assert_eq!(i64::try_from(prop(PLAYER, "Position")).unwrap(), 3_000_000);
        assert_eq!(String::try_from(prop("org.mpris.MediaPlayer2", "Identity")).unwrap(), "Neri Play");
        let md: HashMap<String, OwnedValue> = prop(PLAYER, "Metadata").try_into().unwrap();
        assert_eq!(String::try_from(md["xesam:title"].try_clone().unwrap()).unwrap(), "Song");
        for (m, want) in [("Next", Cmd::Next), ("PlayPause", Cmd::PlayPause), ("Pause", Cmd::Pause)] {
            c.call_method(Some("org.mpris.MediaPlayer2.neri-play-test"), PATH, Some(PLAYER), m, &()).unwrap();
            lp.dispatch(Some(std::time::Duration::from_millis(500)), &mut ()).unwrap();
            assert_eq!(seen.recv_timeout(std::time::Duration::from_secs(2)).unwrap(), want, "{m}");
        }
        c.call_method(Some("org.mpris.MediaPlayer2.neri-play-test"), PATH, Some(PLAYER), "Seek", &(2_000_000i64,)).unwrap();
        lp.dispatch(Some(std::time::Duration::from_millis(500)), &mut ()).unwrap();
        assert_eq!(seen.recv_timeout(std::time::Duration::from_secs(2)).unwrap(), Cmd::SeekRel(2.0));
        // a pause is announced: the status the next reader sees follows
        server.publish(Snap { has_file: true, paused: true, ..Default::default() }, 3.0);
        assert_eq!(String::try_from(prop(PLAYER, "PlaybackStatus")).unwrap(), "Paused");
        let _ = daemon.kill();
    }
}

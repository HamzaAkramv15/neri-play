// The music library: folders the person chose are scanned (local files only), tags are read (ID3v2 in mp3, Vorbis comments in FLAC;
// anything else, and any file whose tags are missing, falls back to the folder layout Artist/Album/Track), and the tracks are
// grouped into albums and artists. No mpv and no window here.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const AUDIO: &[&str] = &["mp3", "flac", "ogg", "oga", "opus", "m4a", "m4b", "aac", "wav", "wma", "alac", "ape", "wv", "mka", "aiff", "aif", "dsf", "dff", "tta", "mpc", "spx"];
const MAX_TRACKS: usize = 60_000;
const MAX_DEPTH: usize = 10;

pub fn is_audio(p: &Path) -> bool {
    p.extension().is_some_and(|e| AUDIO.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub track: u32,
    pub disc: u32,
}

// ───────────────────────── tag readers ─────────────────────────

fn syncsafe(b: &[u8]) -> usize {
    b.iter().take(4).fold(0, |a, x| (a << 7) | (*x as usize & 0x7f))
}

fn id3_text(body: &[u8]) -> String {
    let Some((enc, data)) = body.split_first() else { return String::new() };
    let s = match enc {
        1 | 2 => {
            let (be, data) = match data {
                [0xff, 0xfe, rest @ ..] => (false, rest),
                [0xfe, 0xff, rest @ ..] => (true, rest),
                d => (*enc == 2, d),
            };
            let u: Vec<u16> = data.chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
            String::from_utf16_lossy(&u)
        }
        3 => String::from_utf8_lossy(data).into_owned(),
        _ => data.iter().map(|b| *b as char).collect(),
    };
    // several values are separated by NUL: the first one is the name shown
    s.split('\0').next().unwrap_or("").trim().to_string()
}

/// "3/12" -> 3
fn leading_number(s: &str) -> u32 {
    s.trim().split(['/', ' ']).next().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// the tags at the start of an mp3 (an ID3v2.3 or 2.4 block); None when there is none
pub fn parse_id3(head: &[u8]) -> Option<Tags> {
    if head.len() < 10 || &head[..3] != b"ID3" || !(3..=4).contains(&head[3]) {
        return None;
    }
    let (ver, flags) = (head[3], head[5]);
    let end = (10 + syncsafe(&head[6..10])).min(head.len());
    let mut pos = 10;
    if flags & 0x40 != 0 && pos + 4 <= end {
        let ext = if ver == 4 { syncsafe(&head[pos..pos + 4]) } else { u32::from_be_bytes([head[pos], head[pos + 1], head[pos + 2], head[pos + 3]]) as usize + 4 };
        pos += ext;
    }
    let mut t = Tags::default();
    while pos + 10 <= end {
        let id = &head[pos..pos + 4];
        if id[0] == 0 {
            break; // padding
        }
        let size = if ver == 4 { syncsafe(&head[pos + 4..pos + 8]) } else { u32::from_be_bytes([head[pos + 4], head[pos + 5], head[pos + 6], head[pos + 7]]) as usize };
        let (a, b) = (pos + 10, pos + 10 + size);
        if b > end {
            break;
        }
        let text = || id3_text(&head[a..b]);
        match id {
            b"TIT2" => t.title = text(),
            b"TPE1" => t.artist = text(),
            b"TPE2" => t.album_artist = text(),
            b"TALB" => t.album = text(),
            b"TRCK" => t.track = leading_number(&text()),
            b"TPOS" => t.disc = leading_number(&text()),
            _ => {}
        }
        pos = b;
    }
    Some(t)
}

fn vorbis_comments(body: &[u8]) -> Option<Tags> {
    let le = |b: &[u8], i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize);
    let vendor = le(body, 0)?;
    let mut pos = 4 + vendor;
    let count = le(body, pos)?;
    pos += 4;
    let mut t = Tags::default();
    for _ in 0..count.min(500) {
        let n = le(body, pos)?;
        pos += 4;
        let entry = String::from_utf8_lossy(body.get(pos..pos + n)?).into_owned();
        pos += n;
        let Some((k, v)) = entry.split_once('=') else { continue };
        let v = v.trim().to_string();
        match k.to_ascii_uppercase().as_str() {
            "TITLE" => t.title = v,
            "ARTIST" => t.artist = v,
            "ALBUMARTIST" => t.album_artist = v,
            "ALBUM" => t.album = v,
            "TRACKNUMBER" => t.track = leading_number(&v),
            "DISCNUMBER" => t.disc = leading_number(&v),
            _ => {}
        }
    }
    Some(t)
}

/// the Vorbis comment block of a FLAC stream (skipping the other blocks, embedded pictures included, without reading them)
pub fn parse_flac<R: Read + Seek>(r: &mut R) -> Option<Tags> {
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic).ok()?;
    if &magic != b"fLaC" {
        return None;
    }
    for _ in 0..64 {
        let mut h = [0u8; 4];
        r.read_exact(&mut h).ok()?;
        let (last, ty) = (h[0] & 0x80 != 0, h[0] & 0x7f);
        let len = u32::from_be_bytes([0, h[1], h[2], h[3]]) as u64;
        if ty == 4 {
            if len > 1 << 20 {
                return None;
            }
            let mut body = vec![0u8; len as usize];
            r.read_exact(&mut body).ok()?;
            return vorbis_comments(&body);
        }
        if last {
            return None;
        }
        r.seek(SeekFrom::Current(len as i64)).ok()?;
    }
    None
}

pub fn read_tags(p: &Path) -> Tags {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let Ok(mut f) = std::fs::File::open(p) else { return Tags::default() };
    match ext.as_str() {
        "mp3" => {
            let mut head = vec![0u8; 10];
            if f.read_exact(&mut head).is_err() || &head[..3] != b"ID3" {
                return Tags::default();
            }
            let size = syncsafe(&head[6..10]).min(4 << 20);
            let mut rest = Vec::new();
            let _ = (&mut f).take(size as u64).read_to_end(&mut rest);
            head.extend(rest);
            let full = head;
            parse_id3(&full).unwrap_or_default()
        }
        "flac" => parse_flac(&mut f).unwrap_or_default(),
        _ => Tags::default(),
    }
}

// ───────────────────────── tracks ─────────────────────────

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    /// empty: unknown
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub track: u32,
    pub disc: u32,
}

/// "03 - Song", "03. Song", "3_Song" -> "Song"
pub fn strip_number(stem: &str) -> String {
    let t = stem.trim_start_matches(|c: char| c.is_ascii_digit());
    if t.len() == stem.len() {
        return stem.trim().to_string();
    }
    let t = t.trim_start_matches([' ', '-', '.', '_', ')']);
    if t.is_empty() { stem.trim().to_string() } else { t.trim().to_string() }
}

/// a track from its tags, with what the tags lack taken from where the file lies below its library folder:
/// root/Artist/Album/file, root/Album/file (then the artist stays unknown) or root/file
pub fn make_track(root: &Path, path: &Path, tags: Tags) -> Track {
    let rel: Vec<String> = path.strip_prefix(root).unwrap_or(path).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let dirs = &rel[..rel.len().saturating_sub(1)];
    // a disc folder ("CD 2", "Disc 1") is not the album
    let is_disc = |d: &str| {
        let l = d.to_lowercase();
        (l.starts_with("cd") || l.starts_with("disc") || l.starts_with("disk")) && l.chars().any(|c| c.is_ascii_digit()) && l.len() <= 8
    };
    let dirs: Vec<&String> = dirs.iter().filter(|d| !is_disc(d)).collect();
    let (dir_artist, dir_album) = match dirs.as_slice() {
        [] => (String::new(), String::new()),
        [a] => (String::new(), (*a).clone()),
        [.., a, b] => ((*a).clone(), (*b).clone()),
    };
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let pick = |tag: String, fallback: String| if tag.trim().is_empty() { fallback } else { tag };
    Track {
        path: path.to_path_buf(),
        title: pick(tags.title, strip_number(&stem)),
        artist: pick(tags.artist, dir_artist),
        album_artist: tags.album_artist,
        album: pick(tags.album, dir_album),
        track: tags.track,
        disc: tags.disc.max(1),
    }
}

/// every audio file below the folders: hidden folders are skipped, symbolic links to folders are not followed (no loops),
/// depth and count are bounded. Unreadable folders are skipped and counted in `skipped`
pub fn scan(roots: &[PathBuf]) -> (Vec<Track>, usize) {
    let mut out = vec![];
    let mut skipped = 0;
    for root in roots {
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                skipped += 1;
                continue;
            };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let Ok(ft) = e.file_type() else { continue };
                let p = e.path();
                if ft.is_dir() {
                    if depth < MAX_DEPTH {
                        stack.push((p, depth + 1));
                    }
                } else if (ft.is_file() || ft.is_symlink()) && is_audio(&p) && p.is_file() {
                    if out.len() >= MAX_TRACKS {
                        return (out, skipped);
                    }
                    let tags = read_tags(&p);
                    out.push(make_track(root, &p, tags));
                }
            }
        }
    }
    (out, skipped)
}

// ───────────────────────── grouping ─────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct Album {
    pub artist: String,
    pub name: String,
    /// indices into `Library::tracks`, in playing order
    pub tracks: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Artist {
    pub name: String,
    /// indices into `Library::albums`
    pub albums: Vec<usize>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Library {
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
}

fn key(s: &str) -> String {
    s.trim().to_lowercase()
}

impl Library {
    pub fn build(tracks: Vec<Track>) -> Library {
        // an album is told by its name and its album artist (else the track artist), ignoring case
        let mut map: BTreeMap<(String, String), (String, String, Vec<usize>)> = BTreeMap::new();
        for (i, t) in tracks.iter().enumerate() {
            let artist = if t.album_artist.trim().is_empty() { t.artist.trim() } else { t.album_artist.trim() };
            let name = if t.album.trim().is_empty() { "" } else { t.album.trim() };
            let e = map.entry((key(artist), key(name))).or_insert_with(|| (artist.to_string(), name.to_string(), vec![]));
            e.2.push(i);
        }
        let mut albums: Vec<Album> = map.into_values().map(|(artist, name, tr)| Album { artist, name, tracks: tr }).collect();
        for a in &mut albums {
            a.tracks.sort_by(|x, y| {
                let (p, q) = (&tracks[*x], &tracks[*y]);
                (p.disc, if p.track == 0 { u32::MAX } else { p.track }).cmp(&(q.disc, if q.track == 0 { u32::MAX } else { q.track })).then_with(|| neri_px::paths::natural(&p.path.to_string_lossy(), &q.path.to_string_lossy()))
            });
        }
        // unknown artists last; otherwise by name, then album name
        albums.sort_by(|a, b| (a.artist.is_empty(), key(&a.artist), key(&a.name)).cmp(&(b.artist.is_empty(), key(&b.artist), key(&b.name))));
        let mut by_artist: Vec<Artist> = vec![];
        for (i, a) in albums.iter().enumerate() {
            match by_artist.last_mut() {
                Some(l) if key(&l.name) == key(&a.artist) => l.albums.push(i),
                _ => by_artist.push(Artist { name: a.artist.clone(), albums: vec![i] }),
            }
        }
        Library { tracks, albums, artists: by_artist }
    }

    /// the files of an album in playing order
    pub fn album_files(&self, i: usize) -> Vec<PathBuf> {
        self.albums.get(i).map(|a| a.tracks.iter().map(|t| self.tracks[*t].path.clone()).collect()).unwrap_or_default()
    }

    /// all of an artist's albums one after another
    pub fn artist_files(&self, i: usize) -> Vec<PathBuf> {
        self.artists.get(i).map(|a| a.albums.iter().flat_map(|al| self.album_files(*al)).collect()).unwrap_or_default()
    }
}

/// folder.jpg, cover.png, front.jpg… beside the files (any case); the first that exists, in that order of names
pub fn cover_in(dir: &Path) -> Option<PathBuf> {
    let names: Vec<(String, PathBuf)> = std::fs::read_dir(dir).ok()?.flatten().map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path())).collect();
    for want in ["cover", "folder", "front", "album", "albumart"] {
        for ext in ["jpg", "jpeg", "png", "webp"] {
            let n = format!("{want}.{ext}");
            if let Some((_, p)) = names.iter().find(|(l, p)| *l == n && p.is_file()) {
                return Some(p.clone());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("neri-play-lib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(d: &Path, rel: &str) -> PathBuf {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"x").unwrap();
        p
    }

    fn id3_frame(id: &str, enc: u8, text: &[u8], v4: bool) -> Vec<u8> {
        let mut body = vec![enc];
        body.extend_from_slice(text);
        let n = body.len();
        let size = if v4 { vec![0, 0, ((n >> 7) & 0x7f) as u8, (n & 0x7f) as u8] } else { (n as u32).to_be_bytes().to_vec() };
        let mut f = id.as_bytes().to_vec();
        f.extend(size);
        f.extend([0, 0]);
        f.extend(body);
        f
    }

    fn id3(ver: u8, frames: &[Vec<u8>]) -> Vec<u8> {
        let body: Vec<u8> = frames.concat();
        let n = body.len() + 20; // some padding
        let mut h = b"ID3".to_vec();
        h.extend([ver, 0, 0, ((n >> 21) & 0x7f) as u8, ((n >> 14) & 0x7f) as u8, ((n >> 7) & 0x7f) as u8, (n & 0x7f) as u8]);
        h.extend(body);
        h.extend(vec![0; 20]);
        h
    }

    #[test]
    fn id3_tags_are_read_in_both_versions_and_all_text_encodings() {
        for v4 in [false, true] {
            let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain("Beyoncé".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
            let data = id3(if v4 { 4 } else { 3 }, &[id3_frame("TIT2", 3, "Ünï Song".as_bytes(), v4), id3_frame("TPE1", 1, &utf16, v4), id3_frame("TALB", 0, b"Lat\xe9", v4), id3_frame("TRCK", 0, b"3/12", v4), id3_frame("TPOS", 0, b"2", v4), id3_frame("TPE2", 3, b"Band", v4)]);
            let t = parse_id3(&data).unwrap();
            assert_eq!((t.title.as_str(), t.artist.as_str(), t.album.as_str(), t.track, t.disc, t.album_artist.as_str()), ("Ünï Song", "Beyoncé", "Laté", 3, 2, "Band"), "v4={v4}");
        }
    }

    #[test]
    fn broken_id3_gives_nothing_or_what_was_readable_and_never_panics() {
        assert!(parse_id3(b"").is_none() && parse_id3(b"ID3").is_none() && parse_id3(b"RIFFxxxxxxxxxxxx").is_none());
        let mut d = id3(3, &[id3_frame("TIT2", 0, b"Ok", false)]);
        let cut = d.len() - 25;
        d.truncate(cut);
        let _ = parse_id3(&d); // a block cut short
        let mut lie = id3(3, &[id3_frame("TIT2", 0, b"Ok", false)]);
        lie[10 + 4..10 + 8].copy_from_slice(&u32::MAX.to_be_bytes()); // a frame that claims to be huge
        assert_eq!(parse_id3(&lie).unwrap().title, "");
        for n in 0..60 {
            let junk: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            let _ = parse_id3(&junk);
            let _ = parse_flac(&mut std::io::Cursor::new(junk));
        }
    }

    fn flac(blocks: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut v = b"fLaC".to_vec();
        for (i, (ty, body)) in blocks.iter().enumerate() {
            let last = if i + 1 == blocks.len() { 0x80 } else { 0 };
            v.push(last | ty);
            v.extend(&(body.len() as u32).to_be_bytes()[1..]);
            v.extend(body);
        }
        v
    }

    fn comment(entries: &[&str]) -> Vec<u8> {
        let mut b = (6u32).to_le_bytes().to_vec();
        b.extend(b"vendor");
        b.extend((entries.len() as u32).to_le_bytes());
        for e in entries {
            b.extend((e.len() as u32).to_le_bytes());
            b.extend(e.as_bytes());
        }
        b
    }

    #[test]
    fn flac_comments_are_found_after_other_blocks_such_as_a_picture() {
        let data = flac(&[(0, vec![0; 34]), (6, vec![7; 5000]), (4, comment(&["title=Song", "ARTIST=Band", "Album=LP", "TRACKNUMBER=04/10", "DISCNUMBER=1", "ALBUMARTIST=Various", "noequals"])), (1, vec![0; 3])]);
        let t = parse_flac(&mut std::io::Cursor::new(data)).unwrap();
        assert_eq!((t.title.as_str(), t.artist.as_str(), t.album.as_str(), t.track, t.disc, t.album_artist.as_str()), ("Song", "Band", "LP", 4, 1, "Various"));
        assert!(parse_flac(&mut std::io::Cursor::new(flac(&[(0, vec![0; 34])]))).is_none(), "no comment block");
        assert!(parse_flac(&mut std::io::Cursor::new(b"OggS....".to_vec())).is_none());
    }

    #[test]
    fn a_number_in_front_of_a_title_is_dropped() {
        assert_eq!(strip_number("03 - Song"), "Song");
        assert_eq!(strip_number("03. Song"), "Song");
        assert_eq!(strip_number("3_Song"), "Song");
        assert_eq!(strip_number("Song 2"), "Song 2");
        assert_eq!(strip_number("1999"), "1999", "a name that is only a number stays");
        assert_eq!(strip_number("  Plain  "), "Plain");
    }

    #[test]
    fn missing_tags_come_from_the_folder_layout() {
        let r = Path::new("/m");
        let t = make_track(r, Path::new("/m/Band/LP One/02 - Track.mp3"), Tags::default());
        assert_eq!((t.artist.as_str(), t.album.as_str(), t.title.as_str()), ("Band", "LP One", "Track"));
        let t = make_track(r, Path::new("/m/Single Album/a.flac"), Tags::default());
        assert_eq!((t.artist.as_str(), t.album.as_str()), ("", "Single Album"), "one folder: an album, the artist unknown");
        let t = make_track(r, Path::new("/m/loose.mp3"), Tags::default());
        assert_eq!((t.artist.as_str(), t.album.as_str(), t.title.as_str()), ("", "", "loose"));
        let t = make_track(r, Path::new("/m/Band/LP/CD 2/05 x.mp3"), Tags::default());
        assert_eq!((t.artist.as_str(), t.album.as_str()), ("Band", "LP"), "a disc folder is not the album");
        let tagged = Tags { title: "T".into(), artist: "A".into(), album: "B".into(), track: 5, ..Default::default() };
        let t = make_track(r, Path::new("/m/X/Y/z.mp3"), tagged);
        assert_eq!((t.artist.as_str(), t.album.as_str(), t.title.as_str(), t.track, t.disc), ("A", "B", "T", 5, 1), "tags win over folders");
    }

    #[test]
    fn a_scan_finds_audio_only_skips_hidden_folders_and_unreadable_ones() {
        let d = tree("scan");
        touch(&d, "Band/LP/01 a.mp3");
        touch(&d, "Band/LP/02 b.FLAC");
        touch(&d, "Band/LP/cover.jpg");
        touch(&d, "Band/LP/notes.txt");
        touch(&d, "Band/.hidden/x.mp3");
        touch(&d, "Other/Single/c.ogg");
        touch(&d, "film.mkv");
        std::os::unix::fs::symlink(&d, d.join("Band/loop")).unwrap();
        let (tracks, skipped) = scan(std::slice::from_ref(&d));
        let mut names: Vec<String> = tracks.iter().map(|t| t.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["01 a.mp3", "02 b.FLAC", "c.ogg"], "no text, no video, no hidden, and the link back up does not loop");
        assert_eq!(skipped, 0);
        let (none, skipped) = scan(&[d.join("missing")]);
        assert!(none.is_empty() && skipped == 1, "a folder that cannot be read is counted, not a crash");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn two_folders_are_scanned_and_each_track_is_placed_below_its_own_folder() {
        let a = tree("two-a");
        let b = tree("two-b");
        touch(&a, "Band/LP/a.mp3");
        touch(&b, "Solo/b.mp3");
        let (t, _) = scan(&[a.clone(), b.clone()]);
        let lib = Library::build(t);
        let got: Vec<(String, String)> = lib.albums.iter().map(|x| (x.artist.clone(), x.name.clone())).collect();
        assert_eq!(got, [("Band".to_string(), "LP".to_string()), (String::new(), "Solo".to_string())], "the unknown artist comes last");
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    fn tr(artist: &str, album: &str, title: &str, track: u32, disc: u32) -> Track {
        Track { path: PathBuf::from(format!("/m/{artist}/{album}/{disc}-{track}-{title}.mp3")), title: title.into(), artist: artist.into(), album: album.into(), track, disc, ..Default::default() }
    }

    #[test]
    fn tracks_group_into_albums_and_artists_in_playing_order() {
        let lib = Library::build(vec![tr("Band", "LP", "c", 3, 1), tr("band", "lp", "a", 1, 1), tr("Band", "LP", "d", 1, 2), tr("Band", "LP", "b", 2, 1), tr("Band", "Second", "x", 1, 1), tr("Alpha", "Debut", "y", 0, 1), tr("Alpha", "Debut", "z", 0, 1)]);
        assert_eq!(lib.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Alpha", "Band"], "case does not split an artist");
        assert_eq!(lib.albums.len(), 3);
        let lp = lib.albums.iter().position(|a| a.name.eq_ignore_ascii_case("lp")).unwrap();
        let order: Vec<&str> = lib.albums[lp].tracks.iter().map(|i| lib.tracks[*i].title.as_str()).collect();
        assert_eq!(order, ["a", "b", "c", "d"], "disc 1 by track number, then disc 2");
        let alpha = lib.albums.iter().position(|a| a.artist == "Alpha").unwrap();
        let o: Vec<&str> = lib.albums[alpha].tracks.iter().map(|i| lib.tracks[*i].title.as_str()).collect();
        assert_eq!(o, ["y", "z"], "no track numbers: by file name");
        let band = lib.artists.iter().position(|a| a.name == "Band").unwrap();
        assert_eq!(lib.artists[band].albums.len(), 2);
        assert_eq!(lib.artist_files(band).len(), 5, "all of an artist's albums play one after another");
        assert!(lib.album_files(99).is_empty() && lib.artist_files(99).is_empty());
    }

    #[test]
    fn an_album_artist_tag_keeps_a_compilation_together() {
        let mut a = tr("One", "Hits", "a", 1, 1);
        a.album_artist = "Various".into();
        let mut b = tr("Two", "Hits", "b", 2, 1);
        b.album_artist = "Various".into();
        let lib = Library::build(vec![a, b]);
        assert_eq!(lib.albums.len(), 1);
        assert_eq!(lib.albums[0].artist, "Various");
        assert_eq!(lib.artists.len(), 1);
    }

    #[test]
    fn an_empty_library_has_nothing_and_does_not_fail() {
        let lib = Library::build(vec![]);
        assert!(lib.albums.is_empty() && lib.artists.is_empty());
    }

    #[test]
    fn a_cover_is_found_by_its_usual_names_in_any_case() {
        let d = tree("cover");
        assert_eq!(cover_in(&d), None);
        touch(&d, "front.png");
        assert_eq!(cover_in(&d).unwrap().file_name().unwrap(), "front.png");
        touch(&d, "Folder.JPG");
        assert_eq!(cover_in(&d).unwrap().file_name().unwrap(), "Folder.JPG", "folder wins over front");
        touch(&d, "cover.jpg");
        assert_eq!(cover_in(&d).unwrap().file_name().unwrap(), "cover.jpg");
        assert_eq!(cover_in(&d.join("nope")), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn real_files_with_tags_are_read_from_disk() {
        let d = tree("disk");
        let p = d.join("x.mp3");
        std::fs::write(&p, id3(3, &[id3_frame("TIT2", 3, b"Disk Song", false), id3_frame("TALB", 3, b"Disk LP", false)])).unwrap();
        let q = d.join("y.flac");
        std::fs::write(&q, flac(&[(4, comment(&["TITLE=Flac Song", "ARTIST=Flac Band"]))])).unwrap();
        let (t, _) = scan(std::slice::from_ref(&d));
        let lib = Library::build(t);
        let titles: Vec<&str> = lib.tracks.iter().map(|t| t.title.as_str()).collect();
        assert!(titles.contains(&"Disk Song") && titles.contains(&"Flac Song"), "{titles:?}");
        assert!(lib.albums.iter().any(|a| a.name == "Disk LP") && lib.artists.iter().any(|a| a.name == "Flac Band"));
        let _ = std::fs::remove_dir_all(&d);
    }
}

// The play queue as plain data: reorder, remove, and the .m3u playlist file (read and write). No mpv and no window here; the app
// applies the same change to mpv's own playlist with the commands `mpv_move` and `playlist-remove` give.

use std::path::{Path, PathBuf};

/// move the entry at `from` so that it ends up at index `to`; `idx` (the playing entry) follows its file.
/// false when nothing moves (out of range, or the same place)
pub fn move_item(list: &mut Vec<PathBuf>, idx: &mut usize, from: usize, to: usize) -> bool {
    if from >= list.len() || to >= list.len() || from == to {
        return false;
    }
    let x = list.remove(from);
    list.insert(to, x);
    if *idx == from {
        *idx = to;
    } else if from < *idx && to >= *idx {
        *idx -= 1;
    } else if from > *idx && to <= *idx {
        *idx += 1;
    }
    true
}

/// mpv's `playlist-move A B` puts entry A *before* entry B, so moving down needs B + 1
pub fn mpv_move(from: usize, to: usize) -> (usize, usize) {
    (from, if to > from { to + 1 } else { to })
}

/// take entry `i` out. The playing entry and the last remaining one stay (false): removing what plays would stop the playback
/// in the middle of a listen, and an empty queue has nothing to play
pub fn remove_item(list: &mut Vec<PathBuf>, idx: &mut usize, i: usize) -> bool {
    if i >= list.len() || i == *idx || list.len() < 2 {
        return false;
    }
    list.remove(i);
    if i < *idx {
        *idx -= 1;
    }
    true
}

pub fn is_playlist(p: &Path) -> bool {
    p.extension().is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "m3u" | "m3u8"))
}

/// the entries of an .m3u/.m3u8 text: comment and blank lines are skipped, a relative path is relative to the playlist's folder,
/// `file://` becomes a path, other links stay as written
pub fn parse_m3u(text: &str, base: &Path) -> Vec<PathBuf> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            if l.contains("://") && !l.starts_with("file://") {
                PathBuf::from(l)
            } else {
                let p = neri_px::icons::uri_path(l).unwrap_or_else(|| PathBuf::from(l));
                if p.is_relative() {
                    base.join(p)
                } else {
                    p
                }
            }
        })
        .collect()
}

/// the text of an extended .m3u: absolute paths (and links) one per line, so the file works wherever it is put
pub fn render_m3u(list: &[PathBuf]) -> String {
    let mut s = String::from("#EXTM3U\n");
    for p in list {
        let name = p.file_stem().map(|n| n.to_string_lossy().replace(['\n', '\r'], " ")).unwrap_or_default();
        s.push_str(&format!("#EXTINF:-1,{name}\n{}\n", p.to_string_lossy()));
    }
    s
}

pub fn load(path: &Path) -> Result<Vec<PathBuf>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let list = parse_m3u(&String::from_utf8_lossy(&bytes), path.parent().unwrap_or(Path::new("")));
    if list.is_empty() {
        return Err(format!("{}: empty", path.display()));
    }
    Ok(list)
}

pub fn save(path: &Path, list: &[PathBuf]) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    neri_px::paths::write_atomic(path, &render_m3u(list)).map_err(|e| format!("{}: {e}", path.display()))
}

/// the arguments of Files' dialog (`neri-files --pick save|open`) for a playlist, starting in `dir`
pub fn pick_args(save: bool, dir: &Path) -> Vec<String> {
    let mut a = vec!["--pick".to_string(), if save { "save" } else { "open" }.to_string()];
    if save {
        a.extend(["--name".to_string(), "playlist.m3u".to_string()]);
    }
    a.extend(["--filter".to_string(), "M3U|*.m3u;*.m3u8".to_string(), "--folder".to_string(), dir.to_string_lossy().into_owned()]);
    a
}

/// ask where to save or what to open; None: cancelled, or no dialog program at all (neri-files, else zenity)
pub fn pick(save: bool, dir: &Path) -> Option<PathBuf> {
    let out = if neri_px::paths::find_exe("neri-files").is_some() {
        std::process::Command::new("neri-files").args(pick_args(save, dir)).output()
    } else {
        let mut c = std::process::Command::new("zenity");
        c.arg("--file-selection");
        if save {
            c.arg("--save").arg(format!("--filename={}", dir.join("playlist.m3u").display()));
        } else {
            c.arg(format!("--filename={}/", dir.display()));
        }
        c.output()
    }
    .ok()
    .filter(|o| o.status.success())?;
    String::from_utf8_lossy(&out.stdout).lines().next().map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}

/// ask for a folder (for the music library)
pub fn pick_dir(dir: &Path) -> Option<PathBuf> {
    let out = if neri_px::paths::find_exe("neri-files").is_some() {
        std::process::Command::new("neri-files").args(["--pick", "dir", "--folder"]).arg(dir).output()
    } else {
        std::process::Command::new("zenity").args(["--file-selection", "--directory"]).arg(format!("--filename={}/", dir.display())).output()
    }
    .ok()
    .filter(|o| o.status.success())?;
    String::from_utf8_lossy(&out.stdout).lines().next().map(PathBuf::from).filter(|p| p.is_absolute())
}

/// the folder a playlist dialog starts in: Music, else the home folder
pub fn start_dir() -> PathBuf {
    let m = neri_px::paths::home().join("Music");
    if m.is_dir() {
        m
    } else {
        neri_px::paths::home()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_dialog_is_asked_for_a_playlist_in_the_given_folder() {
        let a = super::pick_args(true, std::path::Path::new("/m/My Music"));
        assert_eq!(a, ["--pick", "save", "--name", "playlist.m3u", "--filter", "M3U|*.m3u;*.m3u8", "--folder", "/m/My Music"]);
        let o = super::pick_args(false, std::path::Path::new("/m"));
        assert_eq!(o[1], "open");
        assert!(!o.contains(&"--name".to_string()), "opening names nothing");
    }
}

#[cfg(test)]
mod tests_io {
    use super::*;

    fn l(n: &[&str]) -> Vec<PathBuf> {
        n.iter().map(PathBuf::from).collect()
    }

    fn names(v: &[PathBuf]) -> String {
        v.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join(",")
    }

    #[test]
    fn moving_keeps_the_playing_entry_marked() {
        for (from, to, idx0, want_list, want_idx) in [
            (0, 2, 1, "b,c,a,d", 0),   // an entry from above the playing one jumps below it
            (3, 0, 1, "d,a,b,c", 2),   // from below to the top
            (1, 3, 1, "a,c,d,b", 3),   // the playing entry itself moves
            (0, 1, 3, "b,a,c,d", 3),   // both ends above the playing entry: unchanged
            (2, 3, 0, "a,b,d,c", 0),   // both below
        ] {
            let mut v = l(&["a", "b", "c", "d"]);
            let mut idx = idx0;
            let playing = v[idx].clone();
            assert!(move_item(&mut v, &mut idx, from, to));
            assert_eq!(names(&v), want_list, "{from}->{to}");
            assert_eq!(idx, want_idx, "{from}->{to}");
            assert_eq!(v[idx], playing, "the index still points at the same file");
        }
    }

    #[test]
    fn a_move_that_changes_nothing_says_so() {
        let mut v = l(&["a", "b"]);
        let mut i = 0;
        assert!(!move_item(&mut v, &mut i, 1, 1));
        assert!(!move_item(&mut v, &mut i, 5, 0));
        assert!(!move_item(&mut v, &mut i, 0, 2));
        assert_eq!(names(&v), "a,b");
    }

    #[test]
    fn mpv_puts_an_entry_before_another_so_moving_down_adds_one() {
        assert_eq!(mpv_move(0, 2), (0, 3));
        assert_eq!(mpv_move(3, 1), (3, 1));
        // the same result as our own move, checked on a model of mpv's command
        for from in 0..4 {
            for to in 0..4 {
                if from == to {
                    continue;
                }
                let mut ours = l(&["a", "b", "c", "d"]);
                let mut i = 0;
                move_item(&mut ours, &mut i, from, to);
                let mut model = l(&["a", "b", "c", "d"]);
                let (a, b) = mpv_move(from, to);
                let x = model.remove(a);
                model.insert(if b > a { b - 1 } else { b }, x);
                assert_eq!(ours, model, "{from}->{to}");
            }
        }
    }

    #[test]
    fn removing_never_takes_what_plays_or_the_last_one() {
        let mut v = l(&["a", "b", "c"]);
        let mut idx = 1;
        assert!(!remove_item(&mut v, &mut idx, 1), "the playing entry stays");
        assert!(remove_item(&mut v, &mut idx, 0));
        assert_eq!((names(&v).as_str(), idx), ("b,c", 0), "an entry above the playing one: the index moves up");
        assert!(remove_item(&mut v, &mut idx, 1));
        assert_eq!((names(&v).as_str(), idx), ("b", 0));
        assert!(!remove_item(&mut v, &mut idx, 0), "the last one stays");
        assert!(!remove_item(&mut v, &mut idx, 9));
    }

    #[test]
    fn an_m3u_is_read_with_relative_paths_links_and_comments() {
        let text = "\u{feff}#EXTM3U\n#EXTINF:123,Song\nsong one.mp3\r\n\n  /abs/two.flac  \nhttps://x.org/radio.mp3\nfile:///home/me/A%20B.ogg\n../up/three.mkv\n# end\n";
        let got = parse_m3u(text, Path::new("/music/lists"));
        assert_eq!(names(&got), "/music/lists/song one.mp3,/abs/two.flac,https://x.org/radio.mp3,/home/me/A B.ogg,/music/lists/../up/three.mkv");
        assert!(parse_m3u("# only a comment\n\n", Path::new("/")).is_empty());
    }

    #[test]
    fn an_m3u_that_is_written_reads_back_the_same() {
        let v = l(&["/m/a b.mp3", "/m/ü.flac", "https://x.org/s.mp3"]);
        let t = render_m3u(&v);
        assert!(t.starts_with("#EXTM3U\n") && t.contains("#EXTINF:-1,a b\n/m/a b.mp3\n"));
        assert_eq!(parse_m3u(&t, Path::new("/elsewhere")), v);
        // a name with a line break cannot start a second entry
        let evil = l(&["/m/x\nhttps://evil.example/y.mp3"]);
        assert_eq!(parse_m3u(&render_m3u(&evil), Path::new("/")).len(), 2, "a newline in a file name is the file's own problem, but the comment stays a comment");
    }

    #[test]
    fn a_playlist_file_is_saved_loaded_and_bad_ones_give_a_sentence() {
        let d = std::env::temp_dir().join(format!("neri-play-m3u-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let f = d.join("new/folder/mix.m3u");
        let v = l(&["/m/1.mp3", "/m/2.mp3"]);
        save(&f, &v).expect("saves and makes the folder");
        assert_eq!(load(&f).unwrap(), v);
        assert!(load(&d.join("nothing.m3u")).unwrap_err().contains("nothing.m3u"));
        std::fs::write(d.join("empty.m3u"), "#EXTM3U\n").unwrap();
        assert!(load(&d.join("empty.m3u")).unwrap_err().contains("empty"));
        assert!(save(&d.join("empty.m3u/inside.m3u"), &v).is_err());
        assert!(is_playlist(Path::new("a/B.M3U8")) && is_playlist(Path::new("x.m3u")) && !is_playlist(Path::new("x.mp3")));
        let _ = std::fs::remove_dir_all(&d);
    }
}

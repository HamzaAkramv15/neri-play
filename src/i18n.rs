// Язык плеера — тот же механизм, что в шелле: надписи по-русски, английский по
// таблице при отрисовке. Язык берётся из style.json.
// Третий язык — бразильский португальский: таблица PT_BR (i18n_pt_br.rs) от английского, у tf! —
// третий шаблон. Какой язык — решает neri_px::i18n (общий выбор для всех программ).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

pub use neri_px::i18n::{code, pt_br, set, translated};

/// `shot`: собирать надписи, которые остались без перевода
static AUDIT: AtomicBool = AtomicBool::new(false);
static MISSED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// перевод целой надписи (английский по PAIRS, португальский по PT_BR от английского); нет — как есть
pub fn tr(s: &str) -> &str {
    if !translated() {
        return s;
    }
    let english = table().get(s).copied().unwrap_or(s);
    let out = select(s, english);
    // без перевода: русская надпись не из таблицы; у португальского — ещё и нет строки в его таблице
    // (остальные языки переводятся по частям: без строки — английская)
    let known = table().contains_key(s);
    // названия языков (Русский, Українська) не переводятся нарочно
    let name = neri_px::i18n::LANGS.iter().any(|l| l.1 == s);
    // украинский сам кириллица: там выдаёт русский только буква, которой в нём нет (ы э ъ ё)
    let ru = if code() == "uk" { s.chars().any(|c| matches!(c, 'ы' | 'э' | 'ъ' | 'ё' | 'Ы' | 'Э' | 'Ё')) } else { s.chars().any(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё')) };
    let missing = (!known && !name && ru) || (pt_br() && known && !lang_table().is_some_and(|t| t.contains_key(english)));
    if AUDIT.load(Ordering::Relaxed) && missing {
        if let Ok(mut m) = MISSED.lock() {
            if !m.iter().any(|x| x == out) {
                m.push(out.to_string());
            }
        }
    }
    out
}

/// пара прямо в коде (клавиши, doctor): русская и английская, остальные языки — по английской
pub fn select<'a>(ru: &'a str, en: &'a str) -> &'a str {
    if !translated() {
        return ru;
    }
    lang_table().and_then(|t| t.get(en).copied()).unwrap_or(en)
}

pub fn audit(on: bool) {
    AUDIT.store(on, Ordering::Relaxed);
}

/// надписи без перевода с прошлого вызова
pub fn take_missed() -> Vec<String> {
    MISSED.lock().map(|mut m| std::mem::take(&mut *m)).unwrap_or_default()
}

/// строка с подстановками: русский, английский и португальский шаблоны рядом (литералы: Rust
/// проверяет аргументы при сборке); остальные языки — по английскому шаблону и таблице языка (localize)
#[macro_export]
macro_rules! tf {
    ($ru:literal, $en:literal, $pt:literal $(, $a:expr)* $(,)?) => {
        if $crate::i18n::pt_br() {
            format!($pt $(, $a)*)
        } else if $crate::i18n::translated() {
            $crate::i18n::localize($en, format!($en $(, $a)*))
        } else {
            format!($ru $(, $a)*)
        }
    };
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| PAIRS.iter().copied().collect())
}

/// таблица текущего языка от английского (португальский и остальные); у русского и английского её нет
fn lang_table() -> Option<&'static HashMap<&'static str, &'static str>> {
    static T: [OnceLock<HashMap<&'static str, &'static str>>; 6] = [const { OnceLock::new() }; 6];
    let (i, rows): (usize, &'static [(&'static str, &'static str)]) = match code() {
        "pt-BR" => (0, PT_BR),
        "es" => (1, ES),
        "de" => (2, DE),
        "fr" => (3, FR),
        "uk" => (4, UK),
        "pl" => (5, PL),
        _ => return None,
    };
    Some(T[i].get_or_init(|| rows.iter().copied().collect()))
}

/// строка tf! на языке без своего шаблона в коде: out собрана по английскому шаблону en, значения
/// переезжают в шаблон языка (neri_px::i18n::refill); нет строки в таблице — остаётся английская
pub fn localize(en: &str, out: String) -> String {
    match lang_table().and_then(|t| t.get(en)) {
        Some(to) => neri_px::i18n::refill(en, &out, to).unwrap_or(out),
        None => out,
    }
}

include!("i18n_pt_br.rs");
include!("i18n_es.rs");
include!("i18n_de.rs");
include!("i18n_fr.rs");
include!("i18n_uk.rs");
include!("i18n_pl.rs");

const PAIRS: &[(&str, &str)] = &[
    ("открываю", "opening"),
    ("не открывается", "cannot open"),
    ("PageDown или N — следующий файл", "PageDown or N: the next file"),
    ("Esc или Q — закрыть", "Esc or Q: close"),
    ("сведения", "details"),
    ("формат", "format"),
    ("видео", "video"),
    ("звук", "audio"),
    ("декодер", "decoder"),
    ("процессор", "CPU"),
    ("файл", "file"),
    ("дорожек", "tracks"),
    ("папка", "folder"),
    ("следующая дорожка звука", "next audio track"),
    ("следующие субтитры", "next subtitles"),
    ("повтор выключен", "repeat off"),
    ("повтор файла", "repeat this file"),
    ("пиксели: честные клетки", "pixels: sharp cells"),
    ("пиксели: сглаженно", "pixels: smooth"),
    ("кадр сохранён в «изображения»", "frame saved to Pictures"),
    ("предыдущий · p", "previous · p"),
    ("следующий · n", "next · n"),
    ("пауза · пробел", "pause · space"),
    ("без звука · m", "mute · m"),
    ("скорость · [ ]", "speed · [ ]"),
    ("дорожка звука · a", "audio track · a"),
    ("субтитры · s", "subtitles · s"),
    ("повтор · l", "repeat · l"),
    ("пиксельный масштаб · x", "pixel scaling · x"),
    ("сохранить кадр · c", "save frame · c"),
    ("сведения · i", "details · i"),
    ("во весь экран · f", "fullscreen · f"),
    ("нет файлов", "no files"),
    ("файл кончился", "end of file"),
    ("сон", "sleep"),
    ("таймер сна выключен", "sleep timer off"),
    ("таймер сна: остановлено", "sleep timer: stopped"),
    ("повтор отрезка выключен", "repeat of the section off"),
    ("конец отрезка должен быть позже начала", "the end must be after the start"),
    ("в файле нет глав", "no chapters in this file"),
    ("таймер сна · t", "sleep timer · t"),
    ("повтор отрезка A-B · b", "repeat section A-B · b"),
    ("главы · h", "chapters · h"),
    ("играющее убрать нельзя", "can't remove what is playing"),
    ("сохранить", "save"),
    ("открыть список", "open playlist"),
    ("эквалайзер", "equalizer"),
    ("ровный звук", "flat"),
    ("басы", "bass"),
    ("высокие", "treble"),
    ("голос", "voice"),
    ("без пауз между треками: да", "gapless: yes"),
    ("без пауз между треками: нет", "gapless: no"),
    ("треки идут без пауз", "tracks play without gaps"),
    ("между треками есть пауза", "a pause between tracks"),
    ("очередь · u", "queue · u"),
    ("эквалайзер · g", "equalizer · g"),
    ("библиотека", "library"),
    ("альбомы", "albums"),
    ("исполнители", "artists"),
    ("папки", "folders"),
    ("добавь папку с музыкой на вкладке «папки»", "add a folder with music on the \"folders\" tab"),
    ("ищу музыку…", "looking for music…"),
    ("музыки в этих папках не нашлось", "no music found in these folders"),
    ("неизвестный исполнитель", "unknown artist"),
    ("без альбома", "no album"),
    ("добавить папку", "add a folder"),
    ("библиотека · o", "library · o"),
    ("оставить", "keep"),
    ("убрать", "remove"),
    ("убрать папку из библиотеки?", "remove the folder from the library?"),
    ("нет доступа к файлу", "no access to the file"),
    ("следующий файл", "next file"),
    ("открыть другой файл", "open another file"),
    ("открываю…", "opening…"),
    ("открой видео, музыку или список", "open a video, music or a playlist"),
    ("открыть файл", "open a file"),
    ("нет связи", "no connection"),
    ("повторить", "retry"),
    ("нет вывода картинки или звука", "no picture or sound output"),
];

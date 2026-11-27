use crate::storage::Entry;
use rusqlite::{Connection, OpenFlags};
use scraper::{Html, Selector};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Source {
    Chrome,
    Edge,
    Brave,
    Yandex,
    #[default]
    Firefox,
}

impl Source {
    pub const ALL: [Self; 5] = [Self::Chrome, Self::Edge, Self::Brave, Self::Yandex, Self::Firefox];

    pub fn label(self) -> &'static str {
        match self {
            Self::Chrome => "Google Chrome",
            Self::Edge => "Microsoft Edge",
            Self::Brave => "Brave",
            Self::Yandex => "Яндекс Браузер",
            Self::Firefox => "Mozilla Firefox",
        }
    }

    fn profile(self) -> Option<PathBuf> {
        let relative = match self {
            Self::Chrome => "Google/Chrome/User Data/Default/Bookmarks",
            Self::Edge => "Microsoft/Edge/User Data/Default/Bookmarks",
            Self::Brave => "BraveSoftware/Brave-Browser/User Data/Default/Bookmarks",
            Self::Yandex => "Yandex/YandexBrowser/User Data/Default/Bookmarks",
            Self::Firefox => return find_profile(&dirs::config_dir()?.join("Mozilla/Firefox")),
        };
        let file = dirs::data_local_dir()?.join(relative);
        file.is_file().then_some(file)
    }

    pub fn select(found: &[Self], preferred: Self) -> Option<Self> {
        found.iter().copied().find(|s| *s == preferred).or_else(|| found.first().copied())
    }
}

pub enum Job {
    Detect,
    Startup(crate::storage::Settings),
    Sync(Option<Source>),
    Import,
    Export(Vec<Entry>),
}
pub enum Change {
    Entries(Vec<Entry>),
    Message(Option<String>),
    Detected,
}
pub struct Outcome {
    pub detect_only: bool,
    pub profiles: Option<Vec<Source>>,
    pub source: Option<Source>,
    pub result: Result<Change, String>,
}
impl Job {
    pub fn run(self) -> Outcome {
        let detect_only = matches!(self, Self::Detect);
        let mut profiles = None;
        let mut source = None;
        let result = match self {
            Self::Detect | Self::Startup(_) | Self::Sync(_) => {
                let found: Vec<_> = Source::ALL.into_iter()
                    .filter_map(|s| Some((s, s.profile()?))).collect();
                let sources: Vec<_> = found.iter().map(|(s, _)| *s).collect();
                source = match &self {
                    Self::Startup(settings) => Source::select(&sources, settings.bookmark_source)
                        .filter(|s| settings.auto_sync_for(*s)),
                    Self::Sync(Some(chosen)) => Some(*chosen),
                    Self::Sync(None) => Source::select(&sources, Source::Firefox),
                    _ => None,
                };
                profiles = Some(sources);
                match source {
                    Some(s) => found.iter().find(|(candidate, _)| *candidate == s)
                        .ok_or_else(|| format!("Профиль {} не найден", s.label()))
                        .and_then(|(_, file)| {
                            if s == Source::Firefox { snapshot(file) } else { chromium(file) }
                        }).map(Change::Entries),
                    None if matches!(self, Self::Sync(_)) =>
                        Err("Установленные браузеры не найдены".into()),
                    None => Ok(Change::Detected),
                }
            }
            Self::Import => match dialog().pick_file() {
                Some(path) => read_bookmarks_html(&path)
                    .map(|s| Change::Entries(import_html(&s)))
                    .map_err(|e| e.to_string()),
                None => Ok(Change::Message(None)),
            },
            Self::Export(entries) => match dialog().set_file_name("bookmarks.html").save_file() {
                Some(path) => export(&path, &entries)
                    .map(|_| {
                        Change::Message(Some(format!("Экспортировано закладок: {}", entries.len())))
                    })
                    .map_err(|e| e.to_string()),
                None => Ok(Change::Message(None)),
            },
        };
        Outcome { detect_only, profiles, source, result }
    }
}
fn dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("Закладки HTML", &["html", "htm"])
}
fn find_profile(root: &Path) -> Option<PathBuf> {
    let ini = fs::read_to_string(root.join("profiles.ini")).unwrap_or_default();
    let mut sections = Vec::<(String, HashMap<String, String>)>::new();
    for line in ini.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            sections.push((line[1..line.len() - 1].into(), HashMap::new()));
        } else if let (Some((_, map)), Some((k, v))) = (sections.last_mut(), line.split_once('=')) {
            map.insert(k.trim().into(), v.trim().into());
        }
    }
    let mut candidates = Vec::new();
    for (section, map) in sections {
        let default = map.get("Default").map(String::as_str);
        let path = if section.starts_with("Install") {
            default.map(PathBuf::from)
        } else if section.starts_with("Profile") {
            map.get("Path").map(PathBuf::from)
        } else {
            None
        };
        if let Some(path) = path {
            let file = root.join(path).join("places.sqlite");
            if file.is_file() {
                candidates.push((
                    if section.starts_with("Install") {
                        2
                    } else if default == Some("1") {
                        1
                    } else {
                        0
                    },
                    file,
                ));
            }
        }
    }
    if let Ok(dirs) = fs::read_dir(root.join("Profiles")) {
        candidates.extend(
            dirs.flatten()
                .map(|d| (0, d.path().join("places.sqlite")))
                .filter(|(_, p)| p.is_file()),
        );
    }
    candidates
        .into_iter()
        .max_by_key(|(rank, p)| (*rank, fs::metadata(p).and_then(|m| m.modified()).ok()))
        .map(|(_, p)| p)
}
fn stamp(path: &Path) -> std::io::Result<Option<(u64, SystemTime)>> {
    match fs::metadata(path) {
        Ok(m) => Ok(Some((m.len(), m.modified()?))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn snapshot(source: &Path) -> Result<Vec<Entry>, String> {
    let wal = source.with_file_name("places.sqlite-wal");
    let copy = || -> Result<Vec<Entry>, Box<dyn std::error::Error>> {
        let dir = tempfile::Builder::new()
            .prefix("silent_ff_sync-")
            .tempdir()?;
        let path = dir.path().join("silent_ff_sync.sqlite");
        let before = (stamp(source)?, stamp(&wal)?);
        fs::copy(source, &path)?;
        if before.1.is_some() {
            fs::copy(&wal, dir.path().join("silent_ff_sync.sqlite-wal"))?;
        }
        if before != (stamp(source)?, stamp(&wal)?) {
            return Err("Firefox обновил базу во время копирования".into());
        }
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut query=db.prepare("WITH RECURSIVE toolbar(id) AS (
            SELECT id FROM moz_bookmarks WHERE guid='toolbar________' OR (id=3 AND NOT EXISTS(SELECT 1 FROM moz_bookmarks WHERE guid='toolbar________'))
            UNION SELECT b.id FROM moz_bookmarks b JOIN toolbar t ON b.parent=t.id WHERE b.type=2)
            SELECT COALESCE(NULLIF(b.title,''),NULLIF(p.title,''),p.url),p.url,b.parent IN toolbar
            FROM moz_bookmarks b JOIN moz_places p ON p.id=b.fk WHERE b.type=1 AND p.url LIKE 'http%' ORDER BY b.parent,b.position")?;
        let rows = query.query_map([], |r| {
            Ok(Entry {
                title: r.get(0)?,
                url: r.get(1)?,
                firefox_toolbar: Some(r.get(2)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    };
    let mut result = copy();
    for _ in 0..2 {
        if result.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        result = copy();
    }
    result.map_err(|e| format!("Ошибка чтения закладок Firefox: {e}"))
}
#[derive(serde::Deserialize)]
struct ChromiumBookmarks {
    roots: ChromiumRoots,
}
#[derive(serde::Deserialize)]
struct ChromiumRoots {
    bookmark_bar: ChromiumEntry,
    other: ChromiumEntry,
}
#[derive(serde::Deserialize)]
struct ChromiumEntry {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    name: String,
    url: Option<String>,
    #[serde(default)]
    children: Vec<Self>,
}

fn chromium(path: &Path) -> Result<Vec<Entry>, String> {
    use std::io::Read;
    const LIMIT: u64 = 32 * 1024 * 1024;
    let mut bytes = Vec::new();
    fs::File::open(path).and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("Ошибка чтения закладок: {e}"))?;
    if bytes.len() as u64 > LIMIT {
        return Err("Файл закладок превышает 32 МБ.".into());
    }
    let bookmarks: ChromiumBookmarks = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Некорректный файл закладок: {e}"))?;
    let mut entries = Vec::new();
    for (root, toolbar) in [(bookmarks.roots.bookmark_bar, true), (bookmarks.roots.other, false)] {
        let mut pending = vec![root];
        while let Some(entry) = pending.pop() {
            if entry.kind == "url" {
                if let Some(url) = entry.url.as_deref().and_then(key) {
                    entries.push(Entry {
                        title: if entry.name.trim().is_empty() { url.clone() } else { entry.name },
                        url,
                        firefox_toolbar: Some(toolbar),
                    });
                }
            } else {
                pending.extend(entry.children.into_iter().rev());
            }
        }
    }
    Ok(entries)
}

fn key(url: &str) -> Option<String> {
    if !crate::browser::is_web_url(url.trim()) { return None; }
    url::Url::parse(url.trim())
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
        .map(Into::into)
}
pub fn merge(existing: &mut Vec<Entry>, incoming: Vec<Entry>) -> usize {
    let mut indices: HashMap<_, _> = existing
        .iter()
        .enumerate()
        .filter_map(|(i, e)| Some((key(&e.url)?, i)))
        .collect();
    let mut flags = HashMap::new();
    let initial = existing.len();
    for mut e in incoming {
        let Some(url) = key(&e.url) else { continue };
        let i = *indices.entry(url.clone()).or_insert_with(|| {
            e.url = url;
            existing.push(e.clone());
            existing.len() - 1
        });
        if let Some(toolbar) = e.firefox_toolbar {
            *flags.entry(i).or_insert(false) |= toolbar;
        }
    }
    for (i, flag) in flags {
        if flag {
            existing[i].firefox_toolbar = Some(true);
        }
    }
    existing.len() - initial
}
fn read_bookmarks_html(path: &Path) -> std::io::Result<String> {
    use std::io::{self, Read};
    const LIMIT: u64 = 8 * 1024 * 1024;
    let mut text = String::new();
    fs::File::open(path)?.take(LIMIT + 1).read_to_string(&mut text)?;
    if text.len() as u64 > LIMIT {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "HTML закладок превышает 8 МБ"));
    }
    Ok(text)
}

fn import_html(text: &str) -> Vec<Entry> {
    let doc = Html::parse_document(text);
    doc.select(&Selector::parse("a[href]").unwrap())
        .filter_map(|a| {
            let url = key(a.attr("href")?)?;
            let toolbar = a
                .ancestors()
                .filter_map(scraper::ElementRef::wrap)
                .filter(|el| el.value().name() == "dl")
                .any(|dl| {
                    dl.prev_siblings()
                        .filter_map(scraper::ElementRef::wrap)
                        .next()
                        .is_some_and(|h| {
                            h.value().name() == "h3"
                                && h.attr("personal_toolbar_folder")
                                    .is_some_and(|v| v.eq_ignore_ascii_case("true"))
                        })
                });
            let title = a.text().collect::<String>();
            Some(Entry {
                title: if title.trim().is_empty() {
                    url.clone()
                } else {
                    title.trim().into()
                },
                url,
                firefox_toolbar: toolbar.then_some(true),
            })
        })
        .collect()
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn export(path: &Path, entries: &[Entry]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    writeln!(file,"<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Закладки Silent</TITLE>\n<H1>Закладки Silent</H1>\n<DL><p>")?;
    for toolbar in [true, false] {
        if toolbar {
            writeln!(
                file,
                "<DT><H3 PERSONAL_TOOLBAR_FOLDER=\"true\">Панель закладок</H3>\n<DL><p>"
            )?;
        }
        for e in entries
            .iter()
            .filter(|e| (e.firefox_toolbar == Some(true)) == toolbar)
        {
            writeln!(
                file,
                "<DT><A HREF=\"{}\">{}</A>",
                escape(&e.url),
                escape(&e.title)
            )?;
        }
        if toolbar {
            writeln!(file, "</DL><p>")?;
        }
    }
    writeln!(file, "</DL><p>")?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chromium_reads_both_roots_and_preserves_toolbar_on_merge() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Bookmarks");
        fs::write(&file, r#"{"roots": {
            "bookmark_bar": {"children": [{"type": "folder", "children": [
                {"type": "url", "name": "Toolbar", "url": "https://example.org"},
                {"type": "url", "name": "Invalid", "url": "file:///ignore"}
            ]}]},
            "other": {"children": [
                {"type": "url", "name": "Duplicate", "url": "https://example.org/"},
                {"type": "url", "name": "Other", "url": "https://example.net/"}
            ]},
            "synced": {"children": [{"type": "url", "url": "https://excluded.example/"}]}
        }}"#).unwrap();
        let mut saved = Vec::new();
        assert_eq!(merge(&mut saved, chromium(&file).unwrap()), 2);
        assert_eq!(merge(&mut saved, chromium(&file).unwrap()), 0);
        assert_eq!(saved[0].title, "Toolbar");
        assert_eq!(saved[0].firefox_toolbar, Some(true));
        assert_eq!(saved[1].firefox_toolbar, Some(false));
        let mut settings: crate::storage::Settings =
            serde_json::from_str(r#"{"auto_sync":false}"#).unwrap();
        settings.toggle_auto_sync(Source::Chrome);
        assert!(settings.auto_sync_for(Source::Chrome));
        assert!(!settings.auto_sync_for(Source::Firefox));
        assert_eq!(Source::select(&[Source::Brave], Source::Firefox), Some(Source::Brave));
    }

    #[test]
    fn open_firefox_wal_and_html_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("Profiles/default");
        fs::create_dir_all(&profile).unwrap();
        fs::write(
            tmp.path().join("profiles.ini"),
            "[Profile0]\nDefault=1\nIsRelative=1\nPath=Profiles/default",
        )
        .unwrap();
        let path = profile.join("places.sqlite");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE moz_places(id INTEGER,title TEXT,url TEXT);
           CREATE TABLE moz_bookmarks(id INTEGER,guid TEXT,parent INTEGER,type INTEGER,position INTEGER,title TEXT,fk INTEGER);
           INSERT INTO moz_places VALUES(1,'Title','https://example.org/?a=1&b=2');
           INSERT INTO moz_bookmarks VALUES(9,'toolbar________',1,2,0,'Toolbar',NULL),(10,'folder',9,2,0,'Folder',NULL),(11,'bookmark',10,1,0,'A & B',1);").unwrap();
        assert_eq!(find_profile(tmp.path()), Some(path.clone()));
        let mut saved = Vec::new();
        assert_eq!(merge(&mut saved, snapshot(&path).unwrap()), 1);
        assert_eq!(merge(&mut saved, snapshot(&path).unwrap()), 0);
        assert_eq!(saved[0].firefox_toolbar, Some(true));
        let html = tmp.path().join("bookmarks.html");
        export(&html, &saved).unwrap();
        let imported = import_html(&fs::read_to_string(html).unwrap());
        assert_eq!(imported[0].title, "A & B");
        assert_eq!(imported[0].firefox_toolbar, Some(true));
        assert_eq!(imported[0].url, saved[0].url);
    }
    #[test]
    #[ignore = "requires a local Firefox profile"]
    fn installed_firefox_snapshot() {
        let db = find_profile(&dirs::config_dir().unwrap().join("Mozilla/Firefox"))
            .expect("Firefox profile");
        let rows = snapshot(&db).unwrap();
        println!("Firefox snapshot: {} bookmarks", rows.len());
    }
}

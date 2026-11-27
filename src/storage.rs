use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum SearchEngine {
    Google,
    Yandex,
    #[default]
    DuckDuckGo,
}

impl SearchEngine {
    pub const ALL: [Self; 3] = [Self::Google, Self::Yandex, Self::DuckDuckGo];

    pub fn label(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Yandex => "Яндекс",
            Self::DuckDuckGo => "DuckDuckGo",
        }
    }

    pub fn search(self, query: &str) -> String {
        let (base, key) = match self {
            Self::Google => ("https://www.google.com/search", "q"),
            Self::Yandex => ("https://yandex.ru/search/", "text"),
            Self::DuckDuckGo => ("https://duckduckgo.com/", "q"),
        };
        let mut url = url::Url::parse(base).expect("valid search endpoint");
        url.query_pairs_mut().append_pair(key, query);
        url.into()
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    pub const ALL: [Self; 2] = [Self::Dark, Self::Light];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Тёмная",
            Self::Light => "Светлая",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub search: SearchEngine,
    pub theme: Theme,
    pub adblock: bool,
    pub restore_tabs: bool,
    pub save_passwords: bool,
    pub auto_sync: bool,
    pub bookmark_source: crate::bookmarks::Source,
    pub auto_sync_overrides: Vec<(crate::bookmarks::Source, bool)>,
    pub bookmarks_bar: bool,
    pub clear_history_on_exit: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search: SearchEngine::DuckDuckGo,
            theme: Theme::default(),
            adblock: true,
            restore_tabs: true,
            save_passwords: true,
            auto_sync: true,
            bookmark_source: Default::default(),
            auto_sync_overrides: Vec::new(),
            bookmarks_bar: true,
            clear_history_on_exit: false,
        }
    }
}

impl Settings {
    pub fn auto_sync_for(&self, source: crate::bookmarks::Source) -> bool {
        self.auto_sync_overrides.iter().find(|(s, _)| *s == source)
            .map_or(self.auto_sync, |(_, enabled)| *enabled)
    }

    pub fn toggle_auto_sync(&mut self, source: crate::bookmarks::Source) {
        let enabled = !self.auto_sync_for(source);
        self.auto_sync_overrides.retain(|(s, _)| *s != source);
        self.auto_sync_overrides.push((source, enabled));
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firefox_toolbar: Option<bool>,
    pub title: String,
    pub url: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Visit {
    #[serde(flatten)]
    pub page: Entry,
    pub visited_at: u64,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Data {
    #[serde(skip_serializing)]
    pub settings: Settings,
    pub bookmarks: Vec<Entry>,
    pub bookmark_icons_only: std::collections::HashSet<String>,
    pub history: Vec<Visit>,
    pub closed_tabs: Vec<Entry>,
    pub session: Vec<(Entry, bool)>,
    pub session_active: usize,
}

#[derive(Clone)]
pub struct Storage {
    file: PathBuf,
}

impl Storage {
    pub fn open() -> io::Result<Self> {
        let folder = dirs::data_local_dir()
            .ok_or_else(|| io::Error::other("LOCALAPPDATA недоступна"))?
            .join("Silent");
        if let Some(legacy) = dirs::config_dir().map(|folder| folder.join("silent")) {
            for name in ["browser.json", "config.json"] {
                let destination = folder.join(name);
                if !destination.exists() {
                    match fs::read(legacy.join(name)) {
                        Ok(bytes) => {
                            let file = Self::stage(&destination, &bytes)?;
                            if let Err(error) = file.persist_noclobber(&destination) {
                                if error.error.kind() != io::ErrorKind::AlreadyExists {
                                    return Err(error.into());
                                }
                            }
                        }
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        fs::create_dir_all(&folder)?;
        Ok(Self {
            file: folder.join("browser.json"),
        })
    }

    pub fn load(&self) -> (Data, Option<String>) {
        let result = match fs::read(&self.file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Data::default()),
            Err(error) => Err(error),
        };
        match result {
            Ok(mut data) => {
                let warning = self.load_settings(&mut data);
                (data, warning)
            }
            Err(error) => {
                let backup = self
                    .file
                    .with_file_name(format!("browser-invalid-{}.json", timestamp()));
                let message = match fs::copy(&self.file, &backup) {
                    Ok(_) => format!(
                        "Ошибка чтения данных. Копия сохранена в {}. {error}",
                        backup.display()
                    ),
                    Err(_) => format!("Ошибка чтения данных. {error}"),
                };
                (Data::default(), Some(message))
            }
        }
    }

    fn load_settings(&self, data: &mut Data) -> Option<String> {
        let config = self.file.with_file_name("config.json");
        match fs::read(&config) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(settings) => data.settings = settings,
                Err(error) => return Some(format!("Ошибка чтения настроек: {error}")),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Some(format!("Ошибка чтения настроек: {error}")),
        }
        None
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(settings).map_err(io::Error::other)?;
        Self::write(&self.file.with_file_name("config.json"), &bytes)
    }

    pub fn save(&self, data: &Data) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(data).map_err(io::Error::other)?;
        Self::write(&self.file, &bytes)
    }

    fn write(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
        Self::stage(path, bytes)?.persist(path)?;
        Ok(())
    }

    fn stage(path: &std::path::Path, bytes: &[u8]) -> io::Result<tempfile::NamedTempFile> {
        use std::io::Write;
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("Нет каталога для записи"))?;
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        Ok(file)
    }
}

pub enum WriteRequest {
    Settings(Settings),
    Data(Box<Data>),
    Finish,
}

pub struct Writer {
    sender: std::sync::mpsc::Sender<WriteRequest>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Writer {
    pub fn new(
        storage: Storage,
        events: winit::event_loop::EventLoopProxy<crate::browser::Event>,
    ) -> Self {
        use std::sync::mpsc::{self, RecvTimeoutError};
        use std::time::{Duration, Instant};
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            while let Ok(mut request) = receiver.recv() {
                let mut settings = None;
                let mut data = None;
                let mut stop = false;
                let hard_deadline = Instant::now() + Duration::from_secs(1);
                loop {
                    match request {
                        WriteRequest::Settings(value) => settings = Some(value),
                        WriteRequest::Data(value) => data = Some(value),
                        WriteRequest::Finish => {
                            stop = true;
                            break;
                        }
                    }
                    let remaining = hard_deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    match receiver.recv_timeout(remaining.min(Duration::from_millis(200))) {
                        Ok(next) => request = next,
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => {
                            stop = true;
                            break;
                        }
                    }
                }
                let writes = [
                    settings.as_ref().map(|value| storage.save_settings(value)),
                    data.as_deref().map(|value| storage.save(value)),
                ];
                for error in writes.into_iter().flatten().filter_map(Result::err) {
                    let _ = events.send_event(crate::browser::Event::StorageError(format!(
                        "Ошибка сохранения: {error}"
                    )));
                }
                if stop {
                    break;
                }
            }
        });
        Self {
            sender,
            thread: Some(thread),
        }
    }

    pub fn enqueue(&self, request: WriteRequest) -> bool {
        self.sender.send(request).is_ok()
    }

    pub fn finish(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.enqueue(WriteRequest::Finish);
            let _ = thread.join();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.finish();
    }
}

pub fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

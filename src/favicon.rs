use crate::browser::Event;
use egui::{ColorImage, TextureHandle};
use image::{DynamicImage, ImageFormat, ImageReader};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};
use winit::event_loop::EventLoopProxy;

pub const MAX_ICON_BYTES: usize = 512 * 1024;
const MAX_DIMENSION: u32 = 1024;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
pub const IPC_MAX_BYTES: usize = 256 * 1024;

pub fn ipc_png(payload: &str) -> Option<Vec<u8>> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    if payload.len() > IPC_MAX_BYTES {
        return None;
    }
    let encoded = payload.strip_prefix("data:image/png;base64,")?;
    let bytes = STANDARD.decode(encoded).ok()?;
    (bytes.starts_with(PNG_SIGNATURE) && bounded_png_dimensions(&bytes)).then_some(bytes)
}

fn bounded_png_dimensions(bytes: &[u8]) -> bool {
    let Some(header) = bytes.get(8..24) else {
        return false;
    };
    if &header[..8] != b"\0\0\0\x0dIHDR" {
        return false;
    }
    header[8..]
        .chunks_exact(4)
        .all(|b| (1..=MAX_DIMENSION).contains(&u32::from_be_bytes(b.try_into().unwrap())))
}

enum Job {
    Lookup(String, url::Url, bool),
    Capture(String, Vec<u8>, bool),
}

#[derive(Default)]
pub struct Favicons {
    sender: Option<mpsc::SyncSender<Job>>,
    pending: HashSet<String>,
    ready: VecDeque<(String, ColorImage)>,
    textures: HashMap<String, (TextureHandle, Instant, bool)>,
    retry: HashMap<String, Instant>,
}
impl Favicons {
    pub fn connect(&mut self, events: EventLoopProxy<Event>) {
        let (tx, rx) = mpsc::sync_channel(128);
        self.sender = Some(tx);
        std::thread::spawn(move || {
            let cache = dirs::data_local_dir().map(|p| p.join("Silent/favicons"));
            let mut page_icons = HashSet::new();
            if let Some(dir) = cache.as_deref() {
                expire_icons(
                    dir,
                    "icon-cache-2026-11-v1",
                    &[
                        "mail.google.com",
                        "telegram.org",
                        "www.telegram.org",
                        "t.me",
                        "web.telegram.org",
                    ],
                );
                expire_icons(
                    dir,
                    "brand-icons-2026-11-v3",
                    &[
                        "youtube.com",
                        "www.youtube.com",
                        "mail.google.com",
                        "gmail.com",
                        "www.gmail.com",
                        "pinterest.com",
                        "ru.pinterest.com",
                        "www.pinterest.com",
                    ],
                );
            }
            let agent = native_tls::TlsConnector::new().ok().map(|tls| {
                ureq::AgentBuilder::new()
                    .tls_connector(std::sync::Arc::new(tls))
                    .redirects(3)
                    .timeout(Duration::from_secs(5))
                    .build()
            });
            let local_agent = local_agent();
            while let Ok(job) = rx.recv() {
                let (host, image) = match job {
                    Job::Lookup(host, page, refresh) => {
                        if refresh {
                            page_icons.remove(&host);
                            if let Some(path) = cache_path(&host, cache.as_deref()) {
                                let _ = std::fs::remove_file(path);
                            }
                        }
                        let image = if pinned_brand_icon(&host).is_none()
                            && is_local(&page)
                            && page.username().is_empty()
                            && page.password().is_none()
                        {
                            read_cache(&host, cache.as_deref())
                                .or_else(|| {
                                    local_icon(&page, &local_agent)
                                        .map(|icon| cache_icon(&host, cache.as_deref(), icon))
                                })
                                .map(normalized)
                                .map(to_color_image)
                        } else {
                            load(&host, cache.as_deref(), agent.as_ref())
                        };
                        (host, image)
                    }
                    Job::Capture(host, bytes, from_page) => {
                        if (pinned_brand_icon(&host).is_some()
                            && !(is_pinterest(&host) && from_page))
                            || (!from_page && page_icons.contains(&host))
                        {
                            continue;
                        }
                        let Some(icon) = decode(&bytes) else {
                            continue;
                        };
                        if from_page {
                            page_icons.insert(host.clone());
                        }
                        let image = to_color_image(cache_icon(&host, cache.as_deref(), icon));
                        (host, Some(image))
                    }
                };
                if events.send_event(Event::Favicon(host, image)).is_err() {
                    break;
                }
            }
        });
    }
    pub fn lookup(&mut self, page: &url::Url, title: &str) -> Option<(egui::TextureId, bool)> {
        let host = bookmark_icon_host(page, title)?;
        let now = Instant::now();
        if let Some((texture, used, pale)) = self.textures.get_mut(host) {
            *used = now;
            return Some((texture.id(), *pale));
        }
        if !self.pending.contains(host) && self.retry.get(host).is_none_or(|t| *t <= now) {
            if self.sender.as_ref().is_some_and(|tx| {
                let mut page = page.clone();
                page.set_query(None);
                page.set_fragment(None);
                tx.try_send(Job::Lookup(host.to_owned(), page, false))
                    .is_ok()
            }) {
                self.pending.insert(host.to_owned());
            }
        }
        None
    }
    pub fn refresh(&mut self, url: &str) {
        let Ok(mut page) = url::Url::parse(url) else {
            return;
        };
        let Some(host) = bookmark_icon_host(&page, "").map(str::to_owned) else {
            return;
        };
        page.set_query(None);
        page.set_fragment(None);
        if self
            .sender
            .as_ref()
            .is_some_and(|tx| tx.try_send(Job::Lookup(host.clone(), page, true)).is_ok())
        {
            self.pending.insert(host.clone());
            self.retry.remove(&host);
        }
    }
    pub fn share_worker(&mut self, other: &Self) {
        self.sender = other.sender.clone();
    }
    pub fn capture(&self, host: String, bytes: Vec<u8>, from_page: bool) {
        if let Some(sender) = &self.sender {
            let _ = sender.try_send(Job::Capture(host, bytes, from_page));
        }
    }
    pub fn receive(&mut self, host: String, image: Option<ColorImage>) {
        if let Some(image) = image {
            if let Some(entry) = self.ready.iter_mut().find(|(key, _)| key == &host) {
                entry.1 = image;
            } else {
                if self.ready.len() >= 128 {
                    if let Some((dropped, _)) = self.ready.pop_front() {
                        self.pending.remove(&dropped);
                    }
                }
                self.ready.push_back((host, image));
            }
        } else if !self.ready.iter().any(|(key, _)| key == &host) {
            self.pending.remove(&host);
            self.retry.retain(|_, t| *t > Instant::now());
            self.retry
                .insert(host, Instant::now() + Duration::from_secs(300));
        }
    }

    pub fn upload_ready(&mut self, ctx: &egui::Context) {
        for _ in 0..2 {
            let Some((host, image)) = self.ready.pop_front() else {
                break;
            };
            self.finish(ctx, host, Some(image));
        }
        if !self.ready.is_empty() {
            ctx.request_repaint();
        }
    }

    fn finish(&mut self, ctx: &egui::Context, host: String, image: Option<ColorImage>) {
        self.pending.remove(&host);
        if let Some(image) = image {
            if self.textures.len() >= 128 {
                if let Some(key) = self
                    .textures
                    .iter()
                    .min_by_key(|(_, (_, used, _))| *used)
                    .map(|(key, _)| key.clone())
                {
                    self.textures.remove(&key);
                }
            }
            self.retry.remove(&host);
            let mut visible = 0;
            let mut bright = 0;
            for pixel in image.pixels.iter().filter(|p| p.a() >= 96) {
                visible += 1;
                let [r, g, b, _] = pixel.to_srgba_unmultiplied();
                if r.min(g).min(b) >= 210 { bright += 1; }
            }
            let pale = visible > 0 && bright * 10 >= visible * 9;
            self.textures.insert(
                host.clone(),
                (
                    ctx.load_texture(host, image, egui::TextureOptions::LINEAR),
                    Instant::now(),
                    pale,
                ),
            );
        } else {
            self.retry.retain(|_, t| *t > Instant::now());
            self.retry
                .insert(host, Instant::now() + Duration::from_secs(300));
        }
    }
}
pub fn icon_host(page: &url::Url) -> Option<&str> {
    matches!(page.scheme(), "http" | "https")
        .then(|| page.host_str())
        .flatten()
}
fn is_pinterest(host: &str) -> bool {
    matches!(
        host,
        "pinterest.com" | "ru.pinterest.com" | "www.pinterest.com"
    )
}

fn bookmark_icon_host<'a>(page: &'a url::Url, title: &str) -> Option<&'a str> {
    let host = icon_host(page)?;
    if title.trim().eq_ignore_ascii_case("gmail")
        || matches!(host, "gmail.com" | "www.gmail.com")
        || page
            .path_segments()
            .is_some_and(|mut parts| parts.any(|part| part.eq_ignore_ascii_case("gmail")))
    {
        return Some("mail.google.com");
    }
    if title.trim().eq_ignore_ascii_case("pinterest") && !is_pinterest(host) {
        return Some("pinterest.com");
    }
    Some(host)
}

pub fn is_local(page: &url::Url) -> bool {
    if !matches!(page.scheme(), "http" | "https") {
        return false;
    }
    match page.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00,
        Some(url::Host::Domain(domain)) => {
            !domain.contains('.')
                || [".local", ".localhost", ".lan", ".internal", ".home.arpa"]
                    .iter()
                    .any(|suffix| domain.ends_with(suffix))
        }
        None => false,
    }
}

fn local_agent() -> ureq::Agent {
    let mut builder = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .timeout(Duration::from_secs(3));
    if let Ok(tls) = native_tls::TlsConnector::new() {
        builder = builder.tls_connector(std::sync::Arc::new(tls));
    }
    builder.build()
}

fn local_icon(page: &url::Url, agent: &ureq::Agent) -> Option<DynamicImage> {
    let mut candidates = Vec::new();
    let root = page.join("/").ok()?;
    // Some routers serve their login page, including its icon links, with 401 or 403.
    let document_response = match agent.get(root.as_str()).call() {
        Ok(response) | Err(ureq::Error::Status(401 | 403, response)) => Some(response),
        Err(_) => None,
    };
    if let Some(response) = document_response {
        let mut html = Vec::new();
        if response
            .into_reader()
            .take(256 * 1024)
            .read_to_end(&mut html)
            .is_ok()
        {
            let document = scraper::Html::parse_document(&String::from_utf8_lossy(&html));
            let selector = scraper::Selector::parse("link[rel][href]").expect("valid selector");
            candidates.extend(
                document
                    .select(&selector)
                    .filter(|link| {
                        link.attr("rel").is_some_and(|rel| {
                            rel.split_ascii_whitespace()
                                .any(|part| part.eq_ignore_ascii_case("icon"))
                        })
                    })
                    .filter_map(|link| root.join(link.attr("href")?).ok())
                    .filter(|icon| {
                        icon.origin() == page.origin()
                            && icon.username().is_empty()
                            && icon.password().is_none()
                    })
                    .take(8),
            );
        }
    }
    candidates.extend(page.join("/favicon.ico"));
    candidates
        .into_iter()
        .find_map(|icon| fetch_icon(agent, icon.as_str()))
}

fn fetch_icon(agent: &ureq::Agent, url: &str) -> Option<DynamicImage> {
    let response = agent.get(url).call().ok()?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_ICON_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_ICON_BYTES)
        .then(|| decode(&bytes))
        .flatten()
}

fn public_domain(s: &str) -> bool {
    s.contains('.')
        && !s.ends_with('.')
        && !s.ends_with(".local")
        && !s.ends_with(".localhost")
        && s.parse::<std::net::IpAddr>().is_err()
        && s.len() < 245
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}
fn best_ico_frame(data: &[u8]) -> Option<Vec<u8>> {
    let count = usize::from(u16::from_le_bytes(data.get(4..6)?.try_into().ok()?));
    let directory_end = 6 + count * 16;
    let best = data
        .get(6..directory_end)?
        .chunks_exact(16)
        .filter_map(|entry| {
            let size = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
            let offset = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
            if offset < directory_end {
                return None;
            }
            let bytes = data.get(offset..offset.checked_add(size)?)?;
            let dimension = |n: u8| if n == 0 { 256_u32 } else { u32::from(n) };
            let area = dimension(entry[0]) * dimension(entry[1]);
            Some((
                (area, u16::from_le_bytes([entry[6], entry[7]])),
                entry,
                bytes,
            ))
        })
        .max_by_key(|(quality, _, _)| *quality)?;
    if best.2.starts_with(PNG_SIGNATURE) {
        if !bounded_png_dimensions(best.2) {
            return None;
        }
    } else {
        // ICO DIB height includes the XOR and AND masks for the selected frame.
        let header = best.2.get(..12)?;
        if u32::from_le_bytes(header[..4].try_into().ok()?) < 40 {
            return None;
        }
        let width = i32::from_le_bytes(header[4..8].try_into().ok()?);
        let height = i32::from_le_bytes(header[8..12].try_into().ok()?);
        if !(1..=MAX_DIMENSION as i32).contains(&width)
            || height == 0
            || height.unsigned_abs() > MAX_DIMENSION * 2
        {
            return None;
        }
    }
    let mut ico = Vec::with_capacity(22 + best.2.len());
    ico.extend_from_slice(b"\0\0\x01\0\x01\0");
    ico.extend_from_slice(&best.1[..12]);
    ico.extend_from_slice(&22_u32.to_le_bytes());
    ico.extend_from_slice(best.2);
    Some(ico)
}

fn decode(data: &[u8]) -> Option<DynamicImage> {
    if data.len() > MAX_ICON_BYTES {
        return None;
    }
    let selected;
    let (bytes, format) = if data.starts_with(PNG_SIGNATURE) && bounded_png_dimensions(data) {
        (data, ImageFormat::Png)
    } else if data.starts_with(b"\0\0\x01\0") {
        selected = best_ico_frame(data)?;
        (selected.as_slice(), ImageFormat::Ico)
    } else {
        return None;
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(8 << 20);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    (image.width() <= MAX_DIMENSION && image.height() <= MAX_DIMENSION).then_some(image)
}

fn safe_cache_dir(dir: &Path) -> Option<PathBuf> {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    std::fs::create_dir_all(dir).ok()?;
    let meta = std::fs::symlink_metadata(dir).ok()?;
    if !meta.is_dir() || meta.file_attributes() & REPARSE_POINT != 0 {
        return None;
    }
    if std::fs::symlink_metadata(dir.parent()?)
        .ok()?
        .file_attributes()
        & REPARSE_POINT
        != 0
    {
        return None;
    }
    let canonical = dir.canonicalize().ok()?;
    if Some(canonical.parent()?) != dir.parent()?.canonicalize().ok().as_deref() {
        return None;
    }
    Some(canonical)
}

fn cache_path(host: &str, dir: Option<&Path>) -> Option<PathBuf> {
    if host.is_empty()
        || host.len() > 245
        || host.contains("..")
        || host.starts_with('.')
        || host.ends_with('.')
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    {
        return None;
    }
    let stem = host.split('.').next()?.to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
    {
        return None;
    }
    let dir = safe_cache_dir(dir?)?;
    let path = dir.join(format!("{host}.png"));
    if path.parent() != Some(dir.as_path()) {
        return None;
    }
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        use std::os::windows::fs::MetadataExt;
        if !meta.is_file() || meta.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    Some(path)
}

fn read_cache(host: &str, dir: Option<&Path>) -> Option<DynamicImage> {
    let mut bytes = Vec::new();
    std::fs::File::open(cache_path(host, dir)?)
        .ok()?
        .take(MAX_ICON_BYTES as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    decode(&bytes)
}

fn expire_icons(dir: &Path, version: &str, hosts: &[&str]) {
    let Some(dir) = safe_cache_dir(dir) else {
        return;
    };
    let marker = dir.join(version);
    if marker.is_file() {
        return;
    }
    for host in hosts {
        let Some(path) = cache_path(host, Some(&dir)) else {
            return;
        };
        if let Err(error) = std::fs::remove_file(path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                return;
            }
        }
    }
    let _ = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(marker);
}

fn normalized(image: DynamicImage) -> DynamicImage {
    const TEXTURE_SIZE: u32 = 64;

    let image = image.into_rgba8();
    let (mut left, mut top, mut right, mut bottom) = (image.width(), image.height(), 0, 0);
    for (x, y, _) in image
        .enumerate_pixels()
        .filter(|(_, _, pixel)| pixel.0[3] > 8)
    {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + 1);
        bottom = bottom.max(y + 1);
    }
    if right <= left || bottom <= top {
        return DynamicImage::ImageRgba8(image::RgbaImage::new(TEXTURE_SIZE, TEXTURE_SIZE));
    }
    let (width, height) = (right - left, bottom - top);
    if image.dimensions() == (TEXTURE_SIZE, TEXTURE_SIZE)
        && width.max(height) == TEXTURE_SIZE
        && left == (TEXTURE_SIZE - width) / 2
        && top == (TEXTURE_SIZE - height) / 2
    {
        return DynamicImage::ImageRgba8(image);
    }
    let cropped = image::imageops::crop_imm(&image, left, top, width, height).to_image();
    let scale = TEXTURE_SIZE as f32 / width.max(height) as f32;
    let target = |axis| ((axis as f32 * scale).round() as u32).clamp(1, TEXTURE_SIZE);
    let resized = image::imageops::resize(
        &cropped,
        target(width),
        target(height),
        image::imageops::FilterType::Lanczos3,
    );
    let mut square = image::RgbaImage::new(TEXTURE_SIZE, TEXTURE_SIZE);
    image::imageops::replace(
        &mut square,
        &resized,
        i64::from((TEXTURE_SIZE - resized.width()) / 2),
        i64::from((TEXTURE_SIZE - resized.height()) / 2),
    );
    DynamicImage::ImageRgba8(square)
}

fn cache_icon(host: &str, dir: Option<&Path>, icon: DynamicImage) -> DynamicImage {
    let mut icon = normalized(icon).into_rgba8();
    if is_pinterest(host) {
        let mut background = image::RgbaImage::new(64, 64);
        for (x, y, pixel) in background.enumerate_pixels_mut() {
            let distance = (x as f32 - 31.5).hypot(y as f32 - 31.5);
            let alpha = ((64. * 0.36 + 0.5 - distance).clamp(0., 1.) * 255.).round() as u8;
            *pixel = image::Rgba([255, 255, 255, alpha]);
        }
        image::imageops::overlay(&mut background, &icon, 0, 0);
        icon = background;
    }
    let icon = DynamicImage::ImageRgba8(icon);
    if let Some(path) = cache_path(host, dir) {
        if let Some(parent) = path.parent().filter(|p| std::fs::create_dir_all(p).is_ok()) {
            if let Ok(mut file) = tempfile::NamedTempFile::new_in(parent) {
                if icon.write_to(file.as_file_mut(), ImageFormat::Png).is_ok() {
                    let _ = file.persist(path);
                }
            }
        }
    }
    icon
}

fn pinned_brand_icon(host: &str) -> Option<&'static str> {
    match host {
        "mail.google.com" => {
            Some("https://www.gstatic.com/images/branding/product/2x/gmail_2020q4_48dp.png")
        }
        "youtube.com" | "www.youtube.com" => {
            Some("https://www.google.com/s2/favicons?domain=www.youtube.com&sz=128")
        }
        "pinterest.com" | "ru.pinterest.com" | "www.pinterest.com" => {
            Some("https://s.pinimg.com/webapp/logo_transparent_144x144-3da7a67b.png")
        }
        _ => None,
    }
}

fn load(host: &str, dir: Option<&Path>, agent: Option<&ureq::Agent>) -> Option<ColorImage> {
    if let Some(icon) = read_cache(host, dir) {
        return Some(to_color_image(normalized(icon)));
    }
    if !public_domain(host) {
        return None;
    }
    let agent = agent?;
    if let Some(url) = pinned_brand_icon(host) {
        let icon = fetch_icon(agent, url).or_else(|| {
            is_pinterest(host)
                .then(|| {
                    fetch_icon(
                        agent,
                        "https://s.pinimg.com/webapp/favicon_48x48-7470a30d.png",
                    )
                })
                .flatten()
        })?;
        return Some(to_color_image(cache_icon(host, dir, icon)));
    }
    let branded_icon = match host {
        "github.com" | "www.github.com" => {
            Some("https://github.githubassets.com/favicons/favicon-dark.png")
        }
        "docs.google.com" => {
            Some("https://ssl.gstatic.com/images/branding/product/1x/docs_2020q4_48dp.png")
        }
        "drive.google.com" => {
            Some("https://ssl.gstatic.com/images/branding/product/1x/drive_2020q4_48dp.png")
        }
        _ => None,
    };
    let icon = branded_icon
        .and_then(|url| fetch_icon(agent, url))
        .or_else(|| {
            fetch_icon(
                agent,
                &format!("https://www.google.com/s2/favicons?domain={host}&sz=64"),
            )
        })
        .or_else(|| {
            fetch_icon(
                agent,
                &format!("https://icons.duckduckgo.com/ip3/{host}.ico"),
            )
        })?;
    Some(to_color_image(cache_icon(host, dir, icon)))
}

fn to_color_image(image: DynamicImage) -> ColorImage {
    let image = image.into_rgba8();
    ColorImage::from_rgba_unmultiplied([64, 64], image.as_raw())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bookmark_aliases_point_to_brand_assets() {
        assert_eq!(
            bookmark_icon_host(
                &url::Url::parse("https://google.com/gmail/about/").unwrap(),
                ""
            ),
            Some("mail.google.com")
        );
        assert_eq!(
            bookmark_icon_host(&url::Url::parse("https://example.org/").unwrap(), "Gmail"),
            Some("mail.google.com")
        );
        assert_eq!(
            bookmark_icon_host(
                &url::Url::parse("https://ru.pinterest.com/").unwrap(),
                "Pinterest"
            ),
            Some("ru.pinterest.com")
        );
    }

    #[test]
    #[ignore = "requires official Pinterest and Gmail icon assets"]
    fn official_icons_keep_the_correct_host_and_brand_colors() {
        let dir = tempfile::tempdir().unwrap();
        let agent = ureq::AgentBuilder::new()
            .tls_connector(std::sync::Arc::new(
                native_tls::TlsConnector::new().unwrap(),
            ))
            .redirects(3)
            .timeout(Duration::from_secs(5))
            .build();
        for host in [
            "mail.google.com",
            "pinterest.com",
            "ru.pinterest.com",
            "www.youtube.com",
        ] {
            let icon = load(host, Some(dir.path()), Some(&agent))
                .unwrap_or_else(|| panic!("No icon for {host}"));
            assert_eq!(icon.size, [64, 64]);
            assert!(dir.path().join(format!("{host}.png")).is_file());
            assert!(icon
                .pixels
                .iter()
                .any(|p| p.a() > 240 && p.r() > 165 && p.g() < 100));
            if host.ends_with("pinterest.com") {
                assert!(icon
                    .pixels
                    .iter()
                    .any(|p| p.a() > 240 && p.r() > 235 && p.g() > 235 && p.b() > 235));
            }
        }
    }

    #[test]
    fn trim_centers_wide_content_without_stretching() {
        let mut source = image::RgbaImage::new(64, 64);
        source.put_pixel(0, 0, image::Rgba([255, 255, 255, 8]));
        for y in 20..30 {
            for x in 5..25 {
                source.put_pixel(x, y, image::Rgba([245, 20, 65, 255]));
            }
        }
        let result = normalized(DynamicImage::ImageRgba8(source)).into_rgba8();
        let pixels = result
            .enumerate_pixels()
            .filter(|(_, _, pixel)| pixel.0[3] > 8)
            .collect::<Vec<_>>();
        assert_eq!(pixels.iter().map(|p| p.0).min(), Some(0));
        assert_eq!(pixels.iter().map(|p| p.0).max(), Some(63));
        assert_eq!(pixels.iter().map(|p| p.1).min(), Some(16));
        assert_eq!(pixels.iter().map(|p| p.1).max(), Some(47));
        assert_eq!(result.get_pixel(32, 32).0, [245, 20, 65, 255]);
    }

    #[test]
    fn rejects_unsafe_icon_filenames_and_oversize_png_headers() {
        let dir = tempfile::tempdir().unwrap();
        for host in [
            "..",
            "a..b",
            "../escape",
            "a\\b",
            "a:b",
            "CON",
            "nul.example",
            "LPT1",
        ] {
            assert!(cache_path(host, Some(dir.path())).is_none(), "{host}");
        }
        assert!(cache_path("mail.google.com", Some(dir.path())).is_some());
        assert!(ipc_png("data:image/svg+xml;base64,PHN2Zz4=").is_none());
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&1025_u32.to_be_bytes());
        png.extend_from_slice(&64_u32.to_be_bytes());
        assert!(decode(&png).is_none());
    }

    #[test]
    fn ico_directory_prefers_largest_frame() {
        let mut bytes = b"\0\0\x01\0\x02\0".to_vec();
        let mut frames = Vec::new();
        let mut offset = 38_u32;
        for (size, color) in [(16, [200, 40, 40, 255]), (64, [40, 90, 210, 255])] {
            let mut png = Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(size, size, image::Rgba(color))
                .write_to(&mut png, ImageFormat::Png)
                .unwrap();
            let png = png.into_inner();
            bytes.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
            bytes.extend((png.len() as u32).to_le_bytes());
            bytes.extend(offset.to_le_bytes());
            offset += png.len() as u32;
            frames.extend(png);
        }
        bytes.extend(frames);
        let image = decode(&bytes).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (64, 64));
        assert_eq!(image.get_pixel(32, 32).0, [40, 90, 210, 255]);
    }

    #[test]
    fn separate_subdomains_and_private_hosts_use_distinct_pngs() {
        let dir = tempfile::tempdir().unwrap();
        for (host, rgb) in [
            ("mail.google.com", [230, 42, 57]),
            ("docs.google.com", [36, 115, 233]),
            ("drive.google.com", [18, 156, 88]),
            ("192.168.2.1", [42, 185, 226]),
        ] {
            let page = url::Url::parse(&format!("https://{host}/test")).unwrap();
            assert_eq!(icon_host(&page), Some(host));
            let image =
                image::RgbaImage::from_pixel(48, 48, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
            cache_icon(host, Some(dir.path()), DynamicImage::ImageRgba8(image));
            let cached = load(host, Some(dir.path()), None).unwrap();
            assert_eq!(cached.size, [64, 64]);
            assert_eq!(
                cached.pixels[32 * 64 + 32],
                egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2])
            );
        }
    }
    #[test]
    #[ignore = "requires SILENT_LOCAL_ICON_PAGE"]
    fn loads_local_declared_icon() {
        let page = url::Url::parse(&std::env::var("SILENT_LOCAL_ICON_PAGE").unwrap()).unwrap();
        let agent = local_agent();
        let icon = local_icon(&page, &agent).expect("declared icon");
        assert!(icon.width() > 0);
    }
    #[test]
    fn cache_preserves_site_colors() {
        let dir = tempfile::tempdir().unwrap();
        image::RgbaImage::from_pixel(32, 32, image::Rgba([245, 20, 65, 255]))
            .save(dir.path().join("example.org.png"))
            .unwrap();
        let icon = load("example.org", Some(dir.path()), None).unwrap();
        assert_eq!(icon.size, [64, 64]);
        assert_eq!(icon.pixels[0].a(), 255);
        assert_eq!(
            icon.pixels[32 * 64 + 32],
            egui::Color32::from_rgb(245, 20, 65)
        );
    }
    #[test]
    #[ignore = "requires access to a public favicon provider"]
    fn network_then_offline_cache() {
        let dir = tempfile::tempdir().unwrap();
        let tls = native_tls::TlsConnector::new().unwrap();
        let agent = ureq::AgentBuilder::new()
            .tls_connector(std::sync::Arc::new(tls))
            .timeout(Duration::from_secs(10))
            .build();
        let online = load("rust-lang.org", Some(dir.path()), Some(&agent)).unwrap();
        let offline = load("rust-lang.org", Some(dir.path()), None).unwrap();
        assert_eq!(online.pixels, offline.pixels);
    }
}

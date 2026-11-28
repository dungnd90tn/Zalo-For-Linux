//! Bounded GPU presentation cache. Decoding/downloads are delegated to app::media.
use crate::app::download::{DownloadEvent, DownloadFailure, FileDownloader, Progress};
use crate::app::media::{
    MediaEvent, MediaFailure, MediaKey, MediaLoader, OriginalEvent, OriginalLoader,
    MAX_ORIGINAL_PIXELS, MAX_ORIGINAL_SIDE, MAX_THUMBNAIL_SIDE,
};
use eframe::egui;
use lru::LruCache;
use std::{
    num::NonZeroUsize,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
const TEXTURES: usize = 32;
const BYTES: usize = 16 * 1024 * 1024;
const STATES: usize = 64;
const RETRY: Duration = Duration::from_secs(30);
struct Texture {
    handle: egui::TextureHandle,
    bytes: usize,
}
enum State {
    Pending,
    Failed { at: Instant, reason: MediaFailure },
    Deferred { until: Instant },
}
enum Download {
    Running(Arc<Progress>),
    Saved(PathBuf),
    Failed(DownloadFailure),
}
/// What a file card shows; owned so the cache is not borrowed while drawing.
pub(super) enum DownloadView {
    Idle,
    Running { received: u64, total: Option<u64> },
    Saved(PathBuf),
    Failed(DownloadFailure),
}
pub(super) enum Presentation {
    Image(egui::TextureHandle),
    Loading,
    Unavailable(String),
}
pub(super) enum OriginalView {
    Idle,
    Loading,
    Failed(MediaFailure),
    Image(egui::TextureHandle),
}
struct Original {
    key: MediaKey,
    generation: u64,
    request_id: u64,
    view: OriginalView,
}
pub(super) struct Viewer {
    pub key: MediaKey,
    pub caption: String,
    pub original_url: Option<String>,
}
pub(crate) struct MediaCache {
    account: Option<String>,
    scope: Option<(String, u64)>,
    loader: Option<MediaLoader>,
    startup_retry: Option<Instant>,
    textures: LruCache<MediaKey, Texture>,
    states: LruCache<MediaKey, State>,
    downloader: Option<FileDownloader>,
    downloads: LruCache<MediaKey, Download>,
    bytes: usize,
    original: Option<Original>,
    original_loader: Option<OriginalLoader>,
    original_serial: u64,
    pub(super) original_pixels: bool,
    pub(super) viewer: Option<Viewer>,
    pub(in crate::ui) voice: crate::ui::voice::Playback,
    #[cfg(test)]
    fixture_only: bool,
}
impl Default for MediaCache {
    fn default() -> Self {
        Self {
            account: None,
            scope: None,
            loader: None,
            startup_retry: None,
            textures: LruCache::new(NonZeroUsize::new(TEXTURES).unwrap()),
            states: LruCache::new(NonZeroUsize::new(STATES).unwrap()),
            downloader: None,
            downloads: LruCache::new(NonZeroUsize::new(STATES).unwrap()),
            bytes: 0,
            original: None,
            original_loader: None,
            original_serial: 0,
            original_pixels: false,
            viewer: None,
            voice: Default::default(),
            #[cfg(test)]
            fixture_only: false,
        }
    }
}
impl MediaCache {
    pub(crate) fn forget_message(&mut self, account: &str, thread: &str, id: &str) {
        let matches = |key: &MediaKey| {
            key.account_id == account && key.thread_id == thread && key.message_id == id
        };
        if self
            .viewer
            .as_ref()
            .is_some_and(|viewer| matches(&viewer.key))
        {
            self.close_viewer();
        }
        self.voice.clear_message(account, thread, id);

        let keys: Vec<_> = self
            .textures
            .iter()
            .map(|(key, _)| key)
            .chain(self.states.iter().map(|(key, _)| key))
            .chain(self.downloads.iter().map(|(key, _)| key))
            .filter(|key| matches(key))
            .cloned()
            .collect();
        for key in keys {
            if let Some(texture) = self.textures.pop(&key) {
                self.bytes -= texture.bytes;
            }
            self.states.pop(&key);
            if let Some(Download::Running(progress)) = self.downloads.pop(&key) {
                progress.cancel();
            }
        }
    }

    pub fn scope(&mut self, account: &str, thread: &str, generation: u64) {
        if self.account.as_deref() != Some(account) {
            *self = Self::default();
            self.account = Some(account.into());
        }
        if self
            .scope
            .as_ref()
            .map(|(id, revision)| (id.as_str(), *revision))
            != Some((thread, generation))
        {
            self.loader = None;
            self.states.clear();
            self.close_viewer();
            self.voice.clear();
            self.startup_retry = None;
            self.scope = Some((thread.into(), generation));
        }
    }
    fn matches(&self, key: &MediaKey, generation: u64) -> bool {
        self.matches_scope(&key.account_id, &key.thread_id, generation)
    }
    pub(super) fn matches_scope(&self, account: &str, thread: &str, generation: u64) -> bool {
        self.account.as_deref() == Some(account)
            && self
                .scope
                .as_ref()
                .map(|(thread, revision)| (thread.as_str(), *revision))
                == Some((thread, generation))
    }
    pub(in crate::ui) fn has_viewer(&self) -> bool {
        self.viewer.is_some()
    }
    pub(super) fn visible(
        &mut self,
        ctx: &egui::Context,
        key: &MediaKey,
        generation: u64,
    ) -> Presentation {
        self.retire_closed_loader();
        if !self.matches(key, generation) {
            return Presentation::Unavailable("Ảnh không thuộc trang đang mở.".into());
        }
        if let Some(texture) = self.textures.get(key) {
            return Presentation::Image(texture.handle.clone());
        }
        match self.states.get(key) {
            Some(State::Pending) => return Presentation::Loading,
            Some(State::Failed { at, reason })
                if !matches!(reason, MediaFailure::Network | MediaFailure::Http(_))
                    || at.elapsed() < RETRY =>
            {
                if matches!(reason, MediaFailure::Network | MediaFailure::Http(_)) {
                    ctx.request_repaint_after(RETRY.saturating_sub(at.elapsed()));
                }
                return Presentation::Unavailable(reason.to_string());
            }
            Some(State::Deferred { until }) if Instant::now() < *until => {
                ctx.request_repaint_after(until.saturating_duration_since(Instant::now()));
                return Presentation::Loading;
            }
            _ => {}
        }
        #[cfg(test)]
        if self.fixture_only {
            return Presentation::Unavailable("Ảnh chưa có trong bộ kiểm thử.".into());
        }
        if self.loader.is_none() {
            if self.startup_retry.is_some_and(|at| at.elapsed() < RETRY) {
                return Presentation::Unavailable("Chưa mở được bộ tải ảnh.".into());
            }
            let repaint = ctx.clone();
            match MediaLoader::new(
                key.account_id.clone(),
                Arc::new(move || repaint.request_repaint()),
            ) {
                Ok(loader) => {
                    self.loader = Some(loader);
                    self.startup_retry = None;
                }
                Err(_) => {
                    self.startup_retry = Some(Instant::now());
                    ctx.request_repaint_after(RETRY);
                    return Presentation::Unavailable("Chưa mở được bộ tải ảnh.".into());
                }
            }
        }
        if self
            .loader
            .as_mut()
            .is_some_and(|loader| loader.request(key.clone(), generation))
        {
            self.states.put(key.clone(), State::Pending);
        } else {
            let delay = Duration::from_millis(250);
            self.states.put(
                key.clone(),
                State::Deferred {
                    until: Instant::now() + delay,
                },
            );
            ctx.request_repaint_after(delay);
        }
        Presentation::Loading
    }
    fn retire_closed_loader(&mut self) {
        if self.loader.as_ref().is_some_and(MediaLoader::is_closed) {
            self.loader = None;
            for (_, state) in self.states.iter_mut() {
                if matches!(state, State::Pending) {
                    *state = State::Failed {
                        at: Instant::now(),
                        reason: MediaFailure::Network,
                    };
                }
            }
        }
    }
    pub fn retry(&mut self, key: &MediaKey) {
        self.retire_closed_loader();
        self.states.pop(key);
        if let Some(loader) = &mut self.loader {
            loader.retry(key);
        }
        self.startup_retry = None;
    }
    pub fn poll(&mut self, ctx: &egui::Context, deadline: Instant, remaining: &mut usize) {
        if *remaining == 0 || Instant::now() >= deadline {
            return;
        }
        if let Some(event) = self
            .original_loader
            .as_mut()
            .and_then(OriginalLoader::try_event)
        {
            *remaining -= 1;
            self.apply_original(ctx, event);
            ctx.request_repaint();
            return;
        }
        if self
            .original_loader
            .as_ref()
            .is_some_and(OriginalLoader::is_closed)
        {
            self.original_loader = None;
            if let Some(original) = &mut self.original {
                if matches!(original.view, OriginalView::Loading) {
                    original.view = OriginalView::Failed(MediaFailure::Network);
                }
            }
        }
        self.retire_closed_downloader();
        if let Some(event) = self.downloader.as_mut().and_then(FileDownloader::try_event) {
            *remaining -= 1;
            let key = match &event {
                DownloadEvent::Done { key, .. } | DownloadEvent::Failed { key, .. } => key,
            };
            if matches!(self.downloads.peek(key), Some(Download::Running(_))) {
                self.apply_download(event);
            }
            ctx.request_repaint();
            return;
        }
        let Some(event) = self.loader.as_mut().and_then(MediaLoader::try_event) else {
            return;
        };
        *remaining -= 1;
        let key = match &event {
            MediaEvent::Ready { key, .. } | MediaEvent::Failed { key, .. } => key,
        };
        if matches!(self.states.peek(key), Some(State::Pending)) {
            self.apply(ctx, event);
        }
        ctx.request_repaint();
    }
    pub(super) fn open_viewer(&mut self, viewer: Viewer) {
        self.close_viewer();
        self.viewer = Some(viewer);
    }
    pub(super) fn close_viewer(&mut self) {
        self.cancel_original();
        self.viewer = None;
    }
    pub(super) fn cancel_original(&mut self) {
        self.original_loader = None;
        self.original = None;
        self.original_pixels = false;
    }
    pub(super) fn original_view(&self) -> OriginalView {
        match self.original.as_ref().map(|original| &original.view) {
            None | Some(OriginalView::Idle) => OriginalView::Idle,
            Some(OriginalView::Loading) => OriginalView::Loading,
            Some(OriginalView::Failed(reason)) => OriginalView::Failed(*reason),
            Some(OriginalView::Image(texture)) => OriginalView::Image(texture.clone()),
        }
    }
    /// An original is loaded only after explicit action in the matching viewer.
    pub(super) fn start_original(&mut self, ctx: &egui::Context) {
        let Some(viewer) = self.viewer.as_ref() else {
            return;
        };
        let Some(url) = viewer
            .original_url
            .as_deref()
            .filter(|url| crate::app::media::thumbnail_url(url).is_ok())
        else {
            return;
        };
        let Some((_, generation)) = self.scope.as_ref() else {
            return;
        };
        if !self.matches(&viewer.key, *generation) {
            return;
        }
        let key = MediaKey {
            url: url.into(),
            ..viewer.key.clone()
        };
        let generation = *generation;
        self.cancel_original();
        self.original_serial = self.original_serial.wrapping_add(1).max(1);
        let request_id = self.original_serial;
        self.original = Some(Original {
            key: key.clone(),
            generation,
            request_id,
            view: OriginalView::Loading,
        });
        #[cfg(test)]
        if self.fixture_only {
            return;
        }
        let repaint = ctx.clone();
        let loader = OriginalLoader::new(
            key.account_id.clone(),
            Arc::new(move || repaint.request_repaint()),
        );
        if let Ok(mut loader) = loader {
            if loader.start(key, generation, request_id) {
                self.original_loader = Some(loader);
                return;
            }
        }
        self.original.as_mut().unwrap().view = OriginalView::Failed(MediaFailure::Network);
    }
    fn apply_original(&mut self, ctx: &egui::Context, event: OriginalEvent) {
        let (key, generation, request_id) = match &event {
            OriginalEvent::Ready {
                key,
                generation,
                request_id,
                ..
            }
            | OriginalEvent::Failed {
                key,
                generation,
                request_id,
                ..
            } => (key, *generation, *request_id),
        };
        let viewer_matches = self.viewer.as_ref().is_some_and(|viewer| {
            viewer.key.account_id == key.account_id
                && viewer.key.thread_id == key.thread_id
                && viewer.key.message_id == key.message_id
                && viewer.original_url.as_deref() == Some(key.url.as_str())
        });
        if !self.matches(key, generation)
            || !viewer_matches
            || !self.original.as_ref().is_some_and(|original| {
                original.key == *key
                    && original.generation == generation
                    && original.request_id == request_id
                    && matches!(original.view, OriginalView::Loading)
            })
        {
            return;
        }
        self.original_loader = None;
        let view = match event {
            OriginalEvent::Failed { reason, .. } => OriginalView::Failed(reason),
            OriginalEvent::Ready {
                width,
                height,
                rgba,
                ..
            } => {
                let expected = (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|pixels| pixels.checked_mul(4));
                let max_texture = ctx.input(|input| input.max_texture_side);
                if width == 0
                    || height == 0
                    || width > MAX_ORIGINAL_SIDE
                    || height > MAX_ORIGINAL_SIDE
                    || width as usize > max_texture
                    || height as usize > max_texture
                    || u64::from(width) * u64::from(height) > MAX_ORIGINAL_PIXELS
                    || expected != Some(rgba.len())
                {
                    OriginalView::Failed(MediaFailure::Resource)
                } else {
                    OriginalView::Image(ctx.load_texture(
                        "zalo-media-original",
                        egui::ColorImage::from_rgba_unmultiplied(
                            [width as usize, height as usize],
                            &rgba,
                        ),
                        egui::TextureOptions::LINEAR,
                    ))
                }
            }
        };
        self.original.as_mut().unwrap().view = view;
    }
    pub(super) fn download_view(&mut self, key: &MediaKey) -> DownloadView {
        match self.downloads.get(key) {
            None => DownloadView::Idle,
            Some(Download::Running(progress)) => DownloadView::Running {
                received: progress.received(),
                total: progress.total(),
            },
            Some(Download::Saved(path)) => DownloadView::Saved(path.clone()),
            Some(Download::Failed(reason)) => DownloadView::Failed(*reason),
        }
    }
    /// Explicit user action only. A refused start (queue full, worker gone) is shown as a failure.
    pub(super) fn start_download(&mut self, ctx: &egui::Context, key: MediaKey, name: &str) {
        if self.account.as_deref() != Some(key.account_id.as_str())
            || !self
                .scope
                .as_ref()
                .is_some_and(|(thread, _)| thread == &key.thread_id)
        {
            return;
        }
        #[cfg(test)]
        if self.fixture_only {
            // Synthetic native-window fixtures must never download from a public CDN.
            self.downloads
                .put(key, Download::Failed(DownloadFailure::Network));
            return;
        }
        self.retire_closed_downloader();
        if self.downloader.is_none() {
            let repaint = ctx.clone();
            self.downloader = FileDownloader::new(
                key.account_id.clone(),
                Arc::new(move || repaint.request_repaint()),
            )
            .ok();
        }
        let started = self
            .downloader
            .as_mut()
            .and_then(|downloader| downloader.start(key.clone(), name));
        self.downloads.put(
            key,
            match started {
                Some(progress) => Download::Running(progress),
                None => Download::Failed(DownloadFailure::Network),
            },
        );
    }
    pub(super) fn cancel_download(&mut self, key: &MediaKey) {
        if let Some(Download::Running(progress)) = self.downloads.get(key) {
            progress.cancel();
        }
    }
    pub(super) fn forget_download(&mut self, key: &MediaKey) {
        self.downloads.pop(key);
    }
    pub(super) fn apply_download(&mut self, event: DownloadEvent) {
        let key = match &event {
            DownloadEvent::Done { key, .. } | DownloadEvent::Failed { key, .. } => key,
        };
        if self.account.as_deref() != Some(key.account_id.as_str()) {
            return;
        }
        match event {
            DownloadEvent::Done { key, path, .. } => {
                self.downloads.put(key, Download::Saved(path));
            }
            // A cancelled transfer returns to the button; any other failure keeps its reason.
            DownloadEvent::Failed {
                key,
                reason: DownloadFailure::Cancelled,
            } => {
                self.downloads.pop(&key);
            }
            DownloadEvent::Failed { key, reason } => {
                self.downloads.put(key, Download::Failed(reason));
            }
        }
    }
    fn retire_closed_downloader(&mut self) {
        if self
            .downloader
            .as_ref()
            .is_some_and(FileDownloader::is_closed)
        {
            self.downloader = None;
            for (_, download) in self.downloads.iter_mut() {
                if matches!(download, Download::Running(_)) {
                    *download = Download::Failed(DownloadFailure::Network);
                }
            }
        }
    }
    fn apply(&mut self, ctx: &egui::Context, event: MediaEvent) {
        match event {
            MediaEvent::Failed {
                key,
                generation,
                reason,
            } => {
                if self.matches(&key, generation) {
                    self.states.put(
                        key,
                        State::Failed {
                            at: Instant::now(),
                            reason,
                        },
                    );
                }
            }
            MediaEvent::Ready {
                key,
                generation,
                width,
                height,
                rgba,
            } => {
                if !self.matches(&key, generation) {
                    return;
                }
                let Some(bytes) = valid_bytes(width, height, rgba.len()) else {
                    self.states.put(
                        key,
                        State::Failed {
                            at: Instant::now(),
                            reason: MediaFailure::Resource,
                        },
                    );
                    return;
                };
                if let Some(old) = self.textures.pop(&key) {
                    self.bytes -= old.bytes;
                }
                while self.textures.len() >= TEXTURES || self.bytes.saturating_add(bytes) > BYTES {
                    let Some((_, old)) = self.textures.pop_lru() else {
                        break;
                    };
                    self.bytes -= old.bytes;
                }
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [width as usize, height as usize],
                    &rgba,
                );
                // Never put URL/account/message text into texture labels or diagnostics.
                let handle =
                    ctx.load_texture("zalo-media-thumbnail", image, egui::TextureOptions::LINEAR);
                self.textures.put(key.clone(), Texture { handle, bytes });
                self.states.pop(&key);
                self.bytes += bytes;
            }
        }
    }
    pub(super) fn texture(&mut self, key: &MediaKey) -> Option<egui::TextureHandle> {
        self.textures.get(key).map(|image| image.handle.clone())
    }
    #[cfg(test)]
    pub fn seed(
        &mut self,
        ctx: &egui::Context,
        key: MediaKey,
        generation: u64,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) {
        self.scope(&key.account_id, &key.thread_id, generation);
        self.fixture_only = true;
        self.apply(
            ctx,
            MediaEvent::Ready {
                key,
                generation,
                width,
                height,
                rgba: Arc::new(rgba),
            },
        );
    }
    #[cfg(test)]
    pub fn seed_viewer(&mut self, key: MediaKey, caption: String, original_url: Option<String>) {
        self.open_viewer(Viewer {
            key,
            caption,
            original_url,
        });
    }
    #[cfg(test)]
    pub fn seed_original(&mut self, ctx: &egui::Context, mode: &str) {
        self.start_original(ctx);
        let Some(original) = &self.original else {
            return;
        };
        let key = original.key.clone();
        let generation = original.generation;
        let request_id = original.request_id;
        if mode == "loading" {
            return;
        }
        let event = if mode == "failed" {
            OriginalEvent::Failed {
                key,
                generation,
                request_id,
                reason: MediaFailure::Network,
            }
        } else {
            let colors = crate::theme::palette(ctx);
            let (width, height) = (1600, 1000);
            let mut rgba = Vec::with_capacity(width * height * 4);
            for y in 0..height {
                for x in 0..width {
                    let color = if x % 200 < 6 || y % 200 < 6 {
                        colors.text_primary
                    } else if (x / 200 + y / 200) % 2 == 0 {
                        colors.primary
                    } else {
                        colors.surface
                    };
                    rgba.extend_from_slice(&color.to_array());
                }
            }
            OriginalEvent::Ready {
                key,
                generation,
                request_id,
                width: width as u32,
                height: height as u32,
                rgba: Arc::new(rgba),
            }
        };
        self.apply_original(ctx, event);
        self.original_pixels = mode == "pixels";
    }
    #[cfg(test)]
    pub fn seed_failure(&mut self, key: MediaKey, generation: u64) {
        self.scope(&key.account_id, &key.thread_id, generation);
        self.fixture_only = true;
        self.states.put(
            key,
            State::Failed {
                at: Instant::now(),
                reason: MediaFailure::Format,
            },
        );
    }
}
fn valid_bytes(width: u32, height: u32, len: usize) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_THUMBNAIL_SIDE || height > MAX_THUMBNAIL_SIDE {
        return None;
    }
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    (expected == len && expected <= BYTES).then_some(expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(id: &str) -> MediaKey {
        MediaKey {
            account_id: "11".into(),
            thread_id: "d:22".into(),
            message_id: id.into(),
            url: "https://f12-zpcloud.zdn.vn/synthetic.jpg".into(),
        }
    }
    fn ready(key: MediaKey, generation: u64, side: u32) -> MediaEvent {
        MediaEvent::Ready {
            key,
            generation,
            width: side,
            height: side,
            rgba: Arc::new(vec![120; side as usize * side as usize * 4]),
        }
    }

    fn open_original(cache: &mut MediaCache, ctx: &egui::Context) {
        let thumbnail = key("original");
        cache.seed(ctx, thumbnail.clone(), 5, 2, 2, vec![120; 16]);
        cache.open_viewer(Viewer {
            key: thumbnail,
            caption: String::new(),
            original_url: Some("https://f1.zdn.vn/original.png".into()),
        });
        cache.start_original(ctx);
    }
    fn original_ready(original: &Original) -> OriginalEvent {
        OriginalEvent::Ready {
            key: original.key.clone(),
            generation: original.generation,
            request_id: original.request_id,
            width: 2,
            height: 2,
            rgba: Arc::new(vec![140; 16]),
        }
    }
    #[test]
    fn originals_are_explicit_scoped_and_released_without_growing_thumbnail_cache() {
        let ctx = egui::Context::default();
        let mut cache = MediaCache::default();
        open_original(&mut cache, &ctx);
        assert!(
            cache.original_loader.is_none(),
            "synthetic fixtures never use the network"
        );
        assert!(matches!(cache.original_view(), OriginalView::Loading));
        let stale = original_ready(cache.original.as_ref().unwrap());
        cache.cancel_original();
        cache.start_original(&ctx);
        cache.apply_original(&ctx, stale);
        assert!(matches!(cache.original_view(), OriginalView::Loading));
        let accepted = original_ready(cache.original.as_ref().unwrap());
        cache.apply_original(&ctx, accepted);
        assert!(matches!(cache.original_view(), OriginalView::Image(_)));
        assert_eq!((cache.textures.len(), cache.bytes), (1, 16));
        let old = original_ready(cache.original.as_ref().unwrap());
        cache.close_viewer();
        assert!(matches!(cache.original_view(), OriginalView::Idle));
        cache.apply_original(&ctx, old);
        assert!(matches!(cache.original_view(), OriginalView::Idle));
        open_original(&mut cache, &ctx);
        let old = original_ready(cache.original.as_ref().unwrap());
        cache.scope("11", "g:22", 6);
        cache.apply_original(&ctx, old);
        assert!(matches!(cache.original_view(), OriginalView::Idle));
        open_original(&mut cache, &ctx);
        let old = original_ready(cache.original.as_ref().unwrap());
        cache.forget_message("11", "d:22", "original");
        cache.apply_original(&ctx, old);
        assert!(!cache.has_viewer());
        assert!(matches!(cache.original_view(), OriginalView::Idle));
    }
    #[test]
    fn originals_reject_foreign_urls_requests_and_invalid_pixels_before_upload() {
        let ctx = egui::Context::default();
        let mut cache = MediaCache::default();
        open_original(&mut cache, &ctx);
        let mut wrong = original_ready(cache.original.as_ref().unwrap());
        if let OriginalEvent::Ready { key, .. } = &mut wrong {
            key.url.push_str("?other");
        }
        cache.apply_original(&ctx, wrong);
        assert!(matches!(cache.original_view(), OriginalView::Loading));
        let mut too_large = original_ready(cache.original.as_ref().unwrap());
        if let OriginalEvent::Ready { width, .. } = &mut too_large {
            *width = MAX_ORIGINAL_SIDE + 1;
        }
        cache.apply_original(&ctx, too_large);
        assert!(matches!(
            cache.original_view(),
            OriginalView::Failed(MediaFailure::Resource)
        ));
        cache.start_original(&ctx);
        let mut malformed = original_ready(cache.original.as_ref().unwrap());
        if let OriginalEvent::Ready { rgba, .. } = &mut malformed {
            *rgba = Arc::new(vec![0; 3]);
        }
        cache.apply_original(&ctx, malformed);
        assert!(matches!(
            cache.original_view(),
            OriginalView::Failed(MediaFailure::Resource)
        ));
        cache.cancel_original();
        cache.viewer.as_mut().unwrap().original_url =
            Some("https://example.invalid/private.jpg".into());
        cache.start_original(&ctx);
        assert!(matches!(cache.original_view(), OriginalView::Idle));
    }

    #[test]
    fn recalling_media_releases_only_its_picture_and_transfer_state() {
        let ctx = egui::Context::default();
        let mut cache = MediaCache::default();
        let recalled = key("901");
        let sibling = key("902");
        cache.scope("11", "d:22", 1);
        cache.apply(&ctx, ready(recalled.clone(), 1, 2));
        cache.apply(&ctx, ready(sibling.clone(), 1, 2));
        cache.seed_viewer(recalled.clone(), String::new(), None);
        let another_url = MediaKey {
            url: "https://f12-zfile.zdn.vn/synthetic.pdf".into(),
            ..recalled.clone()
        };
        cache.states.put(another_url.clone(), State::Pending);
        cache.downloads.put(
            another_url.clone(),
            Download::Running(Arc::new(Progress::default())),
        );
        cache
            .downloads
            .put(sibling.clone(), Download::Saved("/tmp/sibling.pdf".into()));
        cache.forget_message("11", "g:22", "901");
        assert!(cache.has_viewer());
        assert!(cache.texture(&recalled).is_some());
        cache.forget_message("11", "d:22", "901");
        assert!(!cache.has_viewer());
        assert!(cache.texture(&recalled).is_none());
        assert!(cache.texture(&sibling).is_some());
        assert_eq!(cache.bytes, 16);
        assert!(!cache.states.contains(&another_url));
        assert!(matches!(
            cache.download_view(&another_url),
            DownloadView::Idle
        ));
        assert!(matches!(
            cache.download_view(&sibling),
            DownloadView::Saved(_)
        ));
    }
    #[test]
    fn downloads_reject_foreign_scope_and_discard_late_events_after_account_change() {
        let ctx = egui::Context::default();
        let mut cache = MediaCache::default();
        cache.scope("11", "d:22", 1);
        let original = key("original");
        for foreign in [
            MediaKey {
                account_id: "99".into(),
                ..original.clone()
            },
            MediaKey {
                thread_id: "g:22".into(),
                ..original.clone()
            },
        ] {
            cache.start_download(&ctx, foreign, "photo.jxl");
            assert!(cache.downloader.is_none());
            assert!(cache.downloads.is_empty());
        }
        cache.apply_download(DownloadEvent::Done {
            key: original.clone(),
            path: "/tmp/photo.jxl".into(),
            bytes: 12,
        });
        assert!(matches!(
            cache.download_view(&original),
            DownloadView::Saved(_)
        ));
        // Same-account navigation retains the completed transfer, shared by the card and viewer.
        cache.scope("11", "d:44", 2);
        assert!(matches!(
            cache.download_view(&original),
            DownloadView::Saved(_)
        ));
        cache.scope("99", "d:22", 1);
        cache.apply_download(DownloadEvent::Done {
            key: original.clone(),
            path: "/tmp/photo.jxl".into(),
            bytes: 12,
        });
        assert!(matches!(cache.download_view(&original), DownloadView::Idle));
        cache.apply_download(DownloadEvent::Failed {
            key: original.clone(),
            reason: DownloadFailure::Http(403),
        });
        assert!(matches!(cache.download_view(&original), DownloadView::Idle));
    }

    #[test]
    fn stale_account_thread_and_page_results_cannot_replace_visible_assets() {
        let ctx = egui::Context::default();
        let mut cache = MediaCache::default();
        cache.scope("11", "d:22", 5);
        cache.apply(&ctx, ready(key("valid"), 5, 2));
        assert_eq!(cache.textures.len(), 1);
        cache.apply(&ctx, ready(key("old-page"), 4, 2));
        cache.apply(
            &ctx,
            ready(
                MediaKey {
                    account_id: "33".into(),
                    ..key("foreign-account")
                },
                5,
                2,
            ),
        );
        cache.apply(
            &ctx,
            ready(
                MediaKey {
                    thread_id: "d:44".into(),
                    ..key("foreign-thread")
                },
                5,
                2,
            ),
        );
        assert_eq!(cache.textures.len(), 1);
        cache.states.put(key("pending"), State::Pending);
        cache.loader = Some(MediaLoader::new("11".into(), Arc::new(|| {})).unwrap());
        cache.scope("11", "d:44", 6);
        assert!(cache.loader.is_none() && cache.states.is_empty());
        assert_eq!(cache.textures.len(), 1); // Bounded same-account cache is reusable.
        assert!(matches!(
            cache.visible(&ctx, &key("valid"), 5),
            Presentation::Unavailable(_)
        ));
        cache.scope("other", "d:44", 1);
        assert!(cache.textures.is_empty() && cache.bytes == 0);
    }
    #[test]
    fn actual_texture_uploads_enforce_payload_budget_and_reject_bad_dimensions() {
        let ctx = egui::Context::default();
        let mut cache = MediaCache::default();
        cache.scope("11", "d:22", 1);
        for i in 0..6 {
            cache.apply(&ctx, ready(key(&i.to_string()), 1, 1024));
            assert!(cache.bytes <= BYTES);
        }
        assert_eq!(cache.bytes, BYTES);
        assert_eq!(cache.textures.len(), 4);
        assert!(cache.texture(&key("0")).is_none());
        cache.apply(&ctx, ready(key("oversized"), 1, 1025));
        assert!(cache.texture(&key("oversized")).is_none());
        cache.scope("22", "d:22", 1);
        cache.scope("11", "d:22", 1);
        for i in 0..40 {
            cache.apply(&ctx, ready(key(&i.to_string()), 1, 2));
        }
        assert_eq!(cache.textures.len(), TEXTURES);
    }
    #[test]
    fn unavailable_fixture_never_starts_network_and_explicit_retry_clears_both_states() {
        let ctx = egui::Context::default();
        let mut cache = MediaCache::default();
        let key = key("missing");
        cache.seed_failure(key.clone(), 1);
        assert!(matches!(
            cache.visible(&ctx, &key, 1),
            Presentation::Unavailable(_)
        ));
        assert!(cache.loader.is_none());
        cache.retry(&key);
        assert!(!cache.states.contains(&key));
        assert!(matches!(
            cache.visible(&ctx, &key, 1),
            Presentation::Unavailable(_)
        ));
        assert!(cache.loader.is_none());
    }
    #[test]
    fn closed_worker_is_retired_and_retry_does_not_get_stuck_deferred() {
        let ctx = egui::Context::default();
        let mut cache = MediaCache::default();
        cache.scope("11", "d:22", 1);
        let key = key("dead-worker");
        cache.states.put(key.clone(), State::Pending);
        cache.loader = Some(MediaLoader::closed_fixture());
        assert!(matches!(
            cache.visible(&ctx, &key, 1),
            Presentation::Unavailable(_)
        ));
        assert!(cache.loader.is_none());
        cache.retry(&key);
        assert!(!cache.states.contains(&key));
        cache.fixture_only = true;
        assert!(matches!(
            cache.visible(&ctx, &key, 1),
            Presentation::Unavailable(_)
        ));
        assert!(cache.loader.is_none());
    }
}

//! One explicit, memory-only original-photo request, independent of thumbnail queues.
use super::*;
use image::ImageDecoder;

pub const MAX_ORIGINAL_SIDE: u32 = 4096;
pub const MAX_ORIGINAL_PIXELS: u64 = 16 * 1024 * 1024;
pub const MAX_ORIGINAL_ENCODED_BYTES: usize = MAX_ENCODED;

pub enum OriginalEvent {
    Ready {
        key: MediaKey,
        generation: u64,
        request_id: u64,
        width: u32,
        height: u32,
        rgba: Arc<Vec<u8>>,
    },
    Failed {
        key: MediaKey,
        generation: u64,
        request_id: u64,
        reason: MediaFailure,
    },
}

struct OriginalRequest {
    key: MediaKey,
    generation: u64,
    request_id: u64,
}

pub struct OriginalLoader {
    account_id: String,
    commands: mpsc::Sender<OriginalRequest>,
    events: mpsc::Receiver<OriginalEvent>,
    cancel: watch::Sender<bool>,
    pending: Option<(MediaKey, u64, u64)>,
}

impl OriginalLoader {
    pub fn new(account_id: String, repaint: Arc<dyn Fn() + Send + Sync>) -> Result<Self> {
        crate::domain::validate_id(&account_id)?;
        let (commands, requests) = mpsc::channel(1);
        let (sender, events) = mpsc::channel(1);
        let (cancel, stop) = watch::channel(false);
        let owner = account_id.clone();
        std::thread::Builder::new()
            .name("zalo-original-photo".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(async move {
                    let Ok(client) = reqwest::Client::builder()
                        .redirect(reqwest::redirect::Policy::none())
                        .connect_timeout(Duration::from_secs(4))
                        .timeout(Duration::from_secs(15))
                        .user_agent("ZaloPC-linux-24v681")
                        .build()
                    else {
                        return;
                    };
                    original_worker(owner, client, requests, sender, stop, repaint).await;
                });
            })?;
        Ok(Self {
            account_id,
            commands,
            events,
            cancel,
            pending: None,
        })
    }

    /// At most one request is active. Drop this loader to cancel network and queued decoding.
    pub fn start(&mut self, key: MediaKey, generation: u64, request_id: u64) -> bool {
        if self.pending.is_some()
            || request_id == 0
            || key.account_id != self.account_id
            || crate::domain::validate_id(&key.thread_id).is_err()
            || crate::domain::validate_id(&key.message_id).is_err()
            || key.url.is_empty()
            || key.url.len() > 8192
        {
            return false;
        }
        if self
            .commands
            .try_send(OriginalRequest {
                key: key.clone(),
                generation,
                request_id,
            })
            .is_err()
        {
            return false;
        }
        self.pending = Some((key, generation, request_id));
        true
    }

    pub fn try_event(&mut self) -> Option<OriginalEvent> {
        let event = match self.events.try_recv() {
            Ok(event) => event,
            Err(mpsc::error::TryRecvError::Empty) => return None,
            Err(mpsc::error::TryRecvError::Disconnected) => {
                let (key, generation, request_id) = self.pending.as_ref()?;
                OriginalEvent::Failed {
                    key: key.clone(),
                    generation: *generation,
                    request_id: *request_id,
                    reason: MediaFailure::Network,
                }
            }
        };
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
        if !self
            .pending
            .as_ref()
            .is_some_and(|(expected, page, request)| {
                expected == key && *page == generation && *request == request_id
            })
        {
            return None;
        }
        self.pending = None;
        Some(event)
    }

    pub fn is_closed(&self) -> bool {
        self.commands.is_closed()
    }
}

impl Drop for OriginalLoader {
    fn drop(&mut self) {
        self.cancel.send_replace(true);
    }
}

async fn original_worker(
    account: String,
    client: reqwest::Client,
    mut requests: mpsc::Receiver<OriginalRequest>,
    events: mpsc::Sender<OriginalEvent>,
    mut cancel: watch::Receiver<bool>,
    repaint: Arc<dyn Fn() + Send + Sync>,
) {
    loop {
        let request = tokio::select! {
            biased;
            _ = cancel.changed() => break,
            request = requests.recv() => match request { Some(request) => request, None => break },
        };
        let result = if request.key.account_id != account {
            Err(MediaFailure::UnavailableOrigin)
        } else {
            tokio::select! {
                biased;
                _ = cancel.changed() => break,
                result = fetch_original(&client, &request.key.url) => result,
            }
        };
        if *cancel.borrow() {
            break;
        }
        let event = match result {
            Ok(image) => OriginalEvent::Ready {
                key: request.key,
                generation: request.generation,
                request_id: request.request_id,
                width: image.width,
                height: image.height,
                rgba: image.rgba,
            },
            Err(reason) => {
                record_failure(reason);
                OriginalEvent::Failed {
                    key: request.key,
                    generation: request.generation,
                    request_id: request.request_id,
                    reason,
                }
            }
        };
        tokio::select! {
            biased;
            _ = cancel.changed() => break,
            result = events.send(event) => if result.is_err() { break; },
        }
        repaint();
    }
}

async fn fetch_original(
    client: &reqwest::Client,
    raw: &str,
) -> std::result::Result<Thumbnail, MediaFailure> {
    let bytes = fetch_bytes(client, thumbnail_url(raw)?).await?;
    // Shared with thumbnail decoding, including a decoder finishing after its owner was dropped.
    let _permit = decode_slot().await?;
    decode_original(&bytes)
}

/// Preserve accepted source dimensions exactly; a larger source is rejected, never downsampled.
pub(super) fn decode_original(bytes: &[u8]) -> std::result::Result<Thumbnail, MediaFailure> {
    if bytes.len() > MAX_ORIGINAL_ENCODED_BYTES {
        return Err(MediaFailure::Resource);
    }
    let mut orientation = image::metadata::Orientation::NoTransforms;
    let dimensions = if bytes.starts_with(&[0xff, 0x0a]) || bytes.starts_with(b"\0\0\0\x0cJXL ") {
        use jxl_oxide_common::Bundle;
        let stream = jxl_codestream(bytes)?;
        let mut bits = jxl_bitstream::Bitstream::new(&stream);
        if bits.read_bits(16).map_err(|_| MediaFailure::Format)? != 0xaff {
            return Err(MediaFailure::Format);
        }
        let size =
            jxl_oxide::image::SizeHeader::parse(&mut bits, ()).map_err(|_| MediaFailure::Format)?;
        (size.width, size.height)
    } else {
        let format = image::guess_format(bytes).map_err(|_| MediaFailure::Format)?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_ORIGINAL_SIDE);
        limits.max_image_height = Some(MAX_ORIGINAL_SIDE);
        limits.max_alloc = Some(MAX_DECODED);
        match format {
            ImageFormat::Png => {
                let mut decoder =
                    image::codecs::png::PngDecoder::with_limits(Cursor::new(bytes), limits)
                        .map_err(image_failure)?;
                if decoder.is_apng().map_err(image_failure)? {
                    return Err(MediaFailure::Format);
                }
                orientation = decoder.orientation().map_err(image_failure)?;
                decoder.dimensions()
            }
            ImageFormat::WebP => {
                let mut decoder = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
                    .map_err(image_failure)?;
                if decoder.has_animation() {
                    return Err(MediaFailure::Format);
                }
                orientation = decoder.orientation().map_err(image_failure)?;
                decoder.dimensions()
            }
            ImageFormat::Jpeg => {
                let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
                reader.limits(limits);
                let mut decoder = reader.into_decoder().map_err(image_failure)?;
                orientation = decoder.orientation().map_err(image_failure)?;
                decoder.dimensions()
            }
            _ => return Err(MediaFailure::Format),
        }
    };
    if dimensions.0 == 0
        || dimensions.1 == 0
        || dimensions.0 > MAX_ORIGINAL_SIDE
        || dimensions.1 > MAX_ORIGINAL_SIDE
        || u64::from(dimensions.0) * u64::from(dimensions.1) > MAX_ORIGINAL_PIXELS
    {
        return Err(MediaFailure::Resource);
    }
    let image = decode_with_side(bytes, MAX_ORIGINAL_SIDE)?;
    if (image.width, image.height) != dimensions {
        return Err(MediaFailure::Format);
    }
    if orientation == image::metadata::Orientation::NoTransforms {
        return Ok(image);
    }
    // The decoded image is owned by this request. No immutable source bytes are rewritten.
    let pixels = Arc::try_unwrap(image.rgba).map_err(|_| MediaFailure::Resource)?;
    let rgba = image::RgbaImage::from_raw(image.width, image.height, pixels)
        .ok_or(MediaFailure::Format)?;
    let mut oriented = image::DynamicImage::ImageRgba8(rgba);
    oriented.apply_orientation(orientation);
    thumbnail(oriented, MAX_ORIGINAL_SIDE)
}

fn image_failure(error: image::ImageError) -> MediaFailure {
    if matches!(error, image::ImageError::Limits(_)) {
        MediaFailure::Resource
    } else {
        MediaFailure::Format
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> MediaKey {
        MediaKey {
            account_id: "11".into(),
            thread_id: "d:22".into(),
            message_id: "91".into(),
            url: "https://photo.zdn.vn/private.jpg?token=not-logged".into(),
        }
    }

    #[test]
    fn original_jpeg_exif_orientation_rotates_display_without_rewriting_source() {
        let jpeg = include_bytes!("../../../tests/fixtures/media/photo.jpg");
        assert_eq!(&jpeg[..2], b"\xff\xd8");
        // Little-endian TIFF with one Orientation SHORT entry, value 6 (clockwise 90°).
        let exif = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut bytes = jpeg[..2].to_vec();
        bytes.extend_from_slice(b"\xff\xe1");
        bytes.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
        bytes.extend_from_slice(exif);
        bytes.extend_from_slice(&jpeg[2..]);
        let immutable = bytes.clone();
        let baseline = decode_original(jpeg).unwrap();
        let rotated = decode_original(&bytes).unwrap();
        assert_eq!((rotated.width, rotated.height), (64, 96));
        assert_eq!(rotated.rgba.len(), baseline.rgba.len());
        let source = image::RgbaImage::from_raw(
            baseline.width,
            baseline.height,
            baseline.rgba.as_ref().clone(),
        )
        .unwrap();
        assert_eq!(
            rotated.rgba.as_slice(),
            image::imageops::rotate90(&source).as_raw()
        );
        assert_eq!(bytes, immutable);
    }

    #[test]
    fn one_request_has_exact_binding_and_dropping_cancels_its_worker() {
        let (commands, mut requests) = mpsc::channel(1);
        let (sender, events) = mpsc::channel(1);
        let (cancel, stop) = watch::channel(false);
        let mut loader = OriginalLoader {
            account_id: "11".into(),
            commands,
            events,
            cancel,
            pending: None,
        };
        assert!(!loader.start(key(), 8, 0));
        let mut foreign = key();
        foreign.account_id = "12".into();
        assert!(!loader.start(foreign, 8, 1));
        assert!(loader.start(key(), 8, 1));
        assert!(!loader.start(key(), 8, 2));
        let request = requests.try_recv().unwrap();
        assert_eq!(request.key, key());
        assert_eq!((request.generation, request.request_id), (8, 1));
        sender
            .try_send(OriginalEvent::Failed {
                key: key(),
                generation: 7,
                request_id: 1,
                reason: MediaFailure::Network,
            })
            .unwrap_or_else(|_| panic!("one bounded event fits"));
        assert!(loader.try_event().is_none());
        assert!(loader.pending.is_some());
        sender
            .try_send(OriginalEvent::Failed {
                key: key(),
                generation: 8,
                request_id: 1,
                reason: MediaFailure::Format,
            })
            .unwrap_or_else(|_| panic!("one bounded event fits"));
        assert!(matches!(
            loader.try_event(),
            Some(OriginalEvent::Failed { .. })
        ));
        assert!(loader.start(key(), 8, 2));
        let request = requests.try_recv().unwrap();
        assert_eq!(request.request_id, 2);
        drop(sender);
        assert!(matches!(
            loader.try_event(),
            Some(OriginalEvent::Failed { request_id: 2, .. })
        ));
        drop(loader);
        assert!(*stop.borrow());
    }

    #[tokio::test]
    async fn cancellation_exits_worker_waiting_on_a_full_event_channel_without_network() {
        let (commands, requests) = mpsc::channel(1);
        let (sender, mut events) = mpsc::channel(1);
        let (cancel, stop) = watch::channel(false);
        sender
            .try_send(OriginalEvent::Failed {
                key: key(),
                generation: 1,
                request_id: 0,
                reason: MediaFailure::Network,
            })
            .unwrap_or_else(|_| panic!("prefill event slot"));
        let mut refused = key();
        refused.url = "https://unsupported.invalid/photo.png".into();
        commands
            .try_send(OriginalRequest {
                key: refused,
                generation: 1,
                request_id: 1,
            })
            .unwrap_or_else(|_| panic!("one bounded request fits"));
        let task = tokio::spawn(original_worker(
            "11".into(),
            reqwest::Client::new(),
            requests,
            sender,
            stop,
            Arc::new(|| {}),
        ));
        tokio::time::timeout(Duration::from_secs(2), async {
            while commands.capacity() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(
            !task.is_finished(),
            "worker waits for the occupied result slot"
        );
        cancel.send_replace(true);
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            events.try_recv(),
            Ok(OriginalEvent::Failed { request_id: 0, .. })
        ));
        assert!(
            events.try_recv().is_err(),
            "cancelled request emits no stale event"
        );
    }

    #[tokio::test]
    async fn dropped_owner_exits_an_idle_worker_without_network() {
        let (_commands, requests) = mpsc::channel(1);
        let (sender, _events) = mpsc::channel(1);
        let (cancel, stop) = watch::channel(false);
        let task = tokio::spawn(original_worker(
            "11".into(),
            reqwest::Client::new(),
            requests,
            sender,
            stop,
            Arc::new(|| {}),
        ));
        drop(cancel);
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
    }
}

//! One bounded cooperative upload per account; only the actor grants final dispatch.
use super::*;
use crate::{
    domain::Attachment,
    protocol::{photo as wire_photo, upload as wire_upload, voice as wire_voice},
    store::{
        attachments::{AttachmentResource, AttachmentSpec},
        photos::{AlbumPosition, PhotoResource, PhotoSpec},
    },
};
use md5::{Digest, Md5};
use sha2::Sha256;
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
};

#[derive(Clone, Copy)]
struct Progress {
    batch: Option<BatchPosition>,
    phase: FileTransferPhase,
    uploaded: u64,
    total: u64,
}
struct Authorization {
    final_dispatch: bool,
    id: u64,
    reply: oneshot::Sender<Result<Option<Vec<u8>>>>,
}
enum UploadInput {
    File(Attachment),
    Photo {
        photo: PreparedPhoto,
        caption: String,
    },
}
mod file_forward;
mod file_resource;
mod photo_forward;

enum UploadJob {
    Single(UploadInput),
    Album(Vec<PreparedPhoto>),
    Files(Vec<Attachment>),
    Voice(PreparedVoice),
    PhotoForward(super::forward::ForwardRequest),
    FileForward(super::forward::ForwardRequest),
}
impl UploadJob {
    fn kind(&self) -> TransferKind {
        match self {
            Self::Single(input) => input.kind(),
            Self::Album(_) => TransferKind::Album,
            Self::Files(_) => TransferKind::File,
            Self::Voice(_) => TransferKind::Voice,
            Self::PhotoForward(_) => TransferKind::Photo,
            Self::FileForward(_) => TransferKind::File,
        }
    }
    fn size(&self) -> u64 {
        match self {
            Self::Single(input) => input.size(),
            Self::Album(photos) => photos.iter().map(PreparedPhoto::size_bytes).sum(),
            Self::Files(files) => files
                .iter()
                .fold(0u64, |total, file| total.saturating_add(file.size_bytes)),
            Self::Voice(recording) => recording.bytes().len() as u64,
            Self::PhotoForward(_) | Self::FileForward(_) => 0,
        }
    }
}
impl UploadInput {
    fn kind(&self) -> TransferKind {
        match self {
            Self::File(_) => TransferKind::File,
            Self::Photo { .. } => TransferKind::Photo,
        }
    }
    fn size(&self) -> u64 {
        match self {
            Self::File(file) => file.size_bytes,
            Self::Photo { photo, .. } => photo.size_bytes(),
        }
    }
    fn name(&self) -> String {
        match self {
            Self::File(file) => file.name.clone(),
            Self::Photo { .. } => "photo.jpg".into(),
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct BatchPosition {
    index: usize,
    accepted: usize,
}
struct Running {
    media_forward: Option<super::forward::ForwardRequest>,
    batch: Option<usize>,
    emitted_batch: Option<BatchPosition>,
    kind: TransferKind,
    thread: String,
    request_id: u64,
    cancel: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<Outcome>,
    progress: watch::Receiver<Progress>,
    requests: mpsc::Receiver<Authorization>,
    cache: Arc<Mutex<ResourceCache>>,
    photo_cache: Arc<Mutex<ResourceCache<wire_photo::PhotoUrls>>>,
    emitted: Option<(FileTransferPhase, u64)>,
    pending: Option<PendingAuthorization>,
}
enum Verification {
    Direct {
        request_id: String,
        deadline: tokio::time::Instant,
        total_deadline: tokio::time::Instant,
        seen: std::collections::HashSet<String>,
        pages: usize,
    },
    Group(tokio::task::JoinHandle<Result<()>>),
}
struct PendingAuthorization {
    request: Authorization,
    target: Target,
    verification: Verification,
    result: Option<Result<()>>,
}
impl Drop for PendingAuthorization {
    fn drop(&mut self) {
        if let Verification::Group(task) = &self.verification {
            task.abort();
        }
    }
}
struct Outcome {
    media_forward: Option<PhotoForwardOutcome>,
    phase: FileTransferPhase,
    accepted: Vec<String>,
    message: Option<String>,
}
struct SingleOutcome {
    phase: FileTransferPhase,
    accepted: Option<AcceptedUpload>,
    message: Option<&'static str>,
}
struct AcceptedUpload {
    client_id: u64,
    message_id: String,
}
struct ResourceCache<T = String> {
    entries: VecDeque<(String, Option<T>, tokio::time::Instant)>,
}
impl<T> Default for ResourceCache<T> {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
        }
    }
}
impl<T: Clone + PartialEq> ResourceCache<T> {
    fn insert(&mut self, id: String, url: T) {
        self.entries.retain(|(_, _, at)| {
            at.elapsed() < Duration::from_secs(wire_upload::RESOURCE_TTL_SECS)
        });
        if let Some((_, old, _)) = self.entries.iter_mut().find(|(key, _, _)| key == &id) {
            // Conflicting authenticated resource completions cannot authorize final dispatch.
            if old.as_ref() != Some(&url) {
                *old = None;
            }
            return;
        }
        if self.entries.len() == wire_upload::MAX_CONTROL_CACHE {
            self.entries.pop_front();
        }
        self.entries
            .push_back((id, Some(url), tokio::time::Instant::now()));
    }
    fn get(&self, id: &str) -> Option<T> {
        self.entries
            .iter()
            .find(|(key, _, at)| {
                key == id && at.elapsed() < Duration::from_secs(wire_upload::RESOURCE_TTL_SECS)
            })
            .and_then(|(_, url, _)| url.clone())
    }
}
static NEXT_WORKER_LEASE: AtomicU64 = AtomicU64::new(1);
fn next_worker_lease() -> u64 {
    loop {
        let current = NEXT_WORKER_LEASE.load(Ordering::Acquire);
        let Some(next) = current.checked_add(1) else {
            return 0;
        };
        if current == 0 {
            return 0;
        }
        if NEXT_WORKER_LEASE
            .compare_exchange(current, next, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return current;
        }
    }
}
pub(super) struct Uploads {
    running: Option<Running>,
    lease: u64,
    original_probe: Option<tokio::task::JoinHandle<bool>>,
    original_epoch: Option<tokio::time::Instant>,
    original_available: bool,
}
impl Default for Uploads {
    fn default() -> Self {
        Self {
            running: None,
            lease: next_worker_lease(),
            original_probe: None,
            original_epoch: None,
            original_available: false,
        }
    }
}
impl Drop for Uploads {
    fn drop(&mut self) {
        if let Some(probe) = &self.original_probe {
            probe.abort();
        }
        if let Some(job) = &self.running {
            job.cancel.store(true, Ordering::Release);
            job.task.abort();
        }
    }
}
impl Uploads {
    pub fn lease(&self) -> u64 {
        self.lease
    }
    pub fn active(&self) -> bool {
        self.running.is_some()
    }
    pub fn album_max_count(&self, session: &VerifiedSession) -> usize {
        if self.lease != 0 && session.config().photo_upload_route.is_some() {
            (session.config().photo_album_max_count as usize).min(MAX_ALBUM_PHOTOS)
        } else {
            0
        }
    }
    pub fn original_limits(
        &self,
        session: &VerifiedSession,
    ) -> Option<crate::protocol::bootstrap::PhotoLimits> {
        session
            .config()
            .original_photo_limits
            .filter(|_| self.original_available)
    }
    pub async fn check_original_entitlement(
        &mut self,
        epoch: Option<tokio::time::Instant>,
        session: &Arc<VerifiedSession>,
        client: &reqwest::Client,
        events: &Events,
    ) -> Result<()> {
        if self.original_epoch == epoch || session.config().original_photo_limits.is_none() {
            return Ok(());
        }
        self.original_epoch = epoch;
        if let Some(probe) = self.original_probe.take() {
            probe.abort();
        }
        if self.original_available {
            self.set_original_entitlement(false, session, events)
                .await?;
        }
        if self.lease == 0 || epoch.is_none() {
            return Ok(());
        }
        let (session, client) = (session.clone(), client.clone());
        self.original_probe = Some(tokio::spawn(async move {
            original_photo::entitled(&client, &session)
                .await
                .unwrap_or(false)
        }));
        Ok(())
    }
    pub async fn original_entitlement(&mut self) -> bool {
        let Some(probe) = self.original_probe.as_mut() else {
            return std::future::pending().await;
        };
        let paid = probe.await.unwrap_or(false);
        self.original_probe = None;
        paid
    }
    pub async fn set_original_entitlement(
        &mut self,
        paid: bool,
        session: &VerifiedSession,
        events: &Events,
    ) -> Result<()> {
        self.original_available = paid;
        events
            .emit(LiveEvent::PhotoCapability {
                account_id: events.account.clone(),
                available: session.config().photo_upload_route.is_some() && self.lease() != 0,
                original_available: paid,
                album_max_count: self.album_max_count(session),
            })
            .await
    }
    pub fn control(&self, frame: &DecodedFrame) {
        if frame.cmd != 601 {
            return;
        }
        if let Some(job) = &self.running {
            match job.kind {
                TransferKind::File => {
                    if let Ok(mut cache) = job.cache.lock() {
                        for (id, url) in wire_upload::file_done(&frame.payload) {
                            cache.insert(id, url);
                        }
                    }
                }
                TransferKind::Photo | TransferKind::Album => {
                    if let Ok(mut cache) = job.photo_cache.lock() {
                        for (id, urls) in wire_photo::photo_success(&frame.payload) {
                            cache.insert(id, urls);
                        }
                    }
                }
                TransferKind::Voice => {}
            }
        }
    }
    pub async fn observe(
        &mut self,
        frame: &DecodedFrame,
        connection: &mut Connection,
    ) -> Result<()> {
        self.control(frame);
        let forward_source = self
            .running
            .as_ref()
            .and_then(|job| job.media_forward.as_ref())
            .and_then(|request| Target::from_thread(&request.source_thread).ok());
        let Some(pending) = self.running.as_mut().and_then(|job| job.pending.as_mut()) else {
            return Ok(());
        };
        if pending.result.is_some() {
            return Ok(());
        }
        let Verification::Direct {
            request_id,
            deadline,
            total_deadline,
            seen,
            pages,
        } = &mut pending.verification
        else {
            return Ok(());
        };
        if [551, 552, 535, 543, 544, 548, 561, 580, 581, 582].contains(&frame.cmd) {
            pending.result = Some(Err(anyhow::anyhow!(
                "Encryption state changed during upload capability probe"
            )));
            return Ok(());
        }
        if frame.cmd != 563 {
            return Ok(());
        }
        if let Some(source) = &forward_source {
            match wire::legacy_direct_allowed_detailed(
                &frame.payload,
                request_id,
                &source.remote_id,
            ) {
                Ok((true, _)) => {}
                _ => {
                    pending.result = Some(Err(anyhow::anyhow!(
                        "Media source encryption state is unavailable"
                    )));
                    return Ok(());
                }
            }
        }
        let capability_target = if pending.target.kind == ThreadKind::Group {
            forward_source.as_ref().unwrap_or(&pending.target)
        } else {
            &pending.target
        };
        match wire::legacy_direct_allowed_detailed(
            &frame.payload,
            request_id,
            &capability_target.remote_id,
        ) {
            Ok((true, Some(next)))
                if *pages < 100
                    && seen.insert(next.clone())
                    && tokio::time::Instant::now() < *total_deadline =>
            {
                *request_id = connection.request();
                *pages += 1;
                *deadline =
                    (tokio::time::Instant::now() + Duration::from_secs(10)).min(*total_deadline);
                if let Err(error) = connection
                    .send(
                        563,
                        0,
                        json!({"reqId":request_id,"data":{"reqIid":1,"first":false,"lastId":next}}),
                    )
                    .await
                {
                    pending.result = Some(Err(error));
                }
            }
            Ok((true, None)) => pending.result = Some(Ok(())),
            Ok(_) => {
                pending.result = Some(Err(anyhow::anyhow!(
                    "Encrypted or incomplete upload capability"
                )))
            }
            Err(error) => pending.result = Some(Err(error.into())),
        }
        Ok(())
    }
    pub fn invalidate(&self) {
        if let Some(job) = &self.running {
            job.cancel.store(true, Ordering::Release);
        }
    }
    pub async fn command(
        &mut self,
        command: LiveCommand,
        profile: &Arc<Profile>,
        session: &Arc<VerifiedSession>,
        db: &Database,
        client: &reqwest::Client,
        events: &Events,
    ) -> Result<Option<LiveCommand>> {
        match command {
            LiveCommand::FileForwardTargets {
                generation,
                source_thread,
                source_message_id,
                query,
            } => {
                let (account, scope, id, filter) = (
                    events.account.clone(),
                    source_thread.clone(),
                    source_message_id.clone(),
                    query.clone(),
                );
                let result = db
                    .call(move |store| store.file_forward_targets(&account, &scope, &id, &filter))
                    .await;
                events
                    .emit(LiveEvent::FileForwardTargets {
                        account_id: events.account.clone(),
                        generation,
                        source_thread,
                        source_message_id,
                        query,
                        failed: result.is_err(),
                        entries: result.unwrap_or_default(),
                    })
                    .await?;
                Ok(None)
            }
            LiveCommand::ForwardFile {
                request_id,
                source_thread,
                source_message_id,
                target_thread,
            } => {
                let request = super::forward::ForwardRequest {
                    request_id,
                    source_thread,
                    source_message_id,
                    target_thread,
                };
                if !request
                    .targets(&events.account)
                    .is_ok_and(|(source, _)| source.kind == ThreadKind::Direct)
                    || super::forward::normal_scope_revision(&events.privacy, &request).is_none()
                {
                    file_forward::finished(events, &request, PhotoForwardOutcome::Unavailable)
                        .await?;
                } else {
                    self.start(
                        request.target_thread.clone(),
                        request.request_id,
                        UploadJob::FileForward(request),
                        profile,
                        session,
                        db,
                        client,
                        events,
                    )
                    .await?;
                }
                Ok(None)
            }
            LiveCommand::CancelFileForward {
                request_id,
                source_thread,
                source_message_id,
                target_thread,
            } => {
                if let Some(job) = &self.running {
                    if job.kind == TransferKind::File
                        && job.media_forward.as_ref().is_some_and(|r| {
                            r.request_id == request_id
                                && r.source_thread == source_thread
                                && r.source_message_id == source_message_id
                                && r.target_thread == target_thread
                        })
                    {
                        job.cancel.store(true, Ordering::Release);
                    }
                }
                Ok(None)
            }

            LiveCommand::PhotoForwardTargets {
                generation,
                source_thread,
                source_message_id,
                query,
            } => {
                let (account, scope, id, filter) = (
                    events.account.clone(),
                    source_thread.clone(),
                    source_message_id.clone(),
                    query.clone(),
                );
                let result = db
                    .call(move |store| store.photo_forward_targets(&account, &scope, &id, &filter))
                    .await;
                events
                    .emit(LiveEvent::PhotoForwardTargets {
                        account_id: events.account.clone(),
                        generation,
                        source_thread,
                        source_message_id,
                        query,
                        failed: result.is_err(),
                        entries: result.unwrap_or_default(),
                    })
                    .await?;
                Ok(None)
            }
            LiveCommand::ForwardPhoto {
                request_id,
                source_thread,
                source_message_id,
                target_thread,
            } => {
                let request = super::forward::ForwardRequest {
                    request_id,
                    source_thread,
                    source_message_id,
                    target_thread,
                };
                if !request
                    .targets(&events.account)
                    .is_ok_and(|(source, target)| {
                        source.kind == ThreadKind::Direct
                            && matches!(target.kind, ThreadKind::Direct | ThreadKind::Group)
                    })
                    || super::forward::normal_scope_revision(&events.privacy, &request).is_none()
                    || session.config().photo_upload_route.is_none()
                {
                    photo_forward::finished(events, &request, PhotoForwardOutcome::Unavailable)
                        .await?;
                } else {
                    self.start(
                        request.target_thread.clone(),
                        request.request_id,
                        UploadJob::PhotoForward(request),
                        profile,
                        session,
                        db,
                        client,
                        events,
                    )
                    .await?;
                }
                Ok(None)
            }
            LiveCommand::CancelPhotoForward {
                request_id,
                source_thread,
                source_message_id,
                target_thread,
            } => {
                if let Some(job) = &self.running {
                    if job.kind == TransferKind::Photo
                        && job.media_forward.as_ref().is_some_and(|r| {
                            r.request_id == request_id
                                && r.source_thread == source_thread
                                && r.source_message_id == source_message_id
                                && r.target_thread == target_thread
                        })
                    {
                        job.cancel.store(true, Ordering::Release);
                    }
                }
                Ok(None)
            }

            LiveCommand::CancelFiles { thread, request_id } => {
                if let Some(job) = &self.running {
                    if job.batch.is_some() && job.thread == thread && job.request_id == request_id {
                        job.cancel.store(true, Ordering::Release);
                    }
                }
                Ok(None)
            }
            LiveCommand::SendFiles {
                thread,
                attachments,
                request_id,
                ..
            } => {
                self.start(
                    thread,
                    request_id,
                    UploadJob::Files(attachments),
                    profile,
                    session,
                    db,
                    client,
                    events,
                )
                .await?;
                Ok(None)
            }
            LiveCommand::CancelFile { request_id } => {
                if let Some(job) = &self.running {
                    if job.batch.is_none()
                        && job.media_forward.is_none()
                        && matches!(job.kind, TransferKind::File | TransferKind::Photo)
                        && job.request_id == request_id
                    {
                        job.cancel.store(true, Ordering::Release);
                    }
                }
                Ok(None)
            }
            LiveCommand::CancelAlbum { thread, request_id } => {
                if let Some(job) = &self.running {
                    if job.kind == TransferKind::Album
                        && job.thread == thread
                        && job.request_id == request_id
                    {
                        job.cancel.store(true, Ordering::Release);
                    }
                }
                Ok(None)
            }
            LiveCommand::CancelVoice { thread, request_id } => {
                if let Some(job) = &self.running {
                    if job.kind == TransferKind::Voice
                        && job.thread == thread
                        && job.request_id == request_id
                    {
                        job.cancel.store(true, Ordering::Release);
                    }
                }
                Ok(None)
            }
            LiveCommand::SendVoice {
                thread,
                recording,
                request_id,
                ..
            } => {
                if !voice_available(session) || !voice_fits_limits(&recording) {
                    emit(
                        events,
                        &thread,
                        request_id,
                        TransferKind::Voice,
                        Progress {
                            batch: None,
                            phase: FileTransferPhase::Failed,
                            uploaded: 0,
                            total: recording.bytes().len() as u64,
                        },
                        Some("Chưa thể gửi bản ghi âm trong phiên này."),
                    )
                    .await?;
                    return Ok(None);
                }
                self.start(
                    thread,
                    request_id,
                    UploadJob::Voice(recording),
                    profile,
                    session,
                    db,
                    client,
                    events,
                )
                .await?;
                Ok(None)
            }
            LiveCommand::SendFile {
                thread,
                attachment,
                request_id,
                ..
            } => {
                self.start(
                    thread,
                    request_id,
                    UploadJob::Single(UploadInput::File(attachment)),
                    profile,
                    session,
                    db,
                    client,
                    events,
                )
                .await?;
                Ok(None)
            }
            LiveCommand::SendPhoto {
                thread,
                photo,
                caption,
                request_id,
                ..
            } => {
                let limits = match photo.resolution() {
                    PhotoResolution::Hd => session
                        .config()
                        .photo_upload_route
                        .map(|_| session.config().photo_limits),
                    PhotoResolution::Original => self.original_limits(session),
                };
                if !photo.permits(&events.account, &thread, self.lease)
                    || !limits.is_some_and(|limits| photo.fits_limits(limits))
                    || caption.len() > crate::domain::MAX_TEXT_BYTES
                {
                    emit(
                        events,
                        &thread,
                        request_id,
                        TransferKind::Photo,
                        Progress {
                            batch: None,
                            phase: FileTransferPhase::Failed,
                            uploaded: 0,
                            total: photo.size_bytes(),
                        },
                        Some("Bản xem trước đã hết hiệu lực; hãy chọn lại ảnh."),
                    )
                    .await?;
                    return Ok(None);
                }
                self.start(
                    thread,
                    request_id,
                    UploadJob::Single(UploadInput::Photo {
                        photo,
                        caption: crate::domain::canonical_plain_text(&caption).to_owned(),
                    }),
                    profile,
                    session,
                    db,
                    client,
                    events,
                )
                .await?;
                Ok(None)
            }
            LiveCommand::SendAlbum {
                thread,
                photos,
                request_id,
                ..
            } => {
                let limits = session.config().photo_limits;
                if !(2..=self.album_max_count(session)).contains(&photos.len())
                    || photos.iter().any(|photo| {
                        photo.resolution() != PhotoResolution::Hd
                            || !photo.permits(&events.account, &thread, self.lease)
                            || !photo.fits_limits(limits)
                    })
                {
                    emit(
                        events,
                        &thread,
                        request_id,
                        TransferKind::Album,
                        Progress {
                            batch: None,
                            phase: FileTransferPhase::Failed,
                            uploaded: 0,
                            total: photos.iter().map(PreparedPhoto::size_bytes).sum(),
                        },
                        Some("Bản xem trước album đã hết hiệu lực. Hãy chọn lại ảnh."),
                    )
                    .await?;
                    return Ok(None);
                }
                self.start(
                    thread,
                    request_id,
                    UploadJob::Album(photos),
                    profile,
                    session,
                    db,
                    client,
                    events,
                )
                .await?;
                Ok(None)
            }
            command => Ok(Some(command)),
        }
    }
    #[allow(clippy::too_many_arguments)]
    async fn start(
        &mut self,
        thread: String,
        request_id: u64,
        input: UploadJob,
        profile: &Arc<Profile>,
        session: &Arc<VerifiedSession>,
        db: &Database,
        client: &reqwest::Client,
        events: &Events,
    ) -> Result<()> {
        let media_forward = match &input {
            UploadJob::PhotoForward(request) | UploadJob::FileForward(request) => {
                Some(request.clone())
            }
            _ => None,
        };
        let kind = input.kind();
        let total = input.size();
        let batch = match &input {
            UploadJob::Files(files) => Some(files.len()),
            _ => None,
        };
        if self.running.is_some()
            || matches!(&input, UploadJob::Files(files) if
                !(1..=MAX_FILE_BATCH_FILES).contains(&files.len())
                || files.iter().any(|file| !(1..=crate::domain::MAX_DIRECT_FILE_BYTES).contains(&file.size_bytes)))
            || root_for(session, "file").is_err()
            || !permits_upload(events, &thread, kind)
        {
            if let Some(request) = &media_forward {
                forward_finished(kind, events, request, PhotoForwardOutcome::Unavailable).await?;
                return Ok(());
            }
            emit_job(
                events,
                &thread,
                request_id,
                kind,
                &batch,
                Progress {
                    batch: batch.map(|_| BatchPosition::default()),
                    phase: FileTransferPhase::Failed,
                    uploaded: 0,
                    total,
                },
                Some("Chưa thể gửi: kiểm tra kết nối, quyền gửi hoặc tác vụ đang tải."),
            )
            .await?;
            return Ok(());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (progress_tx, progress) = watch::channel(Progress {
            batch: batch.map(|_| BatchPosition::default()),
            phase: FileTransferPhase::Preparing,
            uploaded: 0,
            total,
        });
        let (requests_tx, requests) = mpsc::channel(1);
        let cache = Arc::new(Mutex::new(ResourceCache::default()));
        let photo_cache = Arc::new(Mutex::new(ResourceCache::default()));
        let task = tokio::spawn(run(
            profile.clone(),
            session.clone(),
            db.handle()?,
            client.clone(),
            thread.clone(),
            input,
            cancel.clone(),
            progress_tx,
            requests_tx,
            cache.clone(),
            photo_cache.clone(),
            events.privacy.clone(),
        ));
        self.running = Some(Running {
            media_forward,
            batch,
            emitted_batch: None,
            kind,
            thread,
            request_id,
            cancel,
            task,
            progress,
            requests,
            cache,
            photo_cache,
            emitted: None,
            pending: None,
        });
        Ok(())
    }
    pub async fn poll(
        &mut self,
        connection: &mut Option<Connection>,
        db: &Database,
        events: &Events,
        session: &Arc<VerifiedSession>,
        client: &reqwest::Client,
    ) -> Result<()> {
        let Some(job) = self.running.as_mut() else {
            return Ok(());
        };
        if job
            .media_forward
            .as_ref()
            .is_some_and(|r| super::forward::normal_scope_revision(&events.privacy, r).is_none())
            || !permits_upload(events, &job.thread, job.kind)
            || !connection
                .as_ref()
                .is_some_and(|c| c.decoder.authenticated())
        {
            job.cancel.store(true, Ordering::Release);
        }
        if job.pending.is_none() {
            if let Ok(request) = job.requests.try_recv() {
                if job.cancel.load(Ordering::Acquire) {
                    let _ = request.reply.send(Err(anyhow::anyhow!("Upload cancelled")));
                } else {
                    let target = Target::from_thread(&job.thread)?;
                    let mut probe_error = None;
                    let verification =
                        match if job.media_forward.is_some() {
                            ThreadKind::Direct
                        } else {
                            target.kind
                        } {
                            ThreadKind::Direct => {
                                let c = connection
                                    .as_mut()
                                    .ok_or_else(|| anyhow::anyhow!("offline"))?;
                                let request_id = c.request();
                                if let Err(error) = c.send(
                                563,
                                0,
                                json!({"reqId":request_id,"data":{"reqIid":1,"first":true}}),
                            )
                            .await { probe_error = Some(error); }
                                Verification::Direct {
                                    request_id,
                                    deadline: tokio::time::Instant::now() + Duration::from_secs(10),
                                    total_deadline: tokio::time::Instant::now()
                                        + Duration::from_secs(15),
                                    seen: Default::default(),
                                    pages: 1,
                                }
                            }
                            ThreadKind::Group => {
                                let client = client.clone();
                                let session = session.clone();
                                let target = target.clone();
                                Verification::Group(tokio::spawn(async move {
                                    verify_group(&client, &session, &target).await.map(|_| ())
                                }))
                            }
                        };
                    job.pending = Some(PendingAuthorization {
                        request,
                        target,
                        verification,
                        result: probe_error.map(Err),
                    });
                }
            }
        }
        if let Some(pending) = job.pending.as_mut() {
            if job.cancel.load(Ordering::Acquire) {
                pending.result = Some(Err(anyhow::anyhow!("Upload cancelled")));
            } else {
                match &mut pending.verification {
                    Verification::Direct { deadline, .. }
                        if *deadline <= tokio::time::Instant::now() =>
                    {
                        pending.result = Some(Err(anyhow::anyhow!("Upload capability timed out")))
                    }
                    Verification::Group(task) if task.is_finished() => {
                        pending.result =
                            Some(task.await.unwrap_or_else(|_| {
                                Err(anyhow::anyhow!("Capability task stopped"))
                            }))
                    }
                    _ => {}
                }
            }
        }
        if job.pending.as_ref().is_some_and(|p| p.result.is_some()) {
            let mut pending = job.pending.take().expect("completed authorization");
            let result = async {
                pending.result.take().expect("completed probe")?;
                anyhow::ensure!(
                    !job.cancel.load(Ordering::Acquire)
                        && job.media_forward.as_ref().is_none_or(|r| {
                            super::forward::normal_scope_revision(&events.privacy, r).is_some()
                        })
                        && permits_upload(events, &job.thread, job.kind)
                        && connection
                            .as_ref()
                            .is_some_and(|c| c.decoder.authenticated()),
                    "Upload cancelled"
                );
                if job.media_forward.is_some() {
                    let account = events.account.clone();
                    let id = pending.request.id;
                    let kind = job.kind;
                    db.call_with(StorageOperation::PrepareOutgoing, move |s| match kind {
                        TransferKind::File => s.file_forward_valid(&account, id),
                        _ => s.photo_forward_valid(&account, id),
                    })
                    .await?;
                }
                if pending.request.final_dispatch {
                    let account = events.account.clone();
                    let id = pending.request.id;
                    let kind = job.kind;
                    let thread = job.thread.clone();
                    let media_forward = job.media_forward.is_some();
                    Ok(Some(
                        db.call_with(StorageOperation::PrepareOutgoing, move |s| {
                            if media_forward {
                                match kind {
                                    TransferKind::File => s.begin_file_forward(&account, id),
                                    _ => s.begin_photo_forward(&account, id),
                                }
                            } else {
                                match kind {
                                    TransferKind::File => s.begin_attachment_dispatch(&account, id),
                                    TransferKind::Photo | TransferKind::Album => {
                                        s.begin_photo_dispatch(&account, id)
                                    }
                                    TransferKind::Voice => {
                                        let id = i64::try_from(id)?;
                                        s.begin_voice_dispatch(&account, &thread, id)?;
                                        Ok(Vec::new())
                                    }
                                }
                            }
                        })
                        .await?,
                    ))
                } else {
                    Ok(None)
                }
            }
            .await;
            // Move the sender out through replacement because PendingAuthorization aborts its group task on drop.
            let (dummy, _) = oneshot::channel();
            let reply = std::mem::replace(&mut pending.request.reply, dummy);
            let _ = reply.send(result);
        }
        let progress = *job.progress.borrow_and_update();
        let position = progress.batch;
        if intermediate_progress(
            job.batch.or(job.media_forward.as_ref().map(|_| 1)),
            progress,
        ) && (job.emitted != Some((progress.phase, progress.uploaded))
            || position != job.emitted_batch)
        {
            if let Some(request) = &job.media_forward {
                match job.kind {
                    TransferKind::File => {
                        file_forward::progress_event(events, request, progress).await?
                    }
                    _ => photo_forward::progress_event(events, request, progress).await?,
                }
            } else {
                emit_job(
                    events,
                    &job.thread,
                    job.request_id,
                    job.kind,
                    &job.batch,
                    progress,
                    None,
                )
                .await?;
            }
            job.emitted = Some((progress.phase, progress.uploaded));
            job.emitted_batch = position;
        }
        if job.task.is_finished() {
            let job = self.running.take().expect("finished upload");
            let outcome = job.task.await.unwrap_or(Outcome {
                media_forward: None,
                phase: FileTransferPhase::Unknown,
                accepted: Vec::new(),
                message: Some("Tác vụ gửi đã dừng. Kiểm tra hội thoại trước khi gửi lại.".into()),
            });
            let progress = *job.progress.borrow();
            if !outcome.accepted.is_empty() {
                // Album members can be recalled while the later members are uploading.
                // Publish the canonical committed rows from the runtime turn that also owns receive.
                let account = events.account.clone();
                let thread = job.thread.clone();
                let ids = outcome.accepted;
                let snapshot = db
                    .call_with(StorageOperation::LoadHistory, move |store| {
                        let messages = store.refresh_messages(&account, &thread, &ids)?;
                        if messages.is_empty() {
                            return Ok(None);
                        }
                        let conversation = store.upload_conversation(&account, &thread)?;
                        Ok(Some((messages, conversation)))
                    })
                    .await;
                match snapshot {
                    Ok(Some((messages, conversation))) => {
                        for message in messages {
                            events
                                .emit(LiveEvent::FileAccepted {
                                    kind: job.kind,
                                    account_id: events.account.clone(),
                                    thread: job.thread.clone(),
                                    request_id: job.request_id,
                                    message,
                                    conversation: conversation.clone(),
                                })
                                .await?;
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let _ = diagnostic(&error, LiveStage::Storage);
                    }
                }
            }
            if let Some(request) = &job.media_forward {
                forward_finished(
                    job.kind,
                    events,
                    request,
                    outcome
                        .media_forward
                        .unwrap_or(PhotoForwardOutcome::Unknown),
                )
                .await?;
            } else {
                emit_job(
                    events,
                    &job.thread,
                    job.request_id,
                    job.kind,
                    &job.batch,
                    Progress {
                        phase: outcome.phase,
                        ..progress
                    },
                    outcome.message.as_deref(),
                )
                .await?;
            }
        }
        Ok(())
    }
}
// Terminal batch status follows canonical FileAccepted publication in poll's
// finish branch. A worker watch update may arrive before JoinHandle::is_finished.
fn intermediate_progress(batch: Option<usize>, progress: Progress) -> bool {
    batch.is_none()
        || matches!(
            progress.phase,
            FileTransferPhase::Preparing
                | FileTransferPhase::Uploading
                | FileTransferPhase::WaitingForResource
                | FileTransferPhase::Finalizing
        )
}
async fn emit_job(
    events: &Events,
    thread: &str,
    request_id: u64,
    kind: TransferKind,
    batch: &Option<usize>,
    p: Progress,
    message: Option<&str>,
) -> Result<()> {
    if let Some(count) = batch {
        events
            .emit(batch_event(
                &events.account,
                thread,
                request_id,
                *count,
                p,
                message,
            ))
            .await
    } else {
        emit(events, thread, request_id, kind, p, message).await
    }
}
fn batch_event(
    account: &str,
    thread: &str,
    request_id: u64,
    count: usize,
    p: Progress,
    message: Option<&str>,
) -> LiveEvent {
    let position = p.batch.unwrap_or_default();
    LiveEvent::FilesTransfer {
        account_id: account.into(),
        thread: thread.into(),
        request_id,
        phase: p.phase,
        index: position.index,
        count,
        accepted: position.accepted,
        uploaded: p.uploaded,
        total: p.total,
        message: message.map(str::to_owned),
    }
}

async fn emit(
    events: &Events,
    thread: &str,
    request_id: u64,
    kind: TransferKind,
    p: Progress,
    message: Option<&str>,
) -> Result<()> {
    events
        .emit(LiveEvent::FileTransfer {
            kind,
            account_id: events.account.clone(),
            thread: thread.into(),
            request_id,
            phase: p.phase,
            uploaded: p.uploaded,
            total: p.total,
            message: message.map(str::to_owned),
        })
        .await
}
async fn cancelled(cancel: &AtomicBool) {
    while !cancel.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn permits_upload(events: &Events, thread: &str, kind: TransferKind) -> bool {
    events.privacy.read().is_ok_and(|privacy| {
        privacy.permits(thread)
            && (kind != TransferKind::Voice
                || (privacy.confirmed && privacy.status == LivePrivacyStatus::Ready))
    })
}

pub(super) fn voice_available(session: &VerifiedSession) -> bool {
    session.config().voice_recording_allowed
        && root_for(session, "file")
            .and_then(|root| {
                Ok(wire_voice::endpoint(
                    &root,
                    ThreadKind::Direct,
                    session.client_type(),
                )?)
            })
            .is_ok()
}
async fn authorize(
    tx: &mpsc::Sender<Authorization>,
    cancel: &AtomicBool,
    id: u64,
    final_dispatch: bool,
) -> Result<Option<Vec<u8>>> {
    let (reply, result) = oneshot::channel();
    tx.send(Authorization {
        final_dispatch,
        id,
        reply,
    })
    .await
    .map_err(|_| anyhow::anyhow!("Upload actor stopped"))?;
    if final_dispatch {
        return result
            .await
            .map_err(|_| anyhow::anyhow!("Upload actor stopped"))?;
    }
    tokio::select! {biased;result=result=>result.map_err(|_|anyhow::anyhow!("Upload actor stopped"))?,_=cancelled(cancel)=>anyhow::bail!("Upload cancelled")}
}

#[allow(clippy::too_many_arguments)]
async fn authorize_forward_destination(
    client: &reqwest::Client,
    session: &VerifiedSession,
    policy: &std::sync::RwLock<privacy::Projection>,
    request: &super::forward::ForwardRequest,
    requests: &mpsc::Sender<Authorization>,
    cancel: &AtomicBool,
    id: u64,
    final_dispatch: bool,
) -> Result<(Option<Vec<u8>>, Option<u64>)> {
    let proof = tokio::select! { biased;
        _=cancelled(cancel)=>anyhow::bail!("Media forward cancelled"),
        result=super::forward::verify_media_forward_group(client,session,policy,request)=>result?,
    };
    // The actor checks the complete direct-source encryption snapshot and
    // durable intent while continuing to service incoming pushes. Group
    // permission is separately verified here at each media side-effect boundary.
    let canonical = authorize(requests, cancel, id, final_dispatch).await?;
    let visibility = proof
        .as_ref()
        .map(|proof| proof.media_visibility(session.account_id(), request, policy))
        .transpose()?;
    Ok((canonical, visibility))
}
pub(super) struct Snapshot {
    pub file: File,
    pub checksum: String,
    pub size: u64,
}
fn anonymous_snapshot_file(profile: &Profile) -> Result<File> {
    let path = profile
        .paths
        .cache_dir
        .join(format!(".upload-{}", crate::domain::local_message_id()?));
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(&path)?;
    std::fs::remove_file(&path)?;
    Ok(file)
}
async fn forward_finished(
    kind: TransferKind,
    events: &Events,
    request: &super::forward::ForwardRequest,
    outcome: PhotoForwardOutcome,
) -> Result<()> {
    match kind {
        TransferKind::File => file_forward::finished(events, request, outcome).await,
        _ => photo_forward::finished(events, request, outcome).await,
    }
}
fn identity(meta: &std::fs::Metadata) -> (u64, u64, u64, i64, i64, i64, i64) {
    (
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    )
}
pub(super) fn snapshot(
    profile: &Profile,
    attachment: &Attachment,
    cancel: &AtomicBool,
) -> Result<Snapshot> {
    let inspected = Attachment::inspect(&attachment.path)?;
    anyhow::ensure!(inspected == *attachment, "Selected file changed");
    let mut input = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(&attachment.path)?;
    let before = input.metadata()?;
    anyhow::ensure!(
        before.is_file()
            && before.len() == attachment.size_bytes
            && attachment.matches_metadata(&before),
        "Selected file changed"
    );
    let mut output = anonymous_snapshot_file(profile)?;
    let mut hash = Md5::new();
    let mut total = 0;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        anyhow::ensure!(!cancel.load(Ordering::Acquire), "Upload cancelled");
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        anyhow::ensure!(total <= attachment.size_bytes, "Selected file changed");
        hash.update(&buffer[..count]);
        output.write_all(&buffer[..count])?;
    }
    anyhow::ensure!(
        total == attachment.size_bytes && identity(&before) == identity(&input.metadata()?),
        "Selected file changed"
    );
    output.seek(SeekFrom::Start(0))?;
    Ok(Snapshot {
        file: output,
        checksum: format!("{:x}", hash.finalize()),
        size: total,
    })
}
#[allow(clippy::too_many_arguments)]
async fn run(
    profile: Arc<Profile>,
    session: Arc<VerifiedSession>,
    db: DatabaseHandle,
    client: reqwest::Client,
    thread: String,
    input: UploadJob,
    cancel: Arc<AtomicBool>,
    progress: watch::Sender<Progress>,
    requests: mpsc::Sender<Authorization>,
    cache: Arc<Mutex<ResourceCache>>,
    photo_cache: Arc<Mutex<ResourceCache<wire_photo::PhotoUrls>>>,
    privacy: Arc<std::sync::RwLock<privacy::Projection>>,
) -> Outcome {
    let total = input.size();
    let photos = match input {
        UploadJob::FileForward(request) => {
            return file_forward::run(
                profile, session, db, client, request, cancel, progress, requests, cache, privacy,
            )
            .await;
        }

        UploadJob::PhotoForward(request) => {
            return photo_forward::run(
                profile,
                session,
                db,
                client,
                request,
                cancel,
                progress,
                requests,
                photo_cache,
                privacy,
            )
            .await;
        }

        UploadJob::Files(files) => {
            let specs = files
                .iter()
                .map(|file| {
                    (
                        wire_upload::normalized_file_name(&file.name),
                        file.size_bytes,
                    )
                })
                .collect::<Vec<_>>();
            let account = session.account_id().to_owned();
            let scope = thread.clone();
            if let Err(error) = db
                .call_with(StorageOperation::PrepareOutgoing, move |store| {
                    store.preflight_attachment_batch(&account, &scope, &specs)
                })
                .await
            {
                let _ = diagnostic(&error, LiveStage::Storage);
                return Outcome {
                    media_forward: None,
                    phase: FileTransferPhase::Failed,
                    accepted: Vec::new(),
                    message: Some(
                        "Chưa thể gửi danh sách tệp. Kiểm tra lượt gửi trước đó và quyền gửi."
                            .into(),
                    ),
                };
            }
            let mut accepted = Vec::new();
            let mut offset = 0;
            for (index, file) in files.into_iter().enumerate() {
                // Identity and bytes/phase must travel in the same watch snapshot.
                // A queued previous-member report can never acquire this member's index.
                progress.send_replace(Progress {
                    batch: Some(BatchPosition {
                        index,
                        accepted: accepted.len(),
                    }),
                    phase: FileTransferPhase::Preparing,
                    uploaded: offset,
                    total,
                });
                let size = file.size_bytes;
                let result = run_one(
                    profile.clone(),
                    session.clone(),
                    db.clone(),
                    client.clone(),
                    thread.clone(),
                    UploadInput::File(file),
                    cancel.clone(),
                    progress.clone(),
                    requests.clone(),
                    cache.clone(),
                    photo_cache.clone(),
                    None,
                    (offset, total),
                )
                .await;
                if let Some(upload) = result.accepted {
                    accepted.push(upload.message_id);
                    offset += size;
                }
                if result.phase != FileTransferPhase::Accepted {
                    return Outcome {
                        media_forward: None,
                        phase: result.phase,
                        accepted,
                        message: result.message.map(str::to_owned),
                    };
                }
            }
            progress.send_replace(Progress {
                batch: Some(BatchPosition {
                    index: accepted.len() - 1,
                    accepted: accepted.len(),
                }),
                phase: FileTransferPhase::Accepted,
                uploaded: total,
                total,
            });
            return Outcome {
                media_forward: None,
                phase: FileTransferPhase::Accepted,
                accepted,
                message: None,
            };
        }
        UploadJob::Album(photos) => photos,
        UploadJob::Voice(recording) => {
            return run_voice(
                session, db, client, thread, recording, cancel, progress, requests,
            )
            .await
        }
        UploadJob::Single(input) => {
            let result = run_one(
                profile,
                session,
                db,
                client,
                thread,
                input,
                cancel,
                progress,
                requests,
                cache,
                photo_cache,
                None,
                (0, total),
            )
            .await;
            return Outcome {
                media_forward: None,
                phase: result.phase,
                accepted: result
                    .accepted
                    .into_iter()
                    .map(|accepted| accepted.message_id)
                    .collect(),
                message: result.message.map(str::to_owned),
            };
        }
    };
    let count = photos.len();
    let specs = photos
        .iter()
        .map(|photo| photo_spec(photo, String::new()))
        .collect::<Vec<_>>();
    let account = session.account_id().to_owned();
    let scope = thread.clone();
    if let Err(error) = db
        .call_with(StorageOperation::PrepareOutgoing, move |store| {
            store.preflight_album(&account, &scope, &specs)
        })
        .await
    {
        let _ = diagnostic(&error, LiveStage::Storage);
        return Outcome {
            media_forward: None,
            phase: FileTransferPhase::Failed,
            accepted: Vec::new(),
            message: Some(
                "Chưa thể gửi album. Kiểm tra lượt gửi ảnh trước đó và quyền gửi.".into(),
            ),
        };
    }
    let mut accepted = Vec::with_capacity(count);
    let mut layout_id = None;
    let mut offset = 0;
    for (index, photo) in photos.into_iter().enumerate() {
        let size = photo.size_bytes();
        let position = AlbumPosition {
            layout_id,
            index: index as u32,
            count: count as u32,
        };
        let result = run_one(
            profile.clone(),
            session.clone(),
            db.clone(),
            client.clone(),
            thread.clone(),
            UploadInput::Photo {
                photo,
                caption: String::new(),
            },
            cancel.clone(),
            progress.clone(),
            requests.clone(),
            cache.clone(),
            photo_cache.clone(),
            Some(position),
            (offset, total),
        )
        .await;
        if let Some(upload) = result.accepted {
            layout_id.get_or_insert(upload.client_id);
            accepted.push(upload.message_id);
            offset += size;
        }
        if result.phase != FileTransferPhase::Accepted || layout_id.is_none() {
            let committed = accepted.len();
            let unknown = result.phase == FileTransferPhase::Unknown;
            let local_failure = result.phase == FileTransferPhase::AcceptedLocalFailure;
            let (phase, message) = if committed > 0 {
                let suffix = if unknown {
                    " Kết quả của ảnh đang gửi chưa rõ."
                } else if local_failure {
                    " Zalo đã nhận thêm một ảnh đang chờ lưu xác nhận."
                } else {
                    ""
                };
                (FileTransferPhase::Partial, format!("Đã lưu xác nhận {committed}/{count} ảnh.{suffix} Hãy kiểm tra hội thoại trước khi gửi lại."))
            } else if unknown {
                (FileTransferPhase::Unknown, "Chưa xác nhận được kết quả gửi album. Hãy kiểm tra hội thoại trước khi gửi lại.".into())
            } else if local_failure {
                (FileTransferPhase::AcceptedLocalFailure, "Zalo đã nhận một ảnh. Ứng dụng chưa lưu được xác nhận. Hãy kiểm tra hội thoại trước khi gửi lại.".into())
            } else if result.phase == FileTransferPhase::Cancelled {
                (
                    FileTransferPhase::Cancelled,
                    "Đã hủy gửi album. Các ảnh đã chọn được giữ lại.".into(),
                )
            } else {
                (
                    FileTransferPhase::Failed,
                    "Chưa gửi được album. Các ảnh đã chọn được giữ lại.".into(),
                )
            };
            return Outcome {
                media_forward: None,
                phase,
                accepted,
                message: Some(message),
            };
        }
    }
    Outcome {
        media_forward: None,
        phase: FileTransferPhase::Accepted,
        accepted,
        message: None,
    }
}

fn photo_spec(photo: &PreparedPhoto, caption: String) -> PhotoSpec {
    PhotoSpec {
        caption,
        width: photo.width(),
        height: photo.height(),
        size: photo.size_bytes(),
        checksum: photo.0.checksum.clone(),
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_voice(
    session: Arc<VerifiedSession>,
    db: DatabaseHandle,
    client: reqwest::Client,
    thread: String,
    recording: PreparedVoice,
    cancel: Arc<AtomicBool>,
    progress: watch::Sender<Progress>,
    requests: mpsc::Sender<Authorization>,
) -> Outcome {
    let mut reserved = None;
    let mut dispatched = false;
    let mut acknowledged = false;
    let result: Result<()> = async {
        let target = Target::from_thread(&thread)?;
        let mut url = wire_voice::endpoint(
            &root_for(&session, "file")?,
            target.kind,
            session.client_type(),
        )?;
        let account = session.account_id().to_owned();
        let scope = thread.clone();
        let checksum = Sha256::digest(recording.bytes()).into();
        let id = db
            .call_with(StorageOperation::PrepareOutgoing, move |s| {
                s.reserve_voice(&account, &scope, checksum, now_ms())
            })
            .await?;
        reserved = Some(id);
        let id = u64::try_from(id)?;
        let parameters = wire_voice::message_parameters(&target, id)?;
        let encrypted = session.encrypt_payload(&serde_json::to_vec(&parameters)?)?;
        url.query_pairs_mut().append_pair("params", &encrypted);
        let cookie = session
            .authorization_cookie(&url)
            .ok_or(WireError::Invalid)?;
        let boundary = format!("zalo-native-{:032x}", rand::random::<u128>());
        let body = voice_multipart(&boundary, recording.bytes());
        let total = recording.bytes().len() as u64;
        let request = client
            .post(url)
            .header("User-Agent", session.client_type().user_agent().ok_or(WireError::Unsupported)?)
            .header("Cookie", cookie)
            .header("Content-Type", format!("multipart/form-data; boundary={boundary}"))
            .body(body);

        authorize(&requests, &cancel, id, true).await?;
        anyhow::ensure!(!cancel.load(Ordering::Acquire), "Voice dispatch cancelled");
        progress.send_replace(Progress { batch: None, phase: FileTransferPhase::Finalizing, uploaded: 0, total });
        dispatched = true;
        let payload = tokio::select! {
            biased;
            result = async {
                let response = request.send().await.map_err(|_| anyhow::anyhow!("Voice request failed"))?;
                read_response(response, &session).await
            } => result?,
            _ = cancelled(&cancel) => anyhow::bail!("Voice dispatch cancelled"),
        };
        let ack = voice_ack(&payload, &target, id)?;
        acknowledged = true;
        let account = session.account_id().to_owned();
        let id = i64::try_from(id)?;
        db.call_with(StorageOperation::PersistAck, move |s| {
            s.record_voice_ack(&account, id, &ack.server_id)
        }).await?;
        Ok(())
    }.await;
    let accepted = || Outcome {
        media_forward: None,
        phase: FileTransferPhase::Accepted,
        accepted: Vec::new(),
        message: Some("Zalo đã nhận tin nhắn thoại.".into()),
    };
    let Err(error) = result else {
        return accepted();
    };
    if error.downcast_ref::<StorageContext>().is_some() {
        let _ = diagnostic(&error, LiveStage::Storage);
    }
    let rejected = wire_error(&error)
        .is_some_and(|e| matches!(e, WireError::Service(_) | WireError::Authentication));
    let unknown = dispatched && !rejected;
    if let Some(id) = reserved.filter(|_| !acknowledged) {
        let account = session.account_id().to_owned();
        match db
            .call_with(StorageOperation::FailOutgoing, move |s| {
                s.finish_voice_failure(&account, id, unknown)
            })
            .await
        {
            Ok(true) => return accepted(),
            Ok(false) => {}
            Err(error) => {
                let _ = diagnostic(&error, LiveStage::Storage);
            }
        }
    }
    let (phase, message) = if acknowledged {
        (
            FileTransferPhase::AcceptedLocalFailure,
            "Zalo đã nhận tin nhắn thoại. Chưa lưu được xác nhận trên thiết bị.",
        )
    } else if unknown {
        (
            FileTransferPhase::Unknown,
            "Chưa xác nhận được tin nhắn thoại đã gửi. Hãy kiểm tra hội thoại trước khi gửi lại.",
        )
    } else if cancel.load(Ordering::Acquire) {
        (
            FileTransferPhase::Cancelled,
            "Đã hủy gửi. Bản ghi âm được giữ lại.",
        )
    } else {
        (
            FileTransferPhase::Failed,
            "Chưa gửi được tin nhắn thoại. Bản ghi âm được giữ lại.",
        )
    };
    Outcome {
        media_forward: None,
        phase,
        accepted: Vec::new(),
        message: Some(message.into()),
    }
}

fn voice_multipart(boundary: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"fileContent\"; filename=\"voice.mp3\"\r\nContent-Type: audio/mpeg\r\n\r\n"
    ).into_bytes();
    body.reserve(bytes.len() + boundary.len() + 8);
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn voice_ack(payload: &Value, target: &Target, id: u64) -> Result<wire::SendAck, WireError> {
    let ack = wire::send_ack(payload)?;
    let data = &payload["data"];
    let expected_client = id.to_string();
    for key in ["clientId", "cliMsgId"] {
        if let Some(value) = data.get(key) {
            if wire::id_string(value)? != expected_client {
                return Err(WireError::Invalid);
            }
        }
    }
    let (recipient, unexpected) = match target.kind {
        ThreadKind::Direct => ("toid", "grid"),
        ThreadKind::Group => ("grid", "toid"),
    };
    if data.get(unexpected).is_some() {
        return Err(WireError::Invalid);
    }
    if let Some(value) = data.get(recipient) {
        if wire::id_string(value)? != target.remote_id {
            return Err(WireError::Invalid);
        }
    }
    Ok(ack)
}

#[allow(clippy::too_many_arguments)]
async fn run_one(
    profile: Arc<Profile>,
    session: Arc<VerifiedSession>,
    db: DatabaseHandle,
    client: reqwest::Client,
    thread: String,
    input: UploadInput,
    cancel: Arc<AtomicBool>,
    progress: watch::Sender<Progress>,
    requests: mpsc::Sender<Authorization>,
    cache: Arc<Mutex<ResourceCache>>,
    photo_cache: Arc<Mutex<ResourceCache<wire_photo::PhotoUrls>>>,
    position: Option<AlbumPosition>,
    (progress_offset, progress_total): (u64, u64),
) -> SingleOutcome {
    let mut reserved = None;
    let mut permitted = false;
    let mut dispatched = false;
    let mut acknowledged = false;
    let kind = input.kind();
    let batch = progress.borrow().batch;
    let report = |phase, uploaded, source_size| {
        let phase = if progress_offset + source_size < progress_total {
            FileTransferPhase::Uploading
        } else {
            phase
        };
        progress.send_replace(Progress {
            batch,
            phase,
            uploaded: progress_offset + uploaded,
            total: progress_total,
        });
    };
    let result: Result<AcceptedUpload> = async {
        let name=input.name();
        let original=matches!(&input, UploadInput::Photo{photo,..} if photo.resolution()==PhotoResolution::Original);
        if original {
            let eligible=tokio::select!{biased;
                result=original_photo::entitled(&client,&session)=>result.unwrap_or(false),
                _=cancelled(&cancel)=>false,
            };
            anyhow::ensure!(eligible,"Original photo is unavailable");
        }
        let mut source=match &input {
            UploadInput::File(attachment)=>{let copied=attachment.clone();let p=profile.clone();let c=cancel.clone();tokio::task::spawn_blocking(move||snapshot(&p,&copied,&c)).await??},
            UploadInput::Photo{photo,..}=>Snapshot{file:photo.0.file.try_clone()?,checksum:photo.0.checksum.clone(),size:photo.size_bytes()},
        };
        anyhow::ensure!(!cancel.load(Ordering::Acquire),"Upload cancelled");
        let account=session.account_id().to_owned();let t=thread.clone();
        let (id, album)=match &input {
            UploadInput::File(_)=>{let spec=AttachmentSpec{file_name:wire_upload::normalized_file_name(&name),size:source.size,checksum:source.checksum.clone()};(db.call_with(StorageOperation::PrepareOutgoing,move|s|s.reserve_attachment(&account,&t,&spec,now_ms())).await?, None)},
            UploadInput::Photo{photo,caption}=>{
                let spec = photo_spec(photo, caption.clone());
                let resolution = photo.resolution();
                db.call_with(StorageOperation::PrepareOutgoing, move |s| {
                    if let Some(position) = position {
                        let (id, member) = s.reserve_album_photo(&account, &t, &spec, position, now_ms())?;
                        Ok((id, Some(member)))
                    } else {
                        Ok((s.reserve_photo_resolution(&account, &t, &spec, resolution, now_ms())?, None))
                    }
                }).await?
            },
        };reserved=Some(id);
        authorize(&requests,&cancel,id,false).await?;
        let target=Target::from_thread(&thread)?;let final_root=root_for(&session,"file")?;
        use crate::protocol::bootstrap::PhotoUploadRoute;
        let photo_route=if original {Some(PhotoUploadRoute::Original)} else {session.config().photo_upload_route};
        let upload_root=match (kind,photo_route) {
            (TransferKind::Photo,Some(PhotoUploadRoute::Photo))=>root_for(&session,"up_file")?,
            (TransferKind::Photo,Some(PhotoUploadRoute::Original))=>root_for(&session,crate::protocol::original_photo::UPLOAD_SERVICE)?,
            _=>final_root.clone(),
        };
        let chunk_size=session.config().file_chunk_size;let total=source.size.div_ceil(chunk_size as u64);
        let mut file_resource=None;let mut photo_resource=None;let mut uploaded=0u64;
        if kind==TransferKind::File {
            let(file_id,url)=file_resource::upload(&client,&session,&target,&name,id,&source,&cancel,&cache,|phase,bytes|report(phase,bytes,source.size)).await?;
            file_resource=Some((file_id,Some(url)));
            uploaded=source.size;
        } else {
        for index in 1..=total {
            anyhow::ensure!(!cancel.load(Ordering::Acquire),"Upload cancelled");
            let wanted=(source.size-uploaded).min(chunk_size as u64) as usize;let mut bytes=vec![0;wanted];
            let offset=uploaded;
            let(next_source,bytes)=tokio::task::spawn_blocking(move||->Result<_>{source.file.read_exact_at(&mut bytes,offset)?;Ok((source,bytes))}).await??;source=next_source;
            let params=wire_upload::chunk_parameters(&target,&name,source.size,id,session.imei(),index,total)?;
            let mut url=if kind==TransferKind::File{wire_upload::endpoint(&upload_root,target.kind,session.client_type(),true)?}else{wire_photo::endpoint(&upload_root,target.kind,session.client_type(),Some(photo_route.ok_or(WireError::Unsupported)?))?};
            url.query_pairs_mut().append_pair("params",&session.encrypt_payload(&serde_json::to_vec(&params)?)?);
            let boundary=format!("zalo-native-{id}-{index}");let filename=name.replace('"',"%22");
            let mut body=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"chunkContent\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
            body.extend_from_slice(&bytes);body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
            let cookie=session.authorization_cookie(&url).ok_or(WireError::Invalid)?;
            let request=async {let response=client.post(url).header("Cookie",cookie).header("Content-Type",format!("multipart/form-data; boundary={boundary}")).body(body).send().await?;upload_response(response,&session).await};
            let payload=tokio::select!{biased;r=request=>r?,_=cancelled(&cancel)=>anyhow::bail!("Upload cancelled")};
            uploaded += wanted as u64;
            report(FileTransferPhase::Uploading, uploaded, source.size);
            let finished=match kind {
                TransferKind::File=>match wire_upload::chunk_result(&payload)? {wire_upload::ChunkResult::Continue=>false,wire_upload::ChunkResult::Finished{file_id,url}=>{file_resource=Some((file_id,url));true}},
                TransferKind::Photo=>match wire_photo::chunk_result(&payload)? {wire_photo::PhotoChunkResult::Continue=>false,wire_photo::PhotoChunkResult::Finished{photo_id,urls}=>{photo_resource=Some((photo_id,urls));true}},
                TransferKind::Album | TransferKind::Voice => unreachable!("Only single photo or file is uploaded here"),
            };
            if finished{anyhow::ensure!(index==total||payload.get("error_code").and_then(Value::as_i64)==Some(1),"Premature resource completion");break}
            anyhow::ensure!(index<total,"Missing resource completion");
        }
        }
        report(FileTransferPhase::WaitingForResource, uploaded, source.size);
        let account=session.account_id().to_owned();
        match &input {
            UploadInput::File(_)=>{
                let(file_id,url)=file_resource.ok_or(WireError::Invalid)?;
                let url=url.ok_or(WireError::Invalid)?;
                let extension=wire_upload::source_extension(&name);let parameters=wire_upload::message_parameters(&target,&name,&extension,source.size,&source.checksum,id,session.imei(),&file_id,&url)?;
                let content=wire_upload::media_content(&name,&extension,source.size,&source.checksum,&url)?;
                let resource=AttachmentResource{file_id,file_url:url,checksum:source.checksum.clone(),parameters,content};db.call_with(StorageOperation::PrepareOutgoing,move|s|s.attachment_resource_ready(&account,id,&resource)).await?;
            },
            UploadInput::Photo{photo,caption}=>{
                let(photo_id,urls)=photo_resource.ok_or(WireError::Invalid)?;
                let urls=if let Some(urls)=urls{urls}else{tokio::time::timeout(Duration::from_secs(wire_upload::RESOURCE_TTL_SECS),async{loop{anyhow::ensure!(!cancel.load(Ordering::Acquire),"Upload cancelled");if let Some(urls)=photo_cache.lock().ok().and_then(|c|c.get(&photo_id)){break Ok::<_,anyhow::Error>(urls)}tokio::time::sleep(Duration::from_millis(50)).await;}}).await??};
                let mut parameters=wire_photo::message_parameters(&target,&photo_id,id,caption,photo.width(),photo.height(),session.imei(),&urls)?;
                if original {
                    anyhow::ensure!(urls.matches_original(source.size),"Missing original photo resource proof");
                    parameters["jcp"]=json!("{\"is_original\":1}");
                }
                let mut content=wire_photo::content_for_resolution(caption,photo.width(),photo.height(),&urls,photo.resolution())?;
                if let Some(member) = album {
                    member.apply_to_message_parameters(&mut parameters, session.config().photo_album_extra_metadata)?;
                    content = member.apply_to_media_content(&content)?;
                }
                let resource=PhotoResource{photo_id,parameters,content};db.call_with(StorageOperation::PrepareOutgoing,move|s|s.photo_resource_ready(&account,id,&resource)).await?;
            },
        }
        report(FileTransferPhase::Finalizing, uploaded, source.size);
        let canonical=authorize(&requests,&cancel,id,true).await?.ok_or(WireError::Invalid)?;permitted=true;
        anyhow::ensure!(!cancel.load(Ordering::Acquire),"Upload cancelled after dispatch permit");
        let params=session.encrypt_payload(&canonical)?;let body=url::form_urlencoded::Serializer::new(String::new()).append_pair("params",&params).finish();
        let final_url=if kind==TransferKind::File{wire_upload::endpoint(&final_root,target.kind,session.client_type(),false)?}else{wire_photo::endpoint(&final_root,target.kind,session.client_type(),None)?};
        anyhow::ensure!(!cancel.load(Ordering::Acquire),"Upload cancelled before dispatch");
        dispatched=true;
        let payload=tokio::select!{biased;r=authenticated_request(&client,&session,final_url,Some(body))=>r?,_=cancelled(&cancel)=>anyhow::bail!("Upload cancelled after dispatch")};
        let ack=wire::send_ack(&payload)?;acknowledged=true;let account=session.account_id().to_owned();
        let (message, _) = db.call_with(StorageOperation::PersistAck,move|s|match kind{TransferKind::File=>{s.record_attachment_ack(&account,id,&ack.server_id,ack.timestamp_ms)?;s.accept_attachment(&account,id)},TransferKind::Photo | TransferKind::Album=>{s.record_photo_ack(&account,id,&ack.server_id,ack.timestamp_ms)?;s.accept_photo(&account,id)},TransferKind::Voice => unreachable!("Voice has a separate dispatch")}).await?;
        Ok(AcceptedUpload { client_id: id, message_id: message.id })
    }.await;
    match result {
        Ok(accepted) => SingleOutcome {
            phase: FileTransferPhase::Accepted,
            accepted: Some(accepted),
            message: None,
        },
        Err(error) => {
            // Error bodies, file paths, remote URLs and message contents never enter UI diagnostics.
            if error.downcast_ref::<StorageContext>().is_some() {
                let _ = diagnostic(&error, LiveStage::Storage);
            }
            let known_rejection = wire_error(&error)
                .is_some_and(|e| matches!(e, WireError::Service(_) | WireError::Authentication));
            let unknown = dispatched && !known_rejection;
            if let Some(id) = reserved {
                let account = session.account_id().to_owned();
                // Cleanup and confirmation share one serialized store job. A correlated own
                // push already accepted by receive cannot be downgraded by a lost HTTP result.
                let confirmed = db
                    .call_with(StorageOperation::FailOutgoing, move |store| {
                        use crate::store::attachments::AttachmentState;
                        if permitted {
                            match kind {
                                TransferKind::File => {
                                    store.fail_attachment_dispatch(&account, id, unknown)?
                                }
                                TransferKind::Photo | TransferKind::Album => {
                                    store.fail_photo_dispatch(&account, id, unknown)?
                                }
                                TransferKind::Voice => {
                                    unreachable!("Voice has a separate dispatch")
                                }
                            };
                        } else {
                            match kind {
                                TransferKind::File => store.interrupt_attachment(&account, id)?,
                                TransferKind::Photo | TransferKind::Album => {
                                    store.interrupt_photo(&account, id)?
                                }
                                TransferKind::Voice => {
                                    unreachable!("Voice has a separate dispatch")
                                }
                            };
                        }
                        match match kind {
                            TransferKind::File => store.attachment_state(&account, id)?,
                            TransferKind::Photo | TransferKind::Album => {
                                store.photo_state(&account, id)?
                            }
                            TransferKind::Voice => unreachable!("Voice has a separate dispatch"),
                        } {
                            Some(AttachmentState::Accepted | AttachmentState::Acknowledged) => {
                                Ok(Some(match kind {
                                    TransferKind::File => store.accept_attachment(&account, id),
                                    TransferKind::Photo | TransferKind::Album => {
                                        store.accept_photo(&account, id)
                                    }
                                    TransferKind::Voice => {
                                        unreachable!("Voice has a separate dispatch")
                                    }
                                }))
                            }
                            _ => Ok(None),
                        }
                    })
                    .await;
                match confirmed {
                    Ok(Some(Ok((message, _)))) => {
                        return SingleOutcome {
                            phase: FileTransferPhase::Accepted,
                            accepted: Some(AcceptedUpload {
                                client_id: id,
                                message_id: message.id,
                            }),
                            message: None,
                        }
                    }
                    Ok(Some(Err(error))) => {
                        acknowledged = true;
                        let _ = diagnostic(
                            &storage_result::<()>(StorageOperation::PersistAck, Err(error))
                                .unwrap_err(),
                            LiveStage::Storage,
                        );
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let _ = diagnostic(&error, LiveStage::Storage);
                    }
                }
            }
            let (phase, message) = if acknowledged {
                (
                    FileTransferPhase::AcceptedLocalFailure,
                    "Máy chủ đã nhận tệp; lịch sử trên máy sẽ được khôi phục. Không gửi lại.",
                )
            } else if unknown {
                (
                    FileTransferPhase::Unknown,
                    "Chưa xác nhận được kết quả gửi tệp. Kiểm tra hội thoại trước khi gửi lại.",
                )
            } else if cancel.load(Ordering::Acquire) {
                (
                    FileTransferPhase::Cancelled,
                    "Đã hủy gửi tệp. Tệp đã chọn được giữ lại.",
                )
            } else {
                (FileTransferPhase::Failed,"Chưa gửi được tệp. Tệp đã chọn được giữ lại; hãy kiểm tra kết nối và quyền gửi.")
            };
            SingleOutcome {
                phase,
                accepted: None,
                message: Some(message),
            }
        }
    }
}
async fn upload_response(
    mut response: reqwest::Response,
    session: &VerifiedSession,
) -> Result<Value> {
    anyhow::ensure!(
        response.status() == reqwest::StatusCode::OK,
        "Upload HTTP failure"
    );
    anyhow::ensure!(
        response
            .content_length()
            .is_none_or(|n| n <= wire::MAX_FRAME as u64),
        "Upload response too large"
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        anyhow::ensure!(
            bytes.len() + chunk.len() <= wire::MAX_FRAME,
            "Upload response too large"
        );
        bytes.extend_from_slice(&chunk)
    }
    let outer: Value = serde_json::from_slice(&bytes)?;
    wire::service_code(&outer)?;
    let plaintext = session.decrypt_payload(
        outer
            .get("data")
            .and_then(Value::as_str)
            .ok_or(WireError::Invalid)?,
    )?;
    anyhow::ensure!(
        plaintext.len() <= wire::MAX_INFLATED,
        "Upload response too large"
    );
    Ok(serde_json::from_slice(&plaintext)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batch_terminal_watch_waits_for_canonical_finish_publication() {
        for phase in [
            FileTransferPhase::Accepted,
            FileTransferPhase::Unknown,
            FileTransferPhase::Failed,
            FileTransferPhase::Cancelled,
            FileTransferPhase::AcceptedLocalFailure,
            FileTransferPhase::Partial,
        ] {
            let progress = Progress {
                batch: Some(BatchPosition {
                    index: 1,
                    accepted: 2,
                }),
                phase,
                uploaded: 20,
                total: 20,
            };
            assert!(!intermediate_progress(Some(2), progress));
            // The original single-file/album watch behavior stays unchanged.
            assert!(intermediate_progress(None, progress));
        }
        let progress = Progress {
            batch: Some(BatchPosition {
                index: 1,
                accepted: 1,
            }),
            phase: FileTransferPhase::Preparing,
            uploaded: 10,
            total: 20,
        };
        assert!(intermediate_progress(Some(2), progress));
    }

    #[test]
    fn queued_batch_progress_keeps_its_member_identity_across_boundary() {
        let (tx, mut rx) = watch::channel(Progress {
            batch: Some(BatchPosition {
                index: 0,
                accepted: 0,
            }),
            phase: FileTransferPhase::Finalizing,
            uploaded: 10,
            total: 20,
        });
        // The actor captured file one's snapshot just before the worker advanced.
        let queued = *rx.borrow_and_update();
        tx.send_replace(Progress {
            batch: Some(BatchPosition {
                index: 1,
                accepted: 1,
            }),
            phase: FileTransferPhase::Preparing,
            uploaded: 10,
            total: 20,
        });
        let LiveEvent::FilesTransfer {
            phase,
            index,
            accepted,
            uploaded,
            ..
        } = batch_event("11", "d:22", 1, 2, queued, None)
        else {
            panic!("batch event")
        };
        assert_eq!(phase, FileTransferPhase::Finalizing);
        assert_eq!((index, accepted, uploaded), (0, 0, 10));
        let next = *rx.borrow_and_update();
        let LiveEvent::FilesTransfer {
            phase,
            index,
            accepted,
            uploaded,
            ..
        } = batch_event("11", "d:22", 1, 2, next, None)
        else {
            panic!("batch event")
        };
        assert_eq!(phase, FileTransferPhase::Preparing);
        assert_eq!((index, accepted, uploaded), (1, 1, 10));
    }

    #[test]
    fn voice_ack_rejects_explicit_client_or_recipient_conflicts() {
        let direct = Target::from_thread("d:22").unwrap();
        let group = Target::from_thread("g:22").unwrap();
        let plain = json!({"error_code":0,"data":{"msgId":"901"}});
        assert!(voice_ack(&plain, &direct, 1000).is_ok());
        let checked = json!({"error_code":0,"data":{"msgId":"901","grid":22,"cliMsgId":1000,"clientId":"1000"}});
        assert!(voice_ack(&checked, &group, 1000).is_ok());
        assert!(voice_ack(&checked, &group, 1001).is_err());
        assert!(voice_ack(&checked, &direct, 1000).is_err());
        let wrong_direct =
            json!({"error_code":0,"data":{"msgId":"901","toid":"33","cliMsgId":"1000"}});
        assert!(voice_ack(&wrong_direct, &direct, 1000).is_err());
    }

    #[test]
    fn control_cache_is_bounded_and_conflict_stays_invalid_until_expiration() {
        let mut cache: ResourceCache<String> = ResourceCache::default();
        cache.insert("7".into(), "https://example.test/a".into());
        cache.insert("7".into(), "https://example.test/b".into());
        cache.insert("7".into(), "https://example.test/a".into());
        assert_eq!(cache.get("7"), None);
        for id in 1..=100 {
            cache.insert(id.to_string(), "https://example.test/x".into())
        }
        assert_eq!(cache.entries.len(), wire_upload::MAX_CONTROL_CACHE);
    }
    #[test]
    fn snapshot_is_private_unlinked_hashes_exact_bytes_and_rejects_replaced_selection() {
        let root = std::env::temp_dir().join(format!(
            "zalo-upload-snapshot-{}",
            crate::domain::local_message_id().unwrap()
        ));
        let profile = Profile::at_root(&root, "synthetic").unwrap();
        let path = root.join("synthetic.txt");
        std::fs::write(&path, b"abc").unwrap();
        let selected = Attachment::inspect(&path).unwrap();
        let cancel = AtomicBool::new(false);
        let mut snap = snapshot(&profile, &selected, &cancel).unwrap();
        assert_eq!(snap.checksum, "900150983cd24fb0d6963f7d28e17f72");
        std::fs::write(&path, b"xyz").unwrap();
        let mut bytes = Vec::new();
        snap.file.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"abc");
        assert!(snapshot(&profile, &selected, &cancel).is_err());
        assert!(!std::fs::read_dir(&profile.paths.cache_dir)
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".upload-")));
        drop(snap);
        drop(profile);
        std::fs::remove_dir_all(root).unwrap();
    }
}

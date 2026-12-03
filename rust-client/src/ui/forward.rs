//! Scoped recipients for ordinary text forwarding and single-media forwarding.
use super::{visuals, NativeApp};
use crate::{
    app::live::{
        FileTransferPhase, ForwardBatchResult, ForwardOutcome, ForwardTarget, LiveCommand,
        LiveConnection, LiveEvent, LivePrivacyStatus, LiveWorker, PhotoForwardOutcome,
        MAX_FILE_FORWARD_BYTES, MAX_FORWARD_BATCH, MAX_PHOTO_FORWARD_BYTES,
    },
    domain::{reply::valid_source_id, Conversation, Message},
};
use eframe::egui::{self, vec2, RichText};
use std::borrow::Cow;

const MAX_PAGE: usize = 25;

#[cfg(test)]
pub(super) fn photo_fixture_state(scene: &str) -> Option<&str> {
    scene.strip_prefix("photo-").or_else(|| {
        scene.strip_prefix("group-").filter(|state| {
            matches!(
                *state,
                "ready" | "sending" | "unknown" | "local-failure" | "failed" | "accepted"
            )
        })
    })
}

#[cfg(test)]
pub(super) fn file_fixture_state(scene: &str) -> Option<&str> {
    scene
        .strip_prefix("file-group-")
        .or_else(|| scene.strip_prefix("file-"))
        .filter(|state| {
            matches!(
                *state,
                "ready" | "sending" | "unknown" | "local-failure" | "failed" | "accepted"
            )
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SourceKind {
    Text,
    Photo,
    File,
}

#[derive(Clone, PartialEq, Eq)]
struct Source {
    kind: SourceKind,
    account: String,
    auth: Option<u64>,
    thread: String,
    page: u64,
    message: String,
}

struct Request {
    source: Source,
    targets: Vec<String>,
    id: u64,
}

struct Recipient {
    target: ForwardTarget,
    result: Option<ForwardOutcome>,
}

#[derive(Default)]
struct MediaStatus {
    phase: Option<FileTransferPhase>,
    uploaded: u64,
    total: u64,
    cancel_pending: bool,
    outcome: Option<PhotoForwardOutcome>,
}

struct Picker {
    media: MediaStatus,
    source: Source,
    search: String,
    query: String,
    entries: Vec<ForwardTarget>,
    selected: Vec<Recipient>,
    show_selected: bool,
    lookup_id: Option<u64>,
    submitted: bool,
    error: Option<&'static str>,
}

fn media_retryable(outcome: PhotoForwardOutcome) -> bool {
    matches!(
        outcome,
        PhotoForwardOutcome::Rejected
            | PhotoForwardOutcome::Unavailable
            | PhotoForwardOutcome::Cancelled
    )
}

fn retryable(outcome: ForwardOutcome) -> bool {
    matches!(
        outcome,
        ForwardOutcome::Rejected | ForwardOutcome::Unavailable
    )
}

impl Picker {
    fn new(source: Source) -> Self {
        Self {
            media: MediaStatus::default(),
            source,
            search: String::new(),
            query: String::new(),
            entries: Vec::new(),
            selected: Vec::new(),
            show_selected: false,
            lookup_id: None,
            submitted: false,
            error: None,
        }
    }

    fn selected(&self, thread: &str) -> bool {
        self.selected
            .iter()
            .any(|recipient| recipient.target.thread_id == thread)
    }

    fn toggle(&mut self, target: ForwardTarget) {
        if let Some(index) = self
            .selected
            .iter()
            .position(|recipient| recipient.target.thread_id == target.thread_id)
        {
            self.selected.remove(index);
        } else if self.source.kind != SourceKind::Text {
            self.selected.clear();
            self.selected.push(Recipient {
                target,
                result: None,
            });
        } else if self.selected.len() < MAX_FORWARD_BATCH {
            self.selected.push(Recipient {
                target,
                result: None,
            });
        }
    }

    fn can_restart(&self) -> bool {
        self.source.kind == SourceKind::Text
            || self.media.outcome.is_some_and(|outcome| {
                !matches!(
                    outcome,
                    PhotoForwardOutcome::Unknown | PhotoForwardOutcome::AcceptedLocalFailure
                )
            })
    }
    fn send_targets(&self) -> Vec<String> {
        if self.source.kind != SourceKind::Text
            && self.submitted
            && !self.media.outcome.is_some_and(media_retryable)
        {
            return Vec::new();
        }
        self.selected
            .iter()
            .filter(|recipient| {
                self.source.kind != SourceKind::Text
                    || !self.submitted
                    || recipient.result.is_some_and(retryable)
            })
            .map(|recipient| recipient.target.thread_id.clone())
            .collect()
    }

    fn retain_recipients(
        &mut self,
        conversations: &[Conversation],
        visible: impl Fn(&str) -> bool,
    ) {
        let account = &self.source.account;
        let eligible = |thread: &str| {
            visible(thread)
                && (thread
                    .strip_prefix("d:")
                    .is_some_and(|peer| peer != account && valid_source_id(peer))
                    || (thread.strip_prefix("g:").is_some_and(valid_source_id)
                        && !conversations
                            .iter()
                            .any(|item| item.id == thread && item.group_left)))
        };
        self.entries.retain(|entry| eligible(&entry.thread_id));
        self.selected
            .retain(|recipient| eligible(&recipient.target.thread_id));
    }

    fn query_changed(&mut self) {
        self.entries.clear();
        self.error = None;
        self.lookup_id = None;
    }

    fn lookup(&mut self, worker: &LiveWorker, id: u64) {
        self.entries.clear();
        self.query = self.search.trim().to_owned();
        let command = match self.source.kind {
            SourceKind::Text => LiveCommand::ForwardTargets {
                generation: id,
                source_thread: self.source.thread.clone(),
                source_message_id: self.source.message.clone(),
                query: self.query.clone(),
            },
            SourceKind::File => LiveCommand::FileForwardTargets {
                generation: id,
                source_thread: self.source.thread.clone(),
                source_message_id: self.source.message.clone(),
                query: self.query.clone(),
            },
            SourceKind::Photo => LiveCommand::PhotoForwardTargets {
                generation: id,
                source_thread: self.source.thread.clone(),
                source_message_id: self.source.message.clone(),
                query: self.query.clone(),
            },
        };
        self.lookup_id = None;
        match worker.submit(command) {
            Ok(()) => {
                self.lookup_id = Some(id);
                self.error = None;
            }
            Err(_) => self.error = Some("Chưa tìm được người nhận. Hãy thử lại."),
        }
    }
}

#[derive(Default)]
pub(super) struct Forwarding {
    picker: Option<Picker>,
    parked: Option<Picker>,
    flight: Option<Request>,
    notice: Option<&'static str>,
    serial: u64,
    #[cfg(test)]
    fixture_online: bool,
}

impl Forwarding {
    pub(super) fn is_open(&self) -> bool {
        self.picker.is_some()
    }
    pub(super) fn active_media(&self) -> bool {
        self.flight
            .as_ref()
            .is_some_and(|flight| flight.source.kind != SourceKind::Text)
    }

    #[cfg(test)]
    pub(super) fn active_photo(&self) -> bool {
        self.flight
            .as_ref()
            .is_some_and(|flight| flight.source.kind == SourceKind::Photo)
    }

    fn id(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    pub(super) fn clear_picker(&mut self) {
        self.picker = None;
        self.parked = None;
    }

    fn submit(&mut self, picker: &mut Picker, worker: &LiveWorker, targets: Vec<String>) {
        if targets.is_empty() || self.flight.is_some() {
            return;
        }
        let serial = self.id();
        let request = Request {
            id: match picker.source.kind {
                SourceKind::Text => serial,
                SourceKind::Photo => (1u64 << 62) | serial,
                SourceKind::File => (1u64 << 61) | serial,
            },
            source: picker.source.clone(),
            targets,
        };
        let command = match request.source.kind {
            SourceKind::Text => LiveCommand::ForwardBatch {
                request_id: request.id,
                source_thread: request.source.thread.clone(),
                source_message_id: request.source.message.clone(),
                target_threads: request.targets.clone(),
            },
            SourceKind::Photo if request.targets.len() == 1 => LiveCommand::ForwardPhoto {
                request_id: request.id,
                source_thread: request.source.thread.clone(),
                source_message_id: request.source.message.clone(),
                target_thread: request.targets[0].clone(),
            },
            SourceKind::File if request.targets.len() == 1 => LiveCommand::ForwardFile {
                request_id: request.id,
                source_thread: request.source.thread.clone(),
                source_message_id: request.source.message.clone(),
                target_thread: request.targets[0].clone(),
            },
            SourceKind::Photo | SourceKind::File => return,
        };
        if worker.submit(command).is_ok() {
            for recipient in &mut picker.selected {
                if request.targets.contains(&recipient.target.thread_id) {
                    recipient.result = None;
                }
            }
            picker.submitted = true;
            if request.source.kind != SourceKind::Text {
                picker.media = MediaStatus {
                    phase: Some(FileTransferPhase::Preparing),
                    ..Default::default()
                };
            }
            picker.lookup_id = None;
            picker.error = None;
            self.flight = Some(request);
            self.notice = None;
        } else {
            picker.error = Some("Chưa gửi yêu cầu chuyển tiếp. Hãy thử lại.");
        }
    }

    pub(super) fn observe(&mut self, event: &LiveEvent) {
        match event {
            LiveEvent::ForwardTargets {
                account_id,
                generation,
                source_thread,
                source_message_id,
                query,
                entries,
                failed,
                ..
            }
            | LiveEvent::FileForwardTargets {
                account_id,
                generation,
                source_thread,
                source_message_id,
                query,
                entries,
                failed,
                ..
            }
            | LiveEvent::PhotoForwardTargets {
                account_id,
                generation,
                source_thread,
                source_message_id,
                query,
                entries,
                failed,
                ..
            } => {
                let expected = match event {
                    LiveEvent::PhotoForwardTargets { .. } => SourceKind::Photo,
                    LiveEvent::FileForwardTargets { .. } => SourceKind::File,
                    _ => SourceKind::Text,
                };
                if let Some(picker) = self.match_lookup(
                    account_id,
                    *generation,
                    source_thread,
                    source_message_id,
                    query,
                ) {
                    if picker.source.kind != expected {
                        return;
                    }
                    picker.lookup_id = None;
                    if *failed || entries.len() > MAX_PAGE {
                        picker.error = Some("Chưa tìm được người nhận. Hãy thử lại.");
                        return;
                    }
                    picker.entries.clone_from(entries);
                }
            }
            LiveEvent::ForwardBatchFinished {
                account_id,
                request_id,
                source_thread,
                source_message_id,
                results,
            } => {
                let Some(flight) = &self.flight else { return };
                if flight.source.kind != SourceKind::Text
                    || flight.id != *request_id
                    || flight.source.account != *account_id
                    || flight.source.thread != *source_thread
                    || flight.source.message != *source_message_id
                {
                    return;
                }
                let matching = results.len() == flight.targets.len()
                    && results
                        .iter()
                        .zip(&flight.targets)
                        .all(|(result, target)| result.target_thread == *target);
                self.settle(matching.then_some(results.as_slice()));
            }
            LiveEvent::PhotoForwardProgress {
                account_id,
                request_id,
                source_thread,
                source_message_id,
                target_thread,
                phase,
                uploaded,
                total,
            }
            | LiveEvent::FileForwardProgress {
                account_id,
                request_id,
                source_thread,
                source_message_id,
                target_thread,
                phase,
                uploaded,
                total,
            } => {
                let kind = if matches!(event, LiveEvent::FileForwardProgress { .. }) {
                    SourceKind::File
                } else {
                    SourceKind::Photo
                };
                let limit = if kind == SourceKind::File {
                    MAX_FILE_FORWARD_BYTES
                } else {
                    MAX_PHOTO_FORWARD_BYTES
                };
                if *uploaded > *total
                    || *total > limit
                    || !matches!(
                        phase,
                        FileTransferPhase::Preparing
                            | FileTransferPhase::Uploading
                            | FileTransferPhase::WaitingForResource
                            | FileTransferPhase::Finalizing
                    )
                    || !self.media_flight(
                        kind,
                        account_id,
                        *request_id,
                        source_thread,
                        source_message_id,
                        target_thread,
                    )
                {
                    return;
                }
                let source = &self.flight.as_ref().unwrap().source;
                if let Some(picker) = self
                    .picker
                    .as_mut()
                    .or(self.parked.as_mut())
                    .filter(|picker| picker.source == *source)
                {
                    picker.media.phase = Some(*phase);
                    picker.media.uploaded = *uploaded;
                    picker.media.total = *total;
                }
            }
            LiveEvent::PhotoForwardFinished {
                account_id,
                request_id,
                source_thread,
                source_message_id,
                target_thread,
                outcome,
            }
            | LiveEvent::FileForwardFinished {
                account_id,
                request_id,
                source_thread,
                source_message_id,
                target_thread,
                outcome,
            } => {
                let kind = if matches!(event, LiveEvent::FileForwardFinished { .. }) {
                    SourceKind::File
                } else {
                    SourceKind::Photo
                };
                if self.media_flight(
                    kind,
                    account_id,
                    *request_id,
                    source_thread,
                    source_message_id,
                    target_thread,
                ) {
                    self.settle_media(*outcome);
                }
            }
            _ => {}
        }
    }

    fn settle(&mut self, results: Option<&[ForwardBatchResult]>) {
        if self
            .flight
            .as_ref()
            .is_some_and(|flight| flight.source.kind != SourceKind::Text)
        {
            self.settle_media(PhotoForwardOutcome::Unknown);
            return;
        }
        let Some(flight) = self.flight.take() else {
            return;
        };
        if let Some(picker) = self
            .picker
            .as_mut()
            .or(self.parked.as_mut())
            .filter(|picker| picker.source == flight.source)
        {
            for recipient in &mut picker.selected {
                if let Some(index) = flight
                    .targets
                    .iter()
                    .position(|target| *target == recipient.target.thread_id)
                {
                    recipient.result = Some(
                        results.map_or(ForwardOutcome::Unknown, |results| results[index].outcome),
                    );
                }
            }
        }
        self.notice = Some(match results {
            None => "Chưa rõ kết quả chuyển tiếp. Hãy kiểm tra với người nhận.",
            Some(results)
                if results
                    .iter()
                    .all(|result| result.outcome == ForwardOutcome::Accepted) =>
            {
                "Zalo đã xác nhận lượt chuyển tiếp."
            }
            Some(results)
                if results
                    .iter()
                    .any(|result| result.outcome == ForwardOutcome::Unknown) =>
            {
                "Có lượt chuyển tiếp chưa được xác nhận."
            }
            Some(results)
                if results
                    .iter()
                    .any(|result| result.outcome == ForwardOutcome::Accepted) =>
            {
                "Đã chuyển tiếp cho một phần người nhận."
            }
            Some(_) => "Chưa chuyển tiếp được tin nhắn.",
        });
    }

    fn media_flight(
        &self,
        kind: SourceKind,
        account: &str,
        request: u64,
        thread: &str,
        message: &str,
        target: &str,
    ) -> bool {
        self.flight.as_ref().is_some_and(|flight| {
            flight.source.kind == kind
                && flight.source.account == account
                && flight.id == request
                && flight.source.thread == thread
                && flight.source.message == message
                && flight.targets.as_slice() == [target]
        })
    }
    fn settle_media(&mut self, outcome: PhotoForwardOutcome) {
        let Some(flight) = self.flight.take() else {
            return;
        };
        if let Some(picker) = self
            .picker
            .as_mut()
            .or(self.parked.as_mut())
            .filter(|picker| picker.source == flight.source)
        {
            picker.media.outcome = Some(outcome);
            picker.media.cancel_pending = false;
        }
        self.notice = Some(if flight.source.kind == SourceKind::File {
            file_outcome_note(Some(outcome), None, false)
        } else {
            match outcome {
                PhotoForwardOutcome::Accepted => "Zalo đã xác nhận chuyển tiếp ảnh.",
                PhotoForwardOutcome::AcceptedLocalFailure => {
                    "Zalo đã nhận ảnh; chưa lưu được xác nhận. Không gửi lại."
                }
                PhotoForwardOutcome::Unknown => {
                    "Chưa rõ kết quả chuyển tiếp ảnh. Kiểm tra với người nhận, không tự gửi lại."
                }
                PhotoForwardOutcome::Cancelled => "Đã dừng chuyển tiếp ảnh; ảnh chưa được gửi.",
                PhotoForwardOutcome::Rejected | PhotoForwardOutcome::Unavailable => {
                    "Chưa chuyển tiếp được ảnh. Kiểm tra kết nối và điều kiện gửi."
                }
            }
        });
    }
    fn cancel_media(&self, picker: &mut Picker, worker: &LiveWorker) {
        let Some(flight) = self.flight.as_ref().filter(|flight| {
            flight.source == picker.source && flight.source.kind != SourceKind::Text
        }) else {
            return;
        };
        if picker.media.cancel_pending {
            return;
        }
        let command = match flight.source.kind {
            SourceKind::Photo => LiveCommand::CancelPhotoForward {
                request_id: flight.id,
                source_thread: flight.source.thread.clone(),
                source_message_id: flight.source.message.clone(),
                target_thread: flight.targets[0].clone(),
            },
            SourceKind::File => LiveCommand::CancelFileForward {
                request_id: flight.id,
                source_thread: flight.source.thread.clone(),
                source_message_id: flight.source.message.clone(),
                target_thread: flight.targets[0].clone(),
            },
            SourceKind::Text => return,
        };
        if worker.submit(command).is_ok() {
            picker.media.cancel_pending = true;
        }
    }

    fn match_lookup(
        &mut self,
        account: &str,
        generation: u64,
        thread: &str,
        message: &str,
        query: &str,
    ) -> Option<&mut Picker> {
        self.picker.as_mut().filter(|picker| {
            !picker.submitted
                && picker.lookup_id == Some(generation)
                && picker.source.account == account
                && picker.source.thread == thread
                && picker.source.message == message
                && picker.query == query
        })
    }

    pub(super) fn status_label(&self) -> Option<&'static str> {
        if self.flight.is_some() {
            return Some("Đang chờ xác nhận chuyển tiếp…");
        }
        self.notice
    }

    #[cfg(test)]
    pub(super) fn fixture(
        &mut self,
        account: &str,
        auth: Option<u64>,
        page: u64,
        thread: &str,
        scene: &str,
    ) {
        self.fixture_online = true;
        let file_state = file_fixture_state(scene);
        let photo_state = photo_fixture_state(scene);
        let media_state = file_state.or(photo_state);
        let group_media = (photo_state.is_some() && scene.starts_with("group-"))
            || (file_state.is_some() && scene.starts_with("file-group-"));
        let mut picker = Picker::new(Source {
            kind: if file_state.is_some() {
                SourceKind::File
            } else if photo_state.is_some() {
                SourceKind::Photo
            } else {
                SourceKind::Text
            },
            account: account.into(),
            auth,
            thread: thread.into(),
            page,
            message: "901".into(),
        });
        let friends = [
            ("d:33", "Đặng Hà"),
            ("d:44", "Lê Minh"),
            ("d:55", "Nguyễn Thanh Thảo"),
            ("d:66", "Trần Vũ Phương"),
        ];
        let mixed = [
            friends[0],
            (
                "g:33",
                if group_media {
                    "Thiết kế giao diện và kiểm thử cùng khách hàng với tên nhóm tiếng Việt rất dài"
                } else {
                    "Kế hoạch ra mắt tháng mười hai"
                },
            ),
            ("g:50", "Nhóm kiểm thử cùng khách hàng"),
            friends[1],
        ];
        picker.entries =
            if group_media || matches!(scene, "group-targets" | "group-results" | "group-source") {
                mixed
            } else {
                friends
            }
            .into_iter()
            .map(|(thread, name)| ForwardTarget {
                thread_id: thread.into(),
                title: name.into(),
            })
            .collect();
        let count = match scene {
            "mixed" | "group-results" => 4,
            "batch" | "group-targets" | "group-source" => 2,
            _ => 1,
        };
        for index in 0..count {
            let entry = picker.entries[if group_media { 1 } else { index }].clone();
            picker.toggle(entry);
        }
        if matches!(scene, "mixed" | "group-results" | "unknown") {
            picker.submitted = true;
            let outcomes = if scene != "unknown" {
                [
                    ForwardOutcome::Accepted,
                    ForwardOutcome::Unknown,
                    ForwardOutcome::Rejected,
                    ForwardOutcome::Unavailable,
                ]
            } else {
                [ForwardOutcome::Unknown; 4]
            };
            for (recipient, outcome) in picker.selected.iter_mut().zip(outcomes) {
                recipient.result = Some(outcome);
            }
        }
        if let Some(media_state) = media_state.filter(|state| *state != "ready") {
            picker.submitted = true;
            picker.media.phase = Some(FileTransferPhase::Uploading);
            picker.media.uploaded = 512 * 1024;
            picker.media.total = 1024 * 1024;
            picker.media.outcome = match media_state {
                "unknown" => Some(PhotoForwardOutcome::Unknown),
                "local-failure" => Some(PhotoForwardOutcome::AcceptedLocalFailure),
                "failed" => Some(PhotoForwardOutcome::Rejected),
                "accepted" => Some(PhotoForwardOutcome::Accepted),
                _ => None,
            };
            if media_state == "sending" {
                self.flight = Some(Request {
                    source: picker.source.clone(),
                    targets: picker
                        .selected
                        .iter()
                        .map(|recipient| recipient.target.thread_id.clone())
                        .collect(),
                    id: (1u64
                        << if picker.source.kind == SourceKind::File {
                            61
                        } else {
                            62
                        })
                        | 9,
                });
            }
        }
        self.picker = Some(picker);
    }

    pub(super) fn worker_closed(&mut self) {
        self.settle(None);
        if let Some(picker) = &mut self.picker {
            if picker.lookup_id.take().is_some() {
                picker.error = Some("Chưa tìm được người nhận. Hãy thử lại sau khi kết nối.");
            }
        }
    }
}

impl NativeApp {
    fn forward_source(&self, message: &Message) -> Option<Source> {
        let account = self.account_id()?;
        let thread = self.model.selected.as_ref()?;
        let (kind, remote) = thread.split_once(':')?;
        let source_visible = match kind {
            "d" => remote != account,
            "g" => {
                self.live
                    .as_ref()
                    .is_some_and(|state| state.privacy.status == LivePrivacyStatus::Ready)
                    && self
                        .model
                        .conversations
                        .iter()
                        .any(|group| group.id == *thread && !group.group_left)
            }
            _ => false,
        };
        if self.demo
            || self.model.pending
            || !source_visible
            || message.thread_id != *thread
            || message.account_id != account
            || !self.privacy_list_visible(thread)
            || message.quote.is_some()
            || !(1..=9_007_199_254_740_991).contains(&message.sent_at_ms)
        {
            return None;
        }
        let kind = if message.photo_forward_candidate() {
            SourceKind::Photo
        } else if message.file_forward_candidate() {
            SourceKind::File
        } else if !message.text.trim().is_empty() && message.reply_reference().is_some() {
            SourceKind::Text
        } else {
            return None;
        };
        Some(Source {
            kind,
            account: account.into(),
            auth: self.auth_generation(),
            thread: thread.clone(),
            page: self.model.generation,
            message: message.id.clone(),
        })
    }

    pub(super) fn can_forward(&self, message: &Message) -> bool {
        let Some(source) = self.forward_source(message) else {
            return false;
        };
        self.live.as_ref().is_some_and(|state| {
            state
                .forwarding
                .parked
                .as_ref()
                .is_some_and(|picker| picker.source == source)
                || (state.connection == LiveConnection::Online
                    && state.worker.is_some()
                    && state.forwarding.flight.is_none())
        })
    }

    pub(super) fn open_forward(&mut self, id: &str) {
        let source = self
            .model
            .messages
            .iter()
            .find(|message| message.id == id)
            .filter(|message| self.can_forward(message))
            .and_then(|message| self.forward_source(message));
        if let (Some(state), Some(source)) = (&mut self.live, source) {
            let forwarding = &mut state.forwarding;
            if let Some(parked) = forwarding
                .parked
                .take()
                .filter(|picker| picker.source == source)
            {
                forwarding.picker = Some(parked);
            } else if let Some(worker) = &state.worker {
                let mut picker = Picker::new(source);
                picker.lookup(worker, forwarding.id());
                forwarding.picker = Some(picker);
            }
        }
    }

    pub(super) fn sync_forward(&mut self) {
        let Some(state) = &self.live else { return };
        let forwarding = &state.forwarding;
        let open = forwarding.is_open();
        let Some(picker) = forwarding.picker.as_ref().or(forwarding.parked.as_ref()) else {
            return;
        };
        let valid = self
            .model
            .messages
            .iter()
            .find(|message| message.id == picker.source.message)
            .and_then(|message| self.forward_source(message))
            .is_some_and(|scope| scope == picker.source);
        if !valid {
            if let Some(state) = &mut self.live {
                state.forwarding.clear_picker();
            }
            if open {
                self.modal_focus = None;
            }
        }
    }

    pub(super) fn show_forward_picker(&mut self, ctx: &egui::Context) {
        self.sync_forward();
        self.latch_modal_input(ctx);
        let Some(state) = &mut self.live else { return };
        state.uploads.media_forward_blocked = state.forwarding.active_media();
        let upload_blocked = state.uploads.blocked();
        let forwarding = &mut state.forwarding;
        let Some(mut picker) = forwarding.picker.take() else {
            return;
        };
        let Some(message) = self
            .model
            .messages
            .iter()
            .find(|message| message.id == picker.source.message)
        else {
            return;
        };
        let preview = message.preview_text();
        let busy = forwarding.flight.is_some();
        let online = state.connection == LiveConnection::Online && state.worker.is_some();
        #[cfg(test)]
        let online = online || forwarding.fixture_online;
        let ready_to_send = online && (picker.source.kind == SourceKind::Text || !upload_blocked);
        let visible = |thread: &str| state.privacy.list_visible(thread);
        picker.retain_recipients(&self.model.conversations, visible);
        let ime_active = self.ime_composing
            || ctx.input(|input| {
                input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Ime(egui::ImeEvent::Commit(_))))
            });
        if ime_active && !picker.submitted && !picker.show_selected {
            ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        }
        let mut lookup = false;
        let mut send = false;
        let mut done = false;
        let mut restart = false;
        let mut cancel = false;
        let mut targets = Vec::new();
        let dialog_id = format!(
            "forward_message_{}_{}_{:?}_{}_{}_{}",
            picker.source.account,
            picker.source.auth.unwrap_or(0),
            picker.source.kind,
            picker.source.page,
            picker.source.thread,
            picker.source.message
        );
        let dialog = super::dialog::show(
            ctx,
            &dialog_id,
            "Chuyển tiếp tin nhắn",
            464.0,
            true,
            |ui| {
                let colors = crate::theme::palette(ctx);
                super::dialog::body(ui, |ui| {
                    if picker.source.kind == SourceKind::Photo {
                        super::media::forward_preview(
                            ui,
                            message,
                            picker.source.page,
                            &mut state.media,
                        );
                    } else if picker.source.kind == SourceKind::File {
                        file_preview(ui, message);
                    } else {
                        ui.add(
                            egui::Label::new(RichText::new(preview).color(colors.text_secondary))
                                .truncate(),
                        )
                        .on_hover_text(preview);
                    }
                    if picker.submitted {
                        if busy {
                            ui.label(
                                "Đang chờ Zalo xác nhận. Yêu cầu vẫn chạy khi bạn đóng hộp thoại.",
                            );
                        }
                        show_outcomes(ui, &picker, colors);
                    } else {
                        lookup = show_recipients(ui, &mut picker, online && !ime_active);
                    }
                    if let Some(error) = picker.error {
                        ui.colored_label(colors.error, error);
                    } else if picker.source.kind != SourceKind::Text && upload_blocked && !busy {
                        ui.label(RichText::new("Đang xử lý lượt gửi tệp hoặc ảnh khác. Chờ hoàn tất để chuyển tiếp.").color(colors.text_secondary));
                    } else if !online && !busy {
                        ui.label(
                            RichText::new("Kết nối lại để chuyển tiếp.")
                                .color(colors.text_secondary),
                        );
                    }
                });
                super::dialog::footer(ui, |ui| {
                    targets = picker.send_targets();
                    if !busy && (!picker.submitted || !targets.is_empty()) {
                        let label = if picker.submitted {
                            format!("Thử lại ({})", targets.len())
                        } else if targets.is_empty() {
                            "Chuyển tiếp".into()
                        } else {
                            format!("Chuyển tiếp ({})", targets.len())
                        };
                        send = visuals::primary_button(
                            ui,
                            ready_to_send
                                && !ime_active
                                && !lookup
                                && picker.lookup_id.is_none()
                                && !targets.is_empty(),
                            &label,
                            vec2(140.0, 44.0),
                        )
                        .clicked();
                    }
                    done = ui
                        .add_sized(
                            vec2(72.0, 44.0),
                            egui::Button::new(if picker.submitted { "Đóng" } else { "Hủy" }),
                        )
                        .clicked();
                    if busy && picker.source.kind != SourceKind::Text {
                        cancel = ui
                            .add_enabled(
                                online && !picker.media.cancel_pending,
                                egui::Button::new(if picker.media.cancel_pending {
                                    "Đang dừng…"
                                } else {
                                    "Dừng chuyển tiếp"
                                })
                                .min_size(vec2(124.0, 44.0)),
                            )
                            .clicked();
                    }
                    if picker.submitted && !busy {
                        let can_restart = online && picker.can_restart();
                        restart = ui
                            .add_enabled(
                                can_restart,
                                egui::Button::new("Lượt mới").min_size(vec2(84.0, 44.0)),
                            )
                            .clicked();
                    }
                });
            },
        );
        if dialog.closed || done {
            if picker.submitted {
                forwarding.parked = Some(picker);
            }
            return;
        }
        if let Some(worker) = &state.worker {
            if cancel {
                forwarding.cancel_media(&mut picker, worker);
            }
            if restart && online {
                picker = Picker::new(picker.source);
                lookup = true;
            }
            if lookup && online {
                picker.lookup(worker, forwarding.id());
            } else if send
                && ready_to_send
                && !targets.is_empty()
                && targets.iter().all(|target| visible(target))
            {
                forwarding.submit(&mut picker, worker, targets);
            }
        }
        forwarding.picker = Some(picker);
        state.uploads.media_forward_blocked = forwarding.active_media();
    }
}

fn show_recipients(ui: &mut egui::Ui, picker: &mut Picker, search_enabled: bool) -> bool {
    let mut lookup = false;
    ui.horizontal(|ui| {
        if ui
            .add_sized(
                vec2(108.0, 44.0),
                egui::Button::new("Người nhận")
                    .selected(!picker.show_selected)
                    .rounding(12.0),
            )
            .clicked()
        {
            picker.show_selected = false;
        }
        let count = format!(
            "Đã chọn {}/{}",
            picker.selected.len(),
            if picker.source.kind != SourceKind::Text {
                1
            } else {
                MAX_FORWARD_BATCH
            }
        );
        if ui
            .add_sized(
                vec2(140.0, 44.0),
                egui::Button::new(count)
                    .selected(picker.show_selected)
                    .rounding(12.0),
            )
            .clicked()
        {
            picker.show_selected = true;
        }
    });
    if !picker.show_selected {
        ui.horizontal(|ui| {
            let search_width =
                (ui.available_width() - 64.0 - ui.spacing().item_spacing.x).max(80.0);
            if ui
                .add_sized(
                    vec2(search_width, 44.0),
                    egui::TextEdit::singleline(&mut picker.search)
                        .id_source((
                            "forward_recipient_search",
                            &picker.source.account,
                            picker.source.auth,
                            picker.source.page,
                            picker.source.kind,
                            &picker.source.thread,
                            &picker.source.message,
                        ))
                        .hint_text("Tìm bạn bè hoặc nhóm")
                        .vertical_align(egui::Align::Center)
                        .char_limit(128),
                )
                .changed()
            {
                picker.query_changed();
            }
            lookup = ui
                .add_enabled(
                    search_enabled && picker.lookup_id.is_none(),
                    egui::Button::new("Tìm").min_size(vec2(64.0, 44.0)),
                )
                .clicked();
        });
        if picker.lookup_id.is_some() {
            ui.label("Đang tìm người nhận…");
        } else if picker.search.trim() != picker.query {
            ui.label("Chọn Tìm để cập nhật kết quả.");
        } else if picker.entries.is_empty() && picker.error.is_none() {
            ui.label("Không tìm thấy bạn bè hoặc nhóm phù hợp.");
        }
    } else if picker.selected.is_empty() {
        ui.label("Chưa chọn người nhận.");
    }
    let entries: Vec<_> = if picker.show_selected {
        picker
            .selected
            .iter()
            .map(|recipient| &recipient.target)
            .collect()
    } else if picker.search.trim() == picker.query {
        picker.entries.iter().collect()
    } else {
        Vec::new()
    };
    let max_height = (ui.ctx().screen_rect().height() - 360.0).clamp(96.0, 320.0);
    // The modal body already scrolls. A list that exceeds its currently visible
    // space must own that overflow instead of treating clipped rows as visible.
    let max_height = max_height.min((ui.clip_rect().bottom() - ui.cursor().top()).max(44.0));
    let mut toggled = None;
    egui::ScrollArea::vertical()
        .id_salt((
            "forward_recipients",
            &picker.source.account,
            picker.source.auth,
            picker.source.page,
            picker.source.kind,
            &picker.source.thread,
            &picker.source.message,
            picker.show_selected,
            &picker.query,
        ))
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for entry in entries {
                let checked = picker.selected(&entry.thread_id);
                let name = recipient_name(entry);
                let label = if checked {
                    format!("{name} · Đã chọn")
                } else {
                    name.to_string()
                };
                let id = ui.id().with((
                    "forward_recipient",
                    &picker.source.account,
                    picker.source.auth,
                    picker.source.page,
                    picker.source.kind,
                    &picker.source.thread,
                    &picker.source.message,
                    &entry.thread_id,
                ));
                let response = recipient_row(
                    ui,
                    id,
                    &label,
                    checked,
                    checked
                        || picker.source.kind != SourceKind::Text
                        || picker.selected.len() < MAX_FORWARD_BATCH,
                );
                if response.clicked() {
                    toggled = Some(entry.clone());
                }
                response
                    .on_hover_text(if checked {
                        format!("Bỏ chọn {name}")
                    } else {
                        name.into_owned()
                    })
                    .on_disabled_hover_text("Đã chọn tối đa 10 người nhận.");
            }
        });
    if let Some(target) = toggled {
        picker.toggle(target);
    }
    lookup
}

fn recipient_row(
    ui: &mut egui::Ui,
    id: egui::Id,
    label: &str,
    selected: bool,
    enabled: bool,
) -> egui::Response {
    ui.push_id(id, |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 44.0), egui::Sense::click());
            let colors = crate::theme::palette(ui.ctx());
            if selected {
                ui.painter().rect_filled(rect, 12.0, colors.selected);
            } else if response.is_pointer_button_down_on() {
                ui.painter().rect_filled(rect, 12.0, colors.pressed);
            } else if response.hovered() {
                ui.painter().rect_filled(rect, 12.0, colors.hover);
            }
            let mut text = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink2(vec2(12.0, 0.0)))
                    .layout(
                        egui::Layout::left_to_right(egui::Align::Center)
                            .with_main_align(egui::Align::Min),
                    ),
            );
            text.add(
                egui::Label::new(RichText::new(label).color(if enabled {
                    colors.text_primary
                } else {
                    colors.text_placeholder
                }))
                .truncate()
                // A selectable Label unions click-and-drag into its Sense and steals
                // presses from the enclosing row, even though the row owns the hitbox.
                .selectable(false),
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, selected, label)
            });
            visuals::focus_outline(ui, &response, rect, 12.0);
            response
        })
        .inner
    })
    .inner
}

fn recipient_name(target: &ForwardTarget) -> Cow<'_, str> {
    match (target.thread_id.starts_with("g:"), target.title.is_empty()) {
        (true, false) => Cow::Owned(format!("Nhóm · {}", target.title)),
        (true, true) => Cow::Borrowed("Nhóm"),
        (false, true) => Cow::Borrowed("Bạn bè"),
        (false, false) => Cow::Borrowed(&target.title),
    }
}

fn file_preview(ui: &mut egui::Ui, message: &Message) {
    let Some(crate::domain::MediaDescriptor::File(file)) = &message.media else {
        return;
    };
    let colors = crate::theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(64.0, 64.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 8.0, colors.hover);
        visuals::source_icon(
            ui,
            rect.shrink(18.0),
            "fa-icon-outline-file",
            colors.text_secondary,
        );
        ui.vertical(|ui| {
            ui.label(RichText::new("Tệp · một người nhận").strong());
            ui.add(egui::Label::new(&file.title).truncate())
                .on_hover_text(&file.title);
            if let Some(size) = file.size_bytes {
                ui.label(
                    RichText::new(super::attachments::size_text(size)).color(colors.text_secondary),
                );
            }
        });
    });
}

fn file_outcome_note(
    outcome: Option<PhotoForwardOutcome>,
    phase: Option<FileTransferPhase>,
    cancel_pending: bool,
) -> &'static str {
    match outcome {
        Some(PhotoForwardOutcome::Accepted) => "Zalo đã nhận tệp",
        Some(PhotoForwardOutcome::AcceptedLocalFailure) => {
            "Zalo đã nhận tệp; chưa lưu được xác nhận. Không gửi lại."
        }
        Some(PhotoForwardOutcome::Unknown) => {
            "Chưa rõ kết quả. Kiểm tra với người nhận; không gửi lại."
        }
        Some(PhotoForwardOutcome::Cancelled) => "Đã dừng · tệp chưa được gửi",
        Some(PhotoForwardOutcome::Rejected) => "Tệp hoặc người nhận chưa đủ điều kiện chuyển tiếp.",
        Some(PhotoForwardOutcome::Unavailable) => "Chưa gửi được tệp. Kiểm tra kết nối và thử lại.",
        None if cancel_pending => "Đang dừng. Chờ kết quả xác nhận…",
        None => match phase {
            Some(FileTransferPhase::Preparing) => "Đang kiểm tra và tải tệp nguồn…",
            Some(FileTransferPhase::Uploading) => "Đang tải tệp lên…",
            Some(FileTransferPhase::WaitingForResource) => "Đang chờ Zalo xử lý tệp…",
            Some(FileTransferPhase::Finalizing) => "Đang chờ xác nhận chuyển tiếp tệp…",
            _ => "Đang chờ kết quả chuyển tiếp tệp…",
        },
    }
}

fn show_outcomes(ui: &mut egui::Ui, picker: &Picker, colors: crate::theme::Palette) {
    if picker.source.kind != SourceKind::Text {
        if let Some(recipient) = picker.selected.first() {
            let name = recipient_name(&recipient.target);
            ui.add(egui::Label::new(name.as_ref()).truncate())
                .on_hover_text(name.into_owned());
        }
        let note = if picker.source.kind == SourceKind::File {
            file_outcome_note(
                picker.media.outcome,
                picker.media.phase,
                picker.media.cancel_pending,
            )
        } else {
            match picker.media.outcome {
                Some(PhotoForwardOutcome::Accepted) => "Zalo đã nhận ảnh",
                Some(PhotoForwardOutcome::AcceptedLocalFailure) => {
                    "Zalo đã nhận ảnh; chưa lưu được xác nhận. Không gửi lại."
                }
                Some(PhotoForwardOutcome::Unknown) => {
                    "Chưa rõ kết quả. Kiểm tra với người nhận; không gửi lại."
                }
                Some(PhotoForwardOutcome::Cancelled) => "Đã dừng · ảnh chưa được gửi",
                Some(PhotoForwardOutcome::Rejected) => {
                    "Ảnh hoặc người nhận chưa đủ điều kiện chuyển tiếp."
                }
                Some(PhotoForwardOutcome::Unavailable) => {
                    "Chưa gửi được ảnh. Kiểm tra kết nối và thử lại."
                }
                None if picker.media.cancel_pending => "Đang dừng. Chờ kết quả xác nhận…",
                None => match picker.media.phase {
                    Some(FileTransferPhase::Preparing) => "Đang kiểm tra và chuẩn bị ảnh…",
                    Some(FileTransferPhase::Uploading) => "Đang tải ảnh lên…",
                    Some(FileTransferPhase::WaitingForResource) => "Đang chờ Zalo xử lý ảnh…",
                    Some(FileTransferPhase::Finalizing) => "Đang chờ xác nhận chuyển tiếp ảnh…",
                    _ => "Đang chờ kết quả chuyển tiếp ảnh…",
                },
            }
        };
        ui.add(egui::Label::new(RichText::new(note).color(colors.text_secondary)).wrap());
        if picker.media.outcome.is_none() && picker.media.total > 0 {
            ui.add(
                egui::ProgressBar::new(
                    (picker.media.uploaded as f64 / picker.media.total as f64).clamp(0.0, 1.0)
                        as f32,
                )
                .text(format!(
                    "{} / {}",
                    super::attachments::size_text(picker.media.uploaded),
                    super::attachments::size_text(picker.media.total)
                )),
            );
        }
        return;
    }
    for recipient in &picker.selected {
        let (label, color) = match recipient.result {
            None => ("Đang chờ xác nhận", colors.text_secondary),
            Some(ForwardOutcome::Accepted) => ("Zalo đã nhận", colors.text_secondary),
            Some(ForwardOutcome::Rejected) => ("Zalo từ chối", colors.error),
            Some(ForwardOutcome::Unavailable) => ("Chưa gửi được", colors.error),
            Some(ForwardOutcome::Unknown) => {
                ("Chưa rõ kết quả · kiểm tra với người nhận", colors.error)
            }
        };
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let name = recipient_name(&recipient.target);
            ui.add(egui::Label::new(RichText::new(name.as_ref()).strong()).truncate())
                .on_hover_text(name.into_owned());
            ui.label(RichText::new(label).color(color).size(visuals::TEXT_SMALL));
        });
        ui.separator();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker() -> Picker {
        Picker::new(Source {
            kind: SourceKind::Text,
            account: "11".into(),
            auth: Some(3),
            thread: "d:22".into(),
            page: 4,
            message: "901".into(),
        })
    }

    fn recipient_app(ctx: &egui::Context) -> (NativeApp, std::path::PathBuf) {
        let (mut app, root) = super::super::live::tests::fixture(ctx);
        let (worker, _commands, _events) = LiveWorker::presentation_fixture("11");
        app.model.selected = Some("d:22".into());
        app.drafts.select("d:22").unwrap();
        app.drafts.active.text = "Bản nháp đang gõ tiếng Việt".into();
        app.model.messages = vec![Message {
            account_id: "11".into(),
            thread_id: "d:22".into(),
            id: "901".into(),
            sender: "22".into(),
            text: "Nội dung chuyển tiếp".into(),
            source_client_id: Some("900".into()),
            mentions: Vec::new(),
            reply_blocked: false,
            recalled: false,
            quote: None,
            sticker: None,
            media: None,
            sent_at_ms: 1,
            expires_at_ms: None,
        }];
        let auth = app.auth_generation();
        let page = app.model.generation;
        let state = app.live.as_mut().unwrap();
        state.worker = Some(worker);
        state.connection = LiveConnection::Online;
        let mut picker = Picker::new(Source {
            kind: SourceKind::Text,
            account: "11".into(),
            auth,
            thread: "d:22".into(),
            page,
            message: "901".into(),
        });
        picker.entries = vec![
            ForwardTarget {
                thread_id: "d:33".into(),
                title: "Hà".into(),
            },
            ForwardTarget {
                thread_id: "d:44".into(),
                title: "Nguyễn Thị Thanh Thảo với tên tiếng Việt rất dài để kiểm tra giới hạn"
                    .into(),
            },
        ];
        state.forwarding.picker = Some(picker);
        (app, root)
    }
    fn recipient_frame(
        ctx: &egui::Context,
        app: &mut NativeApp,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(640.0, 480.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| app.show_forward_picker(ctx),
        )
    }
    fn text_rect(output: &egui::FullOutput, value: &str) -> egui::Rect {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == value => {
                    Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing modal label: {value}"))
    }
    fn pointer(point: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(point),
            egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }
    #[test]
    fn compact_recipient_rows_align_short_and_long_names_and_click_the_whole_row() {
        for mode in [
            crate::theme::ThemeMode::Light,
            crate::theme::ThemeMode::Dark,
        ] {
            let ctx = egui::Context::default();
            let (mut app, root) = recipient_app(&ctx);
            crate::theme::apply(&ctx, mode);
            let mut output = recipient_frame(&ctx, &mut app, Vec::new());
            for _ in 0..3 {
                output = recipient_frame(&ctx, &mut app, Vec::new());
            }
            let short = text_rect(&output, "Hà");
            let long = text_rect(
                &output,
                "Nguyễn Thị Thanh Thảo với tên tiếng Việt rất dài để kiểm tra giới hạn",
            );
            let preview = text_rect(&output, "Nội dung chuyển tiếp");
            assert!((short.left() - long.left()).abs() < 1.0);
            assert!(
                short.left() - preview.left() <= 16.0,
                "short names must remain at the left edge of the real modal"
            );
            // Trailing blank space for the short label and leading padding for the long label.
            for point in [
                egui::pos2(preview.left() + 400.0, short.center().y),
                egui::pos2(long.left() - 6.0, long.center().y),
            ] {
                for pressed in [true, false] {
                    recipient_frame(&ctx, &mut app, pointer(point, pressed));
                }
            }
            let selected = &app
                .live
                .as_ref()
                .unwrap()
                .forwarding
                .picker
                .as_ref()
                .unwrap()
                .selected;
            assert_eq!(
                selected
                    .iter()
                    .map(|entry| entry.target.thread_id.as_str())
                    .collect::<Vec<_>>(),
                ["d:33", "d:44"]
            );
            assert_eq!(app.drafts.active.text, "Bản nháp đang gõ tiếng Việt");
            drop(app);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    fn replacing_recipient_between_pointer_press_and_release_cannot_select_new_result() {
        let ctx = egui::Context::default();
        let (mut app, root) = recipient_app(&ctx);
        let mut output = recipient_frame(&ctx, &mut app, Vec::new());
        for _ in 0..3 {
            output = recipient_frame(&ctx, &mut app, Vec::new());
        }
        let point = text_rect(&output, "Hà").center();
        recipient_frame(&ctx, &mut app, pointer(point, true));
        app.live
            .as_mut()
            .unwrap()
            .forwarding
            .picker
            .as_mut()
            .unwrap()
            .entries[0] = ForwardTarget {
            thread_id: "d:99".into(),
            title: "Người nhận mới".into(),
        };
        recipient_frame(&ctx, &mut app, pointer(point, false));
        assert!(app
            .live
            .as_ref()
            .unwrap()
            .forwarding
            .picker
            .as_ref()
            .unwrap()
            .selected
            .is_empty());
        // A fresh click targets the replacement normally.
        for pressed in [true, false] {
            recipient_frame(&ctx, &mut app, pointer(point, pressed));
        }
        assert_eq!(
            app.live
                .as_ref()
                .unwrap()
                .forwarding
                .picker
                .as_ref()
                .unwrap()
                .selected[0]
                .target
                .thread_id,
            "d:99"
        );
        assert_eq!(app.drafts.active.text, "Bản nháp đang gõ tiếng Việt");
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn photo_app(
        ctx: &egui::Context,
    ) -> (
        NativeApp,
        std::path::PathBuf,
        tokio::sync::mpsc::Receiver<LiveCommand>,
        tokio::sync::mpsc::Sender<LiveEvent>,
    ) {
        let (mut app, root) = recipient_app(ctx);
        let (worker, commands, events) = LiveWorker::presentation_fixture("11");
        app.live.as_mut().unwrap().worker = Some(worker);
        let message = &mut app.model.messages[0];
        message.reply_blocked = true;
        message.text = "Ảnh thử tổng hợp".into();
        message.media = Some(crate::domain::MediaDescriptor::Photo(
            crate::domain::PhotoDescriptor {
                title: "Ảnh thử tổng hợp".into(),
                caption: "Chú thích được giữ nguyên".into(),
                thumbnail_url: Some("https://photo-talk.zadn.vn/fixture.jpg".into()),
                original_url: Some("https://photo-talk.zadn.vn/fixture.jpg".into()),
                width: Some(128),
                height: Some(96),
                album: None,
            },
        ));
        assert!(message.photo_forward_candidate());
        app.live
            .as_mut()
            .unwrap()
            .forwarding
            .picker
            .as_mut()
            .unwrap()
            .source
            .kind = SourceKind::Photo;
        (app, root, commands, events)
    }
    fn file_app(
        ctx: &egui::Context,
    ) -> (
        NativeApp,
        std::path::PathBuf,
        tokio::sync::mpsc::Receiver<LiveCommand>,
        tokio::sync::mpsc::Sender<LiveEvent>,
    ) {
        let (mut app, root) = recipient_app(ctx);
        let (worker, commands, events) = LiveWorker::presentation_fixture("11");
        app.live.as_mut().unwrap().worker = Some(worker);
        let message = &mut app.model.messages[0];
        message.reply_blocked = true;
        message.text = "Tệp thử tổng hợp".into();
        message.media = Some(crate::domain::MediaDescriptor::File(
            crate::domain::FileDescriptor {
                title: "Bản kế hoạch kiểm thử với tên tệp tiếng Việt dài.txt".into(),
                size_bytes: Some(1024 * 1024),
                extension: "txt".into(),
                url: Some("https://synthetic.zdn.vn/source-file".into()),
                is_folder: false,
                encrypted: false,
            },
        ));
        assert!(message.file_forward_candidate());
        app.live
            .as_mut()
            .unwrap()
            .forwarding
            .picker
            .as_mut()
            .unwrap()
            .source
            .kind = SourceKind::File;
        (app, root, commands, events)
    }

    fn file_finished(request_id: u64, target: &str, outcome: PhotoForwardOutcome) -> LiveEvent {
        LiveEvent::FileForwardFinished {
            account_id: "11".into(),
            request_id,
            source_thread: "d:22".into(),
            source_message_id: "901".into(),
            target_thread: target.into(),
            outcome,
        }
    }

    #[test]
    fn file_picker_routes_lookup_send_cancel_and_uncertainty_through_public_worker() {
        for mode in [
            crate::theme::ThemeMode::Light,
            crate::theme::ThemeMode::Dark,
        ] {
            let ctx = egui::Context::default();
            let (mut app, root, mut commands, _events) = file_app(&ctx);
            crate::theme::apply(&ctx, mode);
            assert!(app.can_forward(&app.model.messages[0]));
            app.live.as_mut().unwrap().forwarding.clear_picker();
            app.open_forward("901");
            let lookup = match commands.try_recv().unwrap() {
                LiveCommand::FileForwardTargets {
                    generation,
                    source_thread,
                    source_message_id,
                    query,
                } => {
                    assert_eq!(
                        (
                            source_thread.as_str(),
                            source_message_id.as_str(),
                            query.as_str()
                        ),
                        ("d:22", "901", "")
                    );
                    generation
                }
                other => panic!("wrong file lookup route: {other:?}"),
            };
            let result = |photo| {
                let entries = vec![target(33), group(33)];
                if photo {
                    LiveEvent::PhotoForwardTargets {
                        account_id: "11".into(),
                        generation: lookup,
                        source_thread: "d:22".into(),
                        source_message_id: "901".into(),
                        query: String::new(),
                        entries,
                        failed: false,
                    }
                } else {
                    LiveEvent::FileForwardTargets {
                        account_id: "11".into(),
                        generation: lookup,
                        source_thread: "d:22".into(),
                        source_message_id: "901".into(),
                        query: String::new(),
                        entries,
                        failed: false,
                    }
                }
            };
            app.live.as_mut().unwrap().forwarding.observe(&result(true));
            assert!(app
                .live
                .as_ref()
                .unwrap()
                .forwarding
                .picker
                .as_ref()
                .unwrap()
                .entries
                .is_empty());
            app.live
                .as_mut()
                .unwrap()
                .forwarding
                .observe(&result(false));
            let mut output = recipient_frame(&ctx, &mut app, Vec::new());
            for _ in 0..3 {
                output = recipient_frame(&ctx, &mut app, Vec::new());
            }
            assert_eq!(
                app.live
                    .as_ref()
                    .unwrap()
                    .forwarding
                    .picker
                    .as_ref()
                    .unwrap()
                    .entries,
                [target(33), group(33)]
            );
            let rect = text_rect(&output, "Liên hệ 33");
            let point = egui::pos2(rect.left() + 380.0, rect.center().y);
            for pressed in [true, false] {
                recipient_frame(&ctx, &mut app, pointer(point, pressed));
            }
            output = recipient_frame(&ctx, &mut app, Vec::new());
            assert_eq!(
                app.live
                    .as_ref()
                    .unwrap()
                    .forwarding
                    .picker
                    .as_ref()
                    .unwrap()
                    .send_targets(),
                ["d:33"]
            );
            assert!(
                commands.try_recv().is_err(),
                "selecting a file target must not dispatch"
            );
            recipient_frame(
                &ctx,
                &mut app,
                vec![
                    egui::Event::Ime(egui::ImeEvent::Commit("tiếng Việt".into())),
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            assert!(
                commands.try_recv().is_err(),
                "IME commit and Enter cannot send a forwarded file"
            );
            let selected = text_rect(&output, "Đã chọn 1/1").center();
            for pressed in [true, false] {
                recipient_frame(&ctx, &mut app, pointer(selected, pressed));
            }
            for _ in 0..3 {
                output = recipient_frame(&ctx, &mut app, Vec::new());
            }
            let label = "Liên hệ 33 · Đã chọn";
            let rect = text_rect(&output, label);
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,egui::Shape::Text(text) if text.galley.job.text==label) && shape.clip_rect.contains_rect(rect)));
            app.live.as_mut().unwrap().uploads.batch_blocked = true;
            for _ in 0..3 {
                output = recipient_frame(&ctx, &mut app, Vec::new());
            }
            let send = text_rect(&output, "Chuyển tiếp (1)").center();
            for pressed in [true, false] {
                recipient_frame(&ctx, &mut app, pointer(send, pressed));
            }
            assert!(
                commands.try_recv().is_err(),
                "another transfer must retain its upload slot"
            );
            app.live.as_mut().unwrap().uploads.batch_blocked = false;
            for _ in 0..3 {
                output = recipient_frame(&ctx, &mut app, Vec::new());
            }
            let send = text_rect(&output, "Chuyển tiếp (1)").center();
            for pressed in [true, false] {
                recipient_frame(&ctx, &mut app, pointer(send, pressed));
            }
            let request = match commands.try_recv().unwrap() {
                LiveCommand::ForwardFile {
                    request_id,
                    source_thread,
                    source_message_id,
                    target_thread,
                } => {
                    assert_eq!(
                        (
                            source_thread.as_str(),
                            source_message_id.as_str(),
                            target_thread.as_str()
                        ),
                        ("d:22", "901", "d:33")
                    );
                    assert_ne!(request_id & (1u64 << 61), 0);
                    assert_eq!(request_id & (1u64 << 62), 0);
                    request_id
                }
                other => panic!("wrong file dispatch route: {other:?}"),
            };
            assert!(app.live.as_ref().unwrap().uploads.media_forward_blocked);
            assert!(!app.live.as_ref().unwrap().forwarding.active_photo());
            for _ in 0..3 {
                output = recipient_frame(&ctx, &mut app, Vec::new());
            }
            let stop = text_rect(&output, "Dừng chuyển tiếp").center();
            for pressed in [true, false] {
                recipient_frame(&ctx, &mut app, pointer(stop, pressed));
            }
            assert!(
                matches!(commands.try_recv(),Ok(LiveCommand::CancelFileForward { request_id,target_thread,.. }) if request_id==request && target_thread=="d:33")
            );
            app.live
                .as_mut()
                .unwrap()
                .forwarding
                .observe(&photo_finished(
                    request,
                    "d:33",
                    PhotoForwardOutcome::Accepted,
                ));
            assert!(
                app.live.as_ref().unwrap().forwarding.active_media(),
                "photo terminal cannot settle a file"
            );
            for _ in 0..3 {
                output = recipient_frame(&ctx, &mut app, Vec::new());
            }
            let close = text_rect(&output, "Đóng").center();
            for pressed in [true, false] {
                recipient_frame(&ctx, &mut app, pointer(close, pressed));
            }
            assert!(!app.live.as_ref().unwrap().forwarding.is_open());
            assert!(app.live.as_ref().unwrap().forwarding.active_media());
            app.live
                .as_mut()
                .unwrap()
                .forwarding
                .observe(&file_finished(
                    request,
                    "d:33",
                    PhotoForwardOutcome::Unknown,
                ));
            app.open_forward("901");
            for _ in 0..3 {
                output = recipient_frame(&ctx, &mut app, Vec::new());
            }
            assert!(!app.live.as_ref().unwrap().uploads.media_forward_blocked);
            let picker = app
                .live
                .as_ref()
                .unwrap()
                .forwarding
                .picker
                .as_ref()
                .unwrap();
            assert!(picker.send_targets().is_empty());
            assert!(!picker.can_restart());
            let restart = text_rect(&output, "Lượt mới").center();
            for pressed in [true, false] {
                recipient_frame(&ctx, &mut app, pointer(restart, pressed));
            }
            assert!(
                commands.try_recv().is_err(),
                "unknown delivery cannot restart automatically"
            );
            assert_eq!(app.drafts.active.text, "Bản nháp đang gõ tiếng Việt");
            drop(app);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn file_picker_keeps_singleton_targets_and_receipt_identity_and_local_failure_lock() {
        let (worker, mut commands, _events) = LiveWorker::presentation_fixture("11");
        let mut picker = picker();
        picker.source.kind = SourceKind::File;
        picker.entries = vec![target(33), group(33), target(44)];
        picker.toggle(group(33));
        assert_eq!(picker.send_targets(), ["g:33"]);
        picker.retain_recipients(&[], |thread| thread != "d:44");
        assert_eq!(picker.entries, [target(33), group(33)]);
        picker.toggle(target(33));
        let mut forwarding = Forwarding::default();
        forwarding.submit(&mut picker, &worker, vec!["d:33".into()]);
        let request = forwarding.flight.as_ref().unwrap().id;
        assert!(
            matches!(commands.try_recv(),Ok(LiveCommand::ForwardFile { request_id,.. }) if request_id==request)
        );
        forwarding.picker = Some(picker);
        for event in [
            file_finished(request + 1, "d:33", PhotoForwardOutcome::Accepted),
            file_finished(request, "g:33", PhotoForwardOutcome::Accepted),
            photo_finished(request, "d:33", PhotoForwardOutcome::Accepted),
            LiveEvent::FileForwardFinished {
                account_id: "44".into(),
                request_id: request,
                source_thread: "d:22".into(),
                source_message_id: "901".into(),
                target_thread: "d:33".into(),
                outcome: PhotoForwardOutcome::Accepted,
            },
        ] {
            forwarding.observe(&event);
            assert!(forwarding.active_media());
        }
        let progress = |uploaded, total| LiveEvent::FileForwardProgress {
            account_id: "11".into(),
            request_id: request,
            source_thread: "d:22".into(),
            source_message_id: "901".into(),
            target_thread: "d:33".into(),
            phase: FileTransferPhase::Uploading,
            uploaded,
            total,
        };
        forwarding.observe(&progress(20, 10));
        forwarding.observe(&progress(0, MAX_FILE_FORWARD_BYTES + 1));
        assert_eq!(forwarding.picker.as_ref().unwrap().media.uploaded, 0);
        forwarding.observe(&progress(1024, 2048));
        assert_eq!(forwarding.picker.as_ref().unwrap().media.uploaded, 1024);
        forwarding.observe(&file_finished(
            request,
            "d:33",
            PhotoForwardOutcome::AcceptedLocalFailure,
        ));
        let picker = forwarding.picker.as_ref().unwrap();
        assert!(picker.send_targets().is_empty());
        assert!(!picker.can_restart());
        assert!(!forwarding.active_media());
    }

    #[test]
    fn file_source_scope_and_unsupported_metadata_close_picker_without_touching_draft() {
        for changed in [
            "auth",
            "page",
            "recalled",
            "folder",
            "encrypted",
            "size",
            "group",
        ] {
            let ctx = egui::Context::default();
            let (mut app, root, _commands, _events) = file_app(&ctx);
            match changed {
                "auth" => {
                    app.live
                        .as_mut()
                        .unwrap()
                        .forwarding
                        .picker
                        .as_mut()
                        .unwrap()
                        .source
                        .auth = Some(999)
                }
                "page" => app.model.generation += 1,
                "recalled" => app.model.messages[0].recalled = true,
                "group" => app.model.messages[0].thread_id = "g:22".into(),
                other => {
                    if let Some(crate::domain::MediaDescriptor::File(file)) =
                        &mut app.model.messages[0].media
                    {
                        match other {
                            "folder" => file.is_folder = true,
                            "encrypted" => file.encrypted = true,
                            "size" => file.size_bytes = Some(MAX_FILE_FORWARD_BYTES + 1),
                            _ => unreachable!(),
                        }
                    }
                }
            }
            app.sync_forward();
            assert!(
                !app.live.as_ref().unwrap().forwarding.is_open(),
                "{changed}"
            );
            assert_eq!(app.drafts.active.text, "Bản nháp đang gõ tiếng Việt");
            drop(app);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    fn photo_finished(request_id: u64, target: &str, outcome: PhotoForwardOutcome) -> LiveEvent {
        LiveEvent::PhotoForwardFinished {
            account_id: "11".into(),
            request_id,
            source_thread: "d:22".into(),
            source_message_id: "901".into(),
            target_thread: target.into(),
            outcome,
        }
    }
    #[test]
    fn photo_picker_uses_single_friend_and_explicit_photo_route_preserving_draft_and_unknown() {
        let ctx = egui::Context::default();
        let (mut app, root, mut commands, _events) = photo_app(&ctx);
        let mut output = recipient_frame(&ctx, &mut app, Vec::new());
        for _ in 0..3 {
            output = recipient_frame(&ctx, &mut app, Vec::new());
        }
        for name in [
            "Hà",
            "Nguyễn Thị Thanh Thảo với tên tiếng Việt rất dài để kiểm tra giới hạn",
        ] {
            let point = text_rect(&output, name).center();
            for pressed in [true, false] {
                recipient_frame(&ctx, &mut app, pointer(point, pressed));
            }
            output = recipient_frame(&ctx, &mut app, Vec::new());
        }
        let picker = app
            .live
            .as_ref()
            .unwrap()
            .forwarding
            .picker
            .as_ref()
            .unwrap();
        assert_eq!(picker.selected.len(), 1);
        assert_eq!(picker.selected[0].target.thread_id, "d:44");
        assert!(
            commands.try_recv().is_err(),
            "selection alone must not dispatch"
        );
        recipient_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::Ime(egui::ImeEvent::Commit("tiếng Việt".into())),
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            commands.try_recv().is_err(),
            "IME commit and Enter must not forward"
        );
        app.live.as_mut().unwrap().uploads.batch_blocked = true;
        output = recipient_frame(&ctx, &mut app, Vec::new());
        let send = text_rect(&output, "Chuyển tiếp (1)").center();
        for pressed in [true, false] {
            recipient_frame(&ctx, &mut app, pointer(send, pressed));
        }
        assert!(
            commands.try_recv().is_err(),
            "an existing media transfer owns the send gate"
        );
        app.live.as_mut().unwrap().uploads.batch_blocked = false;
        recipient_frame(&ctx, &mut app, Vec::new());
        for pressed in [true, false] {
            recipient_frame(&ctx, &mut app, pointer(send, pressed));
        }
        let request = match commands.try_recv().unwrap() {
            LiveCommand::ForwardPhoto {
                request_id,
                source_thread,
                source_message_id,
                target_thread,
            } => {
                assert_eq!(
                    (
                        source_thread.as_str(),
                        source_message_id.as_str(),
                        target_thread.as_str()
                    ),
                    ("d:22", "901", "d:44")
                );
                assert_ne!(request_id & (1u64 << 62), 0);
                request_id
            }
            other => panic!("wrong forwarding route: {other:?}"),
        };
        assert!(app.live.as_ref().unwrap().uploads.media_forward_blocked);
        output = recipient_frame(&ctx, &mut app, Vec::new());
        let stop = text_rect(&output, "Dừng chuyển tiếp").center();
        for pressed in [true, false] {
            recipient_frame(&ctx, &mut app, pointer(stop, pressed));
        }
        assert!(
            matches!(commands.try_recv(), Ok(LiveCommand::CancelPhotoForward { request_id, target_thread, .. }) if request_id == request && target_thread == "d:44")
        );
        app.live.as_mut().unwrap().forwarding.worker_closed();
        output = recipient_frame(&ctx, &mut app, Vec::new());
        let picker = app
            .live
            .as_ref()
            .unwrap()
            .forwarding
            .picker
            .as_ref()
            .unwrap();
        assert_eq!(picker.media.outcome, Some(PhotoForwardOutcome::Unknown));
        assert_eq!(picker.selected[0].target.thread_id, "d:44");
        assert!(picker.send_targets().is_empty());
        assert!(!app.live.as_ref().unwrap().uploads.media_forward_blocked);
        let restart = text_rect(&output, "Lượt mới").center();
        for pressed in [true, false] {
            recipient_frame(&ctx, &mut app, pointer(restart, pressed));
        }
        assert!(
            commands.try_recv().is_err(),
            "unknown cannot be retried through a new round"
        );
        assert_eq!(app.drafts.active.text, "Bản nháp đang gõ tiếng Việt");
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn photo_group_rows_bind_thread_kind_and_explicit_dispatch_keeps_receipts_scoped() {
        media_group_rows_bind_thread_kind(SourceKind::Photo);
    }

    #[test]
    fn file_group_rows_bind_thread_kind_and_explicit_dispatch_keeps_receipts_scoped() {
        media_group_rows_bind_thread_kind(SourceKind::File);
    }

    fn media_group_rows_bind_thread_kind(kind: SourceKind) {
        for mode in [
            crate::theme::ThemeMode::Light,
            crate::theme::ThemeMode::Dark,
        ] {
            let ctx = egui::Context::default();
            let (mut app, root, mut commands, _events) = match kind {
                SourceKind::Photo => photo_app(&ctx),
                SourceKind::File => file_app(&ctx),
                SourceKind::Text => unreachable!(),
            };
            crate::theme::apply(&ctx, mode);
            let mut output = recipient_frame(&ctx, &mut app, Vec::new());
            for _ in 0..3 {
                output = recipient_frame(&ctx, &mut app, Vec::new());
            }
            let point = text_rect(&output, "Hà").center();
            recipient_frame(&ctx, &mut app, pointer(point, true));
            // A direct result replaced by a group with the same remote ID must
            // not inherit the pointer press or the direct recipient's identity.
            app.live
                .as_mut()
                .unwrap()
                .forwarding
                .picker
                .as_mut()
                .unwrap()
                .entries[0] = group(33);
            recipient_frame(&ctx, &mut app, pointer(point, false));
            assert!(app
                .live
                .as_ref()
                .unwrap()
                .forwarding
                .picker
                .as_ref()
                .unwrap()
                .selected
                .is_empty());
            output = recipient_frame(&ctx, &mut app, Vec::new());
            // Click the unused trailing area for the group, then a friend,
            // then the group label. Media forwarding always keeps one target.
            let group_label = "Nhóm · Kế hoạch 33";
            for (index, label) in [
                group_label,
                "Nguyễn Thị Thanh Thảo với tên tiếng Việt rất dài để kiểm tra giới hạn",
                group_label,
            ]
            .into_iter()
            .enumerate()
            {
                // File previews include a size row. Compact layouts need a
                // shorter recipient viewport; wheel scrolling must reveal a
                // complete row before its label is clicked.
                for _ in 0..8 {
                    let rect = text_rect(&output, label);
                    let clip = output.shapes.iter().find_map(|shape| {
                        matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == label)
                            .then_some(shape.clip_rect)
                    }).unwrap();
                    if clip.contains_rect(rect) {
                        break;
                    }
                    let direction = if rect.bottom() > clip.bottom() {
                        -64.0
                    } else {
                        64.0
                    };
                    output = recipient_frame(
                        &ctx,
                        &mut app,
                        vec![
                            egui::Event::PointerMoved(egui::pos2(
                                rect.left() + 16.0,
                                clip.bottom() - 4.0,
                            )),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: vec2(0.0, direction),
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    );
                    for _ in 0..3 {
                        output = recipient_frame(&ctx, &mut app, Vec::new());
                    }
                }
                let rect = text_rect(&output, label);
                let clip = output.shapes.iter().find_map(|shape| {
                    matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == label)
                        .then_some(shape.clip_rect)
                }).unwrap();
                assert!(clip.contains_rect(rect), "recipient label must be fully visible before clicking: {label}, rect={rect:?}, clip={clip:?}");
                let point = if index == 0 {
                    egui::pos2(rect.left() + 380.0, rect.center().y)
                } else {
                    rect.center()
                };
                for pressed in [true, false] {
                    recipient_frame(&ctx, &mut app, pointer(point, pressed));
                }
                output = recipient_frame(&ctx, &mut app, Vec::new());
                assert_eq!(
                    app.live
                        .as_ref()
                        .unwrap()
                        .forwarding
                        .picker
                        .as_ref()
                        .unwrap()
                        .send_targets(),
                    [if index == 1 { "d:44" } else { "g:33" }],
                    "every friend/group click must replace the singleton selection"
                );
            }
            let picker = app
                .live
                .as_ref()
                .unwrap()
                .forwarding
                .picker
                .as_ref()
                .unwrap();
            assert_eq!(picker.send_targets(), ["g:33"]);
            assert_eq!(picker.selected.len(), 1);
            assert!(commands.try_recv().is_err());
            recipient_frame(
                &ctx,
                &mut app,
                vec![
                    egui::Event::Ime(egui::ImeEvent::Commit("tiếng Việt".into())),
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            assert!(
                commands.try_recv().is_err(),
                "IME commit and Enter cannot forward media to a group"
            );
            // Compact search results may require scrolling. The selected tab
            // also exposes the chosen target as the first fully visible row.
            // Let the modal finish resizing before clicking its footer.
            let selected = text_rect(&output, "Đã chọn 1/1").center();
            for pressed in [true, false] {
                recipient_frame(&ctx, &mut app, pointer(selected, pressed));
            }
            for _ in 0..3 {
                output = recipient_frame(&ctx, &mut app, Vec::new());
            }
            assert!(
                app.live
                    .as_ref()
                    .unwrap()
                    .forwarding
                    .picker
                    .as_ref()
                    .unwrap()
                    .show_selected
            );
            let selected_label = format!("{group_label} · Đã chọn");
            let selected_rect = text_rect(&output, &selected_label);
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == selected_label)
                    && shape.clip_rect.contains_rect(selected_rect)
            }));
            let send = text_rect(&output, "Chuyển tiếp (1)").center();
            for pressed in [true, false] {
                recipient_frame(&ctx, &mut app, pointer(send, pressed));
            }
            let command = commands.try_recv().unwrap();
            assert!(matches!(
                (&command, kind),
                (LiveCommand::ForwardPhoto { .. }, SourceKind::Photo)
                    | (LiveCommand::ForwardFile { .. }, SourceKind::File)
            ));
            let request = match command {
                LiveCommand::ForwardPhoto {
                    request_id,
                    source_thread,
                    source_message_id,
                    target_thread,
                }
                | LiveCommand::ForwardFile {
                    request_id,
                    source_thread,
                    source_message_id,
                    target_thread,
                } => {
                    assert_eq!(
                        (
                            source_thread.as_str(),
                            source_message_id.as_str(),
                            target_thread.as_str()
                        ),
                        ("d:22", "901", "g:33")
                    );
                    request_id
                }
                other => panic!("wrong group-media route: {other:?}"),
            };
            assert_ne!(
                request & (1u64 << if kind == SourceKind::File { 61 } else { 62 }),
                0
            );
            assert_eq!(
                request & (1u64 << if kind == SourceKind::File { 62 } else { 61 }),
                0
            );
            for _ in 0..3 {
                output = recipient_frame(&ctx, &mut app, Vec::new());
            }
            let stop = text_rect(&output, "Dừng chuyển tiếp").center();
            for pressed in [true, false] {
                recipient_frame(&ctx, &mut app, pointer(stop, pressed));
            }
            match (commands.try_recv().unwrap(), kind) {
                (
                    LiveCommand::CancelPhotoForward {
                        request_id,
                        target_thread,
                        ..
                    },
                    SourceKind::Photo,
                )
                | (
                    LiveCommand::CancelFileForward {
                        request_id,
                        target_thread,
                        ..
                    },
                    SourceKind::File,
                ) => {
                    assert_eq!(request_id, request);
                    assert_eq!(target_thread, "g:33");
                }
                (command, _) => panic!("wrong group-media cancel: {command:?}"),
            }
            let finished: fn(u64, &str, PhotoForwardOutcome) -> LiveEvent =
                if kind == SourceKind::File {
                    file_finished
                } else {
                    photo_finished
                };
            let other_finished: fn(u64, &str, PhotoForwardOutcome) -> LiveEvent =
                if kind == SourceKind::File {
                    photo_finished
                } else {
                    file_finished
                };
            let forwarding = &mut app.live.as_mut().unwrap().forwarding;
            forwarding.observe(&finished(request, "d:33", PhotoForwardOutcome::Accepted));
            assert!(forwarding.active_media());
            forwarding.observe(&other_finished(
                request,
                "g:33",
                PhotoForwardOutcome::Accepted,
            ));
            assert!(
                forwarding.active_media(),
                "a different media kind cannot settle the request"
            );
            forwarding.observe(&finished(
                request,
                "g:33",
                PhotoForwardOutcome::AcceptedLocalFailure,
            ));
            let picker = forwarding.picker.as_ref().unwrap();
            assert!(picker.send_targets().is_empty());
            assert!(!picker.can_restart());
            assert_eq!(picker.selected[0].target.thread_id, "g:33");
            assert!(!forwarding.active_media());
            assert_eq!(app.drafts.active.text, "Bản nháp đang gõ tiếng Việt");
            drop(app);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn media_group_selection_is_removed_when_hidden_or_departed() {
        for kind in [SourceKind::Photo, SourceKind::File] {
            let mut picker = picker();
            picker.source.kind = kind;
            picker.entries = vec![target(33), group(33), group(44)];
            picker.toggle(group(33));
            picker.retain_recipients(&[], |thread| thread != "g:33");
            assert!(picker.selected.is_empty());
            assert_eq!(picker.entries, [target(33), group(44)]);
            picker.toggle(group(44));
            picker.retain_recipients(
                &[Conversation {
                    id: "g:44".into(),
                    title: "Đã rời".into(),
                    last_message_at_ms: 0,
                    last_text: String::new(),
                    last_sender: String::new(),
                    group_left: true,
                }],
                |_| true,
            );
            assert!(picker.selected.is_empty());
            assert_eq!(picker.entries, [target(33)]);
        }
    }

    #[test]
    fn photo_events_bind_source_target_and_kind_and_reject_malformed_progress_or_old_terminal() {
        let (worker, mut commands, _events) = LiveWorker::presentation_fixture("11");
        let mut picker = picker();
        picker.source.kind = SourceKind::Photo;
        picker.toggle(target(33));
        picker.lookup(&worker, 7);
        assert!(matches!(
            commands.try_recv(),
            Ok(LiveCommand::PhotoForwardTargets { generation: 7, .. })
        ));
        picker.lookup_id = None;
        let mut forwarding = Forwarding::default();
        forwarding.submit(&mut picker, &worker, vec!["d:33".into()]);
        let first = forwarding.flight.as_ref().unwrap().id;
        commands.try_recv().unwrap();
        forwarding.picker = Some(picker);
        forwarding.observe(&photo_finished(
            first,
            "d:99",
            PhotoForwardOutcome::Accepted,
        ));
        assert!(forwarding.active_photo());
        let progress = |uploaded, total| LiveEvent::PhotoForwardProgress {
            account_id: "11".into(),
            request_id: first,
            source_thread: "d:22".into(),
            source_message_id: "901".into(),
            target_thread: "d:33".into(),
            phase: FileTransferPhase::Uploading,
            uploaded,
            total,
        };
        forwarding.observe(&progress(20, 10));
        forwarding.observe(&progress(1, MAX_PHOTO_FORWARD_BYTES + 1));
        assert_eq!(forwarding.picker.as_ref().unwrap().media.uploaded, 0);
        forwarding.observe(&progress(10, 20));
        assert_eq!(forwarding.picker.as_ref().unwrap().media.uploaded, 10);
        forwarding.observe(&photo_finished(
            first,
            "d:33",
            PhotoForwardOutcome::Rejected,
        ));
        let mut picker = forwarding.picker.take().unwrap();
        assert_eq!(picker.send_targets(), ["d:33"]);
        forwarding.submit(&mut picker, &worker, vec!["d:33".into()]);
        let second = forwarding.flight.as_ref().unwrap().id;
        assert_ne!(first, second);
        forwarding.picker = Some(picker);
        forwarding.observe(&photo_finished(
            first,
            "d:33",
            PhotoForwardOutcome::Accepted,
        ));
        assert_eq!(forwarding.flight.as_ref().unwrap().id, second);
        forwarding.observe(&photo_finished(
            second,
            "d:33",
            PhotoForwardOutcome::AcceptedLocalFailure,
        ));
        let picker = forwarding.picker.as_ref().unwrap();
        assert!(picker.send_targets().is_empty());
        assert!(!picker.can_restart());
        assert!(!forwarding.active_photo());
    }
    #[test]
    fn photo_source_page_and_auth_changes_close_picker_without_touching_text() {
        for changed in ["page", "auth", "recalled", "album", "group"] {
            let ctx = egui::Context::default();
            let (mut app, root, _commands, _events) = photo_app(&ctx);
            match changed {
                "page" => app.model.generation += 1,
                "auth" => {
                    app.live
                        .as_mut()
                        .unwrap()
                        .forwarding
                        .picker
                        .as_mut()
                        .unwrap()
                        .source
                        .auth = Some(999)
                }
                "recalled" => app.model.messages[0].recalled = true,
                "album" => {
                    if let Some(crate::domain::MediaDescriptor::Photo(photo)) =
                        &mut app.model.messages[0].media
                    {
                        photo.album = crate::domain::PhotoAlbumMember::new(7, 0, 2);
                    }
                }
                "group" => app.model.messages[0].thread_id = "g:22".into(),
                _ => unreachable!(),
            }
            app.sync_forward();
            assert!(
                !app.live.as_ref().unwrap().forwarding.is_open(),
                "{changed}"
            );
            assert_eq!(app.drafts.active.text, "Bản nháp đang gõ tiếng Việt");
            drop(app);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn changed_or_closed_query_rejects_old_recipient_results() {
        let mut current = picker();
        current.query = "Hà".into();
        current.lookup_id = Some(9);
        let mut view = Forwarding {
            picker: Some(current),
            ..Default::default()
        };
        let results = |account: &str, generation, query: &str| LiveEvent::ForwardTargets {
            account_id: account.into(),
            generation,
            source_thread: "d:22".into(),
            source_message_id: "901".into(),
            query: query.into(),
            entries: vec![ForwardTarget {
                thread_id: "d:33".into(),
                title: "Đặng Hà".into(),
            }],
            failed: false,
        };
        view.observe(&results("12", 9, "Hà"));
        view.observe(&results("11", 8, "Hà"));
        view.observe(&results("11", 9, "Mai"));
        assert!(view.picker.as_ref().unwrap().entries.is_empty());
        view.observe(&results("11", 9, "Hà"));
        assert_eq!(view.picker.as_ref().unwrap().entries[0].thread_id, "d:33");
        view.clear_picker();
        view.observe(&results("11", 9, "Hà"));
        assert!(!view.is_open());
    }

    fn target(id: u64) -> ForwardTarget {
        ForwardTarget {
            thread_id: format!("d:{id}"),
            title: format!("Liên hệ {id}"),
        }
    }

    fn group(id: u64) -> ForwardTarget {
        ForwardTarget {
            thread_id: format!("g:{id}"),
            title: format!("Kế hoạch {id}"),
        }
    }

    #[test]
    fn group_source_picker_binds_original_message_and_closes_when_scope_changes() {
        let ctx = egui::Context::default();
        let (mut app, root) = super::super::live::tests::fixture(&ctx);
        let (worker, mut commands, _events) = LiveWorker::presentation_fixture("11");
        let state = app.live.as_mut().unwrap();
        state.connection = LiveConnection::Online;
        state.worker = Some(worker);
        app.model.selected = Some("g:70".into());
        app.drafts.select("g:70").unwrap();
        app.drafts.active.text = "Bản nháp đang nhập".into();
        app.model.conversations.push(Conversation {
            id: "g:70".into(),
            title: "Nhóm kiểm thử".into(),
            last_message_at_ms: 1,
            last_text: "Tin nhắn thử".into(),
            last_sender: "44".into(),
            group_left: false,
        });
        let message = Message {
            account_id: "11".into(),
            thread_id: "g:70".into(),
            id: "901".into(),
            sender: "44".into(),
            text: "Tin nhắn thử".into(),
            source_client_id: Some("900".into()),
            mentions: Vec::new(),
            reply_blocked: false,
            expires_at_ms: None,
            recalled: false,
            quote: None,
            sticker: None,
            media: None,
            sent_at_ms: 1,
        };
        assert!(app.can_forward(&message));
        let mut unsupported = message.clone();
        unsupported.mentions.push(crate::domain::mention::Mention {
            uid: "33".into(),
            pos: 0,
            len: 4,
        });
        assert!(!app.can_forward(&unsupported));
        unsupported = message.clone();
        unsupported.thread_id = "d:70".into();
        assert!(!app.can_forward(&unsupported));
        app.model.messages.push(message.clone());

        app.open_forward("901");
        assert!(matches!(
            commands.try_recv(),
            Ok(LiveCommand::ForwardTargets { source_thread, source_message_id, .. })
                if source_thread == "g:70" && source_message_id == "901"
        ));
        assert!(app.live.as_ref().unwrap().forwarding.is_open());
        app.model.generation += 1;
        app.sync_forward();
        assert!(!app.live.as_ref().unwrap().forwarding.is_open());

        app.open_forward("901");
        let state = app.live.as_mut().unwrap();
        assert!(state.forwarding.is_open());
        assert!(state.privacy.snapshot(&LiveEvent::PrivacyChanged {
            account_id: "11".into(),
            revision: 2,
            status: LivePrivacyStatus::Ready,
            hidden_threads: vec!["g:70".into()],
            unlocked_thread: None,
        }));
        app.sync_forward();
        assert!(!app.live.as_ref().unwrap().forwarding.is_open());
        assert!(!app.can_forward(&message));

        app.live.as_mut().unwrap().privacy = super::super::privacy::Privacy::fixture_ready();
        app.model.conversations[0].group_left = true;
        assert!(!app.can_forward(&message));
        assert_eq!(app.drafts.active.text, "Bản nháp đang nhập");
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn selections_survive_search_and_remain_unique_and_bounded() {
        let mut picker = picker();
        picker.toggle(group(33));
        for id in 33..=(32 + MAX_FORWARD_BATCH as u64) {
            picker.toggle(target(id));
        }
        assert_eq!(picker.selected.len(), MAX_FORWARD_BATCH);
        assert!(!picker.selected(&target(32 + MAX_FORWARD_BATCH as u64).thread_id));
        picker.search = "Minh".into();
        picker.entries = vec![target(100)];
        picker.lookup_id = Some(9);
        picker.query_changed();
        assert!(picker.entries.is_empty());
        assert!(picker.lookup_id.is_none());
        assert_eq!(picker.send_targets().len(), MAX_FORWARD_BATCH);
        assert!(picker.selected("g:33"));
        assert!(picker.selected("d:33"));
        picker.toggle(target(33));
        assert!(!picker.selected("d:33"));
        assert!(picker.selected("g:33"));
        picker.toggle(target(100));
        assert_eq!(picker.send_targets().last().unwrap(), "d:100");
        assert_eq!(picker.send_targets().len(), MAX_FORWARD_BATCH);
    }

    #[test]
    fn hidden_and_departed_recipients_disappear_from_results_and_selection() {
        let mut picker = picker();
        picker.entries = vec![target(33), group(33), group(44), group(55)];
        for entry in picker.entries.clone() {
            picker.toggle(entry);
        }
        let left = Conversation {
            id: "g:44".into(),
            title: "Đã rời".into(),
            last_message_at_ms: 0,
            last_text: String::new(),
            last_sender: String::new(),
            group_left: true,
        };
        picker.retain_recipients(&[left], |thread| thread != "g:33");
        assert_eq!(picker.send_targets(), ["d:33", "g:55"]);
        assert_eq!(picker.entries, [target(33), group(55)]);
        assert_eq!(recipient_name(&picker.entries[1]), "Nhóm · Kế hoạch 55");
    }

    #[test]
    fn parked_batch_settles_by_scope_and_retries_only_definite_failures() {
        let (worker, mut commands, _events) = LiveWorker::presentation_fixture("11");
        let mut picker = picker();
        let mut view = Forwarding::default();
        for entry in [target(33), group(33), target(35), group(36)] {
            picker.toggle(entry);
        }
        let targets = picker.send_targets();
        view.submit(&mut picker, &worker, targets.clone());
        assert!(matches!(
            commands.try_recv(),
            Ok(LiveCommand::ForwardBatch { request_id: 1, target_threads, .. }) if target_threads == targets
        ));
        view.parked = Some(picker);
        let event = |request_id| LiveEvent::ForwardBatchFinished {
            account_id: "11".into(),
            request_id,
            source_thread: "d:22".into(),
            source_message_id: "901".into(),
            results: targets
                .iter()
                .zip([
                    ForwardOutcome::Accepted,
                    ForwardOutcome::Unknown,
                    ForwardOutcome::Rejected,
                    ForwardOutcome::Unavailable,
                ])
                .map(|(target, outcome)| ForwardBatchResult {
                    target_thread: target.clone(),
                    outcome,
                })
                .collect(),
        };
        view.observe(&event(100));
        assert!(view.flight.is_some());
        view.observe(&event(1));
        assert!(view.flight.is_none());
        assert!(!view.is_open());
        let mut parked = view.parked.take().unwrap();
        let retry = parked.send_targets();
        assert_eq!(retry, ["d:35", "g:36"]);
        view.submit(&mut parked, &worker, retry.clone());
        assert!(matches!(
            commands.try_recv(),
            Ok(LiveCommand::ForwardBatch { request_id: 2, target_threads, .. }) if target_threads == retry
        ));
        view.picker = Some(parked);
        view.worker_closed();
        let picker = view.picker.as_ref().unwrap();
        assert_eq!(picker.selected[0].result, Some(ForwardOutcome::Accepted));
        assert!(picker.selected[1..]
            .iter()
            .all(|recipient| recipient.result == Some(ForwardOutcome::Unknown)));
        assert!(picker.send_targets().is_empty());
    }
}

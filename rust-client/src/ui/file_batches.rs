//! Explicit, bounded multi-file drafts. Only the worker reads one file at a time.
use super::{dialog, visuals, NativeApp};
use crate::{
    app::live::{FileTransferPhase, LiveCommand, LiveConnection, LiveEvent, MAX_FILE_BATCH_FILES},
    domain::Attachment,
};
use eframe::egui::{self, vec2, RichText};

const MAX_DRAFTS: usize = 16;
#[derive(Clone, PartialEq, Eq)]
struct Scope {
    account: String,
    auth: u64,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Waiting,
    Active,
    Accepted,
    Failed,
    Cancelled,
    Unknown,
    LocalFailure,
}
impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::Waiting => "Chưa gửi",
            Self::Active => "Đang gửi…",
            Self::Accepted => "Zalo đã nhận",
            Self::Failed => "Chưa gửi được",
            Self::Cancelled => "Đã hủy",
            Self::Unknown => "Chưa rõ kết quả · không gửi lại",
            Self::LocalFailure => "Zalo đã nhận · chưa lưu xác nhận",
        }
    }
    fn retryable(self) -> bool {
        matches!(self, Self::Waiting | Self::Failed | Self::Cancelled)
    }
}
struct Item {
    id: u64,
    file: Attachment,
    status: Status,
}
struct Draft {
    thread: String,
    items: Vec<Item>,
    request: Option<u64>,
    submitted: Vec<u64>,
    phase: FileTransferPhase,
    cancel_pending: bool,
    note: Option<String>,
}
impl Draft {
    fn busy(&self) -> bool {
        self.request.is_some()
            && matches!(
                self.phase,
                FileTransferPhase::Preparing
                    | FileTransferPhase::Uploading
                    | FileTransferPhase::WaitingForResource
                    | FileTransferPhase::Finalizing
            )
    }
    fn review(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item.status, Status::Unknown | Status::LocalFailure))
    }
}
#[derive(Default)]
pub(super) struct FileBatches {
    scope: Option<Scope>,
    drafts: Vec<Draft>,
    open: Option<String>,
    serial: u64,
    #[cfg(test)]
    fixture: bool,
}
impl FileBatches {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
    pub fn blocked(&self) -> bool {
        self.drafts
            .iter()
            .any(|draft| draft.busy() || draft.review())
    }
    pub fn clear(&mut self) {
        self.drafts.clear();
        self.open = None;
        self.scope = None;
    }
    fn sync(&mut self, scope: Option<Scope>, visible: impl Fn(&str) -> bool) {
        if self.scope != scope {
            self.clear();
            self.scope = scope;
        }
        self.drafts.retain(|draft| visible(&draft.thread));
        if self.open.as_ref().is_some_and(|thread| !visible(thread)) {
            self.open = None;
        }
    }
    #[cfg(test)]
    pub(super) fn fixture(
        &mut self,
        account: &str,
        auth: u64,
        thread: &str,
        files: Vec<Attachment>,
        mode: &str,
    ) {
        self.clear();
        self.fixture = true;
        self.scope = Some(Scope {
            account: account.into(),
            auth,
        });
        self.add(thread.into(), files).unwrap();
        let draft = self.drafts.first_mut().unwrap();
        if mode != "ready" {
            draft.request = Some(1u64 << 63);
            draft.submitted = draft.items.iter().map(|item| item.id).collect();
            draft.items[0].status = Status::Accepted;
            draft.items[1].status = match mode {
                "unknown" => Status::Unknown,
                "sending" => Status::Active,
                _ => Status::Failed,
            };
            draft.phase = match mode {
                "unknown" => FileTransferPhase::Unknown,
                "sending" => FileTransferPhase::Uploading,
                _ => FileTransferPhase::Failed,
            };
        }
    }
    pub fn worker_closed(&mut self) {
        for draft in &mut self.drafts {
            if draft.busy() {
                if let Some(item) = draft
                    .items
                    .iter_mut()
                    .find(|item| item.status == Status::Active)
                {
                    item.status = Status::Unknown;
                }
                draft.phase = FileTransferPhase::Unknown;
                draft.note =
                    Some("Mất kết nối. Kiểm tra tin nhắn trên Zalo trước khi chọn gửi lại.".into());
            }
        }
    }
    pub fn observe(&mut self, event: &LiveEvent) {
        if self
            .scope
            .as_ref()
            .is_none_or(|scope| scope.account != event.account_id())
        {
            return;
        }
        let LiveEvent::FilesTransfer {
            thread,
            request_id,
            phase,
            index,
            count,
            accepted,
            message,
            ..
        } = event
        else {
            return;
        };
        let Some(draft) = self
            .drafts
            .iter_mut()
            .find(|draft| draft.thread == *thread && draft.request == Some(*request_id))
        else {
            return;
        };
        if *count != draft.submitted.len() || *accepted > *count || *index >= *count {
            return;
        }
        let confirmed = draft
            .submitted
            .iter()
            .take_while(|id| {
                draft
                    .items
                    .iter()
                    .any(|item| item.id == **id && item.status == Status::Accepted)
            })
            .count();
        if *accepted < confirmed
            || (*phase == FileTransferPhase::Accepted
                && (*accepted != *count || *index + 1 != *count))
            || (*phase != FileTransferPhase::Accepted && *accepted > *index)
            || (!draft.busy() && *phase != FileTransferPhase::Accepted)
        {
            return;
        }
        for (position, id) in draft.submitted.iter().enumerate() {
            if let Some(item) = draft.items.iter_mut().find(|item| item.id == *id) {
                if position < *accepted {
                    item.status = Status::Accepted;
                } else if position == *index
                    && !matches!(item.status, Status::Accepted | Status::LocalFailure)
                {
                    item.status = match phase {
                        FileTransferPhase::Failed => Status::Failed,
                        FileTransferPhase::Cancelled => Status::Cancelled,
                        FileTransferPhase::Unknown | FileTransferPhase::Partial => Status::Unknown,
                        FileTransferPhase::AcceptedLocalFailure => Status::LocalFailure,
                        FileTransferPhase::Accepted => Status::Accepted,
                        _ => Status::Active,
                    };
                } else if item.status == Status::Active {
                    item.status = Status::Waiting;
                }
            }
        }
        draft.phase = *phase;
        draft.note.clone_from(message);
    }
    fn can_submit(&self, thread: &str, available: bool, other_upload: bool) -> bool {
        available
            && !other_upload
            && !self
                .drafts
                .iter()
                .any(|draft| draft.thread != thread && (draft.busy() || draft.review()))
            && self
                .drafts
                .iter()
                .find(|draft| draft.thread == thread)
                .is_some_and(|draft| {
                    !draft.busy()
                        && !draft.review()
                        && draft.items.iter().any(|item| item.status.retryable())
                })
    }
    fn add(&mut self, thread: String, files: Vec<Attachment>) -> Result<(), &'static str> {
        if !(2..=MAX_FILE_BATCH_FILES).contains(&files.len()) {
            return Err("Chọn từ 2 đến 10 tệp.");
        }
        if self.drafts.iter().any(|draft| draft.thread == thread) {
            return Err(
                "Hội thoại đã có danh sách tệp. Mở danh sách để gửi hoặc bỏ trước khi chọn thêm.",
            );
        }
        if self.drafts.len() >= MAX_DRAFTS {
            return Err("Đã giữ 16 danh sách tệp. Gửi hoặc bỏ một danh sách trước khi chọn thêm.");
        }
        let items = files
            .into_iter()
            .map(|file| {
                self.serial = self.serial.wrapping_add(1);
                Item {
                    id: self.serial,
                    file,
                    status: Status::Waiting,
                }
            })
            .collect();
        self.open = Some(thread.clone());
        self.drafts.push(Draft {
            thread,
            items,
            request: None,
            submitted: Vec::new(),
            phase: FileTransferPhase::Cancelled,
            cancel_pending: false,
            note: None,
        });
        Ok(())
    }
}

impl NativeApp {
    pub(super) fn accept_file_batch(&mut self, files: Vec<Attachment>) {
        let Some(thread) = self.model.selected.clone() else {
            return;
        };
        let Some(state) = self.live.as_mut() else {
            return;
        };
        let scope = state
            .account
            .as_ref()
            .filter(|_| state.privacy.ready())
            .map(|account| Scope {
                account: account.id.clone(),
                auth: state.login.generation(),
            });
        state
            .file_batches
            .sync(scope, |thread| state.privacy.visible(thread));
        if let Err(note) = state.file_batches.add(thread, files) {
            self.attachments.notice = Some(note.into());
        }
    }
    pub(super) fn file_batch_visible(&self) -> bool {
        self.live.as_ref().is_some_and(|state| {
            state
                .file_batches
                .drafts
                .iter()
                .any(|draft| Some(&draft.thread) == self.model.selected.as_ref())
        })
    }
    pub(super) fn file_batch_tray(&mut self, ui: &mut egui::Ui, rect: egui::Rect) -> bool {
        if !self.file_batch_visible() {
            return false;
        }
        let thread = self.model.selected.clone().unwrap();
        let state = self.live.as_mut().unwrap();
        let draft = state
            .file_batches
            .drafts
            .iter()
            .find(|draft| draft.thread == thread)
            .unwrap();
        let accepted = draft
            .items
            .iter()
            .filter(|item| item.status == Status::Accepted)
            .count();
        let label = if draft.busy() {
            format!(
                "Đang gửi tệp · Zalo đã nhận {accepted}/{}",
                draft.items.len()
            )
        } else {
            format!(
                "{} tệp · Zalo đã nhận {accepted} · mở danh sách",
                draft.items.len()
            )
        };
        let colors = crate::theme::palette(ui.ctx());
        let hit = ui.interact(
            rect,
            ui.id().with(("file_batch_tray", &thread)),
            egui::Sense::click(),
        );
        if hit.hovered() {
            ui.painter().rect_filled(rect, 0.0, colors.hover);
        }
        let label_rect = rect.shrink2(vec2(14.0, 10.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(label_rect).layout(
            egui::Layout::left_to_right(egui::Align::Center).with_main_align(egui::Align::Min),
        ));
        child.add(egui::Label::new(label).truncate());
        if hit.clicked() {
            state.file_batches.open = Some(thread);
        }
        true
    }
    pub(super) fn show_file_batches(&mut self, ctx: &egui::Context) {
        let Some(state) = self.live.as_mut() else {
            return;
        };
        let scope = state
            .account
            .as_ref()
            .filter(|_| state.privacy.ready())
            .map(|account| Scope {
                account: account.id.clone(),
                auth: state.login.generation(),
            });
        state
            .file_batches
            .sync(scope, |thread| state.privacy.visible(thread));
        state.uploads.batch_blocked = state.file_batches.blocked();
        if state.file_batches.open.as_ref() != self.model.selected.as_ref() {
            state.file_batches.open = None;
        }
        let Some(thread) = state.file_batches.open.clone() else {
            return;
        };
        let available = state.can_send(Some(&thread))
            && state.connection == LiveConnection::Online
            && state.uploads.available
            && !self.model.pending
            && !self
                .model
                .conversations
                .iter()
                .any(|conversation| conversation.id == thread && conversation.group_left);
        #[cfg(test)]
        let available = available || state.file_batches.fixture;
        let other_upload = state.uploads.media_forward_blocked
            || state
                .uploads
                .transfer
                .as_ref()
                .is_some_and(|transfer| transfer.busy() || transfer.review());
        let can_send = state
            .file_batches
            .can_submit(&thread, available, other_upload);
        let Some(draft) = state
            .file_batches
            .drafts
            .iter_mut()
            .find(|draft| draft.thread == thread)
        else {
            state.file_batches.open = None;
            return;
        };
        let busy = draft.busy();
        let mut remove = None;
        let mut send = false;
        let mut cancel = false;
        let mut discard = false;
        let mut keep_unsent = false;
        let dialog_id = format!(
            "file_batch_{:?}_{thread}",
            state
                .file_batches
                .scope
                .as_ref()
                .map(|scope| (&scope.account, scope.auth))
        );
        let response = dialog::show(ctx, &dialog_id, "Gửi tệp", 460.0, false, |ui| {
            dialog::body(ui, |ui| {
                let recipient = self
                    .model
                    .conversations
                    .iter()
                    .find(|conversation| conversation.id == thread)
                    .map_or("Hội thoại", |conversation| conversation.title.as_str());
                ui.add(
                    egui::Label::new(RichText::new(format!("Gửi đến: {recipient}")).strong())
                        .truncate(),
                );
                ui.label(
                    RichText::new("Tệp được gửi lần lượt · tối đa 100 MiB mỗi tệp")
                        .size(visuals::TEXT_SMALL),
                );
                if let Some(note) = &draft.note {
                    ui.add(egui::Label::new(note).wrap());
                }
                if draft.review() {
                    ui.add(egui::Label::new("Có tệp chưa rõ kết quả. Kiểm tra trên Zalo; danh sách này không tự gửi lại.").wrap());
                }
                ui.add_space(8.0);
                for item in &draft.items {
                    ui.push_id(
                        (
                            &state
                                .file_batches
                                .scope
                                .as_ref()
                                .map(|scope| (&scope.account, scope.auth)),
                            &thread,
                            item.id,
                        ),
                        |ui| {
                            let width = ui.available_width();
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(width, 60.0), egui::Sense::hover());
                            let remove_rect = egui::Rect::from_min_size(
                                egui::pos2(rect.right() - 44.0, rect.top() + 8.0),
                                vec2(44.0, 44.0),
                            );
                            let text_rect = egui::Rect::from_min_max(
                                rect.min,
                                egui::pos2(remove_rect.left() - 8.0, rect.bottom()),
                            );
                            let mut row = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(text_rect)
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            row.add(egui::Label::new(&item.file.name).truncate())
                                .on_hover_text(&item.file.name);
                            row.label(
                                RichText::new(format!(
                                    "{} · {}",
                                    super::attachments::size_text(item.file.size_bytes),
                                    item.status.label()
                                ))
                                .size(visuals::TEXT_SMALL)
                                .color(crate::theme::palette(ctx).text_secondary),
                            );
                            if !busy && item.status.retryable() {
                                let response = ui.interact(
                                    remove_rect,
                                    ui.id().with("remove"),
                                    egui::Sense::click(),
                                );
                                if response.hovered() {
                                    ui.painter().rect_filled(
                                        remove_rect,
                                        8.0,
                                        crate::theme::palette(ctx).hover,
                                    );
                                }
                                visuals::source_icon(
                                    ui,
                                    remove_rect.shrink(12.0),
                                    "fa-close_24",
                                    crate::theme::palette(ctx).text_secondary,
                                );
                                if response.on_hover_text("Bỏ tệp khỏi danh sách").clicked()
                                {
                                    remove = Some(item.id);
                                }
                            }
                        },
                    );
                }
                if !busy {
                    ui.add(egui::Label::new("Bản nháp chữ được giữ riêng. Danh sách tệp chỉ được giữ khi ứng dụng đang mở.").wrap().selectable(false));
                }
            });
            dialog::footer(ui, |ui| {
                send = visuals::primary_button(ui, can_send, "Gửi tệp", vec2(96.0, 36.0)).clicked();
                if busy {
                    let cancellable =
                        !draft.cancel_pending && draft.phase != FileTransferPhase::Finalizing;
                    cancel = ui
                        .add_enabled(
                            cancellable,
                            egui::Button::new(if draft.cancel_pending {
                                "Đang hủy…"
                            } else {
                                "Dừng gửi"
                            }),
                        )
                        .clicked();
                } else if draft.review() {
                    keep_unsent = ui.button("Giữ tệp chưa gửi").on_hover_text("Bỏ các tệp đã nhận hoặc chưa rõ kết quả khỏi danh sách; chỉ giữ tệp chắc chắn chưa gửi.").clicked();
                } else {
                    discard = ui.button("Bỏ danh sách").clicked();
                }
            });
        });
        if keep_unsent {
            draft.items.retain(|item| item.status.retryable());
            draft.request = None;
            draft.submitted.clear();
            draft.note =
                Some("Chỉ còn các tệp chưa gửi. Bấm Gửi tệp để gửi riêng các tệp này.".into());
        }
        if let Some(id) = remove {
            draft.items.retain(|item| item.id != id);
        }
        if cancel {
            if let Some(request_id) = draft.request {
                if state.worker.as_ref().is_some_and(|worker| {
                    worker
                        .submit(LiveCommand::CancelFiles {
                            thread: thread.clone(),
                            request_id,
                        })
                        .is_ok()
                }) {
                    draft.cancel_pending = true;
                }
            }
        }
        if send && can_send {
            state.file_batches.serial = state.file_batches.serial.wrapping_add(1).max(1);
            let request_id = (1u64 << 63) | state.file_batches.serial;
            let attachments: Vec<_> = draft
                .items
                .iter()
                .filter(|item| item.status.retryable())
                .map(|item| item.file.clone())
                .collect();
            let command = LiveCommand::SendFiles {
                generation: self.model.generation,
                thread: thread.clone(),
                attachments,
                request_id,
            };
            if state
                .worker
                .as_ref()
                .is_some_and(|worker| worker.submit(command).is_ok())
            {
                draft.submitted = draft
                    .items
                    .iter()
                    .filter(|item| item.status.retryable())
                    .map(|item| item.id)
                    .collect();
                if let Some(first) = draft.items.iter_mut().find(|item| item.status.retryable()) {
                    first.status = Status::Active;
                }
                draft.request = Some(request_id);
                draft.phase = FileTransferPhase::Preparing;
                draft.cancel_pending = false;
                draft.note = None;
            } else {
                draft.note =
                    Some("Chưa gửi được. Kiểm tra kết nối; danh sách tệp vẫn được giữ.".into());
            }
        }
        if discard || draft.items.is_empty() {
            state
                .file_batches
                .drafts
                .retain(|draft| draft.thread != thread);
            state.file_batches.open = None;
        } else if response.closed {
            state.file_batches.open = None;
        }
        state.uploads.batch_blocked = state.file_batches.blocked();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Files(std::path::PathBuf);
    impl Files {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "zalo-file-batch-ui-{}",
                crate::domain::local_message_id().unwrap()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn files(&self) -> Vec<Attachment> {
            [
                "Ngắn.txt",
                "Tài liệu với tên tiếng Việt dài để kiểm tra giới hạn bố cục.pdf",
                "Còn lại.zip",
            ]
            .into_iter()
            .map(|name| {
                let path = self.0.join(name);
                std::fs::write(&path, [7u8; 100]).unwrap();
                Attachment::inspect(&path).unwrap()
            })
            .collect()
        }
    }
    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn progress(
        account: &str,
        request: u64,
        phase: FileTransferPhase,
        index: usize,
        accepted: usize,
    ) -> LiveEvent {
        LiveEvent::FilesTransfer {
            account_id: account.into(),
            thread: "d:22".into(),
            request_id: request,
            phase,
            index,
            count: 3,
            accepted,
            uploaded: 100,
            total: 300,
            message: None,
        }
    }
    #[test]
    fn batch_settlement_is_scoped_keeps_unknown_and_never_regresses_accepted() {
        let files = Files::new();
        let mut batches = FileBatches::default();
        batches.fixture("11", 4, "d:22", files.files(), "sending");
        let request = batches.drafts[0].request.unwrap();
        batches.observe(&progress(
            "other",
            request,
            FileTransferPhase::Accepted,
            2,
            3,
        ));
        assert!(batches.drafts[0].busy());
        batches.observe(&progress(
            "11",
            request + 1,
            FileTransferPhase::Accepted,
            2,
            3,
        ));
        assert!(batches.drafts[0].busy());
        batches.observe(&progress("11", request, FileTransferPhase::Unknown, 1, 1));
        assert!(!batches.drafts[0].busy());
        assert!(batches.blocked());
        let draft = &batches.drafts[0];
        assert!(draft.items[0].status == Status::Accepted);
        assert!(draft.items[1].status == Status::Unknown);
        assert!(draft.items[2].status == Status::Waiting);
        batches.observe(&progress("11", request, FileTransferPhase::Failed, 1, 1));
        assert!(batches.drafts[0].items[1].status == Status::Unknown);
        batches.observe(&progress("11", request, FileTransferPhase::Accepted, 1, 1));
        assert!(batches.drafts[0].items[1].status == Status::Unknown);
        batches.observe(&progress("11", request, FileTransferPhase::Uploading, 0, 0));
        assert!(batches.drafts[0].items[0].status == Status::Accepted);
        assert!(batches.drafts[0].items[1].status == Status::Unknown);
        batches.sync(
            Some(Scope {
                account: "11".into(),
                auth: 5,
            }),
            |_| true,
        );
        assert!(batches.drafts.is_empty());
        assert!(!batches.is_open());
        let serial = batches.serial;
        batches.clear();
        assert_eq!(batches.serial, serial);
    }
    #[test]
    fn bounded_drafts_refuse_new_selection_without_eviction_and_worker_loss_is_unknown() {
        let files = Files::new();
        let mut batches = FileBatches {
            scope: Some(Scope {
                account: "11".into(),
                auth: 4,
            }),
            ..Default::default()
        };
        for index in 0..MAX_DRAFTS {
            batches.add(format!("d:{index}"), files.files()).unwrap();
        }
        assert!(batches.add("d:99".into(), files.files()).is_err());
        assert!(batches.drafts.iter().any(|draft| draft.thread == "d:0"));
        let first = &mut batches.drafts[0];
        first.request = Some(1);
        first.phase = FileTransferPhase::Uploading;
        first.items[0].status = Status::Active;
        batches.worker_closed();
        assert!(batches.drafts[0].items[0].status == Status::Unknown);
        assert!(batches.drafts[0].items[1].status == Status::Waiting);
    }
    #[test]
    fn parked_draft_cannot_submit_while_another_batch_is_active_or_needs_review() {
        let files = Files::new();
        let mut batches = FileBatches::default();
        batches.fixture("11", 4, "d:22", files.files(), "ready");
        batches.add("d:33".into(), files.files()).unwrap();
        assert!(
            batches.can_submit("d:22", true, false),
            "another parked draft must not block explicit send"
        );
        let other = &mut batches.drafts[1];
        other.request = Some(123);
        other.phase = FileTransferPhase::Uploading;
        other.items[0].status = Status::Active;
        assert!(
            !batches.can_submit("d:22", true, false),
            "reopening the first draft must not start a concurrent batch"
        );
        let other = &mut batches.drafts[1];
        other.phase = FileTransferPhase::Unknown;
        other.items[0].status = Status::Unknown;
        assert!(
            !batches.can_submit("d:22", true, false),
            "another batch requiring review owns the gate"
        );
        let other = &mut batches.drafts[1];
        other.phase = FileTransferPhase::Accepted;
        for item in &mut other.items {
            item.status = Status::Accepted;
        }
        assert!(
            batches.can_submit("d:22", true, false),
            "settled other batch must release the gate"
        );
        assert!(
            !batches.can_submit("d:22", true, true),
            "legacy photo/file/voice transfer keeps its gate"
        );
        assert!(
            !batches.can_submit("d:22", false, false),
            "offline does not permit dispatch"
        );
        let current = &mut batches.drafts[0];
        current.phase = FileTransferPhase::Failed;
        current.items[0].status = Status::Failed;
        assert!(
            batches.can_submit("d:22", true, false),
            "known current failure must allow explicit retry without blocking itself"
        );
    }

    #[test]
    fn compact_batch_body_scroll_reaches_last_file_and_review_keeps_only_unsent_tail() {
        let files = Files::new();
        let ctx = egui::Context::default();
        let (mut app, root) = super::super::live::tests::fixture(&ctx);
        app.model.selected = Some("d:22".into());
        app.drafts.select("d:22").unwrap();
        app.drafts.active.text = "Bản nháp riêng không bị thay đổi".into();
        let attachments = (1..=MAX_FILE_BATCH_FILES)
            .map(|index| {
                let path = files.0.join(format!("Tệp {index:02}.txt"));
                std::fs::write(&path, [7u8; 100]).unwrap();
                Attachment::inspect(&path).unwrap()
            })
            .collect();
        let state = app.live.as_mut().unwrap();
        state.file_batches.fixture(
            "11",
            state.login.generation(),
            "d:22",
            attachments,
            "unknown",
        );
        let render = |app: &mut NativeApp, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(640.0, 480.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| app.show_file_batches(ctx),
            )
        };
        let visible_text = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                    shape.clip_rect.contains_rect(rect).then_some(rect.center())
                }
                _ => None,
            })
        };
        let mut output = render(&mut app, Vec::new());
        for _ in 0..3 {
            output = render(&mut app, Vec::new());
        }
        assert!(
            visible_text(&output, "Tệp 10.txt").is_none(),
            "ten-file body must start at its first row"
        );
        output = render(
            &mut app,
            vec![
                egui::Event::PointerMoved(egui::pos2(320.0, 240.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, -1600.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        for _ in 0..16 {
            output = render(&mut app, Vec::new());
        }
        assert!(
            visible_text(&output, "Tệp 10.txt").is_some(),
            "wheel scrolling must reach the last file within the body clip"
        );
        let keep = visible_text(&output, "Giữ tệp chưa gửi")
            .expect("footer review action stays visible after body scroll");
        assert!(keep.y < 480.0);
        for pressed in [true, false] {
            render(
                &mut app,
                vec![
                    egui::Event::PointerMoved(keep),
                    egui::Event::PointerButton {
                        pos: keep,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        let draft = &app.live.as_ref().unwrap().file_batches.drafts[0];
        assert_eq!(draft.items.len(), 8);
        assert!(draft
            .items
            .iter()
            .all(|item| item.status == Status::Waiting));
        assert_eq!(draft.items[0].file.name, "Tệp 03.txt");
        assert_eq!(draft.items.last().unwrap().file.name, "Tệp 10.txt");
        assert!(draft.request.is_none());
        assert_eq!(app.drafts.active.text, "Bản nháp riêng không bị thay đổi");
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn review_keeps_only_known_unsent_enter_does_not_send_and_draft_text_survives() {
        let files = Files::new();
        let ctx = egui::Context::default();
        let (mut app, root) = super::super::live::tests::fixture(&ctx);
        app.model.selected = Some("d:22".into());
        app.drafts.select("d:22").unwrap();
        app.drafts.active.text = "Bản nháp tiếng Việt đang gõ".into();
        let state = app.live.as_mut().unwrap();
        state.file_batches.fixture(
            "11",
            state.login.generation(),
            "d:22",
            files.files(),
            "unknown",
        );
        let render = |app: &mut NativeApp, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(640.0, 480.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| app.show_file_batches(ctx),
            )
        };
        let mut out = render(&mut app, Vec::new());
        for _ in 0..3 {
            out = render(&mut app, Vec::new());
        }
        let position = out
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "Giữ tệp chưa gửi" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("review action must remain on-screen in compact view");
        for pressed in [true, false] {
            render(
                &mut app,
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        let draft = &app.live.as_ref().unwrap().file_batches.drafts[0];
        assert_eq!(draft.items.len(), 1);
        assert!(draft.items[0].status == Status::Waiting);
        assert!(draft.request.is_none());
        render(
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(app.live.as_ref().unwrap().file_batches.drafts[0]
            .request
            .is_none());
        assert_eq!(app.drafts.active.text, "Bản nháp tiếng Việt đang gõ");
        app.model.selected = Some("d:33".into());
        render(&mut app, Vec::new());
        assert!(!app.live.as_ref().unwrap().file_batches.is_open());
        assert_eq!(
            app.live.as_ref().unwrap().file_batches.drafts[0].thread,
            "d:22"
        );
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
}

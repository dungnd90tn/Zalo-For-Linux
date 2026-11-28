//! Group poll drafts are scoped independently of the message composer.
use super::{
    dialog,
    group_members::Scope,
    poll_time::parse_local,
    polls::{deadline_label, now_ms},
    visuals, NativeApp,
};
use crate::{
    app::live::{LiveCommand, LiveConnection, LiveEvent, LiveWorker, PollCreateOutcome},
    domain::poll::{
        PollDraft, MAX_POLL_DRAFT_OPTION_UTF16, MAX_POLL_DRAFT_QUESTION_UTF16, MAX_POLL_OPTIONS,
    },
};
use eframe::egui::{self, vec2, RichText};
use std::time::Duration;

const CREATE: &str = "Tạo bình chọn";
const MULTIPLE_CHOICES: &str = "Chọn nhiều";
const HIDE_RESULTS: &str = "Ẩn kết quả trước khi bỏ phiếu";
const ALLOW_OPTIONS: &str = "Cho thành viên thêm phương án";
const PIN_ON_CREATE: &str = "Ghim bình chọn";
const UNLIMITED: &str = "Không giới hạn";
const CUSTOM_DEADLINE: &str = "Ngày giờ tùy chọn";
const DEADLINE_PASSED: &str = "Thời hạn đã qua. Chọn thời hạn mới để tạo bình chọn.";
const INVALID_DEADLINE: &str = "Ngày giờ chưa hợp lệ hoặc bị trùng trong múi giờ thiết bị.";
const DEADLINE_PRESETS: [(&str, i64); 4] = [
    ("Sau 15 phút", 15 * 60_000),
    ("Sau 1 giờ", 60 * 60_000),
    ("Sau 1 ngày", 24 * 60 * 60_000),
    ("Sau 7 ngày", 7 * 24 * 60 * 60_000),
];
#[cfg(test)]
const FIXTURE_NOW_MS: i64 = 1_800_000_000_000;

#[derive(Default)]
pub(super) struct CreatePoll {
    serial: u64,
    editor_id: u64,
    view: Option<View>,
    #[cfg(test)]
    fixture: bool,
}

struct View {
    ctx: egui::Context,
    editor_id: egui::Id,
    scope: Scope,
    draft: PollDraft,
    option_ids: Vec<u64>,
    next_option_id: u64,
    focus_option: bool,
    open: bool,
    focus_question: bool,
    status: Status,
    custom_deadline: Option<CustomDeadline>,
    #[cfg(test)]
    reveal_pin_frames: u8,
}

struct CustomDeadline {
    date: String,
    time: String,
    reveal: bool,
}

impl View {
    fn deadline_error(&self, now: i64) -> Option<&'static str> {
        if self.custom_deadline.is_some() && self.draft.closes_at_ms.is_none() {
            Some(INVALID_DEADLINE)
        } else if !self.draft.deadline_is_future(now) {
            Some(DEADLINE_PASSED)
        } else {
            None
        }
    }

    fn select_custom_deadline(&mut self, now: i64) {
        if let Some(custom) = &mut self.custom_deadline {
            custom.reveal = true;
            return;
        }
        let initial = self
            .draft
            .closes_at_ms
            .unwrap_or_else(|| now.saturating_add(DEADLINE_PRESETS[0].1));
        let (date, time) = super::local_parts(initial)
            .map(|parts| {
                (
                    format!(
                        "{:02}/{:02}/{:04}",
                        parts.tm_mday,
                        parts.tm_mon + 1,
                        parts.tm_year + 1900
                    ),
                    format!("{:02}:{:02}", parts.tm_hour, parts.tm_min),
                )
            })
            .unwrap_or_default();
        self.draft.closes_at_ms = parse_local(&date, &time);
        self.custom_deadline = Some(CustomDeadline {
            date,
            time,
            reveal: true,
        });
    }

    fn select_deadline(&mut self, deadline: Option<i64>) {
        if self.custom_deadline.take().is_some() {
            self.clear_custom_editor_state();
        }
        self.draft.closes_at_ms = deadline;
    }

    fn clear_custom_editor_state(&self) {
        self.ctx.data_mut(|data| {
            for field in ["deadline_date", "deadline_time"] {
                data.remove::<egui::widgets::text_edit::TextEditState>(self.editor_id.with(field));
            }
        });
    }
}

impl Drop for View {
    fn drop(&mut self) {
        if self.custom_deadline.is_some() {
            self.clear_custom_editor_state();
        }
        self.ctx.data_mut(|data| {
            data.remove::<egui::widgets::text_edit::TextEditState>(self.editor_id.with("question"));
            for id in &self.option_ids {
                data.remove::<egui::widgets::text_edit::TextEditState>(self.editor_id.with(id));
            }
        });
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Status {
    #[default]
    Editing,
    Submitting(u64),
    Unavailable,
    Unknown,
    Accepted,
    CreatedPinned,
    CreatedPinUnconfirmed,
}

impl Status {
    fn can_submit(self) -> bool {
        matches!(self, Self::Editing | Self::Unavailable)
    }

    fn created(self) -> bool {
        matches!(
            self,
            Self::Accepted | Self::CreatedPinned | Self::CreatedPinUnconfirmed
        )
    }
}

impl CreatePoll {
    pub(super) fn is_open(&self) -> bool {
        self.view.as_ref().is_some_and(|view| view.open)
    }

    fn sync(&mut self, scope: Option<&Scope>) {
        if self
            .view
            .as_ref()
            .is_some_and(|view| scope != Some(&view.scope))
        {
            self.clear();
        }
    }

    pub(super) fn clear(&mut self) {
        self.view = None;
    }

    pub(super) fn interrupted(&mut self) {
        if let Some(view) = self
            .view
            .as_mut()
            .filter(|view| matches!(view.status, Status::Submitting(_)))
        {
            view.status = Status::Unknown;
        }
    }

    fn open(&mut self, scope: Scope, ctx: &egui::Context) {
        self.sync(Some(&scope));
        if let Some(view) = &mut self.view {
            view.open = true;
            if let Some(custom) = &mut view.custom_deadline {
                custom.reveal = view.status.can_submit();
            } else {
                view.focus_question = view.status.can_submit();
            }
            return;
        }
        self.editor_id = self.editor_id.wrapping_add(1);
        self.view = Some(View {
            ctx: ctx.clone(),
            editor_id: egui::Id::new(("group_poll_editor", self.editor_id)),
            scope,
            draft: PollDraft {
                question: String::new(),
                options: vec![String::new(), String::new()],
                allow_multi_choices: false,
                anonymous: false,
                hide_vote_preview: false,
                allow_add_new_option: false,
                pin_on_create: false,
                closes_at_ms: None,
            },
            status: Status::Editing,
            option_ids: vec![0, 1],
            next_option_id: 2,
            focus_option: false,
            open: true,
            focus_question: true,
            custom_deadline: None,
            #[cfg(test)]
            reveal_pin_frames: 0,
        });
    }

    #[cfg(test)]
    pub(super) fn fixture(&mut self, scope: Scope, ctx: &egui::Context) {
        self.open(scope, ctx);
        self.fixture = true;
        let view = self.view.as_mut().unwrap();
        view.focus_question = false;
        view.draft.question = "Họp nhóm vào thời gian nào?".into();
        view.draft.options = vec![
            "Sáng thứ Hai".into(),
            "Chiều thứ Tư".into(),
            "Chiều thứ Sáu".into(),
        ];
        view.option_ids.push(2);
        view.next_option_id = 3;
        view.draft.allow_multi_choices = true;
        view.draft.hide_vote_preview =
            std::env::var_os("ZALO_UI_FIXTURE_POLL_HIDE_RESULTS").is_some();
        view.draft.allow_add_new_option = !view.draft.hide_vote_preview
            && std::env::var_os("ZALO_UI_FIXTURE_POLL_ALLOW_OPTIONS").is_some();
        view.draft.pin_on_create = std::env::var_os("ZALO_UI_FIXTURE_POLL_PIN").is_some();
        view.reveal_pin_frames = if view.draft.pin_on_create { 3 } else { 0 };
        if std::env::var_os("ZALO_UI_FIXTURE_POLL_DEADLINE").is_some() {
            view.draft.closes_at_ms = Some(FIXTURE_NOW_MS + 60 * 60_000);
        }
        if std::env::var_os("ZALO_UI_FIXTURE_POLL_CUSTOM").is_some() {
            view.select_custom_deadline(FIXTURE_NOW_MS);
        }
        if std::env::var_os("ZALO_UI_FIXTURE_POLL_PIN_UNCONFIRMED").is_some() {
            view.draft.pin_on_create = true;
            view.status = Status::CreatedPinUnconfirmed;
        }
    }

    pub(super) fn observe(&mut self, scope: Option<&Scope>, event: &LiveEvent) {
        let LiveEvent::PollCreated {
            account_id,
            request_id,
            generation,
            thread,
            privacy_revision,
            outcome,
        } = event
        else {
            return;
        };
        let Some(view) = self.view.as_mut().filter(|view| {
            scope == Some(&view.scope)
                && view.scope.account == *account_id
                && view.scope.thread == *thread
                && view.scope.generation == *generation
                && view.scope.privacy_revision == *privacy_revision
                && view.status == Status::Submitting(*request_id)
        }) else {
            return;
        };
        view.status = match outcome {
            PollCreateOutcome::Accepted { .. } => Status::Accepted,
            PollCreateOutcome::CreatedPinned { .. } => Status::CreatedPinned,
            PollCreateOutcome::CreatedPinUnconfirmed { .. } => Status::CreatedPinUnconfirmed,
            PollCreateOutcome::Unavailable => Status::Unavailable,
            PollCreateOutcome::Unknown => Status::Unknown,
        };
        if view.status.created() && !view.open {
            self.view = None;
        }
    }

    fn show(
        &mut self,
        ctx: &egui::Context,
        title: &str,
        available: bool,
        worker: Option<&LiveWorker>,
        now: i64,
    ) {
        let Some(view) = self.view.as_mut().filter(|view| view.open) else {
            return;
        };
        let can_edit = view.status.can_submit();
        let mut submit = false;
        let mut close = false;
        let response = dialog::show(ctx, "group_poll_create", CREATE, 440.0, false, |ui| {
            dialog::body(ui, |ui| {
                if let Some(status) = notice(view.status, available) {
                    ui.label(status);
                }
                if can_edit && view.custom_deadline.is_none() && view.deadline_error(now).is_some()
                {
                    ui.colored_label(crate::theme::palette(ctx).error, DEADLINE_PASSED);
                }
                if view.status.created() {
                    return;
                }
                ui.add_enabled_ui(can_edit, |ui| edit_form(ui, view, title, now));
            });
            dialog::footer(ui, |ui| {
                if can_edit {
                    let deadline_error = view.deadline_error(now);
                    let draft_valid = view.draft.validated().is_ok();
                    submit = visuals::primary_button(
                        ui,
                        available && draft_valid && deadline_error.is_none(),
                        CREATE,
                        vec2(120.0, 44.0),
                    )
                    .on_disabled_hover_text(if !available {
                        "Cần kết nối Zalo để tạo bình chọn."
                    } else {
                        deadline_error.unwrap_or(
                            "Nhập câu hỏi và ít nhất hai phương án khác nhau trong giới hạn.",
                        )
                    })
                    .clicked();
                }
                close = ui
                    .button(if view.status.created() {
                        "Xong"
                    } else {
                        "Đóng"
                    })
                    .clicked();
                if !view.status.created() {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(can_edit, |ui| deadline_picker(ui, view, now));
                    });
                }
            });
        });
        if let Some(deadline) = view
            .draft
            .closes_at_ms
            .filter(|_| can_edit && view.deadline_error(now).is_none())
        {
            let delay = deadline.saturating_sub(now).min(60_000);
            ctx.request_repaint_after(Duration::from_millis(delay as u64));
        }
        if response.closed || close {
            ctx.memory_mut(|memory| memory.close_popup());
            if view.status.created() {
                self.view = None;
            } else {
                view.open = false;
            }
        } else if submit && view.deadline_error(now).is_none() {
            if let (Some(worker), Ok(draft)) = (worker, view.draft.validated()) {
                self.serial = self.serial.wrapping_add(1);
                let request_id = self.serial;
                view.status = if worker
                    .submit(LiveCommand::CreatePoll {
                        request_id,
                        generation: view.scope.generation,
                        thread: view.scope.thread.clone(),
                        privacy_revision: view.scope.privacy_revision,
                        draft,
                    })
                    .is_ok()
                {
                    Status::Submitting(request_id)
                } else {
                    Status::Unavailable
                };
            }
        }
    }
}

fn deadline_picker(ui: &mut egui::Ui, view: &mut View, now: i64) {
    let selected = view.draft.closes_at_ms;
    let title = selected
        .and_then(super::local_parts)
        .map(|parts| {
            format!(
                "Đóng {:02}:{:02} · {:02}/{:02}",
                parts.tm_hour,
                parts.tm_min,
                parts.tm_mday,
                parts.tm_mon + 1
            )
        })
        .unwrap_or_else(|| {
            if view.custom_deadline.is_some() {
                CUSTOM_DEADLINE.into()
            } else if selected.is_some() {
                "Đã đặt thời hạn".into()
            } else {
                format!("Thời hạn · {UNLIMITED}")
            }
        });
    let tooltip = selected.map_or_else(
        || "Chọn thời hạn đóng bình chọn".into(),
        |deadline| format!("Đóng lúc {} (giờ thiết bị)", deadline_label(deadline)),
    );
    let response = egui::ComboBox::from_id_salt(view.editor_id.with("deadline"))
        .width(174.0)
        .height(240.0)
        .selected_text(title)
        .truncate()
        .icon(|ui, rect, visuals, open, _| {
            let icon = if open {
                "fa-Chevron_Up_24_Line"
            } else {
                "fa-Chevron_Down_24_Line"
            };
            super::visuals::source_icon(ui, rect, icon, visuals.fg_stroke.color);
        })
        .show_ui(ui, |ui| {
            ui.spacing_mut().interact_size.y = 32.0;
            let custom = view.custom_deadline.is_some();
            if ui
                .selectable_label(selected.is_none() && !custom, UNLIMITED)
                .clicked()
            {
                view.select_deadline(None);
            }
            for (label, offset) in DEADLINE_PRESETS {
                if ui.selectable_label(false, label).clicked() {
                    view.select_deadline(Some(now.saturating_add(offset)));
                }
            }
            if ui.selectable_label(custom, CUSTOM_DEADLINE).clicked() {
                view.select_custom_deadline(now);
            }
        })
        .response;
    visuals::focus_outline(ui, &response, response.rect, 12.0);
    response.on_hover_text(tooltip);
}

fn available(state: &super::live::LiveState, pending_page: bool) -> bool {
    #[cfg(test)]
    if state.poll_create.fixture {
        return true;
    }
    state.polls.available()
        && state.worker.is_some()
        && state.connection == LiveConnection::Online
        && !pending_page
}

fn notice(status: Status, available: bool) -> Option<&'static str> {
    match status {
        Status::Editing if available => None,
        Status::Editing => Some("Kết nối lại để tạo bình chọn. Nội dung vẫn được giữ."),
        Status::Submitting(_) => Some("Đang chờ Zalo xác nhận…"),
        Status::Unavailable => {
            Some("Chưa tạo được bình chọn. Kiểm tra quyền trong nhóm và kết nối.")
        }
        Status::Unknown => {
            Some("Chưa rõ kết quả. Hãy kiểm tra tin nhắn trong nhóm trước khi tạo bình chọn khác.")
        }
        Status::Accepted => Some("Zalo đã xác nhận tạo bình chọn."),
        Status::CreatedPinned => Some("Zalo đã xác nhận tạo và ghim bình chọn."),
        Status::CreatedPinUnconfirmed => {
            Some("Đã tạo bình chọn, chưa xác nhận được trạng thái ghim. Kiểm tra trong nhóm.")
        }
    }
}

fn edit_form(ui: &mut egui::Ui, view: &mut View, title: &str, now: i64) {
    let colors = crate::theme::palette(ui.ctx());
    let width = ui.available_width();
    let margin = egui::Margin::symmetric(10.0, 10.0);
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Câu hỏi").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(title).color(colors.text_secondary)).truncate())
                .on_hover_text(title);
        });
    });
    let question = ui.add(
        egui::TextEdit::singleline(&mut view.draft.question)
            .id(view.editor_id.with("question"))
            .hint_text("Nhập câu hỏi")
            .desired_width(width - margin.sum().x)
            .margin(margin)
            .char_limit(MAX_POLL_DRAFT_QUESTION_UTF16),
    );
    if std::mem::take(&mut view.focus_question) {
        question.request_focus();
    }
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut view.draft.allow_multi_choices, MULTIPLE_CHOICES)
            .on_hover_text("Cho phép chọn nhiều phương án");
        ui.checkbox(&mut view.draft.anonymous, "Ẩn danh")
            .on_hover_text("Bình chọn ẩn danh");
        ui.checkbox(&mut view.draft.hide_vote_preview, HIDE_RESULTS);
    });
    if view.draft.hide_vote_preview {
        view.draft.allow_add_new_option = false;
    }
    if view.custom_deadline.is_some() {
        custom_deadline_fields(ui, view, now);
    }
    let count = view.draft.options.len();
    let added = ui
        .horizontal(|ui| {
            ui.label(RichText::new(format!("Phương án · {count}/{MAX_POLL_OPTIONS}")).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled(
                    count < MAX_POLL_OPTIONS,
                    egui::Button::new("Thêm phương án").min_size(vec2(0.0, 44.0)),
                )
                .clicked()
            })
            .inner
        })
        .inner;
    let mut remove = None;
    let focus_option = std::mem::take(&mut view.focus_option);
    for (index, option) in view.draft.options.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let label = format!("Phương án {}", index + 1);
            let reserve = if count > 2 {
                visuals::ICON_BUTTON + ui.spacing().item_spacing.x
            } else {
                0.0
            };
            let edit = ui.add(
                egui::TextEdit::singleline(option)
                    .id(view.editor_id.with(view.option_ids[index]))
                    .hint_text(&label)
                    .desired_width((width - reserve - margin.sum().x).max(0.0))
                    .margin(margin)
                    .char_limit(MAX_POLL_DRAFT_OPTION_UTF16),
            );
            if focus_option && index + 1 == count {
                edit.request_focus();
                edit.scroll_to_me(Some(egui::Align::Center));
            }
            if count > 2
                && visuals::icon_button(
                    ui,
                    visuals::Icon::Close,
                    &format!("Xóa phương án {}", index + 1),
                    ui.is_enabled(),
                )
                .clicked()
            {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        view.draft.options.remove(index);
        let id = view.editor_id.with(view.option_ids.remove(index));
        ui.ctx()
            .data_mut(|data| data.remove::<egui::widgets::text_edit::TextEditState>(id));
    }
    if added {
        view.draft.options.push(String::new());
        view.option_ids.push(view.next_option_id);
        view.next_option_id = view.next_option_id.wrapping_add(1);
        view.focus_option = true;
        ui.ctx().request_repaint();
    }
    ui.add_enabled(
        !view.draft.hide_vote_preview,
        egui::Checkbox::new(&mut view.draft.allow_add_new_option, ALLOW_OPTIONS),
    )
    .on_disabled_hover_text("Tắt ẩn kết quả để cho thành viên thêm phương án.");
    let pin = ui
        .checkbox(&mut view.draft.pin_on_create, PIN_ON_CREATE)
        .on_hover_text("Kiểm tra quyền và chỗ trống trong danh sách ghim trước khi tạo.");
    #[cfg(test)]
    if view.reveal_pin_frames > 0 {
        view.reveal_pin_frames -= 1;
        if view.reveal_pin_frames == 0 {
            pin.scroll_to_me_animation(
                Some(egui::Align::BOTTOM),
                egui::style::ScrollAnimation::none(),
            );
        }
        ui.ctx().request_repaint();
    }
    #[cfg(not(test))]
    let _ = pin;
}

fn custom_deadline_fields(ui: &mut egui::Ui, view: &mut View, now: i64) {
    let Some(custom) = &mut view.custom_deadline else {
        return;
    };
    ui.separator();
    ui.label(RichText::new("Đóng theo giờ thiết bị").strong());
    let reveal = std::mem::take(&mut custom.reveal);
    let margin = egui::Margin::symmetric(10.0, 10.0);
    let input = ui.horizontal(|ui| {
        let date = ui
            .vertical(|ui| {
                let label = ui.label("Ngày · DD/MM/YYYY");
                ui.add(
                    egui::TextEdit::singleline(&mut custom.date)
                        .id(view.editor_id.with("deadline_date"))
                        .desired_width(145.0)
                        .min_size(vec2(0.0, 44.0))
                        .margin(margin)
                        .char_limit(24),
                )
                .labelled_by(label.id)
            })
            .inner;
        let time = ui
            .vertical(|ui| {
                let label = ui.label("Giờ · HH:MM");
                ui.add(
                    egui::TextEdit::singleline(&mut custom.time)
                        .id(view.editor_id.with("deadline_time"))
                        .desired_width(90.0)
                        .min_size(vec2(0.0, 44.0))
                        .margin(margin)
                        .char_limit(16),
                )
                .labelled_by(label.id)
            })
            .inner;
        if reveal && ui.is_enabled() {
            date.request_focus();
        }
        date.changed() || time.changed()
    });
    if input.inner {
        view.draft.closes_at_ms = parse_local(&custom.date, &custom.time);
    }
    if reveal {
        input
            .response
            .scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
    }
    if ui.is_enabled() {
        if let Some(error) = view.deadline_error(now) {
            ui.colored_label(crate::theme::palette(ui.ctx()).error, error);
        }
    }
}

impl NativeApp {
    pub(super) fn sync_poll_create(&mut self) {
        let scope = self
            .live
            .as_ref()
            .and_then(|state| self.group_pin_scope(state));
        if let Some(state) = &mut self.live {
            state.poll_create.sync(scope.as_ref());
        }
    }

    pub(super) fn poll_create_button(&mut self, ui: &mut egui::Ui, enabled: bool) -> bool {
        let Some(state) = &self.live else {
            return false;
        };
        let Some(scope) = self.group_pin_scope(state) else {
            return false;
        };
        let available = available(state, self.model.pending);
        let resumable = state
            .poll_create
            .view
            .as_ref()
            .is_some_and(|view| view.scope == scope);
        if visuals::icon_button(
            ui,
            visuals::Icon::Poll,
            if available || resumable {
                CREATE
            } else {
                "Tạo bình chọn · cần kết nối Zalo"
            },
            enabled && (available || resumable),
        )
        .clicked()
        {
            if let Some(state) = &mut self.live {
                state.poll_create.open(scope, ui.ctx());
            }
            self.latch_modal_input(ui.ctx());
        }
        true
    }

    pub(super) fn show_poll_create(&mut self, ctx: &egui::Context) {
        self.sync_poll_create();
        if !self
            .live
            .as_ref()
            .is_some_and(|state| state.poll_create.is_open())
        {
            return;
        }
        let title = self
            .model
            .selected
            .as_deref()
            .and_then(|thread| self.visible_conversation(thread))
            .map(super::display_title)
            .unwrap_or_default();
        let Some(state) = &mut self.live else { return };
        let available = available(state, self.model.pending);
        let now = now_ms();
        #[cfg(test)]
        let now = if state.poll_create.fixture {
            FIXTURE_NOW_MS
        } else {
            now
        };
        state
            .poll_create
            .show(ctx, &title, available, state.worker.as_ref(), now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(
        ctx: &egui::Context,
        form: &mut CreatePoll,
        worker: &LiveWorker,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        render_at(ctx, form, worker, events, FIXTURE_NOW_MS)
    }

    fn render_at(
        ctx: &egui::Context,
        form: &mut CreatePoll,
        worker: &LiveWorker,
        events: Vec<egui::Event>,
        now: i64,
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
            |ctx| form.show(ctx, "Nhóm kiểm thử", true, Some(worker), now),
        )
    }

    fn click(
        frame: &mut impl FnMut(Vec<egui::Event>) -> egui::FullOutput,
        output: &egui::FullOutput,
        label: &str,
    ) -> egui::FullOutput {
        let pos = output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"));
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(pos), pointer(true)]);
        frame(vec![pointer(false)])
    }

    #[test]
    fn compact_pinned_poll_has_explicit_intent_and_terminal_partial_success() {
        for confirmed in [false, true] {
            let ctx = egui::Context::default();
            visuals::install(&ctx);
            ctx.style_mut(|style| style.animation_time = 0.0);
            let scope = Scope {
                account: "11".into(),
                auth: Some(3),
                thread: "g:22".into(),
                generation: 5,
                privacy_revision: 7,
            };
            let mut form = CreatePoll::default();
            form.open(scope.clone(), &ctx);
            let draft = &mut form.view.as_mut().unwrap().draft;
            assert!(!draft.pin_on_create);
            draft.question = "Họp khi nào?".into();
            draft.options = vec!["Thứ Hai".into(), "Thứ Tư".into()];
            let (worker, mut commands, _events) = LiveWorker::presentation_fixture(&scope.account);
            {
                let mut frame = |events| render(&ctx, &mut form, &worker, events);
                frame(Vec::new());
                frame(Vec::new());
                frame(vec![
                    egui::Event::PointerMoved(egui::pos2(320.0, 240.0)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(0.0, -500.0),
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
                let output = frame(Vec::new());
                let output = click(&mut frame, &output, PIN_ON_CREATE);
                assert!(
                    commands.try_recv().is_err(),
                    "checking the intent never sends"
                );
                click(&mut frame, &output, CREATE);
            }
            let LiveCommand::CreatePoll {
                request_id, draft, ..
            } = commands.try_recv().unwrap()
            else {
                panic!("expected poll creation")
            };
            assert!(draft.pin_on_create);
            let outcome = if confirmed {
                PollCreateOutcome::CreatedPinned { poll_id: 19 }
            } else {
                PollCreateOutcome::CreatedPinUnconfirmed { poll_id: 19 }
            };
            let response = |generation, request_id| LiveEvent::PollCreated {
                account_id: scope.account.clone(),
                request_id,
                generation,
                thread: scope.thread.clone(),
                privacy_revision: scope.privacy_revision,
                outcome,
            };
            form.observe(Some(&scope), &response(scope.generation + 1, request_id));
            form.observe(Some(&scope), &response(scope.generation, request_id + 1));
            assert!(form.view.as_ref().unwrap().status == Status::Submitting(request_id));
            form.observe(Some(&scope), &response(scope.generation, request_id));
            let expected = if confirmed {
                Status::CreatedPinned
            } else {
                Status::CreatedPinUnconfirmed
            };
            assert!(form.view.as_ref().unwrap().status == expected);
            assert!(form.view.as_ref().unwrap().draft.pin_on_create);
            let output = render(&ctx, &mut form, &worker, Vec::new());
            assert_eq!(
                output
                    .shapes
                    .iter()
                    .filter(|shape| matches!(
                        &shape.shape, egui::Shape::Text(text) if text.galley.job.text == CREATE
                    ))
                    .count(),
                1,
                "a created poll only renders the title, never a recreate button"
            );
            assert!(commands.try_recv().is_err());
            click(
                &mut |events| render(&ctx, &mut form, &worker, events),
                &output,
                "Xong",
            );
            assert!(form.view.is_none());
            form.open(scope.clone(), &ctx);
            form.observe(Some(&scope), &response(scope.generation, request_id));
            assert!(form.view.as_ref().unwrap().status == Status::Editing);
            assert!(!form.view.as_ref().unwrap().draft.pin_on_create);
        }
    }

    #[test]
    fn hiding_results_clears_member_added_options_before_submission() {
        let ctx = egui::Context::default();
        visuals::install(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.0);
        let scope = Scope {
            account: "11".into(),
            auth: Some(3),
            thread: "g:22".into(),
            generation: 5,
            privacy_revision: 7,
        };
        let mut form = CreatePoll::default();
        form.open(scope.clone(), &ctx);
        let draft = &mut form.view.as_mut().unwrap().draft;
        draft.question = "Họp khi nào?".into();
        draft.options = vec!["Thứ Hai".into(), "Thứ Tư".into()];
        let (worker, mut commands, _events) = LiveWorker::presentation_fixture(&scope.account);
        let scroll = |delta| {
            vec![
                egui::Event::PointerMoved(egui::pos2(320.0, 240.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, delta),
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        {
            let mut frame = |events| render(&ctx, &mut form, &worker, events);
            frame(Vec::new());
            frame(Vec::new());
            frame(scroll(-500.0));
            let output = frame(Vec::new());
            click(&mut frame, &output, ALLOW_OPTIONS);
        }
        assert!(form.view.as_ref().unwrap().draft.allow_add_new_option);
        {
            let mut frame = |events| render(&ctx, &mut form, &worker, events);
            frame(scroll(500.0));
            let output = frame(Vec::new());
            click(&mut frame, &output, HIDE_RESULTS);
        }
        assert!(!form.view.as_ref().unwrap().draft.allow_add_new_option);
        {
            let mut frame = |events| render(&ctx, &mut form, &worker, events);
            frame(scroll(-500.0));
            let output = frame(Vec::new());
            let output = click(&mut frame, &output, ALLOW_OPTIONS);
            click(&mut frame, &output, CREATE);
        }
        let LiveCommand::CreatePoll { draft, .. } = commands.try_recv().unwrap() else {
            panic!("expected poll creation");
        };
        assert!(draft.hide_vote_preview);
        assert!(!draft.allow_add_new_option);
    }

    #[test]
    fn compact_poll_submit_keeps_draft_until_scoped_confirmation() {
        let ctx = egui::Context::default();
        visuals::install(&ctx);
        let scope = Scope {
            account: "11".into(),
            auth: Some(3),
            thread: "g:22".into(),
            generation: 5,
            privacy_revision: 7,
        };
        let mut form = CreatePoll::default();
        form.open(scope.clone(), &ctx);
        let (worker, mut commands, _events) = LiveWorker::presentation_fixture(&scope.account);
        let enter = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        {
            let mut frame = |events| render(&ctx, &mut form, &worker, events);
            frame(Vec::new());
            let output = frame(Vec::new());
            click(&mut frame, &output, CREATE);
            assert!(commands.try_recv().is_err());
            click(&mut frame, &output, "Nhập câu hỏi");
            let output = frame(vec![egui::Event::Text("  Họp lúc nào?  ".into())]);
            click(&mut frame, &output, "Phương án 1");
            let output = frame(vec![egui::Event::Text("  Thứ Hai".into())]);
            click(&mut frame, &output, "Phương án 2");
            let output = frame(vec![egui::Event::Text("  Thứ Tư  ".into())]);
            let output = click(&mut frame, &output, MULTIPLE_CHOICES);
            click(&mut frame, &output, HIDE_RESULTS);
            assert!(commands.try_recv().is_err());
            frame(vec![enter(egui::Key::Escape)]);
        }
        assert!(!form.is_open());
        assert!(form.view.as_ref().unwrap().draft.hide_vote_preview);
        assert_eq!(
            form.view.as_ref().unwrap().draft.question,
            "  Họp lúc nào?  "
        );
        form.open(scope.clone(), &ctx);
        let output = render(&ctx, &mut form, &worker, Vec::new());
        click(
            &mut |events| render(&ctx, &mut form, &worker, events),
            &output,
            CREATE,
        );
        let LiveCommand::CreatePoll {
            request_id,
            generation,
            thread,
            privacy_revision,
            draft,
        } = commands.try_recv().unwrap()
        else {
            panic!("expected explicit poll creation");
        };
        assert_eq!(
            (generation, thread.as_str(), privacy_revision),
            (
                scope.generation,
                scope.thread.as_str(),
                scope.privacy_revision
            )
        );
        assert_eq!(draft.question, "Họp lúc nào?");
        assert_eq!(draft.options, ["Thứ Hai", "Thứ Tư"]);
        assert!(draft.allow_multi_choices);
        assert!(!draft.anonymous);
        assert!(draft.hide_vote_preview);
        assert_eq!(draft.closes_at_ms, None);
        assert!(commands.try_recv().is_err());

        let result = |generation, outcome| LiveEvent::PollCreated {
            account_id: scope.account.clone(),
            request_id,
            generation,
            thread: scope.thread.clone(),
            privacy_revision,
            outcome,
        };
        form.observe(
            Some(&scope),
            &result(generation + 1, PollCreateOutcome::Accepted { poll_id: 19 }),
        );
        assert!(form.view.as_ref().unwrap().status == Status::Submitting(request_id));
        form.observe(
            Some(&scope),
            &result(generation, PollCreateOutcome::Unknown),
        );
        let output = render(&ctx, &mut form, &worker, Vec::new());
        assert_eq!(
            output
                .shapes
                .iter()
                .filter(|shape| matches!(
                    &shape.shape, egui::Shape::Text(text) if text.galley.job.text == CREATE
                ))
                .count(),
            1,
            "unknown result only renders the title, with no retry"
        );
        assert!(commands.try_recv().is_err());
        assert_eq!(
            form.view.as_ref().unwrap().draft.options,
            ["  Thứ Hai", "  Thứ Tư  "]
        );
        let mut other = scope.clone();
        other.privacy_revision += 1;
        form.sync(Some(&other));
        assert!(form.view.is_none());
        form.open(other, &ctx);
        assert!(!form.view.as_ref().unwrap().draft.hide_vote_preview);
    }

    #[test]
    fn compact_deadline_keeps_absolute_time_and_requires_a_new_choice_after_expiry() {
        let ctx = egui::Context::default();
        visuals::install(&ctx);
        let scope = Scope {
            account: "11".into(),
            auth: Some(3),
            thread: "g:22".into(),
            generation: 5,
            privacy_revision: 7,
        };
        let mut form = CreatePoll::default();
        form.open(scope.clone(), &ctx);
        let view = form.view.as_mut().unwrap();
        view.draft.question = "Họp lúc nào?".into();
        view.draft.options = vec!["Thứ Hai".into(), "Thứ Tư".into()];
        let (worker, mut commands, _events) = LiveWorker::presentation_fixture(&scope.account);
        let deadline_title = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text.starts_with("Đóng ") => {
                        Some(text.galley.job.text.clone())
                    }
                    _ => None,
                })
                .expect("deadline picker label")
        };
        let menu_option_visible = |output: &egui::FullOutput| {
            output.shapes.iter().any(|shape| {
                matches!(
                    &shape.shape,
                    egui::Shape::Text(text) if text.galley.job.text == "Sau 15 phút"
                )
            })
        };

        {
            let mut frame = |events| render(&ctx, &mut form, &worker, events);
            frame(Vec::new());
            let output = frame(Vec::new());
            click(&mut frame, &output, "Thời hạn · Không giới hạn");
            let output = frame(Vec::new());
            click(&mut frame, &output, "Sau 15 phút");
            let output = frame(Vec::new());
            click(&mut frame, &output, &deadline_title(&output));
            assert!(menu_option_visible(&frame(Vec::new())));
            frame(vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        let expired_at = FIXTURE_NOW_MS + 15 * 60_000;
        assert!(!form.is_open());
        assert_eq!(
            form.view.as_ref().unwrap().draft.closes_at_ms,
            Some(expired_at)
        );
        form.open(scope.clone(), &ctx);
        let later = expired_at + 60_000;
        {
            let mut frame = |events| render_at(&ctx, &mut form, &worker, events, later);
            frame(Vec::new());
            let output = frame(Vec::new());
            assert!(!menu_option_visible(&output));
            let deadline_title = deadline_title(&output);
            assert!(output.shapes.iter().any(|shape| matches!(
                &shape.shape,
                egui::Shape::Text(text) if text.galley.job.text == DEADLINE_PASSED
            )));
            let output = click(&mut frame, &output, CREATE);
            assert!(commands.try_recv().is_err());
            click(&mut frame, &output, &deadline_title);
            let output = frame(Vec::new());
            click(&mut frame, &output, "Sau 15 phút");
        }
        let deadline = later + 15 * 60_000;
        assert_eq!(
            form.view.as_ref().unwrap().draft.closes_at_ms,
            Some(deadline)
        );
        let mut frame = |events| render_at(&ctx, &mut form, &worker, events, later + 60_000);
        let output = frame(Vec::new());
        click(&mut frame, &output, CREATE);
        let LiveCommand::CreatePoll { draft, .. } = commands.try_recv().unwrap() else {
            panic!("expected scheduled poll");
        };
        assert_eq!(draft.closes_at_ms, Some(deadline));
    }

    #[test]
    fn custom_deadline_preserves_invalid_input_and_only_submits_the_corrected_time() {
        let ctx = egui::Context::default();
        visuals::install(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.0);
        let scope = Scope {
            account: "11".into(),
            auth: Some(3),
            thread: "g:22".into(),
            generation: 5,
            privacy_revision: 7,
        };
        let mut form = CreatePoll::default();
        form.open(scope.clone(), &ctx);
        let view = form.view.as_mut().unwrap();
        view.draft.question = "Họp lúc nào?".into();
        view.draft.options = vec!["Thứ Hai".into(), "Thứ Tư".into()];
        let (worker, mut commands, _events) = LiveWorker::presentation_fixture(&scope.account);

        {
            let mut frame = |events| render(&ctx, &mut form, &worker, events);
            frame(Vec::new());
            let output = frame(Vec::new());
            click(&mut frame, &output, "Thời hạn · Không giới hạn");
            let output = frame(Vec::new());
            click(&mut frame, &output, CUSTOM_DEADLINE);
            frame(Vec::new());
        }
        let custom = form
            .view
            .as_ref()
            .unwrap()
            .custom_deadline
            .as_ref()
            .unwrap();
        let prefilled_date = custom.date.clone();
        let prefilled_time = custom.time.clone();
        let replace = |text: &str| {
            vec![
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                },
                egui::Event::Text(text.into()),
            ]
        };

        {
            let mut frame = |events| render(&ctx, &mut form, &worker, events);
            let output = frame(Vec::new());
            click(&mut frame, &output, &prefilled_date);
            let output = frame(replace("31/02/2032"));
            let output = click(&mut frame, &output, CREATE);
            assert!(commands.try_recv().is_err());
            assert!(output.shapes.iter().any(|shape| matches!(
                &shape.shape,
                egui::Shape::Text(text) if text.galley.job.text == INVALID_DEADLINE
            )));
            click(&mut frame, &output, "Đóng");
        }
        assert!(!form.is_open());
        let view = form.view.as_ref().unwrap();
        assert_eq!(view.custom_deadline.as_ref().unwrap().date, "31/02/2032");
        assert_eq!(view.draft.closes_at_ms, None);
        form.open(scope, &ctx);

        let mut frame = |events| render(&ctx, &mut form, &worker, events);
        frame(Vec::new());
        let output = frame(Vec::new());
        click(&mut frame, &output, "31/02/2032");
        let output = frame(replace("28/02/2032"));
        click(&mut frame, &output, &prefilled_time);
        let output = frame(replace("10:20"));
        click(&mut frame, &output, CREATE);
        let LiveCommand::CreatePoll { draft, .. } = commands.try_recv().unwrap() else {
            panic!("expected poll with a custom deadline");
        };
        let expected = parse_local("28/02/2032", "10:20").unwrap();
        assert_eq!(draft.closes_at_ms, Some(expected));
    }
}

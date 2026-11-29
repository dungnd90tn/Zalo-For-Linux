//! Account-scoped group creation. Friend verification and durable writes belong to the worker.
use super::{dialog, visuals, NativeApp};
use crate::{
    app::live::{
        GroupCreateOutcome, GroupInviteTarget, LiveCommand, LiveConnection, LiveEvent, LiveWorker,
    },
    domain::group_create::{
        GroupDraft, MAX_GROUP_MEMBERS, MAX_GROUP_NAME_UTF16, MIN_GROUP_MEMBERS,
    },
};
use eframe::egui::{self, vec2, RichText};

const CREATE: &str = "Tạo nhóm";
const MAX_RESULTS: usize = 25;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Scope {
    account: String,
    auth: u64,
    privacy_revision: u64,
}

pub(super) fn scope(state: &super::live::LiveState) -> Option<Scope> {
    state.privacy.ready().then_some(())?;
    Some(Scope {
        account: state.account.as_ref()?.id.clone(),
        auth: state.login.generation(),
        privacy_revision: state.privacy.revision,
    })
}

#[derive(Default)]
pub(super) struct GroupCreate {
    serial: u64,
    editor: u64,
    view: Option<View>,
    #[cfg(test)]
    fixture: bool,
}

struct View {
    scope: Scope,
    ctx: egui::Context,
    id: egui::Id,
    name: String,
    search: String,
    query: String,
    entries: Vec<GroupInviteTarget>,
    selected: Vec<GroupInviteTarget>,
    lookup: Option<u64>,
    lookup_failed: bool,
    status: Status,
    open: bool,
    focus: bool,
}

impl View {
    fn draft(&self) -> GroupDraft {
        GroupDraft {
            name: self.name.clone(),
            members: self
                .selected
                .iter()
                .map(|entry| entry.contact.clone())
                .collect(),
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.ctx.data_mut(|data| {
            for field in ["name", "search"] {
                data.remove::<egui::widgets::text_edit::TextEditState>(self.id.with(field));
            }
        });
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Status {
    Editing,
    Submitting(u64),
    Unavailable,
    Unknown,
    Created {
        confirmed: Option<usize>,
        requested: usize,
    },
}

impl Status {
    fn can_edit(&self) -> bool {
        matches!(self, Self::Editing | Self::Unavailable)
    }
    fn created(&self) -> bool {
        matches!(self, Self::Created { .. })
    }
    fn note(&self) -> Option<String> {
        match self {
            Self::Editing => None,
            Self::Submitting(_) => Some("Đang chờ Zalo xác nhận tạo nhóm…".into()),
            Self::Unavailable => Some("Chưa tạo được nhóm. Kiểm tra kết nối và chọn lại bạn bè hợp lệ.".into()),
            Self::Unknown => Some("Chưa xác nhận được kết quả. Kiểm tra danh sách nhóm trên Zalo trước khi tạo nhóm khác.".into()),
            Self::Created { confirmed: Some(count), requested } => Some(format!("Đã tạo nhóm. Zalo xác nhận {count}/{requested} người được chọn. Mở Danh bạ → Nhóm → Cập nhật để tìm nhóm và kiểm tra thành viên.")),
            Self::Created { confirmed: None, .. } => Some("Zalo đã xác nhận tạo nhóm, chưa xác nhận được số người đã tham gia. Mở Danh bạ → Nhóm → Cập nhật để tìm nhóm và kiểm tra thành viên.".into()),
        }
    }
}

impl GroupCreate {
    pub(super) fn is_open(&self) -> bool {
        self.view.as_ref().is_some_and(|view| view.open)
    }
    pub(super) fn clear(&mut self) {
        self.view = None;
    }
    fn sync(&mut self, current: Option<&Scope>) {
        if self
            .view
            .as_ref()
            .is_some_and(|view| current != Some(&view.scope))
        {
            self.clear();
        }
    }
    pub(super) fn interrupted(&mut self) {
        if let Some(view) = &mut self.view {
            if matches!(view.status, Status::Submitting(_)) {
                view.status = Status::Unknown;
            }
            if view.lookup.take().is_some() {
                view.lookup_failed = true;
            }
        }
    }
    fn open(&mut self, ctx: &egui::Context, scope: Scope) {
        self.sync(Some(&scope));
        if let Some(view) = &mut self.view {
            view.open = true;
            return;
        }
        self.editor = self.editor.wrapping_add(1);
        let id = egui::Id::new((
            "group_create_editor",
            self.editor,
            &scope.account,
            scope.auth,
            scope.privacy_revision,
        ));
        self.view = Some(View {
            scope,
            ctx: ctx.clone(),
            id,
            name: String::new(),
            search: String::new(),
            query: String::new(),
            entries: Vec::new(),
            selected: Vec::new(),
            lookup: None,
            lookup_failed: false,
            status: Status::Editing,
            open: true,
            focus: true,
        });
    }
    fn lookup(&mut self, worker: Option<&LiveWorker>) {
        let Some(view) = self.view.as_mut().filter(|view| view.status.can_edit()) else {
            return;
        };
        self.serial = self.serial.wrapping_add(1).max(1);
        let id = self.serial;
        view.query = view.search.trim().to_owned();
        view.entries.clear();
        view.lookup_failed = false;
        view.lookup = Some(id);
        if !worker.is_some_and(|worker| {
            worker
                .submit(LiveCommand::GroupCreateTargets {
                    request_id: id,
                    privacy_revision: view.scope.privacy_revision,
                    query: view.query.clone(),
                })
                .is_ok()
        }) {
            view.lookup = None;
            view.lookup_failed = true;
        }
    }
    pub(super) fn observe(&mut self, current: Option<&Scope>, event: &LiveEvent) {
        self.sync(current);
        let Some(view) = self.view.as_mut() else {
            return;
        };
        if event.account_id() != view.scope.account {
            return;
        }
        match event {
            LiveEvent::GroupCreateTargets {
                request_id,
                privacy_revision,
                query,
                targets,
                ..
            } if *privacy_revision == view.scope.privacy_revision
                && view.lookup == Some(*request_id)
                && query == &view.query =>
            {
                view.lookup = None;
                let valid = targets
                    .as_ref()
                    .filter(|entries| valid_targets(entries, &view.scope.account));
                view.entries = valid.cloned().unwrap_or_default();
                view.lookup_failed = valid.is_none();
            }
            LiveEvent::GroupCreated {
                request_id,
                privacy_revision,
                outcome,
                ..
            } if *privacy_revision == view.scope.privacy_revision
                && view.status == Status::Submitting(*request_id) =>
            {
                view.status = match outcome {
                    GroupCreateOutcome::Unavailable => Status::Unavailable,
                    GroupCreateOutcome::Unknown => Status::Unknown,
                    GroupCreateOutcome::Created {
                        confirmed_members,
                        requested_members,
                        ..
                    } => Status::Created {
                        confirmed: *confirmed_members,
                        requested: *requested_members,
                    },
                };
                if view.status.created() && !view.open {
                    self.clear();
                }
            }
            _ => {}
        }
    }
    fn show(&mut self, ctx: &egui::Context, available: bool, worker: Option<&LiveWorker>) {
        let Some(view) = self.view.as_mut().filter(|view| view.open) else {
            return;
        };
        let mut search = false;
        let mut submit = false;
        let mut close = false;
        let editable = view.status.can_edit();
        let response = dialog::show(ctx, "create_group_dialog", CREATE, 440.0, false, |ui| {
            dialog::body(ui, |ui| {
                if let Some(note) = view.status.note() {
                    ui.add(egui::Label::new(note).wrap());
                }
                if view.status.created() {
                    return;
                }
                ui.add_enabled_ui(editable, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Tên nhóm · {}/{MAX_GROUP_NAME_UTF16}",
                            view.name.trim().encode_utf16().count()
                        ))
                        .strong(),
                    );
                    let name = ui.add(
                        egui::TextEdit::singleline(&mut view.name)
                            .id(view.id.with("name"))
                            .hint_text("Nhập tên nhóm")
                            .char_limit(MAX_GROUP_NAME_UTF16)
                            .desired_width(ui.available_width())
                            .min_size(vec2(0.0, 44.0)),
                    );
                    if std::mem::take(&mut view.focus) {
                        name.request_focus();
                    }
                    if let Ok(draft) = view.draft().validated(&view.scope.account) {
                        if draft.name != view.name {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("Tên nhóm sẽ dùng: {}", draft.name))
                                        .size(visuals::TEXT_SMALL),
                                )
                                .wrap(),
                            );
                        }
                    }
                    ui.label(format!(
                        "Chọn {MIN_GROUP_MEMBERS}–{MAX_GROUP_MEMBERS} bạn bè · đã chọn {}",
                        view.selected.len()
                    ));
                    if !view.selected.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            let mut remove = None;
                            for (index, entry) in view.selected.iter().enumerate() {
                                if ui
                                    .add(egui::Button::new(format!("{} ×", entry.name)).truncate())
                                    .on_hover_text(format!("Bỏ chọn {}", entry.name))
                                    .clicked()
                                {
                                    remove = Some(index);
                                }
                            }
                            if let Some(index) = remove {
                                view.selected.remove(index);
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        let width = (ui.available_width() - 80.0).max(80.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut view.search)
                                .id(view.id.with("search"))
                                .hint_text("Tìm bạn bè theo tên")
                                .char_limit(100)
                                .desired_width(width)
                                .min_size(vec2(0.0, 44.0)),
                        );
                        search = ui
                            .add_enabled(
                                available,
                                egui::Button::new("Tìm").min_size(vec2(64.0, 44.0)),
                            )
                            .clicked();
                    });
                    if view.lookup.is_some() {
                        ui.label("Đang tìm bạn bè…");
                    } else if view.lookup_failed {
                        ui.label("Chưa lấy được danh sách bạn bè. Bấm Tìm để thử lại.");
                    } else if view.entries.is_empty() {
                        ui.label("Không có bạn bè phù hợp trong danh sách đã đồng bộ.");
                    }
                    for entry in &view.entries {
                        let index = view
                            .selected
                            .iter()
                            .position(|selected| selected.contact == entry.contact);
                        let mut selected = index.is_some();
                        let enabled = selected || view.selected.len() < MAX_GROUP_MEMBERS;
                        if friend_row(
                            ui,
                            view.id.with(("friend", &entry.contact)),
                            &mut selected,
                            &entry.name,
                            enabled,
                        )
                        .changed()
                        {
                            if let Some(index) = index {
                                view.selected.remove(index);
                            } else {
                                view.selected.push(entry.clone());
                            }
                        }
                    }
                });
            });
            dialog::footer(ui, |ui| {
                if editable {
                    submit = visuals::primary_button(
                        ui,
                        available && view.draft().validated(&view.scope.account).is_ok(),
                        CREATE,
                        vec2(112.0, 44.0),
                    )
                    .clicked();
                }
                close = ui
                    .button(if view.status.created() {
                        "Xong"
                    } else {
                        "Đóng"
                    })
                    .clicked();
            });
        });
        if response.closed || close {
            ctx.memory_mut(|memory| memory.close_popup());
            if view.status.created() {
                self.clear();
            } else {
                view.open = false;
            }
            return;
        }
        if search {
            self.lookup(worker);
        }
        if submit {
            let Some(view) = self.view.as_mut() else {
                return;
            };
            let Ok(draft) = view.draft().validated(&view.scope.account) else {
                return;
            };
            self.serial = self.serial.wrapping_add(1).max(1);
            let request_id = self.serial;
            view.lookup = None;
            view.status = if worker.is_some_and(|worker| {
                worker
                    .submit(LiveCommand::CreateGroup {
                        request_id,
                        privacy_revision: view.scope.privacy_revision,
                        draft,
                    })
                    .is_ok()
            }) {
                Status::Submitting(request_id)
            } else {
                Status::Unavailable
            };
        }
    }
    #[cfg(test)]
    pub(super) fn fixture(&mut self, ctx: &egui::Context, scope: Scope, mode: &str) {
        self.fixture = true;
        self.open(ctx, scope);
        let view = self.view.as_mut().unwrap();
        view.focus = false;
        view.name = "Nhóm lập kế hoạch".into();
        view.entries = [
            ("22", "Nguyễn Minh"),
            ("33", "Trần Bảo Ngọc"),
            ("44", "Lê Hoài An"),
            ("55", "Phạm Thu Trang"),
            ("66", "Vũ Quốc Việt"),
        ]
        .into_iter()
        .map(|(id, name)| GroupInviteTarget {
            contact: id.into(),
            name: name.into(),
        })
        .collect();
        view.selected = view.entries[..2].to_vec();
        view.status = match mode {
            "unknown" => Status::Unknown,
            "partial" => Status::Created {
                confirmed: Some(1),
                requested: 2,
            },
            _ => Status::Editing,
        };
    }
}

fn friend_row(
    ui: &mut egui::Ui,
    id: egui::Id,
    selected: &mut bool,
    name: &str,
    enabled: bool,
) -> egui::Response {
    ui.push_id(id, |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            ui.spacing_mut().interact_size.y = 44.0;
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 44.0),
                // Checkbox paints its natural-width content inside a justified hitbox.
                // left_to_right defaults to centered main alignment, so override both.
                egui::Layout::left_to_right(egui::Align::Center)
                    .with_main_justify(true)
                    .with_main_align(egui::Align::Min),
                |ui| ui.add(egui::Checkbox::new(selected, name)),
            )
            .inner
        })
        .inner
    })
    .inner
    .on_hover_text(name)
}

fn valid_targets(entries: &[GroupInviteTarget], account: &str) -> bool {
    let mut seen = std::collections::HashSet::with_capacity(entries.len().min(MAX_RESULTS));
    entries.len() <= MAX_RESULTS
        && entries.iter().all(|entry| {
            entry.contact != account
                && seen.insert(entry.contact.as_str())
                && entry.name.len() <= 1024
                && !entry.name.chars().any(char::is_control)
                && crate::protocol::messaging::Target::new(
                    crate::app::live::ThreadKind::Direct,
                    &entry.contact,
                )
                .is_ok()
        })
}

pub(super) fn open(state: &mut super::live::LiveState, ctx: &egui::Context) {
    let Some(scope) = scope(state) else { return };
    state.group_create.open(ctx, scope);
    if state
        .group_create
        .view
        .as_ref()
        .is_some_and(|view| view.status.can_edit())
    {
        state.group_create.lookup(state.worker.as_ref());
    }
}

impl NativeApp {
    pub(super) fn sync_group_create(&mut self) {
        if let Some(state) = &mut self.live {
            let current = scope(state);
            state.group_create.sync(current.as_ref());
        }
    }
    pub(super) fn show_group_create(&mut self, ctx: &egui::Context) {
        self.sync_group_create();
        let Some(state) = &mut self.live else { return };
        let available = state.worker.is_some()
            && state.connection == LiveConnection::Online
            && state.privacy.ready();
        // Visual fixtures have no messaging worker or endpoints. Enable presentation only.
        #[cfg(test)]
        let available = available || state.group_create.fixture;
        state
            .group_create
            .show(ctx, available, state.worker.as_ref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_scope() -> Scope {
        Scope {
            account: "11".into(),
            auth: 3,
            privacy_revision: 7,
        }
    }
    fn targets() -> Vec<GroupInviteTarget> {
        [("22", "Nguyễn Minh"), ("33", "Trần Bảo Ngọc")]
            .into_iter()
            .map(|(contact, name)| GroupInviteTarget {
                contact: contact.into(),
                name: name.into(),
            })
            .collect()
    }
    fn render(
        ctx: &egui::Context,
        form: &mut GroupCreate,
        worker: &LiveWorker,
        width: f32,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(width, if width < 940.0 { 480.0 } else { 780.0 }),
                )),
                events,
                ..Default::default()
            },
            |ctx| form.show(ctx, true, Some(worker)),
        )
    }
    fn click(
        frame: &mut impl FnMut(Vec<egui::Event>) -> egui::FullOutput,
        out: &egui::FullOutput,
        label: &str,
    ) -> egui::FullOutput {
        let point = out
            .shapes
            .iter()
            .rev()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing control {label}"));
        for pressed in [true, false] {
            let out = frame(vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            if !pressed {
                let _ = out;
                return frame(Vec::new());
            }
        }
        unreachable!()
    }
    fn created(scope: &Scope, request_id: u64, confirmed: Option<usize>) -> LiveEvent {
        LiveEvent::GroupCreated {
            account_id: scope.account.clone(),
            request_id,
            privacy_revision: scope.privacy_revision,
            outcome: GroupCreateOutcome::Created {
                group_id: "91".into(),
                confirmed_members: confirmed,
                requested_members: 2,
            },
        }
    }

    #[test]
    fn explicit_create_preserves_selection_and_unknown_is_terminal_across_reopen() {
        let ctx = egui::Context::default();
        visuals::install(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.0);
        let scope = test_scope();
        let mut form = GroupCreate::default();
        form.open(&ctx, scope.clone());
        form.view.as_mut().unwrap().name = "Nhóm của chúng mình".into();
        form.view.as_mut().unwrap().entries = targets();
        let (worker, mut commands, _events) = LiveWorker::presentation_fixture("11");
        {
            let mut frame = |events| render(&ctx, &mut form, &worker, 1200.0, events);
            frame(Vec::new());
            let out = frame(Vec::new());
            let out = click(&mut frame, &out, "Nguyễn Minh");
            let out = click(&mut frame, &out, "Trần Bảo Ngọc");
            assert!(
                commands.try_recv().is_err(),
                "selecting never creates a group"
            );
            frame(vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: Some(egui::Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            assert!(
                commands.try_recv().is_err(),
                "Enter never creates a group from an editor"
            );
            click(&mut frame, &out, CREATE);
        }
        let LiveCommand::CreateGroup {
            request_id,
            privacy_revision,
            draft,
        } = commands.try_recv().unwrap()
        else {
            panic!("explicit group command expected")
        };
        assert_eq!(privacy_revision, scope.privacy_revision);
        assert_eq!(draft.members, ["22", "33"]);
        let before = form.view.as_ref().unwrap().name.clone();
        form.observe(Some(&scope), &created(&scope, request_id + 1, Some(2)));
        assert!(matches!(
            form.view.as_ref().unwrap().status,
            Status::Submitting(_)
        ));
        form.observe(
            Some(&scope),
            &LiveEvent::GroupCreated {
                account_id: "11".into(),
                request_id,
                privacy_revision: 7,
                outcome: GroupCreateOutcome::Unknown,
            },
        );
        assert_eq!(form.view.as_ref().unwrap().name, before);
        assert!(!form.view.as_ref().unwrap().status.can_edit());
        form.view.as_mut().unwrap().open = false;
        form.open(&ctx, scope.clone());
        assert!(form.is_open());
        assert!(matches!(
            form.view.as_ref().unwrap().status,
            Status::Unknown
        ));
        render(&ctx, &mut form, &worker, 640.0, Vec::new());
        assert!(
            commands.try_recv().is_err(),
            "reopen never resubmits unknown creation"
        );
    }

    #[test]
    fn lookup_is_bounded_and_bound_to_scope_query_and_latest_request() {
        let ctx = egui::Context::default();
        let scope = test_scope();
        let mut form = GroupCreate::default();
        form.open(&ctx, scope.clone());
        let (worker, mut commands, _events) = LiveWorker::presentation_fixture("11");
        form.lookup(Some(&worker));
        let LiveCommand::GroupCreateTargets { request_id, .. } = commands.try_recv().unwrap()
        else {
            panic!("friend lookup expected")
        };
        let event = |account: &str, query: &str, id, entries| LiveEvent::GroupCreateTargets {
            account_id: account.into(),
            request_id: id,
            privacy_revision: 7,
            query: query.into(),
            targets: entries,
        };
        for reply in [
            event("12", "", request_id, Some(targets())),
            event("11", "stale", request_id, Some(targets())),
            event("11", "", request_id + 1, Some(targets())),
        ] {
            form.observe(Some(&scope), &reply);
            assert!(form.view.as_ref().unwrap().entries.is_empty());
        }
        form.observe(Some(&scope), &event("11", "", request_id, Some(targets())));
        assert_eq!(form.view.as_ref().unwrap().entries.len(), 2);
        assert!(!valid_targets(
            &[targets()[0].clone(), targets()[0].clone()],
            "11"
        ));
        assert!(!valid_targets(
            &vec![targets()[0].clone(); MAX_RESULTS + 1],
            "11"
        ));
        assert!(!valid_targets(
            &[GroupInviteTarget {
                contact: "11".into(),
                name: "Self".into()
            }],
            "11"
        ));
        let mut next = scope.clone();
        next.auth += 1;
        form.observe(Some(&next), &event("11", "", request_id, Some(targets())));
        assert!(form.view.is_none(), "new login cannot revive an old editor");
    }

    #[test]
    fn partial_and_unconfirmed_success_cannot_create_again_or_settle_a_new_editor() {
        for confirmed in [None, Some(1), Some(2)] {
            let ctx = egui::Context::default();
            visuals::install(&ctx);
            let scope = test_scope();
            let mut form = GroupCreate::default();
            form.open(&ctx, scope.clone());
            form.view.as_mut().unwrap().status = Status::Submitting(9);
            form.observe(Some(&scope), &created(&scope, 9, confirmed));
            assert!(form.view.as_ref().unwrap().status.created());
            assert!(!form.view.as_ref().unwrap().status.can_edit());
            let (worker, mut commands, _events) = LiveWorker::presentation_fixture("11");
            render(&ctx, &mut form, &worker, 640.0, Vec::new());
            assert!(commands.try_recv().is_err());
            form.clear();
            form.open(&ctx, scope.clone());
            form.view.as_mut().unwrap().name = "Bản nháp nhóm mới".into();
            form.observe(Some(&scope), &created(&scope, 9, confirmed));
            assert_eq!(form.view.as_ref().unwrap().name, "Bản nháp nhóm mới");
            assert!(form.view.as_ref().unwrap().status.can_edit());
        }
    }

    #[test]
    fn canonical_name_is_visible_before_create_and_long_candidate_names_stay_bounded() {
        for width in [640.0, 1200.0] {
            let ctx = egui::Context::default();
            visuals::install(&ctx);
            let mut form = GroupCreate::default();
            form.open(&ctx, test_scope());
            let view = form.view.as_mut().unwrap();
            view.name = " ~Nhóm! của mình@ ".into();
            view.selected = targets();
            let long =
                "Nguyễn Thị Thu Hương cùng những người bạn trong nhóm kế hoạch tháng Mười Một "
                    .repeat(3);
            view.entries = vec![GroupInviteTarget {
                contact: "44".into(),
                name: long.clone(),
            }];
            let (worker, _commands, _events) = LiveWorker::presentation_fixture("11");
            render(&ctx, &mut form, &worker, width, Vec::new());
            let out = render(&ctx, &mut form, &worker, width, Vec::new());
            let mut preview = false;
            for shape in out.shapes {
                if let egui::Shape::Text(text) = shape.shape {
                    if text.galley.job.text == "Tên nhóm sẽ dùng: Nhóm của mình" {
                        preview = true;
                    }
                    if text.galley.job.text == long {
                        assert_eq!(text.galley.rows.len(), 1);
                        assert!(text.galley.size().x <= 410.0);
                    }
                }
            }
            assert!(
                preview,
                "actual normalized name must be visible before submission"
            );
        }
    }

    #[test]
    fn friend_rows_are_left_aligned_truncated_and_clickable_across_the_whole_row() {
        for width in [260.0, 408.0] {
            let ctx = egui::Context::default();
            visuals::install(&ctx);
            let name = "Nguyễn Thị Thu Hương cùng những người bạn trong nhóm kế hoạch".repeat(3);
            let mut selected = false;
            let mut rect = egui::Rect::NOTHING;
            let mut render = |events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width + 32.0, 120.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.set_width(width);
                            rect = friend_row(
                                ui,
                                egui::Id::new("friend22"),
                                &mut selected,
                                &name,
                                true,
                            )
                            .rect;
                        });
                    },
                )
            };
            render(Vec::new());
            let out = render(Vec::new());
            drop(render);
            assert!(rect.height() >= 44.0);
            assert!(rect.width() >= width - 1.0);
            let text = out
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == name => Some(text),
                    _ => None,
                })
                .unwrap();
            assert!(
                text.pos.x - rect.left() < 32.0,
                "checkbox label starts at the left inset"
            );
            assert_eq!(text.galley.rows.len(), 1);
            assert!(text.pos.x + text.galley.size().x <= rect.right() + 1.0);
            let point = egui::pos2(rect.right() - 3.0, rect.center().y);
            for pressed in [true, false] {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width + 32.0, 120.0),
                        )),
                        events: vec![
                            egui::Event::PointerMoved(point),
                            egui::Event::PointerButton {
                                pos: point,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.set_width(width);
                            friend_row(ui, egui::Id::new("friend22"), &mut selected, &name, true);
                        });
                    },
                );
            }
            assert!(selected, "right-side row padding also toggles the checkbox");
        }
    }

    #[test]
    fn a_replaced_friend_row_does_not_inherit_an_in_progress_pointer_click() {
        let ctx = egui::Context::default();
        visuals::install(&ctx);
        let mut selected = false;
        let mut point = egui::Pos2::ZERO;
        for pass in 0..4 {
            let (contact, pressed) = match pass {
                0 | 1 => ("22", None),
                2 => ("22", Some(true)),
                _ => ("33", Some(false)),
            };
            let events = pressed.map_or_else(Vec::new, |pressed| {
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            });
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(480.0, 120.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let response = friend_row(
                            ui,
                            egui::Id::new(("friend", contact)),
                            &mut selected,
                            contact,
                            true,
                        );
                        point = response.rect.center();
                    });
                },
            );
        }
        assert!(
            !selected,
            "a search replacement must not receive another contact's click"
        );
    }

    #[test]
    fn short_friend_labels_start_at_the_body_left_edge_in_the_actual_modal() {
        for width in [640.0, 1200.0] {
            let ctx = egui::Context::default();
            visuals::install(&ctx);
            let mut form = GroupCreate::default();
            form.fixture(&ctx, test_scope(), "form");
            let (worker, _commands, _events) = LiveWorker::presentation_fixture("11");
            render(&ctx, &mut form, &worker, width, Vec::new());
            render(&ctx, &mut form, &worker, width, Vec::new());
            let out = render(&ctx, &mut form, &worker, width, Vec::new());
            let text = |label: &str| {
                out.shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing modal text {label}"))
            };
            let body = text("Chọn 2–10 bạn bè · đã chọn 2");
            let friend = text("Nguyễn Minh");
            assert!(
                friend.galley.size().x < 120.0,
                "exercise a short label, not a width-filling string"
            );
            assert!(friend.pos.x >= body.pos.x);
            assert!(
                friend.pos.x - body.pos.x < 32.0,
                "short checkbox label must not center within the modal body"
            );
        }
    }
}

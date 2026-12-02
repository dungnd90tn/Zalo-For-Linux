//! UI-side coordination of independent authentication and messaging workers.
//! Only owned, validated events cross this boundary; session secrets are never formatted here.
use super::{
    login::{Action, LoginView, Phase},
    NativeApp,
};
use crate::{
    app::{DraftBook, Model, EVENTS_PER_FRAME},
    profile::Profile,
    protocol::auth::{LoginController, LoginEvent, LoginStage},
};
use eframe::egui;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(feature = "messaging")]
use crate::app::live::{
    LiveCommand, LiveConnection, LiveEvent, LivePrivacyStatus, LiveWorker, ThreadKind,
};

pub(super) struct Account {
    pub id: String,
    pub name: String,
}

pub(super) struct LiveState {
    controller: LoginController,
    pub login: LoginView,
    pub account: Option<Account>,
    #[cfg(feature = "messaging")]
    pub sender_names: super::senders::Names,
    #[cfg(feature = "messaging")]
    pub(super) hydration: super::hydration::Hydration,
    #[cfg(feature = "messaging")]
    latest_refresh: Option<(u64, String)>,
    #[cfg(feature = "messaging")]
    pub privacy: super::privacy::Privacy,
    #[cfg(feature = "messaging")]
    pub worker: Option<LiveWorker>,
    #[cfg(feature = "messaging")]
    session: Option<Arc<crate::protocol::session::VerifiedSession>>,
    #[cfg(feature = "messaging")]
    pub(super) context: egui::Context,
    #[cfg(feature = "messaging")]
    pub(super) reason: Option<String>,
    #[cfg(feature = "messaging")]
    pub connection: LiveConnection,
    #[cfg(feature = "messaging")]
    pub delivery: super::delivery::DeliveryBook,
    #[cfg(feature = "messaging")]
    pub attention: super::attention::Attention,
    #[cfg(feature = "messaging")]
    pub forwarding: super::forward::Forwarding,
    #[cfg(feature = "messaging")]
    pub recall: super::recall::Recall,
    #[cfg(feature = "messaging")]
    pub delete_for_me: super::delete_for_me::DeleteForMe,
    #[cfg(feature = "messaging")]
    pub groups: super::group_members::Groups,
    #[cfg(feature = "messaging")]
    pub group_pins: super::group_pins::Pins,
    #[cfg(feature = "messaging")]
    pub polls: super::polls::Polls,
    #[cfg(feature = "messaging")]
    pub poll_create: super::poll_create::CreatePoll,
    #[cfg(feature = "messaging")]
    pub group_create: super::group_create::GroupCreate,
    #[cfg(feature = "messaging")]
    pub remote_history: super::remote_history::RemoteHistory,
    #[cfg(feature = "messaging")]
    pub mention_picker: super::mentions::Picker,
    #[cfg(feature = "messaging")]
    pub uploads: super::file_uploads::Uploads,
    #[cfg(feature = "messaging")]
    pub file_batches: super::file_batches::FileBatches,
    #[cfg(feature = "messaging")]
    pub photo_preview: super::photos::Preview,
    #[cfg(feature = "messaging")]
    pub voice: super::voice::Composer,
    #[cfg(feature = "messaging")]
    pub directory: super::directory::DirectoryView,
    #[cfg(feature = "messaging")]
    pub stickers: super::stickers::StickerCache,
    #[cfg(feature = "messaging")]
    pub sticker_send: super::sticker_picker::StickerSend,
    #[cfg(feature = "messaging")]
    pub reactions: super::reactions::Reactions,
    #[cfg(feature = "messaging")]
    pub reaction_icons: super::reactions::Icons,
    #[cfg(all(test, feature = "messaging"))]
    pub sticker_fixture: bool,
    #[cfg(all(test, feature = "messaging"))]
    pub sticker_fixture_open: bool,
    #[cfg(feature = "messaging")]
    pub media: super::media::MediaCache,
    #[cfg(feature = "messaging")]
    pub avatars: super::avatars::Avatars,
    #[cfg(feature = "messaging")]
    pub review_dialog: bool,
    #[cfg(feature = "messaging")]
    pub open_dialog: bool,
    #[cfg(feature = "messaging")]
    target: String,
    #[cfg(feature = "messaging")]
    group: bool,
    pub logout_dialog: bool,
}

impl LiveState {
    #[cfg(all(test, feature = "messaging"))]
    pub fn new(
        profile: Arc<Profile>,
        trust: Option<PathBuf>,
        ctx: &egui::Context,
    ) -> anyhow::Result<Self> {
        let repaint = ctx.clone();
        let controller =
            LoginController::new(profile, trust, Arc::new(move || repaint.request_repaint()))?;
        Ok(Self::with_controller(controller, ctx))
    }

    fn with_controller(controller: LoginController, _ctx: &egui::Context) -> Self {
        Self {
            controller,
            login: LoginView::default(),
            account: None,
            #[cfg(feature = "messaging")]
            sender_names: Default::default(),
            #[cfg(feature = "messaging")]
            hydration: Default::default(),
            #[cfg(feature = "messaging")]
            latest_refresh: None,
            #[cfg(feature = "messaging")]
            privacy: Default::default(),
            #[cfg(feature = "messaging")]
            worker: None,
            #[cfg(feature = "messaging")]
            session: None,
            #[cfg(feature = "messaging")]
            context: _ctx.clone(),
            #[cfg(feature = "messaging")]
            reason: None,
            #[cfg(feature = "messaging")]
            connection: LiveConnection::Offline,
            #[cfg(feature = "messaging")]
            delivery: Default::default(),
            #[cfg(feature = "messaging")]
            attention: Default::default(),
            #[cfg(feature = "messaging")]
            forwarding: Default::default(),
            #[cfg(feature = "messaging")]
            recall: Default::default(),
            #[cfg(feature = "messaging")]
            delete_for_me: Default::default(),
            #[cfg(feature = "messaging")]
            groups: Default::default(),
            #[cfg(feature = "messaging")]
            group_pins: Default::default(),
            #[cfg(feature = "messaging")]
            polls: Default::default(),
            #[cfg(feature = "messaging")]
            poll_create: Default::default(),
            #[cfg(feature = "messaging")]
            group_create: Default::default(),
            #[cfg(feature = "messaging")]
            remote_history: Default::default(),
            #[cfg(feature = "messaging")]
            mention_picker: Default::default(),
            #[cfg(feature = "messaging")]
            uploads: Default::default(),
            #[cfg(feature = "messaging")]
            file_batches: Default::default(),
            #[cfg(feature = "messaging")]
            photo_preview: Default::default(),
            #[cfg(feature = "messaging")]
            voice: Default::default(),
            #[cfg(feature = "messaging")]
            directory: Default::default(),
            #[cfg(feature = "messaging")]
            stickers: Default::default(),
            #[cfg(feature = "messaging")]
            sticker_send: Default::default(),
            #[cfg(feature = "messaging")]
            reactions: Default::default(),
            #[cfg(feature = "messaging")]
            reaction_icons: super::reactions::Icons::new(_ctx),
            #[cfg(all(test, feature = "messaging"))]
            sticker_fixture: false,
            #[cfg(all(test, feature = "messaging"))]
            sticker_fixture_open: false,
            #[cfg(feature = "messaging")]
            media: Default::default(),
            #[cfg(feature = "messaging")]
            avatars: Default::default(),
            #[cfg(feature = "messaging")]
            review_dialog: false,
            #[cfg(feature = "messaging")]
            open_dialog: false,
            #[cfg(feature = "messaging")]
            target: String::new(),
            #[cfg(feature = "messaging")]
            group: false,
            logout_dialog: false,
        }
    }

    fn action(&mut self, action: Action) {
        match action {
            Action::Begin | Action::Resume => {
                let result = if action == Action::Resume {
                    self.controller.startup()
                } else {
                    self.controller.begin()
                };
                match result {
                    Ok(generation) => self.login.start(generation, action == Action::Resume),
                    Err(_) => self.login.failed(
                        self.login.generation(),
                        "Chưa thể bắt đầu đăng nhập. Vui lòng thử lại.",
                    ),
                }
            }
            Action::Cancel => {
                let generation = self.controller.cancel();
                self.login.signed_out(generation);
            }
        }
    }

    #[cfg(feature = "messaging")]
    pub(super) fn group_pins_available(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.config().group_board_v2)
    }

    #[cfg(feature = "messaging")]
    pub(super) fn group_recall_available(&self) -> bool {
        self.session.as_ref().is_some_and(|session| {
            let config = session.config();
            config.recall_max_age_ms.is_some()
                && config
                    .services
                    .get("group")
                    .is_some_and(|routes| !routes.is_empty())
        })
    }

    #[cfg(feature = "messaging")]
    pub(super) fn ensure_worker(&mut self, profile: Arc<Profile>) -> bool {
        if self.worker.is_some() {
            return true;
        }
        let Some(session) = self.session.as_ref() else {
            return false;
        };
        let repaint = self.context.clone();
        self.privacy.reset_worker();
        self.attention = Default::default();
        self.sender_names = Default::default();
        self.hydration = Default::default();
        self.media = Default::default();
        self.avatars = Default::default();
        self.stickers = Default::default();
        self.reactions.worker_closed();
        self.group_pins.set_scope(None);
        self.polls = Default::default();
        self.poll_create.interrupted();
        self.group_create.interrupted();
        self.remote_history.worker_closed();
        self.directory.privacy_reset(&self.context, false);
        match LiveWorker::start(
            profile,
            session.clone(),
            Arc::new(move || repaint.request_repaint()),
        ) {
            Ok(worker) => {
                self.worker = Some(worker);
                self.connection = LiveConnection::Connecting;
                self.reason = None;
                true
            }
            Err(_) => {
                self.connection = LiveConnection::Offline;
                self.reason = Some(
                    "Chưa khởi tạo được gửi nhận. Hãy thử kết nối lại; bản nháp được giữ nguyên."
                        .into(),
                );
                false
            }
        }
    }

    #[cfg(feature = "messaging")]
    fn observe_status(&mut self, event: &LiveEvent) {
        match event {
            LiveEvent::Connection { state, .. } => {
                self.connection = *state;
                if *state == LiveConnection::Online {
                    self.reason = None;
                }
            }
            LiveEvent::Diagnostic { diagnostic, .. } => self.reason = Some(diagnostic.to_string()),
            LiveEvent::Fault { error, .. } => {
                if self.connection != LiveConnection::Expired {
                    self.connection = LiveConnection::Offline;
                }
                // A terminal generic fault must not hide the preceding typed diagnostic.
                self.reason.get_or_insert_with(|| error.clone());
                self.delivery.interrupted();
                self.uploads.worker_closed();
                self.file_batches.worker_closed();
                self.uploads.batch_blocked = self.file_batches.blocked();
                self.sticker_send.worker_closed();
                self.reactions.worker_closed();
                self.forwarding.worker_closed();
                self.uploads.media_forward_blocked = false;
                self.recall.worker_closed();
                self.delete_for_me.interrupted();
                self.groups.worker_closed();
                self.poll_create.interrupted();
                self.group_create.interrupted();
                self.remote_history.worker_closed();
                self.mention_picker.set_scope(None);
                self.photo_preview.clear();
            }
            _ => {}
        }
    }

    #[cfg(feature = "messaging")]
    fn worker_closed(&mut self, model: &mut Model, drafts: &mut DraftBook, latest_page: bool) {
        let reason = self
            .reason
            .get_or_insert_with(|| {
                "Tiến trình gửi nhận đã dừng. Chọn Kết nối lại; bản nháp được giữ nguyên.".into()
            })
            .clone();
        if let Some(account) = &self.account {
            let event = LiveEvent::Fault {
                account_id: account.id.clone(),
                error: reason,
            };
            drafts.apply_live(&event, &account.id);
            model.apply_live(event, &account.id, latest_page);
        }
        self.delivery.interrupted();
        self.uploads.worker_closed();
        self.file_batches.worker_closed();
        self.uploads.batch_blocked = self.file_batches.blocked();
        self.sticker_send.worker_closed();
        self.reactions.worker_closed();
        self.forwarding.worker_closed();
        self.uploads.media_forward_blocked = false;
        self.recall.worker_closed();
        self.delete_for_me.worker_closed();
        self.groups.worker_closed();
        self.polls = Default::default();
        self.poll_create.interrupted();
        self.group_create.interrupted();
        self.remote_history.worker_closed();
        self.mention_picker.set_scope(None);
        self.photo_preview.clear();
        self.directory.worker_closed();
        self.sender_names.worker_closed();
        self.hydration.worker_closed();
        if self.connection != LiveConnection::Expired {
            self.connection = LiveConnection::Offline;
        }
        self.worker = None;
        self.attention = Default::default();
        self.privacy.reset_worker();
        self.privacy.status = crate::app::live::LivePrivacyStatus::Failed;
    }

    pub fn connection_label(&self) -> &'static str {
        #[cfg(feature = "messaging")]
        return match self.connection {
            LiveConnection::Connecting => "Đang kết nối…",
            LiveConnection::Online => "Đã kết nối Zalo",
            LiveConnection::Reconnecting => "Đang kết nối lại…",
            LiveConnection::Offline => "Ngoại tuyến",
            LiveConnection::Expired => "Phiên đã hết hạn",
        };
        #[cfg(not(feature = "messaging"))]
        "Đã đăng nhập · gửi nhận chưa được biên dịch"
    }

    pub fn can_send(&self, thread: Option<&str>) -> bool {
        #[cfg(feature = "messaging")]
        return self.account.is_some()
            && self.worker.is_some()
            && self.connection == LiveConnection::Online
            && thread.is_some_and(|thread| {
                self.privacy.visible(thread) && self.delivery.can_send(thread)
            });
        #[cfg(not(feature = "messaging"))]
        {
            let _ = thread;
            false
        }
    }
}

impl NativeApp {
    #[cfg(feature = "messaging")]
    pub(super) fn live_recovery(&mut self, ui: &mut egui::Ui) {
        let Some(state) = &mut self.live else {
            return;
        };
        if state.account.is_none() || state.connection == LiveConnection::Online {
            return;
        }
        let action = recovery_controls(
            ui,
            state.connection,
            state.worker.is_some(),
            state.reason.as_deref(),
        );
        match action {
            Some(RecoveryAction::Retry) => {
                if let Some(worker) = &state.worker {
                    match worker.submit(LiveCommand::Reconnect) {
                        Ok(()) => {
                            state.connection = LiveConnection::Reconnecting;
                            state.reason = None;
                        }
                        Err(error) => self.model.status = error.to_string(),
                    }
                } else {
                    state.ensure_worker(self._profile.clone());
                }
            }
            Some(RecoveryAction::Open) => {
                state.ensure_worker(self._profile.clone());
                state.open_dialog = true;
            }
            None => {}
        }
        if action.is_some() {
            self.account_popup = None;
        }
    }

    pub(super) fn live_information(&mut self, ui: &mut egui::Ui) -> bool {
        let account_label = self.account_label().to_owned();
        let Some(state) = self.live.as_mut() else {
            return false;
        };
        let Some(_) = &state.account else {
            return false;
        };
        ui.add(
            egui::Label::new(
                egui::RichText::new(&account_label)
                    .family(egui::FontFamily::Name("Zalo Semibold".into())),
            )
            .wrap(),
        );
        ui.label(state.connection_label());
        ui.add_space(10.0);
        ui.label("Tin nhắn chỉ hiện xác nhận khi Zalo đã nhận và lưu được trên thiết bị. Xác nhận này chưa có nghĩa người nhận đã xem.");
        ui.add_space(8.0);
        ui.label(
            "Chưa hỗ trợ gọi điện, gửi ảnh/tệp hoặc nhập lịch sử. Có thể xem ảnh và nội dung được chia sẻ đã nhận.",
        );
        true
    }

    pub fn new_live(
        cc: &eframe::CreationContext<'_>,
        profile: Profile,
        trust: Option<PathBuf>,
    ) -> anyhow::Result<Self> {
        Self::new_live_with_factory(cc, profile, trust, LoginController::new)
    }

    fn new_live_with_factory(
        cc: &eframe::CreationContext<'_>,
        profile: Profile,
        trust: Option<PathBuf>,
        factory: impl FnOnce(
            Arc<Profile>,
            Option<PathBuf>,
            Arc<dyn Fn() + Send + Sync>,
        ) -> anyhow::Result<LoginController>,
    ) -> anyhow::Result<Self> {
        let mut app = Self::new(cc, profile, false)?;
        let repaint = cc.egui_ctx.clone();
        let controller = factory(
            app._profile.clone(),
            trust,
            Arc::new(move || repaint.request_repaint()),
        )?;
        let mut state = LiveState::with_controller(controller, &cc.egui_ctx);
        let generation = state.controller.startup()?;
        state.login.start(generation, true);
        app.live = Some(state);
        app.model.status.clear();
        Ok(app)
    }

    pub(super) fn live_signed_in(&self) -> bool {
        self.live
            .as_ref()
            .is_some_and(|state| state.account.is_some())
    }

    pub(super) fn show_login(&mut self, ctx: &egui::Context) -> bool {
        let colors = crate::theme::palette(ctx);
        let enabled = !self.modal_blocked && !self.modal_open();
        let Some(state) = self.live.as_mut() else {
            return false;
        };
        if state.account.is_some() {
            return false;
        }
        let mut settings_response = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(colors.surface))
            .show(ctx, |ui| {
                if !enabled {
                    ui.disable();
                }
                super::visuals::background(ui, ui.max_rect(), "--layer-background", colors.surface);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 32.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let response = super::visuals::icon_button(
                            ui,
                            super::visuals::Icon::Settings,
                            "Cài đặt và tài khoản",
                            true,
                        );
                        settings_response = Some(response);
                    },
                );
                if let Some(action) = state.login.show(ui, enabled) {
                    state.action(action);
                }
            });
        if let Some(response) = settings_response {
            self.prepare_account_popup_trigger(
                super::account::PopupKind::Settings,
                response.rect,
                &response,
            );
            if response.clicked() {
                self.toggle_account_popup(super::account::PopupKind::Settings, response.rect);
            }
        }
        true
    }

    pub(super) fn poll_live(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.live.take() else {
            return;
        };
        #[cfg(feature = "messaging")]
        self.quarantine_privacy(&mut state, ctx, false);
        #[cfg(feature = "messaging")]
        if let Some(account) = state.account.as_ref() {
            if state.privacy.ready() {
                state.avatars.scope(&account.id, state.privacy.revision);
            }
            state.sender_names.sync_scope(&account.id, &self.model, ctx);
            state.hydration.sync_scope(&account.id, &self.model, ctx);
            if let Some(thread) = self.model.selected.as_deref() {
                state
                    .media
                    .scope(&account.id, thread, self.model.generation);
            }
        }
        let deadline = Instant::now() + Duration::from_millis(3);
        let mut remaining = EVENTS_PER_FRAME;
        while remaining > 0 && Instant::now() < deadline {
            let Ok(event) = state.controller.events.try_recv() else {
                break;
            };
            remaining -= 1;
            match event {
                LoginEvent::Progress { generation, stage } => state.login.progress(
                    generation,
                    match stage {
                        LoginStage::CreatingQr => Phase::CreatingQr,
                        LoginStage::WaitingForScan => Phase::WaitingForScan,
                        LoginStage::WaitingForPhone => Phase::WaitingForPhone,
                        LoginStage::VerifyingTrust => Phase::VerifyingTrust,
                        LoginStage::Bootstrapping => Phase::Bootstrapping,
                        LoginStage::Restoring => Phase::Restoring,
                    },
                ),
                LoginEvent::Qr { generation, pixels } => {
                    if generation == state.login.generation()
                        && !state.login.pixels(
                            ctx,
                            generation,
                            pixels.width,
                            pixels.height,
                            &pixels.rgba,
                        )
                    {
                        state.login.failed(
                            state.controller.cancel(),
                            "Mã QR không hợp lệ. Hãy tạo mã mới.",
                        );
                    }
                }
                LoginEvent::Ready {
                    generation,
                    session,
                } => {
                    if generation != state.login.generation() || state.account.is_some() {
                        continue;
                    }
                    self.model = Model::default();
                    self.drafts = DraftBook::default();
                    self.search.clear();
                    self.search_folded.clear();
                    self.latest_page = true;
                    self.ime_composing = false;
                    state.account = Some(Account {
                        id: session.account_id().to_owned(),
                        name: session.display_name().to_owned(),
                    });
                    #[cfg(feature = "messaging")]
                    {
                        state.directory = Default::default();
                        state.uploads = Default::default();
                        state.file_batches.clear();
                        state.photo_preview.clear();
                        state.stickers = Default::default();
                        state.sticker_send = Default::default();
                        state.reactions = Default::default();
                        state.media = Default::default();
                        state.avatars = Default::default();
                        state.sender_names = Default::default();
                        state.hydration = Default::default();
                        state.latest_refresh = None;
                        state.session = Some(session);
                        state.ensure_worker(self._profile.clone());
                    }
                }
                LoginEvent::SignedOut { generation } => {
                    if generation != state.login.generation() {
                        continue;
                    }
                    state.login.signed_out(generation);
                    state.account = None;
                    #[cfg(feature = "messaging")]
                    {
                        state.worker = None;
                        state.session = None;
                        state.reason = None;
                        state.connection = LiveConnection::Offline;
                        state.delivery = Default::default();
                        state.attention = Default::default();
                        state.forwarding = Default::default();
                        state.recall = Default::default();
                        state.delete_for_me = Default::default();
                        state.groups = Default::default();
                        state.group_pins = Default::default();
                        state.polls = Default::default();
                        state.poll_create.clear();
                        state.group_create.clear();
                        state.remote_history = Default::default();
                        state.mention_picker = Default::default();
                        state.uploads = Default::default();
                        state.file_batches.clear();
                        state.photo_preview.clear();
                        state.directory = Default::default();
                        state.stickers = Default::default();
                        state.sticker_send = Default::default();
                        state.reactions = Default::default();
                        state.media = Default::default();
                        state.avatars = Default::default();
                        state.sender_names = Default::default();
                        state.hydration = Default::default();
                        state.latest_refresh = None;
                        state.privacy.reset_worker();
                        state.review_dialog = false;
                    }
                    self.model = Model::default();
                    self.drafts = DraftBook::default();
                }
                LoginEvent::Failed { generation, error } => {
                    state.login.failed(generation, error.to_string())
                }
            }
        }
        #[cfg(feature = "messaging")]
        if state.privacy.ready() {
            state.directory.poll_request(state.worker.as_ref(), ctx);
        }
        #[cfg(feature = "messaging")]
        while remaining > 0 && Instant::now() < deadline {
            let event = state
                .worker
                .as_mut()
                .and_then(|worker| worker.events.try_recv().ok());
            let Some(event) = event else {
                break;
            };
            remaining -= 1;
            self.apply_live_event(&mut state, event, ctx);
        }
        #[cfg(feature = "messaging")]
        self.prune_expiring_messages(ctx);
        #[cfg(feature = "messaging")]
        self.refresh_synced_page(&mut state, ctx);
        #[cfg(feature = "messaging")]
        if state.privacy.ready() {
            state.sender_names.poll(state.worker.as_ref(), ctx);
            state.privacy.sync_query(&self.search, ctx);
        }
        #[cfg(feature = "messaging")]
        state.privacy.poll_query(state.worker.as_ref(), ctx);
        #[cfg(feature = "messaging")]
        {
            if let Some(account) = state.account.as_ref().filter(|_| state.privacy.ready()) {
                state.hydration.sync_scope(&account.id, &self.model, ctx);
            }
            if state.privacy.ready() {
                state.hydration.poll(state.worker.as_ref(), ctx);
            }
        }
        #[cfg(feature = "messaging")]
        if state
            .worker
            .as_ref()
            .is_some_and(|worker| worker.events.is_closed() && worker.events.is_empty())
        {
            state.worker_closed(&mut self.model, &mut self.drafts, self.latest_page);
            self.quarantine_privacy(&mut state, ctx, true);
        }
        #[cfg(feature = "messaging")]
        if state.polls.wants_refresh() {
            let scope = self.poll_scope(&state);
            state.polls.refresh_pending(
                scope.as_ref(),
                &self.model.messages,
                state.worker.as_ref(),
            );
        }
        #[cfg(feature = "messaging")]
        if state.privacy.ready() {
            state.stickers.poll(ctx, deadline, &mut remaining);
        }
        #[cfg(feature = "messaging")]
        if state.privacy.ready() {
            state.media.poll(ctx, deadline, &mut remaining);
            state
                .avatars
                .poll(state.worker.as_ref(), ctx, deadline, &mut remaining);
        }
        if !state.controller.events.is_empty() {
            ctx.request_repaint();
        }
        #[cfg(feature = "messaging")]
        if state
            .worker
            .as_ref()
            .is_some_and(|worker| !worker.events.is_empty())
        {
            ctx.request_repaint();
        }
        self.live = Some(state);
    }

    #[cfg(feature = "messaging")]
    pub(super) fn apply_live_event(
        &mut self,
        state: &mut LiveState,
        event: LiveEvent,
        ctx: &egui::Context,
    ) {
        let Some(account_id) = state.account.as_ref().map(|account| account.id.clone()) else {
            return;
        };
        if event.account_id() != account_id || self.apply_remote_history_event(state, &event) {
            return;
        }
        // Durable settlement is independent of whether its conversation is still visible.
        state.file_batches.observe(&event);
        state.uploads.batch_blocked = state.file_batches.blocked();
        state.uploads.observe(&event);
        state.voice.observe(&event);
        let sticker_catalog_thread = match &event {
            LiveEvent::StickersFound { thread, .. }
            | LiveEvent::StickerPacksFound { thread, .. }
            | LiveEvent::StickerPackFound { thread, .. } => Some(thread.as_str()),
            _ => None,
        };
        if sticker_catalog_thread.is_none_or(|thread| {
            self.model.selected.as_deref() == Some(thread)
                && state.privacy.status == LivePrivacyStatus::Ready
                && state.privacy.list_visible(thread)
        }) {
            state.sticker_send.observe(&event);
        }
        state.reactions.observe_outcome(&event);
        state
            .attention
            .scope(Some((account_id.clone(), Some(state.login.generation()))));
        state.attention.observe(&event, &self.model);
        state.forwarding.observe(&event);
        state.uploads.media_forward_blocked = state.forwarding.active_media();
        state.recall.observe(&event);
        state.delete_for_me.observe(&event);
        if let LiveEvent::Recalled {
            thread,
            message_id,
            actor_id: sender,
            ..
        }
        | LiveEvent::DeletedForMe {
            thread,
            message_id,
            sender_id: sender,
            ..
        } = &event
        {
            self.drafts
                .remove_message_reply(&account_id, thread, message_id, sender);
        }
        self.drafts.apply_live(&event, &account_id);
        match &event {
            LiveEvent::Sent {
                thread, request_id, ..
            }
            | LiveEvent::SendSettled {
                thread,
                request_id,
                accepted: true,
                ..
            } => state.delivery.sent(thread, *request_id),
            LiveEvent::SendFailed {
                thread,
                request_id,
                unknown_delivery,
                server_accepted,
                ..
            } if *unknown_delivery || *server_accepted => {
                let changed = state.delivery.failed(thread, *request_id, *server_accepted);
                if !changed {
                    return;
                }
                if state.privacy.visible(thread) && self.model.selected.as_deref() == Some(thread) {
                    state.delivery.edited(thread, &self.drafts.active.text);
                    state.review_dialog = true;
                }
            }
            LiveEvent::SendSettled {
                thread,
                request_id,
                accepted: false,
                ..
            } => {
                state.delivery.failed(thread, *request_id, false);
            }
            _ => {}
        }
        state.observe_status(&event);
        if matches!(
            &event,
            LiveEvent::Connection {
                state: LiveConnection::Expired,
                ..
            }
        ) {
            state.worker = None;
            state.sticker_send.worker_closed();
            state.reactions.worker_closed();
            state.forwarding.worker_closed();
            state.uploads.media_forward_blocked = false;
            state.recall.worker_closed();
            state.delete_for_me.worker_closed();
            state.groups.worker_closed();
            state.remote_history.worker_closed();
            state.mention_picker.set_scope(None);
            state.privacy.reset_worker();
            state.privacy.status = crate::app::live::LivePrivacyStatus::Failed;
            self.quarantine_privacy(state, ctx, true);
        }
        if state.privacy.snapshot(&event) {
            self.quarantine_privacy(state, ctx, true);
            return;
        }
        if matches!(&event, LiveEvent::PrivacyChanged { .. }) {
            return;
        }
        if matches!(&event, LiveEvent::HiddenMatches { .. }) {
            state.privacy.matches(&event);
            return;
        }
        if matches!(&event, LiveEvent::HiddenUnlockResult { .. }) {
            if let Some((thread, generation)) =
                state
                    .privacy
                    .unlock_result(&event, &account_id, state.login.generation())
            {
                if self.drafts.select(&thread).is_ok() {
                    self.model.generation = generation;
                    self.model.selected = Some(thread.clone());
                    self.model.messages.clear();
                    self.model.pending = true;
                    self.model.has_older = false;
                    self.compact_list = false;
                    self.latest_page = true;
                    self.focus_composer = true;
                    state.delivery.edited(&thread, &self.drafts.active.text);
                } else if !state.privacy.cancel(state.worker.as_ref()) {
                    state.worker = None;
                    state.privacy.reset_worker();
                }
            }
            return;
        }
        // Reject private payloads before directory/name/media enrichment can consume them.
        let Some(event) = state.privacy.project(event) else {
            return;
        };
        if matches!(
            &event,
            LiveEvent::GroupCreateTargets { .. } | LiveEvent::GroupCreated { .. }
        ) {
            let scope = super::group_create::scope(state);
            state.group_create.observe(scope.as_ref(), &event);
            return;
        }
        match &event {
            LiveEvent::Received { message, .. }
                if matches!(message.media, Some(crate::domain::MediaDescriptor::Poll(_))) =>
            {
                let scope = self.poll_scope(state);
                state.polls.note_received(scope.as_ref(), message);
            }
            LiveEvent::PollNoticeChanged {
                thread, poll_id, ..
            } => {
                let scope = self.poll_scope(state);
                state.polls.note_notice(scope.as_ref(), thread, *poll_id);
                return;
            }
            LiveEvent::PollCreated { .. } => {
                let scope = self.group_pin_scope(state);
                state.poll_create.observe(scope.as_ref(), &event);
                return;
            }
            _ => {}
        }
        if let LiveEvent::MessagesExpired { expired, .. } = &event {
            for message in expired {
                self.drafts.remove_message_reply(
                    &account_id,
                    &message.thread_id,
                    &message.message_id,
                    &message.sender_id,
                );
                state
                    .group_pins
                    .remove_preview(&message.thread_id, &message.message_id);
                if self.model.selected.as_deref() == Some(&message.thread_id) {
                    self.message_menu = None;
                    self.message_selection = None;
                    state.hydration.invalidate(&account_id, &self.model, ctx);
                }
            }
        }
        if matches!(
            &event,
            LiveEvent::PollDetail { .. }
                | LiveEvent::PollDetailCapability { .. }
                | LiveEvent::PollVoteFinished { .. }
                | LiveEvent::PollCloseFinished { .. }
                | LiveEvent::PollOptionAdded { .. }
        ) {
            let scope = self.poll_scope(state);
            state
                .polls
                .observe(event, scope.as_ref(), &self.model.messages);
            return;
        }
        let reaction_scope = self
            .model
            .selected
            .as_ref()
            .filter(|thread| state.privacy.list_visible(thread))
            .map(|thread| super::message_actions::Scope {
                account: account_id.clone(),
                thread: thread.clone(),
                generation: self.model.generation,
                auth_generation: Some(state.login.generation()),
            });
        state
            .reactions
            .observe_snapshot(&event, reaction_scope.as_ref());
        state.groups.observe(&event);
        if matches!(
            &event,
            LiveEvent::GroupPins { .. } | LiveEvent::GroupPinFinished { .. }
        ) {
            let pin_scope = self.group_pin_scope(state);
            state.group_pins.set_scope(pin_scope);
            state.group_pins.observe(&event);
        }
        state.mention_picker.observe(&event);
        state.privacy.observe_conversation(&event);
        self.quarantine_privacy(state, ctx, false);
        if let LiveEvent::Recalled {
            thread, message_id, ..
        }
        | LiveEvent::DeletedForMe {
            thread, message_id, ..
        } = &event
        {
            state.media.forget_message(&account_id, thread, message_id);
            state.group_pins.remove_preview(thread, message_id);
            if self.model.selected.as_deref() == Some(thread) {
                self.model.overview = Default::default();
                state.hydration.invalidate(&account_id, &self.model, ctx);
            }
        }
        state.sender_names.apply(&event, &account_id, &self.model);
        state.avatars.scope(&account_id, state.privacy.revision);
        state.avatars.apply(&event);
        state
            .hydration
            .apply(&event, &account_id, &mut self.model, ctx);
        if let LiveEvent::DirectoryChanged { conversations, .. } = &event {
            state.avatars.invalidate_metadata();
            state.hydration.invalidate(&account_id, &self.model, ctx);
            if self.latest_page {
                if let Some(updated) = self.model.selected.as_ref().and_then(|thread| {
                    conversations
                        .iter()
                        .find(|conversation| conversation.id == *thread)
                }) {
                    let previous = self.model.conversations.iter().find(|c| c.id == updated.id);
                    let last_loaded = self.model.messages.last().map_or(0, |m| m.sent_at_ms);
                    let activity_changed = previous.is_none_or(|previous| {
                        updated.last_message_at_ms != previous.last_message_at_ms
                            || updated.last_sender != previous.last_sender
                            || updated.last_text != previous.last_text
                    });
                    if updated.last_message_at_ms > last_loaded
                        || (activity_changed
                            && updated.last_message_at_ms > 0
                            && updated.last_message_at_ms == last_loaded)
                    {
                        state.latest_refresh = Some((self.model.generation, updated.id.clone()));
                    }
                }
            }
        }
        let refresh_senders = matches!(
            &event,
            LiveEvent::Page { .. }
                | LiveEvent::Received { .. }
                | LiveEvent::Sent { .. }
                | LiveEvent::DirectoryChanged { .. }
                | LiveEvent::Ready { .. }
        );
        let force_names = matches!(&event, LiveEvent::DirectoryChanged { .. });
        state.directory.apply(&event, &account_id, ctx);
        let opened = match &event {
            LiveEvent::Opened {
                generation,
                conversation,
                ..
            } if *generation == self.model.generation => Some(conversation.id.clone()),
            _ => None,
        };
        let removed_selected = match &event {
            LiveEvent::DeletedForMe { thread, .. } => {
                self.model.selected.as_deref() == Some(thread)
            }
            LiveEvent::MessagesExpired { expired, .. } => expired
                .iter()
                .any(|message| self.model.selected.as_deref() == Some(&message.thread_id)),
            _ => false,
        };
        if self.model.apply_live(event, &account_id, self.latest_page) {
            if refresh_senders {
                state
                    .sender_names
                    .prepare(&account_id, &self.model, force_names, ctx);
            }
            // An empty page has no keyset cursor for the older-page control.
            if removed_selected
                && self.model.messages.is_empty()
                && self.model.has_older
                && !self.model.pending
            {
                if let (Some(thread), Some(worker)) = (self.model.selected.clone(), &state.worker) {
                    if self
                        .model
                        .select_live_if_accepted(thread, |command| worker.submit(command))
                        .is_ok()
                    {
                        self.latest_page = true;
                    }
                }
            }
        }
        self.quarantine_privacy(state, ctx, false);
        if let Some(thread) = opened {
            let _ = self.drafts.select(&thread);
            if let Some(worker) = &state.worker {
                let _ = self
                    .model
                    .select_live_if_accepted(thread, |command| worker.submit(command));
            }
        }
        if state.privacy.ready() && state.privacy.prompt.is_none() && self.model.selected.is_none()
        {
            if let Some(thread) = self
                .model
                .conversations
                .iter()
                .find(|thread| state.privacy.list_visible(&thread.id))
                .map(|thread| thread.id.clone())
            {
                if let Some(worker) = &state.worker {
                    if self
                        .model
                        .select_live_if_accepted(thread.clone(), |command| worker.submit(command))
                        .is_ok()
                    {
                        let _ = self.drafts.select(&thread);
                    }
                }
            }
        }
    }

    #[cfg(feature = "messaging")]
    fn refresh_synced_page(&mut self, state: &mut LiveState, ctx: &egui::Context) {
        let Some((generation, thread)) = state.latest_refresh.take() else {
            return;
        };
        if !self.latest_page
            || self.model.generation != generation
            || self.model.selected.as_deref() != Some(thread.as_str())
            || !state.privacy.visible(&thread)
        {
            return;
        }
        if self.model.pending {
            state.latest_refresh = Some((generation, thread));
            return;
        }
        if let Some(worker) = &state.worker {
            if let Err(crate::app::SubmitError::Busy) = worker.submit(LiveCommand::Load {
                generation,
                thread: thread.clone(),
                before: None,
            }) {
                state.latest_refresh = Some((generation, thread));
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }

    #[cfg(feature = "messaging")]
    fn prune_expiring_messages(&mut self, ctx: &egui::Context) {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| {
                elapsed.as_millis().min(i64::MAX as u128) as i64
            });
        let mut next = None;
        let before = self.model.messages.len();
        self.model.messages.retain(|message| {
            if let Some(expiry) = message.expires_at_ms {
                if expiry <= now_ms {
                    return false;
                }
                next = Some(next.map_or(expiry, |deadline: i64| deadline.min(expiry)));
            }
            true
        });
        if self.model.messages.len() != before {
            self.message_menu = None;
            self.message_selection = None;
        }
        if let Some(next) = next {
            ctx.request_repaint_after(Duration::from_millis((next - now_ms) as u64));
        }
    }

    pub(super) fn live_dialogs(&mut self, ctx: &egui::Context) {
        let Some(state) = &mut self.live else {
            return;
        };
        if state.logout_dialog {
            let mut open = true;
            let mut accepted = false;
            let mut cancelled = false;
            let response = super::dialog::show(
                ctx,
                "logout_dialog",
                "Đăng xuất Zalo",
                400.0,
                false,
                |ui| {
                    super::dialog::body(ui, |ui| {
                        ui.add(egui::Label::new("Đăng xuất và xóa phiên đã lưu trên thiết bị này? Lịch sử được giữ riêng trong hồ sơ hiện tại.").wrap());
                    });
                    super::dialog::footer(ui, |ui| {
                        if super::visuals::primary_button(
                            ui,
                            true,
                            "Đăng xuất",
                            egui::vec2(100.0, 32.0),
                        )
                        .clicked()
                        {
                            accepted = true;
                        }
                        if ui.button("Hủy").clicked() {
                            cancelled = true;
                        }
                    });
                },
            );
            if response.closed || cancelled {
                open = false;
            }
            if accepted {
                match state.controller.logout() {
                    Ok(generation) => {
                        state.login.signed_out(generation);
                        state.account = None;
                        #[cfg(feature = "messaging")]
                        {
                            state.worker = None;
                            state.session = None;
                            state.reason = None;
                            state.connection = LiveConnection::Offline;
                            state.delivery = Default::default();
                            state.attention = Default::default();
                            state.forwarding = Default::default();
                            state.recall = Default::default();
                            state.delete_for_me = Default::default();
                            state.groups = Default::default();
                            state.group_pins = Default::default();
                            state.polls = Default::default();
                            state.poll_create.clear();
                            state.group_create.clear();
                            state.remote_history = Default::default();
                            state.mention_picker = Default::default();
                            state.uploads = Default::default();
                            state.file_batches.clear();
                            state.photo_preview.clear();
                            state.directory = Default::default();
                            state.stickers = Default::default();
                            state.sticker_send = Default::default();
                            state.reactions = Default::default();
                            state.media = Default::default();
                            state.avatars = Default::default();
                            state.sender_names = Default::default();
                            state.hydration = Default::default();
                            state.privacy.reset_worker();
                            state.review_dialog = false;
                        }
                        self.model = Model::default();
                        self.drafts = DraftBook::default();
                        open = false;
                    }
                    Err(_) => self.model.status = "Chưa thể đăng xuất. Vui lòng thử lại.".into(),
                }
            }
            state.logout_dialog = open;
            return;
        }
        #[cfg(feature = "messaging")]
        if state.open_dialog {
            if show_target_dialog(
                state,
                &mut self.model,
                &mut self.drafts,
                &mut self.latest_page,
                ctx,
            ) {
                self.compact_list = false;
            }
            return;
        }
        #[cfg(feature = "messaging")]
        if state.review_dialog {
            if let Some(thread) = self.model.selected.as_deref() {
                if let Some(review) = state.delivery.review(thread) {
                    let mut open = true;
                    let mut discard = false;
                    let mut understood = false;
                    let response = super::dialog::show(
                        ctx,
                        "delivery_review_dialog",
                        "Kiểm tra trạng thái gửi tin",
                        440.0,
                        false,
                        |ui| {
                            super::dialog::body(ui, |ui| {
                                ui.add(egui::Label::new(if review.accepted {
                                "Zalo đã nhận tin nhắn, nhưng chưa lưu được xác nhận trên thiết bị. Không gửi lại nội dung này. Bản nháp được giữ để bạn kiểm tra."
                            } else {
                                "Yêu cầu gửi bị ngắt giữa chừng. Tin nhắn có thể đã tới Zalo; bản nháp được giữ lại. Client sẽ không tự gửi lại nội dung chưa rõ trạng thái."
                            }).wrap());
                                ui.add_space(8.0);
                                ui.add(egui::Label::new("Bạn có thể sửa bản nháp để soạn tin khác, hoặc kiểm tra hội thoại trước khi xóa bản nháp này.").wrap());
                            });
                            super::dialog::footer(ui, |ui| {
                                if super::visuals::primary_button(
                                    ui,
                                    true,
                                    "Đã hiểu",
                                    egui::vec2(100.0, 32.0),
                                )
                                .clicked()
                                {
                                    understood = true;
                                }
                                if review.same_body && ui.button("Xóa bản nháp này").clicked()
                                {
                                    discard = true;
                                }
                            });
                        },
                    );
                    if response.closed || understood {
                        open = false;
                    }
                    if discard {
                        self.drafts.active.text.clear();
                        self.drafts.active.edited();
                        state.delivery.edited(thread, "");
                        open = false;
                    }
                    state.review_dialog = open;
                } else {
                    state.review_dialog = false;
                }
            } else {
                state.review_dialog = false;
            }
        }
    }
}

#[cfg(feature = "messaging")]
fn show_target_dialog(
    state: &mut LiveState,
    model: &mut Model,
    drafts: &mut DraftBook,
    latest: &mut bool,
    ctx: &egui::Context,
) -> bool {
    let colors = crate::theme::palette(ctx);
    let mut create_group = false;
    let mut accepted = false;
    let mut open = state.open_dialog;
    let mut requested = false;
    let mut cancelled = false;
    let response = super::dialog::show(
        ctx,
        "open_conversation_dialog",
        "Mở hội thoại",
        400.0,
        false,
        |ui| {
            let valid = super::dialog::body(ui, |ui| {
                ui.add(egui::Label::new("Mở bằng ID Zalo khi danh bạ chưa được đồng bộ.").wrap());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.radio_value(&mut state.group, false, "Cá nhân");
                    ui.radio_value(&mut state.group, true, "Nhóm");
                });
                ui.add(
                    egui::TextEdit::singleline(&mut state.target)
                        .hint_text(if state.group {
                            "ID nhóm"
                        } else {
                            "ID người nhận"
                        })
                        .char_limit(24)
                        .desired_width(ui.available_width()),
                );
                let valid = crate::protocol::messaging::Target::new(
                    if state.group {
                        ThreadKind::Group
                    } else {
                        ThreadKind::Direct
                    },
                    state.target.trim(),
                )
                .is_ok();
                if !state.target.trim().is_empty() && !valid {
                    ui.label(
                        egui::RichText::new("ID chỉ gồm chữ số và không bắt đầu bằng 0.")
                            .size(super::visuals::TEXT_SMALL)
                            .color(colors.text_secondary),
                    );
                }
                valid
            });
            super::dialog::footer(ui, |ui| {
                if super::visuals::primary_button(
                    ui,
                    valid && state.worker.is_some() && state.privacy.ready(),
                    "Mở hội thoại",
                    egui::vec2(125.0, 32.0),
                )
                .clicked()
                {
                    requested = true;
                }
                if ui.button("Hủy").clicked() {
                    cancelled = true;
                }
                create_group = ui
                    .add_enabled(
                        state.account.is_some() && state.privacy.ready(),
                        egui::Button::new("Tạo nhóm"),
                    )
                    .clicked();
            });
        },
    );
    if create_group {
        open = false;
        super::group_create::open(state, ctx);
    }
    if response.closed || cancelled {
        open = false;
    }
    if requested {
        let kind = if state.group {
            ThreadKind::Group
        } else {
            ThreadKind::Direct
        };
        if let Ok(target) = crate::protocol::messaging::Target::new(kind, state.target.trim()) {
            let thread = target.thread_id();
            if !state.privacy.ready() {
                model.pending = false;
                model.status = "Đang xác minh trạng thái riêng tư của hội thoại.".into();
            } else if state.privacy.hidden(&thread) {
                if let Some(account) = &state.account {
                    state.privacy.begin_prompt(
                        account.id.clone(),
                        state.login.generation(),
                        crate::app::live::HiddenCandidate {
                            thread_id: thread,
                            title: "Hội thoại ẩn".into(),
                        },
                    );
                    open = false;
                    model.pending = false;
                }
            } else if !drafts.can_select(&thread) {
                model.status = "Đã đạt giới hạn bản nháp đang mở.".into();
            } else if let Some(worker) = &state.worker {
                let generation = model.generation.wrapping_add(1);
                match worker.submit(LiveCommand::Open {
                    generation,
                    kind,
                    remote_id: target.remote_id,
                }) {
                    Ok(()) => {
                        model.generation = generation;
                        model.selected = Some(thread.clone());
                        model.messages.clear();
                        model.has_older = false;
                        let _ = drafts.select(&thread);
                        state.delivery.edited(&thread, &drafts.active.text);
                        model.pending = true;
                        *latest = true;
                        accepted = true;
                        open = false;
                    }
                    Err(error) => model.status = error.to_string(),
                }
            }
        }
    }
    state.open_dialog = open;
    accepted
}

#[cfg(feature = "messaging")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecoveryAction {
    Retry,
    Open,
}

/// The same recovery controls remain reachable when the compact sidebar is hidden.
#[cfg(feature = "messaging")]
fn recovery_controls(
    ui: &mut egui::Ui,
    connection: LiveConnection,
    worker_alive: bool,
    reason: Option<&str>,
) -> Option<RecoveryAction> {
    let colors = crate::theme::palette(ui.ctx());
    let mut action = None;
    let active = matches!(
        connection,
        LiveConnection::Connecting | LiveConnection::Reconnecting
    );
    let expired = connection == LiveConnection::Expired;
    ui.spacing_mut().item_spacing.y = 5.0;
    if !active && !expired {
        ui.add(
            egui::Label::new(
                egui::RichText::new(if worker_alive {
                    "Bạn vẫn có thể đọc tin đã lưu và soạn bản nháp."
                } else {
                    "Gửi nhận đã dừng; bản nháp được giữ nguyên."
                })
                .size(super::visuals::TEXT_SMALL)
                .color(colors.text_secondary),
            )
            .wrap(),
        );
    }
    if let Some(reason) = reason {
        ui.add(
            egui::Label::new(
                egui::RichText::new(reason)
                    .size(super::visuals::TEXT_SMALL)
                    .color(colors.error),
            )
            .wrap(),
        );
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                !active && !expired,
                egui::Button::new("Kết nối lại").small(),
            )
            .clicked()
        {
            action = Some(RecoveryAction::Retry);
        }
        if ui.small_button("Mở hội thoại").clicked() {
            action = Some(RecoveryAction::Open);
        }
        if expired {
            ui.add(egui::Label::new("Mở menu bánh răng để đăng xuất và đăng nhập lại.").wrap());
        }
    });
    action
}

#[cfg(all(test, feature = "messaging"))]
pub(in crate::ui) mod tests {
    use super::*;
    use crate::{
        domain::Conversation,
        protocol::{bootstrap::ServerConfig, session::synthetic_session},
    };

    #[test]
    fn expired_text_is_removed_from_the_open_timeline_before_paint() {
        let ctx = egui::Context::default();
        let (mut app, root) = fixture(&ctx);
        let message = crate::domain::Message {
            account_id: "11".into(),
            thread_id: "d:22".into(),
            id: "1".into(),
            sender: "22".into(),
            text: "Synthetic expiring text".into(),
            source_client_id: None,
            mentions: Vec::new(),
            reply_blocked: true,
            recalled: false,
            quote: None,
            sticker: None,
            media: None,
            sent_at_ms: 1,
            expires_at_ms: Some(2),
        };
        app.model.messages = vec![
            message.clone(),
            crate::domain::Message {
                id: "2".into(),
                expires_at_ms: None,
                ..message
            },
        ];
        app.prune_expiring_messages(&ctx);
        assert_eq!(app.model.messages.len(), 1);
        assert_eq!(app.model.messages[0].id, "2");
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    pub(in crate::ui) fn fixture(ctx: &egui::Context) -> (NativeApp, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "zalo-offline-ui-{}",
            crate::domain::local_message_id().unwrap()
        ));
        let profile = Arc::new(Profile::at_root(&root, "fixture").unwrap());
        super::super::visuals::install(ctx);
        let mut state = LiveState::new(profile.clone(), None, ctx).unwrap();
        // No endpoint, cookie or real account can escape this test-only capability.
        let session = Arc::new(synthetic_session(
            profile.clone(),
            ServerConfig {
                trusted_qr: false,
                server_time_seconds: None,
                parameter_encryption: None,
                services: [(
                    "group".into(),
                    vec!["https://group.example.invalid".parse().unwrap()],
                )]
                .into(),
                file_chunk_size: 256_000,
                photo_upload_route: None,
                photo_limits: Default::default(),
                original_photo_limits: None,
                photo_album_max_count: 9,
                photo_album_extra_metadata: true,
                voice_recording_allowed: false,
                seen_v2: true,
                group_board_v2: false,
                mention_all_limit: None,
                recall_max_age_ms: Some(300_000),
                delete_for_me_sync: true,
                chat_poll: vec![],
                control_poll: vec![],
                websocket: vec![],
            },
        ));
        state.privacy = super::super::privacy::Privacy::fixture_ready();
        state.account = Some(Account {
            id: session.account_id().into(),
            name: session.display_name().into(),
        });
        state.session = Some(session);
        state.reason = Some("Kết nối TLS chưa hoàn tất.".into());
        (
            NativeApp {
                worker: None,
                model: Model::default(),
                drafts: DraftBook::default(),
                demo: false,
                search: String::new(),
                search_folded: String::new(),
                compact_list: false,
                details: false,
                conversation_details: None,
                modal_blocked: false,
                modal_focus: None,
                settings_open: false,
                account_popup: None,
                message_menu: None,
                message_selection: None,
                account_trigger_focus: None,
                theme: crate::theme::ThemeController::new(
                    profile.paths.config_dir.clone(),
                    Arc::new(|| {}),
                )
                .unwrap(),
                settings: super::super::settings::Settings::default(),
                fixture_system_theme: None,
                fixture_connection: None,
                focus_composer: false,
                latest_page: true,
                ime_composing: false,
                info_tab: Default::default(),
                message_search: Default::default(),
                attachments: Default::default(),
                live: Some(state),
                _profile: profile,
            },
            root,
        )
    }

    fn render(app: &mut NativeApp, ctx: &egui::Context, width: f32) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 480.0),
                )),
                ..Default::default()
            },
            |ctx| app.workspace(ctx),
        )
    }

    fn text_rect(output: &egui::FullOutput, expected: &str) -> Option<egui::Rect> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) if text.galley.job.text == expected => {
                Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
            }
            _ => None,
        })
    }

    #[test]
    fn recovery_dialogs_fit_compact_windows_and_dismiss_without_losing_draft() {
        for width in [640.0, 1200.0] {
            let ctx = egui::Context::default();
            let (mut app, root) = fixture(&ctx);
            app.model.selected = Some("d:22".into());
            assert!(app.drafts.select("d:22").is_ok());
            app.drafts.active.text = "Bản nháp cần giữ nguyên".into();
            let account_id = app
                .live
                .as_ref()
                .unwrap()
                .account
                .as_ref()
                .unwrap()
                .id
                .clone();
            let session = app.live.as_ref().unwrap().session.as_ref().unwrap().clone();
            for (dialog, dismiss) in [(0, "Hủy"), (1, "Hủy"), (2, "Đã hiểu")] {
                let state = app.live.as_mut().unwrap();
                state.logout_dialog = dialog == 0;
                state.open_dialog = dialog == 1;
                state.review_dialog = dialog == 2;
                if dialog == 2 {
                    state
                        .delivery
                        .submitted("d:22", 11, &app.drafts.active.text);
                    state.delivery.failed("d:22", 11, false);
                }
                let frame = |app: &mut NativeApp, events| {
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, 480.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ctx| app.live_dialogs(ctx),
                    )
                };
                for _ in 0..3 {
                    frame(&mut app, vec![]);
                }
                let output = frame(&mut app, vec![]);
                for shape in &output.shapes {
                    if let egui::Shape::Text(text) = &shape.shape {
                        let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                        assert!(
                            rect.left() >= 0.0
                                && rect.right() <= width
                                && rect.top() >= 0.0
                                && rect.bottom() <= 480.0,
                            "dialog text clipped at {width}: {}",
                            text.galley.job.text
                        );
                    }
                }
                let pos = text_rect(&output, dismiss).unwrap().center();
                for pressed in [true, false] {
                    frame(
                        &mut app,
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                    );
                }
                let state = app.live.as_ref().unwrap();
                assert!(!state.logout_dialog && !state.open_dialog && !state.review_dialog);
                assert_eq!(state.account.as_ref().unwrap().id, account_id);
                assert!(Arc::ptr_eq(state.session.as_ref().unwrap(), &session));
                assert_eq!(app.drafts.active.text, "Bản nháp cần giữ nguyên");
                assert!(
                    state.worker.is_none(),
                    "dialog dismissal must not start network"
                );
            }
            drop(app);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn signed_in_empty_offline_and_stopped_worker_have_visible_recovery_at_both_widths() {
        for width in [640.0, 1200.0] {
            let ctx = egui::Context::default();
            let (mut app, root) = fixture(&ctx);
            for worker_alive in [false, true] {
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 480.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            recovery_controls(
                                ui,
                                LiveConnection::Offline,
                                worker_alive,
                                Some("Kết nối TLS chưa hoàn tất."),
                            );
                        });
                    },
                );
                for label in ["Kết nối lại", "Mở hội thoại", "Kết nối TLS chưa hoàn tất."]
                {
                    let rect = text_rect(&output, label)
                        .unwrap_or_else(|| panic!("missing {label} at {width}"));
                    assert!(rect.bottom() <= 480.0 && rect.right() <= width);
                }
            }
            let ordinary = render(&mut app, &ctx, width);
            assert!(text_rect(&ordinary, "Kết nối lại").is_none());
            assert!(text_rect(&ordinary, "Kết nối TLS chưa hoàn tất.").is_none());
            app.toggle_account_popup(
                super::super::account::PopupKind::Status,
                egui::Rect::from_center_size(egui::pos2(32.0, 43.0), egui::vec2(40.0, 40.0)),
            );
            render(&mut app, &ctx, width);
            render(&mut app, &ctx, width);
            let output = render(&mut app, &ctx, width);
            for label in ["Kết nối lại", "Mở hội thoại", "Kết nối TLS chưa hoàn tất."]
            {
                let rect = text_rect(&output, label).unwrap_or_else(|| {
                    panic!(
                        "workspace missing {label} at {width}; texts={:?}",
                        output
                            .shapes
                            .iter()
                            .filter_map(|s| match &s.shape {
                                egui::epaint::Shape::Text(t) => Some(t.galley.job.text.as_str()),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                    )
                });
                assert!(rect.bottom() <= 480.0 && rect.right() <= width);
            }
            assert!(app.is_signed_in());
            assert!(!app.live_can_send());
            assert!(app.model.conversations.is_empty());
            assert!(
                app.live.as_ref().unwrap().worker.is_none(),
                "rendering must not start network"
            );
            drop(app);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn offline_editor_keeps_cached_thread_and_draft_without_enabling_send() {
        let ctx = egui::Context::default();
        let (mut app, root) = fixture(&ctx);
        let thread = "d:22";
        app.model.conversations.push(Conversation {
            id: thread.into(),
            title: "Hội thoại kiểm thử".into(),
            last_message_at_ms: 0,
            last_text: String::new(),
            last_sender: String::new(),
            group_left: false,
        });
        app.model.selected = Some(thread.into());
        app.drafts.select(thread).unwrap();
        app.drafts.active.text = "Bản nháp riêng".into();
        for width in [640.0, 1200.0] {
            let output = render(&mut app, &ctx, width);
            assert!(
                text_rect(&output, "Bản nháp riêng").is_some(),
                "offline draft must remain in actual editor at {width}"
            );
            assert_eq!(app.model.selected.as_deref(), Some(thread));
            assert_eq!(app.drafts.active.text, "Bản nháp riêng");
            assert!(!app.live_can_send());
        }
        drop(app);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn theme_switch_keeps_selected_draft_and_editor_scope_in_wide_and_compact_views() {
        use crate::theme::ThemeMode;
        let ctx = egui::Context::default();
        let (mut app, root) = fixture(&ctx);
        app.model.selected = Some("d:22".into());
        app.drafts.select("d:22").unwrap();
        app.drafts.active.text = "Tiếng Việt đang soạn\nDòng thứ hai".into();
        let expected = app.drafts.active.text.clone();
        for mode in [
            ThemeMode::Light,
            ThemeMode::Dark,
            ThemeMode::System,
            ThemeMode::Custom,
        ] {
            app.theme.set_mode(mode);
            if mode == ThemeMode::Custom {
                app.theme.set_override("--text-primary", "#6F3FCF").unwrap();
            }
            for width in [640.0, 1200.0] {
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 480.0),
                        )),
                        system_theme: Some(egui::Theme::Dark),
                        ..Default::default()
                    },
                    |ctx| {
                        app.theme.poll(ctx);
                        app.workspace(ctx);
                    },
                );
                assert_eq!(app.drafts.active.text, expected);
                assert_eq!(app.model.selected.as_deref(), Some("d:22"));
                assert!(!app.live_can_send());
                assert!(text_rect(&output, &expected).is_some());
                let palette = crate::theme::palette(&ctx);
                assert_eq!(
                    palette.dark,
                    matches!(mode, ThemeMode::Dark | ThemeMode::System)
                );
                if mode == ThemeMode::Custom {
                    assert_eq!(palette.text_primary, egui::Color32::from_rgb(111, 63, 207));
                }
            }
        }
        drop(app);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn offline_recovery_buttons_respond_to_pointer_clicks() {
        let ctx = egui::Context::default();
        super::super::visuals::install(&ctx);
        for (label, expected) in [
            ("Kết nối lại", RecoveryAction::Retry),
            ("Mở hội thoại", RecoveryAction::Open),
        ] {
            let mut action = None;
            let mut draw = |events| {
                ctx.run(
                    egui::RawInput {
                        events,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(640.0, 480.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            action = recovery_controls(ui, LiveConnection::Offline, false, None);
                        });
                    },
                )
            };
            let output = draw(vec![]);
            let pos = text_rect(&output, label).unwrap().center();
            draw(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ]);
            draw(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }]);
            assert_eq!(action, Some(expected));
        }
    }
    #[test]
    fn synced_delete_updates_only_the_matching_message_and_its_projections() {
        use crate::{
            app::live::{GroupPinEntry, GroupPinSnapshot},
            domain::{MessageHit, MessageQuote, MessageSearch, ReplyReference},
        };

        let ctx = egui::Context::default();
        let (mut app, root) = fixture(&ctx);
        let mut state = app.live.take().unwrap();
        let chat = |id: &str| Conversation {
            id: id.into(),
            title: "Nhóm kiểm thử".into(),
            last_text: "Tin còn lại".into(),
            last_sender: "11".into(),
            last_message_at_ms: 2,
            group_left: false,
        };
        let message = |id: &str, sender: &str, text: &str, sent_at_ms| crate::domain::Message {
            account_id: "11".into(),
            thread_id: "g:70".into(),
            id: id.into(),
            sender: sender.into(),
            text: text.into(),
            sent_at_ms,
            source_client_id: None,
            reply_blocked: false,
            expires_at_ms: None,
            recalled: false,
            mentions: vec![],
            quote: None,
            media: None,
            sticker: None,
        };
        let deleted = message("901", "22", "Tin bị xóa", 1);
        let mut survivor = message("902", "11", "Tin còn lại", 2);
        survivor.quote = Some(MessageQuote {
            owner_id: "22".into(),
            message_id: "901".into(),
            client_id: None,
            message_type: 1,
            sent_at_ms: 1,
            text: deleted.text.clone(),
            ttl: None,
        });
        let hit = |message: &crate::domain::Message| MessageHit {
            message_id: message.id.clone(),
            sender: message.sender.clone(),
            sent_at_ms: message.sent_at_ms,
            snippet: message.text.clone(),
            highlight: (0, 3),
            jump: None,
        };
        let deleted_hit = hit(&deleted);
        let survivor_hit = hit(&survivor);
        let before = survivor.cursor();
        app.model.conversations = vec![chat("g:70"), chat("g:71")];
        app.model.selected = Some("g:70".into());
        app.model.messages = vec![deleted, survivor];
        app.model.status = "Đang soạn".into();
        let original_generation = app.model.generation;
        for thread in ["g:71", "g:70"] {
            app.drafts.select(thread).unwrap();
            thread.clone_into(&mut app.drafts.active.text);
            app.drafts.active.set_reply(ReplyReference {
                account_id: "11".into(),
                thread_id: thread.into(),
                message_id: "901".into(),
                sender: "22".into(),
                text: "Trích dẫn mẫu".into(),
            });
        }
        let mut request = 0;
        app.model
            .request_search("g:70", "Tin", |id, _| {
                request = id;
                Ok(())
            })
            .unwrap();
        let search = MessageSearch {
            query: "Tin".into(),
            hits: vec![survivor_hit.clone(), deleted_hit.clone()],
            next: Some(before.clone()),
            truncated: true,
        };
        assert!(app.model.apply_search(request, "g:70", search.clone()));
        app.model.focus_hit("g:70", &deleted_hit);
        app.model
            .request_search_before("g:70", "Tin", Some(before), |id, _, _| {
                request = id;
                Ok(())
            })
            .unwrap();
        let pins_scope = app.group_pin_scope(&state).unwrap();
        state.group_pins.fixture(
            pins_scope,
            GroupPinSnapshot {
                can_mutate: false,
                entries: [deleted_hit, survivor_hit.clone()]
                    .into_iter()
                    .map(|hit| GroupPinEntry {
                        message_id: hit.message_id.clone(),
                        hit: Some(hit),
                    })
                    .collect(),
                unresolved: vec![],
            },
        );
        let event = |account: &str, thread: &str| LiveEvent::DeletedForMe {
            account_id: account.into(),
            thread: thread.into(),
            message_id: "901".into(),
            sender_id: "22".into(),
            conversation: chat(thread),
        };
        app.apply_live_event(&mut state, event("12", "g:70"), &ctx);
        assert_eq!(app.model.messages.len(), 2);
        assert!(app.drafts.active.reply().is_some());
        app.apply_live_event(&mut state, event("11", "g:70"), &ctx);
        assert_eq!(app.model.selected.as_deref(), Some("g:70"));
        assert_eq!(app.model.generation, original_generation);
        assert_eq!(app.model.status, "Đang soạn");
        assert_eq!(app.model.messages.len(), 1);
        assert_eq!(app.model.messages[0].id, "902");
        assert_eq!(
            app.model.messages[0].quote.as_ref().unwrap().text,
            crate::store::delete_for_me::DELETED_FOR_ME_TEXT
        );
        assert!(app.model.focus().is_none());
        assert!(!app.model.search_pending("g:70"));
        assert!(!app.model.apply_search(request, "g:70", search));
        assert_eq!(
            app.model.search_results("g:70").unwrap().hits.as_slice(),
            std::slice::from_ref(&survivor_hit)
        );
        let entries = state.group_pins.fixture_entries();
        assert!(entries[0].hit.is_none());
        assert_eq!(entries[1].hit.as_ref(), Some(&survivor_hit));
        assert!(!state.delete_for_me.is_open());
        assert!(state.delete_for_me.status_label().is_none());
        assert_eq!(app.drafts.active.text, "g:70");
        assert!(app.drafts.active.reply().is_none());
        app.drafts.select("g:71").unwrap();
        assert_eq!(app.drafts.active.text, "g:71");
        assert!(app.drafts.active.reply().is_some());
        drop(state);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn accepted_send_failure_enters_review_without_losing_newer_draft_or_replaying_stale_events() {
        for edited in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, root) = fixture(&ctx);
            let mut state = app.live.take().unwrap();
            app.model.selected = Some("d:22".into());
            app.drafts.select("d:22").unwrap();
            app.drafts.active.text = "Tin đã gửi".into();
            let mut request = 0;
            app.drafts
                .active
                .send_live(0, "d:22".into(), |command| {
                    if let LiveCommand::Send { request_id, .. } = command {
                        request = request_id;
                    }
                    Ok(())
                })
                .unwrap();
            state.delivery.submitted("d:22", request, "Tin đã gửi");
            if edited {
                app.drafts.active.text = "Bản nháp mới".into();
                app.drafts.active.edited();
            }
            let event = |account: &str, id| LiveEvent::SendFailed {
                account_id: account.into(),
                generation: 0,
                thread: "d:22".into(),
                request_id: id,
                error: "Zalo đã nhận nhưng chưa lưu được trên thiết bị".into(),
                unknown_delivery: false,
                server_accepted: true,
            };
            app.apply_live_event(&mut state, event("other", request), &ctx);
            app.apply_live_event(&mut state, event("11", request + 1), &ctx);
            assert!(app.drafts.active.in_flight());
            assert!(!state.review_dialog);
            assert!(state.delivery.review("d:22").is_none());
            app.apply_live_event(&mut state, event("11", request), &ctx);
            assert!(!app.drafts.active.in_flight());
            assert!(state.review_dialog);
            assert!(state.delivery.review("d:22").unwrap().accepted);
            assert_eq!(
                app.drafts.active.text,
                if edited {
                    "Bản nháp mới"
                } else {
                    "Tin đã gửi"
                }
            );
            assert_eq!(state.delivery.can_send("d:22"), edited);
            state.review_dialog = false;
            app.apply_live_event(&mut state, event("11", request), &ctx);
            assert!(
                !state.review_dialog,
                "Duplicate failure must not reopen a dismissed review"
            );
            assert_eq!(state.delivery.can_send("d:22"), edited);
            state.delivery.edited("d:22", "Tin đã gửi");
            assert!(
                !state.delivery.can_send("d:22"),
                "Undo must retain the original accepted-body guard"
            );
            drop(state);
            drop(app);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn terminal_worker_close_preserves_typed_reason_fault_and_expiration() {
        use crate::app::live::{LiveCategory, LiveDiagnostic, LiveStage};
        for expired in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, root) = fixture(&ctx);
            let state = app.live.as_mut().unwrap();
            state.reason = None;
            let diagnostic = LiveDiagnostic {
                stage: LiveStage::Authentication,
                category: LiveCategory::Http,
                http_status: Some(403),
                server_code: None,
                parser_reason: None,
            };
            let typed = LiveEvent::Diagnostic {
                account_id: "11".into(),
                diagnostic,
            };
            state.observe_status(&typed);
            app.model.apply_live(typed, "11", true);
            if expired {
                let event = LiveEvent::Connection {
                    account_id: "11".into(),
                    state: LiveConnection::Expired,
                };
                state.observe_status(&event);
                app.model.apply_live(event, "11", true);
            }
            let fault = LiveEvent::Fault {
                account_id: "11".into(),
                error: "Tiến trình đã dừng".into(),
            };
            state.observe_status(&fault);
            app.model.apply_live(fault, "11", true);
            state.worker_closed(&mut app.model, &mut app.drafts, true);
            assert_eq!(
                state.reason.as_deref(),
                Some(diagnostic.to_string().as_str())
            );
            assert_eq!(app.model.status, diagnostic.to_string());
            assert_eq!(
                state.connection,
                if expired {
                    LiveConnection::Expired
                } else {
                    LiveConnection::Offline
                }
            );
            drop(app);
            let _ = std::fs::remove_dir_all(root);
        }
        let ctx = egui::Context::default();
        let (mut app, root) = fixture(&ctx);
        let state = app.live.as_mut().unwrap();
        state.reason = None;
        let fault = LiveEvent::Fault {
            account_id: "11".into(),
            error: "Không mở được kho tin nhắn trên thiết bị".into(),
        };
        state.observe_status(&fault);
        app.model.apply_live(fault, "11", true);
        state.worker_closed(&mut app.model, &mut app.drafts, true);
        assert_eq!(app.model.status, "Không mở được kho tin nhắn trên thiết bị");
        assert_eq!(state.reason.as_deref(), Some(app.model.status.as_str()));
        drop(app);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn committed_directory_names_refresh_sidebar_without_replacing_selected_history_or_draft() {
        let ctx = egui::Context::default();
        let (mut app, root) = fixture(&ctx);
        let thread = "d:22";
        let original = crate::domain::Message {
            mentions: Vec::new(),
            reply_blocked: false,
            expires_at_ms: None,
            recalled: false,
            source_client_id: None,
            quote: None,
            sticker: None,
            media: None,
            account_id: "11".into(),
            thread_id: thread.into(),
            id: "501".into(),
            sender: "22".into(),
            text: "Lịch sử đã lưu".into(),
            sent_at_ms: 100,
        };
        app.model.selected = Some(thread.into());
        app.model.messages = vec![original.clone()];
        app.drafts.select(thread).unwrap();
        app.drafts.active.text = "Bản nháp không đổi".into();
        let event = LiveEvent::DirectoryChanged {
            account_id: "11".into(),
            conversations: vec![Conversation {
                id: thread.into(),
                title: "Đặng Minh".into(),
                last_message_at_ms: 100,
                last_text: original.text.clone(),
                last_sender: "22".into(),
                group_left: false,
            }],
        };
        app.live
            .as_mut()
            .unwrap()
            .directory
            .apply(&event, "11", &ctx);
        app.model.apply_live(event, "11", true);
        assert_eq!(app.model.conversations[0].title, "Đặng Minh");
        assert_eq!(app.model.selected.as_deref(), Some(thread));
        assert_eq!(app.model.messages, vec![original]);
        assert_eq!(app.drafts.active.text, "Bản nháp không đổi");
        drop(app);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn committed_preview_refreshes_only_the_current_latest_page() {
        let ctx = egui::Context::default();
        let (mut app, root) = fixture(&ctx);
        let (worker, mut commands, _) = LiveWorker::presentation_fixture("11");
        let mut state = app.live.take().unwrap();
        state.worker = Some(worker);
        app.model.selected = Some("g:22".into());
        app.model.generation = 4;
        app.drafts.select("g:22").unwrap();
        app.drafts.active.text = "Bản nháp đang soạn".into();
        let snapshot = |timestamp| LiveEvent::DirectoryChanged {
            account_id: "11".into(),
            conversations: vec![Conversation {
                id: "g:22".into(),
                title: "Nhóm thử".into(),
                last_message_at_ms: timestamp,
                last_text: "Tin mới từ bản xem trước".into(),
                last_sender: "22".into(),
                group_left: false,
            }],
        };
        app.apply_live_event(&mut state, snapshot(100), &ctx);
        app.refresh_synced_page(&mut state, &ctx);
        assert!(matches!(
            commands.try_recv().unwrap(),
            LiveCommand::Load { generation: 4, thread, before: None } if thread == "g:22"
        ));
        assert_eq!(app.drafts.active.text, "Bản nháp đang soạn");
        assert!(app.model.apply_live(
            LiveEvent::Page {
                account_id: "11".into(),
                generation: 4,
                thread: "g:22".into(),
                messages: vec![crate::domain::Message {
                    account_id: "11".into(),
                    thread_id: "g:22".into(),
                    id: "100".into(),
                    sender: "22".into(),
                    text: "Tin mới từ bản xem trước".into(),
                    source_client_id: None,
                    mentions: Vec::new(),
                    reply_blocked: false,
                    recalled: false,
                    quote: None,
                    sticker: None,
                    media: None,
                    sent_at_ms: 100,
                    expires_at_ms: None,
                }],
                has_older: true,
            },
            "11",
            true,
        ));
        app.apply_live_event(&mut state, snapshot(100), &ctx);
        app.refresh_synced_page(&mut state, &ctx);
        assert!(commands.try_recv().is_err());

        // An intervening socket event can already carry the updated sidebar
        // snapshot without including the message that advanced its timestamp.
        app.model.conversations[0].last_message_at_ms = 101;
        app.apply_live_event(&mut state, snapshot(101), &ctx);
        app.refresh_synced_page(&mut state, &ctx);
        assert!(matches!(
            commands.try_recv(),
            Ok(LiveCommand::Load { generation: 4, .. })
        ));

        app.latest_page = false;
        app.apply_live_event(&mut state, snapshot(102), &ctx);
        app.refresh_synced_page(&mut state, &ctx);
        assert!(commands.try_recv().is_err());
        drop(state);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn named_directory_open_works_offline_and_restores_the_previous_draft() {
        use crate::store::directory::{DirectoryBatch, DirectoryRecord};
        let ctx = egui::Context::default();
        let (mut app, root) = fixture(&ctx);
        let entry = DirectoryRecord {
            remote_id: "33".into(),
            is_group: false,
            display_name: "Nguyễn Hà".into(),
            avatar_url: None,
            is_friend: Some(true),
            is_blocked: None,
            member_count: None,
        };
        let mut store =
            crate::store::MessageStore::open(&app._profile.paths.data_dir.join("messages.sqlite"))
                .unwrap();
        store
            .apply_directory_batch(&DirectoryBatch {
                message_info: Vec::new(),
                message_media: Vec::new(),
                message_quotes: Vec::new(),
                account_id: "11".into(),
                entries: vec![entry.clone()],
                messages: vec![],
                observed_at_ms: 100,
            })
            .unwrap();
        // Explicit synthetic channels exercise the real UI handler without claiming
        // that an empty-endpoint worker has verified a remote privacy policy.
        let (worker, mut commands, events) = LiveWorker::presentation_fixture("11");
        let state = app.live.as_mut().unwrap();
        state.worker = Some(worker);
        state.privacy.reset_worker();
        state.directory.visible = true;
        app.model.selected = Some("d:22".into());
        app.drafts.select("d:22").unwrap();
        app.drafts.active.text = "Bản nháp hội thoại trước".into();
        store.begin_live_privacy("11").unwrap();
        app.open_directory_entry(entry.clone());
        assert!(
            app.directory_visible(),
            "Unknown privacy cannot open cached contacts"
        );
        assert!(commands.try_recv().is_err());
        assert!(store.open_conversation("11", "d:33", "Nguyễn Hà").is_err());
        app.live.as_mut().unwrap().directory.visible = false;
        store.replace_live_privacy("11", &[], None).unwrap();
        events
            .try_send(LiveEvent::PrivacyChanged {
                account_id: "11".into(),
                revision: 1,
                status: crate::app::live::LivePrivacyStatus::Ready,
                hidden_threads: vec![],
                unlocked_thread: None,
            })
            .unwrap();
        app.poll_live(&ctx);
        app.live.as_mut().unwrap().directory.visible = true;
        app.open_directory_entry(entry);
        assert!(!app.directory_visible());
        let LiveCommand::Open {
            generation,
            kind,
            remote_id,
        } = commands.try_recv().unwrap()
        else {
            panic!("Expected an authorized cached-contact open");
        };
        assert_eq!((kind, remote_id.as_str()), (ThreadKind::Direct, "33"));
        let title = store
            .directory_record("11", "d:33")
            .unwrap()
            .unwrap()
            .display_name;
        let conversation = store.open_conversation("11", "d:33", &title).unwrap();
        events
            .try_send(LiveEvent::Opened {
                account_id: "11".into(),
                generation,
                conversation,
            })
            .unwrap();
        app.poll_live(&ctx);
        let LiveCommand::Load {
            generation,
            thread,
            before,
        } = commands.try_recv().unwrap()
        else {
            panic!("Opening a verified contact must load its own page");
        };
        assert_eq!(thread, "d:33");
        assert!(before.is_none());
        events
            .try_send(LiveEvent::Page {
                account_id: "11".into(),
                generation,
                thread,
                messages: store.page("11", "d:33", None, 50).unwrap(),
                has_older: false,
            })
            .unwrap();
        app.poll_live(&ctx);
        assert_eq!(app.model.selected.as_deref(), Some("d:33"));
        assert!(app
            .model
            .conversations
            .iter()
            .any(|c| c.id == "d:33" && c.title == "Nguyễn Hà"));
        assert!(
            app.model.messages.is_empty(),
            "a named contact must not manufacture history"
        );
        assert!(
            !app.live_can_send(),
            "cache operations must not imply Online"
        );
        assert!(app.load_latest("d:22".into()));
        assert_eq!(app.drafts.active.text, "Bản nháp hội thoại trước");
        drop(store);
        drop(app);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn online_incoming_chat_accepts_pointer_focus_and_keyboard_input() {
        for (width, height) in [(1200.0, 780.0), (640.0, 480.0)] {
            for connection in [LiveConnection::Online, LiveConnection::Offline] {
                let ctx = egui::Context::default();
                let (mut app, root) = fixture(&ctx);
                app.live.as_mut().unwrap().connection = connection;
                let message = crate::domain::Message {
                    mentions: Vec::new(),
                    reply_blocked: false,
                    expires_at_ms: None,
                    recalled: false,
                    source_client_id: None,
                    quote: None,
                    sticker: None,
                    media: None,
                    account_id: "11".into(),
                    thread_id: "d:22".into(),
                    id: "incoming-1".into(),
                    sender: "22".into(),
                    text: "Tin nhận kiểm thử".into(),
                    sent_at_ms: 1700000000000,
                };
                app.model.apply_live(
                    LiveEvent::Received {
                        account_id: "11".into(),
                        message: message.clone(),
                        conversation: Conversation {
                            id: "d:22".into(),
                            title: "Liên hệ kiểm thử".into(),
                            last_message_at_ms: message.sent_at_ms,
                            last_text: message.text.clone(),
                            last_sender: "22".into(),
                            group_left: false,
                        },
                    },
                    "11",
                    true,
                );
                app.model.selected = Some("d:22".into());
                app.drafts.select("d:22").unwrap();
                let mut frame = |events| {
                    ctx.run(
                        egui::RawInput {
                            events,
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, height),
                            )),
                            ..Default::default()
                        },
                        |ctx| app.workspace(ctx),
                    )
                };
                frame(vec![]);
                let output = frame(vec![]);
                let rect = text_rect(&output, "Nhập tin nhắn…").expect("editor must be visible");
                let pos = egui::pos2(width - 250.0, height - 25.0);
                frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: Default::default(),
                    },
                ]);
                frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                }]);
                frame(vec![egui::Event::Text("Có thể gõ tin nhắn".into())]);
                assert_eq!(
                    app.drafts.active.text, "Có thể gõ tin nhắn",
                    "typing at {width}x{height}, {connection:?}, editor={rect:?}"
                );
                assert!(
                    !app.live_can_send(),
                    "no worker must never become a verified send route"
                );
                drop(app);
                let _ = std::fs::remove_dir_all(root);
            }
        }
    }

    #[test]
    fn composition_and_commit_frames_cannot_send_but_later_fresh_shortcut_can() {
        let ctx = egui::Context::default();
        let (mut app, root) = fixture(&ctx);
        app.live = None;
        app.demo = true;
        app.worker =
            Some(crate::app::Worker::demo(root.join("ime-demo.sqlite"), Arc::new(|| {})).unwrap());
        app.model.selected = Some("welcome".into());
        app.drafts.select("welcome").unwrap();
        app.focus_composer = true;
        fn frame(app: &mut NativeApp, ctx: &egui::Context, events: Vec<egui::Event>) {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.input(|input| {
                        super::super::update_ime_state(&mut app.ime_composing, &input.events)
                    });
                    egui::CentralPanel::default().show(ctx, |ui| app.composer(ui, ctx, 150.0));
                },
            );
        }
        fn key(repeat: bool, modifiers: egui::Modifiers) -> egui::Event {
            egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat,
                modifiers,
            }
        }
        // Enter is the send key; Ctrl+Enter is a line break.
        fn shortcut(repeat: bool) -> egui::Event {
            key(repeat, egui::Modifiers::NONE)
        }
        frame(&mut app, &ctx, vec![]);
        frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::Ime(egui::ImeEvent::Enabled),
                egui::Event::Ime(egui::ImeEvent::Preedit("việt".into())),
            ],
        );
        frame(&mut app, &ctx, vec![shortcut(false)]);
        assert!(!app.drafts.active.in_flight(), "active preedit cannot send");
        frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::Ime(egui::ImeEvent::Enabled),
                egui::Event::Ime(egui::ImeEvent::Commit("việt".into())),
                egui::Event::Ime(egui::ImeEvent::Disabled),
                shortcut(false),
            ],
        );
        assert!(
            !app.drafts.active.in_flight(),
            "commit and shortcut in the same frame cannot send"
        );
        frame(&mut app, &ctx, vec![shortcut(true)]);
        assert!(
            !app.drafts.active.in_flight(),
            "held key after commit cannot send"
        );
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            !app.drafts.active.text.contains('\n'),
            "Enter swallowed during composition must not leave a line break"
        );
        frame(&mut app, &ctx, vec![shortcut(false)]);
        assert!(
            app.drafts.active.in_flight(),
            "fresh Enter outside composition must still submit"
        );
        drop(app);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn ctrl_or_shift_enter_inserts_a_line_break_and_never_sends() {
        let ctx = egui::Context::default();
        let (mut app, root) = fixture(&ctx);
        app.live = None;
        app.demo = true;
        app.worker = Some(
            crate::app::Worker::demo(root.join("newline-demo.sqlite"), Arc::new(|| {})).unwrap(),
        );
        app.model.selected = Some("welcome".into());
        app.drafts.select("welcome").unwrap();
        app.drafts.active.text = "một".into();
        app.focus_composer = true;
        let frame = |app: &mut NativeApp, events: Vec<egui::Event>| {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.composer(ui, ctx, 150.0));
                },
            );
        };
        // egui treats a second press without a release as a held, repeating key.
        let key = |modifiers| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let release = || egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        for modifiers in [egui::Modifiers::COMMAND, egui::Modifiers::SHIFT] {
            let before = app.drafts.active.text.matches('\n').count();
            frame(&mut app, vec![key(modifiers)]);
            frame(&mut app, vec![release()]);
            assert_eq!(
                app.drafts.active.text.matches('\n').count(),
                before + 1,
                "{modifiers:?}+Enter must insert exactly one line break"
            );
            assert!(
                !app.drafts.active.in_flight(),
                "{modifiers:?}+Enter must not send"
            );
        }
        frame(&mut app, vec![key(egui::Modifiers::NONE)]);
        assert!(app.drafts.active.in_flight(), "plain Enter sends");
        assert_eq!(
            app.drafts.active.text.matches('\n').count(),
            2,
            "sending with Enter must not add a line break"
        );
        drop(app);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn conversation_drafts_have_distinct_ime_cursor_and_undo_state() {
        let ctx = egui::Context::default();
        let (mut app, root) = fixture(&ctx);
        app.model.selected = Some("d:22".into());
        app.drafts.select("d:22").unwrap();
        app.drafts.active.text = "Bản nháp A ".into();
        fn frame(app: &mut NativeApp, ctx: &egui::Context, events: Vec<egui::Event>) {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.composer(ui, ctx, 150.0));
                },
            );
        }
        app.focus_composer = true;
        frame(&mut app, &ctx, vec![]);
        frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::Ime(egui::ImeEvent::Enabled),
                egui::Event::Ime(egui::ImeEvent::Preedit("việt".into())),
            ],
        );
        let first = ctx.memory(|m| m.focused()).unwrap();
        app.model.selected = Some("d:33".into());
        app.drafts.select("d:33").unwrap();
        app.drafts.active.text = "Bản nháp B nguyên vẹn".into();
        app.focus_composer = true;
        frame(&mut app, &ctx, vec![]);
        let second = ctx.memory(|m| m.focused()).unwrap();
        assert_ne!(
            first, second,
            "IME and undo must belong to the selected draft"
        );
        // The focus-aware bridge turns the old widget's delayed cancellation
        // into Disabled only, never empty Preedit against the new selection.
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::Ime(egui::ImeEvent::Disabled)],
        );
        assert_eq!(app.drafts.active.text, "Bản nháp B nguyên vẹn");
        drop(app);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn long_multiline_draft_is_clipped_to_editor_and_does_not_cover_actions() {
        for (width, height) in [(1200.0, 780.0), (640.0, 480.0)] {
            let ctx = egui::Context::default();
            let (mut app, root) = fixture(&ctx);
            app.live.as_mut().unwrap().connection = LiveConnection::Online;
            app.model.selected = Some("d:22".into());
            app.drafts.select("d:22").unwrap();
            app.drafts.active.text = (1..=20).map(|i| format!("Dòng kiểm thử {i}\n")).collect();
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, height),
                    )),
                    ..Default::default()
                },
                |ctx| app.workspace(ctx),
            );
            let shape = output
                .shapes
                .iter()
                .find(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text) => {
                        text.galley.job.text.contains("Dòng kiểm thử 1")
                    }
                    _ => false,
                })
                .expect("long draft text must render");
            assert!(
                shape.clip_rect.bottom() <= height - 20.0,
                "draft cannot cover bottom shortcut hint"
            );
            assert!(
                shape.clip_rect.right() <= width - 116.0,
                "draft cannot cover send button"
            );
            assert_eq!(app.drafts.active.text.lines().count(), 20);
            drop(app);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    /// Native-window fixture exists only in the test binary, with no external endpoints.
    #[test]
    #[ignore = "requires isolated X11 display; QA closes the window via WM_DELETE_WINDOW"]
    fn signed_in_offline_native_window_fixture() {
        use winit::platform::x11::EventLoopBuilderExtX11;
        struct MeasuredFixture {
            app: NativeApp,
            geometry: Option<[f32; 4]>,
            grab: crate::ui::shot_fixture::Grabber,
            menu_opened: bool,
            mention_scene: bool,
            mention_caret_seeded: bool,
        }
        impl eframe::App for MeasuredFixture {
            fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
                if self.mention_scene {
                    // A bare X11 test display may have no window manager to give us focus.
                    input.focused = true;
                    if let Some(viewport) = input.viewports.get_mut(&input.viewport_id) {
                        viewport.focused = Some(true);
                    }
                }
                self.app.raw_input_hook(ctx, input);
            }

            fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
                let screen = ctx.screen_rect();
                let geometry = [
                    ctx.input(|input| input.viewport().native_pixels_per_point.unwrap_or(1.0)),
                    ctx.pixels_per_point(),
                    screen.width(),
                    screen.height(),
                ];
                if self.geometry != Some(geometry) {
                    eprintln!("UI_FIXTURE_DPI native_ppp={} effective_ppp={} logical_width={} logical_height={}", geometry[0], geometry[1], geometry[2], geometry[3]);
                    self.geometry = Some(geometry);
                }
                if std::env::var_os("ZALO_UI_FIXTURE_READY").is_some() {
                    // Synthetic visual state only: the offline worker cannot verify privacy, so
                    // keep the fixture in the verified state to show the contact rows.
                    if let Some(live) = self.app.live.as_mut() {
                        live.privacy = super::super::privacy::Privacy::fixture_ready();
                        live.directory.fixture_rows();
                        if std::env::var_os("ZALO_UI_FIXTURE_PHOTO").is_some() {
                            live.uploads.photo_available = true;
                        }
                    }
                }
                let anchored_menu =
                    std::env::var("ZALO_UI_FIXTURE_INTERACTIONS").is_ok_and(|scene| {
                        matches!(scene.as_str(), "reaction-menu" | "group-pin-menu")
                    }) || std::env::var("ZALO_UI_FIXTURE_DELETE").as_deref() == Ok("menu");
                if !self.menu_opened
                    && (anchored_menu || std::env::var_os("ZALO_UI_FIXTURE_MESSAGE_MENU").is_some())
                {
                    if let (Some(scope), Some(message)) = (
                        self.app.message_menu_scope(),
                        self.app.model.messages.last(),
                    ) {
                        self.app.message_menu = Some(super::super::message_actions::Popup::new(
                            scope,
                            message.id.clone(),
                            if anchored_menu {
                                egui::pos2(screen.right() - 320.0, 80.0)
                            } else {
                                screen.center()
                            },
                            self.app.modal_focus_snapshot(ctx),
                        ));
                        self.menu_opened = true;
                    }
                }
                self.app.update(ctx, frame);
                if self.mention_scene && !self.mention_caret_seeded {
                    if let Some((id, mut editor)) =
                        ctx.memory(|memory| memory.focused()).and_then(|id| {
                            egui::TextEdit::load_state(ctx, id).map(|editor| (id, editor))
                        })
                    {
                        let end = self.app.drafts.active.text.chars().count();
                        editor
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::one(
                                egui::text::CCursor::new(end),
                            )));
                        editor.store(ctx, id);
                        self.mention_caret_seeded = true;
                        ctx.request_repaint();
                    }
                }
                self.grab.tick(ctx, || {
                    if self.mention_scene {
                        assert!(
                            self.app
                                .live
                                .as_ref()
                                .unwrap()
                                .mention_picker
                                .fixture_shown(),
                            "mention fixture must capture the two visible member suggestions"
                        );
                    }
                });
            }
        }
        let width = std::env::var("ZALO_UI_FIXTURE_WIDTH")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| (640.0..=1600.0).contains(v))
            .unwrap_or(1200.0);
        let sticker = std::env::var_os("ZALO_UI_FIXTURE_STICKER").is_some();
        let interactions_scene = std::env::var("ZALO_UI_FIXTURE_INTERACTIONS").ok();
        let online = std::env::var_os("ZALO_UI_FIXTURE_ONLINE").is_some();
        let directory = std::env::var_os("ZALO_UI_FIXTURE_DIRECTORY").is_some();
        let sender_mode = std::env::var("ZALO_UI_FIXTURE_SENDERS").ok();
        let info_mode = std::env::var_os("ZALO_UI_FIXTURE_INFO").is_some();
        let album_scene = std::env::var("ZALO_UI_FIXTURE_ALBUM").ok();
        let voice_scene = std::env::var("ZALO_UI_FIXTURE_VOICE").ok();
        let media_mode = std::env::var("ZALO_UI_FIXTURE_MEDIA").ok();
        let group_create = std::env::var("ZALO_UI_FIXTURE_GROUP_CREATE").ok();
        let file_batch = std::env::var("ZALO_UI_FIXTURE_FILE_BATCH").ok();
        let poll_create = std::env::var_os("ZALO_UI_FIXTURE_POLL_CREATE").is_some();
        let poll_details = matches!(
            media_mode.as_deref(),
            Some(
                "poll-detail"
                    | "poll-hidden"
                    | "poll-vote"
                    | "poll-vote-multi"
                    | "poll-vote-edit"
                    | "poll-vote-withdraw"
                    | "poll-vote-unknown"
            )
        );
        let attention_scene = std::env::var("ZALO_UI_FIXTURE_ATTENTION").ok();
        let forward_scene = std::env::var("ZALO_UI_FIXTURE_FORWARD").ok();
        let recall_scene = std::env::var("ZALO_UI_FIXTURE_RECALL").ok();
        let delete_scene = std::env::var("ZALO_UI_FIXTURE_DELETE").ok();
        let group_scene = std::env::var("ZALO_UI_FIXTURE_GROUP").ok();
        let cached = file_batch.is_some()
            || album_scene.is_some()
            || voice_scene.is_some()
            || media_mode.is_some()
            || group_create.is_some()
            || poll_create
            || forward_scene.is_some()
            || recall_scene.is_some()
            || delete_scene.is_some()
            || group_scene.is_some()
            || attention_scene.is_some()
            || interactions_scene.is_some()
            || sticker
            || directory
            || sender_mode.is_some()
            || std::env::var_os("ZALO_UI_FIXTURE_CACHED").is_some();
        let root = Arc::new(std::sync::Mutex::new(None));
        let cleanup = root.clone();
        eframe::run_native(
            "Zalo Native · Offline UI fixture",
            eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default()
                    .with_inner_size([width, if width < 940.0 { 480.0 } else { 780.0 }])
                    .with_min_inner_size([640.0, 480.0]),
                event_loop_builder: Some(Box::new(|builder| {
                    builder.with_any_thread(true);
                })),
                ..Default::default()
            },
            Box::new(move |cc| {
                if let Ok(mode) = std::env::var("ZALO_UI_FIXTURE_LOGIN") {
                    let path = std::env::temp_dir().join(format!(
                        "native-startup-gui-{}",
                        crate::domain::local_message_id().unwrap()
                    ));
                    let profile = Profile::at_root(&path, "fixture")?;
                    *root.lock().unwrap() = Some(path);
                    return NativeApp::new_live_with_factory(
                        cc,
                        profile,
                        None,
                        move |profile, _, repaint| {
                            LoginController::startup_fixture(profile, repaint, &mode)
                        },
                    )
                    .map(|mut app| {
                        fixture_theme(&mut app, &cc.egui_ctx);
                        Box::new(MeasuredFixture {
                            app,
                            geometry: None,
                            grab: Default::default(),
                            menu_opened: false,
                            mention_scene: false,
                            mention_caret_seeded: false,
                        }) as Box<dyn eframe::App>
                    })
                    .map_err(Into::into);
                }
                let (mut app, path) = fixture(&cc.egui_ctx);
                *root.lock().unwrap() = Some(path.clone());
                if file_batch.is_some() || online
                    || album_scene.is_some()
                    || voice_scene.is_some()
                    || poll_details
                    || group_create.is_some()
                    || poll_create
                    || forward_scene.is_some()
                    || recall_scene.is_some()
                    || delete_scene.is_some()
                    || group_scene.is_some()
                    || interactions_scene.is_some()
                {
                    app.live.as_mut().unwrap().connection = LiveConnection::Online;
                    // Synthetic visual state only; no production authentication claim.
                    app.fixture_connection = Some(LiveConnection::Online);
                }
                if cached {
                    let messages: Vec<_> = [
                        ("d:22", "22", "Tin nhắn kiểm thử đã lưu"),
                        ("d:33", "33", "Hội thoại kiểm thử thứ hai"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (thread, sender, text))| crate::domain::Message {
                        mentions: Vec::new(),
                        reply_blocked: false,
                        expires_at_ms: None,
                        recalled: false,
                        source_client_id: None,
                        quote: None,
                        sticker: None,
                        media: None,
                        account_id: "11".into(),
                        thread_id: thread.into(),
                        id: format!("fixture-{}", i + 1),
                        sender: sender.into(),
                        text: text.into(),
                        sent_at_ms: 1700000000000 + i as i64,
                    })
                    .collect();
                    let mut store = crate::store::MessageStore::open(
                        &app._profile.paths.data_dir.join("messages.sqlite"),
                    )
                    .unwrap();
                    store.insert_batch(&messages).unwrap();
                    app.model.conversations = messages
                        .iter()
                        .map(|m| Conversation {
                            id: m.thread_id.clone(),
                            title: m.sender.clone(),
                            last_message_at_ms: m.sent_at_ms,
                            last_text: m.text.clone(),
                            last_sender: m.sender.clone(),
                            group_left: false,
                        })
                        .collect();
                    app.model.selected = Some("d:22".into());
                    app.model.messages = vec![messages[0].clone()];
                    app.drafts.select("d:22").unwrap();
                    app.drafts.active.text = "Bản nháp ngoại tuyến".into();
                }
                if let Some(mode) = &file_batch {
                    let files = [
                        "Ghi chú.txt",
                        "Bản thiết kế giao diện với tên tiếng Việt rất dài để kiểm tra giới hạn.pdf",
                        "Tài liệu nhóm.zip",
                    ]
                    .into_iter()
                    .map(|name| {
                        let file = path.join(name);
                        std::fs::write(&file, [7u8; 1024]).unwrap();
                        crate::domain::Attachment::inspect(&file).unwrap()
                    })
                    .collect();
                    let state = app.live.as_mut().unwrap();
                    let account = state.account.as_ref().unwrap().id.clone();
                    state.file_batches.fixture(
                        &account, state.login.generation(), "d:22", files, mode,
                    );
                    state.uploads.available = true;
                }
                if let Some(mode) = &group_create {
                    let state = app.live.as_mut().unwrap();
                    let scope = super::super::group_create::scope(state).unwrap();
                    state.group_create.fixture(&cc.egui_ctx, scope, mode);
                }
                if poll_create {
                    let thread = "g:22";
                    app.model.conversations[0].id = thread.into();
                    app.model.conversations[0].title = "Nhóm lập kế hoạch".into();
                    app.model.messages[0].thread_id = thread.into();
                    app.model.selected = Some(thread.into());
                    app.drafts.select(thread).unwrap();
                    app.drafts.active.text = "Bản nháp của cuộc trò chuyện".into();
                    let scope = app.group_pin_scope(app.live.as_ref().unwrap()).unwrap();
                    let state = app.live.as_mut().unwrap();
                    state.poll_create.fixture(scope, &cc.egui_ctx);
                }
                match interactions_scene.as_deref() {
                    Some(
                        "stickers" | "stickers-search" | "sticker-packs" | "sticker-pack-detail",
                    ) => {
                        let state = app.live.as_mut().unwrap();
                        state.sticker_fixture = true;
                        state.sticker_fixture_open = true;
                        match interactions_scene.as_deref() {
                            Some("stickers-search") => state.sticker_send.fixture_catalog(),
                            Some("sticker-packs") => state.sticker_send.fixture_packs(false),
                            Some("sticker-pack-detail") => state.sticker_send.fixture_packs(true),
                            _ => {}
                        }
                        super::super::sticker_picker::fixture_thumbnails(
                            &mut state.stickers,
                            &cc.egui_ctx,
                        );
                    }
                    Some("reaction-menu" | "reactions") => {
                        let message = &mut app.model.messages[0];
                        message.id = "901".into();
                        message.source_client_id = Some("1901".into());
                        message.text = "Mình đã xem bản thiết kế mới.".into();
                        let mut outgoing = message.clone();
                        outgoing.id = "902".into();
                        outgoing.source_client_id = Some("1902".into());
                        outgoing.sender = "11".into();
                        outgoing.text = "Cảm ơn bạn, mình cập nhật ngay.".into();
                        outgoing.sent_at_ms += 3000;
                        app.model.messages.push(outgoing);
                        let scope = app.reaction_scope().unwrap();
                        app.live.as_mut().unwrap().reactions.seed(scope, "902");
                    }
                    Some("message-selection") => {
                        let first = &mut app.model.messages[0];
                        first.text = "Mình đã cập nhật lịch họp.".into();
                        let mut next = first.clone();
                        next.id = "fixture-selection-2".into();
                        next.sender = "11".into();
                        next.text = "Cảm ơn bạn, mình kiểm tra ngay.".into();
                        next.sent_at_ms += 1000;
                        app.model.messages.push(next);
                        let mut last = app.model.messages[0].clone();
                        last.id = "fixture-selection-3".into();
                        last.text = "Hẹn gặp bạn chiều nay.".into();
                        last.sent_at_ms += 2000;
                        app.model.messages.push(last);
                        app.start_message_selection("fixture-1");
                    }
                    Some("mentions" | "mention-all") => {
                        let group = "g:44";
                        app.model.conversations[0].id = group.into();
                        app.model.conversations[0].title = "Nhóm kiểm thử nhắc tên".into();
                        app.model.messages[0].thread_id = group.into();
                        app.model.messages[0].text =
                            "Chào @Tài khoản thử, nhóm mình xem bản thiết kế chiều nay nhé.".into();
                        app.model.messages[0].mentions = vec![crate::domain::mention::Mention {
                            uid: "11".into(),
                            pos: 5,
                            len: "@Tài khoản thử".encode_utf16().count() as u32,
                        }];
                        app.model.selected = Some(group.into());
                        app.drafts.select(group).unwrap();
                        let everyone = interactions_scene.as_deref() == Some("mention-all");
                        app.drafts.active.text = if everyone {
                            "Chào @all"
                        } else {
                            "Chào @nguy"
                        }
                        .into();
                        app.focus_composer = true;
                        let auth = app.auth_generation();
                        let state = app.live.as_mut().unwrap();
                        let scope = super::super::group_members::Scope {
                            account: "11".into(),
                            auth,
                            thread: group.into(),
                            generation: app.model.generation,
                            privacy_revision: state.privacy.revision,
                        };
                        if everyone {
                            state.mention_picker.fixture_everyone(scope);
                        } else {
                            state.mention_picker.fixture(scope);
                        }
                    }
                    Some("group-pins" | "group-pin-menu") => {
                        use crate::app::live::{GroupPinEntry, GroupPinSnapshot};
                        let group = "g:44";
                        app.model.conversations[0].id = group.into();
                        app.model.conversations[0].title = "Nhóm lên kế hoạch".into();
                        let message = &mut app.model.messages[0];
                        message.thread_id = group.into();
                        message.id = "901".into();
                        message.source_client_id = Some("1901".into());
                        message.text = "Lịch họp nhóm vào 14 giờ thứ Sáu.".into();
                        let hit = crate::domain::MessageHit {
                            message_id: message.id.clone(),
                            sender: message.sender.clone(),
                            sent_at_ms: message.sent_at_ms,
                            snippet: message.text.clone(),
                            highlight: (0, 0),
                            jump: None,
                        };
                        app.model.selected = Some(group.into());
                        app.drafts.select(group).unwrap();
                        app.drafts.active.text = "Nhớ gửi lịch cho mọi người".into();
                        if interactions_scene.as_deref() == Some("group-pins") {
                            app.conversation_details = Some(("11".into(), group.into()));
                        }
                        let state = app.live.as_ref().unwrap();
                        let scope = app.group_pin_scope(state).unwrap();
                        app.live.as_mut().unwrap().group_pins.fixture(
                            scope,
                            GroupPinSnapshot {
                                can_mutate: true,
                                entries: vec![
                                    GroupPinEntry {
                                        message_id: hit.message_id.clone(),
                                        hit: Some(hit),
                                    },
                                    GroupPinEntry {
                                        message_id: "902".into(),
                                        hit: None,
                                    },
                                ],
                                unresolved: Vec::new(),
                            },
                        );
                    }
                    Some("remote-history" | "remote-history-saved" | "remote-history-offline") => {
                        let group = "g:44";
                        app.model.conversations[0].id = group.into();
                        app.model.conversations[0].title = "Nhóm kiểm thử lịch sử".into();
                        app.model.messages[0].thread_id = group.into();
                        app.model.messages[0].id = "901".into();
                        app.model.messages[0].text = "Tin cũ nhất hiện có trên máy.".into();
                        app.model.selected = Some(group.into());
                        app.drafts.select(group).unwrap();
                        app.drafts.active.text = "Bản nháp giữ nguyên khi tải lịch sử".into();
                        app.fixture_remote_history(
                            interactions_scene.as_deref() == Some("remote-history-saved"),
                        );
                        if interactions_scene.as_deref() == Some("remote-history-offline") {
                            app.fixture_connection = Some(LiveConnection::Offline);
                        }
                    }
                    _ => {}
                }
                if let Some(scene) = attention_scene.as_deref() {
                    let mut outgoing = app.model.messages[0].clone();
                    outgoing.id = "902".into();
                    outgoing.sender = "11".into();
                    outgoing.text = "Mình đã gửi bản kiểm thử.".into();
                    outgoing.sent_at_ms += 6000;
                    app.model.messages.push(outgoing);
                    app.model.conversations[0].title = "Nguyễn Minh".into();
                    app.model.conversations[1].title = "Đặng Hà".into();
                    app.compact_list = scene == "filter" || scene == "list";
                    let state = app.live.as_mut().unwrap();
                    state
                        .attention
                        .fixture(&app.model, state.login.generation(), scene);
                }
                if let Some(scene) = forward_scene.as_deref() {
                    app.model.messages[0].id = "901".into();
                    app.model.messages[0].source_client_id = Some("900".into());
                    if super::super::forward::photo_fixture_state(scene).is_some() {
                        let message = &mut app.model.messages[0];
                        message.media = Some(crate::domain::MediaDescriptor::Photo(crate::domain::PhotoDescriptor {
                            title: "Ảnh minh họa tổng hợp".into(),
                            caption: "Bản thiết kế giao diện để trao đổi với nhóm, giữ nguyên bản nháp đang soạn".into(),
                            thumbnail_url: Some("https://photo-talk.zadn.vn/fixture.jpg".into()),
                            original_url: Some("https://photo-talk.zadn.vn/fixture.jpg".into()),
                            width: Some(128), height: Some(96), album: None,
                        }));
                        message.text = "Ảnh minh họa tổng hợp".into();
                        message.reply_blocked = true;
                        assert!(message.photo_forward_candidate());
                        let key = crate::app::media::MediaKey { account_id: message.account_id.clone(), thread_id: message.thread_id.clone(), message_id: message.id.clone(), url: "https://photo-talk.zadn.vn/fixture.jpg".into() };
                        let pixels = (0..128 * 96).flat_map(|index| if (index / 128 / 16 + index % 128 / 16) % 2 == 0 { [38, 112, 210, 255] } else { [208, 228, 250, 255] }).collect();
                        app.live.as_mut().unwrap().media.seed(&cc.egui_ctx, key, app.model.generation, 128, 96, pixels);
                    }
                    if super::super::forward::file_fixture_state(scene).is_some() {
                        let message = &mut app.model.messages[0];
                        message.media = Some(crate::domain::MediaDescriptor::File(crate::domain::FileDescriptor {
                            title: "Bản thiết kế giao diện và kế hoạch kiểm thử với tên tệp tiếng Việt rất dài.txt".into(),
                            size_bytes: Some(1024 * 1024), extension: "txt".into(),
                            url: Some("https://synthetic.zdn.vn/source-file".into()), is_folder: false, encrypted: false,
                        }));
                        message.text = "Tệp tổng hợp".into();
                        message.reply_blocked = true;
                        assert!(message.file_forward_candidate());
                    }
                    if scene == "group-source" {
                        let group = "g:70";
                        app.model.selected = Some(group.into());
                        app.model.conversations[0].id = group.into();
                        app.model.conversations[0].title = "Nhóm kiểm thử chuyển tiếp".into();
                        app.model.messages[0].thread_id = group.into();
                        app.drafts.select(group).unwrap();
                        app.drafts.active.text = "Bản nháp đang nhập trong nhóm".into();
                    }
                    let state = app.live.as_mut().unwrap();
                    state.forwarding.fixture(
                        "11",
                        Some(state.login.generation()),
                        app.model.generation,
                        app.model.selected.as_deref().unwrap(),
                        scene,
                    );
                }
                if let Some(scene) = recall_scene.as_deref() {
                    let message = &mut app.model.messages[0];
                    message.id = "901".into();
                    message.sender = "11".into();
                    message.source_client_id = Some("900".into());
                    if scene.starts_with("group-") {
                        let group = "g:70";
                        app.model.selected = Some(group.into());
                        app.model.conversations[0].id = group.into();
                        app.model.conversations[0].title = "Nhóm kiểm thử thu hồi".into();
                        message.thread_id = group.into();
                        app.drafts.select(group).unwrap();
                        app.drafts.active.text = "Bản nháp cần giữ".into();
                    }
                    if scene.contains("photo") {
                        use crate::domain::{
                            MediaDescriptor, MediaKind, PhotoAlbumMember, PhotoDescriptor,
                        };

                        let url = "https://f12-zpcloud.zdn.vn/synthetic-recall.jpg";
                        message.text = MediaKind::Photo.legacy_placeholder().into();
                        message.media = Some(MediaDescriptor::Photo(PhotoDescriptor {
                            title: String::new(),
                            caption: "Ảnh thứ hai trong album mẫu".into(),
                            thumbnail_url: Some(url.into()),
                            original_url: Some(url.into()),
                            width: Some(64),
                            height: Some(40),
                            album: PhotoAlbumMember::new(892, 1, 3),
                        }));
                        message.reply_blocked = true;
                        app.live.as_mut().unwrap().media.seed(
                            &cc.egui_ctx,
                            crate::app::media::MediaKey {
                                account_id: "11".into(),
                                thread_id: message.thread_id.clone(),
                                message_id: message.id.clone(),
                                url: url.into(),
                            },
                            app.model.generation,
                            64,
                            40,
                            [55, 112, 202, 255].repeat(64 * 40),
                        );
                    } else if scene.contains("file") {
                        use crate::domain::{FileDescriptor, MediaDescriptor, MediaKind};

                        message.text = MediaKind::File.legacy_placeholder().into();
                        message.media = Some(MediaDescriptor::File(FileDescriptor {
                            title: "Báo cáo kiểm thử.pdf".into(),
                            extension: "pdf".into(),
                            size_bytes: Some(16_384),
                            url: Some("https://f12-zfile.zdn.vn/synthetic-recall.pdf".into()),
                            encrypted: false,
                            is_folder: false,
                        }));
                        message.reply_blocked = true;
                    }
                    if scene.ends_with("recalled") {
                        message.recalled = true;
                        message.text = crate::domain::RECALLED_TEXT.into();
                        message.reply_blocked = true;
                        message.source_client_id = None;
                        message.media = None;
                        app.model.conversations[0].last_text = crate::domain::RECALLED_TEXT.into();
                        app.model.conversations[0].last_sender = "11".into();
                    } else {
                        let state = app.live.as_mut().unwrap();
                        state.recall.fixture(
                            Some(state.login.generation()),
                            app.model.generation,
                            scene,
                        );
                    }
                }
                if let Some(scene) = delete_scene.as_deref() {
                    let message = &mut app.model.messages[0];
                    message.id = "901".into();
                    message.source_client_id = Some("900".into());
                    app.drafts.active.text = "Bản nháp cần giữ".into();
                    let scope = app.message_menu_scope().unwrap();
                    app.live
                        .as_mut()
                        .unwrap()
                        .delete_for_me
                        .fixture(scope, scene);
                }
                if let Some(scene) = group_scene.as_deref() {
                    let group = "g:70";
                    app.model.conversations[0].id = group.into();
                    app.model.conversations[0].title = "Nhóm thiết kế sản phẩm".into();
                    app.model.conversations[0].group_left = scene == "left";
                    app.model.messages[0].thread_id = group.into();
                    app.model.selected = Some(group.into());
                    app.drafts.select(group).unwrap();
                    app.drafts.active.text = "Bản nháp được giữ lại".into();
                    app.conversation_details = Some(("11".into(), group.into()));
                    let state = app.live.as_mut().unwrap();
                    state.groups.fixture(
                        super::super::group_members::Scope {
                            account: "11".into(),
                            auth: Some(state.login.generation()),
                            thread: group.into(),
                            generation: app.model.generation,
                            privacy_revision: state.privacy.revision,
                        },
                        scene,
                    );
                    if scene == "left" {
                        app.conversation_details = None;
                    }
                }
                if sticker {
                    use crate::domain::{Message, StickerDescriptor, LEGACY_STICKER_PLACEHOLDER};
                    let descriptor = StickerDescriptor {
                        sticker_id: 1,
                        category_id: 0,
                        sticker_type: 7,
                    };
                    let unavailable = StickerDescriptor {
                        sticker_id: 1,
                        category_id: 10,
                        sticker_type: 3,
                    };
                    let mut pixels = vec![0u8; 130 * 130 * 4];
                    for y in 0..130i32 {
                        for x in 0..130i32 {
                            let r = (x - 65).pow(2) + (y - 65).pow(2);
                            if r <= 58i32.pow(2) {
                                let eyes = (x - 45).pow(2) + (y - 52).pow(2) < 25
                                    || (x - 85).pow(2) + (y - 52).pow(2) < 25;
                                let mouth = y > 72
                                    && y < 91
                                    && ((x - 65).pow(2) + (y - 60).pow(2)) > 760
                                    && ((x - 65).pow(2) + (y - 60).pow(2)) < 1000;
                                let color = if eyes || mouth {
                                    [8, 27, 58, 255]
                                } else {
                                    [255, 210, 70, 255]
                                };
                                pixels[((y * 130 + x) * 4) as usize
                                    ..((y * 130 + x) * 4 + 4) as usize]
                                    .copy_from_slice(&color);
                            }
                        }
                    }
                    let messages: Vec<_> = [descriptor, unavailable]
                        .into_iter()
                        .enumerate()
                        .map(|(i, sticker)| Message {
                            mentions: Vec::new(),
                            reply_blocked: false,
                            expires_at_ms: None,
                            recalled: false,
                            source_client_id: None,
                            quote: None,
                            account_id: "11".into(),
                            thread_id: "d:22".into(),
                            id: format!("fixture-sticker-{i}"),
                            sender: "22".into(),
                            text: LEGACY_STICKER_PLACEHOLDER.into(),
                            sticker: Some(sticker),
                            media: None,
                            sent_at_ms: 1700000010000 + i as i64,
                        })
                        .collect();
                    let mut store = crate::store::MessageStore::open(
                        &app._profile.paths.data_dir.join("messages.sqlite"),
                    )
                    .unwrap();
                    store.insert_batch(&messages).unwrap();
                    app.model.messages.extend(messages);
                    app.model.conversations = store.conversations("11", 200).unwrap();
                    let state = app.live.as_mut().unwrap();
                    let mut encoded = Vec::new();
                    {
                        let mut encoder = png::Encoder::new(&mut encoded, 130, 130);
                        encoder.set_color(png::ColorType::Rgba);
                        encoder.set_depth(png::BitDepth::Eight);
                        encoder
                            .write_header()
                            .unwrap()
                            .write_image_data(&pixels)
                            .unwrap();
                    }
                    let (width, height, decoded) =
                        crate::app::stickers::decode_fixture_png(&encoded).unwrap();
                    state.stickers.seed(
                        &cc.egui_ctx,
                        descriptor,
                        width,
                        height,
                        decoded.as_ref().clone(),
                    );
                    state.stickers.seed_failure(&cc.egui_ctx, unavailable);
                }
                if directory {
                    use crate::store::directory::{DirectoryBatch, DirectoryRecord};
                    let mut entries: Vec<_> = [
                        ("22", "Đặng Minh", false),
                        ("33", "Nguyễn Hà", false),
                        ("22", "Nhóm dự án Việt", true),
                    ]
                    .into_iter()
                    .map(|(id, name, is_group)| DirectoryRecord {
                        remote_id: id.into(),
                        is_group,
                        display_name: name.into(),
                        avatar_url: None,
                        is_friend: if is_group { None } else { Some(true) },
                        is_blocked: None,
                        member_count: if is_group { Some(3) } else { None },
                    })
                    .collect();
                    entries.extend((1001..=1105).map(|id| DirectoryRecord {
                        remote_id: id.to_string(),
                        is_group: false,
                        display_name: format!("Liên hệ kiểm thử {id}"),
                        avatar_url: None,
                        is_friend: Some(true),
                        is_blocked: None,
                        member_count: None,
                    }));
                    let mut store = crate::store::MessageStore::open(
                        &app._profile.paths.data_dir.join("messages.sqlite"),
                    )
                    .unwrap();
                    store
                        .apply_directory_batch(&DirectoryBatch {
                            message_info: Vec::new(),
                            message_media: Vec::new(),
                            message_quotes: Vec::new(),
                            account_id: "11".into(),
                            entries,
                            messages: vec![],
                            observed_at_ms: 1700000000100,
                        })
                        .unwrap();
                    app.model.conversations = store.conversations("11", 200).unwrap();
                    app.activate_directory(&cc.egui_ctx);
                }
                if let Some(mode) = sender_mode.as_deref() {
                    use crate::{
                        domain::Message,
                        store::directory::{DirectoryBatch, DirectoryRecord},
                    };
                    let thread = if mode == "group" { "g:90" } else { "d:22" };
                    let entries = [
                        ("22", "Đặng Minh".to_owned(), false),
                        ("33", "Nguyễn Thị Ánh Hồng ".repeat(12), false),
                        ("90", "Nhóm dự án kiểm thử".to_owned(), true),
                    ]
                    .into_iter()
                    .map(|(id, name, is_group)| DirectoryRecord {
                        remote_id: id.into(),
                        is_group,
                        display_name: name,
                        avatar_url: None,
                        is_friend: if is_group { None } else { Some(true) },
                        is_blocked: None,
                        member_count: if is_group { Some(4) } else { None },
                    })
                    .collect();
                    let messages: Vec<_> = if mode == "group" {
                        vec![
                            ("22", "Tin nhắn từ người đã có trong danh bạ"),
                            ("33", "Tên dài vẫn nằm trong bong bóng tin nhắn"),
                            ("44", "Người chưa có tên trong danh bạ"),
                        ]
                    } else {
                        vec![("22", "Tin nhắn trực tiếp hiển thị đúng tên liên hệ")]
                    }
                    .into_iter()
                    .enumerate()
                    .map(|(i, (sender, text))| Message {
                        mentions: Vec::new(),
                        reply_blocked: false,
                        expires_at_ms: None,
                        recalled: false,
                        source_client_id: None,
                        quote: None,
                        account_id: "11".into(),
                        thread_id: thread.into(),
                        id: format!("sender-fixture-{i}"),
                        sender: sender.into(),
                        text: text.into(),
                        sticker: None,
                        media: None,
                        sent_at_ms: 1700000000200 + i as i64,
                    })
                    .collect();
                    let mut store = crate::store::MessageStore::open(
                        &app._profile.paths.data_dir.join("messages.sqlite"),
                    )
                    .unwrap();
                    store
                        .apply_directory_batch(&DirectoryBatch {
                            message_info: Vec::new(),
                            message_media: Vec::new(),
                            message_quotes: Vec::new(),
                            account_id: "11".into(),
                            entries,
                            messages: vec![],
                            observed_at_ms: 1700000000300,
                        })
                        .unwrap();
                    store.insert_batch(&messages).unwrap();
                    app.model.conversations = store.conversations("11", 200).unwrap();
                    app.model.selected = Some(thread.into());
                    app.model.messages = messages;
                    app.drafts.select(thread).unwrap();
                    drop(store);
                    app.live
                        .as_mut()
                        .unwrap()
                        .ensure_worker(app._profile.clone());
                }
                if info_mode {
                    use crate::store::directory::{DirectoryBatch, DirectoryRecord};
                    let fixtures: serde_json::Value = serde_json::from_str(include_str!(
                        "../../tests/fixtures/messaging/info.json"
                    ))
                    .unwrap();
                    let case = fixtures["cases"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|case| case["name"] == "self_and_named_member")
                        .unwrap();
                    let payload = serde_json::json!({"error_code":0,"data":{"groupMsgs":[{
                        "uidFrom":"22","idTo":"90","msgId":"843","ts":"1700000000200",
                        "msgType":"webchat","content":case["content"]
                    }]}});
                    let incoming =
                        crate::protocol::messaging::incoming_messages("11", &payload).unwrap();
                    assert_eq!(incoming[0].message.text, case["text"].as_str().unwrap());
                    let messages: Vec<_> = incoming
                        .into_iter()
                        .map(|incoming| (incoming.message, incoming.client_id, incoming.info))
                        .collect();
                    let entries = [
                        ("22", "Đặng Minh", false),
                        ("90", "Nhóm kiểm thử thông báo", true),
                    ]
                    .into_iter()
                    .map(|(id, name, is_group)| DirectoryRecord {
                        remote_id: id.into(),
                        is_group,
                        display_name: name.into(),
                        avatar_url: None,
                        is_friend: if is_group { None } else { Some(true) },
                        is_blocked: None,
                        member_count: if is_group { Some(4) } else { None },
                    })
                    .collect();
                    let mut store = crate::store::MessageStore::open(
                        &app._profile.paths.data_dir.join("messages.sqlite"),
                    )
                    .unwrap();
                    store
                        .apply_directory_batch(&DirectoryBatch {
                            message_info: Vec::new(),
                            message_media: Vec::new(),
                            message_quotes: Vec::new(),
                            account_id: "11".into(),
                            entries,
                            messages: vec![],
                            observed_at_ms: 1700000000300,
                        })
                        .unwrap();
                    store
                        .receive_batch_with_info("11", &messages, Some(("511_1", "100")))
                        .unwrap();
                    let retained = store.message_info("11", "g:90", "843").unwrap().unwrap();
                    assert_eq!(
                        serde_json::from_str::<serde_json::Value>(retained.as_json()).unwrap(),
                        case["content"]
                    );
                    app.model.conversations = store.conversations("11", 200).unwrap();
                    app.model.selected = Some("g:90".into());
                    app.model.messages = store.page("11", "g:90", None, 50).unwrap();
                    app.drafts.select("g:90").unwrap();
                    drop(store);
                    app.live
                        .as_mut()
                        .unwrap()
                        .ensure_worker(app._profile.clone());
                }
                if let Some(mode) = media_mode.as_deref() {
                    fixture_media(&mut app, &cc.egui_ctx, mode);
                }
                if std::env::var_os("ZALO_UI_FIXTURE_AVATARS").is_some() {
                    fixture_avatars(&mut app, &cc.egui_ctx);
                }
                if std::env::var_os("ZALO_UI_FIXTURE_REPLY").is_some() {
                    use crate::domain::{Message, MessageQuote};
                    let original = Message {
                        mentions: Vec::new(),
                        reply_blocked: false,
                        expires_at_ms: None,
                        recalled: false,
                        account_id: "11".into(),
                        thread_id: "d:22".into(),
                        id: "89001".into(),
                        source_client_id: Some("99001".into()),
                        sender: "22".into(),
                        text:
                            "Chiều nay mình họp lúc 15 giờ nhé.\nMang theo bản thiết kế mới nhất."
                                .into(),
                        sticker: None,
                        media: None,
                        quote: None,
                        sent_at_ms: 1_700_000_000_000,
                    };
                    let quote = MessageQuote::from_message(&original).unwrap();
                    let messages = vec![
                        original.clone(),
                        Message {
                            mentions: Vec::new(),
                            reply_blocked: false,
                            expires_at_ms: None,
                            recalled: false,
                            account_id: "11".into(),
                            thread_id: "d:22".into(),
                            id: "89002".into(),
                            source_client_id: Some("99002".into()),
                            sender: "11".into(),
                            text: "Mình sẽ có mặt đúng giờ.".into(),
                            sticker: None,
                            media: None,
                            quote: Some(quote.clone()),
                            sent_at_ms: 1_700_000_060_000,
                        },
                        Message {
                            mentions: Vec::new(),
                            reply_blocked: false,
                            expires_at_ms: None,
                            recalled: false,
                            account_id: "11".into(),
                            thread_id: "d:22".into(),
                            id: "89003".into(),
                            source_client_id: Some("99003".into()),
                            sender: "22".into(),
                            text: "Cảm ơn bạn, hẹn gặp lại!".into(),
                            sticker: None,
                            media: None,
                            quote: Some(quote),
                            sent_at_ms: 1_700_000_120_000,
                        },
                    ];
                    let mut store = crate::store::MessageStore::open(
                        &app._profile.paths.data_dir.join("messages.sqlite"),
                    )
                    .unwrap();
                    store.insert_batch(&messages).unwrap();
                    app.model.conversations = vec![Conversation {
                        id: "d:22".into(),
                        title: "Đặng Minh · dữ liệu tổng hợp".into(),
                        last_message_at_ms: 1_700_000_120_000,
                        last_text: "Cảm ơn bạn, hẹn gặp lại!".into(),
                        last_sender: "22".into(),
                        group_left: false,
                    }];
                    app.model.selected = Some("d:22".into());
                    app.model.messages = store.page("11", "d:22", None, 50).unwrap();
                    app.drafts.select("d:22").unwrap();
                    app.drafts.active.text = "Tôi đã cập nhật bản thiết kế mới.".into();
                    app.drafts
                        .active
                        .set_reply(original.reply_reference().unwrap());
                }
                if let Some(scene) = &album_scene {
                    super::super::albums::tests::scene(&mut app, &cc.egui_ctx, scene);
                }
                if let Some(scene) = &voice_scene {
                    super::super::voice::tests::scene(&mut app, scene);
                }
                if let Ok(scene) = std::env::var("ZALO_UI_FIXTURE_PHOTO") {
                    use crate::app::live::{PhotoPreparationFailure, PhotoResolution};
                    let resolution = if matches!(scene.as_str(), "original" | "original-error") {
                        PhotoResolution::Original
                    } else {
                        PhotoResolution::Hd
                    };
                    let path = app._profile.paths.data_dir.join(
                        if resolution == PhotoResolution::Original {
                            "synthetic-preview.jpg"
                        } else {
                            "synthetic-preview.png"
                        },
                    );
                    let image = image::RgbImage::from_fn(640, 400, |x, y| {
                        image::Rgb([(x * 200 / 640) as u8, (y * 200 / 400) as u8, 140])
                    });
                    image.save(&path).unwrap();
                    let source = crate::domain::Attachment::inspect(&path).unwrap();
                    let photo = if scene == "original-error" {
                        Err(PhotoPreparationFailure::OriginalOrientation)
                    } else if resolution == PhotoResolution::Original {
                        crate::app::live::runtime::photo::prepare_fixture_with_resolution(
                            &app._profile,
                            &source,
                            "11",
                            "d:22",
                            resolution,
                        )
                    } else {
                        crate::app::live::runtime::photo::prepare_fixture(
                            &app._profile,
                            &source,
                            "11",
                            "d:22",
                        )
                    };
                    app.model.selected = Some("d:22".into());
                    app.drafts.select("d:22").unwrap();
                    app.drafts.active.clear_reply();
                    app.drafts.active.text = "Chú thích ảnh tổng hợp được giữ lại.".into();
                    let mut request = 0;
                    app.drafts
                        .active
                        .prepare_live_photo_with_resolution(
                            app.model.generation,
                            "d:22".into(),
                            source,
                            resolution,
                            |command| {
                                if let LiveCommand::PreparePhoto { request_id, .. } = command {
                                    request = request_id;
                                }
                                Ok(())
                            },
                        )
                        .unwrap();
                    let event = LiveEvent::PhotoPrepared {
                        account_id: "11".into(),
                        generation: app.model.generation,
                        thread: "d:22".into(),
                        request_id: request,
                        result: photo,
                    };
                    app.drafts.apply_live(&event, "11");
                    let uploads = &mut app.live.as_mut().unwrap().uploads;
                    uploads.photo_available = true;
                    uploads.photo_original_available = resolution == PhotoResolution::Original;
                    if let Ok(mode) = std::env::var("ZALO_UI_FIXTURE_PHOTO_UPLOAD") {
                        use crate::app::live::{FileTransferPhase, TransferKind};
                        let prepared = app.drafts.active.photo().unwrap().clone();
                        let mut upload_request = 0;
                        app.drafts
                            .active
                            .send_live_photo(app.model.generation, "d:22".into(), |command| {
                                if let LiveCommand::SendPhoto { request_id, .. } = command {
                                    upload_request = request_id;
                                }
                                Ok(())
                            })
                            .unwrap();
                        let phase = match mode.as_str() {
                            "waiting" => FileTransferPhase::WaitingForResource,
                            "finalizing" => FileTransferPhase::Finalizing,
                            "failed" => FileTransferPhase::Failed,
                            "unknown" => FileTransferPhase::Unknown,
                            _ => FileTransferPhase::Uploading,
                        };
                        let event = LiveEvent::FileTransfer {
                            kind: TransferKind::Photo,
                            account_id: "11".into(),
                            thread: "d:22".into(),
                            request_id: upload_request,
                            phase,
                            uploaded: prepared.size_bytes() / 2,
                            total: prepared.size_bytes(),
                            message: None,
                        };
                        let state = app.live.as_mut().unwrap();
                        state
                            .uploads
                            .submitted_photo("d:22", upload_request, prepared);
                        state.uploads.observe(&event);
                        app.drafts.apply_live(&event, "11");
                    }
                }
                if let Ok(mode) = std::env::var("ZALO_UI_FIXTURE_FILE_UPLOAD") {
                    use crate::{
                        app::live::FileTransferPhase,
                        domain::{Attachment, FileDescriptor, MediaDescriptor, Message},
                    };
                    let path = app._profile.paths.data_dir.join("Bao-cao-tong-hop.pdf");
                    std::fs::write(&path, vec![7u8; 24_576]).unwrap();
                    let attachment = Attachment::inspect(&path).unwrap();
                    app.model.selected = Some("d:22".into());
                    let file_message = Message {
                        account_id: "11".into(),
                        thread_id: "d:22".into(),
                        id: "98101".into(),
                        sender: "22".into(),
                        source_client_id: None,
                        quote: None,
                        mentions: Vec::new(),
                        reply_blocked: true,
                        expires_at_ms: None,
                        recalled: false,
                        sticker: None,
                        text: "Báo cáo.pdf".into(),
                        sent_at_ms: 1_700_000_000_000,
                        media: Some(MediaDescriptor::File(FileDescriptor {
                            title: "Báo cáo.pdf".into(),
                            extension: "pdf".into(),
                            size_bytes: Some(24_576),
                            url: None,
                            encrypted: false,
                            is_folder: false,
                        })),
                    };
                    app.model.messages = vec![
                        file_message.clone(),
                        Message {
                            id: "98102".into(),
                            sender: "11".into(),
                            sent_at_ms: 1_700_000_030_000,
                            ..file_message
                        },
                    ];
                    app.model.conversations = vec![Conversation {
                        id: "d:22".into(),
                        title: "Nhóm kiểm thử tệp · dữ liệu tổng hợp".into(),
                        last_message_at_ms: 1_700_000_030_000,
                        last_text: "Báo cáo.pdf".into(),
                        last_sender: "11".into(),
                        group_left: false,
                    }];
                    app.drafts.select("d:22").unwrap();
                    app.drafts.active.clear_reply();
                    app.drafts.active.text = "Nội dung này được giữ lại để gửi riêng.".into();
                    app.drafts.active.set_attachment(attachment.clone());
                    app.drafts
                        .active
                        .send_live_file(1, "d:22".into(), |_| Ok(()))
                        .unwrap();
                    let phase = match mode.as_str() {
                        "waiting" => FileTransferPhase::WaitingForResource,
                        "finalizing" => FileTransferPhase::Finalizing,
                        "failed" => FileTransferPhase::Failed,
                        "unknown" => FileTransferPhase::Unknown,
                        _ => FileTransferPhase::Uploading,
                    };
                    let event = LiveEvent::FileTransfer {
                        kind: crate::app::live::TransferKind::File,
                        account_id: "11".into(),
                        thread: "d:22".into(),
                        request_id: 1,
                        phase,
                        uploaded: attachment.size_bytes / 2,
                        total: attachment.size_bytes,
                        message: None,
                    };
                    let state = app.live.as_mut().unwrap();
                    state.uploads.available = true;
                    state.uploads.submitted("d:22", 1, attachment);
                    state.uploads.observe(&event);
                    app.drafts.apply_live(&event, "11");
                }
                if media_mode.as_deref() == Some("files")
                    || media_mode.as_deref() == Some("poll-vote-multi")
                    || media_mode.as_deref() == Some("poll-vote-edit")
                    || media_mode.as_deref() == Some("poll-vote-withdraw")
                    || forward_scene.is_some()
                    || recall_scene.is_some()
                    || delete_scene.is_some()
                    || group_scene.is_some()
                    || matches!(
                        interactions_scene.as_deref(),
                        Some("remote-history" | "remote-history-saved" | "remote-history-offline")
                    )
                    || album_scene.is_some()
                    || voice_scene.is_some()
                    || std::env::var_os("ZALO_UI_FIXTURE_AVATARS").is_some()
                {
                    fixture_content_worker(&mut app, &cc.egui_ctx);
                }
                fixture_theme(&mut app, &cc.egui_ctx);
                if let Ok(modal) = std::env::var("ZALO_UI_FIXTURE_MODAL") {
                    match modal.as_str() {
                        "open" => app.live.as_mut().unwrap().open_dialog = true,
                        "logout" => app.live.as_mut().unwrap().logout_dialog = true,
                        "info" => app.details = true,
                        "review" => {
                            let thread = app
                                .model
                                .selected
                                .as_deref()
                                .expect("cached fixture thread");
                            app.drafts.active.text = "Bản nháp tổng hợp cần được giữ nguyên".into();
                            let state = app.live.as_mut().unwrap();
                            state.delivery.submitted(thread, 7, &app.drafts.active.text);
                            state.delivery.failed(thread, 7, false);
                            state.review_dialog = true;
                        }
                        _ => panic!("Unknown synthetic modal fixture"),
                    }
                }
                Ok(Box::new(MeasuredFixture {
                    app,
                    geometry: None,
                    grab: Default::default(),
                    menu_opened: false,
                    mention_scene: matches!(
                        interactions_scene.as_deref(),
                        Some("mentions" | "mention-all")
                    ),
                    mention_caret_seeded: false,
                }))
            }),
        )
        .unwrap();
        if let Some(path) = cleanup.lock().unwrap().take() {
            let _ = std::fs::remove_dir_all(path);
        };
    }

    fn fixture_media(app: &mut NativeApp, ctx: &egui::Context, mode: &str) {
        use crate::domain::{MediaDescriptor, MediaKind, MediaMessageContent, Message};
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/messaging/media.json"))
                .unwrap();
        let content = |name: &str| {
            cases["cases"]
                .as_array()
                .unwrap()
                .iter()
                .find(|case| case["name"] == name)
                .unwrap()["content"]
                .clone()
        };
        let sources = match mode {
            "webcontent" => vec![(MediaKind::WebContent, content("webcontent_object"), false)],
            "recommended" => vec![(
                MediaKind::Recommended,
                serde_json::json!({
                    "action":"recommened.link",
                    "title":"Tài liệu chuẩn bị cho buổi họp nhóm",
                    "description":"Bản chia sẻ kiểm thử với nội dung tiếng Việt dài, xuống dòng trong cửa sổ nhỏ.",
                    "thumb":"https://f12-zpcloud.zdn.vn/synthetic-shared.jpg",
                    "href":"https://example.invalid/shared"
                }),
                false,
            )],
            "poll" | "poll-detail" | "poll-hidden" | "poll-vote" | "poll-vote-multi"
            | "poll-vote-edit" | "poll-vote-withdraw" | "poll-vote-unknown" => vec![(
                MediaKind::Poll,
                serde_json::json!({"params":{
                    "msg":{"vi":"Đã tạo bình chọn mới cho nhóm"},
                    "question":"Mọi người muốn tổ chức buổi trao đổi kế hoạch vào thời gian nào trong tuần tới?",
                    "isAnonymous":true,
                    "pollId":7601
                }}),
                false,
            )],
            "opaque" => vec![(
                MediaKind::WebContent,
                serde_json::json!({"params":{"item":{"bundle_data":"{\"remote\":true}"}}}),
                false,
            )],
            "failure" => vec![(MediaKind::Photo, content("photo_object"), true)],
            "files" => vec![
                (
                    MediaKind::File,
                    serde_json::json!({"title":"Báo cáo kế hoạch triển khai tháng mười một và kiểm tra giao diện.pdf", "params":{"fileSize":12_345_678,"fileExt":"pdf"}, "href":"https://f12-zpcloud.zdn.vn/synthetic-report.pdf"}),
                    false,
                ),
                (
                    MediaKind::File,
                    serde_json::json!({"title":"Tài liệu chưa có liên kết.docx", "params":{"fileSize":2048,"fileExt":"docx"}}),
                    false,
                ),
                (
                    MediaKind::File,
                    serde_json::json!({"title":"Tệp mã hóa.zip", "params":{"fileSize":4096,"fileExt":"zip"}, "href":"https://f12-zpcloud.zdn.vn/synthetic-secure.zip", "secureKey":"synthetic-key"}),
                    false,
                ),
            ],
            "mixed" => vec![
                (MediaKind::Photo, content("photo_object"), false),
                (MediaKind::WebContent, content("webcontent_object"), false),
            ],
            _ => vec![(MediaKind::Photo, content("photo_object"), false)],
        };
        let thread = if matches!(
            mode,
            "poll"
                | "poll-detail"
                | "poll-hidden"
                | "poll-vote"
                | "poll-vote-multi"
                | "poll-vote-edit"
                | "poll-vote-withdraw"
                | "poll-vote-unknown"
                | "files"
        ) {
            "g:90"
        } else {
            "d:22"
        };
        let records: Vec<_> = sources
            .into_iter()
            .enumerate()
            .map(|(i, (kind, source, failed))| {
                let content = MediaMessageContent::new(kind, &source).unwrap();
                let message = Message {
                    mentions: Vec::new(),
                    reply_blocked: false,
                    expires_at_ms: None,
                    recalled: false,
                    source_client_id: None,
                    quote: None,
                    account_id: "11".into(),
                    thread_id: thread.into(),
                    id: format!("fixture-media-{i}"),
                    sender: "22".into(),
                    text: kind.legacy_placeholder().into(),
                    sent_at_ms: 1700000000500 + i as i64,
                    sticker: None,
                    media: Some(content.descriptor().clone()),
                };
                (message, content, failed)
            })
            .collect();
        let mut store =
            crate::store::MessageStore::open(&app._profile.paths.data_dir.join("messages.sqlite"))
                .unwrap();
        let mut messages: Vec<_> = records
            .iter()
            .map(|(m, content, _)| (m.clone(), None, None, Some(content.clone())))
            .collect();
        if mode == "files" {
            messages.push((
                Message {
                    mentions: Vec::new(),
                    reply_blocked: false,
                    expires_at_ms: None,
                    recalled: false,
                    source_client_id: None,
                    quote: None,
                    account_id: "11".into(),
                    thread_id: thread.into(),
                    id: "fixture-short-own".into(),
                    sender: "11".into(),
                    text: "Đã rõ.".into(),
                    sent_at_ms: 1700000000600,
                    sticker: None,
                    media: None,
                },
                None,
                None,
                None,
            ));
        }
        store
            .receive_batch_with_media("11", &messages, None)
            .unwrap();
        app.model.conversations = store.conversations("11", 200).unwrap();
        app.model.selected = Some(thread.into());
        app.model.messages = store.page("11", thread, None, 50).unwrap();
        app.drafts.select(thread).unwrap();
        app.compact_list = false;
        if matches!(
            mode,
            "poll-detail"
                | "poll-hidden"
                | "poll-vote"
                | "poll-vote-multi"
                | "poll-vote-edit"
                | "poll-vote-withdraw"
                | "poll-vote-unknown"
        ) {
            use crate::domain::poll::{PollDetails, PollOption};
            let group = app
                .model
                .conversations
                .iter_mut()
                .find(|c| c.id == thread)
                .unwrap();
            group.title = "Lịch họp nhóm · dữ liệu tổng hợp".into();
            let scope = super::super::group_members::Scope {
                account: "11".into(),
                auth: app.auth_generation(),
                thread: thread.into(),
                generation: app.model.generation,
                privacy_revision: super::super::privacy::Privacy::fixture_ready().revision,
            };
            let counts_visible = mode == "poll-detail";
            let editable = matches!(mode, "poll-vote-edit" | "poll-vote-withdraw");
            let close_scene = (mode == "poll-vote-multi")
                .then(|| std::env::var("ZALO_UI_FIXTURE_POLL_CLOSE").ok())
                .flatten();
            let results_withheld = matches!(mode, "poll-vote" | "poll-vote-multi")
                && std::env::var_os("ZALO_UI_FIXTURE_POLL_HIDE_RESULTS").is_some();
            let options = [
                ("Sáng thứ Hai", 2),
                (
                    "Chiều thứ Tư sau cuộc họp triển khai và tổng kết định kỳ",
                    5,
                ),
                ("Sáng thứ Sáu", 0),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (text, votes))| PollOption {
                option_id: index as u64 + 1,
                text: text.into(),
                votes: (counts_visible || editable).then_some(votes),
                voted: editable && index != 1,
            })
            .collect();
            let polls = &mut app.live.as_mut().unwrap().polls;
            polls.fixture(scope, &app.model.messages[0], PollDetails {
                question: "Mọi người muốn tổ chức buổi trao đổi kế hoạch vào thời gian nào trong tuần tới?".into(),
                options,
                closed: counts_visible,
                closes_at_ms: std::env::var_os("ZALO_UI_FIXTURE_POLL_DEADLINE")
                    .map(|_| 1_900_000_000_000),
                anonymous: true,
                results_withheld,
                allow_multi_choices: mode == "poll-vote-multi" || editable,
                can_vote: matches!(mode, "poll-vote" | "poll-vote-multi"),
                can_edit_vote: editable,
                can_close: close_scene.is_some(),
                close_pending: false,
                can_add_option: std::env::var_os("ZALO_UI_FIXTURE_POLL_ADD_OPTION").is_some(),
                option_add_pending: false,
                joined: Some(editable),
                vote_pending: mode == "poll-vote-unknown",
            });
            if std::env::var_os("ZALO_UI_FIXTURE_POLL_ADD_OPTION").is_some() {
                polls.fixture_option_editor();
            }
            match mode {
                "poll-vote" => polls.fixture_choices(&[1]),
                "poll-vote-multi" if close_scene.as_deref() == Some("confirm") => {
                    polls.fixture_close_confirmation();
                }
                "poll-vote-multi" if std::env::var_os("ZALO_UI_FIXTURE_POLL_REFRESH").is_some() => {
                    polls.fixture_refresh();
                }
                "poll-vote-multi" => polls.fixture_choices(&[1, 3]),
                "poll-vote-edit" => polls.fixture_edit(&[2, 3]),
                "poll-vote-withdraw" => polls.fixture_edit(&[]),
                _ => {}
            }
        }
        let (width, height, rgba) = std::thread::spawn(|| {
            crate::app::media::decode_fixture(include_bytes!(
                "../../tests/fixtures/media/photo.jxl"
            ))
            .unwrap()
        })
        .join()
        .unwrap();
        let state = app.live.as_mut().unwrap();
        for (message, _, failed) in records {
            let url = match message.media.as_ref().unwrap() {
                MediaDescriptor::Photo(p) => p.thumbnail_url.as_ref().or(p.original_url.as_ref()),
                MediaDescriptor::WebContent(c) | MediaDescriptor::Recommended(c) => {
                    c.image_url.as_ref()
                }
                MediaDescriptor::Poll(_) | MediaDescriptor::File(_) | MediaDescriptor::Voice(_) => {
                    None
                }
            };
            if let Some(url) = url {
                let key = crate::app::media::MediaKey {
                    account_id: "11".into(),
                    thread_id: thread.into(),
                    message_id: message.id,
                    url: url.clone(),
                };
                if failed {
                    state.media.seed_failure(key, app.model.generation);
                } else {
                    state.media.seed(
                        ctx,
                        key.clone(),
                        app.model.generation,
                        width,
                        height,
                        rgba.clone(),
                    );
                    if std::env::var_os("ZALO_UI_FIXTURE_PHOTO_VIEWER").is_some() {
                        if let Some(MediaDescriptor::Photo(photo)) = message.media.as_ref() {
                            state.media.seed_viewer(
                                key,
                                photo.caption.clone(),
                                photo.original_url.clone(),
                            );
                            if let Ok(mode) = std::env::var("ZALO_UI_FIXTURE_PHOTO_ORIGINAL") {
                                state.media.seed_original(ctx, &mode);
                            }
                        }
                    }
                }
            }
        }
    }

    fn fixture_avatars(app: &mut NativeApp, ctx: &egui::Context) {
        for thread in &mut app.model.conversations {
            thread.title = match thread.id.as_str() {
                "d:22" => "Nguyễn Minh".into(),
                "d:33" => "Lê Hoài An".into(),
                "g:90" => "Datanomics".into(),
                _ => thread.title.clone(),
            };
        }
        let state = app.live.as_mut().unwrap();
        state.account.as_mut().unwrap().name = "Nguyễn An".into();
        for (identity, color) in [
            ("d:11", [25, 120, 210]),
            ("d:22", [65, 150, 90]),
            ("d:33", [170, 80, 130]),
            ("g:90", [210, 120, 30]),
        ] {
            let side = 96_u32;
            let mut rgba = Vec::with_capacity((side * side * 4) as usize);
            for y in 0..side {
                for x in 0..side {
                    let stripe = if (x / 12 + y / 12) % 2 == 0 {
                        1.0
                    } else {
                        0.65
                    };
                    rgba.extend([
                        (color[0] as f32 * stripe) as u8,
                        (color[1] as f32 * stripe) as u8,
                        (color[2] as f32 * stripe) as u8,
                        255,
                    ]);
                }
            }
            state
                .avatars
                .seed(ctx, "11", state.privacy.revision, identity, rgba, side);
        }
    }

    fn fixture_content_worker(app: &mut NativeApp, ctx: &egui::Context) {
        let (worker, mut commands, events) = LiveWorker::presentation_fixture("11");
        app.live.as_mut().unwrap().worker = Some(worker);
        let database = app._profile.paths.data_dir.join("messages.sqlite");
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let store = crate::store::MessageStore::open(&database).unwrap();
            while let Some(command) = commands.blocking_recv() {
                let event = match command {
                    LiveCommand::Load {
                        generation,
                        thread,
                        before,
                    } => Some(LiveEvent::Page {
                        account_id: "11".into(),
                        generation,
                        messages: store.page("11", &thread, before.as_ref(), 50).unwrap(),
                        thread,
                        has_older: false,
                    }),
                    LiveCommand::ResolveSenders {
                        generation,
                        thread,
                        sender_ids,
                    } => Some(LiveEvent::SenderNames {
                        account_id: "11".into(),
                        generation,
                        thread,
                        names: sender_ids
                            .into_iter()
                            .filter_map(|id| {
                                let name = match id.as_str() {
                                    "22" => "Nguyễn Minh",
                                    "33" => "Lê Hoài An",
                                    _ => return None,
                                };
                                Some(crate::store::directory::SenderName {
                                    sender_id: id,
                                    display_name: name.into(),
                                })
                            })
                            .collect(),
                    }),
                    LiveCommand::ResolveAvatars { generation, .. } => Some(LiveEvent::Avatars {
                        account_id: "11".into(),
                        generation,
                        avatars: vec![],
                    }),
                    _ => None,
                };
                if let Some(event) = event {
                    if events.blocking_send(event).is_err() {
                        break;
                    }
                    repaint.request_repaint();
                }
            }
        });
    }

    fn fixture_theme(app: &mut NativeApp, ctx: &egui::Context) {
        use crate::theme::ThemeMode;
        let mode = match std::env::var("ZALO_UI_FIXTURE_THEME").as_deref() {
            Ok("dark") => ThemeMode::Dark,
            Ok("system") => ThemeMode::System,
            Ok("custom") => ThemeMode::Custom,
            _ => ThemeMode::Light,
        };
        app.theme.set_mode(mode);
        app.fixture_system_theme = match std::env::var("ZALO_UI_FIXTURE_SYSTEM_THEME").as_deref() {
            Ok("dark") => Some(egui::Theme::Dark),
            Ok("light") => Some(egui::Theme::Light),
            _ => None,
        };
        if mode == ThemeMode::Custom {
            app.theme
                .set_override("--layer-background-navbar-normal", "#6F3FCF")
                .unwrap();
        }
        app.theme.poll(ctx);
        app.settings_open = std::env::var_os("ZALO_UI_FIXTURE_SETTINGS").is_some();
    }
}

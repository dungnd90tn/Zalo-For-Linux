//! Poll details and voting controls belong to the current page.
use super::{group_members::Scope, visuals, NativeApp};
use crate::{
    app::live::{
        LiveCommand, LiveConnection, LiveEvent, LiveWorker, PollCloseOutcome, PollOptionOutcome,
        PollVoteOutcome,
    },
    domain::{
        poll::{valid_choices, PollDetails},
        MediaDescriptor, Message,
    },
};
use eframe::egui::{self, RichText};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const RESULTS_WITHHELD: &str = "Kết quả ẩn với người chưa bỏ phiếu.";
const CLOSE_POLL: &str = "Đóng bình chọn";
const CONFIRM_CLOSE: &str = "Xác nhận đóng";
const CLOSE_UNKNOWN: &str = "Chưa rõ bình chọn đã đóng. Hãy cập nhật bình chọn.";

pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

pub(super) fn deadline_label(milliseconds: i64) -> String {
    format!(
        "{} · {}",
        super::clock_label(milliseconds),
        super::date_label(milliseconds)
    )
}

#[derive(Default)]
pub(super) struct Polls {
    available: bool,
    serial: u64,
    view: Option<View>,
}

struct View {
    scope: Scope,
    message_id: String,
    poll_id: u64,
    request_id: u64,
    state: ViewState,
    vote: VoteState,
    close: CloseState,
    addition: OptionAddition,
    refresh_pending: bool,
}

enum ViewState {
    Loading,
    Refreshing(PollDetails),
    Failed(&'static str),
    Loaded(PollDetails),
}

#[derive(Default)]
struct OptionAddition {
    text: String,
    editing: bool,
    sending: bool,
    outcome: Option<PollOptionOutcome>,
}

impl OptionAddition {
    fn blocks_actions(&self) -> bool {
        self.editing || self.sending
    }
}

#[derive(Clone, Copy, Default)]
enum CloseState {
    #[default]
    Ready,
    Confirming,
    Sending,
    Finished(PollCloseOutcome),
}

impl CloseState {
    fn blocks_voting(self) -> bool {
        matches!(
            self,
            Self::Confirming | Self::Sending | Self::Finished(PollCloseOutcome::Accepted)
        )
    }

    fn refreshed(&mut self, detail: &PollDetails) {
        if matches!(
            self,
            Self::Confirming | Self::Finished(PollCloseOutcome::Unavailable)
        ) || (matches!(self, Self::Finished(PollCloseOutcome::Unknown))
            && detail.closed
            && !detail.close_pending)
        {
            *self = Self::Ready;
        }
    }
}

#[derive(Default)]
enum VoteState {
    #[default]
    Ready,
    Chosen(Vec<u64>),
    Editing {
        previous: Vec<(u64, String)>,
        selected: Vec<u64>,
    },
    Sending(Submission),
    Finished {
        submission: Submission,
        outcome: PollVoteOutcome,
    },
}

struct Submission {
    previous: Option<Vec<(u64, String)>>,
    choices: Vec<(u64, String)>,
}

impl VoteState {
    fn busy(&self) -> bool {
        matches!(self, Self::Sending(_))
    }

    fn lets_choose(&self) -> bool {
        matches!(
            self,
            Self::Ready
                | Self::Chosen(_)
                | Self::Finished {
                    outcome: PollVoteOutcome::Accepted | PollVoteOutcome::Joined,
                    ..
                }
        )
    }

    fn can_choose(&self, detail: &PollDetails) -> bool {
        !detail.vote_pending
            && if matches!(self, Self::Editing { .. }) {
                detail.can_edit_vote
            } else {
                detail.can_vote && self.lets_choose()
            }
    }

    fn selected(&self) -> &[u64] {
        match self {
            Self::Chosen(ids) | Self::Editing { selected: ids, .. } => ids,
            _ => &[],
        }
    }

    fn start_edit(&mut self, detail: &PollDetails) {
        let previous: Vec<_> = detail
            .options
            .iter()
            .filter(|option| option.voted)
            .map(|option| (option.option_id, option.text.clone()))
            .collect();
        let selected = previous.iter().map(|(id, _)| *id).collect();
        *self = Self::Editing { previous, selected };
    }

    fn choose(&mut self, option_id: u64, multiple: bool) {
        if self.lets_choose() && !matches!(self, Self::Chosen(_)) {
            *self = Self::Chosen(vec![option_id]);
            return;
        }
        let (Self::Chosen(ids) | Self::Editing { selected: ids, .. }) = self else {
            return;
        };
        if !multiple {
            ids.clear();
            ids.push(option_id);
        } else if let Some(index) = ids.iter().position(|id| *id == option_id) {
            ids.remove(index);
        } else {
            ids.push(option_id);
        }
        if matches!(self, Self::Chosen(ids) if ids.is_empty()) {
            *self = Self::Ready;
        }
    }

    fn refreshed(&mut self, detail: &PollDetails) {
        match self {
            Self::Finished {
                submission,
                outcome,
            } if *outcome == PollVoteOutcome::Unknown && submission.previous.is_some() => {
                if !detail.vote_pending && detail.matches_vote_change(&submission.choices) {
                    *outcome = PollVoteOutcome::Accepted;
                }
            }
            Self::Finished {
                submission,
                outcome,
            } if *outcome == PollVoteOutcome::Unknown && detail.joined == Some(true) => {
                *outcome = if detail.matches_votes(&submission.choices) {
                    PollVoteOutcome::Accepted
                } else {
                    PollVoteOutcome::Joined
                };
            }
            Self::Finished {
                outcome:
                    PollVoteOutcome::Unknown | PollVoteOutcome::Accepted | PollVoteOutcome::Joined,
                ..
            } => {}
            _ => *self = Self::Ready,
        }
    }
}

impl View {
    fn matches(&self, scope: &Scope, message: &Message) -> bool {
        self.scope == *scope
            && message.id == self.message_id
            && poll_id(scope, message) == Some(self.poll_id)
    }

    fn busy(&self) -> bool {
        matches!(self.state, ViewState::Loading | ViewState::Refreshing(_))
            || self.vote.busy()
            || matches!(self.close, CloseState::Sending)
            || self.addition.sending
    }
}

fn detail_command(scope: &Scope, message_id: &str, request_id: u64) -> LiveCommand {
    LiveCommand::LoadPollDetail {
        generation: scope.generation,
        thread: scope.thread.clone(),
        privacy_revision: scope.privacy_revision,
        message_id: message_id.to_owned(),
        request_id,
    }
}

fn poll_id(scope: &Scope, message: &Message) -> Option<u64> {
    if message.is_recalled()
        || message.account_id != scope.account
        || message.thread_id != scope.thread
    {
        return None;
    }
    match message.media.as_ref() {
        Some(MediaDescriptor::Poll(poll)) => poll.poll_id,
        _ => None,
    }
}

const LOAD_FAILED: &str = "Chưa tải được bình chọn. Bạn có thể thử lại.";

impl Polls {
    fn update_deadline(&mut self, ctx: &egui::Context, now_ms: i64) {
        let Some(view) = &mut self.view else { return };
        let detail = match &mut view.state {
            ViewState::Loaded(detail) | ViewState::Refreshing(detail) => detail,
            _ => return,
        };
        let Some(deadline) = detail.closes_at_ms.filter(|_| !detail.closed) else {
            return;
        };
        if deadline > now_ms {
            let remaining = (deadline - now_ms).min(60_000) as u64;
            ctx.request_repaint_after(Duration::from_millis(remaining));
            return;
        }
        detail.closed = true;
        detail.can_vote = false;
        detail.can_edit_vote = false;
        detail.can_close = false;
        detail.can_add_option = false;
        if matches!(view.close, CloseState::Confirming) {
            view.close = CloseState::Ready;
        }
        if matches!(view.vote, VoteState::Chosen(_) | VoteState::Editing { .. }) {
            view.vote = VoteState::Ready;
        }
    }

    pub(super) fn available(&self) -> bool {
        self.available
    }

    fn sync(&mut self, scope: Option<&Scope>, messages: &[Message]) {
        if self.view.as_ref().is_some_and(|view| {
            scope.is_none_or(|scope| !messages.iter().any(|message| view.matches(scope, message)))
        }) {
            self.view = None;
        }
    }

    pub(super) fn clear_view(&mut self) {
        self.view = None;
    }

    pub(super) fn note_received(&mut self, scope: Option<&Scope>, message: &Message) {
        if let Some(id) = scope.and_then(|scope| poll_id(scope, message)) {
            self.note_notice(scope, &message.thread_id, id);
        }
    }

    pub(super) fn note_notice(&mut self, scope: Option<&Scope>, thread: &str, poll_id: u64) {
        if let Some(view) = self.view.as_mut().filter(|view| {
            scope == Some(&view.scope) && view.scope.thread == thread && view.poll_id == poll_id
        }) {
            view.refresh_pending = true;
        }
    }

    pub(super) fn wants_refresh(&self) -> bool {
        self.available
            && self.view.as_ref().is_some_and(|view| {
                view.refresh_pending
                    && matches!(view.state, ViewState::Loaded(_))
                    && !view.addition.blocks_actions()
                    && !matches!(view.close, CloseState::Confirming | CloseState::Sending)
                    && !matches!(
                        view.vote,
                        VoteState::Chosen(_) | VoteState::Editing { .. } | VoteState::Sending(_)
                    )
            })
    }

    pub(super) fn refresh_pending(
        &mut self,
        scope: Option<&Scope>,
        messages: &[Message],
        worker: Option<&LiveWorker>,
    ) {
        if !self.wants_refresh() {
            return;
        }
        self.sync(scope, messages);
        let Some(worker) = worker else {
            return;
        };
        let Some(view) = self
            .view
            .as_mut()
            .filter(|view| worker.account_id() == view.scope.account)
        else {
            return;
        };
        view.refresh_pending = false;
        self.serial = self.serial.wrapping_add(1);
        if worker
            .submit(detail_command(&view.scope, &view.message_id, self.serial))
            .is_ok()
        {
            view.request_id = self.serial;
            if let ViewState::Loaded(detail) =
                std::mem::replace(&mut view.state, ViewState::Loading)
            {
                view.state = ViewState::Refreshing(detail);
            }
        }
    }

    pub(super) fn observe(
        &mut self,
        event: LiveEvent,
        scope: Option<&Scope>,
        messages: &[Message],
    ) {
        match event {
            LiveEvent::PollDetailCapability { available, .. } => {
                self.available = available;
                if !available {
                    self.clear_view();
                }
            }
            LiveEvent::PollDetail {
                account_id,
                thread,
                message_id,
                poll_id,
                request_id,
                generation,
                privacy_revision,
                detail,
                notice,
            } => {
                self.sync(scope, messages);
                let Some(view) = self.view.as_mut().filter(|view| {
                    scope == Some(&view.scope)
                        && matches!(view.state, ViewState::Loading | ViewState::Refreshing(_))
                        && view.scope.account == account_id
                        && view.scope.thread == thread
                        && view.scope.generation == generation
                        && view.scope.privacy_revision == privacy_revision
                        && view.message_id == message_id
                        && view.request_id == request_id
                }) else {
                    return;
                };
                view.state = match (
                    detail.filter(|_| poll_id == Some(view.poll_id)),
                    std::mem::replace(&mut view.state, ViewState::Loading),
                ) {
                    (Some(detail), ViewState::Refreshing(previous))
                        if matches!(
                            view.close,
                            CloseState::Finished(PollCloseOutcome::Accepted)
                        ) && !detail.closed =>
                    {
                        ViewState::Loaded(previous)
                    }
                    (Some(detail), _) => {
                        view.vote.refreshed(&detail);
                        view.close.refreshed(&detail);
                        ViewState::Loaded(detail)
                    }
                    (None, ViewState::Refreshing(previous)) => ViewState::Loaded(previous),
                    _ => ViewState::Failed(notice.unwrap_or(LOAD_FAILED)),
                };
            }
            LiveEvent::PollVoteFinished {
                account_id,
                thread,
                message_id,
                poll_id,
                request_id,
                generation,
                privacy_revision,
                outcome,
                detail,
            } => {
                self.sync(scope, messages);
                let Some(view) = self.view.as_mut().filter(|view| {
                    scope == Some(&view.scope)
                        && view.scope.account == account_id
                        && view.scope.thread == thread
                        && view.scope.generation == generation
                        && view.scope.privacy_revision == privacy_revision
                        && view.message_id == message_id
                        && view.request_id == request_id
                        && poll_id.is_none_or(|id| id == view.poll_id)
                }) else {
                    return;
                };
                let VoteState::Sending(_) = view.vote else {
                    return;
                };
                if let VoteState::Sending(submission) = std::mem::take(&mut view.vote) {
                    view.vote = VoteState::Finished {
                        submission,
                        outcome,
                    };
                }
                if let Some(detail) = detail.filter(|_| poll_id == Some(view.poll_id)) {
                    view.close.refreshed(&detail);
                    view.state = ViewState::Loaded(detail);
                }
            }
            LiveEvent::PollCloseFinished {
                account_id,
                thread,
                message_id,
                poll_id,
                request_id,
                generation,
                privacy_revision,
                outcome,
                detail,
            } => {
                self.sync(scope, messages);
                let Some(view) = self.view.as_mut().filter(|view| {
                    scope == Some(&view.scope)
                        && view.scope.account == account_id
                        && view.scope.thread == thread
                        && view.scope.generation == generation
                        && view.scope.privacy_revision == privacy_revision
                        && view.message_id == message_id
                        && view.request_id == request_id
                        && poll_id.is_none_or(|id| id == view.poll_id)
                        && matches!(view.close, CloseState::Sending)
                }) else {
                    return;
                };
                let detail = detail.filter(|_| poll_id == Some(view.poll_id));
                let outcome = if matches!(outcome, PollCloseOutcome::Accepted)
                    && !detail
                        .as_ref()
                        .is_some_and(|detail| detail.closed && !detail.close_pending)
                {
                    PollCloseOutcome::Unknown
                } else {
                    outcome
                };
                view.close = CloseState::Finished(outcome);
                if let Some(detail) = detail {
                    view.state = ViewState::Loaded(detail);
                }
            }
            LiveEvent::PollOptionAdded {
                account_id,
                thread,
                message_id,
                poll_id,
                request_id,
                generation,
                privacy_revision,
                outcome,
                detail,
            } => {
                self.sync(scope, messages);
                let Some(view) = self.view.as_mut().filter(|view| {
                    scope == Some(&view.scope)
                        && view.scope.account == account_id
                        && view.scope.thread == thread
                        && view.scope.generation == generation
                        && view.scope.privacy_revision == privacy_revision
                        && view.message_id == message_id
                        && view.request_id == request_id
                        && poll_id.is_none_or(|id| id == view.poll_id)
                        && view.addition.sending
                }) else {
                    return;
                };
                let detail = detail.filter(|_| poll_id == Some(view.poll_id));
                let outcome = if outcome == PollOptionOutcome::Accepted && detail.is_none() {
                    PollOptionOutcome::Unknown
                } else {
                    outcome
                };
                view.addition.sending = false;
                view.addition.outcome = Some(outcome);
                if outcome == PollOptionOutcome::Accepted && detail.is_some() {
                    view.addition.text.clear();
                    view.addition.editing = false;
                }
                if let Some(detail) = detail {
                    view.vote.refreshed(&detail);
                    view.state = ViewState::Loaded(detail);
                }
            }
            _ => {}
        }
    }

    #[cfg(test)]
    pub(super) fn fixture(&mut self, scope: Scope, message: &Message, detail: PollDetails) {
        self.available = true;
        self.view = Some(View {
            poll_id: poll_id(&scope, message).unwrap(),
            scope,
            message_id: message.id.clone(),
            request_id: 1,
            state: ViewState::Loaded(detail),
            vote: VoteState::Ready,
            close: CloseState::Ready,
            addition: OptionAddition::default(),
            refresh_pending: false,
        });
        self.serial = 1;
    }

    #[cfg(test)]
    pub(super) fn fixture_option_editor(&mut self) {
        if let Some(view) = &mut self.view {
            view.addition.editing = true;
            view.addition.text = "Chiều thứ Bảy".into();
        }
    }

    #[cfg(test)]
    pub(super) fn fixture_close_confirmation(&mut self) {
        if let Some(view) = &mut self.view {
            view.close = CloseState::Confirming;
        }
    }

    #[cfg(test)]
    pub(super) fn fixture_choices(&mut self, choices: &[u64]) {
        if let Some(view) = &mut self.view {
            view.vote = VoteState::Chosen(choices.to_vec());
        }
    }

    #[cfg(test)]
    pub(super) fn fixture_refresh(&mut self) {
        if let Some(view) = &mut self.view {
            if let ViewState::Loaded(detail) = &view.state {
                view.state = ViewState::Refreshing(detail.clone());
            }
        }
    }

    #[cfg(test)]
    pub(super) fn fixture_edit(&mut self, choices: &[u64]) {
        if let Some(view) = &mut self.view {
            if let ViewState::Loaded(detail) = &view.state {
                view.vote.start_edit(detail);
                if let VoteState::Editing { selected, .. } = &mut view.vote {
                    *selected = choices.to_vec();
                }
            }
        }
    }
}

pub(super) struct Access<'a> {
    pub scope: &'a Scope,
    pub polls: &'a mut Polls,
    pub worker: Option<&'a LiveWorker>,
}

impl Access<'_> {
    pub(super) fn detail(&self, message: &Message) -> Option<&PollDetails> {
        let view = self
            .polls
            .view
            .as_ref()
            .filter(|view| view.matches(self.scope, message))?;
        match &view.state {
            ViewState::Loaded(detail) | ViewState::Refreshing(detail) => Some(detail),
            _ => None,
        }
    }

    pub(super) fn options(&mut self, ui: &mut egui::Ui, message: &Message) {
        let Some(view) = self
            .polls
            .view
            .as_mut()
            .filter(|view| view.matches(self.scope, message))
        else {
            return;
        };
        let (detail, enabled) = match &view.state {
            ViewState::Loaded(detail) => (detail, self.worker.is_some()),
            ViewState::Refreshing(detail) => (detail, false),
            _ => return,
        };
        let can_choose = !view.close.blocks_voting()
            && !view.addition.blocks_actions()
            && view.vote.can_choose(detail);
        options(ui, detail, can_choose, enabled, &mut view.vote);
    }

    pub(super) fn controls(&mut self, ui: &mut egui::Ui, message: &Message) -> bool {
        let Some(poll_id) = poll_id(self.scope, message).filter(|_| self.polls.available) else {
            return false;
        };
        let current = self
            .polls
            .view
            .as_mut()
            .filter(|view| view.matches(self.scope, message));
        let mut vote = false;
        let mut close = false;
        let mut add = false;
        if let Some(view) = current {
            match view.state {
                ViewState::Loading => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        metadata(ui, "Đang tải bình chọn…");
                    });
                    return true;
                }
                ViewState::Failed(notice) => metadata(ui, notice),
                ViewState::Loaded(ref detail) | ViewState::Refreshing(ref detail) => {
                    let enabled = self.worker.is_some() && !view.busy();
                    if !view.close.blocks_voting() && !view.addition.blocks_actions() {
                        vote = vote_controls(ui, detail, &mut view.vote, enabled);
                    }
                    if !view.addition.blocks_actions() {
                        close = close_controls(ui, detail, &mut view.close, enabled);
                    }
                    if !view.close.blocks_voting() && !view.vote.busy() {
                        add = ui
                            .push_id(
                                (
                                    &view.scope.account,
                                    &view.scope.thread,
                                    view.scope.generation,
                                    view.poll_id,
                                ),
                                |ui| addition_controls(ui, detail, &mut view.addition, enabled),
                            )
                            .inner;
                    }
                }
            }
        }
        if add {
            self.submit_option(ui, message, poll_id);
        } else if vote {
            self.submit_vote(ui, message, poll_id);
        } else if close {
            self.submit_close(ui, message, poll_id);
        }
        let current = self
            .polls
            .view
            .as_ref()
            .filter(|view| view.matches(self.scope, message));
        let label = match current.map(|view| &view.state) {
            Some(ViewState::Loaded(_) | ViewState::Refreshing(_)) => "Cập nhật bình chọn",
            Some(ViewState::Failed(_)) => "Thử lại",
            _ => "Xem bình chọn",
        };
        let busy = self.polls.view.as_ref().is_some_and(View::busy);
        let worker = self.worker.filter(|_| !busy);
        let reason = if busy {
            "Đang xử lý yêu cầu bình chọn."
        } else if worker.is_none() {
            "Tạm thời chưa thể gửi yêu cầu xem bình chọn."
        } else {
            label
        };
        let response = visuals::chip(ui, label, false, worker.is_some(), reason);
        if let Some(worker) = worker.filter(|_| response.clicked()) {
            self.polls.serial = self.polls.serial.wrapping_add(1);
            let request_id = self.polls.serial;
            let command = detail_command(self.scope, &message.id, request_id);
            let view = self
                .polls
                .view
                .take()
                .filter(|view| view.matches(self.scope, message));
            let (previous, vote, close, addition) = view.map_or_else(
                || {
                    (
                        ViewState::Loading,
                        VoteState::Ready,
                        CloseState::Ready,
                        OptionAddition::default(),
                    )
                },
                |view| (view.state, view.vote, view.close, view.addition),
            );
            let state = match (worker.submit(command).is_ok(), previous) {
                (true, ViewState::Loaded(detail)) => ViewState::Refreshing(detail),
                (true, _) => ViewState::Loading,
                (false, _) => {
                    ViewState::Failed("Chưa gửi được yêu cầu xem bình chọn. Hãy thử lại.")
                }
            };
            self.polls.view = Some(View {
                scope: self.scope.clone(),
                message_id: message.id.clone(),
                poll_id,
                state,
                request_id,
                vote,
                close,
                addition,
                refresh_pending: false,
            });
            ui.ctx().request_repaint();
        }
        true
    }

    fn submit_vote(&mut self, ui: &egui::Ui, message: &Message, poll_id: u64) {
        let Some(worker) = self.worker else { return };
        let Some(view) = self
            .polls
            .view
            .as_mut()
            .filter(|view| view.matches(self.scope, message))
        else {
            return;
        };
        let ViewState::Loaded(detail) = &view.state else {
            return;
        };
        let previous = match &view.vote {
            VoteState::Editing { previous, .. } => Some(previous.as_slice()),
            VoteState::Chosen(_) => None,
            _ => return,
        };
        let selected = view.vote.selected();
        if detail
            .closes_at_ms
            .is_some_and(|deadline| deadline <= now_ms())
            || view.close.blocks_voting()
            || !view.vote.can_choose(detail)
            || (!detail.allow_multi_choices && selected.len() > 1)
        {
            return;
        }
        let choices: Vec<_> = detail
            .options
            .iter()
            .filter(|option| selected.contains(&option.option_id))
            .map(|option| (option.option_id, option.text.clone()))
            .collect();
        if choices.len() != selected.len()
            || (!choices.is_empty() && !valid_choices(&choices))
            || previous.map_or(choices.is_empty(), |current| {
                !valid_choices(current) || current == choices
            })
        {
            return;
        }
        self.polls.serial = self.polls.serial.wrapping_add(1);
        let request_id = self.polls.serial;
        let submission = Submission {
            previous: previous.map(<[_]>::to_vec),
            choices,
        };
        let command = LiveCommand::VotePoll {
            request_id,
            generation: self.scope.generation,
            thread: self.scope.thread.clone(),
            message_id: message.id.clone(),
            privacy_revision: self.scope.privacy_revision,
            poll_id,
            previous: submission.previous.clone(),
            choices: submission.choices.clone(),
        };
        view.request_id = request_id;
        view.vote = if worker.submit(command).is_ok() {
            VoteState::Sending(submission)
        } else {
            VoteState::Finished {
                submission,
                outcome: PollVoteOutcome::Unavailable,
            }
        };
        ui.ctx().request_repaint();
    }

    fn submit_option(&mut self, ui: &egui::Ui, message: &Message, poll_id: u64) {
        let Some(worker) = self.worker else { return };
        let Some(view) = self
            .polls
            .view
            .as_mut()
            .filter(|view| view.matches(self.scope, message) && !view.busy())
        else {
            return;
        };
        let ViewState::Loaded(detail) = &view.state else {
            return;
        };
        if !can_add(detail) || !valid_option_text(detail, &view.addition.text) {
            return;
        }
        self.polls.serial = self.polls.serial.wrapping_add(1);
        let command = LiveCommand::AddPollOption {
            request_id: self.polls.serial,
            generation: self.scope.generation,
            thread: self.scope.thread.clone(),
            message_id: message.id.clone(),
            privacy_revision: self.scope.privacy_revision,
            poll_id,
            text: view.addition.text.trim().to_owned(),
        };
        if worker.submit(command).is_ok() {
            view.request_id = self.polls.serial;
            view.addition.sending = true;
            view.addition.editing = false;
            view.addition.outcome = None;
        } else {
            view.addition.outcome = Some(PollOptionOutcome::Unavailable);
        }
        ui.ctx().request_repaint();
    }

    fn submit_close(&mut self, ui: &egui::Ui, message: &Message, poll_id: u64) {
        let Some(worker) = self.worker else { return };
        let Some(view) = self.polls.view.as_mut().filter(|view| {
            view.matches(self.scope, message)
                && !view.busy()
                && matches!(view.close, CloseState::Confirming)
        }) else {
            return;
        };
        let ViewState::Loaded(detail) = &view.state else {
            return;
        };
        if !can_close(detail) {
            return;
        }
        self.polls.serial = self.polls.serial.wrapping_add(1);
        let request_id = self.polls.serial;
        let command = LiveCommand::ClosePoll {
            request_id,
            generation: self.scope.generation,
            thread: self.scope.thread.clone(),
            message_id: message.id.clone(),
            privacy_revision: self.scope.privacy_revision,
            poll_id,
        };
        view.close = if worker.submit(command).is_ok() {
            view.request_id = request_id;
            view.vote = VoteState::Ready;
            CloseState::Sending
        } else {
            CloseState::Finished(PollCloseOutcome::Unavailable)
        };
        ui.ctx().request_repaint();
    }
}

fn can_add(detail: &PollDetails) -> bool {
    detail.can_add_option
        && !detail.option_add_pending
        && !detail.closed
        && detail
            .closes_at_ms
            .is_none_or(|deadline| deadline > now_ms())
}

fn valid_option_text(detail: &PollDetails, text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && text.encode_utf16().count() <= crate::domain::poll::MAX_POLL_DRAFT_OPTION_UTF16
        && !text.chars().any(char::is_control)
        && !detail
            .options
            .iter()
            .any(|option| option.text.trim() == text)
}

fn addition_controls(
    ui: &mut egui::Ui,
    detail: &PollDetails,
    addition: &mut OptionAddition,
    enabled: bool,
) -> bool {
    if addition.sending {
        metadata(ui, "Đang thêm phương án…");
        return false;
    }
    if detail.option_add_pending || addition.outcome == Some(PollOptionOutcome::Unknown) {
        metadata(
            ui,
            "Chưa rõ phương án đã được thêm. Hãy cập nhật bình chọn.",
        );
        return false;
    }
    if addition.outcome == Some(PollOptionOutcome::Accepted) {
        metadata(ui, "Zalo đã xác nhận thêm phương án.");
    }
    if addition.outcome == Some(PollOptionOutcome::Unavailable) {
        metadata(ui, "Chưa thể thêm phương án. Nội dung được giữ lại.");
    }
    if !can_add(detail) {
        return false;
    }
    if addition.editing {
        ui.add(
            egui::TextEdit::singleline(&mut addition.text)
                .hint_text("Nhập phương án mới")
                .margin(egui::Margin::symmetric(10.0, 10.0))
                .desired_width((ui.available_width() - 20.0).max(0.0))
                .char_limit(crate::domain::poll::MAX_POLL_DRAFT_OPTION_UTF16),
        );
        let mut submit = false;
        ui.horizontal_wrapped(|ui| {
            submit = visuals::chip(
                ui,
                "Lưu phương án",
                true,
                enabled && valid_option_text(detail, &addition.text),
                "Nhập phương án khác với các lựa chọn hiện có.",
            )
            .clicked();
            if visuals::chip(ui, "Hủy", false, true, "Hủy thêm phương án").clicked() {
                addition.editing = false;
            }
        });
        return submit;
    }
    if visuals::chip(
        ui,
        "Thêm phương án",
        false,
        enabled,
        "Thêm một phương án và giữ phiếu hiện tại",
    )
    .clicked()
    {
        addition.editing = true;
        addition.outcome = None;
        ui.ctx().request_repaint();
    }
    false
}

fn can_close(detail: &PollDetails) -> bool {
    !detail.closed
        && detail.can_close
        && !detail.close_pending
        && detail
            .closes_at_ms
            .is_none_or(|deadline| deadline > now_ms())
}

fn close_controls(
    ui: &mut egui::Ui,
    detail: &PollDetails,
    state: &mut CloseState,
    enabled: bool,
) -> bool {
    match *state {
        CloseState::Sending => {
            ui.horizontal(|ui| {
                ui.spinner();
                metadata(ui, "Đang đóng bình chọn…");
            });
        }
        CloseState::Finished(PollCloseOutcome::Accepted) => {
            metadata(ui, "Zalo đã xác nhận bình chọn đã đóng.")
        }
        CloseState::Finished(PollCloseOutcome::Unknown) => metadata(ui, CLOSE_UNKNOWN),
        CloseState::Finished(PollCloseOutcome::Unavailable) => {
            metadata(ui, "Chưa thể đóng bình chọn. Hãy cập nhật và thử lại.")
        }
        _ if detail.close_pending => metadata(ui, CLOSE_UNKNOWN),
        CloseState::Confirming if can_close(detail) => {
            metadata(
                ui,
                "Sau khi đóng, thành viên sẽ không thể bỏ hoặc đổi phiếu.",
            );
            let mut confirm = false;
            let mut cancel = false;
            ui.horizontal_wrapped(|ui| {
                confirm = visuals::chip(ui, CONFIRM_CLOSE, true, enabled, CONFIRM_CLOSE).clicked();
                cancel =
                    visuals::chip(ui, "Hủy", false, true, "Hủy yêu cầu đóng bình chọn").clicked();
            });
            if cancel {
                *state = CloseState::Ready;
                ui.ctx().request_repaint();
            }
            return confirm;
        }
        CloseState::Ready
            if can_close(detail)
                && visuals::chip(ui, CLOSE_POLL, false, enabled, CLOSE_POLL).clicked() =>
        {
            *state = CloseState::Confirming;
            ui.ctx().request_repaint();
        }
        _ => {}
    }
    false
}

pub(super) fn metadata(ui: &mut egui::Ui, text: &str) {
    let colors = crate::theme::palette(ui.ctx());
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .size(visuals::TEXT_SMALL)
                .color(colors.text_secondary),
        )
        .wrap(),
    );
}

fn options(
    ui: &mut egui::Ui,
    detail: &PollDetails,
    can_choose: bool,
    enabled: bool,
    vote: &mut VoteState,
) {
    let colors = crate::theme::palette(ui.ctx());
    if can_choose && detail.allow_multi_choices {
        metadata(ui, "Có thể chọn nhiều phương án.");
    }
    for option in &detail.options {
        let chosen = if can_choose {
            vote.selected().contains(&option.option_id)
        } else {
            option.voted
        };
        egui::Frame::none()
            .fill(if chosen {
                colors.selected
            } else {
                colors.canvas
            })
            .stroke(egui::Stroke::new(1.0_f32, colors.border))
            .rounding(8.0)
            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if can_choose {
                    let changed = if detail.allow_multi_choices {
                        let mut checked = chosen;
                        ui.spacing_mut().interact_size.y = visuals::ICON_BUTTON;
                        let response = ui
                            .add_enabled(enabled, egui::Checkbox::new(&mut checked, &option.text));
                        visuals::focus_outline(ui, &response, response.rect, 8.0);
                        response.changed()
                    } else {
                        ui.add_enabled(enabled, egui::RadioButton::new(chosen, &option.text))
                            .clicked()
                    };
                    if changed {
                        vote.choose(option.option_id, detail.allow_multi_choices);
                        ui.ctx().request_repaint();
                    }
                } else {
                    ui.add(egui::Label::new(&option.text).wrap());
                }
                if let Some(votes) = option.votes {
                    metadata(ui, &format!("{votes} phiếu"));
                }
                if option.voted {
                    metadata(ui, "Phiếu của bạn");
                }
            });
    }
    if detail.results_withheld {
        metadata(ui, RESULTS_WITHHELD);
    } else if detail.options.iter().any(|option| option.votes.is_none()) {
        metadata(ui, "Số phiếu chưa hiển thị.");
    }
}

fn vote_controls(
    ui: &mut egui::Ui,
    detail: &PollDetails,
    vote: &mut VoteState,
    enabled: bool,
) -> bool {
    const UNKNOWN: &str = "Chưa rõ kết quả. Hãy cập nhật bình chọn.";
    if vote.busy() {
        ui.horizontal(|ui| {
            ui.spinner();
            metadata(ui, "Đang gửi yêu cầu bình chọn…");
        });
        return false;
    }
    if detail.vote_pending {
        metadata(ui, UNKNOWN);
        return false;
    }
    if let VoteState::Finished {
        submission,
        outcome,
    } = vote
    {
        metadata(
            ui,
            match outcome {
                PollVoteOutcome::Accepted if submission.choices.is_empty() => {
                    "Zalo đã rút phiếu của bạn."
                }
                PollVoteOutcome::Accepted if submission.previous.is_some() => {
                    "Zalo đã cập nhật phiếu của bạn."
                }
                PollVoteOutcome::Accepted => "Zalo đã ghi nhận phiếu của bạn.",
                PollVoteOutcome::Joined => "Zalo xác nhận bạn đã tham gia bình chọn.",
                PollVoteOutcome::Rejected => "Zalo đã từ chối yêu cầu. Hãy cập nhật bình chọn.",
                PollVoteOutcome::Unavailable => "Chưa thể gửi yêu cầu. Hãy cập nhật bình chọn.",
                PollVoteOutcome::Unknown => UNKNOWN,
            },
        );
    }
    if let VoteState::Editing { previous, selected } = vote {
        let changed = selected.len() != previous.len()
            || previous.iter().any(|(id, _)| !selected.contains(id));
        let submit_label = if selected.is_empty() {
            "Rút phiếu"
        } else {
            "Lưu phiếu"
        };
        let mut submit = false;
        let mut cancel = false;
        ui.horizontal_wrapped(|ui| {
            submit = visuals::chip(
                ui,
                submit_label,
                true,
                enabled && changed && detail.can_edit_vote,
                "Chọn phương án khác hoặc bỏ chọn tất cả.",
            )
            .clicked();
            if !selected.is_empty()
                && visuals::chip(ui, "Bỏ chọn tất cả", false, enabled, "Bỏ chọn tất cả").clicked()
            {
                selected.clear();
            }
            cancel = visuals::chip(ui, "Hủy", false, true, "Hủy đổi phiếu").clicked();
        });
        if cancel {
            *vote = VoteState::Ready;
            ui.ctx().request_repaint();
        }
        return submit;
    }
    if detail.can_edit_vote && vote.lets_choose() {
        if visuals::chip(ui, "Đổi phiếu", false, enabled, "Đổi phiếu").clicked() {
            vote.start_edit(detail);
            ui.ctx().request_repaint();
        }
        return false;
    }
    if detail.can_vote && vote.lets_choose() {
        return visuals::chip(
            ui,
            "Gửi phiếu",
            true,
            enabled && matches!(vote, VoteState::Chosen(_)),
            if detail.allow_multi_choices {
                "Chọn ít nhất một phương án để gửi phiếu."
            } else {
                "Chọn một phương án để gửi phiếu."
            },
        )
        .clicked();
    }
    false
}

impl NativeApp {
    pub(super) fn poll_scope(&self, state: &super::live::LiveState) -> Option<Scope> {
        if state.connection != LiveConnection::Online || self.model.pending {
            return None;
        }
        self.group_pin_scope(state)
    }

    pub(super) fn sync_polls(&mut self, ctx: &egui::Context) {
        let scope = self.live.as_ref().and_then(|state| self.poll_scope(state));
        if let Some(state) = &mut self.live {
            state.polls.sync(scope.as_ref(), &self.model.messages);
            if state.polls.view.is_some() {
                state.polls.update_deadline(ctx, now_ms());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{poll::PollOption, PollDescriptor};

    fn scope() -> Scope {
        Scope {
            account: "11".into(),
            auth: Some(4),
            thread: "g:22".into(),
            generation: 8,
            privacy_revision: 3,
        }
    }

    fn message() -> Message {
        Message {
            account_id: "11".into(),
            thread_id: "g:22".into(),
            id: "901".into(),
            sender: "62".into(),
            text: "[Bình chọn]".into(),
            sent_at_ms: 1_700_000_000_000,
            source_client_id: None,
            quote: None,
            mentions: Vec::new(),
            reply_blocked: true,
            expires_at_ms: None,
            recalled: false,
            sticker: None,
            media: Some(MediaDescriptor::Poll(PollDescriptor {
                title: "Đã tạo bình chọn".into(),
                question: "Họp khi nào?".into(),
                anonymous: None,
                poll_id: Some(81),
            })),
        }
    }

    fn details() -> PollDetails {
        PollDetails {
            question: "Thời gian họp nhóm phù hợp?".into(),
            options: vec![
                PollOption {
                    option_id: 1,
                    text: "Sáng thứ Hai".into(),
                    votes: Some(0),
                    voted: false,
                },
                PollOption {
                    option_id: 2,
                    text: "Chiều thứ Tư".into(),
                    votes: None,
                    voted: false,
                },
            ],
            closed: true,
            closes_at_ms: None,
            anonymous: true,
            results_withheld: false,
            allow_multi_choices: false,
            can_vote: false,
            can_edit_vote: false,
            can_close: false,
            close_pending: false,
            can_add_option: false,
            option_add_pending: false,
            joined: None,
            vote_pending: false,
        }
    }

    #[test]
    fn reaching_deadline_closes_an_open_card_without_resubmitting_a_vote() {
        let mut polls = Polls::default();
        let mut detail = details();
        detail.closed = false;
        detail.joined = Some(false);
        detail.can_vote = true;
        detail.closes_at_ms = Some(1_000);
        polls.fixture(scope(), &message(), detail);
        polls.fixture_choices(&[1]);
        let ctx = egui::Context::default();
        polls.update_deadline(&ctx, 999);
        assert!(matches!(
            &polls.view.as_ref().unwrap().state,
            ViewState::Loaded(detail) if !detail.closed && detail.can_vote
        ));
        polls.update_deadline(&ctx, 1_000);
        let view = polls.view.as_ref().unwrap();
        assert!(matches!(
            &view.state,
            ViewState::Loaded(detail) if detail.closed && !detail.can_vote && !detail.can_edit_vote
        ));
        assert!(matches!(view.vote, VoteState::Ready));
        assert!(!polls.wants_refresh());
    }

    fn reply(scope: &Scope, message_id: &str, poll_id: u64) -> LiveEvent {
        LiveEvent::PollDetail {
            account_id: scope.account.clone(),
            thread: scope.thread.clone(),
            message_id: message_id.into(),
            poll_id: Some(poll_id),
            request_id: 1,
            generation: scope.generation,
            privacy_revision: scope.privacy_revision,
            detail: Some(details()),
            notice: None,
        }
    }

    #[test]
    fn only_the_current_poll_can_receive_details() {
        let scope = scope();
        let message = message();
        let messages = std::slice::from_ref(&message);
        let mut polls = Polls::default();
        polls.fixture(scope.clone(), &message, details());
        polls.view.as_mut().unwrap().state = ViewState::Loading;
        let older = Scope {
            generation: scope.generation - 1,
            ..scope.clone()
        };
        for event in [reply(&older, "901", 81), reply(&scope, "902", 81)] {
            polls.observe(event, Some(&scope), messages);
            assert!(matches!(
                polls.view.as_ref().unwrap().state,
                ViewState::Loading
            ));
        }
        polls.observe(reply(&scope, "901", 82), Some(&scope), messages);
        assert!(matches!(
            polls.view.as_ref().unwrap().state,
            ViewState::Failed(LOAD_FAILED)
        ));
        polls.view.as_mut().unwrap().state = ViewState::Loading;
        polls.observe(reply(&scope, "901", 81), Some(&scope), messages);
        assert!(matches!(
            polls.view.as_ref().unwrap().state,
            ViewState::Loaded(_)
        ));
        let next = Scope {
            privacy_revision: scope.privacy_revision + 1,
            ..scope.clone()
        };
        polls.observe(reply(&scope, "901", 81), Some(&next), messages);
        assert!(polls.view.is_none());
    }

    #[test]
    fn only_a_matching_notice_refreshes_an_open_poll() {
        let scope = scope();
        let message = message();
        let messages = std::slice::from_ref(&message);
        let (worker, mut commands, _) = LiveWorker::presentation_fixture(&scope.account);
        let mut polls = Polls::default();
        let mut notice = message.clone();
        notice.id = "902".into();
        let notify_and_tick = |polls: &mut Polls, scope, notice: &Message| {
            polls.note_received(scope, notice);
            polls.refresh_pending(scope, messages, Some(&worker));
        };
        notify_and_tick(&mut polls, Some(&scope), &notice);
        assert!(polls.view.is_none());
        assert!(commands.try_recv().is_err());

        polls.fixture(scope.clone(), &message, details());
        let mut wrong_account = notice.clone();
        wrong_account.account_id = "33".into();
        let mut wrong_thread = notice.clone();
        wrong_thread.thread_id = "g:33".into();
        for wrong in [&wrong_account, &wrong_thread] {
            notify_and_tick(&mut polls, Some(&scope), wrong);
            assert!(commands.try_recv().is_err());
        }
        let mut wrong_poll = notice.clone();
        if let Some(MediaDescriptor::Poll(poll)) = &mut wrong_poll.media {
            poll.poll_id = Some(82);
        }
        notify_and_tick(&mut polls, Some(&scope), &wrong_poll);
        polls.note_notice(Some(&scope), "g:33", 81);
        polls.note_notice(Some(&scope), "g:22", 82);
        polls.note_notice(None, "g:22", 81);
        polls.note_received(
            Some(&Scope {
                privacy_revision: scope.privacy_revision + 1,
                ..scope.clone()
            }),
            &notice,
        );
        polls.refresh_pending(Some(&scope), messages, Some(&worker));
        assert!(commands.try_recv().is_err());

        notify_and_tick(&mut polls, Some(&scope), &notice);
        assert!(matches!(
            commands.try_recv().unwrap(),
            LiveCommand::LoadPollDetail {
                ref thread,
                ref message_id,
                generation,
                request_id: 2,
                privacy_revision,
            } if thread == &scope.thread && message_id == &message.id
                && generation == scope.generation && privacy_revision == scope.privacy_revision
        ));
        assert!(matches!(
            polls.view.as_ref().unwrap().state,
            ViewState::Refreshing(_)
        ));
    }

    #[test]
    fn notices_coalesce_during_vote_work_and_refresh_without_hiding_details() {
        let scope = scope();
        let message = message();
        let messages = std::slice::from_ref(&message);
        let mut notice = message.clone();
        notice.id = "902".into();
        let (worker, mut commands, _) = LiveWorker::presentation_fixture(&scope.account);
        let mut polls = Polls::default();
        let mut initial = details();
        initial.closed = false;
        polls.fixture(scope.clone(), &message, initial.clone());
        let tick = |polls: &mut Polls| polls.refresh_pending(Some(&scope), messages, Some(&worker));
        let mut next_request = || {
            let LiveCommand::LoadPollDetail { request_id, .. } = commands.try_recv().unwrap()
            else {
                panic!("expected a read-only poll detail refresh");
            };
            assert!(commands.try_recv().is_err());
            request_id
        };

        for vote in [
            VoteState::Chosen(vec![1]),
            VoteState::Editing {
                previous: vec![(1, "Sáng thứ Hai".into())],
                selected: vec![2],
            },
            VoteState::Sending(Submission {
                previous: None,
                choices: vec![(1, "Sáng thứ Hai".into())],
            }),
        ] {
            polls.view.as_mut().unwrap().vote = vote;
            for _ in 0..3 {
                polls.note_received(Some(&scope), &notice);
                tick(&mut polls);
                assert!(matches!(
                    polls.view.as_ref().unwrap().state,
                    ViewState::Loaded(ref detail) if detail == &initial
                ));
            }
            assert!(polls.view.as_ref().unwrap().refresh_pending);
        }
        polls.view.as_mut().unwrap().vote = VoteState::Ready;
        tick(&mut polls);
        let first = next_request();
        assert_eq!(first, 2);
        for _ in 0..3 {
            polls.note_notice(Some(&scope), &scope.thread, 81);
            tick(&mut polls);
        }
        assert!(matches!(
            polls.view.as_ref().unwrap().state,
            ViewState::Refreshing(ref detail) if detail == &initial
        ));
        let completion = |request_id, detail| LiveEvent::PollDetail {
            account_id: scope.account.clone(),
            thread: scope.thread.clone(),
            message_id: message.id.clone(),
            poll_id: Some(81),
            request_id,
            generation: scope.generation,
            privacy_revision: scope.privacy_revision,
            detail,
            notice: None,
        };
        polls.observe(
            completion(first - 1, Some(details())),
            Some(&scope),
            messages,
        );
        assert!(matches!(
            polls.view.as_ref().unwrap().state,
            ViewState::Refreshing(ref detail) if detail == &initial
        ));
        polls.observe(completion(first, None), Some(&scope), messages);
        assert!(matches!(
            polls.view.as_ref().unwrap().state,
            ViewState::Loaded(ref detail) if detail == &initial
        ));
        tick(&mut polls);
        let second = next_request();
        assert_eq!(second, first + 1);
        let mut updated = details();
        updated.options[0].votes = Some(4);
        polls.observe(
            completion(second, Some(updated.clone())),
            Some(&scope),
            messages,
        );
        assert!(matches!(
            polls.view.as_ref().unwrap().state,
            ViewState::Loaded(ref detail) if detail == &updated
        ));
        tick(&mut polls);
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn loaded_poll_preserves_zero_and_hides_missing_counts() {
        let ctx = egui::Context::default();
        visuals::install(&ctx);
        let scope = scope();
        let message = message();
        let mut polls = Polls::default();
        polls.fixture(scope.clone(), &message, details());
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                super::super::media::show(
                    ui,
                    &message,
                    scope.generation,
                    None,
                    285.0,
                    Some(Access {
                        scope: &scope,
                        polls: &mut polls,
                        worker: None,
                    }),
                );
            });
        });
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                _ => None,
            })
            .collect();
        for label in [
            "Thời gian họp nhóm phù hợp?",
            "Bình chọn ẩn danh · Đã đóng",
            "Sáng thứ Hai",
            "Chiều thứ Tư",
            "Số phiếu chưa hiển thị.",
        ] {
            assert!(labels.contains(&label), "Missing label: {label}");
        }
        assert_eq!(
            labels.iter().filter(|label| **label == "0 phiếu").count(),
            1
        );
        assert!(output.platform_output.open_url.is_none());
    }

    #[test]
    fn poll_card_explains_when_results_are_hidden_before_voting() {
        let ctx = egui::Context::default();
        visuals::install(&ctx);
        let mut detail = details();
        detail.closed = false;
        detail.joined = Some(false);
        detail.can_vote = true;
        detail.results_withheld = true;
        for option in &mut detail.options {
            option.votes = None;
        }
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                options(ui, &detail, true, true, &mut VoteState::Ready);
            });
        });
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(labels.contains(&RESULTS_WITHHELD));
        assert!(!labels.contains(&"Số phiếu chưa hiển thị."));
        assert!(!labels.iter().any(|label| label.starts_with("0 phiếu")));
    }

    #[test]
    fn vote_requires_choice_then_confirmation_and_ignores_wrong_completion() {
        verify_vote(false);
    }

    #[test]
    fn adding_an_option_requires_explicit_save_and_rejects_stale_reply() {
        let ctx = egui::Context::default();
        visuals::install(&ctx);
        let scope = scope();
        let message = message();
        let messages = std::slice::from_ref(&message);
        let mut detail = details();
        detail.closed = false;
        detail.can_add_option = true;
        let mut polls = Polls::default();
        polls.fixture(scope.clone(), &message, detail);
        let (worker, mut receiver, _) = LiveWorker::presentation_fixture("11");
        {
            let mut frame = |events| {
                vote_frame(
                    &ctx,
                    &message,
                    Access {
                        scope: &scope,
                        polls: &mut polls,
                        worker: Some(&worker),
                    },
                    events,
                )
            };
            frame(Vec::new());
            let output = frame(Vec::new());
            click_vote(&mut frame, &output, "Thêm phương án");
            let output = frame(Vec::new());
            click_vote(&mut frame, &output, "Nhập phương án mới");
            let output = frame(vec![egui::Event::Text("Chiều thứ Bảy".into())]);
            assert!(receiver.try_recv().is_err());
            click_vote(&mut frame, &output, "Lưu phương án");
        }
        let LiveCommand::AddPollOption {
            request_id,
            poll_id,
            text,
            ..
        } = receiver.try_recv().unwrap()
        else {
            panic!("expected option command")
        };
        assert_eq!((poll_id, text.as_str()), (81, "Chiều thứ Bảy"));
        let completion = |generation| LiveEvent::PollOptionAdded {
            account_id: scope.account.clone(),
            thread: scope.thread.clone(),
            message_id: message.id.clone(),
            poll_id: Some(81),
            request_id,
            generation,
            privacy_revision: scope.privacy_revision,
            outcome: PollOptionOutcome::Unknown,
            detail: None,
        };
        polls.observe(completion(scope.generation + 1), Some(&scope), messages);
        assert!(polls.view.as_ref().unwrap().addition.sending);
        polls.observe(completion(scope.generation), Some(&scope), messages);
        assert!(!polls.view.as_ref().unwrap().addition.sending);
        assert_eq!(polls.view.as_ref().unwrap().addition.text, "Chiều thứ Bảy");
        let mut frame = |events| {
            vote_frame(
                &ctx,
                &message,
                Access {
                    scope: &scope,
                    polls: &mut polls,
                    worker: Some(&worker),
                },
                events,
            )
        };
        let output = frame(Vec::new());
        click_vote(&mut frame, &output, "Cập nhật bình chọn");
        assert!(matches!(
            receiver.try_recv().unwrap(),
            LiveCommand::LoadPollDetail { .. }
        ));
    }

    #[test]
    fn closing_poll_requires_confirmation_and_uncertain_close_allows_refresh() {
        let ctx = egui::Context::default();
        visuals::install(&ctx);
        let scope = scope();
        let message = message();
        let messages = std::slice::from_ref(&message);
        let mut detail = details();
        detail.closed = false;
        detail.can_close = true;
        detail.can_vote = true;
        detail.joined = Some(false);
        let mut polls = Polls::default();
        polls.fixture(scope.clone(), &message, detail.clone());
        let (worker, mut receiver, _) = LiveWorker::presentation_fixture("11");
        let render = |polls: &mut Polls, events| {
            vote_frame(
                &ctx,
                &message,
                Access {
                    scope: &scope,
                    polls,
                    worker: Some(&worker),
                },
                events,
            )
        };
        let labels_include = |output: &egui::FullOutput, label| {
            output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == label)
        })
        };
        {
            let mut frame = |events| render(&mut polls, events);
            let output = frame(Vec::new());
            click_vote(&mut frame, &output, CLOSE_POLL);
            let confirming = frame(Vec::new());
            assert!(labels_include(&confirming, CONFIRM_CLOSE));
            assert!(receiver.try_recv().is_err());
            click_vote(&mut frame, &confirming, "Hủy");
            let ready = frame(Vec::new());
            assert!(receiver.try_recv().is_err());
            click_vote(&mut frame, &ready, CLOSE_POLL);
            let confirming = frame(Vec::new());
            click_vote(&mut frame, &confirming, CONFIRM_CLOSE);
        }
        assert!(
            matches!(receiver.try_recv().unwrap(), LiveCommand::ClosePoll {request_id: 2, poll_id: 81, thread, message_id, generation: 8, privacy_revision: 3} if thread == "g:22" && message_id == "901")
        );
        let completion = |request_id, outcome| LiveEvent::PollCloseFinished {
            account_id: scope.account.clone(),
            request_id,
            generation: scope.generation,
            thread: scope.thread.clone(),
            message_id: message.id.clone(),
            privacy_revision: scope.privacy_revision,
            poll_id: Some(81),
            outcome,
            detail: None,
        };
        polls.observe(
            completion(1, PollCloseOutcome::Unknown),
            Some(&scope),
            messages,
        );
        assert!(matches!(
            polls.view.as_ref().unwrap().close,
            CloseState::Sending
        ));
        polls.observe(
            completion(2, PollCloseOutcome::Unknown),
            Some(&scope),
            messages,
        );
        let mut frame = |events| render(&mut polls, events);
        let unknown = frame(Vec::new());
        assert!(labels_include(&unknown, CLOSE_UNKNOWN));
        assert!(!labels_include(&unknown, CLOSE_POLL));
        assert!(labels_include(&unknown, "Gửi phiếu"));
        click_vote(&mut frame, &unknown, "Cập nhật bình chọn");
        assert!(matches!(
            receiver.try_recv().unwrap(),
            LiveCommand::LoadPollDetail { request_id: 3, .. }
        ));
    }

    #[test]
    fn multi_vote_toggles_and_confirms_exact_choices_in_poll_order() {
        verify_vote(true);
    }

    fn vote_frame(
        ctx: &egui::Context,
        message: &Message,
        access: Access<'_>,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let Access {
            scope,
            polls,
            worker,
        } = access;
        ctx.run(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    super::super::media::show(
                        ui,
                        message,
                        scope.generation,
                        None,
                        285.0,
                        Some(Access {
                            scope,
                            polls,
                            worker,
                        }),
                    );
                });
            },
        )
    }

    fn click_vote(
        frame: &mut impl FnMut(Vec<egui::Event>) -> egui::FullOutput,
        output: &egui::FullOutput,
        label: &str,
    ) -> egui::FullOutput {
        let pos = output
            .shapes
            .iter()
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

    fn verify_vote(multiple: bool) {
        let ctx = egui::Context::default();
        visuals::install(&ctx);
        let scope = scope();
        let message = message();
        let mut details = details();
        details.closed = false;
        details.allow_multi_choices = multiple;
        details.joined = Some(false);
        details.can_vote = true;
        let mut polls = Polls::default();
        polls.fixture(scope.clone(), &message, details);
        let (worker, mut receiver, _event_sender) = LiveWorker::presentation_fixture("11");
        let mut frame = |events| {
            vote_frame(
                &ctx,
                &message,
                Access {
                    scope: &scope,
                    polls: &mut polls,
                    worker: Some(&worker),
                },
                events,
            )
        };
        let output = frame(Vec::new());
        let mut click = |output: &egui::FullOutput, label| click_vote(&mut frame, output, label);
        let output = click(&output, "Gửi phiếu");
        assert!(receiver.try_recv().is_err());

        let mut chosen = click(&output, "Chiều thứ Tư");
        if multiple {
            let empty = click(&chosen, "Chiều thứ Tư");
            let empty = click(&empty, "Gửi phiếu");
            assert!(receiver.try_recv().is_err());
            chosen = click(&empty, "Chiều thứ Tư");
        }
        let chosen = click(&chosen, "Sáng thứ Hai");
        assert!(receiver.try_recv().is_err());

        let sending = click(&chosen, "Gửi phiếu");
        click(&sending, "Cập nhật bình chọn");
        let LiveCommand::VotePoll {
            request_id,
            generation,
            privacy_revision,
            thread,
            message_id,
            poll_id,
            choices,
            previous,
        } = receiver.try_recv().unwrap()
        else {
            panic!("expected the explicitly confirmed vote");
        };
        assert!(previous.is_none());
        assert_eq!(
            (generation, privacy_revision),
            (scope.generation, scope.privacy_revision)
        );
        assert_eq!(
            (thread.as_str(), message_id.as_str(), poll_id),
            ("g:22", "901", 81)
        );
        let mut expected = vec![(1, "Sáng thứ Hai".into())];
        if multiple {
            expected.push((2, "Chiều thứ Tư".into()));
        }
        assert_eq!(choices, expected);
        assert!(receiver.try_recv().is_err());

        let completion = |poll_id, outcome| LiveEvent::PollVoteFinished {
            account_id: scope.account.clone(),
            thread: scope.thread.clone(),
            generation: scope.generation,
            privacy_revision: scope.privacy_revision,
            message_id: message.id.clone(),
            poll_id: Some(poll_id),
            request_id,
            outcome,
            detail: None,
        };
        let messages = std::slice::from_ref(&message);
        polls.observe(
            completion(88, PollVoteOutcome::Accepted),
            Some(&scope),
            messages,
        );
        assert!(matches!(
            polls.view.as_ref().unwrap().vote,
            VoteState::Sending(ref submission) if submission.choices == expected
        ));
        polls.observe(
            completion(81, PollVoteOutcome::Unknown),
            Some(&scope),
            messages,
        );
        assert!(!polls.view.as_ref().unwrap().vote.lets_choose());
    }

    #[test]
    fn refresh_only_accepts_an_unknown_vote_when_the_whole_choice_set_matches() {
        let mut detail = details();
        detail.allow_multi_choices = true;
        detail.joined = Some(true);
        detail.options[0].voted = true;
        let pending = || VoteState::Finished {
            submission: Submission {
                previous: None,
                choices: vec![(1, "Sáng thứ Hai".into()), (2, "Chiều thứ Tư".into())],
            },
            outcome: PollVoteOutcome::Unknown,
        };

        let mut subset = pending();
        subset.refreshed(&detail);
        assert!(matches!(
            subset,
            VoteState::Finished {
                outcome: PollVoteOutcome::Joined,
                ..
            }
        ));

        let mut exact = pending();
        detail.options[1].voted = true;
        detail.options.swap(0, 1);
        exact.refreshed(&detail);
        assert!(matches!(
            exact,
            VoteState::Finished {
                outcome: PollVoteOutcome::Accepted,
                ..
            }
        ));
    }

    #[test]
    fn vote_edit_and_withdraw_send_only_after_explicit_confirmation() {
        for withdraw in [false, true] {
            let ctx = egui::Context::default();
            visuals::install(&ctx);
            let scope = scope();
            let message = message();
            let mut detail = details();
            detail.closed = false;
            detail.joined = Some(true);
            detail.can_edit_vote = true;
            detail.options[0].voted = true;
            let mut polls = Polls::default();
            polls.fixture(scope.clone(), &message, detail);
            let (worker, mut receiver, _event_sender) = LiveWorker::presentation_fixture("11");
            let mut frame = |events| {
                vote_frame(
                    &ctx,
                    &message,
                    Access {
                        scope: &scope,
                        polls: &mut polls,
                        worker: Some(&worker),
                    },
                    events,
                )
            };
            let resting = frame(Vec::new());
            click_vote(&mut frame, &resting, "Đổi phiếu");
            let editing = frame(Vec::new());
            let disabled = click_vote(&mut frame, &editing, "Lưu phiếu");
            assert!(receiver.try_recv().is_err());
            let (action, confirmation) = if withdraw {
                ("Bỏ chọn tất cả", "Rút phiếu")
            } else {
                ("Chiều thứ Tư", "Lưu phiếu")
            };
            click_vote(&mut frame, &disabled, action);
            assert!(receiver.try_recv().is_err());
            let prepared = frame(Vec::new());
            click_vote(&mut frame, &prepared, confirmation);
            let LiveCommand::VotePoll {
                previous, choices, ..
            } = receiver.try_recv().unwrap()
            else {
                panic!("expected explicit vote update");
            };
            assert_eq!(previous, Some(vec![(1, "Sáng thứ Hai".into())]));
            assert_eq!(
                choices,
                if withdraw {
                    vec![]
                } else {
                    vec![(2, "Chiều thứ Tư".into())]
                }
            );
            assert!(receiver.try_recv().is_err());
        }
    }

    #[test]
    fn pending_withdrawal_needs_confirmed_refresh_before_reenabling_vote() {
        let mut vote = VoteState::Finished {
            submission: Submission {
                previous: Some(vec![(1, "Sáng thứ Hai".into())]),
                choices: vec![],
            },
            outcome: PollVoteOutcome::Unknown,
        };
        let mut detail = details();
        detail.closed = false;
        detail.can_vote = true;
        detail.joined = Some(false);
        detail.vote_pending = true;
        vote.refreshed(&detail);
        assert!(!vote.can_choose(&detail));
        assert!(matches!(
            vote,
            VoteState::Finished {
                outcome: PollVoteOutcome::Unknown,
                ..
            }
        ));
        detail.vote_pending = false;
        vote.refreshed(&detail);
        assert!(vote.can_choose(&detail));
        assert!(matches!(
            vote,
            VoteState::Finished {
                outcome: PollVoteOutcome::Accepted,
                ..
            }
        ));
    }
}

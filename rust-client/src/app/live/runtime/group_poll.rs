//! Manual poll requests bound to the active group and stored notice.
use super::*;
use crate::{
    domain::poll::{
        valid_choices, vote_selection_digest, PollDetails, PollVoteSettlement, PollVoteState,
    },
    protocol::group_poll as poll,
    store::PollChangeSettlement,
};
use tokio::{task::JoinHandle, time::Instant};

const DEADLINE: Duration = Duration::from_secs(25);
const UNAVAILABLE: &str = "Chưa thể xem chi tiết bình chọn trong hội thoại này.";
const FAILED: &str = "Không tải được chi tiết bình chọn. Bạn có thể thử lại.";

#[derive(Clone)]
struct Request {
    id: u64,
    generation: u64,
    message_id: String,
    group: Arc<group_roster::Request>,
    action: Action,
}

#[derive(Clone)]
enum Action {
    Read,
    Add {
        poll_id: u64,
        text: String,
    },
    Close {
        poll_id: u64,
    },
    Vote {
        poll_id: u64,
        choices: Vec<(u64, String)>,
        previous: Option<Vec<(u64, String)>>,
    },
}

enum Response {
    Detail(PollDetails),
    Add(PollOptionOutcome, Option<PollDetails>),
    Close(PollCloseOutcome, Option<PollDetails>),
    Vote(PollVoteOutcome, Option<PollDetails>),
}

#[derive(Clone, Copy)]
enum Reservation {
    First,
    Change([u8; 32]),
}

impl Request {
    async fn current_poll(
        &self,
        db: &DatabaseHandle,
        account: &str,
        privacy: &Arc<std::sync::RwLock<privacy::Projection>>,
    ) -> Result<Option<u64>> {
        let request = self.clone();
        let account = account.to_owned();
        let privacy = privacy.clone();
        db.call_with(StorageOperation::LoadHistory, move |store| {
            if !request.group.permits(&privacy) {
                return Ok(None);
            }
            store.poll_detail_target(&account, &request.group.thread, &request.message_id)
        })
        .await
    }

    async fn finish(
        self,
        events: &Events,
        poll_id: Option<u64>,
        result: Result<Response, &'static str>,
    ) -> Result<()> {
        if matches!(self.action, Action::Add { .. }) {
            let (outcome, detail) = match result {
                Ok(Response::Add(outcome, detail)) => (outcome, detail),
                _ => (PollOptionOutcome::Unavailable, None),
            };
            return events
                .emit(LiveEvent::PollOptionAdded {
                    account_id: events.account.clone(),
                    request_id: self.id,
                    generation: self.generation,
                    thread: self.group.thread.clone(),
                    message_id: self.message_id,
                    privacy_revision: self.group.privacy_revision,
                    poll_id,
                    outcome,
                    detail,
                })
                .await;
        }
        if matches!(self.action, Action::Close { .. }) {
            let (outcome, detail) = match result {
                Ok(Response::Close(outcome, detail)) => (outcome, detail),
                _ => (PollCloseOutcome::Unavailable, None),
            };
            return events
                .emit(LiveEvent::PollCloseFinished {
                    account_id: events.account.clone(),
                    request_id: self.id,
                    generation: self.generation,
                    thread: self.group.thread.clone(),
                    message_id: self.message_id,
                    privacy_revision: self.group.privacy_revision,
                    poll_id,
                    outcome,
                    detail,
                })
                .await;
        }
        if matches!(self.action, Action::Vote { .. }) {
            let (outcome, detail) = match result {
                Ok(Response::Vote(outcome, detail)) => (outcome, detail),
                _ => (PollVoteOutcome::Unavailable, None),
            };
            return events
                .emit(LiveEvent::PollVoteFinished {
                    account_id: events.account.clone(),
                    request_id: self.id,
                    generation: self.generation,
                    thread: self.group.thread.clone(),
                    message_id: self.message_id,
                    privacy_revision: self.group.privacy_revision,
                    poll_id,
                    outcome,
                    detail,
                })
                .await;
        }
        let (poll_id, detail, notice) = match result {
            Ok(Response::Detail(detail)) => (poll_id, Some(detail), None),
            Err(notice) => (None, None, Some(notice)),
            Ok(Response::Add(..) | Response::Close(..) | Response::Vote(..)) => {
                unreachable!("read-only request returned a mutation result")
            }
        };
        events
            .emit(LiveEvent::PollDetail {
                account_id: events.account.clone(),
                request_id: self.id,
                generation: self.generation,
                thread: self.group.thread.clone(),
                message_id: self.message_id,
                privacy_revision: self.group.privacy_revision,
                poll_id,
                detail,
                notice,
            })
            .await
    }

    async fn settle_vote(&self, task: &Task, settlement: PollVoteSettlement) -> Result<()> {
        let account = task.session.account_id().to_owned();
        let thread = self.group.thread.clone();
        let message = self.message_id.clone();
        let id = task.poll_id;
        task.database
            .call_with(StorageOperation::PersistAck, move |store| {
                store.settle_poll_vote(&account, &thread, &message, id, settlement)
            })
            .await
    }

    async fn settle_change(
        &self,
        task: &Task,
        digest: [u8; 32],
        settlement: PollChangeSettlement,
    ) -> Result<bool> {
        let account = task.session.account_id().to_owned();
        let request = self.clone();
        let policy = task.policy.clone();
        let poll_id = task.poll_id;
        task.database
            .call_with(StorageOperation::PersistAck, move |store| {
                if matches!(settlement, PollChangeSettlement::Confirmed { .. })
                    && (!request.group.permits(&policy)
                        || store.poll_detail_target(
                            &account,
                            &request.group.thread,
                            &request.message_id,
                        )? != Some(poll_id))
                {
                    return Ok(false);
                }
                store.settle_poll_change(
                    &account,
                    &request.group.thread,
                    &request.message_id,
                    poll_id,
                    digest,
                    settlement,
                )
            })
            .await
    }

    async fn release(&self, task: &Task, reservation: Reservation) -> Result<()> {
        match reservation {
            Reservation::First => {
                self.settle_vote(task, PollVoteSettlement::NotDispatched)
                    .await
            }
            Reservation::Change(digest) => {
                self.settle_change(task, digest, PollChangeSettlement::NotDispatched)
                    .await?;
                Ok(())
            }
        }
    }
}

struct Snapshot {
    detail: PollDetails,
    expiry: Option<i64>,
    selection: Option<([u8; 32], bool)>,
    close_evidence: Option<poll::CloseEvidence>,
    add_allowed: bool,
}

impl Snapshot {
    fn server_closed(&self) -> bool {
        self.close_evidence
            .as_ref()
            .is_some_and(|proof| proof.closed)
    }
}

struct Task {
    url: Url,
    target: Target,
    poll_id: u64,
    database: DatabaseHandle,
    policy: Arc<std::sync::RwLock<privacy::Projection>>,
    session: Arc<VerifiedSession>,
    client: reqwest::Client,
    vote_client: reqwest::Client,
}

impl Task {
    async fn settle_add(
        &self,
        request: &Request,
        digest: [u8; 32],
        confirmed: bool,
    ) -> Result<bool> {
        let account = self.session.account_id().to_owned();
        let request = request.clone();
        let policy = self.policy.clone();
        let id = self.poll_id;
        self.database
            .call_with(StorageOperation::PersistAck, move |store| {
                if confirmed
                    && (!request.group.permits(&policy)
                        || store.poll_detail_target(
                            &account,
                            &request.group.thread,
                            &request.message_id,
                        )? != Some(id))
                {
                    return Ok(false);
                }
                store.release_poll_option(&account, &request.group.thread, id, digest)?;
                Ok(true)
            })
            .await
    }

    async fn run_add(
        &self,
        request: &Request,
        membership: &group_roster::Proof,
        read_url: Url,
        snapshot: Snapshot,
        text: &str,
    ) -> Result<Response> {
        if snapshot.detail.option_add_pending {
            return Ok(Response::Add(
                PollOptionOutcome::Unknown,
                Some(snapshot.detail),
            ));
        }
        if !snapshot.detail.can_add_option
            || !poll::valid_new_option(text)
            || snapshot
                .detail
                .options
                .iter()
                .any(|row| row.text.trim() == text.trim())
        {
            return Ok(Response::Add(
                PollOptionOutcome::Unavailable,
                Some(snapshot.detail),
            ));
        }
        let selected: Vec<_> = snapshot
            .detail
            .options
            .iter()
            .filter(|row| row.voted)
            .map(|row| row.option_id)
            .collect();
        if snapshot.detail.joined != Some(!selected.is_empty())
            || (!snapshot.detail.allow_multi_choices && selected.len() > 1)
        {
            return Ok(Response::Add(
                PollOptionOutcome::Unavailable,
                Some(snapshot.detail),
            ));
        }
        let url = self.url_for(
            poll::ADD_OPTION_PATH,
            poll::add_option_parameters(self.poll_id, text, &selected)?,
        )?;
        let digest = poll::option_add_digest(&snapshot.detail, text);
        let account = self.session.account_id().to_owned();
        let thread = request.group.thread.clone();
        let message = request.message_id.clone();
        let id = self.poll_id;
        if !self.scope_is_current(request).await? {
            return Ok(Response::Add(PollOptionOutcome::Unavailable, None));
        }
        let reserved = self
            .database
            .call_with(StorageOperation::PrepareOutgoing, move |store| {
                store.reserve_poll_option(&account, &thread, &message, id, digest)
            })
            .await?;
        if !reserved {
            return Ok(Response::Add(PollOptionOutcome::Unknown, None));
        }
        if !matches!(self.scope_is_current(request).await, Ok(true))
            || !membership.applies(&request.group, self.session.account_id())
            || !poll::current(snapshot.expiry, now_ms())
        {
            self.settle_add(request, digest, false).await?;
            return Ok(Response::Add(PollOptionOutcome::Unavailable, None));
        }
        let _ = tokio::time::timeout(
            DEADLINE,
            authenticated_request(&self.vote_client, &self.session, url, None),
        )
        .await;
        let latest = tokio::time::timeout(DEADLINE, self.read(read_url))
            .await
            .ok()
            .and_then(Result::ok);
        let Some(mut latest) = latest else {
            return Ok(Response::Add(PollOptionOutcome::Unknown, None));
        };
        if latest.close_evidence.is_some()
            && latest.add_allowed
            && poll::confirms_option_add(&snapshot.detail, &latest.detail, text)
            && matches!(self.settle_add(request, digest, true).await, Ok(true))
        {
            if self
                .apply_state(request, membership, &mut latest)
                .await
                .is_err()
            {
                return Ok(Response::Add(PollOptionOutcome::Unknown, None));
            }
            return Ok(Response::Add(
                PollOptionOutcome::Accepted,
                Some(latest.detail),
            ));
        }
        latest.detail.option_add_pending = true;
        latest.detail.can_add_option = false;
        Ok(Response::Add(
            PollOptionOutcome::Unknown,
            Some(latest.detail),
        ))
    }

    fn url_for(&self, path: &str, params: Value) -> Result<Url> {
        let mut url = self.url.clone();
        wire::validate_origin(&url, "https")?;
        url.set_path(path);
        let params = self
            .session
            .encrypt_payload(&serde_json::to_vec(&params)?)?;
        url.query_pairs_mut()
            .append_pair("zpw_ver", wire::API_VERSION)
            .append_pair("zpw_type", self.session.client_type().api_type())
            .append_pair("params", &params);
        Ok(url)
    }

    async fn read(&self, url: Url) -> Result<Snapshot> {
        let response = authenticated_request(&self.client, &self.session, url, None).await?;
        let detail = poll::detail(&response, &self.target, self.poll_id, now_ms())?;
        Ok(Snapshot {
            add_allowed: poll::option_add_allowed(&response, &self.target, self.poll_id),
            selection: poll::confirmed_vote_selection(&response, &detail),
            close_evidence: poll::close_evidence(&response, &self.target, self.poll_id),
            detail,
            expiry: poll::expiry(&response),
        })
    }

    async fn scope_is_current(&self, request: &Request) -> Result<bool> {
        Ok(request
            .current_poll(&self.database, self.session.account_id(), &self.policy)
            .await?
            == Some(self.poll_id)
            && request.group.permits(&self.policy))
    }

    async fn apply_state(
        &self,
        request: &Request,
        membership: &group_roster::Proof,
        snapshot: &mut Snapshot,
    ) -> Result<()> {
        let account = self.session.account_id().to_owned();
        let thread = request.group.thread.clone();
        let poll_id = self.poll_id;
        let (mut state, mut change, mut close_pending) = self
            .database
            .call_with(StorageOperation::LoadHistory, move |store| {
                Ok((
                    store.poll_vote_state(&account, poll_id)?,
                    store.poll_change_digest(&account, poll_id)?,
                    store.poll_close_pending(&account, &thread, poll_id)?,
                ))
            })
            .await?;
        if let (Some(expected), Some((observed, withdrawn))) = (change, snapshot.selection) {
            if expected == observed
                && request
                    .settle_change(
                        self,
                        expected,
                        PollChangeSettlement::Confirmed { withdrawn },
                    )
                    .await?
            {
                change = None;
                if withdrawn {
                    state = None;
                }
            }
        }
        if state == Some(PollVoteState::Pending) && snapshot.detail.joined == Some(true) {
            request
                .settle_vote(self, PollVoteSettlement::Joined)
                .await?;
            state = Some(PollVoteState::Joined);
        }
        if close_pending && snapshot.server_closed() && self.release_close(request, true).await? {
            close_pending = false;
        }
        let account_owned = self.session.account_id().to_owned();
        let thread = request.group.thread.clone();
        let id = self.poll_id;
        let pending = self
            .database
            .call_with(StorageOperation::LoadHistory, move |store| {
                store.poll_option_pending(&account_owned, &thread, id)
            })
            .await?;
        let account = self.session.account_id();
        let detail = &mut snapshot.detail;
        detail.option_add_pending = pending;
        detail.can_add_option = !pending
            && !close_pending
            && !detail.closed
            && !detail.vote_pending
            && membership.applies(&request.group, account)
            && request.group.permits(&self.policy)
            && snapshot.add_allowed
            && poll::current(snapshot.expiry, now_ms())
            && detail.options.len() < crate::domain::poll::MAX_POLL_OPTIONS;
        detail.close_pending = close_pending;
        detail.can_close = !close_pending
            && !detail.closed
            && poll::current(snapshot.expiry, now_ms())
            && membership.applies(&request.group, account)
            && request.group.permits(&self.policy)
            && snapshot.close_evidence.as_ref().is_some_and(|proof| {
                proof.creator.as_deref() == Some(account) || membership.is_admin(account)
            });
        detail.vote_pending = change.is_some() || state == Some(PollVoteState::Pending);
        detail.can_vote &= !detail.vote_pending && state.is_none();
        detail.can_edit_vote &= !detail.vote_pending;
        detail.can_add_option &= !detail.vote_pending;
        Ok(())
    }

    async fn release_close(&self, request: &Request, confirmed: bool) -> Result<bool> {
        let account = self.session.account_id().to_owned();
        let request = request.clone();
        let policy = self.policy.clone();
        let poll_id = self.poll_id;
        self.database
            .call_with(StorageOperation::PersistAck, move |store| {
                let thread = &request.group.thread;
                if confirmed
                    && (!request.group.permits(&policy)
                        || store.poll_detail_target(&account, thread, &request.message_id)?
                            != Some(poll_id))
                {
                    return Ok(false);
                }
                store.release_poll_close(&account, thread, poll_id)?;
                Ok(true)
            })
            .await
    }

    async fn run_close(
        &self,
        request: &Request,
        membership: &group_roster::Proof,
        read_url: Url,
        mut snapshot: Snapshot,
    ) -> Result<Response> {
        if snapshot.detail.close_pending {
            return Ok(Response::Close(
                PollCloseOutcome::Unknown,
                Some(snapshot.detail),
            ));
        }
        if !snapshot.detail.can_close {
            return Ok(Response::Close(
                PollCloseOutcome::Unavailable,
                Some(snapshot.detail),
            ));
        }
        if !self.scope_is_current(request).await? {
            return Ok(Response::Close(PollCloseOutcome::Unavailable, None));
        }
        let (url, body) = group_roster::prepare_post(
            &self.session,
            poll::SERVICE,
            poll::CLOSE_PATH,
            poll::parameters(self.poll_id, self.session.imei())?,
        )?;
        let account = self.session.account_id().to_owned();
        let thread = request.group.thread.clone();
        let message = request.message_id.clone();
        let poll_id = self.poll_id;
        let reserved = self
            .database
            .call_with(StorageOperation::PrepareOutgoing, move |store| {
                store.reserve_poll_close(&account, &thread, &message, poll_id)
            })
            .await?;
        if !reserved {
            self.apply_state(request, membership, &mut snapshot).await?;
            let outcome = if snapshot.detail.close_pending {
                PollCloseOutcome::Unknown
            } else {
                PollCloseOutcome::Unavailable
            };
            return Ok(Response::Close(outcome, Some(snapshot.detail)));
        }

        if !matches!(self.scope_is_current(request).await, Ok(true))
            || !membership.applies(&request.group, self.session.account_id())
            || !poll::current(snapshot.expiry, now_ms())
        {
            self.release_close(request, false).await?;
            return Ok(Response::Close(PollCloseOutcome::Unavailable, None));
        }
        // The receipt does not prove that state changed. A lost reply may
        // mean it did, so retain the reservation until a scoped read.
        let _ = tokio::time::timeout(
            DEADLINE,
            authenticated_request(&self.vote_client, &self.session, url, Some(body)),
        )
        .await;
        let latest = if matches!(self.scope_is_current(request).await, Ok(true)) {
            tokio::time::timeout(DEADLINE, self.read(read_url))
                .await
                .ok()
                .and_then(Result::ok)
        } else {
            None
        };
        let Some(mut latest) = latest else {
            return Ok(Response::Close(PollCloseOutcome::Unknown, None));
        };
        if self
            .apply_state(request, membership, &mut latest)
            .await
            .is_err()
        {
            return Ok(Response::Close(PollCloseOutcome::Unknown, None));
        }
        if latest.server_closed() && !latest.detail.close_pending {
            return Ok(Response::Close(
                PollCloseOutcome::Accepted,
                Some(latest.detail),
            ));
        }
        latest.detail.can_close = false;
        latest.detail.close_pending = true;
        Ok(Response::Close(
            PollCloseOutcome::Unknown,
            Some(latest.detail),
        ))
    }

    async fn reserve(&self, request: &Request, reservation: Reservation) -> Result<bool> {
        let account = self.session.account_id().to_owned();
        let thread = request.group.thread.clone();
        let message = request.message_id.clone();
        let id = self.poll_id;
        self.database
            .call_with(
                StorageOperation::PrepareOutgoing,
                move |store| match reservation {
                    Reservation::First => store.reserve_poll_vote(&account, &thread, &message, id),
                    Reservation::Change(digest) => {
                        store.reserve_poll_change(&account, &thread, &message, id, digest)
                    }
                },
            )
            .await
    }

    async fn run(&self, request: &Request) -> Result<Response> {
        let read_url = self.url_for(
            poll::PATH,
            poll::parameters(self.poll_id, self.session.imei())?,
        )?;
        let (membership, mut snapshot) = tokio::time::timeout(DEADLINE, async {
            let (visibility, membership) = tokio::try_join!(
                verify_group(&self.client, &self.session, &self.target),
                group_roster::verify_members(
                    &self.client,
                    &self.session,
                    &self.policy,
                    &request.group
                ),
            )?;
            if visibility != 0
                || !membership.applies(&request.group, self.session.account_id())
                || !self.scope_is_current(request).await?
            {
                return Err(WireError::Unsupported.into());
            }
            let snapshot = self.read(read_url.clone()).await?;
            Ok::<_, anyhow::Error>((membership, snapshot))
        })
        .await??;
        self.apply_state(request, &membership, &mut snapshot)
            .await?;
        if let Action::Add { text, .. } = &request.action {
            return self
                .run_add(request, &membership, read_url, snapshot, text)
                .await;
        }
        if matches!(request.action, Action::Close { .. }) {
            return self
                .run_close(request, &membership, read_url, snapshot)
                .await;
        }
        let Action::Vote {
            choices, previous, ..
        } = &request.action
        else {
            return Ok(Response::Detail(snapshot.detail));
        };
        let detail = &snapshot.detail;
        if detail.vote_pending {
            return Ok(Response::Vote(
                PollVoteOutcome::Unknown,
                Some(snapshot.detail),
            ));
        }
        let reservation = match previous {
            None if detail.joined == Some(true) => {
                return Ok(Response::Vote(
                    PollVoteOutcome::Joined,
                    Some(snapshot.detail),
                ));
            }
            None if detail.can_vote && valid_choices(choices) => Reservation::First,
            Some(previous)
                if detail.can_edit_vote
                    && valid_choices(previous)
                    && detail.matches_votes(previous)
                    && (choices.is_empty() || valid_choices(choices))
                    && !detail.matches_vote_change(choices) =>
            {
                Reservation::Change(vote_selection_digest(choices))
            }
            _ => {
                return Ok(Response::Vote(
                    PollVoteOutcome::Unavailable,
                    Some(snapshot.detail),
                ));
            }
        };
        if (!detail.allow_multi_choices && choices.len() > 1)
            || !choices.iter().all(|(id, text)| {
                detail
                    .options
                    .iter()
                    .any(|option| option.option_id == *id && option.text == *text)
            })
        {
            return Ok(Response::Vote(
                PollVoteOutcome::Unavailable,
                Some(snapshot.detail),
            ));
        }
        let option_ids: Vec<_> = choices.iter().map(|(id, _)| *id).collect();
        let vote_url = self.url_for(
            poll::VOTE_PATH,
            poll::vote_parameters(self.poll_id, &option_ids, self.session.imei())?,
        )?;
        if !membership.applies(&request.group, self.session.account_id())
            || !poll::current(snapshot.expiry, now_ms())
            || !self.scope_is_current(request).await?
        {
            return Ok(Response::Vote(PollVoteOutcome::Unavailable, None));
        }
        if !self.reserve(request, reservation).await? {
            self.apply_state(request, &membership, &mut snapshot)
                .await?;
            return Ok(Response::Vote(
                if snapshot.detail.vote_pending {
                    PollVoteOutcome::Unknown
                } else {
                    PollVoteOutcome::Unavailable
                },
                Some(snapshot.detail),
            ));
        }

        if !request.group.permits(&self.policy)
            || !poll::current(snapshot.expiry, now_ms())
            || !membership.applies(&request.group, self.session.account_id())
            || !matches!(self.scope_is_current(request).await, Ok(true))
        {
            request.release(self, reservation).await?;
            return Ok(Response::Vote(PollVoteOutcome::Unavailable, None));
        }
        let reply = authenticated_request(&self.vote_client, &self.session, vote_url, None).await;
        // 166 is the PC client's explicit blocked-vote rejection. Every other
        // failure can have lost the reply after the request took effect.
        let rejected = reply.as_ref().err().and_then(wire_error) == Some(&WireError::Service(166));
        if rejected {
            request.release(self, reservation).await?;
            return Ok(Response::Vote(PollVoteOutcome::Rejected, None));
        }

        // Settle against a fresh authenticated detail, even after a lost response.
        // A temporarily unjoined read cannot distinguish stale data from no vote.
        let mut latest = None;
        if matches!(self.scope_is_current(request).await, Ok(true)) {
            latest = self.read(read_url).await.ok();
        }
        if let Some(mut snapshot) = latest {
            if self
                .apply_state(request, &membership, &mut snapshot)
                .await
                .is_ok()
                && !snapshot.detail.vote_pending
            {
                let confirmed = match reservation {
                    Reservation::First if snapshot.detail.joined == Some(true) => {
                        Some(if snapshot.detail.matches_votes(choices) {
                            PollVoteOutcome::Accepted
                        } else {
                            PollVoteOutcome::Joined
                        })
                    }
                    Reservation::Change(digest)
                        if snapshot.selection.is_some_and(|(seen, _)| seen == digest) =>
                    {
                        Some(PollVoteOutcome::Accepted)
                    }
                    _ => None,
                };
                if let Some(outcome) = confirmed {
                    return Ok(Response::Vote(outcome, Some(snapshot.detail)));
                }
            }
            snapshot.detail.can_vote = false;
            snapshot.detail.can_edit_vote = false;
            snapshot.detail.vote_pending = true;
            return Ok(Response::Vote(
                PollVoteOutcome::Unknown,
                Some(snapshot.detail),
            ));
        }
        Ok(Response::Vote(PollVoteOutcome::Unknown, None))
    }
}

struct Active {
    request: Request,
    poll_id: u64,
    authenticated: Instant,
    task: JoinHandle<Result<Response>>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(super) struct Completion {
    active: Active,
    result: Result<Response>,
}

#[derive(Default)]
pub(super) struct Polls {
    active: Option<Active>,
    selected: Option<(String, u64)>,
}

impl Polls {
    pub(super) fn retain(&mut self, authenticated: Option<Instant>, events: &Events) {
        if self.active.as_ref().is_some_and(|active| {
            authenticated != Some(active.authenticated)
                || !active.request.group.permits(&events.privacy)
        }) {
            self.active = None;
        }
    }

    pub(super) async fn command(
        &mut self,
        command: LiveCommand,
        authenticated: Option<Instant>,
        db: &Database,
        events: &Events,
        session: &Arc<VerifiedSession>,
        transports: &Transports,
    ) -> Result<Option<LiveCommand>> {
        match &command {
            LiveCommand::Load {
                generation, thread, ..
            } => {
                let selected = (thread.clone(), *generation);
                if self.selected.as_ref() != Some(&selected) {
                    self.active = None;
                }
                self.selected = Some(selected);
            }
            LiveCommand::Open { .. } => {
                self.selected = None;
                self.active = None;
            }
            LiveCommand::Reconnect => self.active = None,
            _ => {}
        }
        let (request_id, generation, thread, message_id, privacy_revision, action) = match command {
            LiveCommand::LoadPollDetail {
                request_id,
                generation,
                thread,
                message_id,
                privacy_revision,
            } => (
                request_id,
                generation,
                thread,
                message_id,
                privacy_revision,
                Action::Read,
            ),
            LiveCommand::VotePoll {
                request_id,
                generation,
                thread,
                message_id,
                privacy_revision,
                poll_id,
                choices,
                previous,
            } => (
                request_id,
                generation,
                thread,
                message_id,
                privacy_revision,
                Action::Vote {
                    poll_id,
                    choices,
                    previous,
                },
            ),
            LiveCommand::AddPollOption {
                request_id,
                generation,
                thread,
                message_id,
                privacy_revision,
                poll_id,
                text,
            } => (
                request_id,
                generation,
                thread,
                message_id,
                privacy_revision,
                Action::Add { poll_id, text },
            ),
            LiveCommand::ClosePoll {
                request_id,
                generation,
                thread,
                message_id,
                privacy_revision,
                poll_id,
            } => (
                request_id,
                generation,
                thread,
                message_id,
                privacy_revision,
                Action::Close { poll_id },
            ),
            command => return Ok(Some(command)),
        };
        let selected = self
            .selected
            .as_ref()
            .is_some_and(|(current, page)| *current == thread && *page == generation);
        let request = Request {
            id: request_id,
            generation,
            message_id,
            group: Arc::new(group_roster::Request {
                thread,
                privacy_revision,
                after: None,
            }),
            action,
        };
        let allowed = request_id > 0 && selected && request.group.permits(&events.privacy);
        let input = (
            authenticated.filter(|_| allowed && self.active.is_none()),
            request.group.target(),
            root_for(session, poll::SERVICE),
        );
        let (Some(authenticated), Ok(target), Ok(url)) = input else {
            request.finish(events, None, Err(UNAVAILABLE)).await?;
            return Ok(None);
        };
        let database = db.handle()?;
        let Ok(Some(poll_id)) = request
            .current_poll(&database, &events.account, &events.privacy)
            .await
        else {
            request.finish(events, None, Err(UNAVAILABLE)).await?;
            return Ok(None);
        };
        if matches!(
            request.action,
            Action::Add {poll_id:expected,..} | Action::Close { poll_id: expected } | Action::Vote { poll_id: expected, .. }
                if expected != poll_id
        ) {
            request.finish(events, None, Err(UNAVAILABLE)).await?;
            return Ok(None);
        }
        let task = Task {
            url,
            target,
            poll_id,
            database,
            policy: events.privacy.clone(),
            session: session.clone(),
            client: transports.http.clone(),
            vote_client: transports.poll_vote_http.clone(),
        };
        let scoped = request.clone();
        self.active = Some(Active {
            request,
            poll_id,
            authenticated,
            task: tokio::spawn(async move { task.run(&scoped).await }),
        });
        Ok(None)
    }

    pub(super) async fn next(&mut self) -> Completion {
        let Some(active) = self.active.as_mut() else {
            return std::future::pending().await;
        };
        let result = (&mut active.task)
            .await
            .unwrap_or_else(|error| Err(error.into()));
        let active = self
            .active
            .take()
            .expect("completed poll request has an owner");
        Completion { active, result }
    }

    pub(super) async fn complete(
        completion: Completion,
        authenticated: Option<Instant>,
        db: &Database,
        events: &Events,
    ) -> Result<()> {
        let Completion { active, result } = completion;
        let request = active.request.clone();
        let database = db.handle()?;
        if authenticated != Some(active.authenticated)
            || !request.group.permits(&events.privacy)
            || !matches!(request.current_poll(&database, &events.account, &events.privacy).await, Ok(Some(id)) if id == active.poll_id)
            || !request.group.permits(&events.privacy)
        {
            return request.finish(events, None, Err(UNAVAILABLE)).await;
        }
        let result = match result {
            Ok(response) => Ok(response),
            Err(error) if wire_error(&error) == Some(&WireError::Unsupported) => Err(UNAVAILABLE),
            Err(error) => {
                events
                    .diagnostic(diagnostic(&error, LiveStage::Synchronization))
                    .await?;
                Err(FAILED)
            }
        };
        request.finish(events, Some(active.poll_id), result).await
    }
}

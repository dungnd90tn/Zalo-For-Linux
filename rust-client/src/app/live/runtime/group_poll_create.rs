//! Explicit poll mutations under current ordinary-group membership and privacy.
use super::*;
use crate::{
    domain::poll::PollDraft,
    protocol::{group_pins as pins, group_poll as poll},
};
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::{task::JoinHandle, time::Instant};

const DEADLINE: Duration = Duration::from_secs(25);

struct Request {
    id: u64,
    generation: u64,
    group: group_roster::Request,
}

impl Request {
    fn event(&self, account_id: String, outcome: PollCreateOutcome) -> LiveEvent {
        LiveEvent::PollCreated {
            account_id,
            request_id: self.id,
            generation: self.generation,
            thread: self.group.thread.clone(),
            privacy_revision: self.group.privacy_revision,
            outcome,
        }
    }
}

struct Task {
    database: DatabaseHandle,
    session: Arc<VerifiedSession>,
    client: reqwest::Client,
    mutation_client: reqwest::Client,
    privacy: Arc<std::sync::RwLock<privacy::Projection>>,
    request: Arc<Request>,
    cancelled: Arc<AtomicBool>,
}

impl Task {
    fn permits(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire) && self.request.group.permits(&self.privacy)
    }

    async fn run(&self, draft: PollDraft) -> PollCreateOutcome {
        self.create(draft)
            .await
            .unwrap_or(PollCreateOutcome::Unavailable)
    }

    async fn create(&self, draft: PollDraft) -> Result<PollCreateOutcome> {
        let group = &self.request.group;
        let target = group.target()?;
        let account = self.session.account_id();
        let membership =
            group_roster::verify_members(&self.client, &self.session, &self.privacy, group).await?;
        if !membership.allows_poll_creation(group, account)
            || !self.permits()
            || verify_group(&self.client, &self.session, &target).await? != 0
        {
            return Ok(PollCreateOutcome::Unavailable);
        }

        if draft.pin_on_create {
            if !membership.allows_poll_pin(group, account) || !self.permits() {
                return Ok(PollCreateOutcome::Unavailable);
            }
            let response = self.read_board(&target).await?;
            let board = pins::poll_board_snapshot(&response, &target)?;
            if board.total >= board.limit {
                return Ok(PollCreateOutcome::Unavailable);
            }
        }

        if !draft.deadline_is_future(now_ms()) {
            return Ok(PollCreateOutcome::Unavailable);
        }
        let parameters = poll::create_parameters(&target, &draft, self.session.imei())?;
        let (url, body) = group_roster::prepare_post(
            &self.session,
            poll::SERVICE,
            poll::CREATE_PATH,
            parameters,
        )?;
        let digest = draft.digest();
        let account_id = account.to_owned();
        let request = self.request.clone();
        let privacy = self.privacy.clone();
        let cancelled = self.cancelled.clone();
        if !self.permits() || !membership.allows_poll_creation(group, account) {
            return Ok(PollCreateOutcome::Unavailable);
        }
        let reserved = self
            .database
            .call_with(StorageOperation::PersistAck, move |store| {
                if cancelled.load(Ordering::Acquire) || !request.group.permits(&privacy) {
                    return Ok(None);
                }
                store
                    .reserve_poll_creation(&account_id, &request.group.thread, digest)
                    .map(Some)
            })
            .await?;
        match reserved {
            None => return Ok(PollCreateOutcome::Unavailable),
            Some(false) => return Ok(PollCreateOutcome::Unknown),
            Some(true) => {}
        }
        if !self.ordinary_group().await
            || !self.permits()
            || !membership.allows_poll_creation(group, account)
            || (draft.pin_on_create && !membership.allows_poll_pin(group, account))
            || !draft.deadline_is_future(now_ms())
        {
            self.release(digest).await?;
            return Ok(PollCreateOutcome::Unavailable);
        }

        // After dispatch a lost or uncorrelated reply does not prove that the
        // poll failed. Preserve the durable reservation and do not retry.
        let response = tokio::time::timeout(
            DEADLINE,
            authenticated_request(&self.mutation_client, &self.session, url, Some(body)),
        )
        .await;
        let Ok(Ok(response)) = response else {
            return Ok(PollCreateOutcome::Unknown);
        };
        let Ok(poll_id) = poll::created_id(&response, &target) else {
            return Ok(PollCreateOutcome::Unknown);
        };
        let _ = self.release(digest).await;
        if draft.pin_on_create {
            let pinned = if self.permits() && membership.allows_poll_pin(group, account) {
                self.read_board(&target).await.ok().is_some_and(|payload| {
                    pins::poll_is_pinned(&payload, &target, poll_id) == Ok(true)
                }) && self.permits()
            } else {
                false
            };
            return Ok(if pinned {
                PollCreateOutcome::CreatedPinned { poll_id }
            } else {
                PollCreateOutcome::CreatedPinUnconfirmed { poll_id }
            });
        }
        Ok(PollCreateOutcome::Accepted { poll_id })
    }

    async fn read_board(&self, target: &Target) -> Result<Value> {
        if !self.permits() {
            return Err(WireError::Unsupported.into());
        }
        let mut url = root_for(&self.session, "group_board")?;
        wire::validate_origin(&url, "https")?;
        url.set_path(pins::LIST_PATH);
        let parameters = pins::list_parameters(target, self.session.imei())?;
        let parameters = self
            .session
            .encrypt_payload(&serde_json::to_vec(&parameters)?)?;
        url.query_pairs_mut()
            .append_pair("zpw_ver", wire::API_VERSION)
            .append_pair("zpw_type", self.session.client_type().api_type())
            .append_pair("params", &parameters);
        tokio::time::timeout(
            DEADLINE,
            authenticated_request(&self.client, &self.session, url, None),
        )
        .await?
    }

    async fn ordinary_group(&self) -> bool {
        let account = self.session.account_id().to_owned();
        let thread = self.request.group.thread.clone();
        matches!(
            self.database
                .call_with(StorageOperation::LoadHistory, move |store| {
                    store.validate_group_scope(&account, &thread)?;
                    Ok(!store.group_write_blocked(&account, &thread)?)
                })
                .await,
            Ok(true)
        )
    }

    async fn release(&self, digest: [u8; 32]) -> Result<()> {
        let account = self.session.account_id().to_owned();
        let thread = self.request.group.thread.clone();
        self.database
            .call_with(StorageOperation::PersistAck, move |store| {
                store.release_poll_creation(&account, &thread, digest)
            })
            .await
    }
}

struct Active {
    request: Arc<Request>,
    authenticated: Instant,
    account: String,
    cancelled: Arc<AtomicBool>,
    task: JoinHandle<PollCreateOutcome>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct Creations {
    active: Option<Active>,
    selected: Option<(String, u64)>,
}

impl Creations {
    fn cancel(&self) {
        if let Some(active) = &self.active {
            active.cancelled.store(true, Ordering::Release);
        }
    }

    pub(super) fn retain(&self, authenticated: Option<Instant>, events: &Events) {
        if self.active.as_ref().is_some_and(|active| {
            authenticated != Some(active.authenticated)
                || !active.request.group.permits(&events.privacy)
        }) {
            self.cancel();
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
                    self.cancel();
                }
                self.selected = Some(selected);
            }
            LiveCommand::Open { .. } => {
                self.cancel();
                self.selected = None;
            }
            LiveCommand::Reconnect | LiveCommand::Shutdown => self.cancel(),
            _ => {}
        }
        let LiveCommand::CreatePoll {
            request_id,
            generation,
            thread,
            privacy_revision,
            draft,
        } = command
        else {
            return Ok(Some(command));
        };
        let selected = self
            .selected
            .as_ref()
            .is_some_and(|(current, page)| *current == thread && *page == generation);
        let request = Arc::new(Request {
            id: request_id,
            generation,
            group: group_roster::Request {
                thread,
                privacy_revision,
                after: None,
            },
        });
        let allowed = request_id > 0
            && selected
            && self.active.is_none()
            && draft.deadline_is_future(now_ms())
            && request.group.permits(&events.privacy)
            && request.group.target().is_ok()
            && root_for(session, poll::SERVICE).is_ok();
        let (Some(authenticated), Ok(draft)) =
            (authenticated.filter(|_| allowed), draft.validated())
        else {
            events
                .emit(request.event(events.account.clone(), PollCreateOutcome::Unavailable))
                .await?;
            return Ok(None);
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let task = Task {
            database: db.handle()?,
            session: session.clone(),
            client: transports.http.clone(),
            mutation_client: transports.poll_vote_http.clone(),
            privacy: events.privacy.clone(),
            request: request.clone(),
            cancelled: cancelled.clone(),
        };
        self.active = Some(Active {
            request,
            authenticated,
            account: events.account.clone(),
            cancelled,
            task: tokio::spawn(async move { task.run(draft).await }),
        });
        Ok(None)
    }

    pub(super) async fn next(&mut self) -> LiveEvent {
        let Some(active) = self.active.as_mut() else {
            return std::future::pending().await;
        };
        let outcome = (&mut active.task)
            .await
            .unwrap_or(PollCreateOutcome::Unknown);
        let active = self.active.take().expect("completed creation has an owner");
        active.request.event(active.account.clone(), outcome)
    }
}

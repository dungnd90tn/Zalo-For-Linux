//! Account-scoped explicit ordinary-group creation, independent of the selected chat.
use super::*;
use crate::{domain::group_create::GroupDraft, protocol::group_create as create};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::{task::JoinHandle, time::Instant};
const DEADLINE: Duration = Duration::from_secs(25);
static NEXT_CLIENT_ID: AtomicU64 = AtomicU64::new(0);

// NMlV.next uses current milliseconds and advances when the clock repeats or moves back.
fn next_client_id(counter: &AtomicU64, now: u64) -> Result<u64> {
    anyhow::ensure!(
        (1..=9_007_199_254_740_991).contains(&now),
        WireError::Invalid
    );
    let mut previous = counter.load(Ordering::Relaxed);
    loop {
        let next = previous
            .checked_add(1)
            .map(|next| next.max(now))
            .filter(|next| *next <= 9_007_199_254_740_991)
            .ok_or(WireError::Invalid)?;
        match counter.compare_exchange_weak(previous, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Ok(next),
            Err(observed) => previous = observed,
        }
    }
}

struct Request {
    id: u64,
    revision: u64,
}
impl Request {
    fn permits(&self, policy: &std::sync::RwLock<privacy::Projection>) -> bool {
        policy.read().is_ok_and(|scope| {
            scope.confirmed
                && scope.status == LivePrivacyStatus::Ready
                && scope.revision == self.revision
        })
    }
    fn event(&self, account_id: String, outcome: GroupCreateOutcome) -> LiveEvent {
        LiveEvent::GroupCreated {
            account_id,
            request_id: self.id,
            privacy_revision: self.revision,
            outcome,
        }
    }
}
struct Task {
    request: Arc<Request>,
    database: DatabaseHandle,
    session: Arc<VerifiedSession>,
    privacy: Arc<std::sync::RwLock<privacy::Projection>>,
    client: reqwest::Client,
    cancelled: Arc<AtomicBool>,
}
impl Task {
    fn permits(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire) && self.request.permits(&self.privacy)
    }
    async fn release(&self, draft: GroupDraft) -> Result<()> {
        let account = self.session.account_id().to_owned();
        self.database
            .call_with(StorageOperation::PersistAck, move |store| {
                store.release_group_creation(&account, &draft)
            })
            .await
    }
    async fn create(&self, draft: GroupDraft) -> Result<GroupCreateOutcome> {
        if !self.permits() {
            return Ok(GroupCreateOutcome::Unavailable);
        }
        let account = self.session.account_id().to_owned();
        let client_id = next_client_id(&NEXT_CLIENT_ID, u64::try_from(now_ms())?)?;
        let params = create::parameters(&draft, &account, client_id, self.session.imei())?;
        let mut url = root_for(&self.session, "group")?;
        wire::validate_origin(&url, "https")?;
        url.set_path(create::PATH);
        let encrypted = self
            .session
            .encrypt_payload(&serde_json::to_vec(&params)?)?;
        url.query_pairs_mut()
            .append_pair("zpw_ver", wire::API_VERSION)
            .append_pair("zpw_type", self.session.client_type().api_type())
            .append_pair("params", &encrypted);
        let request = self.request.clone();
        let policy = self.privacy.clone();
        let cancelled = self.cancelled.clone();
        let prepared = draft.clone();
        let reserved = self
            .database
            .call_with(StorageOperation::PrepareOutgoing, move |store| {
                if cancelled.load(Ordering::Acquire) || !request.permits(&policy) {
                    return Ok(None);
                }
                store.reserve_group_creation(&account, &prepared).map(Some)
            })
            .await?;
        match reserved {
            None => return Ok(GroupCreateOutcome::Unavailable),
            Some(false) => return Ok(GroupCreateOutcome::Unknown),
            Some(true) => {}
        }
        let account = self.session.account_id().to_owned();
        let prepared = draft.clone();
        let still_valid = self
            .database
            .call_with(StorageOperation::LoadHistory, move |store| {
                Ok(store.validate_group_creation(&account, &prepared).is_ok())
            })
            .await;
        if !matches!(still_valid, Ok(true)) || !self.permits() {
            self.release(draft).await?;
            return Ok(GroupCreateOutcome::Unavailable);
        }
        // A lost reply after this point cannot prove non-dispatch. Never automatically retry this GET.
        let response = tokio::time::timeout(
            DEADLINE,
            authenticated_request(&self.client, &self.session, url, None),
        )
        .await;
        let Ok(Ok(response)) = response else {
            return Ok(GroupCreateOutcome::Unknown);
        };
        let Ok((group_id, confirmed_members)) =
            create::created(&response, self.session.account_id(), &draft)
        else {
            return Ok(GroupCreateOutcome::Unknown);
        };
        let requested_members = draft.members.len();
        let _ = self.release(draft).await;
        Ok(GroupCreateOutcome::Created {
            group_id,
            confirmed_members,
            requested_members,
        })
    }
}
struct Active {
    request: Arc<Request>,
    authenticated: Instant,
    account: String,
    cancelled: Arc<AtomicBool>,
    task: JoinHandle<GroupCreateOutcome>,
}
impl Drop for Active {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}
#[derive(Default)]
pub(super) struct Creations {
    active: Option<Active>,
}
impl Creations {
    fn cancel(&self) {
        if let Some(active) = &self.active {
            active.cancelled.store(true, Ordering::Release);
        }
    }
    pub(super) fn retain(&self, authenticated: Option<Instant>, events: &Events) {
        if self.active.as_ref().is_some_and(|active| {
            Some(active.authenticated) != authenticated || !active.request.permits(&events.privacy)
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
        if matches!(command, LiveCommand::Reconnect | LiveCommand::Shutdown) {
            self.cancel();
        }
        let command = match command {
            LiveCommand::GroupCreateTargets {
                request_id,
                privacy_revision,
                query,
            } => {
                let request = Request {
                    id: request_id,
                    revision: privacy_revision,
                };
                let targets = if request_id > 0 && request.permits(&events.privacy) {
                    let account = events.account.clone();
                    let query_copy = query.clone();
                    db.call(move |store| store.group_create_targets(&account, &query_copy))
                        .await
                        .ok()
                } else {
                    None
                };
                events
                    .emit(LiveEvent::GroupCreateTargets {
                        account_id: events.account.clone(),
                        request_id,
                        privacy_revision,
                        query,
                        targets,
                    })
                    .await?;
                return Ok(None);
            }
            other => other,
        };
        let LiveCommand::CreateGroup {
            request_id,
            privacy_revision,
            draft,
        } = command
        else {
            return Ok(Some(command));
        };
        let request = Arc::new(Request {
            id: request_id,
            revision: privacy_revision,
        });
        let allowed = request_id > 0
            && self.active.is_none()
            && request.permits(&events.privacy)
            && root_for(session, "group").is_ok();
        let (Some(authenticated), Ok(draft)) = (
            authenticated.filter(|_| allowed),
            draft.validated(session.account_id()),
        ) else {
            events
                .emit(request.event(events.account.clone(), GroupCreateOutcome::Unavailable))
                .await?;
            return Ok(None);
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let task = Task {
            request: request.clone(),
            database: db.handle()?,
            session: session.clone(),
            privacy: events.privacy.clone(),
            client: transports.poll_vote_http.clone(),
            cancelled: cancelled.clone(),
        };
        self.active = Some(Active {
            request,
            authenticated,
            account: events.account.clone(),
            cancelled,
            task: tokio::spawn(async move {
                task.create(draft)
                    .await
                    .unwrap_or(GroupCreateOutcome::Unavailable)
            }),
        });
        Ok(None)
    }
    pub(super) async fn next(&mut self) -> LiveEvent {
        let Some(active) = self.active.as_mut() else {
            return std::future::pending().await;
        };
        let outcome = (&mut active.task)
            .await
            .unwrap_or(GroupCreateOutcome::Unknown);
        let active = self
            .active
            .take()
            .expect("completed group creation has owner");
        active.request.event(active.account.clone(), outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn client_ids_follow_numeric_milliseconds_and_advance_after_clock_repeats() {
        let counter = AtomicU64::new(0);
        assert_eq!(next_client_id(&counter, 100).unwrap(), 100);
        assert_eq!(next_client_id(&counter, 100).unwrap(), 101);
        assert_eq!(next_client_id(&counter, 90).unwrap(), 102);
        assert_eq!(next_client_id(&counter, 200).unwrap(), 200);
        assert!(next_client_id(&counter, 0).is_err());
        let exhausted = AtomicU64::new(9_007_199_254_740_991);
        assert!(next_client_id(&exhausted, 100).is_err());
    }
}

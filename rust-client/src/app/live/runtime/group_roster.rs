//! Authenticated read-only group member pages. Run on a background worker task.
use super::*;
use crate::protocol::group_roster as roster;
use tokio::time::Instant;

const DEADLINE: Duration = Duration::from_secs(10);
const MENTION_PROOF_AGE: Duration = Duration::from_secs(20);
const CURSOR_BYTES: usize = 67;

pub(super) struct Request {
    pub thread: String,
    pub privacy_revision: u64,
    pub after: Option<String>,
}

pub(super) struct Proof {
    account: String,
    thread: String,
    revision: u64,
    checked_at: Instant,
    roster: roster::VerifiedGroup,
}

impl Proof {
    pub(super) fn is_admin(&self, account: &str) -> bool {
        self.roster.is_admin(account)
    }

    pub(super) fn applies(&self, request: &Request, account: &str) -> bool {
        self.account == account
            && self.thread == request.thread
            && self.revision == request.privacy_revision
            && self.checked_at.elapsed() <= MENTION_PROOF_AGE
    }

    pub(super) fn member_visible(&self, uid: &str) -> bool {
        uid != self.account && self.roster.contains(uid) && self.roster.can_view(&self.account, uid)
    }

    pub(super) fn allows_mention_all(&self, limit: Option<u32>) -> bool {
        limit.is_some_and(|limit| self.roster.allows_mention_all(limit))
    }

    pub(super) fn allows_forward(&self, request: &Request, account: &str) -> bool {
        self.applies(request, account) && self.roster.can_forward
    }

    pub(super) fn allows_forward_source(&self, request: &Request, account: &str) -> bool {
        self.applies(request, account) && self.roster.fits_forwarding_group()
    }

    pub(super) fn allows_poll_creation(&self, request: &Request, account: &str) -> bool {
        self.applies(request, account) && self.roster.can_create_poll
    }

    pub(super) fn allows_poll_pin(&self, request: &Request, account: &str) -> bool {
        self.applies(request, account) && self.roster.can_pin
    }
}

impl Request {
    pub(super) fn target(&self) -> Result<Target, WireError> {
        let target = Target::from_thread(&self.thread)?;
        if target.kind != ThreadKind::Group {
            return Err(WireError::Unsupported);
        }
        if self.after.as_deref().is_some_and(|cursor| {
            !cursor.strip_prefix("50:").is_some_and(|hex| {
                cursor.len() == CURSOR_BYTES && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        }) {
            return Err(WireError::Invalid);
        }
        Ok(target)
    }

    /// Hidden groups remain excluded even when unlocked for chat display.
    pub(super) fn permits(&self, policy: &std::sync::RwLock<privacy::Projection>) -> bool {
        policy.read().is_ok_and(|scope| {
            scope.confirmed
                && scope.status == LivePrivacyStatus::Ready
                && scope.revision == self.privacy_revision
                && !scope.hidden.contains(&self.thread)
        })
    }
}

pub(super) async fn post(
    client: &reqwest::Client,
    session: &VerifiedSession,
    service: &str,
    path: &str,
    parameters: Value,
) -> Result<Value> {
    let (url, body) = prepare_post(session, service, path, parameters)?;
    tokio::time::timeout(
        DEADLINE,
        authenticated_request(client, session, url, Some(body)),
    )
    .await?
}

pub(super) fn prepare_post(
    session: &VerifiedSession,
    service: &str,
    path: &str,
    parameters: Value,
) -> Result<(Url, String)> {
    let mut url = root_for(session, service)?;
    wire::validate_origin(&url, "https")?;
    url.set_path(path);
    url.query_pairs_mut()
        .append_pair("zpw_ver", wire::API_VERSION)
        .append_pair("zpw_type", session.client_type().api_type());
    let cipher = session.encrypt_payload(&serde_json::to_vec(&parameters)?)?;
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("params", &cipher)
        .finish();
    Ok((url, body))
}

pub(super) async fn load_page(
    client: &reqwest::Client,
    session: &VerifiedSession,
    policy: &std::sync::RwLock<privacy::Projection>,
    request: &Request,
) -> Result<(roster::Page, Proof)> {
    let proof = verify_members(client, session, policy, request).await?;
    let target = request.target()?;
    let mut page = roster::project_page(
        &proof.roster,
        session.account_id(),
        &target,
        request.after.as_deref(),
    )?;
    if !request.permits(policy) {
        return Err(WireError::Unsupported.into());
    }
    let load_profiles = async {
        if !page.members.is_empty() {
            let parameters = roster::profile_parameters(&page.members)?;
            // Verified member IDs remain usable without optional profile metadata.
            let profiles = post(client, session, "profile", roster::PROFILE_PATH, parameters).await;
            if let Ok(profiles) = profiles {
                let _ = roster::apply_profiles(&profiles, &mut page.members);
            }
        }
        Ok::<(), WireError>(())
    };
    let load_mention_all = async {
        proof.allows_mention_all(session.config().mention_all_limit)
            && matches!(verify_group(client, session, &target).await, Ok(0))
    };
    let (profiles, mention_all) = tokio::join!(load_profiles, load_mention_all);
    profiles?;
    if !request.permits(policy) {
        return Err(WireError::Unsupported.into());
    }
    page.mention_all = mention_all && proof.applies(request, session.account_id());
    Ok((page, proof))
}

pub(super) async fn verify_members(
    client: &reqwest::Client,
    session: &VerifiedSession,
    policy: &std::sync::RwLock<privacy::Projection>,
    request: &Request,
) -> Result<Proof> {
    let target = request.target()?;
    if !request.permits(policy) {
        return Err(WireError::Unsupported.into());
    }
    let checked_at = Instant::now();
    let payload = post(
        client,
        session,
        "group",
        roster::ROSTER_PATH,
        roster::roster_parameters(&target)?,
    )
    .await?;
    let roster = roster::verify_group(&payload, session.account_id(), &target)?;
    if !request.permits(policy) {
        return Err(WireError::Unsupported.into());
    }
    Ok(Proof {
        account: session.account_id().into(),
        thread: request.thread.clone(),
        revision: request.privacy_revision,
        checked_at,
        roster,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_roster_permission_requires_current_normal_scope() {
        let request = Request {
            thread: "g:77".into(),
            privacy_revision: 3,
            after: None,
        };
        let policy = std::sync::RwLock::new(privacy::Projection {
            revision: 3,
            ..Default::default()
        });
        assert!(request.target().is_ok());
        assert!(!request.permits(&policy));
        policy.write().unwrap().confirmed = true;
        assert!(request.permits(&policy));
        policy.write().unwrap().revision = 4;
        assert!(!request.permits(&policy));
        {
            let mut state = policy.write().unwrap();
            state.revision = 3;
            state.hidden.insert("g:77".into());
            state.unlocked = Some("g:77".into());
        }
        assert!(!request.permits(&policy));
    }
}

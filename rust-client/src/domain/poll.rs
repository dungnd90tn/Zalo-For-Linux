//! Bounded poll details and the local state of a vote.
use anyhow::{ensure, Result};
use serde_json::Value;

pub const MAX_POLL_OPTIONS: usize = 30;
pub const MAX_POLL_QUESTION_BYTES: usize = 1024;
pub const MAX_POLL_OPTION_BYTES: usize = 512;
pub const MAX_POLL_DRAFT_QUESTION_UTF16: usize = 200;
pub const MAX_POLL_DRAFT_OPTION_UTF16: usize = 120;
pub const MAX_POLL_ID: u64 = 9_007_199_254_740_991;
// A notice remains displayable as a summary when its source exceeds this lookup limit.
pub(crate) const MAX_POLL_NOTICE_BYTES: usize = 32 * 1024;

#[derive(Clone, PartialEq, Eq)]
pub struct PollDraft {
    pub question: String,
    pub options: Vec<String>,
    pub allow_multi_choices: bool,
    pub anonymous: bool,
    pub hide_vote_preview: bool,
    pub allow_add_new_option: bool,
    pub pin_on_create: bool,
    /// Absolute Unix time in milliseconds. An absent deadline leaves the poll open.
    pub closes_at_ms: Option<i64>,
}

impl std::fmt::Debug for PollDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PollDraft").finish_non_exhaustive()
    }
}

impl PollDraft {
    pub fn deadline_is_future(&self, now_ms: i64) -> bool {
        self.closes_at_ms
            .is_none_or(|deadline| valid_deadline(deadline) && deadline > now_ms)
    }

    pub fn validated(&self) -> Result<Self> {
        ensure!(
            self.closes_at_ms.is_none_or(valid_deadline),
            "Invalid poll closing timestamp"
        );
        let question = self.question.trim();
        ensure!(
            valid_text(question, MAX_POLL_QUESTION_BYTES)
                && question.encode_utf16().count() <= MAX_POLL_DRAFT_QUESTION_UTF16
                && (2..=MAX_POLL_OPTIONS).contains(&self.options.len()),
            "Invalid poll draft"
        );
        let mut seen = std::collections::HashSet::with_capacity(self.options.len());
        let mut options = Vec::with_capacity(self.options.len());
        for option in &self.options {
            let option = option.trim();
            ensure!(
                valid_text(option, MAX_POLL_OPTION_BYTES)
                    && option.encode_utf16().count() <= MAX_POLL_DRAFT_OPTION_UTF16
                    && seen.insert(option),
                "Invalid poll option"
            );
            options.push(option.to_owned());
        }
        Ok(Self {
            question: question.to_owned(),
            options,
            allow_multi_choices: self.allow_multi_choices,
            anonymous: self.anonymous,
            hide_vote_preview: self.hide_vote_preview,
            allow_add_new_option: self.allow_add_new_option && !self.hide_vote_preview,
            pin_on_create: self.pin_on_create,
            closes_at_ms: self.closes_at_ms,
        })
    }

    #[cfg(feature = "messaging")]
    pub(crate) fn digest(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};

        let mut hash = Sha256::new();
        if self.pin_on_create {
            hash.update(b"zalo-native/poll-create/pinned/v1\0");
        }
        if self.allow_add_new_option && !self.hide_vote_preview {
            hash.update(b"zalo-native/poll-create/add-options/v1\0");
            hash.update(self.closes_at_ms.unwrap_or(0).to_be_bytes());
        } else if self.hide_vote_preview {
            hash.update(b"zalo-native/poll-create/hidden-results/v1\0");
            hash.update(self.closes_at_ms.unwrap_or(0).to_be_bytes());
        } else if let Some(deadline) = self.closes_at_ms {
            hash.update(b"zalo-native/poll-create/deadline/v1\0");
            hash.update(deadline.to_be_bytes());
        } else {
            // Profiles may still hold an unresolved request using the original digest.
            hash.update(b"zalo-native/poll-create/v1\0");
        }
        hash.update([u8::from(self.allow_multi_choices), u8::from(self.anonymous)]);
        for text in std::iter::once(&self.question).chain(&self.options) {
            hash.update((text.len() as u64).to_be_bytes());
            hash.update(text.as_bytes());
        }
        hash.finalize().into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollDetails {
    pub question: String,
    pub options: Vec<PollOption>,
    pub closed: bool,
    pub closes_at_ms: Option<i64>,
    pub anonymous: bool,
    pub results_withheld: bool,
    pub allow_multi_choices: bool,
    pub can_vote: bool,
    pub can_edit_vote: bool,
    pub can_add_option: bool,
    pub option_add_pending: bool,
    pub can_close: bool,
    pub close_pending: bool,
    pub joined: Option<bool>,
    pub vote_pending: bool,
}

#[cfg(feature = "messaging")]
pub(crate) fn valid_choices(choices: &[(u64, String)]) -> bool {
    let mut ids = std::collections::HashSet::with_capacity(choices.len().min(MAX_POLL_OPTIONS));
    (1..=MAX_POLL_OPTIONS).contains(&choices.len())
        && choices.iter().all(|(id, text)| {
            (1..=MAX_POLL_ID).contains(id)
                && ids.insert(id)
                && valid_text(text, MAX_POLL_OPTION_BYTES)
        })
}

#[cfg(feature = "messaging")]
pub(crate) fn vote_selection_digest(choices: &[(u64, String)]) -> [u8; 32] {
    use sha2::{Digest, Sha256};

    let mut ordered: Vec<_> = choices.iter().collect();
    ordered.sort_unstable_by_key(|(id, _)| *id);
    let mut hash = Sha256::new();
    hash.update(b"zalo-native/poll-vote-change/v1\0");
    for (id, label) in ordered {
        hash.update(id.to_be_bytes());
        hash.update((label.len() as u64).to_be_bytes());
        hash.update(label.as_bytes());
    }
    hash.finalize().into()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollOption {
    pub option_id: u64,
    pub text: String,
    pub votes: Option<u32>,
    pub voted: bool,
}

#[cfg(feature = "messaging")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PollVoteState {
    Pending,
    Joined,
}

#[cfg(feature = "messaging")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PollVoteSettlement {
    /// The request did not leave the client or an exact rejection proves no vote was cast.
    NotDispatched,
    Joined,
}

impl PollDetails {
    pub fn matches_votes(&self, choices: &[(u64, String)]) -> bool {
        self.joined == Some(true)
            && !choices.is_empty()
            && self.options.iter().filter(|option| option.voted).count() == choices.len()
            && self
                .options
                .iter()
                .filter(|option| option.voted)
                .all(|option| {
                    choices
                        .iter()
                        .any(|(id, text)| *id == option.option_id && *text == option.text)
                })
    }

    pub fn matches_vote_change(&self, choices: &[(u64, String)]) -> bool {
        if choices.is_empty() {
            self.joined == Some(false) && self.options.iter().all(|option| !option.voted)
        } else {
            self.matches_votes(choices)
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            valid_text(&self.question, MAX_POLL_QUESTION_BYTES)
                && self.closes_at_ms.is_none_or(valid_deadline)
                && (2..=MAX_POLL_OPTIONS).contains(&self.options.len())
                && self.options.iter().all(|option| {
                    (1..=MAX_POLL_ID).contains(&option.option_id)
                        && valid_text(&option.text, MAX_POLL_OPTION_BYTES)
                })
                && (!self.results_withheld
                    || (self.joined != Some(true)
                        && self.options.iter().all(|option| option.votes.is_none())))
                && (!self.can_vote
                    || (!self.closed
                        && self.joined == Some(false)
                        && !self.vote_pending
                        && self.options.iter().all(|option| !option.voted)))
                && (!self.can_edit_vote
                    || (!self.closed
                        && self.joined == Some(true)
                        && !self.vote_pending
                        && self.options.iter().any(|option| option.voted)))
                && (!self.can_close || (!self.closed && !self.close_pending)),
            "Invalid poll details"
        );
        Ok(())
    }
}

fn valid_deadline(deadline: i64) -> bool {
    (1..=MAX_POLL_ID as i64).contains(&deadline)
}

fn valid_text(text: &str, max: usize) -> bool {
    text.len() <= max
        && !text.trim().is_empty()
        && !text
            .chars()
            .any(|ch| ch.is_control() && ch != '\n' && ch != '\t')
}

pub(crate) fn notice_id(params: &Value) -> Option<u64> {
    let value = params.get("pollId")?;
    let id = match value {
        Value::Number(id) => id.as_u64(),
        Value::String(id)
            if !id.starts_with('0') && id.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            id.parse().ok()
        }
        _ => None,
    }?;
    (1..=MAX_POLL_ID).contains(&id).then_some(id)
}

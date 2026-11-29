//! Explicit ordinary-group draft. Contents are never included in diagnostic output.
use super::reply::valid_source_id;
use anyhow::{ensure, Result};

pub const MIN_GROUP_MEMBERS: usize = 2;
pub const MAX_GROUP_MEMBERS: usize = 10;
pub const MAX_GROUP_NAME_UTF16: usize = 50;
#[derive(Clone, PartialEq, Eq)]
pub struct GroupDraft {
    pub name: String,
    pub members: Vec<String>,
}
impl std::fmt::Debug for GroupDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroupDraft").finish_non_exhaustive()
    }
}
impl GroupDraft {
    pub fn validated(&self, account: &str) -> Result<Self> {
        ensure!(self.name.len() <= 1024, "Invalid group name");
        let normalized: String = self
            .name
            .chars()
            .filter(|ch| !"~`!@#$%^&*".contains(*ch))
            .collect();
        let name = normalized.trim();
        ensure!(
            valid_source_id(account)
                && !name.is_empty()
                && name.encode_utf16().count() <= MAX_GROUP_NAME_UTF16
                && !name.chars().any(char::is_control)
                && (MIN_GROUP_MEMBERS..=MAX_GROUP_MEMBERS).contains(&self.members.len()),
            "Invalid group draft"
        );
        let mut members = self.members.clone();
        members.sort();
        ensure!(
            members
                .iter()
                .all(|id| valid_source_id(id) && id != account)
                && members.windows(2).all(|pair| pair[0] != pair[1]),
            "Invalid group members"
        );
        Ok(Self {
            name: name.to_owned(),
            members,
        })
    }
    #[cfg(feature = "messaging")]
    pub(crate) fn member_digest(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(b"zalo-native/group-members/v1\0");
        for id in &self.members {
            hash.update((id.len() as u64).to_be_bytes());
            hash.update(id.as_bytes());
        }
        hash.finalize().into()
    }
    #[cfg(feature = "messaging")]
    pub(crate) fn digest(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(b"zalo-native/group-create/v1\0");
        hash.update(self.member_digest());
        hash.update(self.name.as_bytes());
        hash.finalize().into()
    }
}

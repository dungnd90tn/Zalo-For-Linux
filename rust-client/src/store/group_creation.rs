//! Durable account/member-set reservations for ordinary-group creation.
use super::*;
#[cfg(feature = "messaging")]
use crate::domain::group_create::GroupDraft;
pub(super) fn initialize(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS group_creation_guards(
 account_id TEXT NOT NULL, member_digest BLOB NOT NULL CHECK(typeof(member_digest)='blob' AND length(member_digest)=32),
 draft_digest BLOB NOT NULL CHECK(typeof(draft_digest)='blob' AND length(draft_digest)=32),
 PRIMARY KEY(account_id,member_digest)) WITHOUT ROWID;")?;
    Ok(())
}
#[cfg(feature = "messaging")]
impl MessageStore {
    pub(crate) fn group_create_targets(
        &self,
        account: &str,
        query: &str,
    ) -> Result<Vec<GroupInviteTarget>> {
        anyhow::ensure!(
            crate::domain::reply::valid_source_id(account)
                && query.len() <= 512
                && query.chars().count() <= 128
                && !query.chars().any(char::is_control),
            FailureReason::Validation
        );
        let ready: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM temp.live_privacy WHERE account_id=?1 AND ready=1)",
            [account],
            |row| row.get(0),
        )?;
        anyhow::ensure!(ready, FailureReason::Validation);
        let mut statement=self.conn.prepare_cached("SELECT d.remote_id,d.display_name FROM directory_entries d
   WHERE d.account_id=?1 AND d.is_group=0 AND d.remote_id<>?1 AND d.is_friend=1 AND COALESCE(d.is_blocked,0)=0
   AND (?2='' OR instr(d.search_name,?2)>0)
   AND NOT EXISTS(SELECT 1 FROM temp.live_hidden h WHERE h.account_id=d.account_id AND h.thread_id=d.thread_id)
   ORDER BY d.display_name,d.thread_id LIMIT 25")?;
        let rows =
            statement.query_map(params![account, crate::domain::fold_search(query)], |row| {
                Ok(GroupInviteTarget {
                    contact: row.get(0)?,
                    name: row.get(1)?,
                })
            })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub(crate) fn validate_group_creation(&self, account: &str, draft: &GroupDraft) -> Result<()> {
        let draft = draft.validated(account)?;
        let ready: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM temp.live_privacy WHERE account_id=?1 AND ready=1)",
            [account],
            |row| row.get(0),
        )?;
        anyhow::ensure!(ready, FailureReason::Validation);
        for member in &draft.members {
            let allowed:bool=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM directory_entries d WHERE d.account_id=?1 AND d.remote_id=?2 AND d.is_group=0 AND d.is_friend=1 AND COALESCE(d.is_blocked,0)=0
    AND NOT EXISTS(SELECT 1 FROM temp.live_hidden h WHERE h.account_id=d.account_id AND h.thread_id=d.thread_id))",params![account,member],|row|row.get(0))?;
            anyhow::ensure!(allowed, FailureReason::Validation);
        }
        Ok(())
    }
    pub(crate) fn reserve_group_creation(
        &mut self,
        account: &str,
        draft: &GroupDraft,
    ) -> Result<bool> {
        let draft = draft.validated(account)?;
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        self.validate_group_creation(account, &draft)?;
        let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM group_creation_guards WHERE account_id=?1 AND member_digest=?2)",params![account,draft.member_digest().as_slice()],|row|row.get(0))?;
        if exists {
            return Ok(false);
        }
        let unsettled: i64 = tx.query_row(
            "SELECT COUNT(*) FROM group_creation_guards WHERE account_id=?1",
            [account],
            |row| row.get(0),
        )?;
        anyhow::ensure!(unsettled < 100, FailureReason::Validation);
        let inserted=tx.execute("INSERT INTO group_creation_guards VALUES(?1,?2,?3) ON CONFLICT(account_id,member_digest) DO NOTHING",params![account,draft.member_digest().as_slice(),draft.digest().as_slice()])?;
        tx.commit()?;
        Ok(inserted == 1)
    }
    pub(crate) fn release_group_creation(
        &mut self,
        account: &str,
        draft: &GroupDraft,
    ) -> Result<()> {
        let draft = draft.validated(account)?;
        self.conn.execute("DELETE FROM group_creation_guards WHERE account_id=?1 AND member_digest=?2 AND draft_digest=?3",params![account,draft.member_digest().as_slice(),draft.digest().as_slice()])?;
        Ok(())
    }
}
#[cfg(all(test, feature = "messaging"))]
mod tests {
    use super::*;
    #[test]
    fn member_guard_survives_restart_and_rename_without_changing_option_guards() {
        let path = std::env::temp_dir().join(format!(
            "group-create-{}.sqlite",
            crate::domain::local_message_id().unwrap()
        ));
        let store = MessageStore::open(&path).unwrap();
        store.conn.execute_batch("DROP TABLE group_creation_guards; PRAGMA user_version=31; INSERT INTO poll_option_guards VALUES('11','g:71',92,zeroblob(32));").unwrap();
        drop(store);
        let mut store = MessageStore::open(&path).unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        store.conn.execute_batch("INSERT INTO directory_entries(account_id,thread_id,remote_id,is_group,display_name,search_name,is_friend,is_blocked,observed_at_ms) VALUES('11','d:22','22',0,'Một','mot',1,0,0),('11','d:33','33',0,'Hai','hai',1,0,0),('11','d:44','44',0,'Ba','ba',1,0,0);").unwrap();
        let draft = GroupDraft {
            name: "Tên nhóm".into(),
            members: vec!["33".into(), "22".into()],
        }
        .validated("11")
        .unwrap();
        assert_eq!(store.group_create_targets("11", "").unwrap().len(), 3);
        assert!(store.reserve_group_creation("11", &draft).unwrap());
        drop(store);
        let mut store = MessageStore::open(&path).unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        let mut renamed = draft.clone();
        renamed.name = "Tên mới".into();
        renamed.members.reverse();
        assert!(!store.reserve_group_creation("11", &renamed).unwrap());
        store.release_group_creation("11", &renamed).unwrap();
        assert!(!store.reserve_group_creation("11", &draft).unwrap());
        store.release_group_creation("11", &draft).unwrap();
        assert!(store.reserve_group_creation("11", &renamed).unwrap());
        assert!(store.poll_option_pending("11", "g:71", 92).unwrap());
        for index in 1u8..100 {
            store
                .conn
                .execute(
                    "INSERT INTO group_creation_guards VALUES('11',?1,zeroblob(32))",
                    [[index; 32].as_slice()],
                )
                .unwrap();
        }
        assert!(!store.reserve_group_creation("11", &draft).unwrap());
        let other = GroupDraft {
            name: "Nhóm khác".into(),
            members: vec!["22".into(), "44".into()],
        };
        assert!(store.reserve_group_creation("11", &other).is_err());

        store
            .replace_live_privacy("11", &["d:33".into()], Some("d:33"))
            .unwrap();
        assert_eq!(store.group_create_targets("11", "").unwrap().len(), 2);
        assert!(store.validate_group_creation("11", &draft).is_err());
        drop(store);
        std::fs::remove_file(path).unwrap();
    }
}

//! Tracks unresolved poll creation requests by scope and normalized draft digest.
use super::*;
#[cfg(feature = "messaging")]
use rusqlite::{Transaction, TransactionBehavior};

pub(super) fn initialize(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS poll_creation_guards(
            account_id TEXT NOT NULL,
            thread_id TEXT NOT NULL,
            draft_digest BLOB NOT NULL CHECK(typeof(draft_digest)='blob' AND length(draft_digest)=32),
            PRIMARY KEY(account_id,thread_id,draft_digest)
         ) WITHOUT ROWID;",
    )?;
    Ok(())
}

#[cfg(feature = "messaging")]
impl MessageStore {
    /// `false` means this exact draft already has an unresolved request.
    /// Callers must confirm membership through the live service before dispatch.
    pub(crate) fn reserve_poll_creation(
        &mut self,
        account: &str,
        thread: &str,
        digest: [u8; 32],
    ) -> Result<bool> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        self.validate_group_scope(account, thread)?;
        anyhow::ensure!(
            !self.group_write_blocked(account, thread)?,
            FailureReason::Validation
        );
        let inserted = tx.execute(
            "INSERT INTO poll_creation_guards(account_id,thread_id,draft_digest)
             VALUES(?1,?2,?3) ON CONFLICT(account_id,thread_id,draft_digest) DO NOTHING",
            params![account, thread, digest.as_slice()],
        )?;
        tx.commit()?;
        Ok(inserted == 1)
    }

    /// Release only when the caller knows the outcome or can prove non-dispatch.
    /// The conversation can have become hidden or unavailable while the request ran.
    pub(crate) fn release_poll_creation(
        &mut self,
        account: &str,
        thread: &str,
        digest: [u8; 32],
    ) -> Result<()> {
        anyhow::ensure!(
            group_actions::group_id(account, thread).is_some(),
            FailureReason::Validation
        );
        self.conn.execute(
            "DELETE FROM poll_creation_guards
             WHERE account_id=?1 AND thread_id=?2 AND draft_digest=?3",
            params![account, thread, digest.as_slice()],
        )?;
        Ok(())
    }
}

#[cfg(all(test, feature = "messaging"))]
mod tests {
    use super::*;

    const DIGEST: [u8; 32] = [42; 32];

    #[test]
    fn unresolved_draft_survives_upgrade_and_restart_in_its_exact_scope() {
        let path = std::env::temp_dir().join(format!(
            "zalo-poll-creation-{}.sqlite3",
            crate::domain::local_message_id().unwrap()
        ));
        let db = std::fs::File::create_new(&path).unwrap();
        drop(db);
        let store = MessageStore::open(&path).unwrap();
        store
            .conn
            .execute_batch(
                "INSERT INTO conversations(account_id,thread_id,title)
             VALUES ('11','g:21','Nhóm 1'), ('11','g:22','Nhóm 2'), ('12','g:21','Nhóm 3');
             INSERT INTO poll_vote_changes VALUES('11',9,'g:21','801',zeroblob(32));
             DROP TABLE poll_creation_guards;
             PRAGMA user_version=28;",
            )
            .unwrap();
        drop(store);

        let mut store = MessageStore::open(&path).unwrap();
        let version: i64 = store
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(store.poll_change_digest("11", 9).unwrap(), Some([0; 32]));
        store.replace_live_privacy("11", &[], None).unwrap();
        assert!(store.reserve_poll_creation("11", "g:21", DIGEST).unwrap());
        assert!(!store.reserve_poll_creation("11", "g:21", DIGEST).unwrap());
        drop(store);

        let mut store = MessageStore::open(&path).unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        store.replace_live_privacy("12", &[], None).unwrap();
        assert!(store.reserve_poll_creation("11", "g:21", [43; 32]).unwrap());
        assert!(store.reserve_poll_creation("11", "g:22", DIGEST).unwrap());
        assert!(store.reserve_poll_creation("12", "g:21", DIGEST).unwrap());
        store.release_poll_creation("12", "g:21", DIGEST).unwrap();
        store.release_poll_creation("11", "g:22", DIGEST).unwrap();
        store.release_poll_creation("11", "g:21", [43; 32]).unwrap();
        assert!(!store.reserve_poll_creation("11", "g:21", DIGEST).unwrap());
        store.release_poll_creation("11", "g:21", DIGEST).unwrap();
        assert!(store.reserve_poll_creation("11", "g:21", DIGEST).unwrap());
        drop(store);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn creation_reservation_requires_a_visible_ordinary_group() {
        let mut store = MessageStore::in_memory().unwrap();
        store
            .conn
            .execute_batch(
                "INSERT INTO conversations(account_id,thread_id,title)
             VALUES ('11','g:21','Nhóm 1'), ('11','g:22','Nhóm 2'), ('11','g:23','Nhóm 3'),
                    ('11','d:42','Bạn 1');
             INSERT INTO e2ee_threads VALUES('11','g:22');
             INSERT INTO group_left VALUES('11','g:23',1000);",
            )
            .unwrap();
        assert!(store.reserve_poll_creation("11", "g:21", DIGEST).is_err());
        store.replace_live_privacy("11", &[], None).unwrap();
        for (account, thread) in [
            ("demo", "g:21"),
            ("11", "g:99"),
            ("11", "d:42"),
            ("11", "g:22"),
            ("11", "g:23"),
        ] {
            assert!(store
                .reserve_poll_creation(account, thread, DIGEST)
                .is_err());
        }

        let leave = store.prepare_group_leave("11", "g:21", 1).unwrap();
        assert!(store.reserve_poll_creation("11", "g:21", DIGEST).is_err());
        store
            .finish_group_action("11", leave.id, GroupActionOutcome::NotSent)
            .unwrap();
        assert!(store.reserve_poll_creation("11", "g:21", DIGEST).unwrap());
        store
            .replace_live_privacy("11", &["g:21".into()], Some("g:21"))
            .unwrap();
        store.release_poll_creation("11", "g:21", DIGEST).unwrap();
        assert!(store.reserve_poll_creation("11", "g:21", DIGEST).is_err());
        store.replace_live_privacy("11", &[], None).unwrap();
        assert!(store.reserve_poll_creation("11", "g:21", DIGEST).unwrap());
    }
}

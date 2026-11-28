//! Durable guards for adding options to existing polls with uncertain outcomes.
use super::*;
#[cfg(feature = "messaging")]
use crate::domain::poll::MAX_POLL_ID;
#[cfg(feature = "messaging")]
use rusqlite::{Transaction, TransactionBehavior};

pub(super) fn initialize(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS poll_option_guards(
            account_id TEXT NOT NULL,
            thread_id TEXT NOT NULL,
            poll_id INTEGER NOT NULL CHECK(poll_id BETWEEN 1 AND 9007199254740991),
            draft_digest BLOB NOT NULL CHECK(typeof(draft_digest)='blob' AND length(draft_digest)=32),
            PRIMARY KEY(account_id,thread_id,poll_id)
         ) WITHOUT ROWID;",
    )?;
    Ok(())
}

#[cfg(feature = "messaging")]
fn validate_scope(account: &str, thread: &str, poll_id: u64) -> Result<()> {
    anyhow::ensure!(
        group_actions::group_id(account, thread).is_some() && (1..=MAX_POLL_ID).contains(&poll_id),
        FailureReason::Validation
    );
    Ok(())
}

#[cfg(feature = "messaging")]
impl MessageStore {
    /// Check the source notice and reserve its poll together before dispatch.
    /// All aliases of the same poll in this group share a single reservation.
    pub(crate) fn reserve_poll_option(
        &mut self,
        account: &str,
        thread: &str,
        message: &str,
        poll_id: u64,
        digest: [u8; 32],
    ) -> Result<bool> {
        validate_scope(account, thread, poll_id)?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if self.poll_detail_target(account, thread, message)? != Some(poll_id) {
            return Ok(false);
        }
        let inserted = tx.execute(
            "INSERT INTO poll_option_guards(account_id,thread_id,poll_id,draft_digest)
             VALUES(?1,?2,?3,?4) ON CONFLICT(account_id,thread_id,poll_id) DO NOTHING",
            params![account, thread, poll_id, digest.as_slice()],
        )?;
        tx.commit()?;
        Ok(inserted == 1)
    }

    pub(crate) fn poll_option_pending(
        &self,
        account: &str,
        thread: &str,
        poll_id: u64,
    ) -> Result<bool> {
        validate_scope(account, thread, poll_id)?;
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM poll_option_guards
             WHERE account_id=?1 AND thread_id=?2 AND poll_id=?3)",
            params![account, thread, poll_id],
            |row| row.get(0),
        )?)
    }

    /// Release after definite non-dispatch or verified option addition. A visibility
    /// change after the reservation must not prevent exact settlement.
    pub(crate) fn release_poll_option(
        &mut self,
        account: &str,
        thread: &str,
        poll_id: u64,
        digest: [u8; 32],
    ) -> Result<()> {
        validate_scope(account, thread, poll_id)?;
        self.conn.execute(
            "DELETE FROM poll_option_guards WHERE account_id=?1 AND thread_id=?2 AND poll_id=?3 AND draft_digest=?4",
            params![account, thread, poll_id, digest.as_slice()],
        )?;
        Ok(())
    }
}

#[cfg(all(test, feature = "messaging"))]
mod tests {
    use super::*;
    use serde_json::json;

    fn insert_notice(store: &mut MessageStore, account: &str, thread: &str, id: &str) {
        let content = MediaMessageContent::new(
            MediaKind::Poll,
            &json!({"params":{"pollId":9,"question":"Thời điểm nào?"}}),
        )
        .unwrap();
        let message = Message {
            account_id: account.into(),
            thread_id: thread.into(),
            id: id.into(),
            sender: "81".into(),
            text: MediaKind::Poll.legacy_placeholder().into(),
            sent_at_ms: 1_700_000_000_000,
            source_client_id: None,
            mentions: Vec::new(),
            reply_blocked: false,
            expires_at_ms: None,
            recalled: false,
            quote: None,
            sticker: None,
            media: Some(content.descriptor().clone()),
        };
        store
            .receive_batch_with_media(account, &[(message, None, None, Some(content))], None)
            .unwrap();
    }

    #[test]
    fn option_guard_survives_upgrade_restart_and_notice_aliases_in_same_group() {
        let path = std::env::temp_dir().join(format!(
            "zalo-poll-option-{}.sqlite3",
            crate::domain::local_message_id().unwrap()
        ));
        let mut store = MessageStore::open(&path).unwrap();
        for (account, thread, message) in [
            ("11", "g:21", "801"),
            ("11", "g:21", "803"),
            ("11", "g:22", "802"),
            ("12", "g:21", "801"),
        ] {
            insert_notice(&mut store, account, thread, message);
        }
        store.replace_live_privacy("11", &[], None).unwrap();
        assert!(store.reserve_poll_creation("11", "g:21", [1; 32]).unwrap());
        assert!(store.reserve_poll_vote("11", "g:21", "801", 9).unwrap());
        assert!(store.reserve_poll_close("11", "g:21", "801", 9).unwrap());
        store
            .conn
            .execute("DROP TABLE poll_option_guards", [])
            .unwrap();
        store.conn.pragma_update(None, "user_version", 30).unwrap();
        drop(store);

        let mut store = MessageStore::open(&path).unwrap();
        let schema: i64 = store
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(schema, SCHEMA_VERSION);
        assert!(store.poll_close_pending("11", "g:21", 9).unwrap());
        assert!(!store.poll_option_pending("11", "g:21", 9).unwrap());
        assert!(!store
            .reserve_poll_option("11", "g:21", "801", 9, [7; 32])
            .unwrap());
        store.replace_live_privacy("11", &[], None).unwrap();
        assert!(!store.reserve_poll_creation("11", "g:21", [1; 32]).unwrap());
        assert_eq!(
            store.poll_vote_state("11", 9).unwrap(),
            Some(crate::domain::poll::PollVoteState::Pending)
        );
        assert!(!store
            .reserve_poll_option("11", "g:21", "801", 10, [7; 32])
            .unwrap());
        assert!(store
            .reserve_poll_option("11", "g:21", "801", 9, [7; 32])
            .unwrap());
        assert!(!store
            .reserve_poll_option("11", "g:21", "803", 9, [7; 32])
            .unwrap());
        assert!(!store
            .reserve_poll_option("11", "g:21", "803", 9, [8; 32])
            .unwrap());
        drop(store);

        let mut store = MessageStore::open(&path).unwrap();
        assert!(store.poll_option_pending("11", "g:21", 9).unwrap());
        assert!(!store.poll_option_pending("11", "g:22", 9).unwrap());
        assert!(!store.poll_option_pending("12", "g:21", 9).unwrap());
        store.replace_live_privacy("11", &[], None).unwrap();
        store.replace_live_privacy("12", &[], None).unwrap();
        assert!(!store
            .reserve_poll_option("11", "g:21", "803", 9, [7; 32])
            .unwrap());
        assert!(store
            .reserve_poll_option("11", "g:22", "802", 9, [7; 32])
            .unwrap());
        assert!(store
            .reserve_poll_option("12", "g:21", "801", 9, [7; 32])
            .unwrap());
        store.release_poll_option("11", "g:22", 9, [7; 32]).unwrap();
        store.release_poll_option("12", "g:21", 9, [7; 32]).unwrap();
        assert!(store.poll_option_pending("11", "g:21", 9).unwrap());
        store.release_poll_option("11", "g:21", 9, [8; 32]).unwrap();
        assert!(store.poll_option_pending("11", "g:21", 9).unwrap());
        store.release_poll_option("11", "g:21", 9, [7; 32]).unwrap();
        assert!(!store.poll_option_pending("11", "g:21", 9).unwrap());
        assert!(store
            .reserve_poll_option("11", "g:21", "803", 9, [7; 32])
            .unwrap());
        drop(store);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn option_reservation_requires_visible_ordinary_group_and_no_pending_leave() {
        let mut store = MessageStore::in_memory().unwrap();
        for thread in ["g:21", "g:22", "g:23"] {
            insert_notice(&mut store, "11", thread, "801");
        }
        store.replace_live_privacy("11", &[], None).unwrap();
        store
            .conn
            .execute_batch(
                "INSERT INTO e2ee_threads VALUES ('11','g:22');
             INSERT INTO group_left VALUES ('11','g:23',1000);",
            )
            .unwrap();
        assert!(!store
            .reserve_poll_option("11", "g:22", "801", 9, [7; 32])
            .unwrap());
        assert!(!store
            .reserve_poll_option("11", "g:23", "801", 9, [7; 32])
            .unwrap());
        assert!(store
            .reserve_poll_option("11", "d:21", "801", 9, [7; 32])
            .is_err());
        assert!(store
            .reserve_poll_option("11", "g:21", "801", 0, [7; 32])
            .is_err());

        let leave = store.prepare_group_leave("11", "g:21", 1).unwrap();
        assert!(!store
            .reserve_poll_option("11", "g:21", "801", 9, [7; 32])
            .unwrap());
        store
            .finish_group_action("11", leave.id, GroupActionOutcome::NotSent)
            .unwrap();
        assert!(store
            .reserve_poll_option("11", "g:21", "801", 9, [7; 32])
            .unwrap());
        store
            .replace_live_privacy("11", &["g:21".into()], Some("g:21"))
            .unwrap();
        store.release_poll_option("11", "g:21", 9, [7; 32]).unwrap();
        assert!(!store.poll_option_pending("11", "g:21", 9).unwrap());
        assert!(!store
            .reserve_poll_option("11", "g:21", "801", 9, [7; 32])
            .unwrap());
    }
}

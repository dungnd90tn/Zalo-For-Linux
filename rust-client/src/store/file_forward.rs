//! Typed stored-file forwarding; ordinary uploads keep their own final contract.
use super::*;

pub(super) fn initialize(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS file_forward_sources(
        account_id TEXT NOT NULL,thread_id TEXT NOT NULL,message_id TEXT NOT NULL,
        client_id TEXT,eligible INTEGER NOT NULL CHECK(eligible IN (0,1)),fingerprint TEXT NOT NULL,
        PRIMARY KEY(account_id,thread_id,message_id),
        FOREIGN KEY(account_id,thread_id,message_id) REFERENCES messages(account_id,thread_id,message_id) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS file_forward_outbox(
        account_id TEXT NOT NULL,client_id TEXT NOT NULL,thread_id TEXT NOT NULL,
        source_thread_id TEXT NOT NULL,source_message_id TEXT NOT NULL,source_fingerprint TEXT NOT NULL,
        reference TEXT NOT NULL CHECK(length(CAST(reference AS BLOB))<=4096),created_at_ms INTEGER NOT NULL,
        state TEXT NOT NULL CHECK(state IN ('preparing','resource_ready','sending','unknown','acknowledged','accepted','rejected','interrupted')),
        parameters BLOB CHECK(parameters IS NULL OR length(parameters)<=131072),
        parameters_hash BLOB CHECK(parameters_hash IS NULL OR length(parameters_hash)=32),
        file_id TEXT CHECK(file_id IS NULL OR length(CAST(file_id AS BLOB))<=256),
        media_metadata TEXT CHECK(media_metadata IS NULL OR length(CAST(media_metadata AS BLOB))<=131072),
        server_id TEXT,server_ts INTEGER,echo_received INTEGER NOT NULL DEFAULT 0 CHECK(echo_received IN (0,1)),
        PRIMARY KEY(account_id,client_id));
        CREATE UNIQUE INDEX IF NOT EXISTS file_forward_active ON file_forward_outbox(account_id) WHERE state IN ('preparing','resource_ready','sending');
        CREATE UNIQUE INDEX IF NOT EXISTS file_forward_server ON file_forward_outbox(account_id,thread_id,server_id) WHERE server_id IS NOT NULL;
        CREATE INDEX IF NOT EXISTS file_forward_unresolved ON file_forward_outbox(account_id,source_thread_id,source_message_id,thread_id,state) WHERE state IN ('preparing','resource_ready','sending','unknown','acknowledged');")?;
    Ok(())
}

#[cfg(feature = "messaging")]
mod live {
    use super::*;
    use crate::protocol::{
        file_forward as wire,
        forward::{ForwardMarker, ForwardReference},
        messaging::{SendAck, Target},
    };
    use anyhow::ensure;
    use sha2::{Digest, Sha256};

    const MAX_METADATA: usize = 131072;

    pub(crate) struct Source {
        pub fingerprint: String,
        pub wire: wire::FileSource,
        pub reference: ForwardReference,
    }

    fn fingerprint(
        message: &Message,
        raw: &MediaMessageContent,
        client: Option<&str>,
    ) -> Result<String> {
        Ok(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(
                &message.account_id,
                &message.thread_id,
                &message.id,
                &message.sender,
                message.sent_at_ms,
                client,
                raw.as_json()
            ))?)
        ))
    }

    pub(crate) fn persist_source(
        conn: &Connection,
        message: &Message,
        client: Option<&str>,
        eligible: Option<bool>,
    ) -> Result<bool> {
        let Some(eligible) = eligible else {
            return Ok(false);
        };
        let Some(raw) =
            message_media::load(conn, &message.account_id, &message.thread_id, &message.id)?
        else {
            return Ok(false);
        };
        if raw.kind() != MediaKind::File {
            return Ok(false);
        }
        let hash = fingerprint(message, &raw, client)?;
        let eligible = eligible
            && client.is_some()
            && message.file_forward_candidate()
            && wire::source(&raw).is_ok();
        let old:Option<(Option<String>,bool,String)>=conn.query_row("SELECT client_id,eligible,fingerprint FROM file_forward_sources WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",params![message.account_id,message.thread_id,message.id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        if let Some((previous, allowed, old_hash)) = old {
            let keep = allowed && eligible && previous.as_deref() == client && old_hash == hash;
            return Ok(conn.execute("UPDATE file_forward_sources SET eligible=?4 WHERE account_id=?1 AND thread_id=?2 AND message_id=?3 AND eligible<>?4",params![message.account_id,message.thread_id,message.id,keep])?>0);
        }
        Ok(conn.execute(
            "INSERT INTO file_forward_sources VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                message.account_id,
                message.thread_id,
                message.id,
                client,
                eligible,
                hash
            ],
        )? > 0)
    }

    fn ordinary(conn: &Connection, account: &str, thread: &str) -> Result<()> {
        crate::protocol::messaging::numeric_id(account)?;
        let peer = thread
            .strip_prefix("d:")
            .filter(|peer| *peer != account)
            .ok_or(FailureReason::Validation)?;
        crate::protocol::messaging::numeric_id(peer)?;
        ensure!(conn.query_row("SELECT EXISTS(SELECT 1 FROM temp.live_privacy WHERE account_id=?1 AND ready=1) AND NOT EXISTS(SELECT 1 FROM temp.live_hidden WHERE account_id=?1 AND thread_id=?2) AND NOT EXISTS(SELECT 1 FROM e2ee_threads WHERE account_id=?1 AND thread_id=?2)",params![account,thread],|r|r.get::<_,bool>(0))?,"File forward scope unavailable");
        Ok(())
    }

    fn source(conn: &Connection, account: &str, thread: &str, id: &str) -> Result<Source> {
        ordinary(conn, account, thread)?;
        crate::protocol::messaging::numeric_id(id)?;
        let proof:Option<(Option<String>,bool,String)>=conn.query_row("SELECT client_id,eligible,fingerprint FROM file_forward_sources WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",params![account,thread,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        ensure!(
            proof.as_ref().is_none_or(|(_, eligible, _)| *eligible),
            "File source proof unavailable"
        );
        let client = proof.as_ref().and_then(|(client, _, _)| client.clone());
        let mut message=conn.query_row("SELECT sender,body,sent_at_ms FROM messages WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",params![account,thread,id],|r|Ok(Message{
            account_id:account.into(),thread_id:thread.into(),id:id.into(),sender:r.get(0)?,text:r.get(1)?,sent_at_ms:r.get(2)?,
            source_client_id:client.clone(),reply_blocked:true,recalled:false,expires_at_ms:None,mentions:Vec::new(),quote:None,sticker:None,media:None
        }))?;
        message_reply::hydrate(conn, &mut message)?;
        let raw =
            message_media::load(conn, account, thread, id)?.ok_or(FailureReason::Validation)?;
        message.media = Some(raw.descriptor().clone());
        ensure!(message.file_forward_candidate(), "Unsupported file source");
        let hash = fingerprint(&message, &raw, message.source_client_id.as_deref())?;
        if let Some((client, _, previous)) = proof {
            ensure!(
                message.source_client_id == client && hash == previous,
                "File source changed"
            );
        } else {
            ensure!(
                attachments::accepted_forward_source(conn, &message, &raw)?,
                "File source proof unavailable"
            );
        }
        ensure!(!conn.query_row("SELECT EXISTS(SELECT 1 FROM list_silent_messages WHERE account_id=?1 AND thread_id=?2 AND message_id=?3) OR EXISTS(SELECT 1 FROM message_forward WHERE account_id=?1 AND thread_id=?2 AND message_id=?3 AND kind='forwarded')",params![account,thread,id],|r|r.get::<_,bool>(0))?,"Unsupported file source");
        let wire = wire::source(&raw)?;
        crate::app::media::thumbnail_url(&wire.url).map_err(|_| FailureReason::Validation)?;
        Ok(Source {
            fingerprint: hash,
            wire,
            reference: ForwardReference::from_file_source(&message)?,
        })
    }

    fn destination(store: &MessageStore, account: &str, thread: &str) -> Result<()> {
        store.forward_destination_valid(account, thread)
    }

    /// Incoming-file recall is limited to the exact authenticated source proof.
    pub(crate) fn recall_source(
        conn: &Connection,
        message: &Message,
        client: Option<&str>,
    ) -> Result<bool> {
        if message.sender == message.account_id
            || message.thread_id.strip_prefix("d:") != Some(message.sender.as_str())
            || client.is_none()
            || client != message.source_client_id.as_deref()
        {
            return Ok(false);
        }
        let proof:Option<String>=conn.query_row("SELECT fingerprint FROM file_forward_sources WHERE account_id=?1 AND thread_id=?2 AND message_id=?3 AND client_id=?4 AND eligible=1",params![message.account_id,message.thread_id,message.id,client],|r|r.get(0)).optional()?;
        let Some(hash) = proof else { return Ok(false) };
        let Some(raw) =
            message_media::load(conn, &message.account_id, &message.thread_id, &message.id)?
        else {
            return Ok(false);
        };
        let mut candidate = message.clone();
        candidate.media = Some(raw.descriptor().clone());
        Ok(candidate.file_forward_candidate()
            && wire::source(&raw).is_ok()
            && fingerprint(message, &raw, client)? == hash)
    }

    fn verify_echo(
        expected: &MediaMessageContent,
        incoming: &MediaMessageContent,
        file_id: &str,
    ) -> Result<()> {
        ensure!(
            expected.descriptor() == incoming.descriptor(),
            FailureReason::ConflictingEcho
        );
        let expected_source = wire::source(expected)?;
        let mut value: serde_json::Value = serde_json::from_str(incoming.as_json())?;
        if let Some(id) = value.as_object_mut().and_then(|o| o.remove("fileId")) {
            ensure!(
                crate::protocol::upload::file_id(&id)
                    .map_err(|_| FailureReason::ConflictingEcho)?
                    == file_id,
                FailureReason::ConflictingEcho
            );
        }
        if let Some(text) = value.get("params").and_then(serde_json::Value::as_str) {
            ensure!(
                text.len() <= MAX_METADATA,
                FailureReason::ConflictingMetadata
            );
            value["params"] = serde_json::from_str(text)?;
        }
        let parameters = value
            .get_mut("params")
            .and_then(serde_json::Value::as_object_mut)
            .ok_or(FailureReason::ConflictingMetadata)?;
        let expected_id = expected_source.params_file_id();
        if let Some(id) = parameters.remove("fileId") {
            let id = crate::protocol::upload::file_id(&id)
                .map_err(|_| FailureReason::ConflictingEcho)?;
            let source_id = expected_id
                .map(crate::protocol::upload::file_id)
                .transpose()?;
            ensure!(
                id == file_id || source_id.as_deref() == Some(id.as_str()),
                FailureReason::ConflictingEcho
            );
            // The request preserves the source ID; a server echo may enrich it
            // with the fresh upload ID. Compare against immutable intent while
            // retaining the untouched authenticated content in message_media.
            if let Some(expected_id) = expected_id {
                parameters.insert("fileId".into(), expected_id.clone());
            }
        } else {
            ensure!(expected_id.is_none(), FailureReason::ConflictingEcho);
        }
        let normalized = MediaMessageContent::new(MediaKind::File, &value)?;
        ensure!(
            expected_source == wire::source(&normalized)?,
            FailureReason::ConflictingEcho
        );
        Ok(())
    }

    struct BoundIntent {
        thread: String,
        reference: ForwardReference,
        content: MediaMessageContent,
        file_id: String,
        parameters: Vec<u8>,
    }

    /// Verify immutable final intent independently of current source visibility.
    /// A known delivery must remain locally repairable after source recall.
    fn bound_intent(conn: &Connection, account: &str, client: u64) -> Result<BoundIntent> {
        let (thread,reference,raw,parameters,hash,file_id):(String,String,String,Vec<u8>,Vec<u8>,String)=conn.query_row(
            "SELECT thread_id,reference,media_metadata,parameters,parameters_hash,file_id FROM file_forward_outbox WHERE account_id=?1 AND client_id=?2",
            params![account,client.to_string()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
        ensure!(
            raw.len() <= MAX_METADATA
                && parameters.len() <= MAX_METADATA
                && reference.len() <= 4096
                && hash.as_slice() == Sha256::digest(&parameters).as_slice()
                && file_id.len() <= 256,
            "File intent changed"
        );
        crate::protocol::upload::file_id(&serde_json::json!(file_id))?;
        let reference: ForwardReference = serde_json::from_str(&reference)?;
        let content = MediaMessageContent::new(MediaKind::File, &serde_json::from_str(&raw)?)?;
        wire::validate_stored(
            &serde_json::from_slice(&parameters)?,
            &Target::from_thread(&thread)?,
            client,
            &reference,
            &content,
        )?;
        Ok(BoundIntent {
            thread,
            reference,
            content,
            file_id,
            parameters,
        })
    }

    pub(crate) fn reconcile_received(
        conn: &Connection,
        message: &mut Message,
        hint: Option<&str>,
        content: Option<&MediaMessageContent>,
        marker: Option<&ForwardMarker>,
    ) -> Result<Option<ForwardReference>> {
        if message.sender != message.account_id
            || message.expires_at_ms.is_some()
            || message.quote.is_some()
            || message.recalled
        {
            return Ok(None);
        }
        let Some(content) = content.filter(|raw| raw.kind() == MediaKind::File) else {
            return Ok(None);
        };
        type Row = (String, String, String, Option<String>, bool);
        let read = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Row> {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        };
        let explicit=hint.map(|hint|conn.query_row("SELECT client_id,thread_id,state,server_id,echo_received FROM file_forward_outbox WHERE account_id=?1 AND client_id=?2 AND parameters IS NOT NULL",params![message.account_id,hint],read).optional()).transpose()?.flatten();
        let bound=conn.query_row("SELECT client_id,thread_id,state,server_id,echo_received FROM file_forward_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3",params![message.account_id,message.thread_id,message.id],read).optional()?;
        ensure!(
            !explicit
                .as_ref()
                .zip(bound.as_ref())
                .is_some_and(|(a, b)| a.0 != b.0),
            FailureReason::ConflictingEcho
        );
        let Some((client, thread, state, server, received)) = explicit.or(bound) else {
            return Ok(None);
        };
        ensure!(
            thread == message.thread_id
                && matches!(
                    state.as_str(),
                    "sending" | "unknown" | "acknowledged" | "accepted"
                )
                && server.as_deref().is_none_or(|id| id == message.id),
            FailureReason::ConflictingEcho
        );
        ensure!(
            (1..=9_007_199_254_740_991).contains(&message.sent_at_ms),
            FailureReason::ConflictingEcho
        );
        let intent = bound_intent(conn, &message.account_id, client.parse()?)?;
        let reference = intent.reference;
        let wire_reference = match marker {
            Some(
                ForwardMarker::FileSource {
                    reference: Some(reference),
                    ..
                }
                | ForwardMarker::Parsed(reference),
            ) => Some(reference),
            _ => None,
        };
        ensure!(
            wire_reference.is_some_and(|r| r == &reference)
                || (wire_reference.is_none() && server.as_deref() == Some(message.id.as_str())),
            FailureReason::ConflictingEcho
        );
        let stored = intent.content;
        verify_echo(&stored, content, &intent.file_id)?;
        if let Some(old) = message_media::load(conn, &message.account_id, &thread, &message.id)? {
            if old.as_json() != content.as_json() {
                ensure!(
                    !received && old.as_json() == stored.as_json(),
                    FailureReason::ConflictingMetadata
                );
                conn.execute("DELETE FROM message_media WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",params![message.account_id,thread,message.id])?;
            }
        }
        if !received {
            conn.execute("UPDATE messages SET sent_at_ms=?4 WHERE account_id=?1 AND thread_id=?2 AND message_id=?3 AND sender=?1",params![message.account_id,thread,message.id,message.sent_at_ms])?;
        }
        conn.execute("UPDATE file_forward_outbox SET state='accepted',server_id=?3,server_ts=?4,echo_received=1 WHERE account_id=?1 AND client_id=?2",params![message.account_id,client,message.id,message.sent_at_ms])?;
        message.source_client_id = Some(client);
        message.reply_blocked = true;
        Ok(Some(reference))
    }

    impl MessageStore {
        #[cfg(test)]
        pub(crate) fn file_forward_source(
            &self,
            account: &str,
            thread: &str,
            id: &str,
        ) -> Result<Source> {
            source(&self.conn, account, thread, id)
        }

        pub(crate) fn file_forward_targets(
            &self,
            account: &str,
            thread: &str,
            id: &str,
            query: &str,
        ) -> Result<Vec<crate::store::forward::ForwardTarget>> {
            source(&self.conn, account, thread, id)?;
            self.cached_forward_targets(account, query)
        }

        pub(crate) fn reserve_file_forward(
            &mut self,
            account: &str,
            source_thread: &str,
            id: &str,
            thread: &str,
            now: i64,
        ) -> Result<(u64, Source)> {
            let source = source(&self.conn, account, source_thread, id)?;
            destination(self, account, thread)?;
            ensure!(
                !attachments::upload_active(&self.conn, account)?,
                "Upload already active"
            );
            ensure!(!self.conn.query_row("SELECT EXISTS(SELECT 1 FROM file_forward_outbox WHERE account_id=?1 AND source_thread_id=?2 AND source_message_id=?3 AND thread_id=?4 AND state IN ('preparing','resource_ready','sending','unknown','acknowledged'))",params![account,source_thread,id,thread],|r|r.get::<_,bool>(0))?,"File forward unresolved");
            ensure!(self.conn.query_row("SELECT count(*) FROM file_forward_outbox WHERE account_id=?1 AND state IN ('preparing','resource_ready','sending','unknown','acknowledged')",[account],|r|r.get::<_,i64>(0))?<100,"Too many unresolved file forwards");
            let tx = self.conn.transaction()?;
            let previous: Option<i64> = tx
                .query_row(
                    "SELECT last_id FROM outgoing_counters WHERE account_id=?1",
                    [account],
                    |r| r.get(0),
                )
                .optional()?;
            let client = now.max(
                previous
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or(FailureReason::Validation)?,
            );
            ensure!(
                now > 0 && (1..=9_007_199_254_740_991).contains(&client),
                "Invalid forward identifier"
            );
            tx.execute("INSERT INTO outgoing_counters VALUES(?1,?2) ON CONFLICT(account_id) DO UPDATE SET last_id=excluded.last_id",params![account,client])?;
            tx.execute("INSERT INTO file_forward_outbox(account_id,client_id,thread_id,source_thread_id,source_message_id,source_fingerprint,reference,created_at_ms,state) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'preparing')",params![account,client.to_string(),thread,source_thread,id,source.fingerprint,serde_json::to_string(&source.reference)?,now])?;
            tx.commit()?;
            Ok((client as u64, source))
        }

        pub(crate) fn file_forward_valid(&self, account: &str, client: u64) -> Result<()> {
            let (thread,original,id,hash):(String,String,String,String)=self.conn.query_row("SELECT thread_id,source_thread_id,source_message_id,source_fingerprint FROM file_forward_outbox WHERE account_id=?1 AND client_id=?2",params![account,client.to_string()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
            destination(self, account, &thread)?;
            ensure!(
                source(&self.conn, account, &original, &id)?.fingerprint == hash,
                "File source changed"
            );
            Ok(())
        }

        pub(crate) fn file_forward_resource(
            &mut self,
            account: &str,
            client: u64,
            parameters: &serde_json::Value,
            content: &MediaMessageContent,
            file_id: &str,
        ) -> Result<()> {
            self.file_forward_valid(account, client)?;
            crate::protocol::upload::file_id(&serde_json::json!(file_id))?;
            ensure!(file_id.len() <= 256, "Invalid file resource ID");
            let (thread,original,id,reference):(String,String,String,String)=self.conn.query_row("SELECT thread_id,source_thread_id,source_message_id,reference FROM file_forward_outbox WHERE account_id=?1 AND client_id=?2",params![account,client.to_string()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
            let mut original = source(&self.conn, account, &original, &id)?.wire;
            let uploaded = wire::source(content)?;
            original.url = uploaded.url.clone();
            ensure!(
                original == uploaded,
                "Forward resource changed the source file"
            );
            wire::validate_stored(
                parameters,
                &Target::from_thread(&thread)?,
                client,
                &serde_json::from_str(&reference)?,
                content,
            )?;
            let bytes = serde_json::to_vec(parameters)?;
            ensure!(
                bytes.len() <= MAX_METADATA && content.as_json().len() <= MAX_METADATA,
                "File metadata exceeds limit"
            );
            ensure!(self.conn.execute("UPDATE file_forward_outbox SET parameters=?3,media_metadata=?4,parameters_hash=?5,file_id=?6,state='resource_ready' WHERE account_id=?1 AND client_id=?2 AND state='preparing'",params![account,client.to_string(),bytes,content.as_json(),Sha256::digest(&bytes).as_slice(),file_id])?==1,"File resource transition conflict");
            Ok(())
        }

        pub(crate) fn begin_file_forward(&mut self, account: &str, client: u64) -> Result<Vec<u8>> {
            self.file_forward_valid(account, client)?;
            let intent = bound_intent(&self.conn, account, client)?;
            ensure!(self.conn.execute("UPDATE file_forward_outbox SET state='sending' WHERE account_id=?1 AND client_id=?2 AND state='resource_ready'",params![account,client.to_string()])?==1,"File dispatch conflict");
            Ok(intent.parameters)
        }

        pub(crate) fn fail_file_forward(
            &mut self,
            account: &str,
            client: u64,
            unknown: bool,
        ) -> Result<()> {
            self.conn.execute("UPDATE file_forward_outbox SET state=CASE WHEN state='sending' THEN ?3 ELSE 'interrupted' END WHERE account_id=?1 AND client_id=?2 AND state IN ('preparing','resource_ready','sending')",params![account,client.to_string(),if unknown{"unknown"}else{"rejected"}])?;
            Ok(())
        }

        pub(crate) fn confirmed_file_forward(
            &mut self,
            account: &str,
            client: u64,
        ) -> Result<Option<String>> {
            let known:bool=self.conn.query_row("SELECT state IN ('acknowledged','accepted') FROM file_forward_outbox WHERE account_id=?1 AND client_id=?2",params![account,client.to_string()],|r|r.get(0))?;
            if known {
                Ok(Some(self.accept_file_forward(account, client)?.0.id))
            } else {
                Ok(None)
            }
        }

        pub(crate) fn recover_file_forwards(&mut self, account: &str) -> Result<()> {
            self.conn.execute("UPDATE file_forward_outbox SET state=CASE WHEN state='sending' THEN 'unknown' ELSE 'interrupted' END WHERE account_id=?1 AND state IN ('preparing','resource_ready','sending')",[account])?;
            let ids = {
                let mut s=self.conn.prepare("SELECT client_id FROM file_forward_outbox WHERE account_id=?1 AND state='acknowledged' LIMIT 100")?;
                let rows = s
                    .query_map([account], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                rows
            };
            for id in ids {
                self.accept_file_forward(account, id.parse()?)?;
            }
            Ok(())
        }

        pub(crate) fn record_file_forward_ack(
            &mut self,
            account: &str,
            client: u64,
            ack: &SendAck,
        ) -> Result<()> {
            crate::protocol::messaging::numeric_id(&ack.server_id)?;
            ensure!(
                ack.timestamp_ms
                    .is_some_and(|ts| (1..=9_007_199_254_740_991).contains(&ts)),
                "Invalid file forward acknowledgement"
            );
            let thread: String = self.conn.query_row(
                "SELECT thread_id FROM file_forward_outbox WHERE account_id=?1 AND client_id=?2",
                params![account, client.to_string()],
                |r| r.get(0),
            )?;
            ensure!(!self.conn.query_row("SELECT EXISTS(SELECT 1 FROM outgoing WHERE account_id=?1 AND thread_id=?2 AND server_id=?3) OR EXISTS(SELECT 1 FROM attachment_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3) OR EXISTS(SELECT 1 FROM photo_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3) OR EXISTS(SELECT 1 FROM forward_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3) OR EXISTS(SELECT 1 FROM voice_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3) OR EXISTS(SELECT 1 FROM photo_forward_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3)",params![account,thread,ack.server_id],|r|r.get::<_,bool>(0))?,FailureReason::ConflictingEcho);
            ensure!(self.conn.execute("UPDATE file_forward_outbox SET state=CASE WHEN state='accepted' THEN state ELSE 'acknowledged' END,server_id=?3,server_ts=COALESCE(server_ts,?4) WHERE account_id=?1 AND client_id=?2 AND state IN ('sending','unknown','acknowledged','accepted') AND (server_id IS NULL OR server_id=?3)",params![account,client.to_string(),ack.server_id,ack.timestamp_ms])?==1,"File acknowledgement conflict");
            Ok(())
        }

        pub(crate) fn accept_file_forward(
            &mut self,
            account: &str,
            client: u64,
        ) -> Result<(Message, Conversation)> {
            let tx = self.conn.transaction()?;
            let (server,ts):(String,i64)=tx.query_row("SELECT server_id,COALESCE(server_ts,created_at_ms) FROM file_forward_outbox WHERE account_id=?1 AND client_id=?2 AND state IN ('acknowledged','accepted')",params![account,client.to_string()],|r|Ok((r.get(0)?,r.get(1)?)))?;
            let intent = bound_intent(&tx, account, client)?;
            let thread = intent.thread;
            let canonical = intent.content;
            let content = if let Some(wire) = message_media::load(&tx, account, &thread, &server)? {
                verify_echo(&canonical, &wire, &intent.file_id)?;
                wire
            } else {
                canonical
            };
            let mut message = Message {
                account_id: account.into(),
                thread_id: thread.clone(),
                id: server,
                sender: account.into(),
                sent_at_ms: ts,
                text: MediaKind::File.legacy_placeholder().into(),
                source_client_id: Some(client.to_string()),
                reply_blocked: true,
                recalled: false,
                expires_at_ms: None,
                mentions: Vec::new(),
                quote: None,
                sticker: None,
                media: Some(content.descriptor().clone()),
            };
            insert_validated_with_media(&tx, std::iter::once((&message, None, Some(&content))))?;
            message_reply::persist(&tx, &message, None)?;
            super::super::forward::persist(
                &tx,
                &message,
                &ForwardMarker::Parsed(intent.reference),
            )?;
            message_reply::hydrate(&tx, &mut message)?;
            ensure!(tx.execute("UPDATE file_forward_outbox SET state='accepted' WHERE account_id=?1 AND client_id=?2 AND state IN ('acknowledged','accepted')",params![account,client.to_string()])?==1,"File accept conflict");
            let conversation = tx.query_row(
                CONVERSATION_SQL,
                params![account, thread, MAX_PREVIEW_CHARS as i64],
                conversation_row,
            )?;
            tx.commit()?;
            Ok((message, conversation))
        }
    }
}

#[cfg(feature = "messaging")]
pub(crate) use live::{persist_source, recall_source, reconcile_received};

#[cfg(all(test, feature = "messaging"))]
mod tests {
    use super::*;
    use crate::protocol::{
        file_forward as wire,
        forward::{ForwardMarker, ForwardReference},
        messaging::{self, SendAck, Target},
        recall::RecallNotice,
        upload,
    };
    use serde_json::{json, Value};
    const TIME: i64 = 1_760_000_000_000;
    const HASH: &str = "900150983cd24fb0d6963f7d28e17f72";

    fn content(url: &str) -> MediaMessageContent {
        upload::media_content("Tổng hợp.txt", "txt", 3, HASH, url).unwrap()
    }
    fn packet() -> Value {
        json!({"error_code":0,"data":{"msgs":[{"uidFrom":"22","idTo":"11","msgId":"900","cliMsgId":"800","ts":TIME,"ttl":0,"msgType":"share.file","content":serde_json::from_str::<Value>(content("https://files.zdn.vn/source.txt").as_json()).unwrap()}]}})
    }
    fn packet_with_file_ids(source_id: Value) -> Value {
        let mut packet = packet();
        packet["data"]["msgs"][0]["content"]["fileId"] = json!(123);
        packet["data"]["msgs"][0]["content"]["params"]["fileId"] = source_id;
        packet
    }
    fn receive(store: &mut MessageStore, packet: &Value) {
        let incoming = messaging::incoming_messages("11", packet)
            .unwrap()
            .remove(0);
        store
            .receive_batch_with_recalls(
                "11",
                &[(
                    (
                        incoming.message,
                        incoming.client_id,
                        incoming.info,
                        incoming.media,
                        incoming.quote_content,
                    ),
                    incoming.forward,
                )],
                None,
                &[],
                ReceiveContext::OfflineSync,
                &[],
            )
            .unwrap();
    }
    fn friend(store: &mut MessageStore, id: &str) {
        store.conn.execute("INSERT INTO directory_entries(account_id,thread_id,remote_id,is_group,display_name,search_name,is_friend,is_blocked,observed_at_ms) VALUES('11',?1,?2,0,'Synthetic friend','synthetic friend',1,0,1)",params![format!("d:{id}"),id]).unwrap();
    }
    fn group(store: &mut MessageStore, id: &str) {
        store.conn.execute("INSERT INTO directory_entries(account_id,thread_id,remote_id,is_group,display_name,search_name,member_count,observed_at_ms) VALUES('11',?1,?2,1,'Synthetic group','synthetic group',3,1)",params![format!("g:{id}"),id]).unwrap();
    }
    fn seeded() -> MessageStore {
        let mut store = MessageStore::in_memory().unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        receive(&mut store, &packet());
        friend(&mut store, "33");
        store
    }
    fn dispatch(store: &mut MessageStore) -> (u64, ForwardReference, MediaMessageContent) {
        dispatch_to(store, "d:33")
    }
    fn dispatch_to(
        store: &mut MessageStore,
        thread: &str,
    ) -> (u64, ForwardReference, MediaMessageContent) {
        let (id, source) = store
            .reserve_file_forward("11", "d:22", "900", thread, TIME + 100)
            .unwrap();
        let raw = wire::content(&source.wire, "https://files.zdn.vn/renewed.txt").unwrap();
        let params = wire::parameters(
            &Target::from_thread(thread).unwrap(),
            id,
            "synthetic-device",
            &source.wire,
            "https://files.zdn.vn/renewed.txt",
            &source.reference,
            thread.starts_with("g:").then_some(0),
        )
        .unwrap();
        store
            .file_forward_resource("11", id, &params, &raw, "987")
            .unwrap();
        store.begin_file_forward("11", id).unwrap();
        (id, source.reference, raw)
    }
    fn ack() -> SendAck {
        SendAck {
            server_id: "901".into(),
            timestamp_ms: Some(TIME + 200),
        }
    }
    fn echo(
        store: &mut MessageStore,
        id: u64,
        reference: &ForwardReference,
        raw: MediaMessageContent,
        thread: &str,
    ) -> Result<()> {
        echo_at(store, id, reference, raw, thread, TIME + 201)
    }
    fn echo_at(
        store: &mut MessageStore,
        id: u64,
        reference: &ForwardReference,
        raw: MediaMessageContent,
        thread: &str,
        sent_at_ms: i64,
    ) -> Result<()> {
        let message = Message {
            account_id: "11".into(),
            thread_id: thread.into(),
            id: "901".into(),
            sender: "11".into(),
            text: MediaKind::File.legacy_placeholder().into(),
            source_client_id: None,
            reply_blocked: true,
            recalled: false,
            expires_at_ms: None,
            mentions: Vec::new(),
            quote: None,
            sticker: None,
            media: Some(raw.descriptor().clone()),
            sent_at_ms,
        };
        store.receive_batch_with_recalls(
            "11",
            &[(
                (message, Some(id.to_string()), None, Some(raw), None),
                Some(ForwardMarker::FileSource {
                    client_id: None,
                    eligible: Some(false),
                    forwarded: true,
                    reference: Some(reference.clone()),
                }),
            )],
            None,
            &[],
            ReceiveContext::OfflineSync,
            &[],
        )?;
        Ok(())
    }

    #[test]
    fn schema_33_upgrade_preserves_history_without_inventing_file_proofs() {
        let store = seeded();
        store.conn.execute_batch("DROP TABLE file_forward_outbox; DROP TABLE file_forward_sources; PRAGMA user_version=33;").unwrap();
        let store = MessageStore::initialize(store.conn).unwrap();
        assert_eq!(store.page("11", "d:22", None, 10).unwrap().len(), 1);
        for table in ["file_forward_sources", "file_forward_outbox"] {
            assert_eq!(
                store
                    .conn
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert_eq!(
            store
                .conn
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
        store
            .conn
            .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        assert!(MessageStore::initialize(store.conn).is_err());
    }

    #[test]
    fn authenticated_file_source_requires_ttl_and_sticky_supported_identity() {
        let mut store = MessageStore::in_memory().unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        let mut preview = packet();
        preview["data"]["msgs"][0]
            .as_object_mut()
            .unwrap()
            .remove("ttl");
        receive(&mut store, &preview);
        assert!(store.file_forward_source("11", "d:22", "900").is_err());
        receive(&mut store, &packet());
        let source = store.file_forward_source("11", "d:22", "900").unwrap();
        assert_eq!(source.wire.checksum, HASH);
        assert_eq!(source.wire.size, 3);
        let message = store.page("11", "d:22", None, 10).unwrap().remove(0);
        assert!(message.file_forward_candidate());
        assert!(message.reply_reference().is_none());
        receive(&mut store, &preview);
        assert!(store.file_forward_source("11", "d:22", "900").is_ok());
        // Unsupported outer properties revoke positive proof even without TTL.
        preview["data"]["msgs"][0]["properties"] = json!({"unsupported":true});
        receive(&mut store, &preview);
        receive(&mut store, &packet());
        assert!(store.file_forward_source("11", "d:22", "900").is_err());
    }

    #[test]
    fn source_file_ids_need_positive_ttl_and_never_revive_legacy_or_revoked_proofs() {
        let packet = packet_with_file_ids(json!("456"));
        let mut preview = packet.clone();
        preview["data"]["msgs"][0]
            .as_object_mut()
            .unwrap()
            .remove("ttl");
        let mut store = MessageStore::in_memory().unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        receive(&mut store, &preview);
        assert!(store.file_forward_source("11", "d:22", "900").is_err());
        let proofs: i64 = store
            .conn
            .query_row("SELECT count(*) FROM file_forward_sources", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(proofs, 0);
        receive(&mut store, &packet);
        assert!(store.file_forward_source("11", "d:22", "900").is_ok());

        for legacy_null_client in [true, false] {
            let mut store = MessageStore::in_memory().unwrap();
            store.replace_live_privacy("11", &[], None).unwrap();
            receive(&mut store, &packet);
            if legacy_null_client {
                // Schema 34 rejected source IDs before capturing the client.
                // That refusal cannot be distinguished from a blocked frame.
                let message = store.page("11", "d:22", None, 10).unwrap().remove(0);
                store
                    .conn
                    .execute("DELETE FROM file_forward_sources", [])
                    .unwrap();
                live::persist_source(&store.conn, &message, None, Some(false)).unwrap();
            } else {
                let mut blocked = packet.clone();
                blocked["data"]["msgs"][0]["properties"] = json!({"unsupported":true});
                receive(&mut store, &blocked);
            }
            let previous: (Option<String>, bool, String) = store
                .conn
                .query_row(
                    "SELECT client_id,eligible,fingerprint FROM file_forward_sources",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert!(!previous.1);
            assert_eq!(previous.0.is_none(), legacy_null_client);
            receive(&mut store, &packet);
            assert!(store.file_forward_source("11", "d:22", "900").is_err());
            let current: (Option<String>, bool, String) = store
                .conn
                .query_row(
                    "SELECT client_id,eligible,fingerprint FROM file_forward_sources",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(current, previous);
        }
    }

    #[test]
    fn friend_filter_precedes_limit_and_rechecks_source_target_privacy() {
        let mut store = seeded();
        for n in 100..130 {
            store.conn.execute("INSERT INTO directory_entries(account_id,thread_id,remote_id,is_group,display_name,search_name,member_count,observed_at_ms) VALUES('11',?1,?2,1,'A group','a group',100,1)",params![format!("g:{n}"),n.to_string()]).unwrap();
        }
        assert_eq!(
            store.file_forward_targets("11", "d:22", "900", "").unwrap()[0].thread_id,
            "d:33"
        );
        for target in ["g:100", "d:11", "d:44"] {
            assert!(store
                .reserve_file_forward("11", "d:22", "900", target, TIME + 1)
                .is_err());
        }
        assert!(store.file_forward_targets("77", "d:22", "900", "").is_err());
        assert!(store.file_forward_targets("11", "g:22", "900", "").is_err());
        let (id, _) = store
            .reserve_file_forward("11", "d:22", "900", "d:33", TIME + 1)
            .unwrap();
        assert!(store
            .reserve_attachment(
                "11",
                "d:33",
                &attachments::AttachmentSpec {
                    file_name: "other.txt".into(),
                    size: 3,
                    checksum: HASH.into()
                },
                TIME + 2
            )
            .is_err());
        store
            .replace_live_privacy("11", &["d:22".into()], Some("d:22"))
            .unwrap();
        assert!(store.file_forward_valid("11", id).is_err());
        store.replace_live_privacy("11", &[], None).unwrap();
        store
            .conn
            .execute("INSERT INTO e2ee_threads VALUES('11','d:33')", [])
            .unwrap();
        assert!(store.file_forward_valid("11", id).is_err());
    }

    #[test]
    fn group_file_candidates_are_scoped_and_recheck_cached_destination_guards() {
        let mut store = seeded();
        store.conn.execute_batch(
            "INSERT INTO directory_entries(account_id,thread_id,remote_id,is_group,display_name,search_name,member_count,observed_at_ms)
             VALUES('11','g:33','33',1,'Synthetic eligible','synthetic eligible',99,1),
                   ('11','g:44','44',1,'Synthetic hidden','synthetic hidden',3,1),
                   ('11','g:45','45',1,'Synthetic encrypted','synthetic encrypted',3,1),
                   ('11','g:46','46',1,'Synthetic left','synthetic left',3,1),
                   ('11','g:47','47',1,'Synthetic leaving','synthetic leaving',3,1),
                   ('11','g:48','48',1,'Synthetic large','synthetic large',100,1),
                   ('11','g:50','50',1,'Synthetic empty','synthetic empty',0,1),
                   ('77','g:49','49',1,'Synthetic other account','synthetic other account',3,1);
             INSERT INTO e2ee_threads VALUES('11','g:45');
             INSERT INTO group_left VALUES('11','g:46',1);
             INSERT INTO group_left VALUES('77','g:33',1);",
        ).unwrap();
        store
            .replace_live_privacy("11", &["g:44".into()], Some("g:44"))
            .unwrap();
        store.prepare_group_leave("11", "g:47", TIME).unwrap();
        let targets = store
            .file_forward_targets("11", "d:22", "900", "synthetic")
            .unwrap();
        assert_eq!(
            targets
                .iter()
                .map(|target| target.thread_id.as_str())
                .collect::<Vec<_>>(),
            ["g:33", "d:33"]
        );
        for thread in [
            "g:44", "g:45", "g:46", "g:47", "g:48", "g:49", "g:50", "g:51", "d:11",
        ] {
            assert!(
                store
                    .reserve_file_forward("11", "d:22", "900", thread, TIME + 1)
                    .is_err(),
                "{thread}"
            );
        }
        for (account, source, query) in
            [("77", "d:22", ""), ("11", "g:22", ""), ("11", "d:22", "\n")]
        {
            assert!(store
                .file_forward_targets(account, source, "900", query)
                .is_err());
        }
        let (client, _) = store
            .reserve_file_forward("11", "d:22", "900", "g:33", TIME + 1)
            .unwrap();
        store.file_forward_valid("11", client).unwrap();
        assert!(store.file_forward_valid("77", client).is_err());
        store.prepare_group_leave("11", "g:33", TIME + 2).unwrap();
        assert!(store.file_forward_valid("11", client).is_err());
        store.fail_file_forward("11", client, false).unwrap();
        // Leaving a group does not forbid the friend with the same remote ID.
        store
            .reserve_file_forward("11", "d:22", "900", "d:33", TIME + 3)
            .unwrap();
    }

    #[test]
    fn prepared_group_file_rechecks_hidden_encryption_size_and_privacy() {
        for invalidate in [
            "INSERT INTO temp.live_hidden(account_id,thread_id) VALUES('11','g:33')",
            "INSERT INTO e2ee_threads VALUES('11','g:33')",
            "UPDATE directory_entries SET member_count=100 WHERE account_id='11' AND thread_id='g:33'",
            "UPDATE directory_entries SET member_count=0 WHERE account_id='11' AND thread_id='g:33'",
            "UPDATE temp.live_privacy SET ready=0 WHERE account_id='11'",
        ] {
            let mut store = seeded();
            group(&mut store, "33");
            let (client, _) = store.reserve_file_forward("11", "d:22", "900", "g:33", TIME + 1).unwrap();
            store.file_forward_valid("11", client).unwrap();
            store.conn.execute(invalidate, []).unwrap();
            assert!(store.file_forward_valid("11", client).is_err(), "{invalidate}");
        }
    }

    #[test]
    fn unknown_group_file_restart_keeps_namespace_and_allows_known_receipt_repair() {
        let path = std::env::temp_dir().join(format!(
            "zalo-file-forward-group-{}.sqlite",
            crate::domain::local_message_id().unwrap()
        ));
        let mut store = MessageStore::open(&path).unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        receive(&mut store, &packet());
        friend(&mut store, "33");
        group(&mut store, "33");
        group(&mut store, "34");
        let (client, reference, raw) = dispatch_to(&mut store, "g:33");
        assert!(echo(&mut store, client, &reference, raw.clone(), "d:33").is_err());
        assert!(echo(&mut store, client, &reference, raw, "g:34").is_err());
        drop(store);
        let mut store = MessageStore::open(&path).unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        store.recover_file_forwards("11").unwrap();
        let state: String = store
            .conn
            .query_row(
                "SELECT state FROM file_forward_outbox WHERE account_id='11' AND client_id=?1",
                [client.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "unknown");
        assert!(store
            .reserve_file_forward("11", "d:22", "900", "g:33", TIME + 300)
            .is_err());
        for thread in ["d:33", "g:34"] {
            let (other, _) = store
                .reserve_file_forward("11", "d:22", "900", thread, TIME + 300)
                .unwrap();
            assert_ne!(other, client);
            store.fail_file_forward("11", other, false).unwrap();
        }
        // Uncertain transport is not a reason to resend; a later exact receipt
        // can repair history after source recall or destination access changes.
        let notice = RecallNotice {
            thread_id: "d:22".into(),
            message_id: "900".into(),
            actor_id: "22".into(),
            client_id: Some("800".into()),
            event_id: "990".into(),
            occurred_at_ms: TIME + 300,
        };
        store
            .receive_batch_with_recalls(
                "11",
                &[],
                None,
                &[],
                ReceiveContext::OfflineSync,
                &[notice],
            )
            .unwrap();
        store
            .conn
            .execute("INSERT INTO group_left VALUES('11','g:33',1)", [])
            .unwrap();
        store
            .replace_live_privacy("11", &["g:33".into()], None)
            .unwrap();
        assert!(store.file_forward_valid("11", client).is_err());
        assert!(store.record_file_forward_ack("77", client, &ack()).is_err());
        store.record_file_forward_ack("11", client, &ack()).unwrap();
        let (message, _) = store.accept_file_forward("11", client).unwrap();
        assert_eq!(message.thread_id, "g:33");
        store.replace_live_privacy("11", &[], None).unwrap();
        assert!(store.message_media("11", "g:33", "901").unwrap().is_some());
        assert!(store.message_media("11", "d:33", "901").unwrap().is_none());
        assert!(store.message_media("11", "g:34", "901").unwrap().is_none());
        drop(store);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn group_file_ack_orders_keep_source_ids_immutable_and_first_full_server_media() {
        for http_first in [false, true] {
            let path = std::env::temp_dir().join(format!(
                "zalo-file-forward-group-echo-{}.sqlite",
                crate::domain::local_message_id().unwrap()
            ));
            let mut store = MessageStore::open(&path).unwrap();
            store.replace_live_privacy("11", &[], None).unwrap();
            receive(&mut store, &packet_with_file_ids(json!("456")));
            group(&mut store, "33");
            let (client, reference, canonical) = dispatch_to(&mut store, "g:33");
            let intent: Vec<u8> = store
                .conn
                .query_row(
                    "SELECT parameters FROM file_forward_outbox WHERE client_id=?1",
                    [client.to_string()],
                    |r| r.get(0),
                )
                .unwrap();
            let request: Value = serde_json::from_slice(&intent).unwrap();
            assert_eq!(request["grid"], "33");
            assert_eq!(request["visibility"], 0);
            assert!(request.get("toId").is_none());
            assert!(request.get("imei").is_none());
            let mut value: Value = serde_json::from_str(canonical.as_json()).unwrap();
            value["fileId"] = json!(987);
            value["params"]["fileId"] = json!(if http_first { "456" } else { "987" });
            value["params"] = json!(value["params"].to_string());
            let raw = MediaMessageContent::new(MediaKind::File, &value).unwrap();
            if http_first {
                store.record_file_forward_ack("11", client, &ack()).unwrap();
                store.accept_file_forward("11", client).unwrap();
            }
            echo(&mut store, client, &reference, raw.clone(), "g:33").unwrap();
            store.record_file_forward_ack("11", client, &ack()).unwrap();
            store.accept_file_forward("11", client).unwrap();
            drop(store);
            let mut store = MessageStore::open(&path).unwrap();
            store.replace_live_privacy("11", &[], None).unwrap();
            store.recover_file_forwards("11").unwrap();
            echo(&mut store, client, &reference, raw.clone(), "g:33").unwrap();
            assert_eq!(
                store
                    .message_media("11", "g:33", "901")
                    .unwrap()
                    .unwrap()
                    .as_json(),
                raw.as_json()
            );
            let unchanged: Vec<u8> = store
                .conn
                .query_row(
                    "SELECT parameters FROM file_forward_outbox WHERE client_id=?1",
                    [client.to_string()],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(unchanged, intent);
            assert_eq!(
                serde_json::from_str::<Value>(canonical.as_json()).unwrap()["params"]["fileId"],
                "456"
            );
            // A later alternate representation cannot replace the first push.
            let mut changed = value;
            changed["params"] = serde_json::from_str(changed["params"].as_str().unwrap()).unwrap();
            assert!(echo(
                &mut store,
                client,
                &reference,
                MediaMessageContent::new(MediaKind::File, &changed).unwrap(),
                "g:33"
            )
            .is_err());
            drop(store);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn unknown_file_forward_survives_restart_and_source_recall_does_not_block_receipt_repair() {
        let path = std::env::temp_dir().join(format!(
            "zalo-file-forward-{}.sqlite",
            crate::domain::local_message_id().unwrap()
        ));
        let mut store = MessageStore::open(&path).unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        receive(&mut store, &packet());
        friend(&mut store, "33");
        let (id, _, _) = dispatch(&mut store);
        drop(store);
        let mut store = MessageStore::open(&path).unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        store.recover_file_forwards("11").unwrap();
        assert!(store
            .reserve_file_forward("11", "d:22", "900", "d:33", TIME + 300)
            .is_err());
        let notice = RecallNotice {
            thread_id: "d:22".into(),
            message_id: "900".into(),
            actor_id: "22".into(),
            client_id: Some("800".into()),
            event_id: "990".into(),
            occurred_at_ms: TIME + 300,
        };
        store
            .receive_batch_with_recalls(
                "11",
                &[],
                None,
                &[],
                ReceiveContext::OfflineSync,
                &[notice],
            )
            .unwrap();
        assert!(store.file_forward_source("11", "d:22", "900").is_err());
        assert!(store.record_file_forward_ack("77", id, &ack()).is_err());
        store.record_file_forward_ack("11", id, &ack()).unwrap();
        let sent = store.accept_file_forward("11", id).unwrap().0;
        assert_eq!(sent.thread_id, "d:33");
        assert!(sent.media.is_some());
        assert_eq!(
            store.confirmed_file_forward("11", id).unwrap(),
            Some("901".into())
        );
        drop(store);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn enriched_file_echo_preserves_first_raw_for_both_ack_orders_and_restart() {
        for http_first in [false, true] {
            let path = std::env::temp_dir().join(format!(
                "zalo-file-forward-echo-{}.sqlite",
                crate::domain::local_message_id().unwrap()
            ));
            let mut store = MessageStore::open(&path).unwrap();
            store.replace_live_privacy("11", &[], None).unwrap();
            receive(&mut store, &packet());
            friend(&mut store, "33");
            let (id, reference, canonical) = dispatch(&mut store);
            let mut value: Value = serde_json::from_str(canonical.as_json()).unwrap();
            value["fileId"] = json!(987);
            value["params"]["fileId"] = json!("987");
            value["params"] = json!(serde_json::to_string_pretty(&value["params"]).unwrap());
            let raw = MediaMessageContent::new(MediaKind::File, &value).unwrap();
            if http_first {
                store.record_file_forward_ack("11", id, &ack()).unwrap();
                store.accept_file_forward("11", id).unwrap();
            }
            echo(&mut store, id, &reference, raw.clone(), "d:33").unwrap();
            store.record_file_forward_ack("11", id, &ack()).unwrap();
            store.accept_file_forward("11", id).unwrap();
            echo(&mut store, id, &reference, raw.clone(), "d:33").unwrap();
            assert_eq!(
                store
                    .message_media("11", "d:33", "901")
                    .unwrap()
                    .unwrap()
                    .as_json(),
                raw.as_json()
            );
            drop(store);
            let mut store = MessageStore::open(&path).unwrap();
            store.recover_file_forwards("11").unwrap();
            store.accept_file_forward("11", id).unwrap();
            assert_eq!(
                store
                    .message_media("11", "d:33", "901")
                    .unwrap()
                    .unwrap()
                    .as_json(),
                raw.as_json()
            );
            drop(store);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn preserved_source_id_and_fresh_upload_echo_id_keep_exact_intent_and_first_raw() {
        for http_first in [false, true] {
            for encoded_params in [false, true] {
                for echoed_id in [json!(456), json!("456"), json!(987), json!("987")] {
                    let path = std::env::temp_dir().join(format!(
                        "zalo-file-forward-source-id-{}.sqlite",
                        crate::domain::local_message_id().unwrap()
                    ));
                    let source_id = if encoded_params {
                        json!(456)
                    } else {
                        json!("456")
                    };
                    let mut store = MessageStore::open(&path).unwrap();
                    store.replace_live_privacy("11", &[], None).unwrap();
                    let mut packet = packet_with_file_ids(source_id.clone());
                    if encoded_params {
                        packet["data"]["msgs"][0]["content"]["fileId"] = json!("123");
                        let params = packet["data"]["msgs"][0]["content"]["params"].to_string();
                        packet["data"]["msgs"][0]["content"]["params"] = json!(params);
                    }
                    receive(&mut store, &packet);
                    friend(&mut store, "33");
                    let (id, reference, canonical) = dispatch(&mut store);
                    let canonical_value: Value = serde_json::from_str(canonical.as_json()).unwrap();
                    assert!(canonical_value.get("fileId").is_none());
                    assert_eq!(canonical_value["params"]["fileId"], source_id);
                    let intent: Vec<u8> = store
                        .conn
                        .query_row(
                            "SELECT parameters FROM file_forward_outbox WHERE client_id=?1",
                            [id.to_string()],
                            |r| r.get(0),
                        )
                        .unwrap();
                    let envelope: Value = serde_json::from_slice(&intent).unwrap();
                    let info: Value =
                        serde_json::from_str(envelope["msgInfo"].as_str().unwrap()).unwrap();
                    let params: Value =
                        serde_json::from_str(info["params"].as_str().unwrap()).unwrap();
                    assert_eq!(params["fileId"], source_id);

                    let mut value = canonical_value;
                    value["fileId"] = if encoded_params {
                        json!("987")
                    } else {
                        json!(987)
                    };
                    value["params"]["fileId"] = echoed_id;
                    if encoded_params {
                        value["params"] =
                            json!(serde_json::to_string_pretty(&value["params"]).unwrap());
                    }
                    let raw = MediaMessageContent::new(MediaKind::File, &value).unwrap();
                    if http_first {
                        store.record_file_forward_ack("11", id, &ack()).unwrap();
                        store.accept_file_forward("11", id).unwrap();
                    }
                    echo(&mut store, id, &reference, raw.clone(), "d:33").unwrap();
                    store.record_file_forward_ack("11", id, &ack()).unwrap();
                    store.accept_file_forward("11", id).unwrap();
                    // Neither source/fresh ID normalization nor HTTP repair may
                    // overwrite the first authenticated raw representation.
                    let mut changed: Value = serde_json::from_str(raw.as_json()).unwrap();
                    changed["fileId"] = if encoded_params {
                        json!(987)
                    } else {
                        json!("987")
                    };
                    let changed = MediaMessageContent::new(MediaKind::File, &changed).unwrap();
                    assert!(echo(&mut store, id, &reference, changed, "d:33").is_err());
                    drop(store);
                    let mut store = MessageStore::open(&path).unwrap();
                    store.recover_file_forwards("11").unwrap();
                    store.accept_file_forward("11", id).unwrap();
                    assert_eq!(
                        store
                            .message_media("11", "d:33", "901")
                            .unwrap()
                            .unwrap()
                            .as_json(),
                        raw.as_json()
                    );
                    let saved: Vec<u8> = store
                        .conn
                        .query_row(
                            "SELECT parameters FROM file_forward_outbox WHERE client_id=?1",
                            [id.to_string()],
                            |r| r.get(0),
                        )
                        .unwrap();
                    assert_eq!(saved, intent);
                    drop(store);
                    std::fs::remove_file(path).unwrap();
                }
            }
        }
    }

    #[test]
    fn source_id_echo_rejects_missing_preserved_id_and_unrelated_location_ids() {
        for mode in 0..7 {
            let mut store = MessageStore::in_memory().unwrap();
            store.replace_live_privacy("11", &[], None).unwrap();
            receive(&mut store, &packet_with_file_ids(json!("456")));
            friend(&mut store, "33");
            let (id, reference, canonical) = dispatch(&mut store);
            let mut value: Value = serde_json::from_str(canonical.as_json()).unwrap();
            match mode {
                0 => {
                    value["params"].as_object_mut().unwrap().remove("fileId");
                }
                1 => value["params"]["fileId"] = json!(988),
                2 => value["fileId"] = json!(456),
                3 => value["fileId"] = json!(""),
                4 => value["params"]["fileId"] = json!(-1),
                5 => value["params"]["fileId"] = json!(true),
                _ => {
                    value["fileId"] = json!(988);
                    value["params"]["fileId"] = json!(987);
                }
            }
            let raw = MediaMessageContent::new(MediaKind::File, &value).unwrap();
            assert!(
                echo(&mut store, id, &reference, raw, "d:33").is_err(),
                "mode {mode}"
            );
            assert!(store.message_media("11", "d:33", "901").unwrap().is_none());
            assert!(store.confirmed_file_forward("11", id).unwrap().is_none());
            store.record_file_forward_ack("11", id, &ack()).unwrap();
            store.accept_file_forward("11", id).unwrap();
            assert_eq!(
                store
                    .message_media("11", "d:33", "901")
                    .unwrap()
                    .unwrap()
                    .as_json(),
                canonical.as_json()
            );
        }
    }

    #[test]
    fn wrong_file_echo_id_target_or_unknown_metadata_cannot_acknowledge() {
        for mode in 0..4 {
            let mut store = seeded();
            let (id, reference, canonical) = dispatch(&mut store);
            let mut raw: Value = serde_json::from_str(canonical.as_json()).unwrap();
            match mode {
                0 => raw["fileId"] = json!(988),
                1 => {
                    raw["fileId"] = json!(987);
                    raw["params"]["fileId"] = json!(988)
                }
                2 => raw["params"]["unknown"] = json!(1),
                _ => {}
            }
            let raw = MediaMessageContent::new(MediaKind::File, &raw).unwrap();
            assert!(echo(
                &mut store,
                id,
                &reference,
                raw,
                if mode == 3 { "g:33" } else { "d:33" }
            )
            .is_err());
            assert!(store.message_media("11", "d:33", "901").unwrap().is_none());
            assert!(store.confirmed_file_forward("11", id).unwrap().is_none());
        }
    }

    #[test]
    fn invalid_file_echo_timestamps_cannot_settle_or_prevent_later_receipt_repair() {
        for timestamp in [0, -1, 9_007_199_254_740_992, i64::MAX] {
            let mut store = seeded();
            let (id, reference, canonical) = dispatch(&mut store);
            assert!(
                echo_at(&mut store, id, &reference, canonical, "d:33", timestamp).is_err(),
                "timestamp {timestamp}"
            );
            assert!(store.message_media("11", "d:33", "901").unwrap().is_none());
            assert!(store.confirmed_file_forward("11", id).unwrap().is_none());
            store.record_file_forward_ack("11", id, &ack()).unwrap();
            let message = store.accept_file_forward("11", id).unwrap().0;
            assert_eq!(message.sent_at_ms, TIME + 200);
            assert_eq!(message.thread_id, "d:33");
            assert!(message.media.is_some());
        }
    }

    #[test]
    fn receipt_repair_and_own_echo_revalidate_hashed_typed_final_intent() {
        use sha2::{Digest, Sha256};
        for mode in 0..4 {
            let mut store = seeded();
            let (id, reference, canonical) = dispatch(&mut store);
            store.record_file_forward_ack("11", id, &ack()).unwrap();
            match mode {
                0 => {
                    store
                        .conn
                        .execute(
                            "UPDATE file_forward_outbox SET parameters_hash=zeroblob(32)",
                            [],
                        )
                        .unwrap();
                }
                1 => {
                    let parameters: Vec<u8> = store
                        .conn
                        .query_row("SELECT parameters FROM file_forward_outbox", [], |r| {
                            r.get(0)
                        })
                        .unwrap();
                    let mut parameters: Value = serde_json::from_slice(&parameters).unwrap();
                    parameters["clientId"] = json!("999");
                    let parameters = serde_json::to_vec(&parameters).unwrap();
                    store
                        .conn
                        .execute(
                            "UPDATE file_forward_outbox SET parameters=?1,parameters_hash=?2",
                            params![parameters, Sha256::digest(&parameters).as_slice()],
                        )
                        .unwrap();
                }
                2 => {
                    let mut raw: Value = serde_json::from_str(canonical.as_json()).unwrap();
                    raw["title"] = json!("Changed.txt");
                    store
                        .conn
                        .execute(
                            "UPDATE file_forward_outbox SET media_metadata=?1",
                            [raw.to_string()],
                        )
                        .unwrap();
                }
                _ => {
                    let mut value = serde_json::to_value(&reference).unwrap();
                    value["ts"] = json!(TIME + 99);
                    store
                        .conn
                        .execute(
                            "UPDATE file_forward_outbox SET reference=?1",
                            [value.to_string()],
                        )
                        .unwrap();
                }
            }
            assert!(
                store.accept_file_forward("11", id).is_err(),
                "repair mode {mode}"
            );
            assert!(
                store.recover_file_forwards("11").is_err(),
                "restart mode {mode}"
            );
            assert!(
                echo(&mut store, id, &reference, canonical, "d:33").is_err(),
                "echo mode {mode}"
            );
            assert!(store.message_media("11", "d:33", "901").unwrap().is_none());
            assert!(store
                .reserve_file_forward("11", "d:22", "900", "d:33", TIME + 300)
                .is_err());
        }
    }

    #[test]
    fn pending_incoming_file_recall_needs_exact_actor_client_and_positive_proof() {
        for early in [false, true] {
            let mut store = MessageStore::in_memory().unwrap();
            store.replace_live_privacy("11", &[], None).unwrap();
            let mut preview = packet();
            preview["data"]["msgs"][0]
                .as_object_mut()
                .unwrap()
                .remove("ttl");
            if !early {
                receive(&mut store, &preview);
            }
            let notice = RecallNotice {
                thread_id: "d:22".into(),
                message_id: "900".into(),
                actor_id: "22".into(),
                client_id: Some("800".into()),
                event_id: "990".into(),
                occurred_at_ms: TIME + 100,
            };
            store
                .receive_batch_with_recalls(
                    "11",
                    &[],
                    None,
                    &[],
                    ReceiveContext::OfflineSync,
                    &[notice],
                )
                .unwrap();
            receive(&mut store, &packet());
            assert!(store.page("11", "d:22", None, 10).unwrap()[0].is_recalled());
            assert!(store.message_media("11", "d:22", "900").unwrap().is_none());
            receive(&mut store, &packet());
            assert!(store.file_forward_source("11", "d:22", "900").is_err());
        }
        let mut store = seeded();
        for (actor, client) in [("33", "800"), ("22", "801")] {
            let notice = RecallNotice {
                thread_id: "d:22".into(),
                message_id: "900".into(),
                actor_id: actor.into(),
                client_id: Some(client.into()),
                event_id: "990".into(),
                occurred_at_ms: TIME + 100,
            };
            store
                .receive_batch_with_recalls(
                    "11",
                    &[],
                    None,
                    &[],
                    ReceiveContext::OfflineSync,
                    &[notice],
                )
                .unwrap();
            assert!(store.file_forward_source("11", "d:22", "900").is_ok());
        }
    }

    fn native_file(timestamp: Option<i64>) -> (MessageStore, u64) {
        let mut store = MessageStore::in_memory().unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        let spec = attachments::AttachmentSpec {
            file_name: "Tổng hợp.txt".into(),
            size: 3,
            checksum: HASH.into(),
        };
        let id = store.reserve_attachment("11", "d:22", &spec, TIME).unwrap();
        let url = "https://files.zdn.vn/source.txt";
        let resource = attachments::AttachmentResource {
            file_id: "987".into(),
            file_url: url.into(),
            checksum: HASH.into(),
            parameters: upload::message_parameters(
                &Target::from_thread("d:22").unwrap(),
                &spec.file_name,
                "txt",
                3,
                HASH,
                id,
                "synthetic-device",
                "987",
                url,
            )
            .unwrap(),
            content: content(url),
        };
        store
            .attachment_resource_ready("11", id, &resource)
            .unwrap();
        store.begin_attachment_dispatch("11", id).unwrap();
        store
            .record_attachment_ack("11", id, "900", timestamp)
            .unwrap();
        store.accept_attachment("11", id).unwrap();
        (store, id)
    }

    #[test]
    fn native_accepted_file_fallback_requires_exact_positive_receipt_and_never_overrides_revocation(
    ) {
        let (store, id) = native_file(Some(TIME + 1));
        assert!(store.file_forward_source("11", "d:22", "900").is_ok());
        store
            .conn
            .execute("DELETE FROM file_forward_sources", [])
            .unwrap();
        assert!(store.file_forward_source("11", "d:22", "900").is_ok());
        store
            .conn
            .execute(
                "UPDATE attachment_outbox SET server_ts=server_ts+1 WHERE client_id=?1",
                [id.to_string()],
            )
            .unwrap();
        assert!(store.file_forward_source("11", "d:22", "900").is_err());
        store
            .conn
            .execute(
                "UPDATE attachment_outbox SET server_ts=server_ts-1 WHERE client_id=?1",
                [id.to_string()],
            )
            .unwrap();
        let message = store.page("11", "d:22", None, 10).unwrap().remove(0);
        live::persist_source(&store.conn, &message, Some(&id.to_string()), Some(false)).unwrap();
        assert!(store.file_forward_source("11", "d:22", "900").is_err());
        store
            .conn
            .execute("DELETE FROM file_forward_sources", [])
            .unwrap();
        store
            .conn
            .execute(
                "UPDATE attachment_outbox SET parameters_hash=zeroblob(32) WHERE client_id=?1",
                [id.to_string()],
            )
            .unwrap();
        assert!(store.file_forward_source("11", "d:22", "900").is_err());
        let (store, _) = native_file(None);
        assert!(store.file_forward_source("11", "d:22", "900").is_err());
    }
}

//! A stored-photo forwarding intent is distinct from an ordinary photo send.
use super::*;

pub(super) fn initialize(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS photo_forward_sources(
        account_id TEXT NOT NULL,thread_id TEXT NOT NULL,message_id TEXT NOT NULL,
        client_id TEXT,eligible INTEGER NOT NULL CHECK(eligible IN (0,1)),fingerprint TEXT NOT NULL,
        PRIMARY KEY(account_id,thread_id,message_id),
        FOREIGN KEY(account_id,thread_id,message_id) REFERENCES messages(account_id,thread_id,message_id) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS photo_forward_outbox(
        account_id TEXT NOT NULL,client_id TEXT NOT NULL,thread_id TEXT NOT NULL,
        source_thread_id TEXT NOT NULL,source_message_id TEXT NOT NULL,source_fingerprint TEXT NOT NULL,
        reference TEXT NOT NULL CHECK(length(CAST(reference AS BLOB))<=4096),
        created_at_ms INTEGER NOT NULL,state TEXT NOT NULL CHECK(state IN ('preparing','resource_ready','sending','unknown','acknowledged','accepted','rejected','interrupted')),
        parameters BLOB CHECK(parameters IS NULL OR length(parameters)<=131072),
        parameters_hash BLOB CHECK(parameters_hash IS NULL OR length(parameters_hash)=32),
        resource_size INTEGER CHECK(resource_size IS NULL OR resource_size BETWEEN 1 AND 5242880),
        media_metadata TEXT CHECK(media_metadata IS NULL OR length(CAST(media_metadata AS BLOB))<=131072),
        server_id TEXT,server_ts INTEGER,echo_received INTEGER NOT NULL DEFAULT 0 CHECK(echo_received IN (0,1)),
        PRIMARY KEY(account_id,client_id));
        CREATE UNIQUE INDEX IF NOT EXISTS photo_forward_active ON photo_forward_outbox(account_id) WHERE state IN ('preparing','resource_ready','sending');
        CREATE UNIQUE INDEX IF NOT EXISTS photo_forward_server ON photo_forward_outbox(account_id,thread_id,server_id) WHERE server_id IS NOT NULL;
        CREATE INDEX IF NOT EXISTS photo_forward_unresolved ON photo_forward_outbox(account_id,source_thread_id,source_message_id,thread_id,state) WHERE state IN ('preparing','resource_ready','sending','unknown','acknowledged');")?;
    Ok(())
}

#[cfg(feature = "messaging")]
mod live {
    use super::*;
    use crate::protocol::{
        forward::{ForwardMarker, ForwardReference},
        photo_forward as wire,
    };
    use anyhow::ensure;
    use sha2::{Digest, Sha256};

    #[derive(Clone)]
    pub(crate) struct Source {
        pub fingerprint: String,
        pub url: String,
        pub title: String,
        pub reference: ForwardReference,
    }

    fn fingerprint(
        message: &Message,
        raw: &MediaMessageContent,
        client: Option<&str>,
    ) -> Result<String> {
        let bytes = serde_json::to_vec(&(
            message.account_id.as_str(),
            message.thread_id.as_str(),
            message.id.as_str(),
            message.sender.as_str(),
            message.sent_at_ms,
            client,
            raw.as_json(),
        ))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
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
        if raw.kind() != MediaKind::Photo {
            return Ok(false);
        }
        let hash = fingerprint(message, &raw, client)?;
        let eligible = eligible && client.is_some() && message.photo_forward_candidate();
        let old: Option<(Option<String>, bool, String)> = conn.query_row("SELECT client_id,eligible,fingerprint FROM photo_forward_sources WHERE account_id=?1 AND thread_id=?2 AND message_id=?3", params![message.account_id,message.thread_id,message.id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        if let Some((old_client, old_eligible, old_hash)) = old {
            let keep =
                old_eligible && eligible && old_client.as_deref() == client && old_hash == hash;
            return Ok(conn.execute("UPDATE photo_forward_sources SET eligible=?4 WHERE account_id=?1 AND thread_id=?2 AND message_id=?3 AND eligible<>?4", params![message.account_id,message.thread_id,message.id,keep])? > 0);
        }
        Ok(conn.execute(
            "INSERT INTO photo_forward_sources VALUES(?1,?2,?3,?4,?5,?6)",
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
        let peer = thread
            .strip_prefix("d:")
            .filter(|peer| *peer != account)
            .ok_or(FailureReason::Validation)?;
        crate::protocol::messaging::numeric_id(peer)?;
        ensure!(conn.query_row("SELECT EXISTS(SELECT 1 FROM temp.live_privacy WHERE account_id=?1 AND ready=1) AND NOT EXISTS(SELECT 1 FROM temp.live_hidden WHERE account_id=?1 AND thread_id=?2) AND NOT EXISTS(SELECT 1 FROM e2ee_threads WHERE account_id=?1 AND thread_id=?2)",params![account,thread],|r|r.get::<_,bool>(0))?, "Photo forward scope unavailable");
        Ok(())
    }

    fn source(conn: &Connection, account: &str, thread: &str, id: &str) -> Result<Source> {
        ordinary(conn, account, thread)?;
        crate::protocol::messaging::numeric_id(id)?;
        let (client, eligible, hash): (Option<String>,bool,String) = conn.query_row("SELECT client_id,eligible,fingerprint FROM photo_forward_sources WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",params![account,thread,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        ensure!(eligible, "Photo source proof unavailable");
        let mut message = conn.query_row("SELECT sender,body,sent_at_ms FROM messages WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",params![account,thread,id],|r|Ok(Message{account_id:account.into(),thread_id:thread.into(),id:id.into(),sender:r.get(0)?,text:r.get(1)?,sent_at_ms:r.get(2)?,source_client_id:client.clone(),reply_blocked:true,recalled:false,expires_at_ms:None,mentions:Vec::new(),quote:None,sticker:None,media:None}))?;
        message_reply::hydrate(conn, &mut message)?;
        let raw =
            message_media::load(conn, account, thread, id)?.ok_or(FailureReason::Validation)?;
        message.media = Some(raw.descriptor().clone());
        ensure!(
            message.photo_forward_candidate()
                && fingerprint(&message, &raw, client.as_deref())? == hash,
            "Photo source changed"
        );
        ensure!(!conn.query_row("SELECT EXISTS(SELECT 1 FROM list_silent_messages WHERE account_id=?1 AND thread_id=?2 AND message_id=?3) OR EXISTS(SELECT 1 FROM message_forward WHERE account_id=?1 AND thread_id=?2 AND message_id=?3 AND kind='forwarded')",params![account,thread,id],|r|r.get::<_,bool>(0))?, "Unsupported photo source");
        let value: serde_json::Value = serde_json::from_str(raw.as_json())?;
        let params = value
            .get("params")
            .map(|p| {
                if let Some(p) = p.as_str() {
                    serde_json::from_str(p)
                } else {
                    Ok(p.clone())
                }
            })
            .transpose()?
            .unwrap_or_default();
        ensure!(
            ![
                "is_original",
                "isOriginal",
                "pStickerType",
                "is_group_layout",
                "group_layout_id",
                "fdata",
                "secureKey",
                "e2eeKey"
            ]
            .iter()
            .any(|key| params.get(key).is_some()),
            "Unsupported photo mode"
        );
        ensure!(
            value.get("properties").is_none_or(|v| v.is_null())
                && value.get("reference").is_none_or(|v| v.is_null()),
            "Unsupported photo properties"
        );
        let crate::domain::MediaDescriptor::Photo(photo) = raw.descriptor() else {
            bail!(FailureReason::Validation)
        };
        let wire_title = value
            .get("title")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        // Native ordinary uploads store e.desc in canonical description, while
        // the PC upload UI maps that caption to message.title (N461819–461837).
        // Do not silently forward an already truncated/sanitized projection.
        let title = if wire_title.is_empty() {
            ensure!(
                value
                    .get("description")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    == photo.caption,
                "Photo caption exceeds supported canonical bounds"
            );
            photo.caption.clone()
        } else {
            wire_title.to_owned()
        };
        ensure!(
            title.len() <= 4096 && !title.chars().any(|c| matches!(c, '\u{0}'..='\u{7}')),
            "Photo title exceeds limit"
        );
        let url = photo
            .original_url
            .clone()
            .ok_or(FailureReason::Validation)?;
        crate::app::media::thumbnail_url(&url).map_err(|_| FailureReason::Validation)?;
        Ok(Source {
            fingerprint: hash,
            url,
            title,
            reference: ForwardReference::from_photo_source(&message)?,
        })
    }

    fn destination(store: &MessageStore, account: &str, thread: &str) -> Result<()> {
        store.forward_destination_valid(account, thread)
    }

    /// Only the authenticated incoming photo source admitted by this milestone
    /// can extend recall handling. Missing notice client IDs are insufficient.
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
        let proof:Option<(String,String)>=conn.query_row("SELECT client_id,fingerprint FROM photo_forward_sources WHERE account_id=?1 AND thread_id=?2 AND message_id=?3 AND client_id=?4 AND eligible=1",params![message.account_id,message.thread_id,message.id,client],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let Some((client, hash)) = proof else {
            return Ok(false);
        };
        let Some(raw) =
            message_media::load(conn, &message.account_id, &message.thread_id, &message.id)?
        else {
            return Ok(false);
        };
        let mut candidate = message.clone();
        candidate.media = Some(raw.descriptor().clone());
        Ok(raw.kind() == MediaKind::Photo
            && candidate.photo_forward_candidate()
            && fingerprint(message, &raw, Some(&client))? == hash)
    }

    fn verify_echo(
        expected: &MediaMessageContent,
        incoming: &MediaMessageContent,
        size: u64,
    ) -> Result<()> {
        ensure!(
            (1..=5 * 1024 * 1024).contains(&size)
                && expected.kind() == MediaKind::Photo
                && incoming.kind() == MediaKind::Photo
                && expected.descriptor() == incoming.descriptor(),
            FailureReason::ConflictingEcho
        );
        let expected_raw: serde_json::Value = serde_json::from_str(expected.as_json())?;
        let mut wire: serde_json::Value = serde_json::from_str(incoming.as_json())?;
        ensure!(
            incoming.as_json().len() <= 131072,
            FailureReason::ConflictingMetadata
        );
        if let Some(encoded) = wire.get("params").and_then(serde_json::Value::as_str) {
            ensure!(encoded.len() <= 131072, FailureReason::ConflictingMetadata);
            let decoded: serde_json::Value = serde_json::from_str(encoded)?;
            ensure!(decoded.is_object(), FailureReason::ConflictingMetadata);
            // Match the source _parsePhotoParams string/object alias locally;
            // incoming's immutable full server JSON is never rewritten.
            wire["params"] = decoded;
        }
        let params = wire
            .get_mut("params")
            .and_then(serde_json::Value::as_object_mut)
            .ok_or(FailureReason::ConflictingMetadata)?;
        // Known ordinary-photo enrichment only; the full validated server JSON
        // is retained, and unknown fields are never projected away to pass.
        if let Some(file_size) = params.remove("fileSize") {
            ensure!(
                file_size.as_u64() == Some(size),
                FailureReason::ConflictingEcho
            );
        }
        for key in ["width", "height"] {
            if let Some(encoded) = params.get(key).and_then(serde_json::Value::as_str) {
                let dimension = encoded.parse::<u64>()?;
                ensure!(
                    Some(dimension) == expected_raw["params"][key].as_u64(),
                    FailureReason::ConflictingEcho
                );
                params.insert(key.into(), serde_json::json!(dimension));
            }
        }
        ensure!(wire == expected_raw, FailureReason::ConflictingMetadata);
        Ok(())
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
        let Some(content) = content.filter(|c| c.kind() == MediaKind::Photo) else {
            return Ok(None);
        };
        type Row = (
            String,
            String,
            String,
            Option<String>,
            Vec<u8>,
            String,
            String,
            bool,
            u64,
        );
        let read = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Row> {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        };
        let explicit=hint.map(|hint|conn.query_row("SELECT client_id,thread_id,state,server_id,parameters,reference,media_metadata,echo_received,resource_size FROM photo_forward_outbox WHERE account_id=?1 AND client_id=?2 AND parameters IS NOT NULL",params![message.account_id,hint],read).optional()).transpose()?.flatten();
        let bound=conn.query_row("SELECT client_id,thread_id,state,server_id,parameters,reference,media_metadata,echo_received,resource_size FROM photo_forward_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3",params![message.account_id,message.thread_id,message.id],read).optional()?;
        ensure!(
            !explicit
                .as_ref()
                .zip(bound.as_ref())
                .is_some_and(|(a, b)| a.0 != b.0),
            FailureReason::ConflictingEcho
        );
        let Some((client, thread, state, server, parameters, reference, raw, received, size)) =
            explicit.or(bound)
        else {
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
        let expected: ForwardReference = serde_json::from_str(&reference)?;
        let wire_reference = match marker {
            Some(
                ForwardMarker::PhotoSource {
                    reference: Some(reference),
                    ..
                }
                | ForwardMarker::Parsed(reference),
            ) => Some(reference),
            _ => None,
        };
        ensure!(
            wire_reference.is_some_and(|r| r == &expected)
                || (wire_reference.is_none() && server.as_deref() == Some(message.id.as_str())),
            FailureReason::ConflictingEcho
        );
        let stored = MediaMessageContent::new(MediaKind::Photo, &serde_json::from_str(&raw)?)?;
        wire::validate_stored(
            &serde_json::from_slice(&parameters)?,
            &crate::protocol::messaging::Target::from_thread(&thread)?,
            client.parse()?,
            &expected,
            &stored,
        )?;
        verify_echo(&stored, content, size)?;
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
        conn.execute("UPDATE photo_forward_outbox SET state='accepted',server_id=?3,server_ts=?4,echo_received=1 WHERE account_id=?1 AND client_id=?2",params![message.account_id,client,message.id,message.sent_at_ms])?;
        message.source_client_id = Some(client);
        message.reply_blocked = true;
        Ok(Some(expected))
    }

    impl MessageStore {
        #[cfg(test)]
        pub(crate) fn photo_forward_source(
            &self,
            account: &str,
            thread: &str,
            id: &str,
        ) -> Result<Source> {
            source(&self.conn, account, thread, id)
        }
        pub(crate) fn photo_forward_targets(
            &self,
            account: &str,
            thread: &str,
            id: &str,
            query: &str,
        ) -> Result<Vec<crate::store::forward::ForwardTarget>> {
            source(&self.conn, account, thread, id)?;
            self.cached_forward_targets(account, query)
        }
        pub(crate) fn reserve_photo_forward(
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
            ensure!(!self.conn.query_row("SELECT EXISTS(SELECT 1 FROM photo_forward_outbox WHERE account_id=?1 AND source_thread_id=?2 AND source_message_id=?3 AND thread_id=?4 AND state IN ('preparing','resource_ready','sending','unknown','acknowledged'))",params![account,source_thread,id,thread],|r|r.get::<_,bool>(0))?, "Photo forward unresolved");
            ensure!(self.conn.query_row("SELECT count(*) FROM photo_forward_outbox WHERE account_id=?1 AND state IN ('preparing','resource_ready','sending','unknown','acknowledged')",[account],|r|r.get::<_,i64>(0))? < 100,"Too many unresolved photo forwards");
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
                (1..=9_007_199_254_740_991).contains(&client),
                "Invalid forward identifier"
            );
            tx.execute("INSERT INTO outgoing_counters VALUES(?1,?2) ON CONFLICT(account_id) DO UPDATE SET last_id=excluded.last_id",params![account,client])?;
            tx.execute("INSERT INTO photo_forward_outbox(account_id,client_id,thread_id,source_thread_id,source_message_id,source_fingerprint,reference,created_at_ms,state) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'preparing')",params![account,client.to_string(),thread,source_thread,id,source.fingerprint,serde_json::to_string(&source.reference)?,now])?;
            tx.commit()?;
            Ok((client as u64, source))
        }
        pub(crate) fn photo_forward_valid(&self, account: &str, client: u64) -> Result<()> {
            let (thread,source_thread,id,hash):(String,String,String,String)=self.conn.query_row("SELECT thread_id,source_thread_id,source_message_id,source_fingerprint FROM photo_forward_outbox WHERE account_id=?1 AND client_id=?2",params![account,client.to_string()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
            destination(self, account, &thread)?;
            ensure!(
                source(&self.conn, account, &source_thread, &id)?.fingerprint == hash,
                "Photo source changed"
            );
            Ok(())
        }
        pub(crate) fn photo_forward_resource(
            &mut self,
            account: &str,
            client: u64,
            parameters: &serde_json::Value,
            content: &MediaMessageContent,
            size: u64,
        ) -> Result<()> {
            self.photo_forward_valid(account, client)?;
            ensure!(
                content.kind() == MediaKind::Photo && (1..=5 * 1024 * 1024).contains(&size),
                "Invalid photo resource"
            );
            let (thread,reference):(String,String)=self.conn.query_row("SELECT thread_id,reference FROM photo_forward_outbox WHERE account_id=?1 AND client_id=?2",params![account,client.to_string()],|r|Ok((r.get(0)?,r.get(1)?)))?;
            let expected: ForwardReference = serde_json::from_str(&reference)?;
            wire::validate_stored(
                parameters,
                &crate::protocol::messaging::Target::from_thread(&thread)?,
                client,
                &expected,
                content,
            )?;
            let bytes = serde_json::to_vec(parameters)?;
            ensure!(
                bytes.len() <= 131072 && content.as_json().len() <= 131072,
                "Photo resource exceeds limit"
            );
            ensure!(self.conn.execute("UPDATE photo_forward_outbox SET parameters=?3,media_metadata=?4,parameters_hash=?5,resource_size=?6,state='resource_ready' WHERE account_id=?1 AND client_id=?2 AND state='preparing'",params![account,client.to_string(),bytes,content.as_json(),Sha256::digest(&bytes).as_slice(),size])?==1,"Photo resource transition conflict");
            Ok(())
        }
        pub(crate) fn begin_photo_forward(
            &mut self,
            account: &str,
            client: u64,
        ) -> Result<Vec<u8>> {
            self.photo_forward_valid(account, client)?;
            let (bytes,raw,reference,thread,hash):(Vec<u8>,String,String,String,Vec<u8>)=self.conn.query_row("SELECT parameters,media_metadata,reference,thread_id,parameters_hash FROM photo_forward_outbox WHERE account_id=?1 AND client_id=?2 AND state='resource_ready'",params![account,client.to_string()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
            ensure!(
                hash == Sha256::digest(&bytes).as_slice(),
                "Photo parameters changed"
            );
            wire::validate_stored(
                &serde_json::from_slice(&bytes)?,
                &crate::protocol::messaging::Target::from_thread(&thread)?,
                client,
                &serde_json::from_str(&reference)?,
                &MediaMessageContent::new(MediaKind::Photo, &serde_json::from_str(&raw)?)?,
            )?;
            ensure!(self.conn.execute("UPDATE photo_forward_outbox SET state='sending' WHERE account_id=?1 AND client_id=?2 AND state='resource_ready'",params![account,client.to_string()])?==1,"Photo dispatch conflict");
            Ok(bytes)
        }
        pub(crate) fn fail_photo_forward(
            &mut self,
            account: &str,
            client: u64,
            unknown: bool,
        ) -> Result<()> {
            self.conn.execute("UPDATE photo_forward_outbox SET state=CASE WHEN state='sending' THEN ?3 ELSE 'interrupted' END WHERE account_id=?1 AND client_id=?2 AND state IN ('preparing','resource_ready','sending')",params![account,client.to_string(),if unknown{"unknown"}else{"rejected"}])?;
            Ok(())
        }
        pub(crate) fn confirmed_photo_forward(
            &mut self,
            account: &str,
            client: u64,
        ) -> Result<Option<String>> {
            let confirmed:bool=self.conn.query_row("SELECT state IN ('acknowledged','accepted') FROM photo_forward_outbox WHERE account_id=?1 AND client_id=?2",params![account,client.to_string()],|r|r.get(0))?;
            if confirmed {
                Ok(Some(self.accept_photo_forward(account, client)?.0.id))
            } else {
                Ok(None)
            }
        }
        pub(crate) fn recover_photo_forwards(&mut self, account: &str) -> Result<()> {
            self.conn.execute("UPDATE photo_forward_outbox SET state=CASE WHEN state='sending' THEN 'unknown' ELSE 'interrupted' END WHERE account_id=?1 AND state IN ('preparing','resource_ready','sending')",[account])?;
            let ids = {
                let mut s=self.conn.prepare("SELECT client_id FROM photo_forward_outbox WHERE account_id=?1 AND state='acknowledged' LIMIT 100")?;
                let rows = s
                    .query_map([account], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                rows
            };
            for id in ids {
                self.accept_photo_forward(account, id.parse()?)?;
            }
            Ok(())
        }
        pub(crate) fn record_photo_forward_ack(
            &mut self,
            account: &str,
            client: u64,
            ack: &crate::protocol::messaging::SendAck,
        ) -> Result<()> {
            crate::protocol::messaging::numeric_id(&ack.server_id)?;
            let thread: String = self.conn.query_row(
                "SELECT thread_id FROM photo_forward_outbox WHERE account_id=?1 AND client_id=?2",
                params![account, client.to_string()],
                |r| r.get(0),
            )?;
            ensure!(!self.conn.query_row("SELECT EXISTS(SELECT 1 FROM outgoing WHERE account_id=?1 AND thread_id=?2 AND server_id=?3) OR EXISTS(SELECT 1 FROM attachment_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3) OR EXISTS(SELECT 1 FROM photo_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3) OR EXISTS(SELECT 1 FROM forward_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3) OR EXISTS(SELECT 1 FROM voice_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3) OR EXISTS(SELECT 1 FROM file_forward_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3)",params![account,thread,ack.server_id],|r|r.get::<_,bool>(0))?,FailureReason::ConflictingEcho);
            ensure!(self.conn.execute("UPDATE photo_forward_outbox SET state=CASE WHEN state='accepted' THEN state ELSE 'acknowledged' END,server_id=?3,server_ts=COALESCE(server_ts,?4) WHERE account_id=?1 AND client_id=?2 AND state IN ('sending','unknown','acknowledged','accepted') AND (server_id IS NULL OR server_id=?3)",params![account,client.to_string(),ack.server_id,ack.timestamp_ms])?==1,"Photo acknowledgement conflict");
            Ok(())
        }
        pub(crate) fn accept_photo_forward(
            &mut self,
            account: &str,
            client: u64,
        ) -> Result<(Message, Conversation)> {
            let tx = self.conn.transaction()?;
            let (thread,server,ts,raw,reference,size):(String,String,i64,String,String,u64)=tx.query_row("SELECT thread_id,server_id,COALESCE(server_ts,created_at_ms),media_metadata,reference,resource_size FROM photo_forward_outbox WHERE account_id=?1 AND client_id=?2 AND state IN ('acknowledged','accepted')",params![account,client.to_string()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
            let canonical =
                MediaMessageContent::new(MediaKind::Photo, &serde_json::from_str(&raw)?)?;
            let content = if let Some(wire) = message_media::load(&tx, account, &thread, &server)? {
                verify_echo(&canonical, &wire, size)?;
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
                text: MediaKind::Photo.legacy_placeholder().into(),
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
                &ForwardMarker::Parsed(serde_json::from_str(&reference)?),
            )?;
            message_reply::hydrate(&tx, &mut message)?;
            ensure!(tx.execute("UPDATE photo_forward_outbox SET state='accepted' WHERE account_id=?1 AND client_id=?2 AND state IN ('acknowledged','accepted')",params![account,client.to_string()])?==1,"Photo accept conflict");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_32_upgrade_preserves_history_and_group_guards_without_photo_proof() {
        let store = MessageStore::in_memory().unwrap();
        store.conn.execute_batch("INSERT INTO conversations VALUES('11','d:22','Synthetic',1000);
            INSERT INTO messages VALUES('11','d:22','900','22','Synthetic history',1000);
            INSERT INTO group_creation_guards VALUES('11',zeroblob(32),zeroblob(32));
            DROP TABLE photo_forward_outbox; DROP TABLE photo_forward_sources; PRAGMA user_version=32;").unwrap();
        let store = MessageStore::initialize(store.conn).unwrap();
        assert_eq!(
            store
                .conn
                .query_row(
                    "SELECT body FROM messages WHERE message_id='900'",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
            "Synthetic history"
        );
        assert_eq!(
            store
                .conn
                .query_row("SELECT count(*) FROM group_creation_guards", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        for table in ["photo_forward_sources", "photo_forward_outbox"] {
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

    #[cfg(feature = "messaging")]
    #[test]
    fn source_proof_requires_positive_wire_evidence_and_keeps_blocked_replays_blocked() {
        let mut store = MessageStore::in_memory().unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        let content=MediaMessageContent::new(MediaKind::Photo,&serde_json::json!({"title":"","href":"https://synthetic.zdn.vn/source.jpg","thumb":"https://synthetic.zdn.vn/thumb.jpg","params":{"width":60,"height":40}})).unwrap();
        let message = Message {
            account_id: "11".into(),
            thread_id: "d:22".into(),
            id: "900".into(),
            sender: "22".into(),
            text: MediaKind::Photo.legacy_placeholder().into(),
            source_client_id: Some("800".into()),
            reply_blocked: true,
            recalled: false,
            expires_at_ms: None,
            mentions: vec![],
            quote: None,
            sticker: None,
            media: Some(content.descriptor().clone()),
            sent_at_ms: 1000,
        };
        store
            .receive_batch_with_media("11", &[(message.clone(), None, None, Some(content))], None)
            .unwrap();
        assert!(store.photo_forward_source("11", "d:22", "900").is_err());
        persist_source(&store.conn, &message, Some("800"), None).unwrap();
        assert!(store.photo_forward_source("11", "d:22", "900").is_err());
        persist_source(&store.conn, &message, Some("800"), Some(true)).unwrap();
        assert!(store.photo_forward_source("11", "d:22", "900").is_ok());
        // A preview without TTL cannot revoke a previously authenticated proof.
        persist_source(&store.conn, &message, None, None).unwrap();
        assert!(store.photo_forward_source("11", "d:22", "900").is_ok());
        assert!(message.reply_reference().is_none());
        persist_source(&store.conn, &message, None, Some(false)).unwrap();
        persist_source(&store.conn, &message, Some("800"), Some(true)).unwrap();
        assert!(store.photo_forward_source("11", "d:22", "900").is_err());
    }

    #[cfg(feature = "messaging")]
    #[test]
    fn native_canonical_photo_caption_survives_forward_without_rewriting_source() {
        use crate::{
            domain::PhotoResolution,
            protocol::{
                messaging::Target,
                photo::{content_for_resolution, PhotoUrls},
                photo_forward as wire,
            },
        };
        let caption = "Chú thích tiếng Việt\nGiữ nguyên nội dung";
        for explicit_title in [None, Some("Tiêu đề gốc được ưu tiên")] {
            let mut store = MessageStore::in_memory().unwrap();
            store.replace_live_privacy("11", &[], None).unwrap();
            let urls=PhotoUrls::from_value(&serde_json::json!({"org":"https://synthetic.zdn.vn/source.jpg","thumb":"https://synthetic.zdn.vn/thumb.jpg","hd":"https://synthetic.zdn.vn/source.jpg"})).unwrap();
            let ordinary =
                content_for_resolution(caption, 60, 40, &urls, PhotoResolution::Hd).unwrap();
            let mut raw: serde_json::Value = serde_json::from_str(ordinary.as_json()).unwrap();
            assert_eq!(raw["title"], "");
            assert_eq!(raw["description"], caption);
            if let Some(title) = explicit_title {
                raw["title"] = serde_json::json!(title);
            }
            let content = MediaMessageContent::new(MediaKind::Photo, &raw).unwrap();
            let message = Message {
                account_id: "11".into(),
                thread_id: "d:22".into(),
                id: "900".into(),
                sender: "11".into(),
                text: MediaKind::Photo.legacy_placeholder().into(),
                source_client_id: Some("800".into()),
                reply_blocked: true,
                recalled: false,
                expires_at_ms: None,
                mentions: vec![],
                quote: None,
                sticker: None,
                media: Some(content.descriptor().clone()),
                sent_at_ms: 1000,
            };
            store
                .receive_batch_with_media(
                    "11",
                    &[(message.clone(), None, None, Some(content.clone()))],
                    None,
                )
                .unwrap();
            persist_source(&store.conn, &message, Some("800"), Some(true)).unwrap();
            let source = store.photo_forward_source("11", "d:22", "900").unwrap();
            let expected = explicit_title.unwrap_or(caption);
            assert_eq!(source.title, expected);
            let target = Target::from_thread("d:33").unwrap();
            let parameters = wire::parameters(
                &target,
                7001,
                "synthetic-device",
                &source.title,
                60,
                40,
                &urls,
                &source.reference,
                None,
            )
            .unwrap();
            let info: serde_json::Value =
                serde_json::from_str(parameters["msgInfo"].as_str().unwrap()).unwrap();
            assert_eq!(info["title"], expected);
            let forwarded = wire::content(&source.title, 60, 40, &urls).unwrap();
            wire::validate_stored(&parameters, &target, 7001, &source.reference, &forwarded)
                .unwrap();
            let crate::domain::MediaDescriptor::Photo(photo) = forwarded.descriptor() else {
                panic!("photo")
            };
            assert_eq!(photo.caption, expected);
            assert_eq!(
                store
                    .message_media("11", "d:22", "900")
                    .unwrap()
                    .unwrap()
                    .as_json(),
                content.as_json()
            );
            assert!(message.reply_reference().is_none());
        }
    }

    #[cfg(feature = "messaging")]
    fn pending_echo(
        store: &mut MessageStore,
    ) -> (
        u64,
        crate::protocol::forward::ForwardReference,
        MediaMessageContent,
    ) {
        seed_photo_source(store);
        store.conn.execute("INSERT INTO directory_entries(account_id,thread_id,remote_id,is_group,display_name,search_name,is_friend,is_blocked,observed_at_ms) VALUES('11','d:33','33',0,'Synthetic','synthetic',1,0,1000)",[]).unwrap();
        dispatch_photo_forward_to(store, "d:33")
    }

    #[cfg(feature = "messaging")]
    fn seed_photo_source(store: &mut MessageStore) {
        store.replace_live_privacy("11", &[], None).unwrap();
        let raw=MediaMessageContent::new(MediaKind::Photo,&serde_json::json!({"title":"Caption","description":"Caption","href":"https://synthetic.zdn.vn/source.jpg","thumb":"https://synthetic.zdn.vn/thumb.jpg","params":{"width":60,"height":40}})).unwrap();
        let message = Message {
            account_id: "11".into(),
            thread_id: "d:22".into(),
            id: "900".into(),
            sender: "22".into(),
            text: MediaKind::Photo.legacy_placeholder().into(),
            source_client_id: Some("800".into()),
            reply_blocked: true,
            recalled: false,
            expires_at_ms: None,
            mentions: vec![],
            quote: None,
            sticker: None,
            media: Some(raw.descriptor().clone()),
            sent_at_ms: 1000,
        };
        store
            .receive_batch_with_media("11", &[(message.clone(), None, None, Some(raw))], None)
            .unwrap();
        persist_source(&store.conn, &message, Some("800"), Some(true)).unwrap();
    }

    #[cfg(feature = "messaging")]
    fn dispatch_photo_forward_to(
        store: &mut MessageStore,
        thread: &str,
    ) -> (
        u64,
        crate::protocol::forward::ForwardReference,
        MediaMessageContent,
    ) {
        use crate::protocol::{messaging::Target, photo::PhotoUrls, photo_forward as wire};
        let (client, source) = store
            .reserve_photo_forward("11", "d:22", "900", thread, 2000)
            .unwrap();
        let urls=PhotoUrls::from_value(&serde_json::json!({"org":"https://synthetic.zdn.vn/uploaded.jpg","thumb":"https://synthetic.zdn.vn/uploaded-thumb.jpg","hd":"https://synthetic.zdn.vn/uploaded.jpg"})).unwrap();
        let parameters = wire::parameters(
            &Target::from_thread(thread).unwrap(),
            client,
            "synthetic-device",
            &source.title,
            60,
            40,
            &urls,
            &source.reference,
            thread.starts_with("g:").then_some(0),
        )
        .unwrap();
        let canonical = wire::content(&source.title, 60, 40, &urls).unwrap();
        store
            .photo_forward_resource("11", client, &parameters, &canonical, 1024)
            .unwrap();
        store.begin_photo_forward("11", client).unwrap();
        (client, source.reference, canonical)
    }

    #[cfg(feature = "messaging")]
    #[test]
    fn photo_destinations_include_ordinary_groups_and_recheck_scoped_cached_guards() {
        let mut store = MessageStore::in_memory().unwrap();
        seed_photo_source(&mut store);
        store.conn.execute_batch(
            "INSERT INTO directory_entries(account_id,thread_id,remote_id,is_group,display_name,search_name,is_friend,is_blocked,member_count,observed_at_ms)
             VALUES('11','d:33','33',0,'Bảo Bạn','bao ban',1,0,NULL,1),
                   ('11','g:33','33',1,'Bảo Nhóm','bao nhom',NULL,NULL,99,1),
                   ('11','g:44','44',1,'Bảo Ẩn','bao an',NULL,NULL,NULL,1),
                   ('11','g:45','45',1,'Bảo Kín','bao kin',NULL,NULL,3,1),
                   ('11','g:46','46',1,'Bảo Cũ','bao cu',NULL,NULL,3,1),
                   ('11','g:47','47',1,'Bảo Chờ','bao cho',NULL,NULL,3,1),
                   ('11','g:48','48',1,'Bảo Lớn','bao lon',NULL,NULL,100,1),
                   ('11','g:50','50',1,'Bảo Rỗng','bao rong',NULL,NULL,0,1),
                   ('77','g:49','49',1,'Bảo Khác','bao khac',NULL,NULL,3,1);
             INSERT INTO e2ee_threads VALUES('11','g:45');
             INSERT INTO group_left VALUES('11','g:46',1);
             INSERT INTO group_left VALUES('77','g:33',1);",
        ).unwrap();
        store
            .replace_live_privacy("11", &["g:44".into()], Some("g:44"))
            .unwrap();
        store.prepare_group_leave("11", "g:47", 1).unwrap();
        let targets = store
            .photo_forward_targets("11", "d:22", "900", "Bảo")
            .unwrap();
        assert_eq!(
            targets
                .iter()
                .map(|target| target.thread_id.as_str())
                .collect::<Vec<_>>(),
            ["d:33", "g:33"]
        );
        for thread in [
            "g:44", "g:45", "g:46", "g:47", "g:48", "g:49", "g:50", "g:51", "d:11",
        ] {
            assert!(
                store
                    .reserve_photo_forward("11", "d:22", "900", thread, 2000)
                    .is_err(),
                "{thread}"
            );
        }
        assert!(store
            .photo_forward_targets("77", "d:22", "900", "")
            .is_err());
        assert!(store
            .photo_forward_targets("11", "g:22", "900", "")
            .is_err());
        assert!(store
            .photo_forward_targets("11", "d:22", "900", "\n")
            .is_err());
        let (client, _) = store
            .reserve_photo_forward("11", "d:22", "900", "g:33", 2000)
            .unwrap();
        store.photo_forward_valid("11", client).unwrap();
        assert!(store.photo_forward_valid("77", client).is_err());
        store.prepare_group_leave("11", "g:33", 2001).unwrap();
        assert!(store.photo_forward_valid("11", client).is_err());
        store.fail_photo_forward("11", client, false).unwrap();
        // The same remote ID in a direct thread remains independent of group leave.
        store
            .reserve_photo_forward("11", "d:22", "900", "d:33", 2002)
            .unwrap();
    }

    #[cfg(feature = "messaging")]
    #[test]
    fn unknown_group_photo_forward_survives_restart_and_keeps_thread_pair_identity() {
        let path = std::env::temp_dir().join(format!(
            "photo-forward-group-{}.sqlite",
            crate::domain::local_message_id().unwrap()
        ));
        let mut store = MessageStore::open(&path).unwrap();
        seed_photo_source(&mut store);
        store.conn.execute_batch(
            "INSERT INTO directory_entries(account_id,thread_id,remote_id,is_group,display_name,search_name,is_friend,is_blocked,member_count,observed_at_ms)
             VALUES('11','g:33','33',1,'Synthetic group','synthetic group',NULL,NULL,3,1),
                   ('11','g:34','34',1,'Other group','other group',NULL,NULL,3,1),
                   ('11','d:33','33',0,'Synthetic friend','synthetic friend',1,0,NULL,1);"
        ).unwrap();
        let (client, reference, content) = dispatch_photo_forward_to(&mut store, "g:33");
        // An own-photo push for a direct thread with the same remote ID cannot
        // acknowledge a group delivery, even with the exact resource/reference.
        assert!(receive_echo(&mut store, client, &reference, content).is_err());
        drop(store);
        let mut store = MessageStore::open(&path).unwrap();
        store.replace_live_privacy("11", &[], None).unwrap();
        store.recover_photo_forwards("11").unwrap();
        let state: String = store
            .conn
            .query_row(
                "SELECT state FROM photo_forward_outbox WHERE account_id='11' AND client_id=?1",
                [client.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "unknown");
        assert!(store
            .reserve_photo_forward("11", "d:22", "900", "g:33", 3000)
            .is_err());
        let (direct, _) = store
            .reserve_photo_forward("11", "d:22", "900", "d:33", 3000)
            .unwrap();
        assert_ne!(direct, client);
        store.fail_photo_forward("11", direct, false).unwrap();
        let (other, _) = store
            .reserve_photo_forward("11", "d:22", "900", "g:34", 3001)
            .unwrap();
        store.fail_photo_forward("11", other, false).unwrap();
        let ack = crate::protocol::messaging::SendAck {
            server_id: "901".into(),
            timestamp_ms: Some(2005),
        };
        assert!(store.record_photo_forward_ack("77", client, &ack).is_err());
        store.record_photo_forward_ack("11", client, &ack).unwrap();
        let (sent, conversation) = store.accept_photo_forward("11", client).unwrap();
        assert_eq!(sent.thread_id, "g:33");
        assert_eq!(conversation.title, "Synthetic group");
        assert!(store.message_media("11", "d:33", "901").unwrap().is_none());
        assert!(store.message_media("11", "g:33", "901").unwrap().is_some());
        drop(store);
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(feature = "messaging")]
    #[test]
    fn prepared_group_photo_is_revoked_by_hidden_encryption_size_or_unknown_privacy() {
        for invalidate in [
            "INSERT INTO temp.live_hidden(account_id,thread_id) VALUES('11','g:33')",
            "INSERT INTO e2ee_threads VALUES('11','g:33')",
            "UPDATE directory_entries SET member_count=100 WHERE account_id='11' AND thread_id='g:33'",
            "UPDATE directory_entries SET member_count=0 WHERE account_id='11' AND thread_id='g:33'",
            "UPDATE temp.live_privacy SET ready=0 WHERE account_id='11'",
        ] {
            let mut store = MessageStore::in_memory().unwrap();
            seed_photo_source(&mut store);
            store.conn.execute("INSERT INTO directory_entries(account_id,thread_id,remote_id,is_group,display_name,search_name,member_count,observed_at_ms) VALUES('11','g:33','33',1,'Synthetic','synthetic',3,1)", []).unwrap();
            let (client, _) = store.reserve_photo_forward("11", "d:22", "900", "g:33", 2000).unwrap();
            store.photo_forward_valid("11", client).unwrap();
            store.conn.execute(invalidate, []).unwrap();
            assert!(store.photo_forward_valid("11", client).is_err(), "{invalidate}");
        }
    }

    #[cfg(feature = "messaging")]
    fn receive_echo(
        store: &mut MessageStore,
        client: u64,
        reference: &crate::protocol::forward::ForwardReference,
        content: MediaMessageContent,
    ) -> Result<ReceivedWithUnread> {
        let message = Message {
            account_id: "11".into(),
            thread_id: "d:33".into(),
            id: "901".into(),
            sender: "11".into(),
            text: MediaKind::Photo.legacy_placeholder().into(),
            source_client_id: Some(client.to_string()),
            reply_blocked: true,
            recalled: false,
            expires_at_ms: None,
            mentions: vec![],
            quote: None,
            sticker: None,
            media: Some(content.descriptor().clone()),
            sent_at_ms: 2010,
        };
        store.receive_batch_with_forwards(
            "11",
            &[(
                (message, Some(client.to_string()), None, Some(content), None),
                Some(crate::protocol::forward::ForwardMarker::PhotoSource {
                    client_id: None,
                    eligible: Some(false),
                    forwarded: true,
                    reference: Some(reference.clone()),
                }),
            )],
            None,
            &[],
            crate::domain::read_state::ReceiveContext::OfflineSync,
        )
    }

    #[cfg(feature = "messaging")]
    #[test]
    fn enriched_photo_echo_survives_http_before_or_after_push_replay_and_restart() {
        for (http_first, params_string, dimension_strings) in [
            (false, false, false),
            (false, false, true),
            (false, true, false),
            (false, true, true),
            (true, false, false),
            (true, false, true),
            (true, true, false),
            (true, true, true),
        ] {
            let path = std::env::temp_dir().join(format!(
                "photo-forward-enrichment-{}.sqlite",
                crate::domain::local_message_id().unwrap()
            ));
            let mut store = MessageStore::open(&path).unwrap();
            let (client, reference, canonical) = pending_echo(&mut store);
            let ack = crate::protocol::messaging::SendAck {
                server_id: "901".into(),
                timestamp_ms: Some(2005),
            };
            if http_first {
                store.record_photo_forward_ack("11", client, &ack).unwrap();
                store.accept_photo_forward("11", client).unwrap();
            }
            let mut raw: serde_json::Value = serde_json::from_str(canonical.as_json()).unwrap();
            raw["params"]["fileSize"] = serde_json::json!(1024);
            if dimension_strings {
                raw["params"]["width"] = serde_json::json!("60");
                raw["params"]["height"] = serde_json::json!("40");
            }
            if params_string {
                raw["params"] = serde_json::Value::String(raw["params"].to_string());
            }
            let enriched = MediaMessageContent::new(MediaKind::Photo, &raw).unwrap();
            receive_echo(&mut store, client, &reference, enriched.clone()).unwrap();
            store.record_photo_forward_ack("11", client, &ack).unwrap();
            store.accept_photo_forward("11", client).unwrap();
            receive_echo(&mut store, client, &reference, enriched.clone()).unwrap();
            assert_eq!(
                store
                    .message_media("11", "d:33", "901")
                    .unwrap()
                    .unwrap()
                    .as_json(),
                enriched.as_json()
            );
            drop(store);
            let mut store = MessageStore::open(&path).unwrap();
            store.replace_live_privacy("11", &[], None).unwrap();
            store.recover_photo_forwards("11").unwrap();
            store.accept_photo_forward("11", client).unwrap();
            assert_eq!(
                store
                    .message_media("11", "d:33", "901")
                    .unwrap()
                    .unwrap()
                    .as_json(),
                enriched.as_json()
            );
            assert_eq!(
                store
                    .conn
                    .query_row(
                        "SELECT count(*) FROM messages WHERE thread_id='d:33'",
                        [],
                        |r| r.get::<_, i64>(0)
                    )
                    .unwrap(),
                1
            );
            let immutable: String = store
                .conn
                .query_row("SELECT media_metadata FROM photo_forward_outbox", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(immutable, canonical.as_json());
            drop(store);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[cfg(feature = "messaging")]
    #[test]
    fn wrong_size_unknown_extra_and_url_changes_never_ack_or_insert_photo_echo() {
        let mut store = MessageStore::in_memory().unwrap();
        let (client, reference, canonical) = pending_echo(&mut store);
        let original: serde_json::Value = serde_json::from_str(canonical.as_json()).unwrap();
        let mut wrong_size = original.clone();
        wrong_size["params"]["fileSize"] = serde_json::json!(1025);
        let mut extra = original.clone();
        extra["params"]["unknownExtra"] = serde_json::json!(1);
        let mut url = original.clone();
        url["href"] = serde_json::json!("https://synthetic.zdn.vn/wrong.jpg");
        let mut string_extra = extra.clone();
        string_extra["params"] = serde_json::Value::String(string_extra["params"].to_string());
        let mut wrong_dimension = original.clone();
        wrong_dimension["params"]["width"] = serde_json::json!("61");
        let mut string_size = original.clone();
        string_size["params"]["fileSize"] = serde_json::json!("1024");
        let mut bad_string = original;
        bad_string["params"] = serde_json::json!("[]");
        for raw in [
            wrong_size,
            extra,
            url,
            string_extra,
            bad_string,
            wrong_dimension,
            string_size,
        ] {
            let bad = MediaMessageContent::new(MediaKind::Photo, &raw).unwrap();
            assert!(receive_echo(&mut store, client, &reference, bad).is_err());
            assert_eq!(
                store
                    .conn
                    .query_row("SELECT state FROM photo_forward_outbox", [], |r| r
                        .get::<_, String>(0))
                    .unwrap(),
                "sending"
            );
            assert_eq!(
                store
                    .conn
                    .query_row(
                        "SELECT count(*) FROM messages WHERE thread_id='d:33'",
                        [],
                        |r| r.get::<_, i64>(0)
                    )
                    .unwrap(),
                0
            );
        }
        receive_echo(&mut store, client, &reference, canonical).unwrap();
        assert_eq!(
            store
                .conn
                .query_row("SELECT state FROM photo_forward_outbox", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "accepted"
        );
    }
}

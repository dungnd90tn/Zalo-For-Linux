//! SQLite storage owned by one background thread. All pages have a fixed upper bound.
use crate::domain::read_state::{ReceiptBinding, ReceiveContext};
use crate::domain::{
    canonical_plain_text, validate_id, Conversation, Cursor, InfoMessageContent, MediaKind,
    MediaMessageContent, Message, MessageQuote, QuoteContent, MAX_INFO_BATCH_BYTES, MAX_PAGE_SIZE,
    MAX_PREVIEW_CHARS,
};
use anyhow::{bail, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
pub mod attachments;
pub(crate) mod delete_for_me;
pub mod directory;
pub mod e2ee;
mod expiration;
#[cfg(feature = "messaging")]
pub use expiration::ExpiredMessage;
pub mod forward;
#[cfg(feature = "messaging")]
pub(crate) use group_actions::GroupActionFailure;
#[cfg(feature = "messaging")]
pub use group_actions::{GroupActionOutcome, GroupInviteTarget};
mod group_actions;
mod group_creation;
#[cfg(feature = "messaging")]
mod group_history;
mod group_pins;
#[cfg(feature = "messaging")]
pub(crate) use group_pins::PinSource;
pub(crate) mod file_forward;
mod mention;
pub mod message_content;
mod message_info;
mod message_media;
mod message_reply;
mod overview;
pub(crate) mod photo_forward;
pub mod photos;
#[cfg(feature = "messaging")]
pub(crate) use poll_votes::PollChangeSettlement;
mod poll_closure;
mod poll_creation;
mod poll_options;
mod poll_votes;
mod privacy;
mod reactions;
mod read_state;
pub(crate) mod recall;
mod search;
mod sticker_send;
mod voices;
#[cfg(feature = "messaging")]
pub(crate) use sticker_send::Reservation as StickerReservation;

pub const MAX_REFRESH_MESSAGES: usize = 50;
// Schema 36 also versions durable JSON: older FILE-forward validators cannot
// repair acknowledged group intents without direct-only recipient/device fields.
pub const SCHEMA_VERSION: i64 = 36;

/// One received message with optional outbox hint and complete rich sidecars.
/// The immutable metadata commits with its message and receive cursor.
pub type ReceivedMedia = (
    Message,
    Option<String>,
    Option<InfoMessageContent>,
    Option<MediaMessageContent>,
);
pub type ReceivedReply = (
    Message,
    Option<String>,
    Option<InfoMessageContent>,
    Option<MediaMessageContent>,
    Option<QuoteContent>,
);

/// Received rows and the (thread ID, message ID) keys newly counted unread.
pub type ReceivedWithUnread = (Vec<(Message, Conversation)>, Vec<(String, String)>);

#[cfg(feature = "messaging")]
use crate::protocol::forward::ForwardMarker;
#[cfg(not(feature = "messaging"))]
enum ForwardMarker {}

/// Worker-provided source marker scoped to a message within its HTTP preview batch.
pub struct ForwardBinding {
    #[cfg(feature = "messaging")]
    pub(crate) thread_id: String,
    #[cfg(feature = "messaging")]
    pub(crate) message_id: String,
    #[cfg(feature = "messaging")]
    pub(crate) marker: ForwardMarker,
}

#[cfg(feature = "messaging")]
use crate::protocol::delete_for_me::DeleteForMeNotice;
#[cfg(feature = "messaging")]
use crate::protocol::reactions::ReactionNotice;
#[cfg(feature = "messaging")]
use crate::protocol::recall::RecallNotice;
#[cfg(not(feature = "messaging"))]
enum RecallNotice {}

#[derive(Default)]
struct ReceiveExtras<'a> {
    attention: Option<(&'a [ReceiptBinding], ReceiveContext)>,
    #[cfg(feature = "messaging")]
    notices: &'a [RecallNotice],
    #[cfg(feature = "messaging")]
    reactions: Option<(
        &'a [ReactionNotice],
        &'a mut std::collections::BTreeSet<String>,
    )>,
    #[cfg(feature = "messaging")]
    deletes: Option<(
        &'a [DeleteForMeNotice],
        &'a mut Vec<delete_for_me::DeleteForMeChange>,
    )>,
}

#[cfg(feature = "messaging")]
pub(crate) struct ReceiveNotices<'a> {
    pub recalls: &'a [RecallNotice],
    pub reactions: &'a [ReactionNotice],
    pub deletes: &'a [DeleteForMeNotice],
}

type ReceivedWithRecalls = (
    Vec<(Message, Conversation)>,
    Vec<(String, String)>,
    Vec<recall::RecallChange>,
);

fn advance_receive_cursor(conn: &Connection, account: &str, queue: &str, id: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO receive_cursors(account_id,queue,last_id) VALUES(?1,?2,?3)
         ON CONFLICT(account_id,queue) DO UPDATE SET last_id=CASE
           WHEN length(excluded.last_id)>length(last_id)
             OR (length(excluded.last_id)=length(last_id) AND excluded.last_id>last_id)
           THEN excluded.last_id ELSE last_id END",
        params![account, queue, id],
    )?;
    Ok(())
}

/// Closed, payload-free storage diagnostics. Never log an arbitrary error chain:
/// database driver messages can include SQL or data from a failing trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureReason {
    ConflictingMessage,
    ConflictingEcho,
    OutgoingMismatch,
    ConflictingMetadata,
    Validation,
    Sqlite,
    Other,
}
impl std::fmt::Display for FailureReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::ConflictingMessage => "Conflicting stored message",
            Self::ConflictingEcho => "Conflicting outgoing acknowledgement or echo",
            Self::OutgoingMismatch => "Echo does not match its outgoing message",
            Self::ConflictingMetadata => "Conflicting stored message metadata",
            Self::Validation => "Invalid storage input",
            Self::Sqlite => "Database operation failed",
            Self::Other => "Storage operation failed",
        })
    }
}
impl std::error::Error for FailureReason {}

/// Structural mismatch only: no text, identifiers, URLs, or keys are retained.
#[derive(Debug, Clone, Copy)]
pub struct OutgoingMismatchFields {
    thread: bool,
    body: bool,
    content_type: bool,
}
impl OutgoingMismatchFields {
    /// Bit 0: thread; bit 1: body; bit 2: rich content instead of plain text.
    pub fn mask(self) -> u8 {
        u8::from(self.thread) | (u8::from(self.body) << 1) | (u8::from(self.content_type) << 2)
    }
}
impl std::fmt::Display for OutgoingMismatchFields {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Outgoing echo fields do not match")
    }
}
impl std::error::Error for OutgoingMismatchFields {}

pub fn classify_failure(error: &anyhow::Error) -> FailureReason {
    // anyhow typed contexts participate in downcasting, but are not necessarily
    // exposed as that concrete type by std::error::Error::source/chain.
    if let Some(reason) = error.downcast_ref::<FailureReason>() {
        return *reason;
    }
    if let Some(reason) = error
        .chain()
        .find_map(|source| source.downcast_ref::<FailureReason>())
    {
        return *reason;
    }
    if error.chain().any(|source| source.is::<rusqlite::Error>()) {
        FailureReason::Sqlite
    } else {
        FailureReason::Other
    }
}

const CURSOR_PAGE_SQL: &str =
    "SELECT m.account_id,m.thread_id,m.message_id,m.sender,m.body,m.sent_at_ms,
    CASE WHEN length(CAST(content.metadata AS BLOB))<=256 THEN content.metadata ELSE NULL END FROM messages m
    LEFT JOIN message_content content ON content.account_id=m.account_id AND content.thread_id=m.thread_id AND content.message_id=m.message_id
    WHERE m.account_id=?1 AND m.thread_id=?2 AND (m.sent_at_ms,m.message_id)<(?3,?4)
    AND NOT EXISTS(SELECT 1 FROM message_expirations e WHERE e.account_id=m.account_id AND e.thread_id=m.thread_id
                    AND e.message_id=m.message_id AND (e.purged=1 OR e.deadline_ms<=CAST(unixepoch('subsec')*1000 AS INTEGER)))
    ORDER BY m.sent_at_ms DESC,m.message_id DESC LIMIT ?5";
const CONVERSATIONS_SQL: &str = "SELECT c.thread_id,c.title,c.last_message_at_ms,
    CASE WHEN EXISTS(SELECT 1 FROM message_expirations e WHERE e.account_id=m.account_id AND e.thread_id=m.thread_id AND e.message_id=m.message_id) THEN '[Tin nhắn tự xóa]' WHEN media.message_id IS NOT NULL THEN CASE WHEN length(CAST(media.preview AS BLOB))<=1024 THEN media.preview END WHEN content.kind='sticker' THEN '[Nhãn dán]' ELSE COALESCE(substr(m.body,1,?3),CASE WHEN EXISTS(SELECT 1 FROM e2ee_threads t WHERE t.account_id=c.account_id AND t.thread_id=c.thread_id) THEN '[Cuộc trò chuyện mã hóa đầu cuối]' ELSE '' END) END,COALESCE(m.sender,''),EXISTS(SELECT 1 FROM group_left l WHERE l.account_id=c.account_id AND l.thread_id=c.thread_id) FROM conversations c
    LEFT JOIN messages m ON m.rowid=(SELECT recent.rowid FROM messages recent
        WHERE recent.account_id=c.account_id AND recent.thread_id=c.thread_id
        AND NOT EXISTS(SELECT 1 FROM list_silent_messages q WHERE q.account_id=recent.account_id AND q.thread_id=recent.thread_id AND q.message_id=recent.message_id)
        AND NOT EXISTS(SELECT 1 FROM message_expirations e WHERE e.account_id=recent.account_id AND e.thread_id=recent.thread_id
            AND e.message_id=recent.message_id AND (e.purged=1 OR e.deadline_ms<=CAST(unixepoch('subsec')*1000 AS INTEGER)))
        ORDER BY recent.sent_at_ms DESC,recent.message_id DESC LIMIT 1)
    LEFT JOIN message_content content ON content.account_id=m.account_id AND content.thread_id=m.thread_id AND content.message_id=m.message_id
    LEFT JOIN message_media media ON media.account_id=m.account_id AND media.thread_id=m.thread_id AND media.message_id=m.message_id
    WHERE c.account_id=?1
    AND NOT EXISTS(SELECT 1 FROM temp.live_privacy p WHERE p.account_id=c.account_id AND p.ready=0)
    AND NOT EXISTS(SELECT 1 FROM temp.live_hidden h WHERE h.account_id=c.account_id AND h.thread_id=c.thread_id)
    AND (m.rowid IS NOT NULL OR NOT EXISTS(SELECT 1 FROM messages x WHERE x.account_id=c.account_id AND x.thread_id=c.thread_id))
    ORDER BY c.last_message_at_ms DESC,c.thread_id LIMIT ?2";
const CONVERSATION_SQL: &str = "SELECT c.thread_id,c.title,c.last_message_at_ms,
    CASE WHEN EXISTS(SELECT 1 FROM message_expirations e WHERE e.account_id=m.account_id AND e.thread_id=m.thread_id AND e.message_id=m.message_id) THEN '[Tin nhắn tự xóa]' WHEN media.message_id IS NOT NULL THEN CASE WHEN length(CAST(media.preview AS BLOB))<=1024 THEN media.preview END WHEN content.kind='sticker' THEN '[Nhãn dán]' ELSE COALESCE(substr(m.body,1,?3),CASE WHEN EXISTS(SELECT 1 FROM e2ee_threads t WHERE t.account_id=c.account_id AND t.thread_id=c.thread_id) THEN '[Cuộc trò chuyện mã hóa đầu cuối]' ELSE '' END) END,COALESCE(m.sender,''),EXISTS(SELECT 1 FROM group_left l WHERE l.account_id=c.account_id AND l.thread_id=c.thread_id) FROM conversations c
    LEFT JOIN messages m ON m.rowid=(SELECT recent.rowid FROM messages recent
        WHERE recent.account_id=c.account_id AND recent.thread_id=c.thread_id
        AND NOT EXISTS(SELECT 1 FROM list_silent_messages q WHERE q.account_id=recent.account_id AND q.thread_id=recent.thread_id AND q.message_id=recent.message_id)
        AND NOT EXISTS(SELECT 1 FROM message_expirations e WHERE e.account_id=recent.account_id AND e.thread_id=recent.thread_id
            AND e.message_id=recent.message_id AND (e.purged=1 OR e.deadline_ms<=CAST(unixepoch('subsec')*1000 AS INTEGER)))
        ORDER BY recent.sent_at_ms DESC,recent.message_id DESC LIMIT 1)
    LEFT JOIN message_content content ON content.account_id=m.account_id AND content.thread_id=m.thread_id AND content.message_id=m.message_id
    LEFT JOIN message_media media ON media.account_id=m.account_id AND media.thread_id=m.thread_id AND media.message_id=m.message_id
    WHERE c.account_id=?1 AND c.thread_id=?2";
fn conversation_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Conversation> {
    Ok(Conversation {
        id: r.get(0)?,
        title: r.get(1)?,
        last_message_at_ms: r.get(2)?,
        last_text: r.get(3)?,
        last_sender: r.get(4)?,
        group_left: r.get(5)?,
    })
}
fn insert_validated(conn: &Connection, messages: &[Message]) -> Result<usize> {
    insert_validated_with_info(conn, messages.iter().map(|message| (message, None)))
}
fn insert_validated_with_info<'a>(
    conn: &Connection,
    messages: impl IntoIterator<Item = (&'a Message, Option<&'a InfoMessageContent>)>,
) -> Result<usize> {
    insert_validated_with_media(
        conn,
        messages
            .into_iter()
            .map(|(message, info)| (message, info, None)),
    )
}
fn insert_validated_with_media<'a>(
    conn: &Connection,
    messages: impl IntoIterator<
        Item = (
            &'a Message,
            Option<&'a InfoMessageContent>,
            Option<&'a MediaMessageContent>,
        ),
    >,
) -> Result<usize> {
    let now = expiration::now_ms();
    let mut inserted = 0;
    {
        let mut thread = conn.prepare_cached(
            "INSERT INTO conversations(account_id,thread_id,title,last_message_at_ms)
                VALUES (?1,?2,COALESCE((SELECT display_name FROM directory_entries WHERE account_id=?1 AND thread_id=?2),?2),?3) ON CONFLICT(account_id,thread_id) DO UPDATE SET
                last_message_at_ms=MAX(last_message_at_ms,excluded.last_message_at_ms)",
        )?;
        let mut existing = conn.prepare_cached(
            "SELECT sender,body,sent_at_ms FROM messages
                WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",
        )?;
        let mut insert = conn.prepare_cached(
            "INSERT INTO messages(account_id,thread_id,message_id,sender,body,sent_at_ms)
                VALUES (?1,?2,?3,?4,?5,?6)",
        )?;
        for (m, info, media) in messages {
            if delete_for_me::suppresses(conn, m)? {
                continue;
            }
            let expiration = expiration::record(conn, m)?;
            if expiration::expired(expiration, now)
                || (expiration.is_some()
                    && !expiration::supports_text(m, info.is_some() || media.is_some()))
            {
                continue;
            }
            if (info.is_some() && (media.is_some() || m.media.is_some() || !m.mentions.is_empty()))
                || (m.sticker.is_some() && media.is_some())
            {
                bail!(FailureReason::Validation);
            }
            let previous: Option<(String, String, i64)> = existing
                .query_row(params![m.account_id, m.thread_id, m.id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?;
            if let Some(previous) = previous {
                if previous.0 == m.sender
                    && previous.2 == m.sent_at_ms
                    && previous.1 == "[Tin nhắn chat.voice chưa được hỗ trợ]"
                    && m.text == MediaKind::Voice.legacy_placeholder()
                    && media.is_some_and(|content| content.kind() == MediaKind::Voice)
                {
                    inserted += conn.execute(
                        "UPDATE messages SET body=?4 WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",
                        params![m.account_id, m.thread_id, m.id, m.text],
                    )?;
                    message_media::persist(conn, m, media, true)?;
                    message_reply::persist(conn, m, None)?;
                    continue;
                }
                if previous.0 == m.sender
                    && previous.2 == m.sent_at_ms
                    && previous.1 != m.text
                    && info.is_none()
                    && media.is_none()
                    && m.media.is_none()
                    && m.sticker.is_none()
                    && upgradable_placeholder(&previous.1)
                {
                    // A type this client now reads was stored earlier as its "not supported" placeholder; the
                    // redelivered message replaces only that placeholder text.
                    inserted += conn.execute(
                        "UPDATE messages SET body=?4 WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",
                        params![m.account_id, m.thread_id, m.id, m.text],
                    )?;
                    message_reply::persist(conn, m, None)?;
                    mention::persist(conn, m)?;
                    continue;
                }
                if previous != (m.sender.clone(), m.text.clone(), m.sent_at_ms) {
                    bail!(FailureReason::ConflictingMessage);
                }
                message_content::persist(conn, m, true)?;
                message_info::persist(conn, m, info, true)?;
                message_media::persist(conn, m, media, true)?;
                message_reply::persist(conn, m, None)?;
                inserted += usize::from(mention::persist(conn, m)?);
                continue;
            }
            thread.execute(params![m.account_id, m.thread_id, m.sent_at_ms])?;
            inserted += insert.execute(params![
                m.account_id,
                m.thread_id,
                m.id,
                m.sender,
                m.text,
                m.sent_at_ms
            ])?;
            message_content::persist(conn, m, false)?;
            message_info::persist(conn, m, info, false)?;
            message_media::persist(conn, m, media, false)?;
            message_reply::persist(conn, m, None)?;
            mention::persist(conn, m)?;
        }
    }
    Ok(inserted)
}

#[cfg(feature = "messaging")]
fn structured_webchat_conflicts_with_send_echo(
    conn: &Connection,
    message: &Message,
    marker: Option<&ForwardMarker>,
) -> Result<bool> {
    if !matches!(marker, Some(ForwardMarker::StructuredWebchat))
        || message.sender != message.account_id
    {
        return Ok(false);
    }
    // An object row cannot turn an acknowledged intent into an accepted echo,
    // or overwrite the canonical projection of a previously accepted send.
    // Keep the rest of the verified batch and its cursor moving.
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM outgoing
           WHERE account_id=?1 AND thread_id=?2 AND server_id=?3
           UNION ALL SELECT 1 FROM forward_outbox
           WHERE account_id=?1 AND thread_id=?2 AND server_id=?3)",
        params![message.account_id, message.thread_id, message.id],
        |row| row.get(0),
    )?)
}

/// History stored before list-silent messages were recognised: e-cards kept only as their placeholder (their
/// type is gone, and in practice they are birthday and friend cards; in groups as well) and Official Account
/// ZInstant broadcasts in 1-1 threads. Runs once per database.
fn silence_legacy(conn: &Connection) -> Result<()> {
    if conn.execute(
        "INSERT OR IGNORE INTO store_markers(name) VALUES('list_silent_legacy_v1')",
        [],
    )? == 0
    {
        return Ok(());
    }
    conn.execute_batch(
        "INSERT OR IGNORE INTO list_silent_messages(account_id,thread_id,message_id)
            SELECT account_id,thread_id,message_id FROM messages
            WHERE sender<>account_id AND body='[Tin nhắn chat.ecard chưa được hỗ trợ]';
        INSERT OR IGNORE INTO list_silent_messages(account_id,thread_id,message_id)
            SELECT m.account_id,m.thread_id,m.message_id FROM message_media media
            JOIN messages m ON m.account_id=media.account_id AND m.thread_id=media.thread_id AND m.message_id=media.message_id
            WHERE media.kind='chat.webcontent' AND m.thread_id LIKE 'd:%' AND m.sender<>m.account_id
            AND instr(media.metadata,'zinstantdata_id')>0;
        UPDATE conversations SET last_message_at_ms=COALESCE((SELECT MAX(m.sent_at_ms) FROM messages m
            WHERE m.account_id=conversations.account_id AND m.thread_id=conversations.thread_id
            AND NOT EXISTS(SELECT 1 FROM list_silent_messages q WHERE q.account_id=m.account_id AND q.thread_id=m.thread_id AND q.message_id=m.message_id)),0)
            WHERE EXISTS(SELECT 1 FROM list_silent_messages q WHERE q.account_id=conversations.account_id AND q.thread_id=conversations.thread_id);",
    )?;
    Ok(())
}

/// `[Tin nhắn <type> chưa được hỗ trợ]` for a type without a media or sticker sidecar (those keep the placeholder
/// as their fallback body by design).
fn upgradable_placeholder(body: &str) -> bool {
    body.strip_prefix("[Tin nhắn ")
        .and_then(|rest| rest.strip_suffix(" chưa được hỗ trợ]"))
        .is_some_and(|kind| {
            kind != "chat.sticker"
                && kind != "webchat"
                && MediaKind::from_wire(kind).is_none()
                && !kind.is_empty()
                && kind
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
        })
}

pub struct MessageStore {
    conn: Connection,
}

impl MessageStore {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        Self::initialize(conn)
    }
    pub fn in_memory() -> Result<Self> {
        Self::initialize(Connection::open_in_memory()?)
    }
    fn initialize(conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(2))?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            bail!("Database was created by a newer client");
        }
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;
            BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS conversations (
                account_id TEXT NOT NULL, thread_id TEXT NOT NULL, title TEXT NOT NULL,
                last_message_at_ms INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (account_id, thread_id));
            CREATE TABLE IF NOT EXISTS e2ee_threads (
                account_id TEXT NOT NULL, thread_id TEXT NOT NULL,
                PRIMARY KEY (account_id, thread_id));
            CREATE TABLE IF NOT EXISTS messages (
                account_id TEXT NOT NULL, thread_id TEXT NOT NULL, message_id TEXT NOT NULL,
                sender TEXT NOT NULL, body TEXT NOT NULL, sent_at_ms INTEGER NOT NULL,
                PRIMARY KEY (account_id, thread_id, message_id),
                FOREIGN KEY (account_id, thread_id) REFERENCES conversations(account_id, thread_id));
            CREATE INDEX IF NOT EXISTS message_page ON messages(account_id, thread_id, sent_at_ms DESC, message_id DESC);
            CREATE INDEX IF NOT EXISTS conversation_recent ON conversations(account_id, last_message_at_ms DESC, thread_id);
            CREATE TABLE IF NOT EXISTS outgoing (
                account_id TEXT NOT NULL, thread_id TEXT NOT NULL, client_id TEXT NOT NULL,
                body TEXT NOT NULL, created_at_ms INTEGER NOT NULL, state TEXT NOT NULL,
                server_id TEXT, PRIMARY KEY(account_id,client_id));
            CREATE INDEX IF NOT EXISTS outgoing_thread ON outgoing(account_id,thread_id,state);
            CREATE INDEX IF NOT EXISTS outgoing_server ON outgoing(account_id,thread_id,server_id);
            CREATE TABLE IF NOT EXISTS outgoing_counters(account_id TEXT PRIMARY KEY,last_id INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS receive_cursors(account_id TEXT NOT NULL,queue TEXT NOT NULL,last_id TEXT NOT NULL,
                PRIMARY KEY(account_id,queue));
            CREATE TABLE IF NOT EXISTS list_silent_messages(account_id TEXT NOT NULL,thread_id TEXT NOT NULL,message_id TEXT NOT NULL,
                PRIMARY KEY(account_id,thread_id,message_id),
                FOREIGN KEY(account_id,thread_id,message_id) REFERENCES messages(account_id,thread_id,message_id) ON DELETE CASCADE);
            CREATE TABLE IF NOT EXISTS store_markers(name TEXT PRIMARY KEY);
            ")?;
        directory::initialize(&conn)?;
        e2ee::initialize(&conn)?;
        message_content::initialize(&conn)?;
        message_info::initialize(&conn)?;
        message_media::initialize(&conn, version)?;
        message_reply::initialize(&conn)?;
        mention::initialize(&conn)?;
        attachments::initialize(&conn)?;
        photos::initialize(&conn)?;
        photo_forward::initialize(&conn)?;
        file_forward::initialize(&conn)?;
        voices::initialize(&conn)?;
        read_state::initialize(&conn)?;
        forward::initialize(&conn)?;
        recall::initialize(&conn)?;
        delete_for_me::initialize(&conn)?;
        expiration::initialize(&conn)?;
        group_actions::initialize(&conn)?;
        group_pins::initialize(&conn)?;
        poll_closure::initialize(&conn)?;
        poll_creation::initialize(&conn)?;
        group_creation::initialize(&conn)?;
        poll_options::initialize(&conn)?;
        poll_votes::initialize(&conn)?;
        sticker_send::initialize(&conn)?;
        reactions::initialize(&conn)?;
        message_media::reproject(&conn)?;
        silence_legacy(&conn)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        conn.execute_batch("COMMIT;")?;
        privacy::initialize(&conn)?;
        Ok(Self { conn })
    }

    /// Atomic and replay-safe. Conflicting payloads under an existing server ID are refused.
    pub fn insert_batch(&mut self, messages: &[Message]) -> Result<usize> {
        if messages.len() > MAX_PAGE_SIZE {
            bail!("Batch exceeds {MAX_PAGE_SIZE} messages");
        }
        for message in messages {
            message.validate()?;
        }
        let tx = self.conn.transaction()?;
        let inserted = insert_validated(&tx, messages)?;
        tx.commit()?;
        Ok(inserted)
    }

    /// ACK metadata is read before commit: a snapshot failure rolls back the write.
    pub fn insert_with_conversation(&mut self, message: &Message) -> Result<Conversation> {
        message.validate()?;
        let tx = self.conn.transaction()?;
        insert_validated(&tx, std::slice::from_ref(message))?;
        let snapshot = tx.query_row(
            CONVERSATION_SQL,
            params![
                message.account_id,
                message.thread_id,
                MAX_PREVIEW_CHARS as i64
            ],
            conversation_row,
        )?;
        tx.commit()?;
        Ok(snapshot)
    }

    /// Persist the idempotency key before dispatch. Unknown delivery is never blindly replayed.
    pub fn prepare_outgoing(
        &mut self,
        account: &str,
        thread: &str,
        text: &str,
        now_ms: i64,
    ) -> Result<u64> {
        self.prepare_outgoing_inner(account, thread, text, None, &[], now_ms, None)
    }

    #[cfg(feature = "messaging")]
    pub(crate) fn prepare_outgoing_disappearing(
        &mut self,
        account: &str,
        thread: &str,
        text: &str,
        now_ms: i64,
        ttl_ms: i64,
    ) -> Result<u64> {
        if !u64::try_from(ttl_ms).is_ok_and(crate::protocol::messaging::is_disappearing_duration) {
            bail!(FailureReason::Validation);
        }
        self.prepare_outgoing_inner(account, thread, text, None, &[], now_ms, Some(ttl_ms))
    }
    pub fn prepare_outgoing_reply(
        &mut self,
        account: &str,
        thread: &str,
        text: &str,
        reply_to: &str,
        now_ms: i64,
    ) -> Result<u64> {
        self.prepare_outgoing_inner(account, thread, text, Some(reply_to), &[], now_ms, None)
    }
    #[cfg(feature = "messaging")]
    pub(crate) fn prepare_outgoing_mention(
        &mut self,
        account: &str,
        thread: &str,
        text: &str,
        mentions: &[crate::domain::mention::Mention],
        now_ms: i64,
    ) -> Result<u64> {
        crate::domain::mention::validate_outgoing(text, mentions)?;
        if !thread
            .strip_prefix("g:")
            .is_some_and(crate::domain::reply::valid_source_id)
            || mentions.iter().any(|mention| mention.uid == account)
        {
            bail!(FailureReason::Validation);
        }
        if mentions.iter().any(crate::domain::mention::Mention::is_all) {
            self.validate_group_scope(account, thread)
                .map_err(|_| FailureReason::Validation)?;
        }
        self.prepare_outgoing_inner(account, thread, text, None, mentions, now_ms, None)
    }
    #[allow(clippy::too_many_arguments)]
    fn prepare_outgoing_inner(
        &mut self,
        account: &str,
        thread: &str,
        text: &str,
        reply_to: Option<&str>,
        mentions: &[crate::domain::mention::Mention],
        now_ms: i64,
        ttl_ms: Option<i64>,
    ) -> Result<u64> {
        validate_id(account)?;
        validate_id(thread)?;
        if !self.live_thread_visible(account, thread)?
            || self.group_write_blocked(account, thread)?
        {
            if reply_to.is_some() {
                bail!(crate::domain::reply::ReplyUnavailable);
            }
            bail!(FailureReason::Validation);
        }
        if text.len() > crate::domain::MAX_TEXT_BYTES || now_ms < 1 {
            bail!("Invalid outgoing message");
        }
        let text = canonical_plain_text(text);
        if text.is_empty() {
            bail!("Invalid outgoing message");
        }
        let tx = self.conn.transaction()?;
        if !mentions.is_empty() {
            let encrypted: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM e2ee_threads WHERE account_id=?1 AND thread_id=?2)",
                params![account, thread],
                |row| row.get(0),
            )?;
            if encrypted {
                bail!(FailureReason::Validation);
            }
        }
        let quote = if let Some(target) = reply_to {
            validate_id(target).map_err(|_| crate::domain::reply::ReplyUnavailable)?;
            let encrypted: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM e2ee_threads WHERE account_id=?1 AND thread_id=?2)",
                params![account, thread],
                |row| row.get(0),
            )?;
            if encrypted {
                bail!(crate::domain::reply::ReplyUnavailable);
            }
            let mut source = tx.query_row("SELECT sender,body,sent_at_ms FROM messages WHERE account_id=?1 AND thread_id=?2 AND message_id=?3 AND NOT EXISTS(SELECT 1 FROM message_content WHERE account_id=?1 AND thread_id=?2 AND message_id=?3) AND NOT EXISTS(SELECT 1 FROM message_info WHERE account_id=?1 AND thread_id=?2 AND message_id=?3) AND NOT EXISTS(SELECT 1 FROM message_media WHERE account_id=?1 AND thread_id=?2 AND message_id=?3)", params![account,thread,target], |row| Ok(Message {expires_at_ms: None,mentions: Vec::new(), reply_blocked: false, recalled: false,
                account_id:account.into(),thread_id:thread.into(),id:target.into(),sender:row.get(0)?,text:row.get(1)?,sent_at_ms:row.get(2)?,source_client_id:None,quote:None,sticker:None,media:None,
            })).optional()?.ok_or(crate::domain::reply::ReplyUnavailable)?;
            message_reply::hydrate(&tx, &mut source)?;
            source
                .validate()
                .map_err(|_| crate::domain::reply::ReplyUnavailable)?;
            Some(
                MessageQuote::from_message(&source)
                    .map_err(|_| crate::domain::reply::ReplyUnavailable)?,
            )
        } else {
            None
        };
        let unresolved: i64 = tx.query_row(
            "SELECT COUNT(*) FROM outgoing WHERE account_id=?1 AND state IN ('sending','unknown','acknowledged')",
            [account],
            |r| r.get(0),
        )?;
        if unresolved >= 100 {
            bail!("Too many unresolved sends");
        }
        let duplicate = {
            // Released unresolved intents may contain the original untrimmed
            // draft. Compare canonically without modifying or redispatching them.
            // The account count above is <100; stream one capped body at a time.
            let mut statement=tx.prepare_cached("SELECT CASE WHEN length(CAST(body AS BLOB))<=?3 THEN body ELSE NULL END FROM outgoing WHERE account_id=?1 AND thread_id=?2 AND state IN ('sending','unknown','acknowledged') LIMIT 100")?;
            let rows = statement.query_map(
                params![account, thread, crate::domain::MAX_TEXT_BYTES as i64],
                |row| row.get::<_, Option<String>>(0),
            )?;
            let mut duplicate = false;
            for body in rows {
                let body = body?.ok_or(FailureReason::Validation)?;
                if canonical_plain_text(&body) == text {
                    duplicate = true;
                    break;
                }
            }
            duplicate
        };
        if duplicate {
            bail!("This draft has an unresolved send. Wait for its server echo before sending it again.");
        }
        let previous: Option<i64> = tx
            .query_row(
                "SELECT last_id FROM outgoing_counters WHERE account_id=?1",
                [account],
                |r| r.get(0),
            )
            .optional()?;
        let next = now_ms.max(
            previous
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("Client ID exhausted"))?,
        );
        if next > 9_007_199_254_740_991 {
            bail!("Client ID exhausted");
        }
        tx.execute("INSERT INTO outgoing_counters(account_id,last_id) VALUES(?1,?2) ON CONFLICT(account_id) DO UPDATE SET last_id=excluded.last_id",params![account,next])?;
        tx.execute("INSERT INTO outgoing(account_id,thread_id,client_id,body,created_at_ms,state) VALUES(?1,?2,?3,?4,?5,'sending')",params![account,thread,next.to_string(),text,now_ms])?;
        if let Some(ttl_ms) = ttl_ms {
            tx.execute(
                "INSERT INTO outgoing_expirations(account_id,client_id,ttl_ms) VALUES(?1,?2,?3)",
                params![account, next.to_string(), ttl_ms],
            )?;
        }
        if let Some(quote) = quote {
            tx.execute("INSERT INTO outgoing_reply(account_id,client_id,quote_metadata,quote_projection) VALUES(?1,?2,?3,?4)",params![account,next.to_string(),message_reply::synthetic(&quote)?.as_json(),serde_json::to_string(&quote)?])?;
        }
        if !mentions.is_empty() {
            mention::reserve(&tx, account, next as u64, mentions)?;
        }
        tx.commit()?;
        Ok(next as u64)
    }
    pub fn recover_outgoing(&self, account: &str) -> Result<()> {
        validate_id(account)?;
        self.conn.execute(
            "UPDATE outgoing SET state='unknown' WHERE account_id=?1 AND state='sending'",
            [account],
        )?;
        Ok(())
    }
    pub fn fail_outgoing(&self, account: &str, client_id: u64, unknown: bool) -> Result<()> {
        validate_id(account)?;
        self.conn.execute(
            "UPDATE outgoing SET state=?3 WHERE account_id=?1 AND client_id=?2 AND state='sending'",
            params![
                account,
                client_id.to_string(),
                if unknown { "unknown" } else { "rejected" }
            ],
        )?;
        Ok(())
    }
    /// Record the server ID independently: local message insertion can fail without losing the ACK.
    pub fn record_outgoing_ack(
        &self,
        account: &str,
        client_id: u64,
        server_id: &str,
    ) -> Result<()> {
        validate_id(account)?;
        validate_id(server_id)?;
        let changed=self.conn.execute("UPDATE outgoing SET state='acknowledged',server_id=?3 WHERE account_id=?1 AND client_id=?2 AND (server_id IS NULL OR server_id=?3)
            AND NOT EXISTS(SELECT 1 FROM outgoing other WHERE other.account_id=outgoing.account_id AND other.thread_id=outgoing.thread_id AND other.server_id=?3 AND other.client_id<>outgoing.client_id)
            AND NOT EXISTS(SELECT 1 FROM delete_for_me_intents WHERE account_id=?1 AND thread_id=outgoing.thread_id AND message_id=?3 AND state='deleted')
            AND NOT EXISTS(SELECT 1 FROM forward_outbox WHERE account_id=?1 AND thread_id=outgoing.thread_id AND server_id=?3)
            AND NOT EXISTS(SELECT 1 FROM message_forward WHERE account_id=?1 AND thread_id=outgoing.thread_id AND message_id=?3 AND kind='forwarded')",params![account,client_id.to_string(),server_id])?;
        if changed != 1 {
            bail!(FailureReason::ConflictingEcho);
        }
        Ok(())
    }
    pub fn reconcile_outgoing(&mut self, account: &str) -> Result<()> {
        validate_id(account)?;
        let rows: Vec<(String, String)> = {
            let mut statement=self.conn.prepare("SELECT client_id,server_id FROM outgoing WHERE account_id=?1 AND state='acknowledged' LIMIT 100")?;
            let rows = statement.query_map([account], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (client, server) in rows {
            self.accept_outgoing(account, client.parse()?, &server, None)?;
        }
        Ok(())
    }
    pub fn accept_outgoing(
        &mut self,
        account: &str,
        client_id: u64,
        server_id: &str,
        timestamp: Option<i64>,
    ) -> Result<(Message, Conversation)> {
        validate_id(account)?;
        validate_id(server_id)?;
        let tx = self.conn.transaction()?;
        let(thread,text,created,previous_id):(String,String,i64,Option<String>)=tx.query_row("SELECT thread_id,body,created_at_ms,server_id FROM outgoing WHERE account_id=?1 AND client_id=?2 AND state IN ('sending','unknown','acknowledged','accepted')",params![account,client_id.to_string()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
        if previous_id.as_deref().is_some_and(|id| id != server_id) {
            bail!(FailureReason::ConflictingEcho);
        }
        let ambiguous: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM outgoing WHERE account_id=?1 AND thread_id=?2 AND server_id=?3 AND client_id<>?4)
              OR EXISTS(SELECT 1 FROM forward_outbox WHERE account_id=?1 AND thread_id=?2 AND server_id=?3)
              OR EXISTS(SELECT 1 FROM message_forward WHERE account_id=?1 AND thread_id=?2 AND message_id=?3 AND kind='forwarded')",
            params![account,thread,server_id,client_id.to_string()],
            |row| row.get(0),
        )?;
        if ambiguous {
            bail!(FailureReason::ConflictingEcho);
        }
        let existing_ts:Option<i64>=tx.query_row("SELECT sent_at_ms FROM messages WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",params![account,thread,server_id],|r|r.get(0)).optional()?;
        let mentions = if thread.starts_with("g:") {
            mention::outgoing(&tx, account, &client_id.to_string(), &text)?
        } else {
            Vec::new()
        };
        let mut message = Message {
            expires_at_ms: expiration::deadline_for_outgoing(
                &tx,
                account,
                &client_id.to_string(),
                existing_ts.or(timestamp).unwrap_or(created),
            )?,
            reply_blocked: !mentions.is_empty(),
            mentions,
            recalled: false,
            source_client_id: Some(client_id.to_string()),
            quote: message_reply::outgoing(&tx, account, client_id)?,
            account_id: account.into(),
            thread_id: thread.clone(),
            id: server_id.into(),
            sender: account.into(),
            text,
            sticker: None,
            media: None,
            sent_at_ms: existing_ts.or(timestamp).unwrap_or(created),
        };
        if delete_for_me::suppresses(&tx, &message)? {
            bail!(FailureReason::ConflictingEcho);
        }
        let expiry = expiration::record(&tx, &message)?;
        if expiration::expired(expiry, expiration::now_ms()) {
            let conversation = tx
                .query_row(
                    CONVERSATION_SQL,
                    params![account, thread, MAX_PREVIEW_CHARS as i64],
                    conversation_row,
                )
                .optional()?
                .unwrap_or_else(|| Conversation {
                    id: thread.clone(),
                    title: thread.clone(),
                    last_message_at_ms: 0,
                    last_text: String::new(),
                    last_sender: String::new(),
                    group_left: false,
                });
            tx.execute("UPDATE outgoing SET state='expired',body=?4,server_id=?3 WHERE account_id=?1 AND client_id=?2",
                       params![account,client_id.to_string(),server_id,expiration::PREVIEW])?;
            expiration::PREVIEW.clone_into(&mut message.text);
            message.reply_blocked = true;
            message.expires_at_ms = expiry.map(|(deadline, _)| deadline);
            tx.commit()?;
            return Ok((message, conversation));
        }
        message.expires_at_ms = expiry.map(|(deadline, _)| deadline);
        message.reply_blocked |= expiry.is_some();
        if existing_ts.is_some() {
            mention::check_existing_ack(&tx, &message)?;
        }
        if recall::materialized(&tx, &message)? {
            recall::redact(&mut message);
            tx.execute(
                "UPDATE outgoing SET body=?3 WHERE account_id=?1 AND client_id=?2",
                params![account, client_id.to_string(), crate::domain::RECALLED_TEXT],
            )?;
        }
        message.validate()?;
        insert_validated(&tx, std::slice::from_ref(&message))?;
        message_reply::hydrate(&tx, &mut message)?;
        tx.execute("UPDATE outgoing SET state='accepted',server_id=?3 WHERE account_id=?1 AND client_id=?2",params![account,client_id.to_string(),server_id])?;
        let conversation = tx.query_row(
            CONVERSATION_SQL,
            params![account, thread, MAX_PREVIEW_CHARS as i64],
            conversation_row,
        )?;
        tx.commit()?;
        Ok((message, conversation))
    }
    /// Incoming rows and replay cursor commit together. A failure cannot skip server data.
    pub fn receive_batch(
        &mut self,
        account: &str,
        messages: &[(Message, Option<String>)],
        cursor: Option<(&str, &str)>,
    ) -> Result<Vec<(Message, Conversation)>> {
        self.receive_batch_inner(
            account,
            messages
                .iter()
                .map(|(message, client)| (message, client, None, None, None, None)),
            messages.len(),
            cursor,
            ReceiveExtras::default(),
        )
        .map(|(messages, _, _)| messages)
    }

    /// Full info content is immutable and commits in the very same transaction
    /// as its text projection, outbox updates, and durable replay cursor.
    pub fn receive_batch_with_info(
        &mut self,
        account: &str,
        messages: &[(Message, Option<String>, Option<InfoMessageContent>)],
        cursor: Option<(&str, &str)>,
    ) -> Result<Vec<(Message, Conversation)>> {
        self.receive_batch_inner(
            account,
            messages
                .iter()
                .map(|(message, client, info)| (message, client, info.as_ref(), None, None, None)),
            messages.len(),
            cursor,
            ReceiveExtras::default(),
        )
        .map(|(messages, _, _)| messages)
    }

    pub fn receive_batch_with_media(
        &mut self,
        account: &str,
        messages: &[ReceivedMedia],
        cursor: Option<(&str, &str)>,
    ) -> Result<Vec<(Message, Conversation)>> {
        self.receive_batch_inner(
            account,
            messages
                .iter()
                .map(|(m, c, i, media)| (m, c, i.as_ref(), media.as_ref(), None, None)),
            messages.len(),
            cursor,
            ReceiveExtras::default(),
        )
        .map(|(messages, _, _)| messages)
    }

    pub fn receive_batch_with_replies(
        &mut self,
        account: &str,
        messages: &[ReceivedReply],
        cursor: Option<(&str, &str)>,
    ) -> Result<Vec<(Message, Conversation)>> {
        self.receive_batch_inner(
            account,
            messages.iter().map(|(m, c, i, media, quote)| {
                (m, c, i.as_ref(), media.as_ref(), quote.as_ref(), None)
            }),
            messages.len(),
            cursor,
            ReceiveExtras::default(),
        )
        .map(|(messages, _, _)| messages)
    }

    /// Return committed messages and exact new unread keys from one transaction.
    pub fn receive_batch_with_receipts(
        &mut self,
        account: &str,
        messages: &[ReceivedReply],
        cursor: Option<(&str, &str)>,
        receipts: &[ReceiptBinding],
        context: ReceiveContext,
    ) -> Result<ReceivedWithUnread> {
        self.receive_batch_inner(
            account,
            messages.iter().map(|(m, c, i, media, quote)| {
                (m, c, i.as_ref(), media.as_ref(), quote.as_ref(), None)
            }),
            messages.len(),
            cursor,
            ReceiveExtras {
                attention: Some((receipts, context)),
                #[cfg(feature = "messaging")]
                notices: &[],
                #[cfg(feature = "messaging")]
                reactions: None,
                #[cfg(feature = "messaging")]
                deletes: None,
            },
        )
        .map(|(messages, unread, _)| (messages, unread))
    }

    #[cfg(all(test, feature = "messaging"))]
    pub(crate) fn receive_batch_with_forwards(
        &mut self,
        account: &str,
        messages: &[(ReceivedReply, Option<ForwardMarker>)],
        cursor: Option<(&str, &str)>,
        receipts: &[ReceiptBinding],
        context: ReceiveContext,
    ) -> Result<ReceivedWithUnread> {
        self.receive_batch_with_recalls(account, messages, cursor, receipts, context, &[])
            .map(|(messages, unread, _)| (messages, unread))
    }

    #[cfg(all(test, feature = "messaging"))]
    pub(crate) fn receive_batch_with_recalls(
        &mut self,
        account: &str,
        messages: &[(ReceivedReply, Option<ForwardMarker>)],
        cursor: Option<(&str, &str)>,
        receipts: &[ReceiptBinding],
        context: ReceiveContext,
        notices: &[RecallNotice],
    ) -> Result<ReceivedWithRecalls> {
        self.receive_batch_with_notices(
            account,
            messages,
            cursor,
            receipts,
            context,
            ReceiveNotices {
                recalls: notices,
                reactions: &[],
                deletes: &[],
            },
        )
        .map(|(batch, _, _)| batch)
    }

    #[cfg(feature = "messaging")]
    pub(crate) fn receive_batch_with_notices(
        &mut self,
        account: &str,
        messages: &[(ReceivedReply, Option<ForwardMarker>)],
        cursor: Option<(&str, &str)>,
        receipts: &[ReceiptBinding],
        context: ReceiveContext,
        notices: ReceiveNotices<'_>,
    ) -> Result<(
        ReceivedWithRecalls,
        std::collections::BTreeSet<String>,
        Vec<delete_for_me::DeleteForMeChange>,
    )> {
        let mut changed = std::collections::BTreeSet::new();
        let mut deletes = Vec::new();
        let batch = self.receive_batch_inner(
            account,
            messages
                .iter()
                .map(|((m, c, info, media, quote), forward)| {
                    (
                        m,
                        c,
                        info.as_ref(),
                        media.as_ref(),
                        quote.as_ref(),
                        forward.as_ref(),
                    )
                }),
            messages.len(),
            cursor,
            ReceiveExtras {
                attention: Some((receipts, context)),
                notices: notices.recalls,
                reactions: Some((notices.reactions, &mut changed)),
                deletes: Some((notices.deletes, &mut deletes)),
            },
        )?;
        Ok((batch, changed, deletes))
    }

    fn receive_batch_inner<'a>(
        &mut self,
        account: &str,
        messages: impl Iterator<
                Item = (
                    &'a Message,
                    &'a Option<String>,
                    Option<&'a InfoMessageContent>,
                    Option<&'a MediaMessageContent>,
                    Option<&'a QuoteContent>,
                    Option<&'a ForwardMarker>,
                ),
            > + Clone,
        message_count: usize,
        cursor: Option<(&str, &str)>,
        extras: ReceiveExtras<'_>,
    ) -> Result<ReceivedWithRecalls> {
        validate_id(account).map_err(|_| FailureReason::Validation)?;
        if message_count > MAX_PAGE_SIZE {
            bail!(FailureReason::Validation);
        }
        let mut info_bytes = 0usize;
        for (m, _, info, media, quote, _) in messages.clone() {
            m.validate().map_err(|_| FailureReason::Validation)?;
            info_bytes = info_bytes.saturating_add(info.map_or(0, |info| info.as_json().len()));
            info_bytes = info_bytes.saturating_add(media.map_or(0, |media| media.as_json().len()));
            info_bytes = info_bytes.saturating_add(quote.map_or(0, |quote| quote.as_json().len()));
            if m.account_id != account
                || (info.is_some() && m.sticker.is_some())
                || (info.is_some() && (media.is_some() || m.media.is_some()))
                || (media.is_some() && m.sticker.is_some())
                || info_bytes > MAX_INFO_BATCH_BYTES
            {
                bail!(FailureReason::Validation);
            }
        }
        if let Some((queue, id)) = cursor {
            validate_id(queue).map_err(|_| FailureReason::Validation)?;
            validate_id(id).map_err(|_| FailureReason::Validation)?;
            let number = id.parse::<u64>().map_err(|_| FailureReason::Validation)?;
            if number == 0 || number > 9_007_199_254_740_991 {
                bail!(FailureReason::Validation);
            }
        }
        let receipts = if let Some((bindings, _)) = extras.attention {
            read_state::validate_bindings(
                account,
                messages.clone().map(|(message, ..)| message),
                bindings,
            )?
        } else {
            Default::default()
        };
        let fresh = extras
            .attention
            .is_some_and(|(_, context)| context == ReceiveContext::LiveFresh);
        let tx = self.conn.transaction()?;
        let receipt_time = expiration::now_ms();
        // Bind deadlines before processing any sibling that may quote a timed message.
        if messages
            .clone()
            .any(|(source, _, _, _, quote, _)| source.quote.is_some() || quote.is_some())
        {
            for (source, ..) in messages.clone() {
                expiration::record(&tx, source)?;
            }
        }
        #[cfg(feature = "messaging")]
        let (mut deleted_changes, delete_output) = {
            let (notices, result) = extras
                .deletes
                .map_or((&[][..], None), |(notices, result)| (notices, Some(result)));
            if notices.len() > MAX_PAGE_SIZE {
                bail!(FailureReason::Validation);
            }
            let mut changes = Vec::new();
            for notice in notices {
                changes.extend(delete_for_me::apply_notice(&tx, account, notice)?);
            }
            if message_count > 0 && delete_for_me::has_pending(&tx, account)? {
                // Settle before projecting siblings: a reply may precede its
                // original in the batch, and must see the same tombstone.
                for (source, _, info, media, quote, marker) in messages.clone() {
                    if info.is_none()
                        && media.is_none()
                        && quote.is_none()
                        && delete_for_me::ordinary_replay(source, marker)
                    {
                        changes.extend(delete_for_me::confirm_pending(&tx, source, true)?);
                    }
                }
            }
            (changes, result)
        };
        #[cfg(feature = "messaging")]
        let has_pending_reactions = message_count > 0
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pending_reaction_events WHERE account_id=?1)",
                [account],
                |row| row.get::<_, bool>(0),
            )?;
        #[cfg(feature = "messaging")]
        let mut changed_reactions = std::collections::BTreeSet::new();
        #[cfg(feature = "messaging")]
        let mut changes = {
            if extras.notices.len() > MAX_PAGE_SIZE {
                bail!(FailureReason::Validation);
            }
            let mut changes = Vec::new();
            for notice in extras.notices {
                if let Some(change) = recall::apply_notice(&tx, account, notice)? {
                    changes.push(change);
                }
            }
            changes
        };
        #[cfg(not(feature = "messaging"))]
        let changes = Vec::new();
        #[cfg(feature = "messaging")]
        let mut early_media_recalls = std::collections::BTreeSet::new();
        let mut unread = Vec::new();
        let mut result = Vec::with_capacity(message_count);
        for (source, client_id, info, media, quote, _marker) in messages {
            if delete_for_me::suppresses(&tx, source)? {
                continue;
            }
            let expiry = expiration::record(&tx, source)?;
            if expiration::expired(expiry, receipt_time)
                || (expiry.is_some()
                    && !expiration::supports_text(
                        source,
                        info.is_some()
                            || media.is_some()
                            || quote.is_some()
                            || expiration::structured_forward(_marker),
                    ))
            {
                continue;
            }
            #[cfg(feature = "messaging")]
            if structured_webchat_conflicts_with_send_echo(&tx, source, _marker)? {
                continue;
            }
            let binding = receipts
                .get(&(source.thread_id.as_str(), source.id.as_str()))
                .copied();
            let new_unread_candidate = if fresh
                && info.is_none()
                && binding.is_some_and(|r| r.counts_unread)
                && source.sender != account
                && source.sender != "0"
            {
                !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM messages WHERE account_id=?1 AND thread_id=?2 AND message_id=?3)",
                    params![account, source.thread_id, source.id],
                    |row| row.get::<_, bool>(0),
                )?
            } else {
                false
            };
            let mut message = source.clone();
            let m = &mut message;
            m.expires_at_ms = expiry.map(|(deadline, _)| deadline);
            m.reply_blocked |= expiry.is_some();
            let _marker = _marker.filter(|_| expiry.is_none());
            #[cfg(feature = "messaging")]
            let recalled = {
                let plain = info.is_none()
                    && media.is_none()
                    && quote.is_none()
                    && m.quote.is_none()
                    && m.sticker.is_none()
                    && m.media.is_none()
                    && m.reply_reference().is_some()
                    && !matches!(
                        _marker,
                        Some(ForwardMarker::Parsed(_) | ForwardMarker::Unavailable)
                    );
                let recalled = recall::redact_replay(&tx, m, plain)?;
                if recalled && plain {
                    recall::settle_recalled_own_echo(&tx, source)?;
                }
                recalled
            };
            #[cfg(not(feature = "messaging"))]
            let recalled = {
                let recalled = recall::materialized(&tx, m)?;
                if recalled {
                    recall::redact(m);
                }
                recalled
            };
            let info = info.filter(|_| !recalled);
            let media = media.filter(|_| !recalled);
            let quote = quote.filter(|_| !recalled);
            if let Some(quote) = &mut m.quote {
                message_reply::redact_quote(&tx, &m.account_id, &m.thread_id, quote)?;
            }
            let mut previous_reply = m.clone();
            previous_reply.source_client_id = None;
            previous_reply.quote = None;
            previous_reply.reply_blocked = false;
            message_reply::hydrate(&tx, &mut previous_reply)?;
            let mut adjusted = 0;
            #[cfg(feature = "messaging")]
            let bound_photo_forward = if !recalled && info.is_none() && quote.is_none() {
                photo_forward::reconcile_received(&tx, m, client_id.as_deref(), media, _marker)?
            } else {
                None
            };
            #[cfg(feature = "messaging")]
            let bound_file_forward = if !recalled && info.is_none() && quote.is_none() {
                file_forward::reconcile_received(&tx, m, client_id.as_deref(), media, _marker)?
            } else {
                None
            };
            #[cfg(feature = "messaging")]
            let bound_forward = if !recalled && info.is_none() && media.is_none() && quote.is_none()
            {
                forward::reconcile_received(&tx, m, client_id.as_deref(), _marker)?
            } else {
                None
            };
            #[cfg(feature = "messaging")]
            let is_forwarded = bound_photo_forward.is_some()
                || bound_file_forward.is_some()
                || bound_forward.is_some()
                || matches!(
                    _marker,
                    Some(ForwardMarker::Parsed(_) | ForwardMarker::Unavailable)
                )
                || (m.sender == account
                    && forward::server_reserved(&tx, account, &m.thread_id, &m.id)?);
            #[cfg(not(feature = "messaging"))]
            let is_forwarded = false;
            #[cfg(feature = "messaging")]
            let is_structured_webchat = matches!(_marker, Some(ForwardMarker::StructuredWebchat));
            #[cfg(not(feature = "messaging"))]
            let is_structured_webchat = false;
            #[cfg(feature = "messaging")]
            if let Some(bound) = &bound_forward {
                adjusted += usize::from(bound.retimed);
            }
            if is_forwarded {
                m.reply_blocked = true;
            }
            if let Some(media) = media.filter(|_| !is_forwarded) {
                if attachments::reconcile_received(&tx, m, client_id.as_deref(), media)? {
                    adjusted += 1;
                }
                if photos::reconcile_received(&tx, m, client_id.as_deref(), media)? {
                    adjusted += 1;
                }
                if voices::reconcile_received(&tx, m, client_id.as_deref(), media)? {
                    adjusted += 1;
                }
            }
            #[cfg(feature = "messaging")]
            if !recalled
                && !is_forwarded
                && info.is_none()
                && media.is_none()
                && quote.is_none()
                && m.quote.is_none()
                && m.sticker.is_some()
                && sticker_send::reconcile(&tx, m, client_id.as_deref())?
            {
                adjusted += 1;
            }
            // System/info events can carry source cliMsgId values but are not
            // acknowledgements of the user's plain-text send intent.
            if !recalled
                && !is_forwarded
                && !is_structured_webchat
                && m.sender == account
                && info.is_none()
                && media.is_none()
                && m.media.is_none()
                && m.sticker.is_none()
            {
                let explicit: Option<(String, String, String, Option<String>)> = client_id
                    .as_ref()
                    .map(|client_id| {
                        tx.query_row("SELECT client_id,thread_id,body,server_id FROM outgoing WHERE account_id=?1 AND client_id=?2",params![account,client_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()
                    })
                    .transpose()?
                    .flatten();
                // When cliMsgId does not resolve, an already recorded HTTP ACK
                // provides a separate, durable binding to that message.
                // Query at most two rows because the server-ID index is not unique.
                let bound: Vec<(String, String, String, Option<String>)> = {
                    let mut statement=tx.prepare_cached("SELECT client_id,thread_id,body,server_id FROM outgoing WHERE account_id=?1 AND thread_id=?2 AND server_id=?3 LIMIT 2")?;
                    let rows = statement.query_map(params![account, m.thread_id, m.id], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })?;
                    rows.collect::<rusqlite::Result<_>>()?
                };
                if bound.len() > 1
                    || explicit
                        .as_ref()
                        .zip(bound.first())
                        .is_some_and(|(a, b)| a.0 != b.0)
                {
                    bail!(FailureReason::ConflictingEcho);
                }
                let mut binding = explicit.or_else(|| bound.into_iter().next());
                if let Some((client, _, body, previous)) = &binding {
                    if !mention::correlate(
                        &tx,
                        m,
                        client,
                        body,
                        previous.as_deref() == Some(m.id.as_str()),
                    )? {
                        binding = None;
                    }
                }
                if let Some((client_id, thread, body, previous_id)) = binding {
                    if previous_id.as_deref().is_some_and(|id| id != m.id) {
                        bail!(FailureReason::ConflictingEcho);
                    }
                    // Released versions sent/stored the untrimmed composer draft.
                    // Repair only its exact, already ACK-bound server echo. No
                    // arbitrary text normalization, ID reassignment, or replay send.
                    let repair_body = body != m.text
                        && previous_id.as_deref() == Some(m.id.as_str())
                        && canonical_plain_text(&body) == m.text
                        && !m.text.is_empty();
                    let mismatch = OutgoingMismatchFields {
                        thread: thread != m.thread_id,
                        body: body != m.text && !repair_body,
                        content_type: m.sticker.is_some() || info.is_some(),
                    };
                    if mismatch.mask() != 0 {
                        return Err(
                            anyhow::Error::new(mismatch).context(FailureReason::OutgoingMismatch)
                        );
                    }
                    if let Some(expected) =
                        message_reply::outgoing(&tx, account, client_id.parse()?)?
                    {
                        m.quote = Some(
                            m.quote
                                .as_ref()
                                .map(|quote| message_reply::merge_quote(&expected, quote))
                                .transpose()?
                                .unwrap_or(expected),
                        );
                    }
                    if m.source_client_id.is_none() || previous_id.as_deref() == Some(m.id.as_str())
                    {
                        m.source_client_id = Some(client_id.clone());
                    }
                    if repair_body {
                        let rich:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM message_content WHERE account_id=?1 AND thread_id=?2 AND message_id=?3)",params![account,m.thread_id,m.id],|row|row.get(0))?;
                        if rich {
                            bail!(FailureReason::ConflictingMetadata);
                        }
                        let existing:Option<(String,String)>=tx.query_row("SELECT sender,body FROM messages WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",params![account,m.thread_id,m.id],|row|Ok((row.get(0)?,row.get(1)?))).optional()?;
                        if existing
                            .as_ref()
                            .is_some_and(|(sender, text)| sender != account || text != &body)
                        {
                            bail!(FailureReason::ConflictingMessage);
                        }
                        adjusted=tx.execute("UPDATE messages SET body=?6,sent_at_ms=?4 WHERE account_id=?1 AND thread_id=?2 AND message_id=?3 AND sender=?1 AND body=?5",params![account,m.thread_id,m.id,m.sent_at_ms,body,m.text])?;
                        tx.execute(
                            "UPDATE outgoing SET body=?3 WHERE account_id=?1 AND client_id=?2",
                            params![account, client_id, m.text],
                        )?;
                    }
                    tx.execute("UPDATE outgoing SET state='accepted',server_id=?3 WHERE account_id=?1 AND client_id=?2",params![account,client_id,m.id])?;
                    adjusted+=tx.execute("UPDATE messages SET sent_at_ms=?4 WHERE account_id=?1 AND thread_id=?2 AND message_id=?3 AND sender=?1 AND body=?5 AND sent_at_ms<>?4",params![account,m.thread_id,m.id,m.sent_at_ms,m.text])?;
                }
            }
            let sticker_enriched = m.sticker.is_some() && message_content::load(&tx, m)?.is_none();
            let media_enriched = media.is_some() && !message_media::exists(&tx, m)?;
            let inserted = insert_validated_with_media(&tx, std::iter::once((&*m, info, media)))?;
            if let Some(binding) = binding.filter(|_| !recalled) {
                if read_state::persist(&tx, source, binding, new_unread_candidate, info.is_none())?
                {
                    unread.push((m.thread_id.clone(), m.id.clone()));
                }
            }
            #[cfg(feature = "messaging")]
            let forward_enriched =
                if let Some(reference) = bound_photo_forward.or(bound_file_forward) {
                    forward::persist(&tx, m, &ForwardMarker::Parsed(reference))?
                } else {
                    match (bound_forward, _marker.filter(|_| !recalled)) {
                        (Some(bound), _) => {
                            forward::persist(&tx, m, &ForwardMarker::Parsed(bound.reference))?
                        }
                        (_, Some(marker)) => forward::persist(&tx, m, marker)?,
                        _ => false,
                    }
                };
            #[cfg(not(feature = "messaging"))]
            let forward_enriched = false;
            let quote_enriched = message_reply::persist(&tx, m, quote)?;
            #[cfg(feature = "messaging")]
            let early_media_recall = if (m.sender == account
                && media.is_some_and(|media| {
                    matches!(media.kind(), MediaKind::Photo | MediaKind::File)
                }))
                || photo_forward::recall_source(&tx, m, m.source_client_id.as_deref())?
                || file_forward::recall_source(&tx, m, m.source_client_id.as_deref())?
            {
                recall::materialize_pending_media(&tx, m)?
            } else {
                None
            };
            #[cfg(feature = "messaging")]
            if let Some(change) = early_media_recall {
                if let Some(recalled) = &change.message {
                    *m = recalled.clone();
                }
                early_media_recalls.insert(m.thread_id.clone());
                changes.retain(|pending| {
                    pending.message.is_some()
                        || pending.thread_id != change.thread_id
                        || pending.message_id != change.message_id
                        || pending.actor_id != change.actor_id
                });
                changes.push(change);
            }
            #[cfg(feature = "messaging")]
            if !m.recalled
                && has_pending_reactions
                && (m.source_client_id.is_some()
                    || previous_reply.source_client_id.is_some()
                    || m.reply_blocked)
                && reactions::reconcile_pending(&tx, account, &m.thread_id, &m.id)?
            {
                changed_reactions.insert(m.thread_id.clone());
            }
            let reply_enriched = quote_enriched
                || (m.source_client_id.is_some()
                    && m.source_client_id != previous_reply.source_client_id)
                || (m.quote.is_some() && m.quote != previous_reply.quote)
                || (m.reply_blocked && !previous_reply.reply_blocked);
            if adjusted > 0 {
                tx.execute("UPDATE conversations SET last_message_at_ms=(SELECT MAX(sent_at_ms) FROM messages WHERE account_id=?1 AND thread_id=?2) WHERE account_id=?1 AND thread_id=?2",params![account,m.thread_id])?;
            }
            if inserted > 0
                || adjusted > 0
                || sticker_enriched
                || media_enriched
                || reply_enriched
                || forward_enriched
                || expiry.is_some()
            {
                let c = tx.query_row(
                    CONVERSATION_SQL,
                    params![account, m.thread_id, MAX_PREVIEW_CHARS as i64],
                    conversation_row,
                )?;
                let mut hydrated = m.clone();
                hydrated.media = message_media::projection(&tx, m)?;
                message_reply::hydrate(&tx, &mut hydrated)?;
                result.push((hydrated, c));
            }
        }
        #[cfg(feature = "messaging")]
        for (message, conversation) in &mut result {
            if early_media_recalls.contains(&message.thread_id) {
                // A sibling may have been projected before the typed media
                // supplied the evidence needed to confirm its early recall.
                message_reply::hydrate(&tx, message)?;
                *conversation = tx.query_row(
                    CONVERSATION_SQL,
                    params![account, message.thread_id, MAX_PREVIEW_CHARS as i64],
                    conversation_row,
                )?;
            }
        }
        #[cfg(feature = "messaging")]
        if let Some((notices, changed)) = extras.reactions {
            changed_reactions.extend(reactions::apply(&tx, account, notices)?);
            *changed = changed_reactions;
        }
        if let Some((queue, id)) = cursor {
            advance_receive_cursor(&tx, account, queue, id)?;
        }
        #[cfg(feature = "messaging")]
        if delete_output.is_some() {
            delete_for_me::refresh_changes(&tx, account, &mut deleted_changes)?;
        }
        tx.commit()?;
        #[cfg(feature = "messaging")]
        if let Some(result) = delete_output {
            result.extend(deleted_changes);
        }
        Ok((result, unread, changes))
    }

    /// Explicit bounded worker-side access; pages never load full rich payloads.
    pub fn message_info(
        &self,
        account: &str,
        thread: &str,
        id: &str,
    ) -> Result<Option<InfoMessageContent>> {
        validate_id(account).map_err(|_| FailureReason::Validation)?;
        validate_id(thread).map_err(|_| FailureReason::Validation)?;
        if !self.live_thread_visible(account, thread)? {
            return Ok(None);
        }
        validate_id(id).map_err(|_| FailureReason::Validation)?;
        if expiration::exists(&self.conn, account, thread, id)? {
            return Ok(None);
        }
        message_info::load(&self.conn, account, thread, id)
    }

    /// Full private content is fetched explicitly by the SQLite owner; normal
    /// history snapshots only hydrate its bounded presentation projection.
    pub fn message_media(
        &self,
        account: &str,
        thread: &str,
        id: &str,
    ) -> Result<Option<MediaMessageContent>> {
        validate_id(account).map_err(|_| FailureReason::Validation)?;
        validate_id(thread).map_err(|_| FailureReason::Validation)?;
        if !self.live_thread_visible(account, thread)? {
            return Ok(None);
        }
        validate_id(id).map_err(|_| FailureReason::Validation)?;
        if expiration::exists(&self.conn, account, thread, id)? {
            return Ok(None);
        }
        message_media::load(&self.conn, account, thread, id)
    }
    /// Rehydrate only the caller's bounded displayed IDs. Missing rows never
    /// imply deletion; no chronological page or private raw sidecar is loaded.
    pub fn refresh_messages(
        &self,
        account: &str,
        thread: &str,
        message_ids: &[String],
    ) -> Result<Vec<Message>> {
        validate_id(account).map_err(|_| FailureReason::Validation)?;
        validate_id(thread).map_err(|_| FailureReason::Validation)?;
        if !self.live_thread_visible(account, thread)? {
            return Ok(Vec::new());
        }
        if message_ids.len() > MAX_REFRESH_MESSAGES {
            bail!(FailureReason::Validation);
        }
        let mut unique = std::collections::HashSet::with_capacity(message_ids.len());
        for id in message_ids {
            validate_id(id).map_err(|_| FailureReason::Validation)?;
            if !unique.insert(id) {
                bail!(FailureReason::Validation);
            }
        }
        let mut statement=self.conn.prepare_cached("SELECT m.account_id,m.thread_id,m.message_id,m.sender,m.body,m.sent_at_ms,
            CASE WHEN length(CAST(content.metadata AS BLOB))<=256 THEN content.metadata ELSE NULL END FROM messages m
            LEFT JOIN message_content content ON content.account_id=m.account_id AND content.thread_id=m.thread_id AND content.message_id=m.message_id
            WHERE m.account_id=?1 AND m.thread_id=?2 AND m.message_id=?3
            AND NOT EXISTS(SELECT 1 FROM message_expirations e WHERE e.account_id=m.account_id AND e.thread_id=m.thread_id
                    AND e.message_id=m.message_id AND (e.purged=1 OR e.deadline_ms<=CAST(unixepoch('subsec')*1000 AS INTEGER)))")?;
        let mut result = Vec::with_capacity(message_ids.len());
        for id in message_ids {
            let message = statement
                .query_row(params![account, thread, id], |row| {
                    Ok(Message {
                        expires_at_ms: None,
                        mentions: Vec::new(),
                        reply_blocked: false,
                        recalled: false,
                        source_client_id: None,
                        quote: None,
                        account_id: row.get(0)?,
                        thread_id: row.get(1)?,
                        id: row.get(2)?,
                        sender: row.get(3)?,
                        text: row.get(4)?,
                        sent_at_ms: row.get(5)?,
                        sticker: message_content::decode(row.get(6)?),
                        media: None,
                    })
                })
                .optional()?;
            if let Some(mut message) = message {
                message.media = message_media::projection(&self.conn, &message)?;
                message_reply::hydrate(&self.conn, &mut message)?;
                message
                    .validate()
                    .map_err(|_| FailureReason::ConflictingMetadata)?;
                result.push(message);
            }
        }
        Ok(result)
    }

    pub fn receive_cursor(&self, account: &str, queue: &str) -> Result<String> {
        validate_id(account)?;
        validate_id(queue)?;
        Ok(self
            .conn
            .query_row(
                "SELECT last_id FROM receive_cursors WHERE account_id=?1 AND queue=?2",
                params![account, queue],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_else(|| "1".into()))
    }

    #[cfg(feature = "messaging")]
    pub(crate) fn upload_conversation(&self, account: &str, thread: &str) -> Result<Conversation> {
        validate_id(account)?;
        validate_id(thread)?;
        if !self.live_thread_visible(account, thread)? {
            bail!(FailureReason::Validation);
        }
        Ok(self.conn.query_row(
            CONVERSATION_SQL,
            params![account, thread, MAX_PREVIEW_CHARS as i64],
            conversation_row,
        )?)
    }

    pub fn open_conversation(
        &self,
        account: &str,
        thread: &str,
        title: &str,
    ) -> Result<Conversation> {
        validate_id(account)?;
        validate_id(thread)?;
        if !self.live_thread_visible(account, thread)? {
            bail!(FailureReason::Validation);
        }
        if title.is_empty() || title.len() > 512 {
            bail!("Invalid conversation title");
        }
        self.conn.execute("INSERT INTO conversations(account_id,thread_id,title,last_message_at_ms) VALUES(?1,?2,?3,0) ON CONFLICT(account_id,thread_id) DO NOTHING",params![account,thread,title])?;
        Ok(self.conn.query_row(
            CONVERSATION_SQL,
            params![account, thread, MAX_PREVIEW_CHARS as i64],
            conversation_row,
        )?)
    }
    pub fn set_title(&self, account: &str, thread: &str, title: &str) -> Result<()> {
        validate_id(account)?;
        validate_id(thread)?;
        if title.is_empty() || title.len() > 512 {
            bail!("Invalid conversation title");
        }
        self.conn.execute("INSERT INTO conversations(account_id,thread_id,title,last_message_at_ms) VALUES (?1,?2,?3,0)
            ON CONFLICT(account_id,thread_id) DO UPDATE SET title=excluded.title", params![account,thread,title])?;
        Ok(())
    }

    /// Newest page first in SQL, then reversed for chronological display. Cursor excludes its row.
    pub fn page(
        &self,
        account: &str,
        thread: &str,
        before: Option<&Cursor>,
        limit: usize,
    ) -> Result<Vec<Message>> {
        validate_id(account)?;
        validate_id(thread)?;
        if !self.live_thread_visible(account, thread)? {
            return Ok(Vec::new());
        }
        if limit == 0 || limit > MAX_PAGE_SIZE {
            bail!("Page size must be 1–{MAX_PAGE_SIZE}");
        }
        if let Some(cursor) = before {
            validate_id(&cursor.id)?;
        }
        let row = |r: &rusqlite::Row<'_>| {
            Ok(Message {
                expires_at_ms: None,
                mentions: Vec::new(),
                reply_blocked: false,
                recalled: false,
                source_client_id: None,
                quote: None,
                account_id: r.get(0)?,
                thread_id: r.get(1)?,
                id: r.get(2)?,
                sender: r.get(3)?,
                text: r.get(4)?,
                sticker: message_content::decode(r.get(6)?),
                media: None,
                sent_at_ms: r.get(5)?,
            })
        };
        let mut result: Vec<Message> = if let Some(cursor) = before {
            let mut stmt = self.conn.prepare_cached(CURSOR_PAGE_SQL)?;
            let mapped = stmt.query_map(
                params![account, thread, cursor.sent_at_ms, cursor.id, limit as i64],
                row,
            )?;
            mapped.collect::<rusqlite::Result<_>>()?
        } else {
            let mut stmt = self.conn.prepare_cached("SELECT m.account_id,m.thread_id,m.message_id,m.sender,m.body,m.sent_at_ms,
                CASE WHEN length(CAST(content.metadata AS BLOB))<=256 THEN content.metadata ELSE NULL END FROM messages m
                LEFT JOIN message_content content ON content.account_id=m.account_id AND content.thread_id=m.thread_id AND content.message_id=m.message_id
                WHERE m.account_id=?1 AND m.thread_id=?2
                AND NOT EXISTS(SELECT 1 FROM message_expirations e WHERE e.account_id=m.account_id AND e.thread_id=m.thread_id
                    AND e.message_id=m.message_id AND (e.purged=1 OR e.deadline_ms<=CAST(unixepoch('subsec')*1000 AS INTEGER)))
                ORDER BY m.sent_at_ms DESC,m.message_id DESC LIMIT ?3")?;
            let mapped = stmt.query_map(params![account, thread, limit as i64], row)?;
            mapped.collect::<rusqlite::Result<_>>()?
        };
        for message in &mut result {
            message.media = message_media::projection(&self.conn, message)?;
            message_reply::hydrate(&self.conn, message)?;
            message
                .validate()
                .map_err(|_| FailureReason::ConflictingMetadata)?;
        }
        result.reverse();
        Ok(result)
    }

    /// Marks received messages as list-silent (see `domain::system::list_silent`): their conversation's list
    /// position and preview are recomputed without them, and a conversation that has nothing else is left out of
    /// the list. Returns each touched conversation as the list now sees it.
    pub fn mark_list_silent(
        &mut self,
        account: &str,
        messages: &[(String, String)],
    ) -> Result<Vec<Conversation>> {
        validate_id(account)?;
        if messages.len() > MAX_PAGE_SIZE {
            bail!(FailureReason::Validation);
        }
        let tx = self.conn.transaction()?;
        let mut threads = std::collections::BTreeSet::new();
        for (thread, id) in messages {
            validate_id(thread)?;
            validate_id(id)?;
            tx.execute(
                "DELETE FROM message_unread WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",
                params![account, thread, id],
            )?;
            tx.execute("DELETE FROM read_receipt_outbox WHERE account_id=?1 AND thread_id=?2 AND message_id=?3", params![account, thread, id])?;
            if tx.execute(
                "INSERT OR IGNORE INTO list_silent_messages(account_id,thread_id,message_id)
                    SELECT account_id,thread_id,message_id FROM messages WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",
                params![account, thread, id],
            )? > 0
            {
                threads.insert(thread.clone());
            }
        }
        let mut result = Vec::with_capacity(threads.len());
        for thread in threads {
            tx.execute(
                "UPDATE conversations SET last_message_at_ms=COALESCE((SELECT MAX(m.sent_at_ms) FROM messages m
                    WHERE m.account_id=?1 AND m.thread_id=?2
                    AND NOT EXISTS(SELECT 1 FROM list_silent_messages q WHERE q.account_id=m.account_id AND q.thread_id=m.thread_id AND q.message_id=m.message_id)),0)
                    WHERE account_id=?1 AND thread_id=?2",
                params![account, thread],
            )?;
            result.push(tx.query_row(
                CONVERSATION_SQL,
                params![account, thread, MAX_PREVIEW_CHARS as i64],
                conversation_row,
            )?);
        }
        tx.commit()?;
        Ok(result)
    }

    pub fn conversations(&self, account: &str, limit: usize) -> Result<Vec<Conversation>> {
        validate_id(account)?;
        if limit == 0 || limit > MAX_PAGE_SIZE {
            bail!("Invalid conversation page size");
        }
        let mut stmt = self.conn.prepare_cached(CONVERSATIONS_SQL)?;
        let rows = stmt.query_map(
            params![account, limit as i64, MAX_PREVIEW_CHARS as i64],
            conversation_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Lists peers whose conversation is end-to-end encrypted (command 563) so they are not missing
    /// from the conversation list, though their messages cannot be read here yet. Creates only an
    /// empty conversation row (title from the directory when known) and a marker the list query turns
    /// into a preview; an existing conversation and its messages are never changed. Returns how many
    /// were newly marked.
    pub fn record_encrypted_threads(&mut self, account: &str, peers: &[String]) -> Result<usize> {
        validate_id(account)?;
        if peers.len() > 5000 {
            bail!("Too many encrypted conversations");
        }
        let tx = self.conn.transaction()?;
        let mut added = 0;
        for peer in peers {
            if peer.is_empty()
                || peer.len() > 24
                || peer.starts_with('0')
                || !peer.bytes().all(|b| b.is_ascii_digit())
            {
                continue;
            }
            let thread = format!("d:{peer}");
            added += tx.execute(
                "INSERT INTO e2ee_threads(account_id,thread_id) VALUES(?1,?2) ON CONFLICT DO NOTHING",
                params![account, thread],
            )?;
            tx.execute(
                "INSERT INTO conversations(account_id,thread_id,title,last_message_at_ms)
                 VALUES(?1,?2,COALESCE((SELECT display_name FROM directory_entries WHERE account_id=?1 AND thread_id=?2),?3),0)
                 ON CONFLICT DO NOTHING",
                params![account, thread, peer],
            )?;
        }
        tx.commit()?;
        Ok(added)
    }

    pub fn delete(&mut self, account: &str, thread: &str, id: &str) -> Result<bool> {
        validate_id(account)?;
        validate_id(thread)?;
        validate_id(id)?;
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "DELETE FROM messages WHERE account_id=?1 AND thread_id=?2 AND message_id=?3",
            params![account, thread, id],
        )?;
        tx.execute("UPDATE conversations SET last_message_at_ms=COALESCE((SELECT MAX(sent_at_ms) FROM messages
            WHERE account_id=?1 AND thread_id=?2),0) WHERE account_id=?1 AND thread_id=?2",params![account,thread])?;
        tx.commit()?;
        Ok(changed > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schema_34_and_35_upgrades_preserve_file_ledgers_without_backfilling_source_proof() {
        fn rows(conn: &Connection, table: &str) -> Vec<Vec<rusqlite::types::Value>> {
            let mut statement = conn
                .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))
                .unwrap();
            let columns = statement.column_count();
            statement
                .query_map([], |row| (0..columns).map(|i| row.get(i)).collect())
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        }
        for previous_version in [34, 35] {
            let mut store = MessageStore::in_memory().unwrap();
            store
                .insert_with_conversation(&m("11", "d:22", "9001", 1700000000123))
                .unwrap();
            store.conn.execute("INSERT INTO file_forward_sources VALUES ('11','d:22','9001',NULL,0,'old-ineligible-fingerprint')", []).unwrap();
            // Opaque persisted bytes must survive the format barrier, including
            // uncertain and acknowledged deliveries; initialization cannot resend.
            for (client, state, server) in [
                ("7001", "unknown", None),
                ("7002", "acknowledged", Some("9902")),
                ("7003", "accepted", Some("9903")),
            ] {
                store.conn.execute("INSERT INTO file_forward_outbox(account_id,client_id,thread_id,source_thread_id,source_message_id,source_fingerprint,reference,created_at_ms,state,parameters,parameters_hash,file_id,media_metadata,server_id,server_ts) VALUES ('11',?1,'d:33','d:22','9001','old-fingerprint','{}',1700000000123,?2,?3,zeroblob(32),'old-upload-id','{}',?4,1700000000999)", params![client,state,b"old intent bytes".as_slice(),server]).unwrap();
            }
            store
                .conn
                .pragma_update(None, "user_version", previous_version)
                .unwrap();
            let history = store.page("11", "d:22", None, 10).unwrap();
            let sources = rows(&store.conn, "file_forward_sources");
            let outbox = rows(&store.conn, "file_forward_outbox");
            let store = MessageStore::initialize(store.conn).unwrap();
            assert_eq!(
                store
                    .conn
                    .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                    .unwrap(),
                SCHEMA_VERSION
            );
            assert_eq!(store.page("11", "d:22", None, 10).unwrap(), history);
            assert_eq!(rows(&store.conn, "file_forward_sources"), sources);
            assert_eq!(rows(&store.conn, "file_forward_outbox"), outbox);
            store
                .conn
                .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                .unwrap();
            assert!(MessageStore::initialize(store.conn).is_err());
        }
    }

    fn m(account: &str, thread: &str, id: &str, ts: i64) -> Message {
        Message {
            expires_at_ms: None,
            mentions: Vec::new(),
            reply_blocked: false,
            recalled: false,
            source_client_id: None,
            quote: None,
            account_id: account.into(),
            thread_id: thread.into(),
            id: id.into(),
            sender: "A".into(),
            text: format!("Message {id}"),
            sticker: None,
            media: None,
            sent_at_ms: ts,
        }
    }
    #[test]
    fn encrypted_threads_appear_as_empty_locked_conversations_without_touching_existing_ones() {
        let mut store = MessageStore::in_memory().unwrap();
        // An existing conversation with a message keeps its own preview, whatever the E2EE list says.
        store
            .insert_with_conversation(&m("11", "d:200", "1", 5))
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO directory_entries(account_id,thread_id,remote_id,is_group,display_name,search_name,observed_at_ms) VALUES('11','d:100','100',0,'Bạn thân','ban than',1)",
                [],
            )
            .unwrap();
        let peers: Vec<String> = ["100", "200", "300", "0123", "12x", ""]
            .iter()
            .map(|p| p.to_string())
            .collect();
        // 100 and 300 are new; 200 already exists; the three malformed ids are skipped.
        assert_eq!(store.record_encrypted_threads("11", &peers).unwrap(), 3);
        let list = store.conversations("11", 20).unwrap();
        let by_id = |id: &str| list.iter().find(|c| c.id == id).unwrap();
        assert_eq!(by_id("d:100").title, "Bạn thân");
        assert_eq!(
            by_id("d:100").last_text,
            "[Cuộc trò chuyện mã hóa đầu cuối]"
        );
        assert_eq!(by_id("d:300").title, "300");
        assert_eq!(by_id("d:300").last_message_at_ms, 0);
        assert_eq!(by_id("d:200").last_text, "Message 1");
        assert_eq!(list.len(), 3);
        // Idempotent, and another account is unaffected.
        assert_eq!(store.record_encrypted_threads("11", &peers).unwrap(), 0);
        assert!(store.conversations("12", 20).unwrap().is_empty());
        // Once a message arrives the real preview replaces the placeholder.
        store
            .insert_with_conversation(&m("11", "d:100", "9", 50))
            .unwrap();
        assert_eq!(
            store
                .conversations("11", 20)
                .unwrap()
                .iter()
                .find(|c| c.id == "d:100")
                .unwrap()
                .last_text,
            "Message 9"
        );
        assert!(store
            .record_encrypted_threads("11", &vec!["1".to_string(); 5001])
            .is_err());
    }
    #[test]
    fn deep_page_query_seeks_composite_range_without_temporary_sort() {
        let store = MessageStore::in_memory().unwrap();
        let mut statement = store
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {CURSOR_PAGE_SQL}"))
            .unwrap();
        let plan: Vec<String> = statement
            .query_map(params!["a", "t", 10, "m", 50], |r| r.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let plan = plan.join(" ");
        assert!(plan.contains("SEARCH m USING INDEX message_page"), "{plan}");
        assert!(plan.contains("(sent_at_ms,message_id)<(?,?)"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }
    #[test]
    fn conversation_preview_seeks_latest_indexed_row_without_history_scan() {
        let store = MessageStore::in_memory().unwrap();
        let mut statement = store
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {CONVERSATIONS_SQL}"))
            .unwrap();
        let plan: Vec<String> = statement
            .query_map(params!["a", 50, MAX_PREVIEW_CHARS as i64], |r| r.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let plan = plan.join(" ");
        assert!(
            plan.contains("SEARCH c USING INDEX conversation_recent"),
            "{plan}"
        );
        assert!(
            plan.contains("SEARCH recent USING COVERING INDEX message_page"),
            "{plan}"
        );
        assert!(
            plan.contains("SEARCH m USING INTEGER PRIMARY KEY"),
            "{plan}"
        );
        assert!(!plan.contains("SCAN "), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }
    #[test]
    fn conversation_preview_uses_actual_tie_order_unicode_and_account_scope() {
        let mut store = MessageStore::in_memory().unwrap();
        let mut latest = m("a", "t", "z", 10);
        latest.text = "ế🦀".repeat(MAX_PREVIEW_CHARS);
        latest.sender = "Bạn An".into();
        store
            .insert_batch(&[m("a", "t", "a", 10), latest.clone(), m("b", "t", "z", 20)])
            .unwrap();
        store.set_title("a", "empty", "Empty").unwrap();
        let threads = store.conversations("a", 10).unwrap();
        assert_eq!(
            threads[0].last_text,
            latest
                .text
                .chars()
                .take(MAX_PREVIEW_CHARS)
                .collect::<String>()
        );
        assert_eq!(threads[0].last_sender, "Bạn An");
        assert_eq!(threads[0].last_text.chars().count(), MAX_PREVIEW_CHARS);
        assert!(threads[1].last_text.is_empty());
        assert!(threads[1].last_sender.is_empty());
        store.delete("a", "t", "z").unwrap();
        let threads = store.conversations("a", 10).unwrap();
        assert_eq!(threads[0].last_text, "Message a");
        assert_eq!(threads[0].last_sender, "A");
        assert_eq!(
            store.conversations("b", 10).unwrap()[0].last_message_at_ms,
            20
        );
    }
    #[test]
    fn durable_ack_snapshot_uses_exact_indexed_thread_and_latest_message() {
        let mut store = MessageStore::in_memory().unwrap();
        store
            .insert_batch(&[m("a", "t", "newest", 20), m("b", "t", "other", 30)])
            .unwrap();
        let snapshot = store
            .insert_with_conversation(&m("a", "t", "backfill", 10))
            .unwrap();
        assert_eq!(snapshot.last_text, "Message newest");
        assert_eq!(snapshot.last_message_at_ms, 20);
        let mut stmt = store
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {CONVERSATION_SQL}"))
            .unwrap();
        let plan: Vec<String> = stmt
            .query_map(params!["a", "t", MAX_PREVIEW_CHARS as i64], |r| r.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let plan = plan.join(" ");
        assert!(plan.contains("SEARCH c USING INDEX sqlite_autoindex_conversations_1 (account_id=? AND thread_id=?)"),"{plan}");
        assert!(
            plan.contains("SEARCH recent USING COVERING INDEX message_page"),
            "{plan}"
        );
        assert!(
            !plan.contains("SCAN ") && !plan.contains("TEMP B-TREE"),
            "{plan}"
        );
    }
    #[test]
    fn failed_ack_metadata_read_rolls_back_message_instead_of_committing_failure() {
        let mut store = MessageStore::in_memory().unwrap();
        store.set_title("a", "t", "Original title").unwrap();
        store.conn.execute_batch("CREATE TRIGGER bad_snapshot AFTER INSERT ON messages BEGIN
            UPDATE conversations SET title=X'FF' WHERE account_id=NEW.account_id AND thread_id=NEW.thread_id; END;").unwrap();
        assert!(store
            .insert_with_conversation(&m("a", "t", "not-committed", 10))
            .is_err());
        assert!(store.page("a", "t", None, 10).unwrap().is_empty());
        assert_eq!(
            store.conversations("a", 10).unwrap()[0].title,
            "Original title"
        );
        assert_eq!(
            store.conversations("a", 10).unwrap()[0].last_message_at_ms,
            0
        );
    }
    #[test]
    fn keyset_pages_have_no_gaps_or_duplicates_at_equal_timestamps() {
        let mut s = MessageStore::in_memory().unwrap();
        let messages: Vec<_> = (0..11)
            .map(|i| m("a", "t", &format!("m{i:02}"), 10))
            .collect();
        assert_eq!(s.insert_batch(&messages).unwrap(), 11);
        let mut cursor = None;
        let mut ids = Vec::new();
        loop {
            let page = s.page("a", "t", cursor.as_ref(), 3).unwrap();
            if page.is_empty() {
                break;
            }
            cursor = Some(page[0].cursor());
            ids.extend(page.into_iter().map(|m| m.id));
        }
        ids.sort();
        assert_eq!(
            ids,
            messages.iter().map(|m| m.id.clone()).collect::<Vec<_>>()
        );
    }
    #[test]
    fn dedupe_and_delete_are_scoped_to_account_and_thread() {
        let mut s = MessageStore::in_memory().unwrap();
        let messages = [
            m("a", "t", "same", 10),
            m("b", "t", "same", 10),
            m("a", "other", "same", 10),
            m("a", "t", "next", 10),
        ];
        assert_eq!(s.insert_batch(&messages).unwrap(), 4);
        assert_eq!(s.insert_batch(&messages).unwrap(), 0);
        assert!(s.delete("a", "t", "same").unwrap());
        assert_eq!(s.page("a", "t", None, 10).unwrap().len(), 1);
        assert_eq!(s.page("b", "t", None, 10).unwrap().len(), 1);
        assert_eq!(s.page("a", "other", None, 10).unwrap().len(), 1);
    }
    #[test]
    fn conflicting_replay_rolls_back_entire_batch() {
        let mut s = MessageStore::in_memory().unwrap();
        let existing = m("a", "t", "same", 10);
        s.insert_batch(std::slice::from_ref(&existing)).unwrap();
        let mut conflict = existing;
        conflict.text = "Changed".into();
        assert!(s.insert_batch(&[m("a", "t", "new", 11), conflict]).is_err());
        assert_eq!(s.page("a", "t", None, 10).unwrap().len(), 1);
        assert_eq!(s.conversations("a", 10).unwrap()[0].last_message_at_ms, 10);
    }
    #[test]
    fn newest_page_and_delete_update_conversation_order() {
        let mut s = MessageStore::in_memory().unwrap();
        s.insert_batch(&[m("a", "t", "old", 1), m("a", "t", "new", 20)])
            .unwrap();
        assert_eq!(s.page("a", "t", None, 1).unwrap()[0].id, "new");
        s.delete("a", "t", "new").unwrap();
        assert_eq!(s.conversations("a", 10).unwrap()[0].last_message_at_ms, 1);
        assert!(s.page("a", "t", None, MAX_PAGE_SIZE + 1).is_err());
    }
}

#[cfg(test)]
mod list_silence_tests {
    use super::*;
    fn incoming(thread: &str, id: &str, text: &str, ts: i64) -> Message {
        Message {
            expires_at_ms: None,
            mentions: Vec::new(),
            reply_blocked: false,
            recalled: false,
            source_client_id: None,
            quote: None,
            account_id: "11".into(),
            thread_id: thread.into(),
            id: id.into(),
            sender: "22".into(),
            text: text.into(),
            sticker: None,
            media: None,
            sent_at_ms: ts,
        }
    }
    fn listed(s: &MessageStore) -> Vec<(String, i64, String)> {
        s.conversations("11", 50)
            .unwrap()
            .into_iter()
            .map(|c| (c.id, c.last_message_at_ms, c.last_text))
            .collect()
    }

    #[test]
    fn silent_messages_stay_in_history_but_out_of_the_list() {
        let mut s = MessageStore::in_memory().unwrap();
        s.receive_batch(
            "11",
            &[(incoming("d:22", "1", "Sinh nhật", 50), None)],
            None,
        )
        .unwrap();
        let refreshed = s
            .mark_list_silent("11", &[("d:22".into(), "1".into())])
            .unwrap();
        assert_eq!(refreshed.len(), 1);
        assert_eq!(refreshed[0].last_message_at_ms, 0);
        assert!(
            listed(&s).is_empty(),
            "a birthday card alone creates no entry"
        );
        assert_eq!(s.page("11", "d:22", None, 10).unwrap().len(), 1);
        // A real message lists it; a later silent one neither reorders it nor replaces the preview.
        s.receive_batch("11", &[(incoming("d:22", "2", "Chào", 60), None)], None)
            .unwrap();
        s.receive_batch("11", &[(incoming("d:22", "3", "Thiệp", 70), None)], None)
            .unwrap();
        s.mark_list_silent("11", &[("d:22".into(), "3".into())])
            .unwrap();
        assert_eq!(listed(&s), vec![("d:22".into(), 60, "Chào".into())]);
        // Unknown ids are ignored.
        assert!(s
            .mark_list_silent("11", &[("d:22".into(), "404".into())])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn placeholder_from_an_older_reader_is_upgraded_on_redelivery_but_text_is_otherwise_immutable()
    {
        let mut s = MessageStore::in_memory().unwrap();
        let old = incoming("d:22", "1", "[Tin nhắn chat.gif chưa được hỗ trợ]", 50);
        s.receive_batch("11", &[(old, None)], None).unwrap();
        let new = incoming("d:22", "1", "[GIF]", 50);
        let received = s.receive_batch("11", &[(new.clone(), None)], None).unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(s.page("11", "d:22", None, 10).unwrap(), vec![new.clone()]);
        // Replay of the same text is a no-op; a different text is still a conflict.
        assert!(s
            .receive_batch("11", &[(new, None)], None)
            .unwrap()
            .is_empty());
        assert!(s
            .receive_batch("11", &[(incoming("d:22", "1", "other", 50), None)], None)
            .is_err());
        // Media placeholders are fallbacks by design and never rewritten this way.
        assert!(!upgradable_placeholder(
            "[Tin nhắn chat.photo chưa được hỗ trợ]"
        ));
        assert!(!upgradable_placeholder(
            crate::domain::LEGACY_STICKER_PLACEHOLDER
        ));
        assert!(upgradable_placeholder(
            "[Tin nhắn chat.ecard chưa được hỗ trợ]"
        ));
        assert!(!upgradable_placeholder("hello"));
    }

    #[test]
    fn legacy_cards_and_broadcasts_leave_the_list_once_on_open() {
        let path = std::env::temp_dir().join(format!(
            "zalo-silence-{}.sqlite3",
            crate::domain::local_message_id().unwrap()
        ));
        {
            let mut s = MessageStore::open(&path).unwrap();
            s.receive_batch(
                "11",
                &[
                    (
                        incoming("d:22", "1", "[Tin nhắn chat.ecard chưa được hỗ trợ]", 50),
                        None,
                    ),
                    (incoming("d:33", "2", "Chào", 40), None),
                    (
                        incoming("d:44", "3", "[Tin nhắn chat.ecard chưa được hỗ trợ]", 30),
                        None,
                    ),
                    (incoming("d:44", "4", "Tin thật", 20), None),
                ],
                None,
            )
            .unwrap();
            // Simulate a database from before the marker existed.
            s.conn
                .execute_batch("DELETE FROM store_markers; DELETE FROM list_silent_messages;")
                .unwrap();
            assert_eq!(listed(&s).len(), 3);
        }
        let s = MessageStore::open(&path).unwrap();
        assert_eq!(
            listed(&s),
            vec![
                ("d:33".into(), 40, "Chào".into()),
                ("d:44".into(), 20, "Tin thật".into())
            ]
        );
        assert_eq!(s.page("11", "d:22", None, 10).unwrap().len(), 1);
        drop(s);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }
}

#[cfg(test)]
mod live_storage_tests {
    use super::*;
    fn outgoing(s: &mut MessageStore) -> u64 {
        s.prepare_outgoing("11", "d:22", "hello", 1700000000000)
            .unwrap()
    }
    fn echo(id: &str, ts: i64) -> Message {
        Message {
            expires_at_ms: None,
            mentions: Vec::new(),
            reply_blocked: false,
            recalled: false,
            source_client_id: None,
            quote: None,
            account_id: "11".into(),
            thread_id: "d:22".into(),
            id: id.into(),
            sender: "11".into(),
            text: "hello".into(),
            sticker: None,
            media: None,
            sent_at_ms: ts,
        }
    }
    fn acknowledged_echo(id: &str, ts: i64) -> Message {
        let mut message = echo(id, ts);
        message.source_client_id = Some("1700000000000".into());
        message
    }
    #[test]
    fn client_ids_are_persisted_monotonic_scoped_safe_integers_and_unknown_is_never_replayed() {
        let mut s = MessageStore::in_memory().unwrap();
        let first = outgoing(&mut s);
        assert_eq!(first, 1700000000000);
        s.fail_outgoing("11", first, true).unwrap();
        assert!(s
            .prepare_outgoing("11", "d:22", "hello", 1700000000000)
            .is_err());
        let second = s.prepare_outgoing("11", "d:22", "different", 1).unwrap();
        assert_eq!(second, first + 1);
        assert_eq!(s.prepare_outgoing("33", "d:22", "hello", 1).unwrap(), 1);
        s.recover_outgoing("11").unwrap();
        assert!(s.prepare_outgoing("11", "d:22", "different", 1).is_err());
        assert!(s
            .prepare_outgoing("11", "d:22", "overflow", 9_007_199_254_740_992)
            .is_err());
    }
    #[test]
    fn echo_before_and_after_http_ack_never_duplicates_and_cannot_rebind_server_id() {
        for echo_first in [true, false] {
            let mut s = MessageStore::in_memory().unwrap();
            let id = outgoing(&mut s);
            if echo_first {
                s.receive_batch("11", &[(echo("900", 20), Some(id.to_string()))], None)
                    .unwrap();
            }
            let (m, _) = s.accept_outgoing("11", id, "900", Some(19)).unwrap();
            assert_eq!(m.sent_at_ms, if echo_first { 20 } else { 19 });
            s.receive_batch("11", &[(echo("900", 20), Some(id.to_string()))], None)
                .unwrap();
            assert_eq!(
                s.page("11", "d:22", None, 10).unwrap(),
                vec![acknowledged_echo("900", 20)]
            );
            assert!(s.accept_outgoing("11", id, "901", None).is_err());
            assert!(s
                .receive_batch("11", &[(echo("901", 21), Some(id.to_string()))], None)
                .is_err());
            assert_eq!(s.page("11", "d:22", None, 10).unwrap().len(), 1);
        }
    }
    #[test]
    fn acknowledged_echo_with_missing_or_foreign_client_id_reconciles_server_timestamp() {
        for timestamp in [None, Some(1700000000003)] {
            for client_id in [None, Some("123456789".to_owned())] {
                let mut s = MessageStore::in_memory().unwrap();
                let id = outgoing(&mut s);
                s.record_outgoing_ack("11", id, "900").unwrap();
                s.accept_outgoing("11", id, "900", timestamp).unwrap();
                let received = s
                    .receive_batch(
                        "11",
                        &[(echo("900", 1700000000007), client_id.clone())],
                        Some(("510_0", "100")),
                    )
                    .unwrap();
                assert_eq!(received.len(), 1);
                assert_eq!(received[0].0.sent_at_ms, 1700000000007);
                assert_eq!(received[0].1.last_message_at_ms, 1700000000007);
                assert_eq!(s.receive_cursor("11", "510_0").unwrap(), "100");
                assert!(s
                    .receive_batch(
                        "11",
                        &[(echo("900", 1700000000007), client_id)],
                        Some(("510_0", "101")),
                    )
                    .unwrap()
                    .is_empty());
                assert_eq!(s.page("11", "d:22", None, 10).unwrap().len(), 1);
            }
        }
    }
    #[test]
    fn legacy_acknowledged_boundary_whitespace_echo_is_reconciled_after_restart() {
        let path = std::env::temp_dir().join(format!(
            "zalo-legacy-text-{}-{}.db",
            std::process::id(),
            rand::random::<u64>()
        ));
        Connection::open(&path)
            .unwrap()
            .execute_batch(include_str!(
                "../tests/fixtures/e2ee/released_v4_90b25d5.sql"
            ))
            .unwrap();
        {
            let mut s = MessageStore::open(&path).unwrap();
            let id = s
                .prepare_outgoing("11", "d:22", "  chào \r\n", 1700000000000)
                .unwrap();
            // Exact pre-fix persisted outgoing bytes, including boundary whitespace.
            s.conn
                .execute("UPDATE outgoing SET body=?1", ["  chào \r\n"])
                .unwrap();
            s.record_outgoing_ack("11", id, "900").unwrap();
            s.accept_outgoing("11", id, "900", None).unwrap();
        }
        {
            let mut s = MessageStore::open(&path).unwrap();
            let mut received = echo("900", 1700000000007);
            received.text = "chào".into();
            let result = s
                .receive_batch("11", &[(received.clone(), None)], Some(("510_0", "100")))
                .unwrap();
            assert_eq!(result.len(), 1);
            assert_eq!(
                s.page("11", "d:22", None, 10).unwrap(),
                vec![Message {
                    expires_at_ms: None,
                    source_client_id: Some("1700000000000".into()),
                    ..received.clone()
                }]
            );
            assert_eq!(s.receive_cursor("11", "510_0").unwrap(), "100");
            let body: String = s
                .conn
                .query_row("SELECT body FROM outgoing", [], |row| row.get(0))
                .unwrap();
            assert_eq!(body, "chào");
            assert!(s
                .receive_batch("11", &[(received, None)], Some(("510_0", "101")))
                .unwrap()
                .is_empty());
        }
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn legacy_plain_send_persists_only_the_shared_canonical_body_without_editing_the_draft() {
        let mut s = MessageStore::in_memory().unwrap();
        let draft = "\u{feff} \tchào  bạn\n tốt \r\n".to_owned();
        let id = s
            .prepare_outgoing("11", "d:22", &draft, 1700000000000)
            .unwrap();
        let body: String = s
            .conn
            .query_row("SELECT body FROM outgoing", [], |r| r.get(0))
            .unwrap();
        assert_eq!(body, "chào  bạn\n tốt");
        assert_eq!(draft, "\u{feff} \tchào  bạn\n tốt \r\n");
        s.fail_outgoing("11", id, true).unwrap();
        assert!(s
            .prepare_outgoing("11", "d:22", "chào  bạn\n tốt", 1700000000001)
            .is_err());
    }
    #[test]
    fn released_unresolved_raw_body_blocks_equivalent_new_draft_without_allocating_an_id() {
        for state in ["unknown", "sending", "acknowledged"] {
            let mut s = MessageStore::in_memory().unwrap();
            let id = s.prepare_outgoing("11", "d:22", "chào  bạn", 1000).unwrap();
            let raw = "\u{feff} \tchào  bạn \r\n";
            s.conn
                .execute("UPDATE outgoing SET body=?1,state=?2", params![raw, state])
                .unwrap();
            for draft in ["chào  bạn", raw] {
                assert!(
                    s.prepare_outgoing("11", "d:22", draft, 2000).is_err(),
                    "{state} must not be blindly resent"
                );
            }
            let stored:(String,String,i64)=s.conn.query_row("SELECT body,state,(SELECT last_id FROM outgoing_counters WHERE account_id='11') FROM outgoing WHERE account_id='11' AND client_id=?1",[id.to_string()],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).unwrap();
            assert_eq!(stored, (raw.into(), state.into(), 1000));
            let count: i64 = s
                .conn
                .query_row("SELECT count(*) FROM outgoing", [], |row| row.get(0))
                .unwrap();
            assert_eq!(count, 1);
            // Boundary equivalence does not collapse meaningful internal spaces.
            assert!(s.prepare_outgoing("11", "d:22", "chào bạn", 2000).is_ok());
        }
    }
    #[test]
    fn legacy_boundary_repair_is_atomic_and_never_relaxes_noncanonical_or_unbound_content() {
        for variant in 0..9 {
            let mut s = MessageStore::in_memory().unwrap();
            let id = s
                .prepare_outgoing("11", "d:22", "hello", 1700000000000)
                .unwrap();
            let old = " \u{feff}chào  bạn\n tốt\t ";
            s.conn
                .execute("UPDATE outgoing SET body=?1", [old])
                .unwrap();
            if variant != 6 {
                s.record_outgoing_ack("11", id, "900").unwrap();
                s.accept_outgoing("11", id, "900", Some(19)).unwrap();
            }
            s.receive_batch("11", &[], Some(("510_0", "100"))).unwrap();
            let mut incoming = echo("900", 20);
            incoming.text = "chào  bạn\n tốt".into();
            let mut client = None;
            match variant {
                0=>s.conn.execute_batch("CREATE TRIGGER reject_legacy_cursor BEFORE UPDATE ON receive_cursors BEGIN SELECT RAISE(ABORT,'synthetic cursor failure'); END;").unwrap(),
                1=>incoming.text="chào bạn\n tốt".into(),
                2=>incoming.text="cha\u{0300}o  bạn\n tốt".into(),
                3=>{incoming.thread_id="d:33".into();client=Some(id.to_string());},
                4=>incoming.sender="22".into(),
                5=>{incoming.text=crate::domain::LEGACY_STICKER_PLACEHOLDER.into();incoming.sticker=Some(crate::domain::StickerDescriptor{sticker_id:1,category_id:0,sticker_type:7});},
                6=>client=Some(id.to_string()),
                7=>{s.conn.execute("UPDATE messages SET body='unrelated stored content'",[]).unwrap();},
                _=>{s.conn.execute("INSERT INTO message_content(account_id,thread_id,message_id,kind,metadata) VALUES('11','d:22','900','sticker','{}')",[]).unwrap();},
            }
            let error = s
                .receive_batch("11", &[(incoming.clone(), client)], Some(("510_0", "101")))
                .unwrap_err();
            let expected = match variant {
                0 => FailureReason::Sqlite,
                4 | 5 | 7 => FailureReason::ConflictingMessage,
                8 => FailureReason::ConflictingMetadata,
                _ => FailureReason::OutgoingMismatch,
            };
            assert_eq!(classify_failure(&error), expected, "variant {variant}");
            if expected == FailureReason::OutgoingMismatch {
                let mask = error
                    .downcast_ref::<OutgoingMismatchFields>()
                    .unwrap()
                    .mask();
                assert!((1..=7).contains(&mask));
                if variant == 3 {
                    assert_eq!(mask, 1);
                }
            }
            let body: String = s
                .conn
                .query_row("SELECT body FROM outgoing", [], |r| r.get(0))
                .unwrap();
            assert_eq!(body, old);
            assert_eq!(s.receive_cursor("11", "510_0").unwrap(), "100");
            if variant == 0 {
                assert_eq!(s.page("11", "d:22", None, 10).unwrap()[0].text, old);
                s.conn
                    .execute_batch("DROP TRIGGER reject_legacy_cursor")
                    .unwrap();
                s.receive_batch("11", &[(incoming, None)], Some(("510_0", "101")))
                    .unwrap();
                assert_eq!(
                    s.page("11", "d:22", None, 10).unwrap()[0].text,
                    "chào  bạn\n tốt"
                );
            }
        }
    }
    #[test]
    fn acknowledged_echo_fallback_survives_restart_and_echo_before_ack() {
        let path = std::env::temp_dir().join(format!(
            "zalo-ack-echo-{}-{}.db",
            std::process::id(),
            rand::random::<u64>()
        ));
        {
            let mut s = MessageStore::open(&path).unwrap();
            let id = outgoing(&mut s);
            s.record_outgoing_ack("11", id, "900").unwrap();
            s.accept_outgoing("11", id, "900", None).unwrap();
        }
        {
            let mut s = MessageStore::open(&path).unwrap();
            s.recover_outgoing("11").unwrap();
            s.receive_batch("11", &[(echo("900", 20), None)], Some(("510_0", "100")))
                .unwrap();
            assert_eq!(
                s.page("11", "d:22", None, 10).unwrap(),
                vec![acknowledged_echo("900", 20)]
            );
            assert!(s
                .receive_batch(
                    "11",
                    &[(echo("900", 20), Some("foreign".into()))],
                    Some(("510_0", "101"))
                )
                .unwrap()
                .is_empty());
        }
        std::fs::remove_file(path).unwrap();
        let mut s = MessageStore::in_memory().unwrap();
        let id = outgoing(&mut s);
        s.receive_batch("11", &[(echo("900", 20), Some("foreign".into()))], None)
            .unwrap();
        s.record_outgoing_ack("11", id, "900").unwrap();
        s.accept_outgoing("11", id, "900", Some(19)).unwrap();
        assert_eq!(
            s.page("11", "d:22", None, 10).unwrap(),
            vec![acknowledged_echo("900", 20)]
        );
    }
    #[test]
    fn echo_fallback_cannot_retime_arbitrary_rows_or_override_conflicting_client_binding() {
        for variant in 0..5 {
            let mut s = MessageStore::in_memory().unwrap();
            let id = outgoing(&mut s);
            s.record_outgoing_ack("11", id, "900").unwrap();
            s.accept_outgoing("11", id, "900", Some(19)).unwrap();
            s.receive_batch("11", &[], Some(("510_0", "100"))).unwrap();
            let mut incoming = echo("900", 20);
            let mut client = None;
            let expected = match variant {
                0 => {
                    incoming.text = "different body".into();
                    FailureReason::OutgoingMismatch
                }
                1 => {
                    incoming.sender = "22".into();
                    FailureReason::ConflictingMessage
                }
                2 => {
                    incoming.thread_id = "d:33".into();
                    let mut old = incoming.clone();
                    old.sent_at_ms = 19;
                    s.insert_batch(&[old]).unwrap();
                    FailureReason::ConflictingMessage
                }
                3 => {
                    incoming.id = "901".into();
                    client = Some(id.to_string());
                    FailureReason::ConflictingEcho
                }
                _ => {
                    let second = s.prepare_outgoing("11", "d:33", "different", 1).unwrap();
                    client = Some(second.to_string());
                    FailureReason::ConflictingEcho
                }
            };
            let mut fresh = echo("new", 21);
            fresh.sender = "22".into();
            let error = s
                .receive_batch(
                    "11",
                    &[(fresh, None), (incoming, client)],
                    Some(("510_0", "200")),
                )
                .unwrap_err();
            assert_eq!(classify_failure(&error), expected);
            assert_eq!(s.receive_cursor("11", "510_0").unwrap(), "100");
            assert_eq!(
                s.page("11", "d:22", None, 10).unwrap(),
                vec![acknowledged_echo("900", 19)]
            );
            let state: String = s
                .conn
                .query_row(
                    "SELECT state FROM outgoing WHERE account_id='11' AND client_id=?1",
                    [id.to_string()],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(state, "accepted");
        }
    }
    #[test]
    fn server_id_binding_is_unique_per_thread_and_ambiguous_legacy_binding_is_rejected() {
        let mut s = MessageStore::in_memory().unwrap();
        let first = outgoing(&mut s);
        s.record_outgoing_ack("11", first, "900").unwrap();
        s.accept_outgoing("11", first, "900", Some(19)).unwrap();
        let second = s.prepare_outgoing("11", "d:22", "hello", 1).unwrap();
        assert_eq!(
            classify_failure(&s.record_outgoing_ack("11", second, "900").unwrap_err()),
            FailureReason::ConflictingEcho
        );
        assert_eq!(
            classify_failure(
                &s.accept_outgoing("11", second, "900", Some(19))
                    .unwrap_err()
            ),
            FailureReason::ConflictingEcho
        );
        s.conn
            .execute(
                "UPDATE outgoing SET server_id='900' WHERE client_id=?1",
                [second.to_string()],
            )
            .unwrap();
        let error = s
            .receive_batch("11", &[(echo("900", 20), None)], Some(("510_0", "100")))
            .unwrap_err();
        assert_eq!(classify_failure(&error), FailureReason::ConflictingEcho);
        assert_eq!(
            s.page("11", "d:22", None, 10).unwrap(),
            vec![acknowledged_echo("900", 19)]
        );
        assert_eq!(s.receive_cursor("11", "510_0").unwrap(), "1");
        let third = s.prepare_outgoing("11", "d:33", "other thread", 1).unwrap();
        s.record_outgoing_ack("11", third, "900").unwrap();
        s.accept_outgoing("11", third, "900", Some(20)).unwrap();
        assert_eq!(
            s.page("11", "d:33", None, 10).unwrap()[0].text,
            "other thread"
        );
    }
    #[test]
    fn typed_storage_classification_never_requires_driver_or_payload_strings() {
        let error = anyhow::Error::new(FailureReason::ConflictingEcho)
            .context("private context is not a diagnostic field");
        assert_eq!(classify_failure(&error), FailureReason::ConflictingEcho);
        let s = MessageStore::in_memory().unwrap();
        let error: anyhow::Error = s
            .conn
            .execute_batch("SELECT private_fixture_secret FROM absent_fixture_table")
            .unwrap_err()
            .into();
        assert_eq!(classify_failure(&error), FailureReason::Sqlite);
        assert_eq!(
            classify_failure(&error).to_string(),
            "Database operation failed"
        );
    }
    #[test]
    fn echo_timestamp_reconciliation_and_outbox_state_roll_back_if_cursor_commit_fails() {
        let mut s = MessageStore::in_memory().unwrap();
        let id = outgoing(&mut s);
        s.record_outgoing_ack("11", id, "900").unwrap();
        s.accept_outgoing("11", id, "900", Some(19)).unwrap();
        s.receive_batch("11", &[], Some(("510_0", "100"))).unwrap();
        s.conn.execute_batch("UPDATE outgoing SET state='acknowledged'; CREATE TRIGGER reject_echo_cursor BEFORE UPDATE ON receive_cursors BEGIN SELECT RAISE(ABORT,'synthetic cursor failure'); END;").unwrap();
        let error = s
            .receive_batch("11", &[(echo("900", 20), None)], Some(("510_0", "101")))
            .unwrap_err();
        assert_eq!(classify_failure(&error), FailureReason::Sqlite);
        assert_eq!(
            s.page("11", "d:22", None, 10).unwrap(),
            vec![acknowledged_echo("900", 19)]
        );
        assert_eq!(s.receive_cursor("11", "510_0").unwrap(), "100");
        assert_eq!(s.conversations("11", 10).unwrap()[0].last_message_at_ms, 19);
        let state: String = s
            .conn
            .query_row(
                "SELECT state FROM outgoing WHERE account_id='11'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "acknowledged");
        s.conn
            .execute_batch("DROP TRIGGER reject_echo_cursor")
            .unwrap();
        assert_eq!(
            s.receive_batch("11", &[(echo("900", 20), None)], Some(("510_0", "101")))
                .unwrap()
                .len(),
            1
        );
    }
    #[test]
    fn ack_is_kept_when_message_insert_fails_and_reconciliation_never_sends_network() {
        let mut s = MessageStore::in_memory().unwrap();
        let id = outgoing(&mut s);
        s.record_outgoing_ack("11", id, "900").unwrap();
        s.conn.execute_batch("CREATE TRIGGER fail_live BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT,'fixture failure'); END;").unwrap();
        assert!(s.accept_outgoing("11", id, "900", None).is_err());
        let row: (String, String) = s
            .conn
            .query_row(
                "SELECT state,server_id FROM outgoing WHERE account_id='11'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(row, ("acknowledged".into(), "900".into()));
        assert!(s.prepare_outgoing("11", "d:22", "hello", 1).is_err());
        s.conn.execute_batch("DROP TRIGGER fail_live").unwrap();
        s.reconcile_outgoing("11").unwrap();
        assert_eq!(s.page("11", "d:22", None, 10).unwrap().len(), 1);
    }
    #[test]
    fn receive_cursor_is_atomic_account_scoped_and_never_moves_back_on_duplicate_replay() {
        let mut s = MessageStore::in_memory().unwrap();
        let m = echo("900", 20);
        assert_eq!(
            s.receive_batch("11", &[(m.clone(), None)], Some(("510_0", "100")))
                .unwrap()
                .len(),
            1
        );
        assert!(s
            .receive_batch(
                "11",
                &[(
                    Message {
                        expires_at_ms: None,
                        mentions: Vec::new(),
                        reply_blocked: false,
                        recalled: false,
                        source_client_id: None,
                        quote: None,
                        text: "conflict".into(),
                        ..m.clone()
                    },
                    None
                )],
                Some(("510_0", "200"))
            )
            .is_err());
        assert_eq!(s.receive_cursor("11", "510_0").unwrap(), "100");
        assert!(s
            .receive_batch("33", &[(m.clone(), None)], Some(("510_0", "200")))
            .is_err());
        assert_eq!(s.receive_cursor("33", "510_0").unwrap(), "1");
        assert!(s
            .receive_batch("11", &[(m, None)], Some(("510_0", "99")))
            .unwrap()
            .is_empty());
        assert_eq!(s.receive_cursor("11", "510_0").unwrap(), "100");
    }
    #[test]
    fn reopening_target_preserves_title_latest_timestamp_and_preview() {
        let mut s = MessageStore::in_memory().unwrap();
        s.insert_batch(&[echo("900", 20)]).unwrap();
        s.set_title("11", "d:22", "Known friend").unwrap();
        let c = s.open_conversation("11", "d:22", "Zalo ID 22").unwrap();
        assert_eq!(c.title, "Known friend");
        assert_eq!(c.last_message_at_ms, 20);
        assert_eq!(c.last_text, "hello");
    }
}

#[cfg(all(test, feature = "messaging"))]
mod file_plaintext_ack_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn structured_webchat_never_settles_outgoing_and_does_not_hold_the_cursor() {
        let mut store = MessageStore::in_memory().unwrap();
        let client = store
            .prepare_outgoing("11", "d:22", "same projection", 1700000000000)
            .unwrap();
        store.record_outgoing_ack("11", client, "992").unwrap();
        let row = |id: &str, sender: &str, text: &str| Message {
            expires_at_ms: None,
            account_id: "11".into(),
            thread_id: "d:22".into(),
            id: id.into(),
            sender: sender.into(),
            text: text.into(),
            sent_at_ms: 1700000000001,
            quote: None,
            sticker: None,
            media: None,
            source_client_id: None,
            mentions: Vec::new(),
            reply_blocked: true,
            recalled: false,
        };
        let rows = [
            (
                (
                    row("992", "11", "same projection"),
                    Some(client.to_string()),
                    None,
                    None,
                    None,
                ),
                Some(ForwardMarker::StructuredWebchat),
            ),
            (
                (
                    row("993", "22", "independent rich text"),
                    None,
                    None,
                    None,
                    None,
                ),
                Some(ForwardMarker::StructuredWebchat),
            ),
        ];
        for expected_rows in [1, 0] {
            let (published, unread) = store
                .receive_batch_with_forwards(
                    "11",
                    &rows,
                    Some(("510_1", "100")),
                    &[],
                    ReceiveContext::OfflineSync,
                )
                .unwrap();
            assert_eq!(published.len(), expected_rows);
            assert!(unread.is_empty());
        }
        assert_eq!(store.receive_cursor("11", "510_1").unwrap(), "100");
        let page = store.page("11", "d:22", None, 10).unwrap();
        assert_eq!(page, [rows[1].0 .0.clone()]);
        let state: String = store
            .conn
            .query_row(
                "SELECT state FROM outgoing WHERE account_id='11' AND client_id=?1",
                [client.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "acknowledged");
    }

    #[test]
    fn own_file_hint_never_acknowledges_a_plaintext_intent_without_a_typed_file_ledger() {
        for kind in ["share.file", "chat.photo"] {
            for content in [
                json!({"title":"synthetic.txt","href":"https://files.example.test/file","params":{"fileSize":3,"fileExt":"txt"}}),
                json!({"title":"synthetic.txt","href":"https://files.example.test/file","params":{"fileSize":3,"fileExt":"txt","secureKey":"synthetic-key"}}),
                json!({"unknown":{"retained":true},"params":{"futureSchema":{"opaque":7}}}),
            ] {
                let mut store = MessageStore::in_memory().unwrap();
                let client = store
                    .prepare_outgoing("11", "d:22", "pending ordinary text", 1700000000000)
                    .unwrap();
                let payload = json!({"error_code":0,"data":{"msgs":[{"uidFrom":"11","idTo":"22","msgId":"991","cliMsgId":client,"ts":"1700000000001","msgType":kind,"content":content}]}});
                let mut incoming =
                    crate::protocol::messaging::incoming_messages("11", &payload).unwrap();
                let file = incoming.pop().unwrap();
                assert_eq!(file.client_id, Some(client.to_string()));
                let received = store
                    .receive_batch_with_replies(
                        "11",
                        &[(
                            file.message,
                            file.client_id,
                            file.info,
                            file.media,
                            file.quote_content,
                        )],
                        None,
                    )
                    .unwrap();
                assert_eq!(
                    received.len(),
                    1,
                    "Independent file history can be retained"
                );
                let (state, server): (String, Option<String>) = store
                .conn
                .query_row(
                    "SELECT state,server_id FROM outgoing WHERE account_id='11' AND client_id=?1",
                    [client.to_string()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
                assert_eq!(state, "sending");
                assert_eq!(server, None, "A file hint cannot bind a plain-text ACK");
                assert_eq!(
                    store
                        .conn
                        .query_row("SELECT count(*) FROM attachment_outbox", [], |row| row
                            .get::<_, i64>(0))
                        .unwrap(),
                    0
                );
                assert_eq!(
                    store
                        .conn
                        .query_row(
                            "SELECT count(*) FROM messages WHERE body='pending ordinary text'",
                            [],
                            |row| row.get::<_, i64>(0)
                        )
                        .unwrap(),
                    0,
                    "No accepted plain-text echo may be synthesized"
                );
            }
        }
    }
}

# Sending files

Ordinary file sending is implemented in the optional Rust live messaging path.
It uses the configured FILE service and the existing typed attachment receipt
ledger. Synthetic fixtures do not establish production-service acceptance.
The offline demo stores file metadata locally and uploads nothing.

## Selection and limits

`domain::Attachment::inspect` accepts a regular, nonempty file up to **100 MiB**,
with a valid UTF-8 filename of at most 255 bytes and no control characters or
path separators. Symlinks are followed; directories and devices are refused.
Selection reads metadata, not file contents, and binds the device/inode, length,
mtime and ctime. The worker checks that identity again before copying and after
reading the source into a private, immediately unlinked snapshot. Streaming MD5
binds the upload to those copied bytes.

The native picker (`zenity`/`kdialog`) and drag-and-drop support up to **10 files**.
One selected file uses the existing single-file draft; 2–10 files open an ordered
review list. Invalid selections are refused together. Filenames and sizes are
shown before sending; text drafts remain separate. Picker results are scoped to
the account, authentication generation and conversation that opened the picker.

## Sequential multiple-file sending

`SendFiles` accepts 1–10 items internally so the user can send a single known-unsent
remaining item after removing others. Initial multiple-file selection starts at
two items. Each file remains limited to 100 MiB, giving at most 1000 MiB of
selected source sizes; there is no separate aggregate-byte limit. The RAM queue
holds bounded metadata only. The worker snapshots and uploads one file at a time,
using the existing bounded chunks rather than buffering all selected contents.

Before uploading the first member, a scoped store preflight checks the entire
list for an unresolved `unknown` or `acknowledged` file with the same normalized
filename and size. This deliberately conservative match does not read checksums
up front: a different same-name, same-size file can also be blocked. It prevents
an accepted prefix being resent before a later unresolved member is discovered.

Each file gets its own client ID, resource metadata, final request, typed ACK and
`attachment_outbox` row. The next file starts only after durable acceptance of the
previous one. Any non-`Accepted` result stops the remaining list. Progress carries
one atomic snapshot of current index, accepted prefix, phase and bytes; terminal
publication follows the canonical history refresh/publication step. `Unknown`, known refusal,
cancellation and accepted-but-not-locally-confirmed results stay distinct.

Cancellation is bound to thread and request ID. Navigation cannot retarget the
queue; session/privacy changes stop sending. Files whose source identity changes
are rejected before that file uploads. The review list retains known-unsent items
for explicit user action and never retries uncertain members automatically.

There is no durable batch queue, batch schema or automatic resume. Restart repairs
known per-file ACKs and suppresses automatic replay, including the unsent tail.
Existing unresolved-file guards survive restart. An explicit new selection may
intentionally resend a previously accepted file, as with single-file sending;
confirmed batch members are not globally deduplicated across future selections.

## Wire contract and receipts

The original source builds FILE service direct/group uploads at
`/api/message/asyncfile/upload` and `/api/group/asyncfile/upload`, with `type=2`/`11`
and multipart `chunkContent` (`compact-app-pc.*.js`, `getInfoUploadFileFromData`
~148615 and `buildSendChunksInfo` ~328392). Native encrypted chunk parameters
contain `totalChunk`, original `fileName`, `clientId`, `totalSize`, `imei`, one-based
`chunkId` and `toid`/`grid`. Configured chunk sizes are bounded to 64000–1048576
bytes, default 256000.

A final chunk response or matching online command-601 `file_done` supplies a
resource; command 603 remains untouched. Resource completion is not message
acceptance. The final `/api/message/asyncfile/msg` or `/api/group/asyncfile/msg`
request binds `fileId`, lowercase MD5 `checksum`, `checksumSha`, extension, size,
NFC filename, client ID, `fType:1`, `fileCount:0`, `fdata:"{}"`, resource URL,
`ttl:0` and recipient; only direct final requests include `imei`.

Schema eleven's separate attachment ledger persists exact final parameters and
SHA-256 before dispatch. Typed HTTP receipts or correlated own file echoes settle
only the matching file intent. ACK persistence precedes transactional canonical
`share.file` insertion. Restart interrupts uploading/resource-ready rows and
marks potentially dispatched sends unknown. See [media protocol](PROTOCOL_MEDIA.md)
for detailed receipt and media behavior.

Multiple-file runtime tests are defined in
`src/app/live/runtime/integration_tests/file_batch_tests.rs`: direct/group ordering,
per-file ledger and ACKs, later refusal/lost ACK, restart suppression, source
changes, cancellation/privacy changes and explicit single-tail submission.
Execution results and synthetic UI checks are recorded in
[VALIDATION.md](VALIDATION.md#sequential-multiple-file-sending).
No live account is used by these fixtures.

## Forwarding one stored ordinary file

The native preview can forward one stored ordinary file of at most **100 MiB**
from a direct conversation to one verified, unblocked friend or one ordinary
group with fewer than 100 members. This is a separate FILE single-forward path,
not a text `mforward` or a new local-file send. Source eligibility binds
authenticated account/thread/message/sender/client IDs, timestamp, complete media
and explicit ordinary `ttl: 0`. Both source and destination require ordinary
conversation TTL snapshots before source download and again before final
dispatch. Direct peers require complete fresh 563 encryption checks. A group
destination requires
fresh ordinary visibility, complete membership, current membership and send
permission before download, before upload and before final dispatch. The
direct source still requires a complete 563 encryption snapshot; group authority
is not inferred from that snapshot or from a cached directory candidate. Current
privacy, source identity and destination eligibility are checked at worker
boundaries.

This first scope accepts a nonempty filename, positive size and lowercase MD5,
ordinary `fType: 1` or its source-supported absence, optional empty `checksumSha`
and empty-object `fdata`. Source parameters can be an object or JSON string; the
original numeric/string size and optional-field presence are preserved. Optional
source `params.fileId` is validated and preserved with its original number/string
type, independently of the fresh upload ID. An optional top-level source `fileId`
is validated but not forwarded; the original builder does not use it, so it need
not equal `params.fileId`. IDs use the existing bounded upload-ID validator.
Group sources, multiple recipients, folders, cloud/encrypted files,
thumbnails, nonempty descriptions/checksumSha, rich `fdata` and unknown metadata
remain unsupported. Expired-link renewal and clone-by-stored-URL branches are
not implemented.

The worker streams an approved HTTPS CDN response without account cookies,
authorization headers or redirects into an immediately unlinked mode-0600
snapshot. It requires HTTP 200 without a byte range, checks exact source size and
MD5, and refuses overflow or changed bytes before uploading. Disk writes use
bounded asynchronous blocks; the whole file is not buffered in RAM. Headers have
a 15-second deadline, body reads a 30-second idle deadline and the request a
300-second total limit. Cancellation interrupts stalled headers or body reads.

Ordinary sends and forwards share only the bounded chunk/resource upload helper.
After reupload, direct forwarding uses `/api/message/forward`, `toId` and `imei`.
Group forwarding uses FILE `/api/group/forward`, `grid` and numeric
`visibility: 0`, omitting `toId` and `imei`. Both use numeric `msgType: 1`,
`ttl: 0`, the source-derived reference/decor log and serialized `msgInfo`.
Its file fields are `url`, normalized `fileName`, `extension`,
`checksum`, original `size`, ordinary `fType` and serialized preserved `params`.
Neither ordinary upload final `/api/message/asyncfile/msg` nor
`/api/group/asyncfile/msg` is submitted by this path. The independent source
oracle executes the original content, filename, reference and request builders;
invented receipt cases verify the ordinary
response reader, not the real service's ACK shape.

Schema **34** adds `file_forward_sources` and `file_forward_outbox`. It preserves
existing history and photo-forward records without backfilling arbitrary cached
file eligibility. An exact accepted native ordinary-file ledger entry with a
positive matching server timestamp can provide source proof; uncertain sends,
changed canonical metadata and explicit source revocation cannot use this fallback.
Schema **35** versions the durable JSON contract for preserved source IDs.
Schema **36** extends this format barrier to group-destination intents, which
older validators cannot recover. Neither upgrade changes table layouts or
migrates source proofs and intents. Older binaries refuse the upgraded profile
before reading intents they cannot validate. History, ordinary upload/photo
ledgers and unresolved FILE deliveries retain their existing state.
Previously rejected source proofs remain blocked, including on authenticated
replay: older clients did not retain enough provenance to distinguish an ID-only
refusal from a privacy or encryption refusal. This upgrade never revives them.

The typed ledger binds source fingerprint, recipient, reference, immutable final
parameters/hash, canonical file and fresh upload ID. An ordinary HTTP receipt or
matching authenticated own push can settle it. A top-level own-echo `fileId`, if
present, must equal the fresh upload ID. When canonical parameters contain a source
ID, the echo must include a parameter ID matching either that source ID or the
fresh upload ID. Without a canonical source ID, optional parameter enrichment must
match the fresh ID. Number/string IDs and object/string parameters are normalized
only in a comparison copy; the immutable intent and first complete server media
remain intact across replay, ACK ordering and restart. Dispatch, echo
reconciliation and known-receipt repair revalidate the stored typed intent. Source recall revokes unsent work; a known
receipt can still be repaired locally after source recall or privacy changes.

The one-active-transfer guard covers ordinary files, photos, albums, voice and
media forwarding. Cancel before dispatch is distinct from an uncertain final
send. Unknown delivery and accepted-but-not-locally-confirmed states block
automatic retries and survive restart. The native picker requires an explicit
**Chuyển tiếp (1)** click; selection, Enter and IME commit never send. Text drafts
remain separate. Verification results belong in [VALIDATION.md](VALIDATION.md);
real-service acceptance remains pending.

## Remaining scope

Cloud files above 100 MiB, resumable transfer, folder upload and encrypted file
sending remain unavailable. File forwarding outside the ordinary direct
source and single friend/group destination scope above remains pending and is
separate from uploading a newly selected source.
The bounded direct-source JPEG path to one friend or eligible ordinary group is
described in [ordinary direct-photo forwarding](PROTOCOL_MEDIA.md#ordinary-direct-photo-forwarding);
group sources, multiple recipients, albums and encrypted-photo forwarding remain pending.

## Receiving files (implemented, unverified against the real service)

`app::download::FileDownloader` runs when the user presses **Tải về** on a received `share.file` card:
a plain `GET` of the message's `href` with the thumbnail client's policy (HTTPS, `*.zdn.vn`/`*.zadn.vn`,
no cookies, no redirects), at most 100 MiB, streamed to a private `.part` file and renamed to a free name
under `$XDG_DOWNLOAD_DIR/Zalo Native`. The original also sends account headers for cloud (`zcloud`) files
(`getDownloadHeaders`) and uses end-to-end keys for encrypted ones; neither is reproduced, so a `401/403`
or `3xx` from the CDN is the signal that more headers are needed. The diagnostics log records only the
status code and byte count (`stage=media_assets`).


The same worker also handles **Tải ảnh gốc** from received photo cards and the native
preview viewer; it saves the original URL's bytes, never the thumbnail or a re-encoded
preview. Only HTTP 200 is accepted because these requests do not ask for a byte range.
Cancel interrupts waiting for a download slot, response headers or a stalled body;
the partial file is removed. Completed downloads survive navigation within one account;
account/privacy resets discard the presentation state and stop its worker. No resumable
transfer, cloud-specific credentials or encrypted attachment decoding is implemented.

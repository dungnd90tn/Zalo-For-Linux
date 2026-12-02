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

## Remaining scope

Cloud files above 100 MiB, resumable transfer, folder upload and encrypted file
sending remain unavailable. Forwarding an existing file remains pending and is
separate from uploading a newly selected source. The bounded direct-source JPEG path to one friend or eligible ordinary group is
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

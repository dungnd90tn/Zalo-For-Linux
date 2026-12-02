# Native photos, files, cards, polls and avatars

## Source contracts

The original `_normalizeMessageType` maps `chat.photo` to photo and
`chat.webcontent` to ZInstant V1. The photo normalizer in
`pc-dist/compact-app-pc.e08d0d44f38873747a6b.js` reads title, description,
thumb, href and JSON-string/object params, preferring `params.hd` for the
original image. The V1 reader in `pc-dist/lazy/18.2736ee958ea402bb72d6.js`
parses params; `getPreviewMsgZNS` supplies the readable custom-message preview.
`tests/fixtures/messaging/media_oracle.cjs` executes those original functions
against four synthetic string/object fixtures. It also verifies the original
HTTP preview caller's nullable collection behavior.

`chat.webcontent` is an OA/business-template message. Native rendering supports
the source-backed Vietnamese `customMsg` preview, title, description and image
metadata. Remote `item`/`pcItem` templates do not have a universal local schema.
Unknown template data remains fully stored, with an explicit native fallback;
JavaScript, HTML, actions and remote template URLs are never executed or fetched.
This does not implement every interactive OA layout.

`chat.recommended` uses the original `recommened.*` action spelling. Native
readers project link titles/descriptions, contact names/phone numbers and source
thumbnails; only `recommened.link` exposes an explicit browser link. Contact IDs,
call identifiers and sticker-set addresses are retained without being treated
as executable actions or image URLs. Unknown actions have an honest fallback.

`group.poll` renders the embedded Vietnamese notice, question and explicit
anonymity. The exact-source `rich_cards_oracle.cjs` exercises six synthetic
original-reader cases. Native recovers a positive `params.pollId` from the
saved notice without changing the stored projection or schema.

An explicit click in a verified visible ordinary group loads details from
the advertised `group_poll` service. The original bundle builds GET
`/api/poll/detail` with AES `params` containing `poll_id` and `imei`
(N490384–490390). Native verifies current group membership and rechecks the
account, group, message and privacy revision before applying the reply. The
response must match the requested poll and any explicit group ID. It provides
up to 30 options, the explicit closed and anonymous flags, and counts when
the preview is public or the viewer has joined a restricted poll. The
detail projection is transient and omits voter identities.

A separate explicit action casts a first vote. The source uses GET
`/api/poll/vote` with encrypted `poll_id`, a numeric `option_ids` array,
and `imei` (N490401–490408). Before sending, Native reads details again
to verify that the poll is open and unexpired, the account has yet to
vote, and every selected ID and label still match. One choice is
required in a single-choice poll. A multi-choice poll accepts at least
one distinct option and at most the bounded set returned by the
service. Native records one guard per
account and poll in schema 25 before dispatch. The guard contains the
bound group and message and omits the selected option. The vote transport
uses a fresh connection without automatic retry. A fresh detail read
confirms participation and confirms the choices only when the server
explicitly reports the exact set. An uncertain vote
remains blocked across restart.

Changing or withdrawing an existing vote uses the same endpoint with the full
replacement array. Withdrawal sends `option_ids: []`. The desktop renderer
passes the chosen IDs through unchanged when no options are being added
(`main-startup.171f144ab54f0da65752.js`, lines 29691–29700).
Native requires an open poll with public results and a fresh match for the
previous vote and labels. Schema 28 journals a digest of the requested IDs
and labels before dispatch. A fresh detail response with explicit selection
flags must confirm the exact replacement. Confirmed withdrawal also clears
the first-vote guard so the account can vote again. Uncertain edits stay
blocked across restart.

The PC client reads poll details on `group.poll` notices (N145346–145384)
and routes push controls with `act_type: "poll"` to the same handler
(N248951, N383329–383380). Native treats a committed matching notice or an
authenticated `601/0` control as a refresh hint for the open card. A hint
conveys the group and poll IDs. The existing scoped detail request verifies
membership and privacy before replacing data. The card defers refresh during
selection, editing and submission, and keeps its last detail on read failure.

The desktop offers early closure to the poll creator and group administrators
(`main-startup.171f144ab54f0da65752.js`, lines 29576–29601). After explicit
confirmation, it sends an encrypted form POST to `/api/poll/end` with `poll_id`
and `imei` (N243117–243137, N401158–401164). Native checks a fresh matching
poll detail and ordinary group membership before dispatch. Schema 30 reserves
one closure per account, group and poll, including notices that refer to the
same poll. A fresh detail response matching both the group and poll must
explicitly confirm closure before the guard is cleared. An uncertain result
stays blocked across restart. Reaching a scheduled deadline updates the
card locally while closure confirmation still comes from the service.

The PC composer creates polls with an encrypted form POST to
`/api/poll/create` and `src: 1` (N50395, N401111–401124).
The V3 dialog supplies trimmed strings and a Boolean `pinAct`
(N476577–476627 and `main-startup.171f144ab54f0da65752.js`, lines 29601–29624).
Native supports 2–30 distinct options, a 200 UTF-16 unit question and
120 UTF-16 units per option. It exposes multiple choice, anonymity, hidden
results before voting, closing-time presets and a custom closing date and
time. The desktop date picker passes `Date.getTime()` as the absolute Unix
timestamp in milliseconds
and uses `0` for no deadline (N476488–476529, N476622). Native converts the
custom local date and time to one exact timestamp, rejects invalid or
ambiguous local times and checks the selected timestamp again immediately
before dispatch. A loaded card
displays a known future deadline and disables voting when that time arrives.
The creation request sends `is_hide_vote_preview` separately from anonymity.
Native renders counts for a hidden-result poll only after the detail response
confirms participation. The desktop disables member-added options when results
are hidden (N476398–476450, N476608–476616). Native creation sends `allow_add_new_option` when selected and results are
public. This flag has its own durable draft digest namespace. Native can add one option to an existing open public poll with an explicit
allowance. The encrypted GET to `/api/poll/option/add` carries `poll_id`,
`new_options` as a JSON string containing `{content, voted: false}`, and
`voted_option_ids` with the current selection (N75460–75480, N75696, N401133–401139).
Schema 31 journals the exact draft before dispatch. Success requires a new
matching option in a fresh scoped detail and preservation of previous choices.
An uncertain request stays blocked across restart.

Optional pinning follows the V3 topic path, which sends `pinAct` within creation
without a second pin write (N436915, N437144–437149). Native independently checks
roster pin permission and a fresh group-bound board list with free capacity.
After creation, only a fresh board topic of type `3` with the returned poll ID
confirms pinning (N50422). Missing or invalid confirmation reports creation
success with pinning unconfirmed and never recreates the poll. Pin drafts have
a distinct digest prefix. Unpinned digests and schema 31 remain unchanged.
The board response must explicitly identify the group and pass the existing
100-item bound. Real-service acceptance remains pending.
A fresh roster verifies membership and a creator or admin role or the
explicit numeric `lockCreatePoll: 0` setting (N152739–152755). A separate
eligibility check confirms an ordinary visible group.

Schema 29 reserves the normalized draft digest before dispatch, scoped to
the account and group. A scheduled draft includes the exact deadline in
its digest. Drafts with public results retain the original digest across
upgrades. Hidden-result drafts use a separate digest namespace.
An accepted response must contain a valid `poll_id`
and match the group when provided. If the response is missing or cannot be
correlated, the reservation stays in place across restart. The timeline adds
the poll through the existing incoming notice path.

`share.file` maps to the original file type. Its card reads `content.title`,
`content.href` and string/object `params.fileSize`, `fileExt`, `fType`; `fType=2`
identifies a folder. String-param title normalization follows the original
extension handling, including its unsupported-extension list. Unknown size stays
unknown; zero is a valid size. `files_oracle.cjs` retains eight synthetic original
reader cases. File URLs are exposed only as an explicit HTTPS browser action;
HTTP links upgrade to HTTPS. No file is automatically downloaded, opened locally
or executed. Nonempty `secureKey`/`e2eeKey` markers withhold the plaintext action.
Ordinary single-file, single-photo HD, HD album and entitled original JPEG
sending are implemented as described below. Animation, transfer resume, folder
extraction and E2EE attachment decryption remain unavailable.

## Ordinary single-file sending

The optional live messaging path uses the configured FILE service, not the chat
service or the legacy whole-file endpoint. Direct/group chunks POST to
`/api/message/asyncfile/upload` or `/api/group/asyncfile/upload`, with multipart
`chunkContent` and encrypted parameters `totalChunk`, original `fileName`,
`clientId`, `totalSize`, `imei`, one-based `chunkId`, and `toid`/`grid`.
Server-configured chunk sizes are bounded to 64000–1048576 bytes (default 256000).
Files must be nonempty and at most 100 MiB; a private immediately unlinked snapshot
and streaming MD5 bind the selected bytes without retaining them in the profile.

The final `/api/message/asyncfile/msg` or `/api/group/asyncfile/msg` request binds
`fileId`, lowercase MD5 `checksum`, `checksumSha:""`, `extension`, `totalSize`,
NFC-normalized `fileName`, `clientId`, `fType:1`, `fileCount:0`, `fdata:"{}"`,
`fileUrl`, `ttl:0` and `toid`/`grid`. Only direct final requests include `imei`.
The source extension keeps its original case, including Unicode; native cards
compare its Unicode-lowercase projection without changing wire spelling.
Extensions of seven or more UTF-16 units become empty, matching the source.
A final chunk response or matching online command-601 `file_done` supplies the
resource URL. This observation adds no control ACK and leaves command 603
untouched. Resource completion is not message acceptance. URLs are bounded HTTPS
opaque values, never automatically fetched; no CDN hostname is invented for them.

Schema eleven adds a separate account/thread/client-scoped `attachment_outbox`.
Resource metadata and exact final JSON plus SHA-256 commit before the final POST;
the actor rechecks current privacy, session and encryption capability before
claiming dispatch. Restart maps uploading/resource-ready to known-unsent
interruption and final sending to unknown delivery. Unknown or acknowledged-but-
unrepaired duplicates are blocked by filename/size/MD5 fingerprint, with no
automatic reupload or resend. ACK persistence precedes transactional synthetic
`share.file` insertion; restart repairs a known ACK without network access.
Matching own file echoes reconcile by typed metadata, never by placeholder text.
The additive migration preserves schema-ten quotes and existing history/E2EE
records; older binaries refuse schema eleven and no downgrade is provided.

## Multiple-file sending

An initial selection of 2–10 ordinary files opens an ordered review list; each
file is at most 100 MiB. Internal `SendFiles` also accepts one remaining item.
The RAM queue retains metadata, not all contents. Each file uses the existing
single-file snapshot, chunks, client ID, typed ACK and attachment ledger. Files
are sent sequentially, and any non-`Accepted` result stops the tail. Source
identity changes refuse that file before upload; account/privacy checks and
thread/request-bound cancellation still apply.

A whole-list preflight blocks unresolved matching normalized filename/size pairs
before any prefix is sent. This is conservative and can reject different bytes
with the same name and size. Known accepted members and uncertain members are
excluded from the UI's explicit remaining-file action. No persistent batch queue,
new schema or automatic restart/resume is added. Restart retains existing per-file
receipt recovery and unresolved-send guards; explicit future selection of an
accepted file remains possible. See [file batching](PROTOCOL_FILES.md#sequential-multiple-file-sending)
for limits, progress ordering and the current test-execution boundary.

## Ordinary direct-photo forwarding

The native path supports one ordinary stored JPEG from a direct conversation to
one verified, unblocked friend or one ordinary group with fewer than 100 members.
It does not reuse the old resource URL as a final send. An explicit action downloads the source from
the existing approved HTTPS CDN policy, without account cookies, bearer data or
redirects, up to 5 MiB. The bounded photo preparation worker verifies JPEG input
and prepares an HD JPEG using current server limits. One photo upload supplies
fresh resource URLs before the separate FILE `/api/message/forward` or
`/api/group/forward` request. The upload endpoint also follows the destination
kind; this path never substitutes an ordinary photo-send request for forwarding.

The original shared worker
`default-login-main-startup-shared-worker-znotification.9e3e92e88644da772301.js`
provides the source contract: `createContentForward` (474110–474164), primary URL
selection (474204–474206), `transformForwardMessage` (400063–400084) and the FILE
single-forward endpoint (400085–400113). `photo_forward_oracle.cjs` executes the
ordinary reupload content and request builders with synthetic inputs. The fresh
raw/original URL wins over HD/normal; this primary URL also supplies forwarded
`hdUrl` when the fresh upload has HD. The request uses numeric `msgType: 2`, one
string client ID, `ttl: 0`, serialized `msgInfo`, and source-derived
reference/decor metadata. Direct sends add `toId` and `imei`; group sends instead
add `grid` and numeric `visibility: 0`, with neither direct-recipient field nor
`imei`. The group builder requires explicit verified visibility from the worker;
missing or nonzero visibility is unsupported. Absent properties and preview data
are omitted. Native canonical photos store a local send caption in `description`;
an empty source title falls back to that
bound caption when preparing the forwarding title. A nonempty source title wins,
and the original stored media stays unchanged. The
ordinary source branch's `jcp` convertible marker is retained; it does not mean
the client downloads or uploads JPEG XL. Text `mforward` uses a distinct enum and
receipt shape and remains separate.

An authenticated source proof binds account, thread, message, sender, real source
client ID, timestamp and complete canonical media. Eligibility requires explicit
ordinary TTL zero and no encryption, previous forward, album/original/sticker
markers, unsupported properties or preview metadata. Missing TTL alone does not
invent a proof or revoke an earlier positive proof. The direct source and any
direct recipient need a fresh complete 563 metadata snapshot, with every page checked for encrypted
or pending peers. A group recipient instead needs fresh `getgi/v2` ordinary
visibility/encryption proof plus a complete `getmg-v2` roster: the account must
still be a member allowed to send, and the group must contain fewer than 100
members. These group checks run before download, before upload and before final
dispatch, with scope/revision and proof-age validation after the source probe.
Verified conversation TTL snapshots must establish both source and destination
as ordinary before download and again before final dispatch. Privacy, source
fingerprint and destination eligibility are rechecked at worker boundaries.
Photo client IDs do not enable text replies or relax text-forward eligibility.

Schema 33 adds `photo_forward_sources` and a separate `photo_forward_outbox`.
Group destinations reuse schema 33 without a migration. Direct and group thread
IDs remain distinct even when their remote IDs match. The ledger binds the source
fingerprint, destination, client ID, forward reference,
exact final parameters with SHA-256, canonical media and send state. Typed ordinary
HTTP receipts require `msgId` and a positive timestamp; explicit client/recipient
fields must agree, including `grid` for a group receipt. Direct-recipient aliases
are refused on a group receipt, and `grid` is refused on a direct receipt. E2EE
`minGlobalMsgId`, multi-forward arrays and contradictory aliases are refused. The
source `apiForwardMessage`/`kCOK` oracle establishes unchanged ordinary inner-data
unwrapping with invented receipts; it does not establish the real service always
returns a timestamp or recipient echo. Missing/unsupported receipt data stays
unknown unless an exact authenticated own push confirms it. A matching own photo
push can settle the same intent before the HTTP receipt, including a lost HTTP
result, only with matching client, target,
reference and fresh canonical media. The ledger also binds the positive bounded
`fileSize` from the authenticated upload completion; if absent, it uses the
prepared JPEG byte count. It never derives this bound from `hdSize` or the echo.
The known `params.fileSize` enrichment must match that resource size exactly;
caption, URLs, dimensions, reference and every other
field stay bound. The source-supported object/string `params` forms and equivalent
numeric-string dimensions are decoded only for comparison. Unknown fields and
unsupported media markers remain refused. The first authenticated matching push
retains its full server media JSON, including its parameter representation; later
replay must match those bytes. An HTTP receipt arriving before or after that push,
and local receipt repair after restart, preserve that server content instead of
replacing it with synthetic metadata. An unbound push is insufficient. Canonical
history publication precedes the terminal UI result; text drafts stay separate.

Cancellation is bound to request, source and target. After possible final dispatch,
cancellation or an uncorrelated response remains unknown. Restart interrupts
pre-dispatch work, preserves uncertain delivery, repairs known receipts locally
and never automatically downloads, uploads or forwards again. Uncertain source/
recipient pairs remain blocked. Authenticated source recall invalidates the verified
proof and redacts only the matching incoming direct-photo source, requiring its
exact author, client ID and immutable content proof. A notice arriving before the
photo or before a positive source proof stays pending until those bindings match.
This does not enable recall for arbitrary incoming media.

Protocol and loopback TLS/WSS regressions cover source-derived request shape,
receipt aliases, fresh URLs, source/target TTL and encryption, missing proof,
unsupported source metadata, scoped cancellation, recall, own-push ordering and
restart suppression. Group TLS fixtures additionally cover send locks, departure
before final dispatch, size/visibility/encryption refusal, group-scoped cancellation
and enriched own-push preservation after a lost HTTP result, replay and restart.
Execution results belong in [VALIDATION.md](VALIDATION.md);
fixture presence alone does not establish a passing run or production acceptance.

Still pending: group sources, multiple recipients, albums,
original/animated/sticker photos, JPEG XL and encrypted-media forwarding. The separate
[ordinary direct-file forwarding path](PROTOCOL_FILES.md#forwarding-one-stored-ordinary-file)
supports one checked file to one friend; broader file forwarding remains pending.
The original stored-URL renewal path requires
media lifecycle checks (98652 and 99550 onward), while the direct URL branch is
conditional on `disable_clone` (385310–385355). Those branches do not justify
unconditionally forwarding any stored URL; broader forwarding remains disabled.

## Ordinary single-photo HD sending

The worker reads authenticated feature settings from the source-supported
`settings/features` and legacy `setttings/features` paths, with nullable/alias
fallback. Route and limits come from those settings rather than an assumed
photo endpoint. Upload uses `/api/{message|group}/photo_original/upload` on FILE
or `/api/{message|group}/upload/photo` on PHOTO as configured. Final submission
uses `/api/{message|group}/photo_original/send` on FILE. A matching online-601
`photo_success`/`act:photo` resource or finished chunk result supplies URLs;
resource completion never settles the photo message or a FILE send.

Source input is limited to the smaller server/native bound: at most 20 MiB and
16 megapixels. Preparation applies EXIF orientation, strips metadata and composites
alpha on black, then downsizes without upscaling to at most 2560×2560 and encodes
JPEG with bounded quality attempts to at most 5 MiB. This is HD recompression,
not original-byte sending. The local preview decodes those exact processed bytes.
Combined prepared JPEG bytes and thumbnail allocations use a 32 MiB lease
budget; private unlinked files close when their scope/lease is dropped.

Final parameters bind `photoId`, `clientId`, `desc`, `width`, `height`, `rawUrl`,
`thumbUrl`, `hdUrl`, `language:"VN"`, `imei` and `ttl:0`. Direct sends add `toid`
and `normalUrl`; group sends add `grid` and `oriUrl`, and also retain `imei`.
Optional `thumbSize`, `fileSize` and `hdSize` stay bounded. URLs remain opaque
HTTPS resources. The complete caption is bound before POST even when the native
history projection displays only its bounded preview.

Schema twelve adds the separate typed `photo_outbox`, preserving schema-eleven
FILE records, quotes, history and E2EE intent. FILE and PHOTO share a transactional
one-active-transfer/account guard and monotonic client counter, but cannot settle
each other's resources or ACKs. Exact immutable final JSON plus SHA-256 and raw
`chat.photo` metadata commit before dispatch; no personal path or source pixels
are stored. Unknown/acknowledged duplicates use account/thread/JPEG-MD5/dimensions,
so changing a caption cannot authorize an uncertain resend. Known-unsent restart,
unknown final dispatch, durable ACK/local-echo repair and no automatic resend
follow the FILE contract. Older binaries refuse schema twelve; no downgrade is
provided. Real-service photo acceptance remains pending.

## Sending an original JPEG

An authenticated paid Zalo Cloud plan and the session's original-upload
capability are required. The client rechecks the plan before sending bytes.
It preserves JPEG image data and removes APP1 metadata, then uploads through
the Cloud service and sends through the configured photo service. The response
must identify an original URL at the prepared size. See
[original JPEG verification](VALIDATION.md#sending-one-original-jpeg-206-development-branch).

## Sending an HD album

The image picker prepares 2–6 HD JPEGs in the chosen order and honors smaller
session limits. The existing HD service sends each image with a distinct client
ID, shared decimal-string `groupLayoutId`, zero-based `idInGroup`,
`isGroupLayout:1`, and `totalItemInGroup`. When advertised by session settings,
`extMsgProp` also carries the layout ID. See PC bundle N136681–136724 and
N401554–401571. Draft text stays in the composer.

Each image uses the scoped photo ledger, including its group metadata through
receipt reconciliation. The next image starts only after durable acceptance of
the previous one. Failure or an uncertain response stops the send. A restart
can reconcile a recorded receipt and does not resume the album. Schema 21
adds the album projection and prevents earlier clients from opening the
upgraded profile. The timeline groups complete contiguous runs and keeps the
separate photo actions.

## Recording and sending a voice message

The recorder holds one MP3 clip in memory, up to 60 seconds or 2 MiB. A user
action starts FFmpeg on the local PulseAudio-compatible socket. Switching
thread or account cancels capture and playback. Ordinary direct and group
sends use FILE paths `/api/message/voicemp3` and `/api/group/sendmp3`
respectively. Encrypted URL parameters carry the scoped target and decimal
client ID. The multipart body contains the MP3 as `fileContent`. See
`compact-app-pc` lines 489489–489503.

Schema 22 adds a voice receipt ledger and preserves existing media rows.
The ledger stores a digest and scoped send state. A typed HTTP receipt or
matching own echo settles a send. A send that may have reached the server is
never retried automatically. The timeline uses the actual incoming
`chat.voice` sidecar. Voice playback fetches up to 8 MiB from an approved
HTTPS CDN only after a click, then decodes MP3, AAC or AMR via a pipe.
Encrypted audio and service-side format conversion remain unavailable.

## Durable content and replay

**Schema eight** retains the entire canonical source content in scoped
`message_media`, plus a separate validated presentation snapshot of at most
16 KiB. The original params string and unknown nested fields survive restart.
Full rich content is limited to 4 MiB per item and to a combined 4 MiB of
information/media content per receive batch or preview response. Normal pages
load bounded projections, never the full source object on the UI thread.

Authenticated socket receive and verified-session HTTP previews carry matching full
account/thread/message bindings through each 200-row chunk. Only the authenticated
HTTP caller uses source peer routing; generic untrusted parsing retains strict
recipient membership. Empty/control-only preview objects and nullable source
collections do not fail synchronization. Rich metadata,
messages, conversations and the owning socket cursor commit atomically. Identical replay
is idempotent; changed raw content conflicts even if its label is unchanged.
Photo, file, OA, recommended, poll and information events never acknowledge an outgoing text intent.

An already stored exact legacy placeholder can gain a sidecar only when its
account, thread, server ID, sender and timestamp match, with no existing rich
sidecar. Its stored body and outbox remain unchanged. A bounded recent-preview
refresh can enrich only messages actually returned by the server. A parser
upgrade cannot recover absent old payloads or rewind an advanced queue cursor.
When directory synchronization enriches a visible legacy message, the pane
refreshes only its bounded displayed IDs through the worker. Exact immutable
identity, account/thread and request epochs gate media-only merges; current page,
message order and drafts remain intact. Stale results, saturation and read failure
do not publish partial history or mark a failed refresh complete.
The v6/v7→v8 migration extends only the media-kind CHECK constraint to include
`share.file`, within the existing transaction. It copies every stored
metadata/projection/preview byte unchanged. History, information/sticker sidecars,
account/thread keys, foreign keys, cursors and outbox survive; a failed copy rolls
back the table and schema version. Older executables reject schema eight;
no binary/database downgrade is provided.

## Native images and explicit actions

Only visible live thumbnails are loaded, on a worker without cookies or session
credentials. Source CDN subdomains under `.zdn.vn` and `.zadn.vn` are allowed;
source HTTP CDN URLs upgrade to HTTPS. Credentials, unusual ports, arbitrary
origins and redirects are refused. URLs and message/account identities never
enter diagnostics. Unsupported secure-photo markers suppress plain asset loading
while retaining the complete content.

PNG, JPEG, WebP and a bounded static JPEG XL subset decode locally. Encoded input
is capped at 8 MiB; headers reject dimensions above 8192 or 16 megapixels before
pixel allocation. Codec allocation budgets are 64 MiB; these are not total RAM
measurements. JXL ignores ancillary boxes and refuses ICC expansion, animation,
preview frames and unsupported extra channels. One process-wide decode permit
prevents concurrent decoders across rapid pane changes. Thumbnails fit 1024².

Thumbnail worker and GPU caches each retain at most 32 entries/16 MiB of pixel payload;
request/result queues hold 16/2 items. Cache entries/results retain account,
thread, message and generation scope. Pixel caches are memory-only. Failure has
a 30-second retry cooldown and explicit retry; closed workers can be recreated.
Cached thumbnails open a native viewer without downloading an original.

**Xem ảnh gốc** explicitly requests the descriptor original URL, matching the
original viewer source distinction (`compact-app-pc.*.js:170993–171065`). A separate
one-request/one-result memory-only worker applies the same CDN, no-cookie,
no-redirect and 8 MiB streaming rules. Source headers must fit 4096 pixels per side
and 16 Mi pixels before decoding. Static PNG/JPEG/WebP/JXL retain source pixels,
with decoder orientation applied in memory. APNG/animated WebP are refused.
A process-wide decoder permit prevents concurrent decodes across cancellation.
The viewer retains one separate original texture, checks the GPU texture limit
and rejects late results by account/thread/message/URL/generation/request ID.
Closing, changing scope or revoking visibility releases it. Fit does not upscale,
and 100% uses source pixels divided by device scale with two-axis scrolling.
Viewing never saves a file.

**Tải ảnh gốc**
on the photo card and viewer shares one transfer keyed by account/thread/message/original
URL. The source `saveImageData` queue (`compact-app-pc.*.js:153214`) likewise takes a
URL and destination separately from displayed pixels. Native saves the original bytes
through `FileDownloader`, without decoding/re-encoding
or falling back to the thumbnail. Only an available original URL passing the CDN policy
offers this action; secure-photo markers continue to suppress it. Progress, cancellation,
retry and the saved location use the same controls as file cards. Original URL image
extensions are preserved in a sanitized `anh-<message-id>` filename; unknown extensions
stay absent, and signed query strings/captions never become filenames. Downloads are
capped at 100 MiB, never overwrite existing files, and cancel even during a stalled
response, cleaning the private partial file. An unsolicited HTTP 206 is refused.
The viewer footer scrolls within its bound so save actions remain reachable in compact
windows and with long captions. Browser navigation still requires a separate explicit
click. Universal OA actions remain pending.
See [file transfer limits](PROTOCOL_FILES.md#receiving-files-implemented-unverified-against-the-real-service).
Local HTTP and synthetic UI checks establish these behaviors, not production CDN acceptance.

## Identity avatars

Friends use the original `userId`/`avatar` contract; groups use `groupId`/`avt`.
The authenticated account profile uses the original encrypted
`GET /api/social/profile/me-v2` request with `{avatar_size:120, imei}` and the
outer Linux `os=8`; only a matching `data.profile.userId` is accepted. This
optional metadata step follows directory synchronization and may wait behind
other discovery requests. Its failure does not invalidate messaging or a verified
hidden policy. The account record does not become an extra ordinary contact.

Visible identities request at most 64 account-scoped primary-key lookups per
snapshot, using distinct `d:` user and `g:` group keys. A group image never
supplies a member image. Unknown or failed privacy checks suppress metadata;
hidden images require the current authorized thread. UI epochs and URL binding
reject stale account, policy and photo results. There is no complete-directory
scan per frame.

Avatars reuse the media transport, CDN policy, decoder limits and process-wide
decode permit, with output capped at 256 physical pixels and no upscaling of
small sources. Their worker cache remains bounded at 32 entries/16 MiB; the
separate UI avatar cache holds at most 64 textures/4 MiB, with at most 256 metadata
entries. Logout or privacy-scope changes clear presentation state and cancel the
loader. Initials remain the fallback when a verified image is missing or cannot
be loaded. Demo fixtures use prepared pixels and do not fetch remote avatars.

## Verification boundary

Synthetic tests cover source projections, complete raw retention, both HTTP/WS
orders across scoped chunks, restart, advanced-cursor legacy enrichment, immutable
conflicts, storage rollback/retry, outgoing isolation, malformed/budgeted codecs,
stale results, bounded texture uploads, cancellation and closed-worker recovery. Native
Light/Dark, compact/wide, cached-viewer, failure and opaque-template screenshots
are recorded in [VALIDATION.md](VALIDATION.md). Production CDN compatibility and
every real OA template require separate acceptance. File actions and the account
profile/avatar path likewise require real-account acceptance; synthetic source
fixtures and local TLS do not establish production availability.

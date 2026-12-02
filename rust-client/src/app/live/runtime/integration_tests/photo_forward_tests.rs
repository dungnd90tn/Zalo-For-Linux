//! Independent ordinary-photo forwarding witnesses; every HTTP/WSS hop is local TLS.
use super::*;
use crate::app::live::PhotoForwardOutcome;

pub(super) const ACCEPT: u8 = 40;
const REJECT: u8 = 41;
const LOST_ACK: u8 = 42;
const WRONG_CLIENT: u8 = 43;
const OWN_ECHO: u8 = 44;
const LOST_WITH_ECHO: u8 = 45;
const STALL_DOWNLOAD: u8 = 46;
const SOURCE_TTL: u8 = 47;
const TARGET_TTL: u8 = 48;
const HIDDEN_TARGET: u8 = 49;
const SECURE_SOURCE: u8 = 50;
const ALBUM_SOURCE: u8 = 51;
const WRONG_MIME: u8 = 52;
const STALL_FINAL: u8 = 53;
const E2EE_SOURCE: u8 = 54;
const E2EE_TARGET: u8 = 55;
const PROPERTIES_SOURCE: u8 = 56;
const PREVIEW_SOURCE: u8 = 57;
const SOURCE_E2EE_LATER_PAGE: u8 = 58;
const SOURCE_PENDING_LATER_PAGE: u8 = 59;
const LOST_WITH_UNBOUND_ECHO: u8 = 60;
const NO_TTL_SOURCE: u8 = 61;
const OWN_ECHO_FILE_SIZE: u8 = 62;
const LOST_ECHO_FILE_SIZE: u8 = 63;
const LATE_ECHO_FILE_SIZE: u8 = 64;
const OWN_ECHO_FILE_SIZE_STRING: u8 = 65;
const GROUP_ACCEPT: u8 = 66;
const GROUP_REJECT: u8 = 67;
const GROUP_LOST_ACK: u8 = 68;
const GROUP_WRONG_TARGET: u8 = 69;
const GROUP_OWN_ECHO: u8 = 70;
const GROUP_LOST_ECHO: u8 = 71;
const GROUP_LOCKED: u8 = 72;
const GROUP_LEFT: u8 = 73;
const GROUP_LARGE: u8 = 74;
const GROUP_E2EE: u8 = 75;
const GROUP_VISIBILITY: u8 = 76;
const GROUP_SOURCE_E2EE: u8 = 77;
const GROUP_TTL: u8 = 78;
const GROUP_LEFT_FINAL: u8 = 79;
const GROUP_STALL_DOWNLOAD: u8 = 80;
const GROUP_ROSTER_E2EE: u8 = 81;
const GROUP_WRONG_ECHO: u8 = 82;
const GROUP_ENRICHED_ECHO: u8 = 83;
fn group_mode(mode: u8) -> bool {
    (GROUP_ACCEPT..=GROUP_ENRICHED_ECHO).contains(&mode)
}

pub(super) fn declared_photo_size(mode: u8, uploaded: u64) -> u64 {
    if matches!(mode, OWN_ECHO_FILE_SIZE_STRING | GROUP_ENRICHED_ECHO) {
        uploaded + 17
    } else {
        uploaded
    }
}
pub(super) fn fixture_mode(mode: u8) -> bool {
    (ACCEPT..=GROUP_ENRICHED_ECHO).contains(&mode)
}
pub(super) fn eligibility_page(mode: u8, request: &Value) -> Option<Value> {
    if !matches!(
        mode,
        SOURCE_E2EE_LATER_PAGE | SOURCE_PENDING_LATER_PAGE | GROUP_SOURCE_E2EE
    ) {
        return None;
    }
    let mut page =
        json!({"err":0,"hasMore":false,"threads":[],"uids":[],"waitUids":[],"pendingUids":[]});
    if request["first"].as_bool() == Some(true) {
        page["hasMore"] = json!(true);
        page["lastId"] = json!("100");
    } else {
        assert_eq!(request["lastId"], "100");
        if matches!(mode, SOURCE_E2EE_LATER_PAGE | GROUP_SOURCE_E2EE) {
            page["uids"] = json!(["33"]);
        } else {
            page["pendingUids"] = json!([{"uid":"33","deviceId":0,"ts":1760000000000_i64}]);
        }
    }
    Some(page)
}
#[derive(Default)]
pub(super) struct ForwardState {
    group: AtomicBool,
    roster_reads: AtomicUsize,
    echo_metadata: Mutex<Option<Value>>,
    downloads: AtomicUsize,
    final_requests: Mutex<Vec<Value>>,
    source_bytes: OnceLock<Vec<u8>>,
    stalled: AtomicBool,
    release: AtomicBool,
    echo_ready: AtomicBool,
    echo_sent: AtomicBool,
    echo_count: AtomicUsize,
    recall: AtomicBool,
    recall_sent: AtomicBool,
}
fn jpeg(state: &State) -> &Vec<u8> {
    state.photo_forward.source_bytes.get_or_init(|| {
        let mut bytes = Vec::new();
        let image = image::RgbImage::from_pixel(60, 40, image::Rgb([20, 140, 210]));
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 95)
            .encode_image(&image::DynamicImage::ImageRgb8(image))
            .unwrap();
        bytes
    })
}
pub(super) fn source_page(state: &State, mode: u8) -> Value {
    let mut params = json!({"width":60,"height":40,"hd":"https://synthetic.zdn.vn/source.jpg","rawUrl":"https://synthetic.zdn.vn/source.jpg","fileSize":jpeg(state).len()});
    if mode == SECURE_SOURCE {
        params["secureKey"] = json!("synthetic-secure-marker");
    }
    if mode == ALBUM_SOURCE {
        params["group_layout_id"] = json!("8100");
        params["id_in_group"] = json!(0);
        params["is_group_layout"] = json!(1);
        params["total_item_in_group"] = json!(2);
    }
    let mut page = json!({"error_code":0,"data":{"msgs":[{"uidFrom":"33","idTo":"11","msgId":"910","cliMsgId":"990","ts":1760000000001_i64,"ttl":0,"msgType":"chat.photo","content":{"title":"Chú thích tổng hợp","description":"Chú thích tổng hợp","href":"https://synthetic.zdn.vn/source.jpg","thumb":"https://synthetic.zdn.vn/source-thumb.jpg","params":params}}]}});
    if mode == NO_TTL_SOURCE {
        page["data"]["msgs"][0]
            .as_object_mut()
            .unwrap()
            .remove("ttl");
    }
    if mode == PROPERTIES_SOURCE {
        page["data"]["msgs"][0]["properties"] = json!({"color": 1});
    }
    if mode == PREVIEW_SOURCE {
        page["data"]["msgs"][0]["previewThumb"] = json!("synthetic-extra-preview");
    }
    page
}
pub(super) fn socket_page(state: &State, mode: u8) -> Option<Value> {
    let f = &state.photo_forward;
    if f.recall.swap(false, Ordering::SeqCst) {
        f.recall_sent.store(true, Ordering::SeqCst);
        return Some(
            json!({"error_code":0,"data":{"msgs":[{"uidFrom":"33","idTo":"11","msgId":"911","ts":1760000000002_i64,"msgType":"chat.undo","content":{"globalMsgId":"910","cliMsgId":"990","srcId":"33","destId":"11"}}]}}),
        );
    }
    if !f.echo_ready.swap(false, Ordering::SeqCst) {
        return None;
    }
    let final_params = f.final_requests.lock().unwrap().last().unwrap().clone();
    let info: Value = serde_json::from_str(final_params["msgInfo"].as_str().unwrap()).unwrap();
    let reference: Value = serde_json::from_str(info["reference"].as_str().unwrap()).unwrap();
    f.echo_sent.store(true, Ordering::SeqCst);
    let mut page = json!({"error_code":0,"data":{"msgs":[{"uidFrom":"11","idTo":"22","msgId":"901","cliMsgId":final_params["clientId"],"ts":1760000000003_i64,"ttl":0,"msgType":"chat.photo","reference":reference,"content":{"title":info["title"],"description":info["title"],"href":info["oriUrl"],"thumb":info["thumbUrl"],"params":{"width":info["width"],"height":info["height"],"hd":info["hdUrl"],"rawUrl":info["oriUrl"]}}}]}});
    if matches!(
        mode,
        OWN_ECHO_FILE_SIZE
            | LOST_ECHO_FILE_SIZE
            | LATE_ECHO_FILE_SIZE
            | OWN_ECHO_FILE_SIZE_STRING
            | GROUP_ENRICHED_ECHO
    ) {
        let encoded_size: u64 = state
            .photo
            .uploads
            .lock()
            .unwrap()
            .iter()
            .map(|(_, bytes)| bytes.len() as u64)
            .sum();
        page["data"]["msgs"][0]["content"]["params"]["fileSize"] =
            json!(declared_photo_size(mode, encoded_size));
    }
    if matches!(
        mode,
        LATE_ECHO_FILE_SIZE | OWN_ECHO_FILE_SIZE_STRING | GROUP_ENRICHED_ECHO
    ) {
        for name in ["width", "height"] {
            let value = page["data"]["msgs"][0]["content"]["params"][name]
                .as_u64()
                .unwrap();
            page["data"]["msgs"][0]["content"]["params"][name] = json!(value.to_string());
        }
        page["data"]["msgs"][0]["content"]["params"] =
            json!(page["data"]["msgs"][0]["content"]["params"].to_string());
    }
    if mode == LOST_WITH_UNBOUND_ECHO {
        page["data"]["msgs"][0]
            .as_object_mut()
            .unwrap()
            .remove("cliMsgId");
    }
    if mode == LATE_ECHO_FILE_SIZE {
        let sequence = f.echo_count.fetch_add(1, Ordering::SeqCst) + 1;
        page["data"]["msgs"].as_array_mut().unwrap().push(json!({"uidFrom":"33","idTo":"11","msgId":(9900+sequence).to_string(),"cliMsgId":(8800+sequence).to_string(),"ts":1760000000010_i64+sequence as i64,"ttl":0,"msgType":"webchat","content":"synthetic photo replay barrier"}));
    }
    if group_mode(mode) {
        let rows = page["data"]
            .as_object_mut()
            .unwrap()
            .remove("msgs")
            .unwrap();
        page["data"]["groupMsgs"] = rows;
        if mode == GROUP_WRONG_ECHO {
            page["data"]["groupMsgs"][0]["idTo"] = json!("44");
        }
        if mode == GROUP_ENRICHED_ECHO {
            *f.echo_metadata.lock().unwrap() =
                Some(page["data"]["groupMsgs"][0]["content"].clone());
            let sequence = f.echo_count.fetch_add(1, Ordering::SeqCst) + 1;
            page["data"]["groupMsgs"].as_array_mut().unwrap().push(json!({"uidFrom":"33","idTo":"22","msgId":(9900+sequence).to_string(),"cliMsgId":(8800+sequence).to_string(),"ts":1760000000010_i64+sequence as i64,"ttl":0,"msgType":"webchat","content":"synthetic enriched group replay barrier"}));
        }
    }
    Some(page)
}
fn response(stream: &mut StreamOwned<ServerConnection, TcpStream>, inner: Value) {
    let cipher =
        SessionCipher::from_base64("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=").unwrap();
    let bytes=serde_json::to_vec(&json!({"error_code":0,"data":cipher.encrypt(&serde_json::to_vec(&inner).unwrap()).unwrap()})).unwrap();
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    let _ = stream.write_all(&bytes);
    let _ = stream.flush();
}
pub(super) fn respond(
    stream: &mut StreamOwned<ServerConnection, TcpStream>,
    state: &Arc<State>,
    mode: u8,
    path: &str,
    headers: &str,
    body: &[u8],
) -> bool {
    let route = path.split('?').next().unwrap();
    if route == "/source.jpg" {
        assert!(headers.starts_with("GET "));
        let lower = headers.to_ascii_lowercase();
        assert!(!lower.contains("cookie:"));
        assert!(!lower.contains("authorization:"));
        state.photo_forward.downloads.fetch_add(1, Ordering::SeqCst);
        if matches!(mode, STALL_DOWNLOAD | GROUP_STALL_DOWNLOAD) {
            state.photo_forward.stalled.store(true, Ordering::SeqCst);
            let deadline = std::time::Instant::now() + Duration::from_secs(6);
            while !state.photo_forward.release.load(Ordering::SeqCst)
                && std::time::Instant::now() < deadline
            {
                std::thread::park_timeout(Duration::from_millis(5));
            }
        }
        let mut png = Vec::new();
        if mode == WRONG_MIME {
            image::DynamicImage::ImageRgb8(image::RgbImage::new(60, 40))
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
        }
        let bytes = if mode == WRONG_MIME {
            &png
        } else {
            jpeg(state)
        };
        let mime = if mode == WRONG_MIME {
            "image/png"
        } else {
            "image/jpeg"
        };
        let _=write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",bytes.len());
        let _ = stream.write_all(bytes);
        let _ = stream.flush();
        return true;
    }
    if !matches!(
        route,
        "/api/conv/autodelete/getConvers"
            | "/api/message/forward"
            | "/api/group/forward"
            | "/api/group/getgi/v2"
            | "/api/group/getmg-v2"
    ) {
        return false;
    }
    let cipher =
        SessionCipher::from_base64("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=").unwrap();
    let form = if route.ends_with("getConvers") || route.ends_with("getgi/v2") {
        path.split_once('?').unwrap().1.as_bytes()
    } else {
        body
    };
    let encoded = url::form_urlencoded::parse(form)
        .find(|(name, _)| name == "params")
        .unwrap()
        .1;
    let params: Value = serde_json::from_slice(&cipher.decrypt(&encoded).unwrap()).unwrap();
    if route.ends_with("getgi/v2") {
        assert!(headers.starts_with("GET "));
        assert_eq!(params["grid"], "22");
        response(
            stream,
            json!({"error_code":0,"data":{"groupId":"22","visibility":if mode==GROUP_VISIBILITY {1}else{0},"e2ee":mode==GROUP_E2EE}}),
        );
        return true;
    }
    if route.ends_with("getmg-v2") {
        assert!(headers.starts_with("POST "));
        assert_eq!(params, json!({"gridVerMap":"{\"22\":0}"}));
        let read = state
            .photo_forward
            .roster_reads
            .fetch_add(1, Ordering::SeqCst);
        let left = mode == GROUP_LEFT || (mode == GROUP_LEFT_FINAL && read >= 2);
        let members = if mode == GROUP_LARGE {
            (11..111)
                .map(|n| json!(format!("{n}_1")))
                .collect::<Vec<_>>()
        } else if left {
            vec![json!("33_1"), json!("44_1")]
        } else {
            vec![json!("11_1"), json!("33_1")]
        };
        response(
            stream,
            json!({"error_code":0,"data":{"gridInfoMap":{"22":{"groupId":"22","type":1,"creatorId":"33","totalMember":members.len(),"memVerList":members,"adminIds":[],"e2ee":mode==GROUP_ROSTER_E2EE,"setting":{"lockSendMsg":mode==GROUP_LOCKED,"lockViewMember":false}}}}}),
        );
        return true;
    }
    if route.ends_with("getConvers") {
        state.forward_ttl_reads.fetch_add(1, Ordering::SeqCst);
        assert_eq!(params, json!({}));
        let convers = match mode {
            SOURCE_TTL => json!([{"destId":"33","isGroup":false,"ttl":60000}]),
            TARGET_TTL => json!([{"destId":"22","isGroup":false,"ttl":60000}]),
            GROUP_TTL => json!([{"destId":"22","isGroup":true,"ttl":60000}]),
            _ => json!([]),
        };
        response(stream, json!({"error_code":0,"data":{"convers":convers}}));
        return true;
    }
    assert!(headers.starts_with("POST "));
    assert_eq!(params["msgType"], 2);
    if group_mode(mode) {
        assert_eq!(route, "/api/group/forward");
        assert_eq!(params["grid"], "22");
        assert_eq!(params["visibility"], 0);
        assert!(params.get("toId").is_none() && params.get("imei").is_none());
    } else {
        assert_eq!(params["toId"], "22");
        assert!(params.get("grid").is_none());
    }
    assert_eq!(params["ttl"], 0);
    assert!(params.get("toIds").is_none());
    state
        .photo_forward
        .final_requests
        .lock()
        .unwrap()
        .push(params.clone());
    state.http_sends.fetch_add(1, Ordering::SeqCst);
    if mode == STALL_FINAL {
        state.photo_forward.stalled.store(true, Ordering::SeqCst);
        let mut byte = [0];
        let _ = stream.read(&mut byte);
        return true;
    }
    if matches!(
        mode,
        OWN_ECHO
            | LOST_WITH_ECHO
            | LOST_WITH_UNBOUND_ECHO
            | OWN_ECHO_FILE_SIZE
            | LOST_ECHO_FILE_SIZE
            | OWN_ECHO_FILE_SIZE_STRING
            | GROUP_OWN_ECHO
            | GROUP_LOST_ECHO
            | GROUP_WRONG_ECHO
            | GROUP_ENRICHED_ECHO
    ) {
        state.photo_forward.echo_ready.store(true, Ordering::SeqCst);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !state.photo_forward.echo_sent.load(Ordering::SeqCst)
            && std::time::Instant::now() < deadline
        {
            std::thread::park_timeout(Duration::from_millis(5));
        }
        assert!(state.photo_forward.echo_sent.load(Ordering::SeqCst));
        std::thread::park_timeout(Duration::from_millis(100));
    }
    if matches!(
        mode,
        LOST_ACK
            | LOST_WITH_ECHO
            | LOST_WITH_UNBOUND_ECHO
            | LOST_ECHO_FILE_SIZE
            | GROUP_LOST_ACK
            | GROUP_LOST_ECHO
            | GROUP_WRONG_ECHO
            | GROUP_ENRICHED_ECHO
    ) {
        return true;
    }
    if matches!(mode, REJECT | GROUP_REJECT) {
        response(stream, json!({"error_code":1234,"data":{}}));
        return true;
    }
    let client = if mode == WRONG_CLIENT {
        "999999999".into()
    } else {
        params["clientId"].clone()
    };
    let mut ack =
        json!({"error_code":0,"data":{"msgId":"901","ts":1760000000003_i64,"clientId":client}});
    ack["data"][if group_mode(mode) { "grid" } else { "toId" }] =
        json!(if mode == GROUP_WRONG_TARGET {
            "44"
        } else {
            "22"
        });
    response(stream, ack);
    true
}

fn photo_parameters(raw: &Value) -> Value {
    match &raw["params"] {
        Value::String(encoded) => serde_json::from_str(encoded).unwrap(),
        params => params.clone(),
    }
}

fn seed_friend(f: &Fixture) {
    let mut store = MessageStore::open(&f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
    store
        .apply_directory_batch(&DirectoryBatch {
            account_id: "11".into(),
            entries: vec![crate::store::directory::DirectoryRecord {
                remote_id: "22".into(),
                is_group: false,
                display_name: "Bạn tổng hợp".into(),
                avatar_url: None,
                is_friend: Some(true),
                is_blocked: Some(false),
                member_count: None,
            }],
            messages: vec![],
            message_info: vec![],
            message_media: vec![],
            message_quotes: vec![],
            observed_at_ms: now_ms(),
        })
        .unwrap();
}
fn seed_group(f: &Fixture) {
    f.state.photo_forward.group.store(true, Ordering::SeqCst);
    let mut store = MessageStore::open(&f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
    store
        .apply_directory_batch(&DirectoryBatch {
            account_id: "11".into(),
            entries: vec![crate::store::directory::DirectoryRecord {
                remote_id: "22".into(),
                is_group: true,
                display_name: "Nhóm tổng hợp".into(),
                avatar_url: None,
                is_friend: None,
                is_blocked: None,
                member_count: Some(2),
            }],
            messages: vec![],
            message_info: vec![],
            message_media: vec![],
            message_quotes: vec![],
            observed_at_ms: now_ms(),
        })
        .unwrap();
}
async fn ready(events: &mut mpsc::Receiver<LiveEvent>, source_already_saved: bool) {
    tokio::time::timeout(Duration::from_secs(6), async {
        let (mut online, mut privacy, mut source) = (false, false, source_already_saved);
        let mut provisional_revision = None;
        while !online || !privacy || !source {
            match events.recv().await.unwrap() {
                LiveEvent::Connection {
                    state: LiveConnection::Online,
                    ..
                } => online = true,
                LiveEvent::PrivacyChanged {
                    status, revision, ..
                } => {
                    // The first announcement contains remembered policy and is
                    // explicitly unconfirmed, including when its status is Ready.
                    if let Some(initial) = provisional_revision {
                        privacy = status == LivePrivacyStatus::Ready && revision > initial;
                    } else {
                        provisional_revision = Some(revision);
                    }
                }
                LiveEvent::Received { message, .. } if message.id == "910" => {
                    assert_eq!(message.thread_id, "d:33");
                    assert!(
                        message.reply_reference().is_none(),
                        "photo forwarding must never enable media replies"
                    );
                    source = true;
                }
                LiveEvent::Fault { error, .. } => panic!("photo forward startup: {error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
}
fn command(request_id: u64) -> LiveCommand {
    command_to(request_id, "d:22")
}
fn command_to(request_id: u64, target: &str) -> LiveCommand {
    LiveCommand::ForwardPhoto {
        request_id,
        source_thread: "d:33".into(),
        source_message_id: "910".into(),
        target_thread: target.into(),
    }
}
async fn terminal(
    events: &mut mpsc::Receiver<LiveEvent>,
    request: u64,
    fixture: &Fixture,
) -> (PhotoForwardOutcome, Vec<crate::domain::Message>) {
    let target = if fixture.state.photo_forward.group.load(Ordering::SeqCst) {
        "g:22"
    } else {
        "d:22"
    };
    let mut last_phase = None;
    let result = tokio::time::timeout(Duration::from_secs(12), async {
        let mut accepted = Vec::new();
        loop {
            match events.recv().await.unwrap() {
                LiveEvent::FileAccepted {
                    kind: TransferKind::Photo,
                    request_id,
                    message,
                    ..
                } if request_id == request => {
                    assert_eq!(message.thread_id, target);
                    assert!(message.reply_reference().is_none());
                    accepted.push(message);
                }
                LiveEvent::PhotoForwardProgress {
                    request_id,
                    source_thread,
                    source_message_id,
                    target_thread,
                    phase,
                    uploaded,
                    total,
                    ..
                } if request_id == request => {
                    last_phase = Some(phase);
                    assert_eq!(source_thread, "d:33");
                    assert_eq!(source_message_id, "910");
                    assert_eq!(target_thread, target);
                    assert!(uploaded <= total);
                }
                LiveEvent::PhotoForwardFinished {
                    request_id,
                    source_thread,
                    source_message_id,
                    target_thread,
                    outcome,
                    ..
                } if request_id == request => {
                    assert_eq!(source_thread, "d:33");
                    assert_eq!(source_message_id, "910");
                    assert_eq!(target_thread, target);
                    return (outcome, accepted);
                }
                LiveEvent::Sent { .. } | LiveEvent::SendSettled { .. } => {
                    panic!("photo forwarding cannot settle text drafts")
                }
                LiveEvent::Fault { error, .. } => panic!("photo forward: {error}"),
                _ => {}
            }
        }
    })
    .await;
    result.unwrap_or_else(|_| panic!("synthetic forward request {request} timed out: last_phase={last_phase:?}, downloads={}, upload_chunks={}, final_posts={}, metadata_pages={}, ttl_reads={}",
        fixture.state.photo_forward.downloads.load(Ordering::SeqCst), fixture.state.photo.uploads.lock().unwrap().len(),
        fixture.state.photo_forward.final_requests.lock().unwrap().len(), fixture.state.photo.eligibility_requests.load(Ordering::SeqCst), fixture.state.forward_ttl_reads.load(Ordering::SeqCst)))
}
async fn wait_stalled(f: &Fixture) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !f.state.photo_forward.stalled.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("synthetic forward did not reach stall: downloads={}, upload_chunks={}, final_posts={}, metadata_pages={}, ttl_reads={}",
        f.state.photo_forward.downloads.load(Ordering::SeqCst), f.state.photo.uploads.lock().unwrap().len(), f.state.photo_forward.final_requests.lock().unwrap().len(), f.state.photo.eligibility_requests.load(Ordering::SeqCst), f.state.forward_ttl_reads.load(Ordering::SeqCst)));
}

#[tokio::test]
async fn photo_forward_group_tls_receipts_own_push_and_unknown_restart_stay_scoped() {
    for (mode, expected) in [
        (GROUP_ACCEPT, PhotoForwardOutcome::Accepted),
        (GROUP_REJECT, PhotoForwardOutcome::Rejected),
        (GROUP_LOST_ACK, PhotoForwardOutcome::Unknown),
        (GROUP_WRONG_TARGET, PhotoForwardOutcome::Unknown),
        (GROUP_OWN_ECHO, PhotoForwardOutcome::Accepted),
        (GROUP_LOST_ECHO, PhotoForwardOutcome::Accepted),
        (GROUP_WRONG_ECHO, PhotoForwardOutcome::Unknown),
    ] {
        let f = Fixture::new(Reply::PhotoForward(mode));
        seed_group(&f);
        let (commands, rx) = mpsc::channel(16);
        let (tx, mut events) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(false);
        let task = tokio::spawn(run_with_transports(
            f.profile.clone(),
            f.photo_session(false),
            rx,
            tx,
            Arc::new(|| {}),
            cancel,
            f.transports(),
        ));
        ready(&mut events, false).await;
        commands.send(command_to(920, "g:22")).await.unwrap();
        let (outcome, accepted) = terminal(&mut events, 920, &f).await;
        assert_eq!(outcome, expected, "group mode {mode}");
        assert_eq!(
            accepted.len(),
            usize::from(expected == PhotoForwardOutcome::Accepted)
        );
        assert_eq!(f.state.photo_forward.downloads.load(Ordering::SeqCst), 1);
        assert_eq!(f.state.photo_forward.roster_reads.load(Ordering::SeqCst), 3);
        assert_eq!(f.state.photo.eligibility_requests.load(Ordering::SeqCst), 3);
        let uploads = f.state.photo.uploads.lock().unwrap().clone();
        assert_eq!(uploads.len(), 1);
        assert_eq!(uploads[0].0["grid"], "22");
        assert!(uploads[0].0.get("toId").is_none() && uploads[0].0.get("toid").is_none());
        assert_eq!(
            f.state.photo_forward.final_requests.lock().unwrap().len(),
            1
        );
        stop.send(true).unwrap();
        task.await.unwrap();
        let db =
            rusqlite::Connection::open(f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
        let state: String = db
            .query_row(
                "SELECT state FROM photo_forward_outbox WHERE thread_id='g:22'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            state,
            match expected {
                PhotoForwardOutcome::Accepted => "accepted",
                PhotoForwardOutcome::Rejected => "rejected",
                _ => "unknown",
            }
        );
        let wrong_direct:i64=db.query_row("SELECT count(*) FROM messages WHERE account_id='11' AND thread_id='d:22' AND message_id='901'",[],|r|r.get(0)).unwrap();
        assert_eq!(
            wrong_direct, 0,
            "group acknowledgement crossed direct ID namespace"
        );
        let canonical:i64=db.query_row("SELECT count(*) FROM messages WHERE account_id='11' AND thread_id='g:22' AND message_id='901'",[],|r|r.get(0)).unwrap();
        assert_eq!(
            canonical,
            i64::from(expected == PhotoForwardOutcome::Accepted)
        );
        drop(db);
        if expected == PhotoForwardOutcome::Unknown {
            let (commands, rx) = mpsc::channel(16);
            let (tx, mut events) = mpsc::channel(128);
            let (stop, cancel) = watch::channel(false);
            let task = tokio::spawn(run_with_transports(
                f.profile.clone(),
                f.photo_session(false),
                rx,
                tx,
                Arc::new(|| {}),
                cancel,
                f.transports(),
            ));
            ready(&mut events, true).await;
            commands.send(command_to(921, "g:22")).await.unwrap();
            assert_eq!(
                terminal(&mut events, 921, &f).await.0,
                PhotoForwardOutcome::Unavailable
            );
            assert_eq!(f.state.photo_forward.downloads.load(Ordering::SeqCst), 1);
            assert_eq!(
                f.state.photo_forward.final_requests.lock().unwrap().len(),
                1
            );
            stop.send(true).unwrap();
            task.await.unwrap();
        }
    }
}

#[tokio::test]
async fn photo_forward_group_tls_fresh_roster_legacy_ttl_and_final_membership_are_required() {
    for mode in [
        GROUP_LOCKED,
        GROUP_LEFT,
        GROUP_LARGE,
        GROUP_E2EE,
        GROUP_VISIBILITY,
        GROUP_SOURCE_E2EE,
        GROUP_TTL,
        GROUP_LEFT_FINAL,
        GROUP_ROSTER_E2EE,
    ] {
        let f = Fixture::new(Reply::PhotoForward(mode));
        seed_group(&f);
        let (commands, rx) = mpsc::channel(16);
        let (tx, mut events) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(false);
        let task = tokio::spawn(run_with_transports(
            f.profile.clone(),
            f.photo_session(false),
            rx,
            tx,
            Arc::new(|| {}),
            cancel,
            f.transports(),
        ));
        ready(&mut events, false).await;
        commands.send(command_to(922, "g:22")).await.unwrap();
        assert_eq!(
            terminal(&mut events, 922, &f).await.0,
            PhotoForwardOutcome::Unavailable,
            "group refusal mode {mode}"
        );
        assert!(f
            .state
            .photo_forward
            .final_requests
            .lock()
            .unwrap()
            .is_empty());
        assert_eq!(
            f.state.photo_forward.downloads.load(Ordering::SeqCst),
            usize::from(mode == GROUP_LEFT_FINAL)
        );
        if mode == GROUP_LEFT_FINAL {
            assert_eq!(f.state.photo.uploads.lock().unwrap().len(), 1);
            assert_eq!(f.state.photo_forward.roster_reads.load(Ordering::SeqCst), 3);
        } else {
            assert!(f.state.photo.uploads.lock().unwrap().is_empty());
        }
        if mode == GROUP_SOURCE_E2EE {
            assert_eq!(
                f.state.photo.eligibility_requests.load(Ordering::SeqCst),
                2,
                "the entire paginated source snapshot must be checked"
            );
        }
        stop.send(true).unwrap();
        task.await.unwrap();
    }
}

#[tokio::test]
async fn photo_forward_group_tls_cancel_requires_group_namespace_and_exact_source_scope() {
    let f = Fixture::new(Reply::PhotoForward(GROUP_STALL_DOWNLOAD));
    seed_group(&f);
    let (commands, rx) = mpsc::channel(16);
    let (tx, mut events) = mpsc::channel(128);
    let (stop, cancel) = watch::channel(false);
    let task = tokio::spawn(run_with_transports(
        f.profile.clone(),
        f.photo_session(false),
        rx,
        tx,
        Arc::new(|| {}),
        cancel,
        f.transports(),
    ));
    ready(&mut events, false).await;
    commands.send(command_to(923, "g:22")).await.unwrap();
    wait_stalled(&f).await;
    // Same remote ID in the direct namespace is a different destination.
    commands
        .send(LiveCommand::CancelPhotoForward {
            request_id: 923,
            source_thread: "d:33".into(),
            source_message_id: "910".into(),
            target_thread: "d:22".into(),
        })
        .await
        .unwrap();
    commands
        .send(LiveCommand::Load {
            generation: 992,
            thread: "d:22".into(),
            before: None,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match events.recv().await.unwrap() {
                LiveEvent::Page {
                    generation: 992, ..
                } => break,
                LiveEvent::PhotoForwardFinished {
                    request_id: 923, ..
                } => panic!("direct cancel crossed group scope"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    commands
        .send(LiveCommand::CancelPhotoForward {
            request_id: 923,
            source_thread: "d:33".into(),
            source_message_id: "910".into(),
            target_thread: "g:22".into(),
        })
        .await
        .unwrap();
    f.state.photo_forward.release.store(true, Ordering::SeqCst);
    assert_eq!(
        terminal(&mut events, 923, &f).await.0,
        PhotoForwardOutcome::Cancelled
    );
    assert!(f.state.photo.uploads.lock().unwrap().is_empty());
    assert!(f
        .state
        .photo_forward
        .final_requests
        .lock()
        .unwrap()
        .is_empty());
    stop.send(true).unwrap();
    task.await.unwrap();
}

#[tokio::test]
async fn photo_forward_group_tls_enriched_lost_http_echo_survives_replay_and_reopen() {
    let f = Fixture::new(Reply::PhotoForward(GROUP_ENRICHED_ECHO));
    seed_group(&f);
    let (commands, rx) = mpsc::channel(16);
    let (tx, mut events) = mpsc::channel(128);
    let (stop, cancel) = watch::channel(false);
    let task = tokio::spawn(run_with_transports(
        f.profile.clone(),
        f.photo_session(false),
        rx,
        tx,
        Arc::new(|| {}),
        cancel,
        f.transports(),
    ));
    ready(&mut events, false).await;
    commands.send(command_to(924, "g:22")).await.unwrap();
    assert_eq!(
        terminal(&mut events, 924, &f).await.0,
        PhotoForwardOutcome::Accepted
    );
    let expected = f
        .state
        .photo_forward
        .echo_metadata
        .lock()
        .unwrap()
        .clone()
        .unwrap();
    assert!(expected["params"].is_string());
    assert!(photo_parameters(&expected)["width"].is_string());
    let bytes: u64 = f
        .state
        .photo
        .uploads
        .lock()
        .unwrap()
        .iter()
        .map(|(_, bytes)| bytes.len() as u64)
        .sum();
    assert_eq!(photo_parameters(&expected)["fileSize"], bytes + 17);
    // A later identical authenticated push must preserve exactly the server's
    // representation, not replace it with reconstructed numeric parameters.
    f.state
        .photo_forward
        .echo_ready
        .store(true, Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            match events.recv().await.unwrap() {
                LiveEvent::Received { message, .. }
                    if message.id == "9902" && message.thread_id == "g:22" =>
                {
                    break
                }
                LiveEvent::Fault { error, .. } => panic!("group replay: {error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    stop.send(true).unwrap();
    task.await.unwrap();
    let read_raw = || {
        let db =
            rusqlite::Connection::open(f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
        let raw:String=db.query_row("SELECT metadata FROM message_media WHERE account_id='11' AND thread_id='g:22' AND message_id='901'",[],|r|r.get(0)).unwrap();
        serde_json::from_str::<Value>(&raw).unwrap()
    };
    assert_eq!(read_raw(), expected);
    let (commands, rx) = mpsc::channel(16);
    let (tx, mut events) = mpsc::channel(128);
    let (stop, cancel) = watch::channel(false);
    let task = tokio::spawn(run_with_transports(
        f.profile.clone(),
        f.photo_session(false),
        rx,
        tx,
        Arc::new(|| {}),
        cancel,
        f.transports(),
    ));
    ready(&mut events, true).await;
    commands
        .send(LiveCommand::Load {
            generation: 993,
            thread: "g:22".into(),
            before: None,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if matches!(
                events.recv().await.unwrap(),
                LiveEvent::Page {
                    generation: 993,
                    ..
                }
            ) {
                break;
            }
        }
    })
    .await
    .unwrap();
    stop.send(true).unwrap();
    task.await.unwrap();
    assert_eq!(read_raw(), expected);
    assert_eq!(f.state.photo_forward.downloads.load(Ordering::SeqCst), 1);
    assert_eq!(
        f.state.photo_forward.final_requests.lock().unwrap().len(),
        1
    );
}

#[tokio::test]
async fn photo_forward_tls_reuploads_before_file_forward_and_binds_receipt_reference_and_unknown_restart(
) {
    for (mode, expected) in [
        (ACCEPT, PhotoForwardOutcome::Accepted),
        (REJECT, PhotoForwardOutcome::Rejected),
        (LOST_ACK, PhotoForwardOutcome::Unknown),
        (WRONG_CLIENT, PhotoForwardOutcome::Unknown),
        (OWN_ECHO, PhotoForwardOutcome::Accepted),
        (LOST_WITH_ECHO, PhotoForwardOutcome::Accepted),
        (LOST_WITH_UNBOUND_ECHO, PhotoForwardOutcome::Unknown),
        (OWN_ECHO_FILE_SIZE, PhotoForwardOutcome::Accepted),
        (LOST_ECHO_FILE_SIZE, PhotoForwardOutcome::Accepted),
        (OWN_ECHO_FILE_SIZE_STRING, PhotoForwardOutcome::Accepted),
    ] {
        let f = Fixture::new(Reply::PhotoForward(mode));
        seed_friend(&f);
        let (commands, rx) = mpsc::channel(16);
        let (tx, mut events) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(false);
        let task = tokio::spawn(run_with_transports(
            f.profile.clone(),
            f.photo_session(false),
            rx,
            tx,
            Arc::new(|| {}),
            cancel,
            f.transports(),
        ));
        ready(&mut events, false).await;
        commands.send(command(810)).await.unwrap();
        let (outcome, accepted) = terminal(&mut events, 810, &f).await;
        assert_eq!(outcome, expected, "mode {mode}");
        assert_eq!(
            accepted.len(),
            usize::from(expected == PhotoForwardOutcome::Accepted)
        );
        assert_eq!(f.state.photo_forward.downloads.load(Ordering::SeqCst), 1);
        let uploads = f.state.photo.uploads.lock().unwrap().clone();
        assert_eq!(uploads.len(), 1);
        assert!(!uploads[0].1.is_empty());
        assert_eq!(uploads[0].0["totalSize"], uploads[0].1.len() as u64);
        assert_eq!(
            image::guess_format(&uploads[0].1).unwrap(),
            image::ImageFormat::Jpeg
        );
        let finals = f.state.photo_forward.final_requests.lock().unwrap().clone();
        assert_eq!(finals.len(), 1);
        assert!(
            f.state.photo.finals.lock().unwrap().is_empty(),
            "forwarding must not call photo_original/send"
        );
        let info: Value = serde_json::from_str(finals[0]["msgInfo"].as_str().unwrap()).unwrap();
        assert_eq!(info["oriUrl"], "https://files.example.test/uploaded");
        assert_eq!(info["normalUrl"], info["oriUrl"]);
        assert_eq!(info["hdUrl"], info["oriUrl"]);
        assert!(info.get("photoId").is_none());
        assert!(info.get("properties").is_none());
        assert_eq!(info["width"], 60);
        assert_eq!(info["height"], 40);
        let reference: Value = serde_json::from_str(info["reference"].as_str().unwrap()).unwrap();
        assert_eq!(reference["type"], 3);
        let reference_data: Value =
            serde_json::from_str(reference["data"].as_str().unwrap()).unwrap();
        assert_eq!(reference_data["fwLvl"], 1);
        assert_eq!(reference_data["ts"], 1760000000001_i64);
        assert_eq!(reference_data["rootMsgRef"]["id"], reference_data["id"]);
        stop.send(true).unwrap();
        task.await.unwrap();
        let db =
            rusqlite::Connection::open(f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
        let state: String = db
            .query_row("SELECT state FROM photo_forward_outbox", [], |r| r.get(0))
            .unwrap();
        let resource_size: u64 = db
            .query_row("SELECT resource_size FROM photo_forward_outbox", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            resource_size,
            declared_photo_size(
                mode,
                uploads.iter().map(|(_, bytes)| bytes.len() as u64).sum()
            )
        );
        assert_eq!(
            state,
            match expected {
                PhotoForwardOutcome::Accepted => "accepted",
                PhotoForwardOutcome::Rejected => "rejected",
                _ => "unknown",
            }
        );
        let source_original:String=db.query_row("SELECT metadata FROM message_media WHERE account_id='11' AND thread_id='d:33' AND message_id='910'",[],|r|r.get(0)).unwrap();
        assert!(source_original.contains("https://synthetic.zdn.vn/source.jpg"));
        assert!(!source_original.contains("https://files.example.test/uploaded"));
        if expected == PhotoForwardOutcome::Accepted {
            assert_eq!(accepted[0].id, "901");
            assert!(
                matches!(&accepted[0].media,Some(crate::domain::MediaDescriptor::Photo(photo)) if photo.original_url.as_deref()==Some("https://files.example.test/uploaded"))
            );
            let count:i64=db.query_row("SELECT count(*) FROM messages WHERE account_id='11' AND thread_id='d:22' AND message_id='901'",[],|r|r.get(0)).unwrap();
            assert_eq!(count, 1);
            if matches!(
                mode,
                OWN_ECHO_FILE_SIZE | LOST_ECHO_FILE_SIZE | OWN_ECHO_FILE_SIZE_STRING
            ) {
                let raw:String=db.query_row("SELECT metadata FROM message_media WHERE account_id='11' AND thread_id='d:22' AND message_id='901'",[],|r|r.get(0)).unwrap();
                let full: Value = serde_json::from_str(&raw).unwrap();
                if mode == OWN_ECHO_FILE_SIZE_STRING {
                    assert!(full["params"].is_string());
                    assert!(photo_parameters(&full)["width"].is_string());
                }
                assert_eq!(
                    photo_parameters(&full)["fileSize"],
                    declared_photo_size(
                        mode,
                        uploads
                            .iter()
                            .map(|(_, bytes)| bytes.len() as u64)
                            .sum::<u64>()
                    )
                );
            }
        }
        // No automatic resume; an explicit attempt after uncertainty cannot download again.
        let (commands, rx) = mpsc::channel(16);
        let (tx, mut events) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(false);
        let task = tokio::spawn(run_with_transports(
            f.profile.clone(),
            f.photo_session(false),
            rx,
            tx,
            Arc::new(|| {}),
            cancel,
            f.transports(),
        ));
        ready(&mut events, true).await;
        if expected == PhotoForwardOutcome::Unknown {
            commands.send(command(811)).await.unwrap();
            assert_eq!(
                terminal(&mut events, 811, &f).await.0,
                PhotoForwardOutcome::Unavailable
            );
        }
        commands
            .send(LiveCommand::Load {
                generation: 990,
                thread: "d:22".into(),
                before: None,
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if matches!(
                    events.recv().await.unwrap(),
                    LiveEvent::Page {
                        generation: 990,
                        ..
                    }
                ) {
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(f.state.photo_forward.downloads.load(Ordering::SeqCst), 1);
        assert_eq!(
            f.state.photo_forward.final_requests.lock().unwrap().len(),
            1
        );
        stop.send(true).unwrap();
        task.await.unwrap();
    }
}

#[tokio::test]
async fn photo_forward_tls_refuses_ttl_hidden_secure_album_and_non_jpeg_before_final_dispatch() {
    for mode in [
        SOURCE_TTL,
        TARGET_TTL,
        HIDDEN_TARGET,
        SECURE_SOURCE,
        ALBUM_SOURCE,
        WRONG_MIME,
        E2EE_SOURCE,
        E2EE_TARGET,
        PROPERTIES_SOURCE,
        PREVIEW_SOURCE,
        SOURCE_E2EE_LATER_PAGE,
        SOURCE_PENDING_LATER_PAGE,
        NO_TTL_SOURCE,
    ] {
        let f = Fixture::new(Reply::PhotoForward(mode));
        seed_friend(&f);
        if mode == HIDDEN_TARGET {
            f.state.privacy_policy.store(1, Ordering::SeqCst);
        }
        if mode == E2EE_SOURCE {
            f.state.eligibility_mode.store(22, Ordering::SeqCst);
        }
        if mode == E2EE_TARGET {
            f.state.eligibility_mode.store(21, Ordering::SeqCst);
        }
        let (commands, rx) = mpsc::channel(16);
        let (tx, mut events) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(false);
        let task = tokio::spawn(run_with_transports(
            f.profile.clone(),
            f.photo_session(false),
            rx,
            tx,
            Arc::new(|| {}),
            cancel,
            f.transports(),
        ));
        ready(&mut events, false).await;
        commands.send(command(812)).await.unwrap();
        assert_eq!(
            terminal(&mut events, 812, &f).await.0,
            PhotoForwardOutcome::Unavailable,
            "mode {mode}"
        );
        assert!(f.state.photo.uploads.lock().unwrap().is_empty());
        assert!(f
            .state
            .photo_forward
            .final_requests
            .lock()
            .unwrap()
            .is_empty());
        assert_eq!(
            f.state.photo_forward.downloads.load(Ordering::SeqCst),
            usize::from(mode == WRONG_MIME)
        );
        if matches!(mode, SOURCE_E2EE_LATER_PAGE | SOURCE_PENDING_LATER_PAGE) {
            assert!(
                f.state.photo.eligibility_requests.load(Ordering::SeqCst) >= 2,
                "Both metadata pages must be consumed before ordinary eligibility is decided"
            );
        }
        stop.send(true).unwrap();
        task.await.unwrap();
    }
}

#[tokio::test]
async fn photo_forward_tls_cancel_privacy_and_source_recall_during_download_stop_before_upload() {
    for action in 0..3 {
        let f = Fixture::new(Reply::PhotoForward(STALL_DOWNLOAD));
        seed_friend(&f);
        let (commands, rx) = mpsc::channel(16);
        let (tx, mut events) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(false);
        let task = tokio::spawn(run_with_transports(
            f.profile.clone(),
            f.photo_session(false),
            rx,
            tx,
            Arc::new(|| {}),
            cancel,
            f.transports(),
        ));
        ready(&mut events, false).await;
        commands.send(command(813)).await.unwrap();
        wait_stalled(&f).await;
        // A stale cancel with the wrong recipient cannot stop or retarget this request.
        commands
            .send(LiveCommand::CancelPhotoForward {
                request_id: 813,
                source_thread: "d:33".into(),
                source_message_id: "910".into(),
                target_thread: "d:44".into(),
            })
            .await
            .unwrap();
        commands
            .send(LiveCommand::Load {
                generation: 991,
                thread: "d:44".into(),
                before: None,
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events.recv().await.unwrap() {
                    LiveEvent::Page {
                        generation: 991, ..
                    } => break,
                    LiveEvent::PhotoForwardFinished {
                        request_id: 813, ..
                    } => panic!("stale cancel crossed scope"),
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
        match action {
            0 => commands
                .send(LiveCommand::CancelPhotoForward {
                    request_id: 813,
                    source_thread: "d:33".into(),
                    source_message_id: "910".into(),
                    target_thread: "d:22".into(),
                })
                .await
                .unwrap(),
            1 => {
                f.state.privacy_policy.store(1, Ordering::SeqCst);
                commands.send(LiveCommand::RefreshPrivacy).await.unwrap();
            }
            _ => {
                f.state.photo_forward.recall.store(true, Ordering::SeqCst);
                tokio::time::timeout(Duration::from_secs(3), async {
                    loop {
                        match events.recv().await.unwrap() {
                            LiveEvent::Recalled { message_id, .. } if message_id == "910" => break,
                            LiveEvent::Fault { error, .. } => panic!("synthetic source recall fault: {error}"),
                            _ => {}
                        }
                    }
                }).await.unwrap_or_else(|_| panic!("synthetic source recall not materialized: notice_produced={}, socket_closed={}, final_posts={}",
                    f.state.photo_forward.recall_sent.load(Ordering::SeqCst), f.state.closed.load(Ordering::SeqCst), f.state.photo_forward.final_requests.lock().unwrap().len()));
            }
        }
        f.state.photo_forward.release.store(true, Ordering::SeqCst);
        let outcome = terminal(&mut events, 813, &f).await.0;
        assert!(
            matches!(
                outcome,
                PhotoForwardOutcome::Cancelled | PhotoForwardOutcome::Unavailable
            ),
            "action {action}: {outcome:?}"
        );
        assert!(f.state.photo.uploads.lock().unwrap().is_empty());
        assert!(f
            .state
            .photo_forward
            .final_requests
            .lock()
            .unwrap()
            .is_empty());
        stop.send(true).unwrap();
        task.await.unwrap();
    }
}

#[tokio::test]
async fn photo_forward_tls_cancel_after_final_post_remains_unknown_and_never_retries() {
    let f = Fixture::new(Reply::PhotoForward(STALL_FINAL));
    seed_friend(&f);
    let (commands, rx) = mpsc::channel(16);
    let (tx, mut events) = mpsc::channel(128);
    let (stop, cancel) = watch::channel(false);
    let task = tokio::spawn(run_with_transports(
        f.profile.clone(),
        f.photo_session(false),
        rx,
        tx,
        Arc::new(|| {}),
        cancel,
        f.transports(),
    ));
    ready(&mut events, false).await;
    commands.send(command(814)).await.unwrap();
    wait_stalled(&f).await;
    commands
        .send(LiveCommand::CancelPhotoForward {
            request_id: 814,
            source_thread: "d:33".into(),
            source_message_id: "910".into(),
            target_thread: "d:22".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        terminal(&mut events, 814, &f).await.0,
        PhotoForwardOutcome::Unknown
    );
    commands.send(command(815)).await.unwrap();
    assert_eq!(
        terminal(&mut events, 815, &f).await.0,
        PhotoForwardOutcome::Unavailable
    );
    assert_eq!(
        f.state.photo_forward.final_requests.lock().unwrap().len(),
        1
    );
    assert_eq!(f.state.photo_forward.downloads.load(Ordering::SeqCst), 1);
    stop.send(true).unwrap();
    task.await.unwrap();
}

#[tokio::test]
async fn photo_forward_tls_later_enriched_own_push_preserves_exact_server_metadata_across_replay_restart(
) {
    let f = Fixture::new(Reply::PhotoForward(LATE_ECHO_FILE_SIZE));
    seed_friend(&f);
    let (commands, rx) = mpsc::channel(16);
    let (tx, mut events) = mpsc::channel(128);
    let (stop, cancel) = watch::channel(false);
    let task = tokio::spawn(run_with_transports(
        f.profile.clone(),
        f.photo_session(false),
        rx,
        tx,
        Arc::new(|| {}),
        cancel,
        f.transports(),
    ));
    ready(&mut events, false).await;
    commands.send(command(816)).await.unwrap();
    assert_eq!(
        terminal(&mut events, 816, &f).await.0,
        PhotoForwardOutcome::Accepted
    );
    let path = f.profile.paths.data_dir.join("messages.sqlite");
    let encoded_size: u64 = f
        .state
        .photo
        .uploads
        .lock()
        .unwrap()
        .iter()
        .map(|(_, bytes)| bytes.len() as u64)
        .sum();
    for replay in 0..2 {
        f.state
            .photo_forward
            .echo_sent
            .store(false, Ordering::SeqCst);
        f.state
            .photo_forward
            .echo_ready
            .store(true, Ordering::SeqCst);
        let mut barrier_received = false;
        tokio::time::timeout(Duration::from_secs(4),async {
            loop {
                while let Ok(event)=events.try_recv() {
                    match event {
                        LiveEvent::Fault {error,..}=>panic!("benign photo size enrichment cannot fault receive: {error}"),
                        LiveEvent::Received {message,..} if message.id==(9901+replay).to_string()=>barrier_received=true,
                        _=>{}
                    }
                }
                let db=rusqlite::Connection::open(&path).unwrap();
                let raw:String=db.query_row("SELECT metadata FROM message_media WHERE account_id='11' AND thread_id='d:22' AND message_id='901'",[],|r|r.get(0)).unwrap();
                let raw:Value=serde_json::from_str(&raw).unwrap();
                if barrier_received && f.state.photo_forward.echo_sent.load(Ordering::SeqCst) && photo_parameters(&raw)["fileSize"]==encoded_size {break;}
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.unwrap();
        // Let the actor cross a receive/command turn after the server sent this replay.
        commands
            .send(LiveCommand::Load {
                generation: 992 + replay,
                thread: "d:22".into(),
                before: None,
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events.recv().await.unwrap() {
                    LiveEvent::Page { generation, .. } if generation == 992 + replay => break,
                    LiveEvent::Fault { error, .. } => {
                        panic!("benign enriched photo replay fault: {error}")
                    }
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
    }
    stop.send(true).unwrap();
    task.await.unwrap();
    let canonical = {
        let db = rusqlite::Connection::open(&path).unwrap();
        let count:i64=db.query_row("SELECT count(*) FROM messages WHERE account_id='11' AND thread_id='d:22' AND message_id='901'",[],|r|r.get(0)).unwrap();
        assert_eq!(count, 1);
        let raw:String=db.query_row("SELECT metadata FROM message_media WHERE account_id='11' AND thread_id='d:22' AND message_id='901'",[],|r|r.get(0)).unwrap();
        let parsed: Value = serde_json::from_str(&raw).unwrap();
        assert!(parsed["params"].is_string());
        assert!(photo_parameters(&parsed)["width"].is_string());
        raw
    };
    let (commands, rx) = mpsc::channel(16);
    let (tx, mut events) = mpsc::channel(128);
    let (stop, cancel) = watch::channel(false);
    let task = tokio::spawn(run_with_transports(
        f.profile.clone(),
        f.photo_session(false),
        rx,
        tx,
        Arc::new(|| {}),
        cancel,
        f.transports(),
    ));
    ready(&mut events, true).await;
    commands
        .send(LiveCommand::Load {
            generation: 995,
            thread: "d:22".into(),
            before: None,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match events.recv().await.unwrap() {
                LiveEvent::Page {
                    generation: 995, ..
                } => break,
                LiveEvent::Fault { error, .. } => panic!("enriched photo restart fault: {error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    let after:String=db.query_row("SELECT metadata FROM message_media WHERE account_id='11' AND thread_id='d:22' AND message_id='901'",[],|r|r.get(0)).unwrap();
    assert_eq!(after, canonical);
    assert_eq!(
        f.state.photo_forward.final_requests.lock().unwrap().len(),
        1
    );
    assert_eq!(f.state.photo_forward.downloads.load(Ordering::SeqCst), 1);
    stop.send(true).unwrap();
    task.await.unwrap();
}

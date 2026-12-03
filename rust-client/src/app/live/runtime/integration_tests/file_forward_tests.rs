//! Ordinary FILE-forward witnesses; every CDN/HTTP/WebSocket request stays local.
use super::*;
use crate::app::live::FileForwardOutcome;

const ACCEPT: u8 = 90;
const REJECT: u8 = 91;
const LOST_ACK: u8 = 92;
const WRONG_CLIENT: u8 = 93;
const LOST_OWN_ECHO: u8 = 94;
const LOST_UNBOUND_ECHO: u8 = 95;
const BAD_MD5: u8 = 96;
const BAD_LENGTH: u8 = 97;
const OVERFLOW: u8 = 98;
const SOURCE_TTL: u8 = 99;
const TARGET_TTL: u8 = 100;
const SOURCE_E2EE_LATER: u8 = 101;
const TARGET_E2EE: u8 = 102;
const STALL_BODY: u8 = 103;
const NO_TTL: u8 = 104;
const UNSUPPORTED_SOURCE: u8 = 105;
const STALL_HEADERS: u8 = 106;
const STALL_FINAL: u8 = 107;
const WRONG_RESOURCE: u8 = 108;
const HTTP_THEN_ECHO: u8 = 109;
const OWN_THEN_HTTP: u8 = 110;
const SOURCE_RECALLED: u8 = 111;
const SOURCE_ID_HTTP_THEN_OLD: u8 = 112;
const SOURCE_ID_OWN_THEN_FRESH: u8 = 113;
const SOURCE_ID_LOST_OLD: u8 = 114;
const SOURCE_ID_LOST_FRESH: u8 = 115;
const SOURCE_ID_WRONG_TOP: u8 = 116;
const SOURCE_ID_MISSING: u8 = 117;
const SOURCE_ID_WRONG_PARAMS: u8 = 118;
const SOURCE_ID_LOST_ACK: u8 = 119;
const SOURCE_ID_TOP_ONLY: u8 = 120;
const SOURCE_ID_HTTP_ONLY: u8 = 121;
const GROUP_ACCEPT: u8 = 122;
const GROUP_REJECT: u8 = 123;
const GROUP_LOST_ACK: u8 = 124;
const GROUP_WRONG_TARGET: u8 = 125;
const GROUP_OWN_ECHO: u8 = 126;
const GROUP_LOST_OLD_ECHO: u8 = 127;
const GROUP_HTTP_THEN_ECHO: u8 = 128;
const GROUP_WRONG_ECHO: u8 = 129;
const GROUP_LOCKED: u8 = 130;
const GROUP_LEFT: u8 = 131;
const GROUP_LARGE: u8 = 132;
const GROUP_E2EE: u8 = 133;
const GROUP_VISIBILITY: u8 = 134;
const GROUP_SOURCE_E2EE: u8 = 135;
const GROUP_TTL: u8 = 136;
const GROUP_LEFT_UPLOAD: u8 = 137;
const GROUP_LEFT_FINAL: u8 = 138;
const GROUP_STALL_DOWNLOAD: u8 = 139;
const GROUP_ROSTER_E2EE: u8 = 140;
const GROUP_SOURCE_RECALLED: u8 = 141;
fn group_mode(mode: u8) -> bool {
    (GROUP_ACCEPT..=GROUP_SOURCE_RECALLED).contains(&mode)
}
pub(super) fn fixture_mode(mode: u8) -> bool {
    (ACCEPT..=GROUP_SOURCE_RECALLED).contains(&mode)
}

#[derive(Default)]
pub(super) struct ForwardState {
    downloads: AtomicUsize,
    roster_reads: AtomicUsize,
    final_requests: Mutex<Vec<Value>>,
    echo_ready: AtomicBool,
    echo_sent: AtomicBool,
    stalled: AtomicBool,
    release: AtomicBool,
    echo_content: Mutex<Option<Value>>,
    echo_sequence: AtomicUsize,
    recall_ready: AtomicBool,
}
fn source_bytes() -> Vec<u8> {
    (0..150123).map(|index| (index % 251) as u8).collect()
}
fn source_checksum() -> String {
    use md5::{Digest, Md5};
    format!("{:x}", Md5::digest(source_bytes()))
}
pub(super) fn source_page(mode: u8) -> Value {
    let mut params = json!({"fileSize":150123,"fileExt":"txt","checksum":source_checksum(),"fType":1,"fdata":"{}","checksumSha":""});
    if ((SOURCE_ID_HTTP_THEN_OLD..=SOURCE_ID_HTTP_ONLY).contains(&mode)
        && mode != SOURCE_ID_TOP_ONLY)
        || group_mode(mode)
    {
        params["fileId"] = json!("456");
    }
    if mode == SOURCE_ID_OWN_THEN_FRESH {
        params["fileId"] = json!(456);
        params["fileSize"] = json!("150123");
    }
    if mode == UNSUPPORTED_SOURCE {
        params["fType"] = json!(2);
    }
    let mut page = json!({"error_code":0,"data":{"msgs":[{"uidFrom":"33","idTo":"11","msgId":"910","cliMsgId":"990","ts":1760000000001_i64,"ttl":0,"msgType":"share.file","content":{"title":"Tài liệu tổng hợp.txt","description":"","href":"https://synthetic.zdn.vn/source-file.bin","params":params}}]}});
    if matches!(mode, SOURCE_ID_TOP_ONLY | SOURCE_ID_HTTP_ONLY) {
        page["data"]["msgs"][0]["content"]["fileId"] = json!(if mode == SOURCE_ID_HTTP_ONLY {
            "ignored-top-id"
        } else {
            "456"
        });
    }
    if matches!(mode, SOURCE_ID_LOST_OLD | GROUP_LOST_OLD_ECHO) {
        page["data"]["msgs"][0]["content"]["params"] = json!(params.to_string());
    }
    if mode == NO_TTL {
        page["data"]["msgs"][0]
            .as_object_mut()
            .unwrap()
            .remove("ttl");
    }
    page
}
pub(super) fn eligibility_page(mode: u8, request: &Value) -> Option<Value> {
    let mut page =
        json!({"err":0,"hasMore":false,"threads":[],"uids":[],"waitUids":[],"pendingUids":[]});
    if mode == TARGET_E2EE {
        page["uids"] = json!(["22"]);
        return Some(page);
    }
    if !matches!(mode, SOURCE_E2EE_LATER | GROUP_SOURCE_E2EE) {
        return None;
    }
    if request["first"].as_bool() == Some(true) {
        page["hasMore"] = json!(true);
        page["lastId"] = json!("100");
    } else {
        assert_eq!(request["lastId"], "100");
        page["pendingUids"] = json!([{"uid":"33","deviceId":0,"ts":1760000000000_i64}]);
    }
    Some(page)
}
pub(super) fn socket_page(state: &State, mode: u8) -> Option<Value> {
    let shared = &state.file_forward;
    if shared.recall_ready.swap(false, Ordering::SeqCst) {
        return Some(
            json!({"error_code":0,"data":{"msgs":[{"uidFrom":"33","idTo":"11","msgId":"912","ts":1760000000004_i64,"msgType":"chat.undo","content":{"globalMsgId":"910","cliMsgId":"990","srcId":"33","destId":"11"}}]}}),
        );
    }
    if !shared.echo_ready.swap(false, Ordering::SeqCst) {
        return None;
    }
    let params = shared
        .final_requests
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    let info: Value = serde_json::from_str(params["msgInfo"].as_str().unwrap()).unwrap();
    let reference: Value = serde_json::from_str(info["reference"].as_str().unwrap()).unwrap();
    let mut row = json!({"uidFrom":"11","idTo":"22","msgId":"901","cliMsgId":params["clientId"],"ts":1760000000003_i64,"ttl":0,"msgType":"share.file","reference":reference,
        "content":{"title":info["fileName"],"description":"","href":info["url"],"params":info["params"]}});
    let mut content_params: Value = serde_json::from_str(info["params"].as_str().unwrap()).unwrap();
    content_params["fileId"] = match mode {
        WRONG_RESOURCE | SOURCE_ID_WRONG_PARAMS => json!("wrong-resource"),
        SOURCE_ID_HTTP_THEN_OLD | SOURCE_ID_WRONG_TOP => json!("456"),
        SOURCE_ID_LOST_OLD | GROUP_LOST_OLD_ECHO => json!(456),
        SOURCE_ID_OWN_THEN_FRESH | SOURCE_ID_LOST_FRESH => json!(987),
        _ => json!("987"),
    };
    if mode == SOURCE_ID_MISSING {
        content_params.as_object_mut().unwrap().remove("fileId");
    }
    if mode == SOURCE_ID_WRONG_TOP {
        row["content"]["fileId"] = json!("456");
    } else if matches!(
        mode,
        SOURCE_ID_OWN_THEN_FRESH
            | SOURCE_ID_WRONG_PARAMS
            | SOURCE_ID_TOP_ONLY
            | GROUP_OWN_ECHO
            | GROUP_HTTP_THEN_ECHO
    ) {
        row["content"]["fileId"] = json!(987);
    }
    row["content"]["params"] = if matches!(
        mode,
        SOURCE_ID_OWN_THEN_FRESH | SOURCE_ID_LOST_OLD | GROUP_OWN_ECHO
    ) {
        content_params
    } else {
        json!(content_params.to_string())
    };
    *shared.echo_content.lock().unwrap() = Some(row["content"].clone());
    let sequence = shared.echo_sequence.fetch_add(1, Ordering::SeqCst);
    if group_mode(mode) {
        if mode == GROUP_WRONG_ECHO {
            row["idTo"] = json!("44");
        }
        shared.echo_sent.store(true, Ordering::SeqCst);
        return Some(
            json!({"error_code":0,"data":{"groupMsgs":[row],"msgs":[{"uidFrom":"33","idTo":"11","msgId":(9911+sequence).to_string(),"cliMsgId":(8811+sequence).to_string(),"ts":1760000000010_i64,"ttl":0,"msgType":"webchat","content":"synthetic group file echo barrier"}]}}),
        );
    }
    if mode == HTTP_THEN_ECHO || (SOURCE_ID_HTTP_THEN_OLD..=SOURCE_ID_HTTP_ONLY).contains(&mode) {
        shared.echo_sent.store(true, Ordering::SeqCst);
        return Some(
            json!({"error_code":0,"data":{"msgs":[row,{"uidFrom":"33","idTo":"11","msgId":(9911+sequence).to_string(),"cliMsgId":(8811+sequence).to_string(),"ts":1760000000010_i64,"ttl":0,"msgType":"webchat","content":"synthetic file echo barrier"}]}}),
        );
    }
    if mode == LOST_UNBOUND_ECHO {
        row.as_object_mut().unwrap().remove("cliMsgId");
    }
    shared.echo_sent.store(true, Ordering::SeqCst);
    Some(json!({"error_code":0,"data":{"msgs":[row]}}))
}
fn response(stream: &mut StreamOwned<ServerConnection, TcpStream>, payload: Value) {
    let cipher =
        SessionCipher::from_base64("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=").unwrap();
    let bytes=serde_json::to_vec(&json!({"error_code":0,"data":cipher.encrypt(&serde_json::to_vec(&payload).unwrap()).unwrap()})).unwrap();
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    let _ = stream.write_all(&bytes);
    let _ = stream.flush();
}
fn wait_release(state: &ForwardState) {
    state.stalled.store(true, Ordering::SeqCst);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !state.release.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
        std::thread::park_timeout(Duration::from_millis(2));
    }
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
    if route == "/source-file.bin" {
        assert!(headers.starts_with("GET "));
        let headers = headers.to_ascii_lowercase();
        assert!(!headers.contains("cookie:") && !headers.contains("authorization:"));
        state.file_forward.downloads.fetch_add(1, Ordering::SeqCst);
        if mode == STALL_HEADERS {
            wait_release(&state.file_forward);
            return true;
        }
        let mut bytes = source_bytes();
        if mode == BAD_MD5 {
            bytes[0] ^= 1;
        }
        let header = if mode == OVERFLOW {
            bytes.push(0);
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n"
                .into()
        } else {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                if mode == BAD_LENGTH {
                    bytes.len() + 1
                } else {
                    bytes.len()
                }
            )
        };
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.flush();
        if matches!(mode, STALL_BODY | GROUP_STALL_DOWNLOAD) {
            wait_release(&state.file_forward);
            return true;
        }
        if matches!(mode, SOURCE_RECALLED | GROUP_SOURCE_RECALLED) {
            state
                .file_forward
                .recall_ready
                .store(true, Ordering::SeqCst);
            wait_release(&state.file_forward);
        }
        for block in bytes.chunks(17000) {
            if stream.write_all(block).is_err() {
                break;
            }
            let _ = stream.flush();
        }
        return true;
    }
    if group_mode(mode) && route.ends_with("/asyncfile/upload") {
        let encoded = url::form_urlencoded::parse(path.split_once('?').unwrap().1.as_bytes())
            .find(|(key, _)| key == "params")
            .unwrap()
            .1;
        let cipher =
            SessionCipher::from_base64("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=").unwrap();
        let parameters: Value = serde_json::from_slice(&cipher.decrypt(&encoded).unwrap()).unwrap();
        assert_eq!(route, "/api/group/asyncfile/upload");
        assert_eq!(parameters["grid"], "22");
        assert!(parameters.get("toid").is_none() && parameters.get("toId").is_none());
        assert_eq!(parameters["totalSize"], source_bytes().len());
        assert_eq!(state.file_forward.roster_reads.load(Ordering::SeqCst), 2);
        return false;
    }
    if !matches!(
        route,
        "/api/message/forward"
            | "/api/group/forward"
            | "/api/conv/autodelete/getConvers"
            | "/api/group/getgi/v2"
            | "/api/group/getmg-v2"
    ) {
        return false;
    }
    let encoded = if route.ends_with("getConvers") || route.ends_with("getgi/v2") {
        path.split_once('?').unwrap().1.as_bytes()
    } else {
        body
    };
    let params = url::form_urlencoded::parse(encoded)
        .find(|(key, _)| key == "params")
        .unwrap()
        .1;
    let cipher =
        SessionCipher::from_base64("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=").unwrap();
    let parameters: Value = serde_json::from_slice(&cipher.decrypt(&params).unwrap()).unwrap();
    if route.ends_with("getgi/v2") {
        assert!(group_mode(mode) && headers.starts_with("GET "));
        assert_eq!(parameters["grid"], "22");
        response(
            stream,
            json!({"error_code":0,"data":{"groupId":"22","visibility":if mode==GROUP_VISIBILITY {1}else{0},"e2ee":mode==GROUP_E2EE}}),
        );
        return true;
    }
    if route.ends_with("getmg-v2") {
        assert!(group_mode(mode) && headers.starts_with("POST "));
        assert_eq!(parameters, json!({"gridVerMap":"{\"22\":0}"}));
        let read = state
            .file_forward
            .roster_reads
            .fetch_add(1, Ordering::SeqCst);
        let left = mode == GROUP_LEFT
            || (mode == GROUP_LEFT_UPLOAD && read >= 1)
            || (mode == GROUP_LEFT_FINAL && read >= 2);
        let members: Vec<Value> = if left {
            vec![json!("33_1"), json!("44_1")]
        } else {
            (11..if mode == GROUP_LARGE { 111 } else { 110 })
                .map(|id| json!(format!("{id}_1")))
                .collect()
        };
        response(
            stream,
            json!({"error_code":0,"data":{"gridInfoMap":{"22":{"groupId":"22","type":1,"creatorId":"33","totalMember":members.len(),"memVerList":members,"adminIds":[],"e2ee":mode==GROUP_ROSTER_E2EE,"setting":{"lockSendMsg":mode==GROUP_LOCKED,"lockViewMember":false}}}}}),
        );
        return true;
    }
    if route.ends_with("getConvers") {
        assert_eq!(parameters, json!({}));
        state.forward_ttl_reads.fetch_add(1, Ordering::SeqCst);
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
    assert_eq!(parameters["msgType"], 1);
    if group_mode(mode) {
        assert_eq!(route, "/api/group/forward");
        assert_eq!(parameters["grid"], "22");
        assert_eq!(parameters["visibility"], 0);
        assert!(parameters.get("toId").is_none() && parameters.get("imei").is_none());
        assert_eq!(state.file_forward.roster_reads.load(Ordering::SeqCst), 3);
    } else {
        assert_eq!(parameters["toId"], "22");
    }
    assert_eq!(parameters["ttl"], 0);
    let info: Value = serde_json::from_str(parameters["msgInfo"].as_str().unwrap()).unwrap();
    assert_eq!(info["url"], "https://files.example.test/uploaded");
    assert_eq!(info["fileName"], "Tài liệu tổng hợp.txt");
    let raw_params = &source_page(mode)["data"]["msgs"][0]["content"]["params"];
    let source_params: Value = if let Some(encoded) = raw_params.as_str() {
        serde_json::from_str(encoded).unwrap()
    } else {
        raw_params.clone()
    };
    assert_eq!(info["size"], source_params["fileSize"]);
    assert_eq!(info["checksum"], source_checksum());
    assert_eq!(
        serde_json::from_str::<Value>(info["params"].as_str().unwrap()).unwrap(),
        source_params
    );
    assert!(info.get("fileId").is_none());
    assert!(state.file.finals.lock().unwrap().is_empty());
    let uploaded = state
        .file
        .uploads
        .lock()
        .unwrap()
        .iter()
        .flat_map(|(_, bytes)| bytes.iter().copied())
        .collect::<Vec<_>>();
    assert_eq!(uploaded, source_bytes());
    state
        .file_forward
        .final_requests
        .lock()
        .unwrap()
        .push(parameters.clone());
    if mode == STALL_FINAL {
        wait_release(&state.file_forward);
        return true;
    }
    if matches!(
        mode,
        LOST_OWN_ECHO
            | LOST_UNBOUND_ECHO
            | WRONG_RESOURCE
            | OWN_THEN_HTTP
            | SOURCE_ID_OWN_THEN_FRESH
            | SOURCE_ID_LOST_OLD
            | SOURCE_ID_LOST_FRESH
            | SOURCE_ID_WRONG_TOP
            | SOURCE_ID_MISSING
            | SOURCE_ID_WRONG_PARAMS
            | SOURCE_ID_TOP_ONLY
            | GROUP_OWN_ECHO
            | GROUP_LOST_OLD_ECHO
            | GROUP_WRONG_ECHO
    ) {
        state.file_forward.echo_ready.store(true, Ordering::SeqCst);
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while !state.file_forward.echo_sent.load(Ordering::SeqCst)
            && std::time::Instant::now() < until
        {
            std::thread::park_timeout(Duration::from_millis(2));
        }
    }
    if matches!(
        mode,
        LOST_ACK
            | LOST_OWN_ECHO
            | LOST_UNBOUND_ECHO
            | WRONG_RESOURCE
            | SOURCE_ID_LOST_OLD
            | SOURCE_ID_LOST_FRESH
            | SOURCE_ID_WRONG_TOP
            | SOURCE_ID_MISSING
            | SOURCE_ID_WRONG_PARAMS
            | SOURCE_ID_LOST_ACK
            | GROUP_LOST_ACK
            | GROUP_LOST_OLD_ECHO
            | GROUP_WRONG_ECHO
    ) {
        return true;
    }
    if matches!(mode, REJECT | GROUP_REJECT) {
        response(stream, json!({"error_code":501}));
        return true;
    }
    let client = if mode == WRONG_CLIENT {
        json!("1")
    } else {
        parameters["clientId"].clone()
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

fn seed(fixture: &Fixture) {
    let mut store =
        MessageStore::open(&fixture.profile.paths.data_dir.join("messages.sqlite")).unwrap();
    store
        .apply_directory_batch(&DirectoryBatch {
            account_id: "11".into(),
            entries: vec![crate::store::directory::DirectoryRecord {
                remote_id: "22".into(),
                is_group: false,
                display_name: "Synthetic friend".into(),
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
async fn ready(events: &mut mpsc::Receiver<LiveEvent>, saved: bool) {
    tokio::time::timeout(Duration::from_secs(6), async {
        let (mut online, mut source, mut privacy) = (false, saved, false);
        let mut first_revision = None;
        while !online || !source || !privacy {
            match events.recv().await.unwrap() {
                LiveEvent::Connection {
                    state: LiveConnection::Online,
                    ..
                } => online = true,
                LiveEvent::PrivacyChanged {
                    revision, status, ..
                } => {
                    if let Some(first) = first_revision {
                        privacy = status == LivePrivacyStatus::Ready && revision > first;
                    } else {
                        first_revision = Some(revision);
                    }
                }
                LiveEvent::Received { message, .. } if message.id == "910" => {
                    assert_eq!(message.thread_id, "d:33");
                    assert!(message.reply_reference().is_none());
                    source = true;
                }
                LiveEvent::Fault { error, .. } => panic!("File-forward startup: {error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
}
fn command(request_id: u64) -> LiveCommand {
    LiveCommand::ForwardFile {
        request_id,
        source_thread: "d:33".into(),
        source_message_id: "910".into(),
        target_thread: "d:22".into(),
    }
}
async fn terminal(
    events: &mut mpsc::Receiver<LiveEvent>,
    request: u64,
) -> (FileForwardOutcome, usize) {
    terminal_to(events, request, "d:22").await
}
async fn terminal_to(
    events: &mut mpsc::Receiver<LiveEvent>,
    request: u64,
    target: &str,
) -> (FileForwardOutcome, usize) {
    tokio::time::timeout(Duration::from_secs(12), async {
        let mut accepted = 0;
        loop {
            match events.recv().await.unwrap() {
                LiveEvent::FileAccepted {
                    kind: TransferKind::File,
                    request_id,
                    message,
                    ..
                } if request_id == request => {
                    assert_eq!(message.thread_id, target);
                    assert!(message.reply_reference().is_none());
                    accepted += 1;
                }
                LiveEvent::FileForwardFinished {
                    request_id,
                    source_thread,
                    source_message_id,
                    target_thread,
                    outcome,
                    ..
                } if request_id == request => {
                    assert_eq!(
                        (
                            source_thread.as_str(),
                            source_message_id.as_str(),
                            target_thread.as_str()
                        ),
                        ("d:33", "910", target)
                    );
                    return (outcome, accepted);
                }
                LiveEvent::FileForwardProgress {
                    uploaded, total, ..
                } => assert!(uploaded <= total),
                LiveEvent::Sent { .. } | LiveEvent::SendSettled { .. } => {
                    panic!("File forwarding settled text draft")
                }
                LiveEvent::Fault { error, .. } => panic!("File-forward runtime: {error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn file_forward_tls_reuploads_verified_bytes_and_binds_receipts_echoes_and_restart() {
    for (mode, expected) in [
        (ACCEPT, FileForwardOutcome::Accepted),
        (REJECT, FileForwardOutcome::Rejected),
        (LOST_ACK, FileForwardOutcome::Unknown),
        (WRONG_CLIENT, FileForwardOutcome::Unknown),
        (LOST_OWN_ECHO, FileForwardOutcome::Accepted),
        (LOST_UNBOUND_ECHO, FileForwardOutcome::Unknown),
        (WRONG_RESOURCE, FileForwardOutcome::Unknown),
    ] {
        let f = Fixture::new(Reply::FileForward(mode));
        seed(&f);
        for run in 0..if expected == FileForwardOutcome::Unknown {
            2
        } else {
            1
        } {
            let (commands, rx) = mpsc::channel(16);
            let (tx, mut events) = mpsc::channel(128);
            let (stop, cancel) = watch::channel(false);
            let task = tokio::spawn(run_with_transports(
                f.profile.clone(),
                f.file_session(),
                rx,
                tx,
                Arc::new(|| {}),
                cancel,
                f.transports(),
            ));
            ready(&mut events, run > 0).await;
            commands.send(command((1 << 61) | (run + 1))).await.unwrap();
            let (outcome, accepted) = terminal(&mut events, (1 << 61) | (run + 1)).await;
            assert_eq!(
                outcome,
                if run > 0 {
                    FileForwardOutcome::Unavailable
                } else {
                    expected
                },
                "mode {mode}, run {run}"
            );
            assert_eq!(
                accepted,
                usize::from(expected == FileForwardOutcome::Accepted)
            );
            stop.send(true).unwrap();
            task.await.unwrap();
        }
        assert_eq!(f.state.file_forward.downloads.load(Ordering::SeqCst), 1);
        assert_eq!(f.state.file.uploads.lock().unwrap().len(), 3);
        assert_eq!(f.state.file_forward.final_requests.lock().unwrap().len(), 1);
    }
}
#[tokio::test]
async fn file_forward_tls_refuses_bad_source_capability_checksum_size_and_ttl_before_upload() {
    for mode in [
        BAD_MD5,
        BAD_LENGTH,
        OVERFLOW,
        SOURCE_TTL,
        TARGET_TTL,
        SOURCE_E2EE_LATER,
        TARGET_E2EE,
        NO_TTL,
        UNSUPPORTED_SOURCE,
    ] {
        let f = Fixture::new(Reply::FileForward(mode));
        seed(&f);
        let (commands, rx) = mpsc::channel(16);
        let (tx, mut events) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(false);
        let task = tokio::spawn(run_with_transports(
            f.profile.clone(),
            f.file_session(),
            rx,
            tx,
            Arc::new(|| {}),
            cancel,
            f.transports(),
        ));
        ready(&mut events, false).await;
        commands.send(command(921)).await.unwrap();
        assert_eq!(
            terminal(&mut events, 921).await.0,
            FileForwardOutcome::Unavailable,
            "mode {mode}"
        );
        assert!(f.state.file.uploads.lock().unwrap().is_empty());
        assert!(f
            .state
            .file_forward
            .final_requests
            .lock()
            .unwrap()
            .is_empty());
        assert_eq!(
            f.state.file_forward.downloads.load(Ordering::SeqCst),
            usize::from(matches!(mode, BAD_MD5 | BAD_LENGTH | OVERFLOW))
        );
        assert!(fs::read_dir(&f.profile.paths.cache_dir)
            .unwrap()
            .all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".upload-")));
        stop.send(true).unwrap();
        task.await.unwrap();
    }
}
#[tokio::test]
async fn file_forward_tls_cancel_interrupts_headers_body_and_keeps_possible_dispatch_unknown() {
    for mode in [STALL_HEADERS, STALL_BODY, STALL_FINAL] {
        let f = Fixture::new(Reply::FileForward(mode));
        seed(&f);
        let (commands, rx) = mpsc::channel(16);
        let (tx, mut events) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(false);
        let task = tokio::spawn(run_with_transports(
            f.profile.clone(),
            f.file_session(),
            rx,
            tx,
            Arc::new(|| {}),
            cancel,
            f.transports(),
        ));
        ready(&mut events, false).await;
        commands.send(command(922)).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !f.state.file_forward.stalled.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        // A photo cancel with identical IDs belongs to a different action.
        commands
            .send(LiveCommand::CancelPhotoForward {
                request_id: 922,
                source_thread: "d:33".into(),
                source_message_id: "910".into(),
                target_thread: "d:22".into(),
            })
            .await
            .unwrap();
        commands
            .send(LiveCommand::Load {
                generation: 993,
                thread: "d:22".into(),
                before: None,
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events.recv().await.unwrap() {
                    LiveEvent::Page {
                        generation: 993, ..
                    } => break,
                    LiveEvent::FileForwardFinished {
                        request_id: 922, ..
                    } => panic!("Photo cancellation crossed FILE-forward scope"),
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
        commands
            .send(LiveCommand::CancelFileForward {
                request_id: 922,
                source_thread: "d:33".into(),
                source_message_id: "910".into(),
                target_thread: "d:22".into(),
            })
            .await
            .unwrap();
        let expected = if mode == STALL_FINAL {
            FileForwardOutcome::Unknown
        } else {
            FileForwardOutcome::Cancelled
        };
        assert_eq!(terminal(&mut events, 922).await.0, expected);
        f.state.file_forward.release.store(true, Ordering::SeqCst);
        assert_eq!(
            f.state.file_forward.final_requests.lock().unwrap().len(),
            usize::from(mode == STALL_FINAL)
        );
        stop.send(true).unwrap();
        task.await.unwrap();
    }
}

#[tokio::test]
async fn file_forward_tls_enriched_own_push_preserves_server_bytes_in_both_ack_orders_and_reopen() {
    for mode in [LOST_OWN_ECHO, HTTP_THEN_ECHO, OWN_THEN_HTTP] {
        let f = Fixture::new(Reply::FileForward(mode));
        seed(&f);
        let (commands, rx) = mpsc::channel(16);
        let (tx, mut events) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(false);
        let task = tokio::spawn(run_with_transports(
            f.profile.clone(),
            f.file_session(),
            rx,
            tx,
            Arc::new(|| {}),
            cancel,
            f.transports(),
        ));
        ready(&mut events, false).await;
        commands.send(command(923)).await.unwrap();
        assert_eq!(
            terminal(&mut events, 923).await,
            (FileForwardOutcome::Accepted, 1)
        );
        if mode == HTTP_THEN_ECHO {
            f.state
                .file_forward
                .echo_ready
                .store(true, Ordering::SeqCst);
            tokio::time::timeout(Duration::from_secs(3),async {
                loop {if matches!(events.recv().await.unwrap(),LiveEvent::Received {message,..} if message.id=="9911") {break}}
            }).await.unwrap();
        }
        stop.send(true).unwrap();
        task.await.unwrap();
        let raw = f
            .state
            .file_forward
            .echo_content
            .lock()
            .unwrap()
            .clone()
            .unwrap();
        let mut store =
            MessageStore::open(&f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
        store.recover_file_forwards("11").unwrap();
        let media = store.message_media("11", "d:22", "901").unwrap().unwrap();
        assert_eq!(serde_json::from_str::<Value>(media.as_json()).unwrap(), raw);
        assert!(raw["params"].is_string());
    }
}

#[tokio::test]
async fn file_forward_tls_keeps_source_id_separate_from_fresh_resource_and_bound_echo_ids() {
    for mode in SOURCE_ID_HTTP_THEN_OLD..=SOURCE_ID_HTTP_ONLY {
        let expected = if (SOURCE_ID_WRONG_TOP..=SOURCE_ID_LOST_ACK).contains(&mode) {
            FileForwardOutcome::Unknown
        } else {
            FileForwardOutcome::Accepted
        };
        let f = Fixture::new(Reply::FileForward(mode));
        seed(&f);
        for run in 0..if expected == FileForwardOutcome::Unknown {
            2
        } else {
            1
        } {
            let (commands, rx) = mpsc::channel(16);
            let (tx, mut events) = mpsc::channel(128);
            let (stop, cancel) = watch::channel(false);
            let task = tokio::spawn(run_with_transports(
                f.profile.clone(),
                f.file_session(),
                rx,
                tx,
                Arc::new(|| {}),
                cancel,
                f.transports(),
            ));
            ready(&mut events, run > 0).await;
            let request = (1 << 61) | (run + 931);
            commands.send(command(request)).await.unwrap();
            assert_eq!(
                terminal(&mut events, request).await,
                if run > 0 {
                    (FileForwardOutcome::Unavailable, 0)
                } else {
                    (
                        expected,
                        usize::from(expected == FileForwardOutcome::Accepted),
                    )
                },
                "mode {mode}, run {run}"
            );
            if expected == FileForwardOutcome::Accepted && mode != SOURCE_ID_HTTP_ONLY {
                // The first push is deliberately after HTTP in this mode. Other modes
                // already delivered their push before the HTTP response (or lost ACK).
                if mode == SOURCE_ID_HTTP_THEN_OLD {
                    f.state
                        .file_forward
                        .echo_ready
                        .store(true, Ordering::SeqCst);
                    file_id_echo_barrier(&mut events, "9911").await;
                }
                // Replaying the authenticated push must preserve the first full server
                // bytes and must not emit another local acceptance or duplicate message.
                f.state
                    .file_forward
                    .echo_ready
                    .store(true, Ordering::SeqCst);
                file_id_echo_barrier(&mut events, "9912").await;
            }
            stop.send(true).unwrap();
            task.await.unwrap();
        }
        assert_eq!(f.state.file_forward.downloads.load(Ordering::SeqCst), 1);
        assert_eq!(f.state.file.uploads.lock().unwrap().len(), 3);
        assert!(f.state.file.finals.lock().unwrap().is_empty());
        let requests = f.state.file_forward.final_requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let mut store =
            MessageStore::open(&f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
        store.recover_file_forwards("11").unwrap();
        let db =
            rusqlite::Connection::open(f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
        let (fresh_id, stored_parameters): (String, Vec<u8>) = db
            .query_row(
                "SELECT file_id,parameters FROM file_forward_outbox WHERE account_id='11'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(fresh_id, "987");
        assert_eq!(
            serde_json::from_slice::<Value>(&stored_parameters).unwrap(),
            requests[0]
        );
        let count: usize = db.query_row(
            "SELECT COUNT(*) FROM messages WHERE account_id='11' AND thread_id='d:22' AND message_id='901'",
            [], |row| row.get(0),
        ).unwrap();
        assert_eq!(
            count,
            usize::from(expected == FileForwardOutcome::Accepted),
            "mode {mode}"
        );
        if expected == FileForwardOutcome::Accepted && mode != SOURCE_ID_HTTP_ONLY {
            let raw = f
                .state
                .file_forward
                .echo_content
                .lock()
                .unwrap()
                .clone()
                .unwrap();
            let media = store.message_media("11", "d:22", "901").unwrap().unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(media.as_json()).unwrap(),
                raw,
                "mode {mode}"
            );
            assert_eq!(
                raw["params"].is_object(),
                matches!(mode, SOURCE_ID_OWN_THEN_FRESH | SOURCE_ID_LOST_OLD)
            );
        }
    }
}

async fn file_id_echo_barrier(events: &mut mpsc::Receiver<LiveEvent>, expected: &str) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match events.recv().await.unwrap() {
                LiveEvent::Received { message, .. } if message.id == expected => break,
                LiveEvent::FileAccepted { .. } => {
                    panic!("Replayed FILE echo emitted another acceptance")
                }
                LiveEvent::Fault { error, .. } => panic!("FILE source-ID echo: {error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn file_forward_tls_source_recall_during_download_revokes_upload_permission() {
    let f = Fixture::new(Reply::FileForward(SOURCE_RECALLED));
    seed(&f);
    let (commands, rx) = mpsc::channel(16);
    let (tx, mut events) = mpsc::channel(128);
    let (stop, cancel) = watch::channel(false);
    let task = tokio::spawn(run_with_transports(
        f.profile.clone(),
        f.file_session(),
        rx,
        tx,
        Arc::new(|| {}),
        cancel,
        f.transports(),
    ));
    ready(&mut events, false).await;
    commands.send(command(924)).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5),async {
        loop {if matches!(events.recv().await.unwrap(),LiveEvent::Recalled {message_id,message:Some(message),..} if message_id=="910"&&message.recalled) {break}}
    }).await.unwrap();
    f.state.file_forward.release.store(true, Ordering::SeqCst);
    assert_eq!(
        terminal(&mut events, 924).await.0,
        FileForwardOutcome::Unavailable
    );
    assert!(f.state.file.uploads.lock().unwrap().is_empty());
    assert!(f
        .state
        .file_forward
        .final_requests
        .lock()
        .unwrap()
        .is_empty());
    stop.send(true).unwrap();
    task.await.unwrap();
}

fn seed_group(f: &Fixture) {
    seed(f);
    let mut store = MessageStore::open(&f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
    store
        .apply_directory_batch(&DirectoryBatch {
            account_id: "11".into(),
            entries: vec![crate::store::directory::DirectoryRecord {
                remote_id: "22".into(),
                is_group: true,
                display_name: "Nhóm kiểm thử tệp".into(),
                avatar_url: None,
                is_friend: None,
                is_blocked: None,
                member_count: Some(99),
            }],
            messages: vec![],
            message_info: vec![],
            message_media: vec![],
            message_quotes: vec![],
            observed_at_ms: now_ms(),
        })
        .unwrap();
}
fn group_command(request_id: u64) -> LiveCommand {
    LiveCommand::ForwardFile {
        request_id,
        source_thread: "d:33".into(),
        source_message_id: "910".into(),
        target_thread: "g:22".into(),
    }
}

#[tokio::test]
async fn file_forward_group_tls_binds_resource_receipt_echo_namespace_and_restart() {
    for (mode, expected) in [
        (GROUP_ACCEPT, FileForwardOutcome::Accepted),
        (GROUP_REJECT, FileForwardOutcome::Rejected),
        (GROUP_LOST_ACK, FileForwardOutcome::Unknown),
        (GROUP_WRONG_TARGET, FileForwardOutcome::Unknown),
        (GROUP_OWN_ECHO, FileForwardOutcome::Accepted),
        (GROUP_LOST_OLD_ECHO, FileForwardOutcome::Accepted),
        (GROUP_HTTP_THEN_ECHO, FileForwardOutcome::Accepted),
        (GROUP_WRONG_ECHO, FileForwardOutcome::Unknown),
    ] {
        let f = Fixture::new(Reply::FileForward(mode));
        seed_group(&f);
        let (commands, rx) = mpsc::channel(16);
        let (tx, mut events) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(false);
        let task = tokio::spawn(run_with_transports(
            f.profile.clone(),
            f.file_session(),
            rx,
            tx,
            Arc::new(|| {}),
            cancel,
            f.transports(),
        ));
        ready(&mut events, false).await;
        let request = (1 << 61) | 940;
        commands.send(group_command(request)).await.unwrap();
        assert_eq!(
            terminal_to(&mut events, request, "g:22").await,
            (
                expected,
                usize::from(expected == FileForwardOutcome::Accepted)
            ),
            "mode {mode}"
        );
        assert_eq!(f.state.file_forward.downloads.load(Ordering::SeqCst), 1);
        assert_eq!(f.state.file_forward.roster_reads.load(Ordering::SeqCst), 3);
        assert_eq!(f.state.file.eligibility_requests.load(Ordering::SeqCst), 3);
        assert_eq!(f.state.file.uploads.lock().unwrap().len(), 3);
        assert!(f.state.file.finals.lock().unwrap().is_empty());
        let parameters = f.state.file_forward.final_requests.lock().unwrap()[0].clone();
        let info: Value = serde_json::from_str(parameters["msgInfo"].as_str().unwrap()).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(info["params"].as_str().unwrap()).unwrap()["fileId"],
            "456"
        );
        if mode == GROUP_HTTP_THEN_ECHO {
            f.state
                .file_forward
                .echo_ready
                .store(true, Ordering::SeqCst);
            file_id_echo_barrier(&mut events, "9911").await;
        }
        if matches!(
            mode,
            GROUP_OWN_ECHO | GROUP_LOST_OLD_ECHO | GROUP_HTTP_THEN_ECHO
        ) {
            f.state
                .file_forward
                .echo_ready
                .store(true, Ordering::SeqCst);
            file_id_echo_barrier(&mut events, "9912").await;
        }
        stop.send(true).unwrap();
        task.await.unwrap();
        let mut store =
            MessageStore::open(&f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
        store.recover_file_forwards("11").unwrap();
        let db =
            rusqlite::Connection::open(f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
        let (state, fresh, immutable): (String, String, Vec<u8>) = db.query_row(
            "SELECT state,file_id,parameters FROM file_forward_outbox WHERE account_id='11' AND thread_id='g:22'", [], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert_eq!(
            state,
            match expected {
                FileForwardOutcome::Accepted => "accepted",
                FileForwardOutcome::Rejected => "rejected",
                _ => "unknown",
            }
        );
        assert_eq!(fresh, "987");
        assert_eq!(
            serde_json::from_slice::<Value>(&immutable).unwrap(),
            parameters
        );
        let count: usize = db.query_row("SELECT COUNT(*) FROM messages WHERE account_id='11' AND thread_id='g:22' AND message_id='901'", [], |r|r.get(0)).unwrap();
        assert_eq!(count, usize::from(expected == FileForwardOutcome::Accepted));
        let wrong: usize = db.query_row("SELECT COUNT(*) FROM messages WHERE account_id='11' AND thread_id IN ('d:22','g:44') AND message_id='901'", [], |r|r.get(0)).unwrap();
        assert_eq!(wrong, 0, "own echo/receipt crossed group namespace");
        if matches!(
            mode,
            GROUP_OWN_ECHO | GROUP_LOST_OLD_ECHO | GROUP_HTTP_THEN_ECHO
        ) {
            let media = store.message_media("11", "g:22", "901").unwrap().unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(media.as_json()).unwrap(),
                f.state
                    .file_forward
                    .echo_content
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap()
            );
        }
        drop(db);
        drop(store);
        if expected == FileForwardOutcome::Unknown {
            let (commands, rx) = mpsc::channel(16);
            let (tx, mut events) = mpsc::channel(128);
            let (stop, cancel) = watch::channel(false);
            let task = tokio::spawn(run_with_transports(
                f.profile.clone(),
                f.file_session(),
                rx,
                tx,
                Arc::new(|| {}),
                cancel,
                f.transports(),
            ));
            ready(&mut events, true).await;
            commands.send(group_command(request + 1)).await.unwrap();
            assert_eq!(
                terminal_to(&mut events, request + 1, "g:22").await,
                (FileForwardOutcome::Unavailable, 0)
            );
            assert_eq!(f.state.file_forward.downloads.load(Ordering::SeqCst), 1);
            assert_eq!(f.state.file_forward.final_requests.lock().unwrap().len(), 1);
            stop.send(true).unwrap();
            task.await.unwrap();
        }
    }
}

#[tokio::test]
async fn file_forward_group_tls_requires_fresh_membership_before_each_side_effect() {
    for mode in [
        GROUP_LOCKED,
        GROUP_LEFT,
        GROUP_LARGE,
        GROUP_E2EE,
        GROUP_VISIBILITY,
        GROUP_SOURCE_E2EE,
        GROUP_TTL,
        GROUP_LEFT_UPLOAD,
        GROUP_LEFT_FINAL,
        GROUP_ROSTER_E2EE,
    ] {
        let f = Fixture::new(Reply::FileForward(mode));
        seed_group(&f);
        let (commands, rx) = mpsc::channel(16);
        let (tx, mut events) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(false);
        let task = tokio::spawn(run_with_transports(
            f.profile.clone(),
            f.file_session(),
            rx,
            tx,
            Arc::new(|| {}),
            cancel,
            f.transports(),
        ));
        ready(&mut events, false).await;
        commands.send(group_command(942)).await.unwrap();
        assert_eq!(
            terminal_to(&mut events, 942, "g:22").await,
            (FileForwardOutcome::Unavailable, 0),
            "mode {mode}"
        );
        assert!(f
            .state
            .file_forward
            .final_requests
            .lock()
            .unwrap()
            .is_empty());
        assert_eq!(
            f.state.file_forward.downloads.load(Ordering::SeqCst),
            usize::from(matches!(mode, GROUP_LEFT_UPLOAD | GROUP_LEFT_FINAL)),
            "mode {mode}"
        );
        assert_eq!(
            f.state.file.uploads.lock().unwrap().len(),
            if mode == GROUP_LEFT_FINAL { 3 } else { 0 },
            "mode {mode}"
        );
        if mode == GROUP_LEFT_UPLOAD {
            assert_eq!(f.state.file_forward.roster_reads.load(Ordering::SeqCst), 2);
        }
        if mode == GROUP_LEFT_FINAL {
            assert_eq!(f.state.file_forward.roster_reads.load(Ordering::SeqCst), 3);
        }
        if mode == GROUP_SOURCE_E2EE {
            assert_eq!(f.state.file.eligibility_requests.load(Ordering::SeqCst), 2);
        }
        stop.send(true).unwrap();
        task.await.unwrap();
    }
}

#[tokio::test]
async fn file_forward_group_tls_cancel_preserves_kind_and_direct_group_namespaces() {
    let f = Fixture::new(Reply::FileForward(GROUP_STALL_DOWNLOAD));
    seed_group(&f);
    let (commands, rx) = mpsc::channel(16);
    let (tx, mut events) = mpsc::channel(128);
    let (stop, cancel) = watch::channel(false);
    let task = tokio::spawn(run_with_transports(
        f.profile.clone(),
        f.file_session(),
        rx,
        tx,
        Arc::new(|| {}),
        cancel,
        f.transports(),
    ));
    ready(&mut events, false).await;
    commands.send(group_command(943)).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !f.state.file_forward.stalled.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    for command in [
        LiveCommand::CancelFileForward {
            request_id: 943,
            source_thread: "d:33".into(),
            source_message_id: "910".into(),
            target_thread: "d:22".into(),
        },
        LiveCommand::CancelPhotoForward {
            request_id: 943,
            source_thread: "d:33".into(),
            source_message_id: "910".into(),
            target_thread: "g:22".into(),
        },
    ] {
        commands.send(command).await.unwrap();
    }
    commands
        .send(LiveCommand::Load {
            generation: 994,
            thread: "d:22".into(),
            before: None,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match events.recv().await.unwrap() {
                LiveEvent::Page {
                    generation: 994, ..
                } => break,
                LiveEvent::FileForwardFinished {
                    request_id: 943, ..
                } => panic!("Cancellation crossed media kind or group namespace"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    commands
        .send(LiveCommand::CancelFileForward {
            request_id: 943,
            source_thread: "d:33".into(),
            source_message_id: "910".into(),
            target_thread: "g:22".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        terminal_to(&mut events, 943, "g:22").await,
        (FileForwardOutcome::Cancelled, 0)
    );
    f.state.file_forward.release.store(true, Ordering::SeqCst);
    assert!(f.state.file.uploads.lock().unwrap().is_empty());
    assert!(f
        .state
        .file_forward
        .final_requests
        .lock()
        .unwrap()
        .is_empty());
    stop.send(true).unwrap();
    task.await.unwrap();
}

#[tokio::test]
async fn file_forward_group_tls_recalled_source_cannot_continue_after_download() {
    let f = Fixture::new(Reply::FileForward(GROUP_SOURCE_RECALLED));
    seed_group(&f);
    let (commands, rx) = mpsc::channel(16);
    let (tx, mut events) = mpsc::channel(128);
    let (stop, cancel) = watch::channel(false);
    let task = tokio::spawn(run_with_transports(
        f.profile.clone(),
        f.file_session(),
        rx,
        tx,
        Arc::new(|| {}),
        cancel,
        f.transports(),
    ));
    ready(&mut events, false).await;
    commands.send(group_command(944)).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5),async {loop {if matches!(events.recv().await.unwrap(),LiveEvent::Recalled {message_id,message:Some(message),..} if message_id=="910"&&message.recalled) {break}}}).await.unwrap();
    f.state.file_forward.release.store(true, Ordering::SeqCst);
    assert_eq!(
        terminal_to(&mut events, 944, "g:22").await,
        (FileForwardOutcome::Unavailable, 0)
    );
    assert!(f.state.file.uploads.lock().unwrap().is_empty());
    assert!(f
        .state
        .file_forward
        .final_requests
        .lock()
        .unwrap()
        .is_empty());
    stop.send(true).unwrap();
    task.await.unwrap();
}

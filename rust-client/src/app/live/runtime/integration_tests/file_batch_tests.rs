//! Independent sequential-file witnesses against synthetic TLS/WSS services.
use super::file_fixture::{
    FILE_BATCH_ACCEPT, FILE_BATCH_LOSE_SECOND_ACK, FILE_BATCH_REJECT_SECOND,
    FILE_BATCH_STALL_SECOND,
};
use super::*;
use crate::domain::Attachment;
use md5::{Digest, Md5};

async fn online(events: &mut mpsc::Receiver<LiveEvent>) {
    tokio::time::timeout(Duration::from_secs(5), async {
        let (mut connected, mut privacy) = (false, false);
        while !connected || !privacy {
            match events.recv().await.unwrap() {
                LiveEvent::Connection {
                    state: LiveConnection::Online,
                    ..
                } => connected = true,
                LiveEvent::PrivacyChanged {
                    status: LivePrivacyStatus::Ready,
                    ..
                } => privacy = true,
                LiveEvent::Fault { error, .. } => panic!("batch startup: {error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
}
fn selected(f: &Fixture) -> (Vec<Attachment>, Vec<Vec<u8>>) {
    let bytes = (0..3)
        .map(|index| {
            (0..70003)
                .map(|offset| ((offset + index * 73) % 256) as u8)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let files = bytes
        .iter()
        .enumerate()
        .map(|(index, bytes)| {
            let path = f.scratch.join(format!("Tài liệu {index}.PDF"));
            fs::write(&path, bytes).unwrap();
            Attachment::inspect(&path).unwrap()
        })
        .collect();
    (files, bytes)
}
async fn terminal(
    events: &mut mpsc::Receiver<LiveEvent>,
    request: u64,
) -> (FileTransferPhase, usize, usize, Vec<crate::domain::Message>) {
    terminal_count(events, request, 3).await
}
async fn terminal_count(
    events: &mut mpsc::Receiver<LiveEvent>,
    request: u64,
    expected_count: usize,
) -> (FileTransferPhase, usize, usize, Vec<crate::domain::Message>) {
    tokio::time::timeout(Duration::from_secs(12), async {
        let mut messages = Vec::new();
        loop {
            match events.recv().await.unwrap() {
                LiveEvent::FileAccepted {
                    kind: TransferKind::File,
                    request_id,
                    message,
                    ..
                } if request_id == request => messages.push(message),
                LiveEvent::FilesTransfer {
                    request_id,
                    phase,
                    index,
                    count,
                    accepted,
                    uploaded,
                    total,
                    ..
                } if request_id == request => {
                    assert_eq!(count, expected_count);
                    assert!(index < count);
                    assert!(accepted <= count);
                    assert!(uploaded <= total);
                    if phase == FileTransferPhase::Accepted {
                        assert_eq!(index + 1, count);
                        assert_eq!(accepted, count);
                    } else {
                        assert!(
                            accepted <= index,
                            "Accepted prefix exceeds current member: {phase:?} {accepted}/{index}"
                        );
                    }
                    if matches!(
                        phase,
                        FileTransferPhase::Accepted
                            | FileTransferPhase::Failed
                            | FileTransferPhase::Unknown
                            | FileTransferPhase::Cancelled
                            | FileTransferPhase::AcceptedLocalFailure
                            | FileTransferPhase::Partial
                    ) {
                        return (phase, index, accepted, messages);
                    }
                }
                LiveEvent::Fault { error, .. } => panic!("batch transfer: {error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap()
}
async fn stalled(f: &Fixture) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !f.state.file.stalled.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn file_batch_tls_preserves_per_file_intent_ack_order_and_stops_after_refusal_or_unknown() {
    for (thread, mode, expected_phase, expected_states) in [
        (
            "d:22",
            FILE_BATCH_ACCEPT,
            FileTransferPhase::Accepted,
            &["accepted", "accepted", "accepted"][..],
        ),
        (
            "g:22",
            FILE_BATCH_ACCEPT,
            FileTransferPhase::Accepted,
            &["accepted", "accepted", "accepted"][..],
        ),
        (
            "d:22",
            FILE_BATCH_REJECT_SECOND,
            FileTransferPhase::Failed,
            &["accepted", "rejected"][..],
        ),
        (
            "g:22",
            FILE_BATCH_LOSE_SECOND_ACK,
            FileTransferPhase::Unknown,
            &["accepted", "unknown"][..],
        ),
    ] {
        let f = Fixture::new(Reply::FileBatch(mode));
        let (attachments, bytes) = selected(&f);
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
        online(&mut events).await;
        commands
            .send(LiveCommand::SendFiles {
                generation: 1,
                thread: thread.into(),
                attachments: attachments.clone(),
                request_id: 710,
            })
            .await
            .unwrap();
        let (phase, index, accepted, messages) = terminal(&mut events, 710).await;
        assert_eq!(phase, expected_phase, "mode {mode}");
        assert_eq!(accepted, if mode == FILE_BATCH_ACCEPT { 3 } else { 1 });
        assert_eq!(index, if mode == FILE_BATCH_ACCEPT { 2 } else { 1 });
        assert_eq!(messages.len(), accepted);
        let finals = f.state.file.finals.lock().unwrap().clone();
        let uploads = f.state.file.uploads.lock().unwrap().clone();
        assert_eq!(finals.len(), expected_states.len());
        assert_eq!(uploads.len(), finals.len() * 2);
        let prefix = if thread.starts_with("g:") {
            "/api/group"
        } else {
            "/api/message"
        };
        assert_eq!(
            *f.state.file.paths.lock().unwrap(),
            [
                format!("{prefix}/asyncfile/upload"),
                format!("{prefix}/asyncfile/upload"),
                format!("{prefix}/asyncfile/msg")
            ]
            .into_iter()
            .cycle()
            .take(finals.len() * 3)
            .collect::<Vec<_>>()
        );
        let mut clients = std::collections::HashSet::new();
        for (i, final_params) in finals.iter().enumerate() {
            let client = final_params["clientId"].as_u64().unwrap();
            assert!(clients.insert(client));
            assert_eq!(final_params["fileName"], attachments[i].name);
            assert_eq!(final_params["fileId"], format!("file-{client}"));
            assert_eq!(
                final_params["fileUrl"],
                format!("https://files.example.test/file-{client}")
            );
            assert_eq!(
                final_params["checksum"],
                format!("{:x}", Md5::digest(&bytes[i]))
            );
            assert_eq!(
                final_params[if thread.starts_with("g:") {
                    "grid"
                } else {
                    "toid"
                }],
                "22"
            );
            assert!(final_params.get("groupLayoutId").is_none());
            let chunks = &uploads[i * 2..i * 2 + 2];
            assert_eq!(
                chunks
                    .iter()
                    .flat_map(|(_, bytes)| bytes.iter().copied())
                    .collect::<Vec<_>>(),
                bytes[i]
            );
            for (offset, (params, _)) in chunks.iter().enumerate() {
                assert_eq!(params["clientId"], client);
                assert_eq!(params["chunkId"], offset + 1);
            }
            if let Some(message) = messages.get(i) {
                assert_eq!(message.id, (901 + i).to_string());
                assert_eq!(message.thread_id, thread);
                assert!(matches!(
                    message.media,
                    Some(crate::domain::MediaDescriptor::File(_))
                ));
            }
        }
        if mode == FILE_BATCH_LOSE_SECOND_ACK {
            commands
                .send(LiveCommand::SendFiles {
                    generation: 1,
                    thread: thread.into(),
                    attachments: attachments.clone(),
                    request_id: 711,
                })
                .await
                .unwrap();
            let (phase, _, accepted, _) = terminal(&mut events, 711).await;
            assert_eq!(phase, FileTransferPhase::Failed);
            assert_eq!(accepted, 0);
            assert_eq!(f.state.file.uploads.lock().unwrap().len(), uploads.len());
        }
        stop.send(true).unwrap();
        task.await.unwrap();
        let db =
            rusqlite::Connection::open(f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
        let rows = db.prepare("SELECT state,checksum,server_id FROM attachment_outbox ORDER BY CAST(client_id AS INTEGER)").unwrap().query_map([], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?))).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
        assert_eq!(rows.len(), expected_states.len());
        for (i, (state, checksum, server)) in rows.iter().enumerate() {
            assert_eq!(state, expected_states[i]);
            assert_eq!(checksum, &format!("{:x}", Md5::digest(&bytes[i])));
            assert_eq!(server.is_some(), state == "accepted");
        }
        // Recovery of accepted or uncertain members is never consent to resend them.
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
        online(&mut events).await;
        if mode == FILE_BATCH_LOSE_SECOND_ACK {
            commands
                .send(LiveCommand::SendFiles {
                    generation: 1,
                    thread: thread.into(),
                    attachments,
                    request_id: 712,
                })
                .await
                .unwrap();
            assert_eq!(
                terminal(&mut events, 712).await.0,
                FileTransferPhase::Failed
            );
        }
        commands
            .send(LiveCommand::Load {
                generation: 999,
                thread: thread.into(),
                before: None,
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if matches!(
                    events.recv().await.unwrap(),
                    LiveEvent::Page {
                        generation: 999,
                        ..
                    }
                ) {
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(f.state.file.uploads.lock().unwrap().len(), uploads.len());
        assert_eq!(f.state.file.finals.lock().unwrap().len(), finals.len());
        stop.send(true).unwrap();
        task.await.unwrap();
    }
}

#[tokio::test]
async fn file_batch_tls_cancel_or_privacy_revocation_stops_unsent_tail_without_changing_recipient()
{
    for privacy in [false, true] {
        let f = Fixture::new(Reply::FileBatch(FILE_BATCH_STALL_SECOND));
        let (attachments, _) = selected(&f);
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
        online(&mut events).await;
        commands
            .send(LiveCommand::SendFiles {
                generation: 1,
                thread: "d:22".into(),
                attachments,
                request_id: 713,
            })
            .await
            .unwrap();
        stalled(&f).await;
        // Opening another conversation cannot retarget an in-flight selection.
        commands
            .send(LiveCommand::Load {
                generation: 2,
                thread: "d:44".into(),
                before: None,
            })
            .await
            .unwrap();
        // A stale cancel from that other conversation cannot cancel the active scope.
        commands
            .send(LiveCommand::CancelFiles {
                thread: "d:44".into(),
                request_id: 713,
            })
            .await
            .unwrap();
        // Use a second actor round trip as a barrier after the mismatched cancel.
        commands
            .send(LiveCommand::Load {
                generation: 3,
                thread: "d:44".into(),
                before: None,
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events.recv().await.unwrap() {
                    LiveEvent::Page { generation: 3, .. } => break,
                    LiveEvent::FilesTransfer {
                        request_id: 713,
                        phase,
                        ..
                    } => {
                        assert!(!matches!(
                            phase,
                            FileTransferPhase::Cancelled
                                | FileTransferPhase::Failed
                                | FileTransferPhase::Unknown
                                | FileTransferPhase::Accepted
                        ));
                    }
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
        if privacy {
            f.state.privacy_policy.store(1, Ordering::SeqCst);
            commands.send(LiveCommand::RefreshPrivacy).await.unwrap();
        } else {
            commands
                .send(LiveCommand::CancelFiles {
                    thread: "d:22".into(),
                    request_id: 713,
                })
                .await
                .unwrap();
        }
        let (phase, _, accepted, _) = terminal(&mut events, 713).await;
        assert_eq!(phase, FileTransferPhase::Cancelled);
        assert_eq!(accepted, 1);
        assert_eq!(f.state.file.finals.lock().unwrap().len(), 1);
        assert_eq!(f.state.file.uploads.lock().unwrap().len(), 3);
        assert!(f
            .state
            .file
            .uploads
            .lock()
            .unwrap()
            .iter()
            .all(|(p, _)| p["toid"] == "22" && p.get("grid").is_none()));
        stop.send(true).unwrap();
        task.await.unwrap();
    }
}

#[tokio::test]
async fn file_batch_tls_rejects_changed_source_before_upload_including_later_queued_member() {
    for changed_index in [0, 1] {
        let f = Fixture::new(Reply::FileBatch(FILE_BATCH_ACCEPT));
        let (attachments, _) = selected(&f);
        fs::write(&attachments[changed_index].path, vec![8u8; 70003]).unwrap();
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
        online(&mut events).await;
        commands
            .send(LiveCommand::SendFiles {
                generation: 1,
                thread: "d:22".into(),
                attachments,
                request_id: 714,
            })
            .await
            .unwrap();
        let (phase, _, accepted, _) = terminal(&mut events, 714).await;
        assert_eq!(phase, FileTransferPhase::Failed);
        assert_eq!(accepted, changed_index);
        assert_eq!(
            f.state.file.uploads.lock().unwrap().len(),
            changed_index * 2
        );
        assert_eq!(f.state.file.finals.lock().unwrap().len(), changed_index);
        stop.send(true).unwrap();
        task.await.unwrap();
    }
}

#[tokio::test]
async fn file_batch_tls_explicit_single_remaining_tail_does_not_resend_accepted_prefix() {
    let f = Fixture::new(Reply::FileBatch(FILE_BATCH_REJECT_SECOND));
    let (attachments, _) = selected(&f);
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
    online(&mut events).await;
    commands
        .send(LiveCommand::SendFiles {
            generation: 1,
            thread: "d:22".into(),
            attachments: attachments.clone(),
            request_id: 715,
        })
        .await
        .unwrap();
    let (phase, index, accepted, _) = terminal(&mut events, 715).await;
    assert_eq!((phase, index, accepted), (FileTransferPhase::Failed, 1, 1));
    assert_eq!(f.state.file.finals.lock().unwrap().len(), 2);
    // User removes the rejected second item and explicitly sends only the untouched tail.
    commands
        .send(LiveCommand::SendFiles {
            generation: 1,
            thread: "d:22".into(),
            attachments: vec![attachments[2].clone()],
            request_id: 716,
        })
        .await
        .unwrap();
    let (phase, index, accepted, messages) = terminal_count(&mut events, 716, 1).await;
    assert_eq!(
        (phase, index, accepted),
        (FileTransferPhase::Accepted, 0, 1)
    );
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].id, "903");
    {
        let finals = f.state.file.finals.lock().unwrap();
        assert_eq!(finals.len(), 3);
        assert_eq!(finals[2]["fileName"], attachments[2].name);
        assert_ne!(finals[2]["clientId"], finals[0]["clientId"]);
    }
    assert_eq!(f.state.file.uploads.lock().unwrap().len(), 6);
    stop.send(true).unwrap();
    task.await.unwrap();
    let db = rusqlite::Connection::open(f.profile.paths.data_dir.join("messages.sqlite")).unwrap();
    let states = db
        .prepare("SELECT state FROM attachment_outbox ORDER BY CAST(client_id AS INTEGER)")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(states, ["accepted", "rejected", "accepted"]);
}

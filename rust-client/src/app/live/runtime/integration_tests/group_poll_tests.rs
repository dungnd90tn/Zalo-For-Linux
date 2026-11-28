use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AppendReply {
    Accepted,
    Lost,
    Forbidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VoteReply {
    Accepted,
    Lost,
    AcceptedMulti,
    PartialMulti,
    Edit,
    LostEdit,
    Withdraw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CreateReply {
    Accepted,
    Lost,
    WrongGroup,
    Locked,
    PinDenied,
    BoardFull,
    PinMissing,
    PinWrongGroup,
    PinWrongId,
    PinWrongType,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CloseReply {
    Creator,
    Admin,
    LostAfterClose,
    StillOpen,
    Forbidden,
    AlreadyClosed,
}

impl CloseReply {
    fn server_closed(self, sends: usize) -> bool {
        self == Self::AlreadyClosed
            || (sends > 0 && matches!(self, Self::Creator | Self::Admin | Self::LostAfterClose))
    }
}

impl VoteReply {
    fn allows_multiple(self) -> bool {
        matches!(
            self,
            Self::AcceptedMulti | Self::PartialMulti | Self::Edit | Self::LostEdit
        )
    }

    fn has_public_results(self) -> bool {
        matches!(self, Self::Edit | Self::LostEdit | Self::Withdraw)
    }

    fn voted(self, sends: usize) -> (bool, bool) {
        match self {
            Self::Edit => (sends == 0, true),
            Self::LostEdit => (true, true),
            Self::Withdraw => (sends % 2 == 1, false),
            Self::Lost => (false, false),
            Self::AcceptedMulti => (sends > 0, sends > 0),
            Self::Accepted | Self::PartialMulti => (sends > 0, false),
        }
    }
}

pub(super) fn poll_notice() -> Value {
    json!({"error_code":0,"encrypt":0,"data":{"error_code":0,"data":{"groupMsgs":[
        {"uidFrom":"33","idTo":"22","msgId":"910","cliMsgId":"990",
         "ts":1760000000999_i64,"msgType":"group.poll","content":{"params":{
            "msg":{"vi":"%1$s đã tạo bình chọn %2$s"},
            "question":"Nhóm chọn ngày nào?","pollId":71,"isAnonymous":true
         }}}
    ]}}})
}

pub(super) fn poll_update_notice() -> Value {
    let mut frame = poll_notice();
    let notice = &mut frame["data"]["data"]["groupMsgs"][0];
    notice["msgId"] = json!("912");
    notice["cliMsgId"] = json!("992");
    notice["ts"] = json!(1760000001999_i64);
    notice["content"]["action"] = json!("vote");
    let params = json!({
        "pollId":71, "pollVer":2, "question":"Nhóm chọn ngày nào?",
        "msg":{"vi":"%1$s đã tham gia bình chọn %2$s"}
    });
    notice["content"]["params"] = Value::String(params.to_string());
    frame
}

pub(super) fn respond(
    stream: &mut impl Write,
    state: &State,
    cipher: &SessionCipher,
    path: &str,
    headers: &str,
    body: &[u8],
    reply: Reply,
) -> bool {
    let vote = match reply {
        Reply::GroupPollVote(mode) => Some(mode),
        _ => None,
    };
    let (route, query) = path.split_once('?').unwrap();
    let parameters = |encoded| {
        let (_, encrypted) = url::form_urlencoded::parse(encoded)
            .find(|(name, _)| name == "params")
            .unwrap();
        serde_json::from_slice::<Value>(&cipher.decrypt(&encrypted).unwrap()).unwrap()
    };
    let data = match route {
        "/api/group/getgi/v2" => {
            assert!(headers.starts_with("GET "));
            assert_eq!(parameters(query.as_bytes())["grid"], "22");
            json!({"groupId":"22","e2ee":false,"visibility":0})
        }
        "/api/group/getmg-v2" => {
            assert!(headers.starts_with("POST "));
            assert_eq!(parameters(body), json!({"gridVerMap":"{\"22\":0}"}));
            let locked = u8::from(matches!(
                reply,
                Reply::GroupPollCreate(CreateReply::Locked, ..)
            ));
            let admins = if matches!(reply, Reply::GroupPollClose(CloseReply::Admin)) {
                vec!["11"]
            } else {
                Vec::new()
            };
            json!({"gridInfoMap":{"22":{"groupId":"22","type":1,"creatorId":"33",
                "totalMember":2,"memVerList":["33_1","11_1"],"adminIds":admins,
                "setting":{"lockCreatePoll":locked,"setTopicOnly":u8::from(matches!(reply, Reply::GroupPollCreate(CreateReply::PinDenied, ..)))}}}})
        }
        "/api/board/pin/list" => {
            let Reply::GroupPollCreate(mode, _, _, _, true) = reply else {
                panic!("unexpected board preflight for plain poll creation");
            };
            assert!(headers.starts_with("GET "));
            assert_eq!(
                parameters(query.as_bytes()),
                json!({"groupId":"22","boardVersion":0,"imei":"native-fixture"})
            );
            let sends = state.http_sends.load(Ordering::SeqCst);
            let sent = sends > state.pin_fixture_board.load(Ordering::SeqCst);
            if sent {
                state.pin_fixture_board.store(sends, Ordering::SeqCst);
            }
            let (group, items) = if mode == CreateReply::BoardFull {
                ("22", vec![json!({"id":8,"type":0})])
            } else if sent && mode != CreateReply::PinMissing {
                (
                    if mode == CreateReply::PinWrongGroup {
                        "23"
                    } else {
                        "22"
                    },
                    vec![
                        json!({"id":if mode == CreateReply::PinWrongId {93} else {92},"type":if mode == CreateReply::PinWrongType {2} else {3},"params":{"global_msg_id":"910","client_msg_id":"990","senderUid":"33","msg_type":1}}),
                    ],
                )
            } else {
                ("22", Vec::new())
            };
            json!({"groupId":group,"boardVersion":1,"pinLimit":if mode == CreateReply::BoardFull {1} else {3},"items":items})
        }
        "/api/poll/create" => {
            let Reply::GroupPollCreate(
                mode,
                closes_at_ms,
                hide_vote_preview,
                allow_add_new_option,
                pin_on_create,
            ) = reply
            else {
                panic!("unexpected poll creation");
            };
            assert!(headers.starts_with("POST "));
            assert_eq!(query, "zpw_ver=681&zpw_type=24");
            let headers = headers.to_ascii_lowercase();
            assert!(headers.contains("cookie: zpw_sek=synthetic"));
            assert!(headers.contains("content-type: application/x-www-form-urlencoded"));
            assert_eq!(
                parameters(body),
                json!({"group_id":"22","question":"Chọn ngày nào?",
                    "options":["Thứ bảy","Chủ nhật"],"expired_time":closes_at_ms.unwrap_or(0),
                    "pinAct":pin_on_create,
                    "allow_multi_choices":true,"allow_add_new_option":allow_add_new_option && !hide_vote_preview,
                    "is_hide_vote_preview":hide_vote_preview,"is_anonymous":true,"poll_type":0,
                    "src":1,"imei":"native-fixture"})
            );
            state.http_sends.fetch_add(1, Ordering::SeqCst);
            match mode {
                CreateReply::Accepted
                | CreateReply::PinMissing
                | CreateReply::PinWrongGroup
                | CreateReply::PinWrongId
                | CreateReply::PinWrongType => json!({"poll_id":92,"group_id":"22"}),
                CreateReply::WrongGroup => json!({"poll_id":92,"group_id":"23"}),
                CreateReply::Lost => return true,
                CreateReply::Locked | CreateReply::PinDenied | CreateReply::BoardFull => {
                    panic!("the client sent a locked poll")
                }
            }
        }
        "/api/poll/end" => {
            let Reply::GroupPollClose(mode) = reply else {
                panic!("unexpected poll closure");
            };
            assert!(!matches!(
                mode,
                CloseReply::Forbidden | CloseReply::AlreadyClosed
            ));
            assert!(headers.starts_with("POST "));
            assert_eq!(query, "zpw_ver=681&zpw_type=24");
            let headers = headers.to_ascii_lowercase();
            assert!(headers.contains("cookie: zpw_sek=synthetic"));
            assert!(headers.contains("content-type: application/x-www-form-urlencoded"));
            assert_eq!(
                parameters(body),
                json!({"poll_id":71,"imei":"native-fixture"})
            );
            assert_eq!(state.http_sends.fetch_add(1, Ordering::SeqCst), 0);
            if mode == CloseReply::LostAfterClose {
                return true;
            }
            json!({})
        }
        "/api/poll/detail" => {
            assert!(headers.starts_with("GET "));
            assert!(query.starts_with("zpw_ver=681&zpw_type=24&"));
            assert!(headers
                .to_ascii_lowercase()
                .contains("cookie: zpw_sek=synthetic"));
            assert_eq!(
                parameters(query.as_bytes()),
                json!({"poll_id":71,"imei":"native-fixture"})
            );
            if let Reply::GroupPollAppend(mode) = reply {
                let mut options = vec![
                    json!({"option_id":1,"content":"Thứ bảy","votes":2,"voted":true}),
                    json!({"option_id":2,"content":"Chủ nhật","votes":0,"voted":false}),
                ];
                if mode == AppendReply::Accepted && state.http_sends.load(Ordering::SeqCst) > 0 {
                    options
                        .push(json!({"option_id":3,"content":"Thứ hai","votes":0,"voted":false}));
                }
                let inner = json!({"error_code":0,"data":{
                    "poll_id":71,"group_id":"22","question":"Nhóm chọn ngày nào?",
                    "closed":false,"creator":"33","is_anonymous":false,
                    "is_hide_vote_preview":false,"joined":true,"allow_multi_choices":false,
                    "allow_add_new_option":mode != AppendReply::Forbidden,"expired_time":0,"options":options
                }});
                let response = serde_json::to_vec(&json!({"error_code":0,
                    "data":cipher.encrypt(&serde_json::to_vec(&inner).unwrap()).unwrap()}))
                .unwrap();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    response.len()
                )
                .unwrap();
                stream.write_all(&response).unwrap();
                stream.flush().unwrap();
                return true;
            }
            let (wrong_id, (first, second)) = match (vote, reply) {
                (_, Reply::GroupPollClose(_)) => (false, (false, false)),
                (None, _) => {
                    let response = state.http_sends.fetch_add(1, Ordering::SeqCst);
                    (response == 2, (response == 1, false))
                }
                (Some(mode), _) => (false, mode.voted(state.http_sends.load(Ordering::SeqCst))),
            };
            let multi = vote.is_some_and(VoteReply::allows_multiple);
            let (creator, closed) = match reply {
                Reply::GroupPollClose(mode) => (
                    if matches!(mode, CloseReply::Admin | CloseReply::Forbidden) {
                        "33"
                    } else {
                        "11"
                    },
                    mode.server_closed(state.http_sends.load(Ordering::SeqCst)),
                ),
                _ => ("33", false),
            };
            json!({"poll_id":if wrong_id {72} else {71},"group_id":"22",
                "question":"Nhóm chọn ngày nào?","closed":closed,"creator":creator,"is_anonymous":true,
                "is_hide_vote_preview":!vote.is_some_and(VoteReply::has_public_results),
                "joined":first || second,"allow_multi_choices":multi,"expired_time":0,
                "options":[{"option_id":1,"content":"Thứ bảy","votes":2,"voted":first},
                           {"option_id":2,"content":"Chủ nhật","votes":0,"voted":second}]})
        }
        "/api/poll/option/add" => {
            let Reply::GroupPollAppend(mode) = reply else {
                panic!("unexpected option addition")
            };
            assert_ne!(mode, AppendReply::Forbidden);
            assert!(headers.starts_with("GET "));
            assert!(headers
                .to_ascii_lowercase()
                .contains("cookie: zpw_sek=synthetic"));
            assert_eq!(
                parameters(query.as_bytes()),
                json!({"poll_id":71,
                "new_options":"[{\"content\":\"Thứ hai\",\"voted\":false}]", "voted_option_ids":[1]})
            );
            assert_eq!(state.http_sends.fetch_add(1, Ordering::SeqCst), 0);
            if mode == AppendReply::Lost {
                return true;
            }
            json!({})
        }
        "/api/poll/vote" if vote.is_some() => {
            assert!(headers.starts_with("GET "));
            assert!(query.starts_with("zpw_ver=681&zpw_type=24&"));
            assert!(headers
                .to_ascii_lowercase()
                .contains("cookie: zpw_sek=synthetic"));
            let mode = vote.unwrap();
            let sends = state.http_sends.fetch_add(1, Ordering::SeqCst);
            let option_ids: &[u64] = match (mode, sends) {
                (VoteReply::Edit | VoteReply::LostEdit, 0) => &[2],
                (VoteReply::Withdraw, 0 | 2) => &[1],
                (VoteReply::Withdraw, 1) => &[],
                (mode, 0) if mode.allows_multiple() => &[2, 1],
                (_, 0) => &[1],
                _ => panic!("unexpected duplicate vote"),
            };
            assert_eq!(
                parameters(query.as_bytes()),
                json!({
                    "poll_id":71,"option_ids":option_ids,"imei":"native-fixture"
                })
            );
            if matches!(mode, VoteReply::Lost | VoteReply::LostEdit) {
                return true;
            }
            json!({"options":[{"option_id":1,"content":"Thứ bảy","votes":2,"voted":true}]})
        }
        _ => return false,
    };
    let inner = serde_json::to_vec(&json!({"error_code":0,"data":data})).unwrap();
    let response = serde_json::to_vec(&json!({
        "error_code":0,"data":cipher.encrypt(&inner).unwrap()
    }))
    .unwrap();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.len()
    )
    .unwrap();
    stream.write_all(&response).unwrap();
    stream.flush().unwrap();
    true
}

fn session(fixture: &Fixture) -> Arc<VerifiedSession> {
    session_with_board(fixture, false)
}

fn session_with_board(fixture: &Fixture, enable_board: bool) -> Arc<VerifiedSession> {
    let origin = json!(["https://wpa.zaloapp.com"]);
    let mut config_data = json!({
        "zpw_service_map_v3":{
            "group":origin,"chat":origin,"conversation":origin,"group_poll":origin,"group_board":origin
        },"zpw_ws":["wss://wpa.zaloapp.com"],"settings":{"features":{"group_topics":{"enable":1}}}
    });
    if !enable_board {
        config_data["zpw_service_map_v3"]
            .as_object_mut()
            .unwrap()
            .remove("group_board");
        config_data.as_object_mut().unwrap().remove("settings");
    }
    let config = ServerConfig::parse(&config_data).unwrap();
    Arc::new(synthetic_session(fixture.profile.clone(), config))
}

#[tokio::test]
async fn actual_poll_option_addition_preserves_vote_and_blocks_unknown_after_restart() {
    use crate::app::live::PollOptionOutcome;
    for mode in [
        AppendReply::Accepted,
        AppendReply::Lost,
        AppendReply::Forbidden,
    ] {
        let fixture = Fixture::new(Reply::GroupPollAppend(mode));
        let session = session(&fixture);
        for restart in 0..if mode == AppendReply::Lost { 2 } else { 1 } {
            let (commands, requests) = mpsc::channel(16);
            let (events, mut incoming) = mpsc::channel(64);
            let (stop, cancel) = watch::channel(false);
            let actor = tokio::spawn(run_with_transports(
                fixture.profile.clone(),
                session.clone(),
                requests,
                events,
                Arc::new(|| {}),
                cancel,
                fixture.transports(),
            ));
            tokio::time::timeout(Duration::from_secs(25), async {
                let (mut online, mut seeded, mut revision) = (false, restart != 0, None);
                while !online || !seeded || revision.is_none() {
                    match incoming.recv().await.unwrap() {
                        LiveEvent::Connection {
                            state: LiveConnection::Online,
                            ..
                        } => online = true,
                        LiveEvent::PrivacyChanged {
                            status: LivePrivacyStatus::Ready,
                            revision: r,
                            ..
                        } if r > 1 => revision = Some(r),
                        LiveEvent::Received { message, .. } if message.id == "910" => seeded = true,
                        LiveEvent::Fault { error, .. } => panic!("{error}"),
                        _ => {}
                    }
                }
                let revision = revision.unwrap();
                commands
                    .send(LiveCommand::Load {
                        generation: 1,
                        thread: "g:22".into(),
                        before: None,
                    })
                    .await
                    .unwrap();
                while !matches!(
                    incoming.recv().await.unwrap(),
                    LiveEvent::Page { generation: 1, .. }
                ) {}
                for (id, rev) in [(1, revision - 1), (2, revision)] {
                    commands
                        .send(LiveCommand::AddPollOption {
                            request_id: id,
                            generation: 1,
                            thread: "g:22".into(),
                            message_id: "910".into(),
                            privacy_revision: rev,
                            poll_id: 71,
                            text: " Thứ hai ".into(),
                        })
                        .await
                        .unwrap();
                    loop {
                        match incoming.recv().await.unwrap() {
                            LiveEvent::PollOptionAdded {
                                request_id,
                                outcome,
                                detail,
                                ..
                            } if request_id == id => {
                                let expected = if id == 1 || mode == AppendReply::Forbidden {
                                    PollOptionOutcome::Unavailable
                                } else if mode == AppendReply::Accepted {
                                    PollOptionOutcome::Accepted
                                } else {
                                    PollOptionOutcome::Unknown
                                };
                                assert_eq!(outcome, expected, "{mode:?} restart {restart}");
                                if outcome == PollOptionOutcome::Accepted {
                                    let d = detail.unwrap();
                                    assert_eq!(d.options.len(), 3);
                                    assert!(d.options[0].voted);
                                    assert!(!d.options[2].voted);
                                    assert!(!d.option_add_pending);
                                }
                                break;
                            }
                            LiveEvent::Fault { error, .. } => panic!("{error}"),
                            _ => {}
                        }
                    }
                }
            })
            .await
            .unwrap();
            stop.send(true).unwrap();
            actor.await.unwrap();
        }
        assert_eq!(
            fixture.state.http_sends.load(Ordering::SeqCst),
            usize::from(mode != AppendReply::Forbidden)
        );
    }
}

#[tokio::test]
async fn actual_poll_closure_checks_role_and_server_state_and_never_resends_uncertain_end() {
    use crate::app::live::PollCloseOutcome;

    async fn matching(
        events: &mut mpsc::Receiver<LiveEvent>,
        accepts: impl Fn(&LiveEvent) -> bool,
    ) -> LiveEvent {
        loop {
            let event = events.recv().await.expect("poll worker is running");
            if let LiveEvent::Fault { error, .. } = &event {
                panic!("poll closure fixture fault: {error}");
            }
            if accepts(&event) {
                return event;
            }
        }
    }

    for (mode, outcome, sends) in [
        (CloseReply::Creator, PollCloseOutcome::Accepted, 1),
        (CloseReply::Admin, PollCloseOutcome::Accepted, 1),
        (CloseReply::LostAfterClose, PollCloseOutcome::Accepted, 1),
        (CloseReply::StillOpen, PollCloseOutcome::Unknown, 1),
        (CloseReply::Forbidden, PollCloseOutcome::Unavailable, 0),
        (CloseReply::AlreadyClosed, PollCloseOutcome::Unavailable, 0),
    ] {
        let fixture = Fixture::new(Reply::GroupPollClose(mode));
        let session = session(&fixture);
        let starts = if mode == CloseReply::StillOpen { 2 } else { 1 };
        for restart in 0..starts {
            let (commands, requests) = mpsc::channel(16);
            let (events, mut incoming) = mpsc::channel(64);
            let (stop, cancel) = watch::channel(false);
            let actor = tokio::spawn(run_with_transports(
                fixture.profile.clone(),
                session.clone(),
                requests,
                events,
                Arc::new(|| {}),
                cancel,
                fixture.transports(),
            ));
            tokio::time::timeout(Duration::from_secs(25), async {
                let (mut revision, mut online, mut seeded) = (None, false, restart != 0);
                while !online || !seeded || revision.is_none() {
                    match matching(&mut incoming, |_| true).await {
                        LiveEvent::PrivacyChanged {
                            status: LivePrivacyStatus::Ready,
                            revision: ready,
                            ..
                        } if ready > 1 => revision = Some(ready),
                        LiveEvent::Connection { state: LiveConnection::Online, .. } => online = true,
                        LiveEvent::Received { message, .. } if message.id == "910" => seeded = true,
                        _ => {}
                    }
                }
                let revision = revision.unwrap();
                commands.send(LiveCommand::Load {
                    generation: 1, thread: "g:22".into(), before: None,
                }).await.unwrap();
                matching(&mut incoming, |event| matches!(event, LiveEvent::Page { generation: 1, .. })).await;
                let read = |request_id| LiveCommand::LoadPollDetail {
                    request_id, generation: 1, thread: "g:22".into(),
                    message_id: "910".into(), privacy_revision: revision,
                };
                let close = |request_id, privacy_revision, poll_id| LiveCommand::ClosePoll {
                    request_id, generation: 1, thread: "g:22".into(),
                    message_id: "910".into(), privacy_revision, poll_id,
                };
                commands.send(read(1)).await.unwrap();
                let LiveEvent::PollDetail {detail: Some(detail), ..} = matching(
                    &mut incoming, |event| matches!(event, LiveEvent::PollDetail {request_id: 1, ..}),
                ).await else { panic!("missing poll details: {mode:?}") };
                assert_eq!(detail.closed, mode == CloseReply::AlreadyClosed);
                assert_eq!(detail.close_pending, restart != 0);
                assert_eq!(detail.can_close, restart == 0 && !matches!(mode, CloseReply::AlreadyClosed | CloseReply::Forbidden));

                for (id, command, expected) in [
                    (2, close(2, revision - 1, 71), PollCloseOutcome::Unavailable),
                    (3, close(3, revision, 72), PollCloseOutcome::Unavailable),
                    (4, close(4, revision, 71), outcome),
                ] {
                    commands.send(command).await.unwrap();
                    let LiveEvent::PollCloseFinished {account_id, thread, message_id, outcome, detail, ..} = matching(
                        &mut incoming, |event| matches!(event, LiveEvent::PollCloseFinished {request_id, ..} if *request_id == id),
                    ).await else { unreachable!() };
                    assert_eq!((account_id.as_str(), thread.as_str(), message_id.as_str()), ("11", "g:22", "910"));
                    if restart != 0 && id == 4 {
                        assert!(matches!(outcome, PollCloseOutcome::Unknown | PollCloseOutcome::Unavailable));
                    } else {
                        assert_eq!(outcome, expected, "{mode:?}, request {id}");
                    }
                    if outcome == PollCloseOutcome::Accepted {
                        let detail = detail.expect("confirmation came from fresh detail");
                        assert!(detail.closed);
                        assert!(!detail.close_pending);
                        assert!(!detail.can_vote);
                        assert!(!detail.can_close);
                    }
                }
                commands.send(read(5)).await.unwrap();
                let LiveEvent::PollDetail { detail: Some(detail), .. } = matching(
                    &mut incoming, |event| matches!(event, LiveEvent::PollDetail {request_id: 5, ..}),
                ).await else { panic!("missing details after poll closure: {mode:?}") };
                assert_eq!(detail.closed, mode.server_closed(sends));
                assert_eq!(detail.close_pending, mode == CloseReply::StillOpen);
                assert!(!detail.can_close);
            }).await.unwrap_or_else(|_| panic!("poll closure timed out: {mode:?}, restart {restart}"));
            stop.send(true).unwrap();
            actor.await.unwrap();
        }
        assert_eq!(
            fixture.state.http_sends.load(Ordering::SeqCst),
            sends,
            "{mode:?}"
        );
    }
}

#[tokio::test]
async fn actual_group_poll_creation_is_correlated_and_uncertain_drafts_are_never_resent() {
    use crate::{app::live::PollCreateOutcome, domain::poll::PollDraft};

    let scheduled = Some(now_ms() + 60 * 60 * 1_000);
    for (
        mode,
        closes_at_ms,
        hide_vote_preview,
        allow_add_new_option,
        pin_on_create,
        expected,
        sends,
    ) in [
        (
            CreateReply::Accepted,
            None,
            false,
            false,
            false,
            PollCreateOutcome::Accepted { poll_id: 92 },
            2,
        ),
        (
            CreateReply::Accepted,
            None,
            true,
            false,
            false,
            PollCreateOutcome::Accepted { poll_id: 92 },
            2,
        ),
        (
            CreateReply::Accepted,
            scheduled,
            false,
            false,
            false,
            PollCreateOutcome::Accepted { poll_id: 92 },
            2,
        ),
        (
            CreateReply::Lost,
            None,
            false,
            false,
            false,
            PollCreateOutcome::Unknown,
            1,
        ),
        (
            CreateReply::Lost,
            scheduled,
            false,
            false,
            false,
            PollCreateOutcome::Unknown,
            1,
        ),
        (
            CreateReply::Lost,
            scheduled,
            true,
            false,
            false,
            PollCreateOutcome::Unknown,
            1,
        ),
        (
            CreateReply::WrongGroup,
            None,
            false,
            false,
            false,
            PollCreateOutcome::Unknown,
            1,
        ),
        (
            CreateReply::Locked,
            None,
            false,
            false,
            false,
            PollCreateOutcome::Unavailable,
            0,
        ),
        (
            CreateReply::Accepted,
            None,
            false,
            true,
            false,
            PollCreateOutcome::Accepted { poll_id: 92 },
            2,
        ),
        (
            CreateReply::Lost,
            scheduled,
            false,
            true,
            false,
            PollCreateOutcome::Unknown,
            1,
        ),
        (
            CreateReply::Accepted,
            scheduled,
            true,
            true,
            false,
            PollCreateOutcome::Accepted { poll_id: 92 },
            2,
        ),
        (
            CreateReply::Accepted,
            None,
            false,
            false,
            true,
            PollCreateOutcome::CreatedPinned { poll_id: 92 },
            2,
        ),
        (
            CreateReply::Lost,
            None,
            false,
            false,
            true,
            PollCreateOutcome::Unknown,
            1,
        ),
        (
            CreateReply::PinMissing,
            None,
            false,
            false,
            true,
            PollCreateOutcome::CreatedPinUnconfirmed { poll_id: 92 },
            2,
        ),
        (
            CreateReply::PinWrongGroup,
            None,
            false,
            false,
            true,
            PollCreateOutcome::CreatedPinUnconfirmed { poll_id: 92 },
            2,
        ),
        (
            CreateReply::PinWrongId,
            None,
            false,
            false,
            true,
            PollCreateOutcome::CreatedPinUnconfirmed { poll_id: 92 },
            2,
        ),
        (
            CreateReply::PinWrongType,
            None,
            false,
            false,
            true,
            PollCreateOutcome::CreatedPinUnconfirmed { poll_id: 92 },
            2,
        ),
        (
            CreateReply::PinDenied,
            None,
            false,
            false,
            true,
            PollCreateOutcome::Unavailable,
            0,
        ),
        (
            CreateReply::BoardFull,
            None,
            false,
            false,
            true,
            PollCreateOutcome::Unavailable,
            0,
        ),
    ] {
        let fixture = Fixture::new(Reply::GroupPollCreate(
            mode,
            closes_at_ms,
            hide_vote_preview,
            allow_add_new_option,
            pin_on_create,
        ));
        let session = session_with_board(&fixture, pin_on_create);
        for restart in 0..2 {
            let (commands, requests) = mpsc::channel(16);
            let (events, mut incoming) = mpsc::channel(64);
            let (stop, cancel) = watch::channel(false);
            let actor = tokio::spawn(run_with_transports(
                fixture.profile.clone(),
                session.clone(),
                requests,
                events,
                Arc::new(|| {}),
                cancel,
                fixture.transports(),
            ));
            tokio::time::timeout(Duration::from_secs(20), async {
                let mut revision = None;
                let mut online = false;
                let mut seeded = restart != 0;
                while !online || !seeded || revision.is_none() {
                    match incoming.recv().await.unwrap() {
                        LiveEvent::PrivacyChanged {
                            status: LivePrivacyStatus::Ready,
                            revision: id,
                            ..
                        } if id > 1 => revision = Some(id),
                        LiveEvent::Connection {
                            state: LiveConnection::Online,
                            ..
                        } => {
                            online = true;
                        }
                        LiveEvent::Received { message, .. } if message.id == "910" => seeded = true,
                        LiveEvent::Fault { error, .. } => {
                            panic!("synthetic creation startup failed: {error}")
                        }
                        _ => {}
                    }
                }
                let revision = revision.unwrap();
                for generation in [1, 2] {
                    commands
                        .send(LiveCommand::Load {
                            generation,
                            thread: "g:22".into(),
                            before: None,
                        })
                        .await
                        .unwrap();
                    loop {
                        if let LiveEvent::Page {
                            generation: page,
                            messages,
                            ..
                        } = incoming.recv().await.unwrap()
                        {
                            if page == generation {
                                assert_eq!(
                                    messages.len(),
                                    1,
                                    "a create reply did not carry a message"
                                );
                                assert_eq!(messages[0].id, "910");
                                break;
                            }
                        }
                    }
                    if generation == 2 {
                        break;
                    }
                    for (id, generation, privacy_revision, deadline, outcome) in [
                        (1, 9, revision, closes_at_ms, PollCreateOutcome::Unavailable),
                        (
                            2,
                            1,
                            revision - 1,
                            closes_at_ms,
                            PollCreateOutcome::Unavailable,
                        ),
                        (3, 1, revision, Some(1), PollCreateOutcome::Unavailable),
                        (4, 1, revision, closes_at_ms, expected),
                    ] {
                        let draft = PollDraft {
                            question: if restart == 0 {
                                " Chọn ngày nào? "
                            } else {
                                "Chọn ngày nào?"
                            }
                            .into(),
                            options: vec![" Thứ bảy".into(), "Chủ nhật ".into()],
                            allow_multi_choices: true,
                            anonymous: true,
                            hide_vote_preview,
                            allow_add_new_option,
                            pin_on_create,
                            closes_at_ms: deadline,
                        };
                        commands
                            .send(LiveCommand::CreatePoll {
                                request_id: id,
                                generation,
                                thread: "g:22".into(),
                                privacy_revision,
                                draft,
                            })
                            .await
                            .unwrap();
                        loop {
                            match incoming.recv().await.unwrap() {
                                LiveEvent::PollCreated {
                                    account_id,
                                    thread,
                                    request_id,
                                    generation: page,
                                    privacy_revision: sent_revision,
                                    outcome: actual,
                                } => {
                                    assert_eq!(
                                        (account_id.as_str(), thread.as_str()),
                                        ("11", "g:22")
                                    );
                                    assert_eq!(
                                        (request_id, page, sent_revision, actual),
                                        (id, generation, privacy_revision, outcome)
                                    );
                                    break;
                                }
                                LiveEvent::Fault { error, .. } => {
                                    panic!("synthetic creation failed: {error}")
                                }
                                _ => {}
                            }
                        }
                    }
                }
            })
            .await
            .unwrap();
            stop.send(true).unwrap();
            actor.await.unwrap();
        }
        assert_eq!(
            fixture.state.http_sends.load(Ordering::SeqCst),
            sends,
            "mode {mode:?}, deadline {closes_at_ms:?}, hidden preview {hide_vote_preview}, pin {pin_on_create}"
        );
    }
}

#[tokio::test]
async fn poll_control_hint_requires_an_authenticated_visible_group() {
    let fixture = Fixture::new(Reply::GroupPoll);
    let mut connection = fixture.connection().await;
    let db = Database::open(fixture.profile.clone(), "11".into())
        .await
        .unwrap();
    let (tx, mut rx) = mpsc::channel(8);
    let events = Events {
        unread: None,
        account: "11".into(),
        tx,
        repaint: Arc::new(|| {}),
        privacy: Default::default(),
    };
    let hint = json!({"controlId":"8","content":{
        "act_type":"poll","idTo":"22","content":{"action":"vote","params":"{\"pollId\":71}"}
    }});
    let control = |cmd| DecodedFrame {
        cmd,
        sub_cmd: 0,
        payload: json!({"error_code":0,"data":{"controls":[hint.clone(),hint.clone()]}}),
    };
    let ready = |hidden: bool| privacy::Projection {
        status: LivePrivacyStatus::Ready,
        revision: 4,
        confirmed: true,
        hidden: if hidden {
            ["g:22".into()].into_iter().collect()
        } else {
            Default::default()
        },
        unlocked: None,
    };
    *events.privacy.write().unwrap() = ready(false);
    connection
        .process(control(601), &db, &events)
        .await
        .unwrap();
    assert!(rx.try_recv().is_err());
    assert_eq!(connection.next().await.unwrap().unwrap().cmd, 1);

    *events.privacy.write().unwrap() = ready(true);
    connection
        .process(control(601), &db, &events)
        .await
        .unwrap();
    assert!(rx.try_recv().is_err());

    *events.privacy.write().unwrap() = ready(false);
    connection
        .process(control(603), &db, &events)
        .await
        .unwrap();
    assert!(rx.try_recv().is_err());
    connection
        .process(control(601), &db, &events)
        .await
        .unwrap();
    assert!(matches!(
        rx.try_recv(),
        Ok(LiveEvent::PollNoticeChanged { account_id, thread, poll_id: 71 })
            if account_id == "11" && thread == "g:22"
    ));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn actual_group_poll_detail_is_scoped_and_results_obey_privacy() {
    let fixture = Fixture::new(Reply::GroupPoll);
    let session = session(&fixture);
    let (commands, requests) = mpsc::channel(16);
    let (events, mut incoming) = mpsc::channel(64);
    let (stop, cancel) = watch::channel(false);
    let actor = tokio::spawn(run_with_transports(
        fixture.profile.clone(),
        session,
        requests,
        events,
        Arc::new(|| {}),
        cancel,
        fixture.transports(),
    ));

    tokio::time::timeout(Duration::from_secs(20), async {
        let (mut online, mut saved, mut revision, mut enabled) = (false, false, None, false);
        let mut update_saved = false;
        while !online || !saved || !update_saved || revision.is_none() || !enabled {
            match incoming.recv().await.unwrap() {
                LiveEvent::Connection {
                    state: LiveConnection::Online,
                    ..
                } => online = true,
                LiveEvent::PollDetailCapability { available, .. } => enabled = available,
                LiveEvent::PrivacyChanged {
                    status: LivePrivacyStatus::Ready,
                    revision: id,
                    ..
                } if id > 1 => revision = Some(id),
                LiveEvent::Received { message, .. } if message.id == "910" => saved = true,
                LiveEvent::Received { message, .. } if message.id == "912" => {
                    assert!(!update_saved, "replayed poll update was published twice");
                    assert_eq!(
                        (message.account_id.as_str(), message.thread_id.as_str()),
                        ("11", "g:22")
                    );
                    assert!(matches!(message.media,
                        Some(crate::domain::MediaDescriptor::Poll(poll)) if poll.poll_id == Some(71)
                    ));
                    update_saved = true;
                }
                LiveEvent::Fault { error, .. } => panic!("synthetic poll startup failed: {error}"),
                _ => {}
            }
        }
        let revision = revision.unwrap();
        commands
            .send(LiveCommand::Load {
                generation: 1,
                thread: "g:22".into(),
                before: None,
            })
            .await
            .unwrap();
        while !matches!(
            incoming.recv().await.unwrap(),
            LiveEvent::Page { generation: 1, .. }
        ) {}

        for (id, thread, message, request_revision, expected) in [
            (1, "g:33", "910", revision, None),
            (2, "g:22", "911", revision, None),
            (3, "g:22", "910", revision - 1, None),
            (4, "g:22", "910", revision, Some([None, None])),
            (5, "g:22", "910", revision, Some([Some(2), Some(0)])),
            (6, "g:22", "910", revision, None),
        ] {
            commands
                .send(LiveCommand::LoadPollDetail {
                    generation: 1,
                    thread: thread.into(),
                    message_id: message.into(),
                    request_id: id,
                    privacy_revision: request_revision,
                })
                .await
                .unwrap();
            loop {
                match incoming.recv().await.unwrap() {
                    LiveEvent::PollDetail {
                        account_id,
                        thread: actual_thread,
                        message_id,
                        request_id,
                        generation,
                        poll_id,
                        detail,
                        ..
                    } => {
                        assert_eq!(
                            (
                                account_id.as_str(),
                                actual_thread.as_str(),
                                message_id.as_str(),
                                request_id,
                                generation
                            ),
                            ("11", thread, message, id, 1)
                        );
                        assert_eq!(poll_id, expected.map(|_| 71));
                        assert_eq!(
                            detail.as_ref().map(|details| {
                                assert_eq!(details.question, "Nhóm chọn ngày nào?");
                                assert_eq!(details.options[0].text, "Thứ bảy");
                                assert_eq!(details.options[1].text, "Chủ nhật");
                                assert!(details.anonymous);
                                assert_eq!(details.results_withheld, id == 4);
                                [details.options[0].votes, details.options[1].votes]
                            }),
                            expected
                        );
                        break;
                    }
                    LiveEvent::Fault { error, .. } => {
                        panic!("synthetic poll request failed: {error}")
                    }
                    LiveEvent::Received { message, .. } if message.id == "912" => {
                        panic!("replayed poll update was published twice")
                    }
                    _ => {}
                }
            }
        }
    })
    .await
    .unwrap();
    stop.send(true).unwrap();
    actor.await.unwrap();
    assert_eq!(fixture.state.http_sends.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn actual_group_poll_vote_checks_fresh_choice_and_never_resends_after_restart() {
    use crate::app::live::PollVoteOutcome;

    for mode in [
        VoteReply::Accepted,
        VoteReply::Lost,
        VoteReply::AcceptedMulti,
        VoteReply::PartialMulti,
        VoteReply::Edit,
        VoteReply::LostEdit,
        VoteReply::Withdraw,
    ] {
        let fixture = Fixture::new(Reply::GroupPollVote(mode));
        let session = session(&fixture);
        let first = match mode {
            VoteReply::Accepted
            | VoteReply::AcceptedMulti
            | VoteReply::Edit
            | VoteReply::Withdraw => PollVoteOutcome::Accepted,
            VoteReply::PartialMulti => PollVoteOutcome::Joined,
            VoteReply::Lost | VoteReply::LostEdit => PollVoteOutcome::Unknown,
        };
        let restarted = match mode {
            VoteReply::Lost | VoteReply::LostEdit => PollVoteOutcome::Unknown,
            VoteReply::Edit => PollVoteOutcome::Unavailable,
            VoteReply::Withdraw => PollVoteOutcome::Accepted,
            _ => PollVoteOutcome::Joined,
        };
        for (restart, expected) in [first, restarted].into_iter().enumerate() {
            let (commands, requests) = mpsc::channel(16);
            let (events, mut incoming) = mpsc::channel(64);
            let (stop, cancel) = watch::channel(false);
            let actor = tokio::spawn(run_with_transports(
                fixture.profile.clone(),
                session.clone(),
                requests,
                events,
                Arc::new(|| {}),
                cancel,
                fixture.transports(),
            ));
            tokio::time::timeout(Duration::from_secs(20), async {
                let (mut online, mut revision) = (false, None);
                while !online || revision.is_none() {
                    match incoming.recv().await.unwrap() {
                        LiveEvent::Connection {
                            state: LiveConnection::Online,
                            ..
                        } => online = true,
                        LiveEvent::PrivacyChanged {
                            status: LivePrivacyStatus::Ready,
                            revision: id,
                            ..
                        } if id > 1 => revision = Some(id),
                        LiveEvent::Fault { error, .. } => {
                            panic!("synthetic vote setup failed: {error}")
                        }
                        _ => {}
                    }
                }
                let revision = revision.unwrap();
                commands
                    .send(LiveCommand::Load {
                        generation: 1,
                        thread: "g:22".into(),
                        before: None,
                    })
                    .await
                    .unwrap();
                while !matches!(
                    incoming.recv().await.unwrap(),
                    LiveEvent::Page { generation: 1, .. }
                ) {}

                let single = vec![(1, "Thứ bảy")];
                let multiple = vec![(2, "Chủ nhật"), (1, "Thứ bảy")];
                let mut attempts = Vec::new();
                match mode {
                    VoteReply::Edit | VoteReply::LostEdit => {
                        let target = vec![(2, "Chủ nhật")];
                        if restart == 0 {
                            attempts.push((
                                target.clone(),
                                Some(vec![(2, "Chủ nhật"), (1, "Tên cũ")]),
                                PollVoteOutcome::Unavailable,
                            ));
                            attempts.push((
                                multiple.iter().copied().rev().collect(),
                                Some(multiple.clone()),
                                PollVoteOutcome::Unavailable,
                            ));
                        }
                        attempts.push((target, Some(multiple), expected));
                    }
                    VoteReply::Withdraw => {
                        attempts.push((single.clone(), None, expected));
                        if restart == 0 {
                            attempts.push((Vec::new(), Some(single), PollVoteOutcome::Accepted));
                        }
                    }
                    _ => {
                        let selection = if mode.allows_multiple() {
                            multiple.clone()
                        } else {
                            single
                        };
                        if restart == 0 {
                            let mut stale = selection.clone();
                            stale.last_mut().unwrap().1 = "Phương án cũ";
                            attempts.push((stale, None, PollVoteOutcome::Unavailable));
                            if !mode.allows_multiple() {
                                attempts.push((multiple, None, PollVoteOutcome::Unavailable));
                            }
                        }
                        attempts.push((selection, None, expected));
                    }
                }
                let owned = |choices: Vec<(_, &str)>| {
                    choices
                        .into_iter()
                        .map(|(id, label)| (id, label.to_owned()))
                        .collect()
                };
                for (index, (choices, previous, expected)) in attempts.into_iter().enumerate() {
                    let id = index as u64 + 1;
                    commands
                        .send(LiveCommand::VotePoll {
                            generation: 1,
                            thread: "g:22".into(),
                            message_id: "910".into(),
                            request_id: id,
                            privacy_revision: revision,
                            poll_id: 71,
                            choices: owned(choices),
                            previous: previous.map(owned),
                        })
                        .await
                        .unwrap();
                    loop {
                        match incoming.recv().await.unwrap() {
                            LiveEvent::PollVoteFinished {
                                account_id,
                                thread,
                                message_id,
                                request_id,
                                generation,
                                outcome,
                                detail,
                                ..
                            } => {
                                assert_eq!(
                                    (
                                        account_id.as_str(),
                                        thread.as_str(),
                                        message_id.as_str(),
                                        request_id,
                                        generation
                                    ),
                                    ("11", "g:22", "910", id, 1)
                                );
                                assert_eq!(outcome, expected);
                                if mode == VoteReply::Accepted
                                    && outcome == PollVoteOutcome::Accepted
                                {
                                    let detail = detail.as_ref().unwrap();
                                    assert_eq!(detail.joined, Some(true));
                                    assert!(!detail.results_withheld);
                                    assert_eq!(detail.options[0].votes, Some(2));
                                    assert_eq!(detail.options[1].votes, Some(0));
                                    assert!(!detail.can_edit_vote);
                                }
                                if mode == VoteReply::Withdraw && index == 1 {
                                    let detail = detail.unwrap();
                                    assert_eq!(detail.joined, Some(false));
                                    assert!(detail.can_vote);
                                }
                                break;
                            }
                            LiveEvent::Fault { error, .. } => {
                                panic!("synthetic vote failed: {error}")
                            }
                            _ => {}
                        }
                    }
                }
            })
            .await
            .unwrap();
            stop.send(true).unwrap();
            actor.await.unwrap();
            let expected_sends = if mode == VoteReply::Withdraw {
                restart + 2
            } else {
                1
            };
            assert_eq!(
                fixture.state.http_sends.load(Ordering::SeqCst),
                expected_sends
            );
        }
    }
}

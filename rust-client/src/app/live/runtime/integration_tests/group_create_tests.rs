//! Group creation against the isolated TLS fixture; never a real account.
use super::*;
use crate::{
    app::live::GroupCreateOutcome,
    domain::group_create::GroupDraft,
    store::directory::{DirectoryBatch, DirectoryRecord},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Accepted,
    Partial,
    MissingSuccess,
    UnexpectedSuccess,
    DuplicateSuccess,
    InvalidGroup,
    Rejected,
    Lost,
    NotFriend,
    Blocked,
    ForeignFriend,
    Hidden,
}

impl Mode {
    fn dispatched(self) -> bool {
        !matches!(
            self,
            Self::NotFriend | Self::Blocked | Self::ForeignFriend | Self::Hidden
        )
    }

    fn expected(self) -> GroupCreateOutcome {
        match self {
            Self::NotFriend | Self::Blocked | Self::ForeignFriend | Self::Hidden => {
                GroupCreateOutcome::Unavailable
            }
            Self::InvalidGroup | Self::Rejected | Self::Lost => GroupCreateOutcome::Unknown,
            _ => GroupCreateOutcome::Created {
                group_id: "92".into(),
                confirmed_members: match self {
                    Self::Accepted => Some(2),
                    Self::Partial => Some(1),
                    _ => None,
                },
                requested_members: 2,
            },
        }
    }
}

pub(super) fn respond(
    stream: &mut impl Write,
    state: &State,
    cipher: &SessionCipher,
    mode: Mode,
    path: &str,
    headers: &str,
    body: &[u8],
) -> bool {
    let (route, query) = path.split_once('?').unwrap();
    if route != "/api/group/create/v2" {
        return false;
    }
    assert!(
        mode.dispatched(),
        "ineligible creation reached the server: {mode:?}"
    );
    assert!(headers.starts_with("GET "));
    assert!(body.is_empty());
    assert!(query.starts_with("zpw_ver=681&zpw_type=24&"));
    assert!(headers
        .to_ascii_lowercase()
        .contains("cookie: zpw_sek=synthetic"));
    let encrypted = url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == "params")
        .unwrap()
        .1;
    let mut parameters: Value =
        serde_json::from_slice(&cipher.decrypt(&encrypted).unwrap()).unwrap();
    // NMlV.next() supplies a JSON number in Unix milliseconds, not an opaque ID string.
    let client = parameters["clientId"].as_u64().unwrap();
    assert!(client.abs_diff(now_ms() as u64) < 60_000);
    parameters.as_object_mut().unwrap().remove("clientId");
    assert_eq!(
        parameters,
        json!({
            "gname":"Nhóm tổng hợp", "gdesc":null, "members":["44","55"],
            "memberTypes":[-1,-1], "nameChanged":1, "createLink":1,
            "clientLang":"VN", "imei":"native-fixture", "groupType":1
        })
    );
    assert_eq!(state.http_sends.fetch_add(1, Ordering::SeqCst), 0);
    if mode == Mode::Lost {
        return true;
    }
    let mut data = json!({"groupId":"92"});
    match mode {
        Mode::Accepted => data["sucessMembers"] = json!(["44", "55", "11"]),
        Mode::Partial => data["sucessMembers"] = json!(["44"]),
        Mode::UnexpectedSuccess => data["sucessMembers"] = json!(["44", "66"]),
        Mode::DuplicateSuccess => data["sucessMembers"] = json!(["44", "44"]),
        Mode::InvalidGroup => data["groupId"] = json!("not-a-group"),
        _ => {}
    }
    let inner = json!({"error_code":if mode == Mode::Rejected {175} else {0},"data":data});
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
    true
}

fn seed(fixture: &Fixture, mode: Mode) {
    let mut store =
        MessageStore::open(&fixture.profile.paths.data_dir.join("messages.sqlite")).unwrap();
    let entry = |id: &str| DirectoryRecord {
        remote_id: id.into(),
        is_group: false,
        display_name: format!("Bạn {id}"),
        avatar_url: None,
        is_friend: Some(!(mode == Mode::NotFriend && id == "55")),
        is_blocked: Some(mode == Mode::Blocked && id == "55"),
        member_count: None,
    };
    for account in ["11", "33"] {
        let entries = if account == "11" && mode == Mode::ForeignFriend {
            vec![entry("44")]
        } else {
            vec![entry("44"), entry("55")]
        };
        store
            .apply_directory_batch(&DirectoryBatch {
                account_id: account.into(),
                entries,
                messages: vec![],
                message_info: vec![],
                message_media: vec![],
                message_quotes: vec![],
                observed_at_ms: 1,
            })
            .unwrap();
    }
}

#[tokio::test]
async fn actual_group_creation_is_scoped_truthful_and_never_repeats_an_uncertain_member_set() {
    for mode in [
        Mode::Accepted,
        Mode::Partial,
        Mode::MissingSuccess,
        Mode::UnexpectedSuccess,
        Mode::DuplicateSuccess,
        Mode::InvalidGroup,
        Mode::Rejected,
        Mode::Lost,
        Mode::NotFriend,
        Mode::Blocked,
        Mode::ForeignFriend,
        Mode::Hidden,
    ] {
        let fixture = Fixture::new(Reply::GroupCreate(mode));
        seed(&fixture, mode);
        let session = fixture.session();
        for restart in 0..if mode == Mode::Lost { 2 } else { 1 } {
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
                let (mut online, mut revision) = (false, None);
                while !online || revision.is_none() {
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
                        LiveEvent::Fault { error, .. } => {
                            panic!("creation startup {mode:?}: {error}")
                        }
                        _ => {}
                    }
                }
                let revision = revision.unwrap();
                if restart == 0 {
                    commands
                        .send(LiveCommand::GroupCreateTargets {
                            request_id: 10,
                            privacy_revision: revision,
                            query: "ban".into(),
                        })
                        .await
                        .unwrap();
                    loop {
                        match incoming.recv().await.unwrap() {
                            LiveEvent::GroupCreateTargets {
                                account_id,
                                request_id: 10,
                                targets,
                                ..
                            } => {
                                assert_eq!(account_id, "11");
                                let ids: Vec<_> = targets
                                    .unwrap()
                                    .into_iter()
                                    .map(|row| row.contact)
                                    .collect();
                                assert_eq!(
                                    ids,
                                    if mode.dispatched() {
                                        vec!["44", "55"]
                                    } else {
                                        vec!["44"]
                                    }
                                );
                                break;
                            }
                            LiveEvent::Fault { error, .. } => panic!("{error}"),
                            _ => {}
                        }
                    }
                }
                for (request_id, rev) in [(1, revision - 1), (2, revision)] {
                    let renamed = restart > 0;
                    commands
                        .send(LiveCommand::CreateGroup {
                            request_id,
                            privacy_revision: rev,
                            draft: GroupDraft {
                                name: if renamed {
                                    "Đổi tên không gửi lại"
                                } else {
                                    " Nhóm tổng hợp "
                                }
                                .into(),
                                members: if renamed {
                                    vec!["55".into(), "44".into()]
                                } else {
                                    vec!["44".into(), "55".into()]
                                },
                            },
                        })
                        .await
                        .unwrap();
                    loop {
                        match incoming.recv().await.unwrap() {
                            LiveEvent::GroupCreated {
                                account_id,
                                request_id: actual,
                                outcome,
                                ..
                            } if actual == request_id => {
                                assert_eq!(account_id, "11");
                                let expected = if request_id == 1 {
                                    // The privacy projection withholds stale outcomes.
                                    GroupCreateOutcome::Unknown
                                } else {
                                    mode.expected()
                                };
                                assert_eq!(outcome, expected, "{mode:?},restart {restart}");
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
            usize::from(mode.dispatched()),
            "{mode:?}"
        );
        let conn =
            rusqlite::Connection::open(fixture.profile.paths.data_dir.join("messages.sqlite"))
                .unwrap();
        for table in ["directory_entries", "conversations"] {
            let count: i64 = conn
                .query_row(
                    &format!("SELECT count(*) FROM {table} WHERE thread_id='g:92'"),
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(
                count, 0,
                "create response alone must not fabricate local membership in {table}"
            );
        }
    }
}

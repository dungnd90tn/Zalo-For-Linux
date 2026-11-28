//! Group poll transport and privacy-scoped detail projection.
use super::messaging::{self as wire, Target, ThreadKind, WireError};
use crate::domain::poll::{
    notice_id, vote_selection_digest, PollDetails, PollDraft, PollOption, MAX_POLL_ID,
    MAX_POLL_NOTICE_BYTES, MAX_POLL_OPTIONS,
};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};

pub(crate) const SERVICE: &str = "group_poll";
pub(crate) const PATH: &str = "/api/poll/detail";
pub(crate) const VOTE_PATH: &str = "/api/poll/vote";
pub(crate) const CREATE_PATH: &str = "/api/poll/create";
pub(crate) const ADD_OPTION_PATH: &str = "/api/poll/option/add";

pub(crate) fn valid_new_option(text: &str) -> bool {
    !text.trim().is_empty()
        && text.trim().encode_utf16().count() <= crate::domain::poll::MAX_POLL_DRAFT_OPTION_UTF16
        && !text.chars().any(char::is_control)
}

pub(crate) fn add_option_parameters(
    poll_id: u64,
    text: &str,
    selected: &[u64],
) -> Result<Value, WireError> {
    if !(1..=MAX_POLL_ID).contains(&poll_id) || !valid_new_option(text) {
        return Err(WireError::Invalid);
    }
    let mut ids = HashSet::new();
    if selected.len() > MAX_POLL_OPTIONS
        || selected
            .iter()
            .any(|id| !(1..=MAX_POLL_ID).contains(id) || !ids.insert(id))
    {
        return Err(WireError::Invalid);
    }
    Ok(
        json!({"poll_id":poll_id,"new_options":json!([{"content":text.trim(),"voted":false}]).to_string(),"voted_option_ids":selected}),
    )
}

pub(crate) fn option_add_allowed(payload: &Value, target: &Target, poll_id: u64) -> bool {
    close_evidence(payload, target, poll_id).is_some()
        && payload["data"]["allow_add_new_option"] == true
        && payload["data"]["is_hide_vote_preview"] == false
        && payload["data"]["joined"].is_boolean()
        && payload["data"]["options"]
            .as_array()
            .is_some_and(|rows| rows.iter().all(|row| row["voted"].is_boolean()))
}

pub(crate) fn option_add_digest(detail: &PollDetails, text: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"zalo-native/poll-add-option/v1\0");
    for (id, label, voted) in detail
        .options
        .iter()
        .map(|row| (row.option_id, row.text.as_str(), row.voted))
        .chain(std::iter::once((0, text.trim(), false)))
    {
        hash.update(id.to_be_bytes());
        hash.update((label.len() as u64).to_be_bytes());
        hash.update(label.as_bytes());
        hash.update([u8::from(voted)]);
    }
    hash.finalize().into()
}

pub(crate) fn confirms_option_add(
    previous: &PollDetails,
    latest: &PollDetails,
    text: &str,
) -> bool {
    latest
        .options
        .iter()
        .filter(|row| row.text == text.trim() && !row.voted)
        .count()
        == 1
        && previous.joined == latest.joined
        && latest.options.len() > previous.options.len()
        && previous.options.iter().all(|old| {
            latest.options.iter().any(|row| {
                row.option_id == old.option_id && row.text == old.text && row.voted == old.voted
            })
        })
}
pub(crate) const CLOSE_PATH: &str = "/api/poll/end";

pub(crate) struct CloseEvidence {
    pub creator: Option<String>,
    pub closed: bool,
}

/// Mutating the poll requires a reply explicitly bound to the target group.
pub(crate) fn close_evidence(
    payload: &Value,
    target: &Target,
    poll_id: u64,
) -> Option<CloseEvidence> {
    wire::service_code(payload).ok()?;
    let data = payload.get("data")?;
    if target.kind != ThreadKind::Group
        || wire::id_string(data.get("group_id")?).ok()? != target.remote_id
        || exact_id(data.get("poll_id")?).ok()? != poll_id
    {
        return None;
    }
    Some(CloseEvidence {
        creator: data
            .get("creator")
            .and_then(|value| wire::id_string(value).ok()),
        closed: data.get("closed")?.as_bool()?,
    })
}

pub(crate) fn create_parameters(
    target: &Target,
    draft: &PollDraft,
    imei: &str,
) -> Result<Value, WireError> {
    if target.kind != ThreadKind::Group || imei.is_empty() || imei.len() > 256 {
        return Err(WireError::Invalid);
    }
    wire::numeric_id(&target.remote_id)?;
    let draft = draft.validated().map_err(|_| WireError::Invalid)?;
    Ok(json!({
        "group_id": target.remote_id,
        "question": draft.question,
        "options": draft.options,
        "expired_time": draft.closes_at_ms.unwrap_or(0),
        "allow_multi_choices": draft.allow_multi_choices,
        "allow_add_new_option": draft.allow_add_new_option,
        "is_anonymous": draft.anonymous,
        "is_hide_vote_preview": draft.hide_vote_preview,
        "pinAct": draft.pin_on_create,
        "poll_type": 0,
        "src": 1,
        "imei": imei,
    }))
}

pub(crate) fn created_id(payload: &Value, target: &Target) -> Result<u64, WireError> {
    if target.kind != ThreadKind::Group {
        return Err(WireError::Invalid);
    }
    wire::service_code(payload)?;
    let data = &payload["data"];
    if let Some(group) = data.get("group_id") {
        if wire::id_string(group)? != target.remote_id {
            return Err(WireError::Invalid);
        }
    }
    exact_id(&data["poll_id"])
}

/// Poll entries from PC push controls are refresh hints, independent of message storage.
pub(crate) fn control_hints(payload: &Value) -> BTreeSet<(String, u64)> {
    if wire::service_code(payload).is_err() {
        return BTreeSet::new();
    }
    let Some(controls) = payload
        .pointer("/data/controls")
        .and_then(Value::as_array)
        .filter(|entries| entries.len() <= wire::MAX_BATCH)
    else {
        return BTreeSet::new();
    };
    controls
        .iter()
        .filter_map(|entry| {
            let control = entry.get("content")?;
            if control.get("act_type")?.as_str()? != "poll" {
                return None;
            }
            let content = control.get("content")?;
            if !matches!(
                content.get("action")?.as_str()?,
                "create" | "share" | "vote" | "update" | "close"
            ) {
                return None;
            }
            let params = content.get("params")?.as_str()?;
            if params.len() > MAX_POLL_NOTICE_BYTES {
                return None;
            }
            let poll_id = notice_id(&serde_json::from_str::<Value>(params).ok()?)?;
            let destination = control.get("idTo")?;
            let target = match destination.as_str() {
                Some(id) => Target::new(ThreadKind::Group, id.strip_prefix('g').unwrap_or(id)),
                None => Target::new(ThreadKind::Group, &wire::id_string(destination).ok()?),
            }
            .ok()?;
            Some((target.thread_id(), poll_id))
        })
        .collect()
}

pub(crate) fn parameters(poll_id: u64, imei: &str) -> Result<Value, WireError> {
    if poll_id == 0 || poll_id > MAX_POLL_ID || imei.is_empty() || imei.len() > 256 {
        return Err(WireError::Invalid);
    }
    Ok(json!({"poll_id": poll_id, "imei": imei}))
}

pub(crate) fn vote_parameters(
    poll_id: u64,
    option_ids: &[u64],
    imei: &str,
) -> Result<Value, WireError> {
    let mut params = parameters(poll_id, imei)?;
    if option_ids.len() > MAX_POLL_OPTIONS {
        return Err(WireError::Invalid);
    }
    let mut unique = HashSet::with_capacity(option_ids.len());
    if !option_ids
        .iter()
        .all(|id| (1..=MAX_POLL_ID).contains(id) && unique.insert(id))
    {
        return Err(WireError::Invalid);
    }
    params["option_ids"] = json!(option_ids);
    Ok(params)
}

pub(crate) fn expiry(payload: &Value) -> Option<i64> {
    payload["data"]["expired_time"]
        .as_i64()
        .filter(|expiry| (0..=MAX_POLL_ID as i64).contains(expiry))
}

pub(crate) fn current(expiry: Option<i64>, now_ms: i64) -> bool {
    expiry.is_some_and(|expiry| expiry == 0 || expiry > now_ms)
}

fn exact_id(value: &Value) -> Result<u64, WireError> {
    wire::id_string(value)?
        .parse::<u64>()
        .ok()
        .filter(|id| *id <= MAX_POLL_ID)
        .ok_or(WireError::Invalid)
}

fn optional_flag(value: &Value, key: &str) -> Result<Option<bool>, WireError> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(flag)) => Ok(Some(*flag)),
        _ => Err(WireError::Invalid),
    }
}

/// Require an explicit account selection snapshot before releasing an edit guard.
/// A missing flag remains useful for display but cannot prove withdrawal or change.
pub(crate) fn confirmed_vote_selection(
    payload: &Value,
    detail: &PollDetails,
) -> Option<([u8; 32], bool)> {
    let data = &payload["data"];
    let multi = optional_flag(data, "allow_multi_choices").ok().flatten()?;
    if optional_flag(data, "is_hide_vote_preview") != Ok(Some(false))
        || !data["options"]
            .as_array()?
            .iter()
            .all(|row| row["voted"].is_boolean())
    {
        return None;
    }
    let choices: Vec<_> = detail
        .options
        .iter()
        .filter(|option| option.voted)
        .map(|option| (option.option_id, option.text.clone()))
        .collect();
    if !multi && choices.len() > 1 {
        return None;
    }
    detail
        .matches_vote_change(&choices)
        .then(|| (vote_selection_digest(&choices), choices.is_empty()))
}

pub(crate) fn detail(
    payload: &Value,
    target: &Target,
    poll_id: u64,
    now_ms: i64,
) -> Result<PollDetails, WireError> {
    if target.kind != ThreadKind::Group || poll_id == 0 || poll_id > MAX_POLL_ID {
        return Err(WireError::Invalid);
    }
    wire::service_code(payload)?;
    let data = payload.get("data").ok_or(WireError::Invalid)?;
    if exact_id(&data["poll_id"])? != poll_id {
        return Err(WireError::Invalid);
    }
    if let Some(group) = data.get("group_id").filter(|group| !group.is_null()) {
        if wire::id_string(group)? != target.remote_id {
            return Err(WireError::Invalid);
        }
    }

    let hidden = optional_flag(data, "is_hide_vote_preview")?;
    let joined = optional_flag(data, "joined")?;
    let show_votes = hidden == Some(false) || (hidden == Some(true) && joined == Some(true));
    let rows = data["options"].as_array().ok_or(WireError::Invalid)?;
    if !(2..=MAX_POLL_OPTIONS).contains(&rows.len()) {
        return Err(WireError::Invalid);
    }
    let mut ids = HashSet::with_capacity(rows.len());
    let mut options = Vec::with_capacity(rows.len());
    let mut valid_vote_flags = true;
    for row in rows {
        let option_id = exact_id(&row["option_id"])?;
        if !ids.insert(option_id) {
            return Err(WireError::Invalid);
        }
        let votes = match (show_votes, row.get("votes")) {
            (false, _) | (_, None | Some(Value::Null)) => None,
            (true, Some(count)) => Some(
                count
                    .as_u64()
                    .and_then(|count| u32::try_from(count).ok())
                    .ok_or(WireError::Invalid)?,
            ),
        };
        let voted = optional_flag(row, "voted");
        valid_vote_flags &= voted.is_ok();
        options.push(PollOption {
            option_id,
            text: row["content"].as_str().ok_or(WireError::Invalid)?.into(),
            votes,
            voted: voted == Ok(Some(true)),
        });
    }
    let expiry = expiry(payload);
    let closes_at_ms = expiry.filter(|&deadline| deadline > 0);
    let closed = optional_flag(data, "closed")?.ok_or(WireError::Invalid)?
        || closes_at_ms.is_some_and(|deadline| deadline <= now_ms);
    let is_open = !closed && current(expiry, now_ms);
    let multi_choice = optional_flag(data, "allow_multi_choices").ok().flatten();
    let can_vote = is_open
        && joined == Some(false)
        && multi_choice.is_some()
        && valid_vote_flags
        && !options.iter().any(|option| option.voted);
    let selected = options.iter().filter(|option| option.voted).count();
    let can_edit_vote = is_open
        && joined == Some(true)
        && hidden == Some(false)
        && (multi_choice == Some(true) && selected > 0
            || multi_choice == Some(false) && selected == 1)
        && rows.iter().all(|row| row["voted"].is_boolean());
    let detail = PollDetails {
        question: data["question"].as_str().ok_or(WireError::Invalid)?.into(),
        closed,
        closes_at_ms,
        anonymous: optional_flag(data, "is_anonymous")?.ok_or(WireError::Invalid)?,
        results_withheld: hidden == Some(true) && joined != Some(true),
        allow_multi_choices: multi_choice == Some(true),
        can_edit_vote,
        can_add_option: false,
        option_add_pending: false,
        can_close: false,
        close_pending: false,
        joined,
        can_vote,
        vote_pending: false,
        options,
    };
    detail.validate().map_err(|_| WireError::Invalid)?;
    Ok(detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn added_option_preserves_votes_and_uses_original_object_shape() {
        assert_eq!(
            add_option_parameters(71, " Thứ hai ", &[1]).unwrap(),
            json!({"poll_id":71,"new_options":"[{\"content\":\"Thứ hai\",\"voted\":false}]","voted_option_ids":[1]})
        );
        assert!(add_option_parameters(71, "", &[]).is_err());
        assert!(add_option_parameters(71, &"😀".repeat(61), &[]).is_err());
        assert!(add_option_parameters(71, "Thứ hai", &[1, 1]).is_err());
        let group = Target::from_thread("g:22").unwrap();
        let mut response = payload();
        response["data"]["group_id"] = json!("22");
        response["data"]["is_hide_vote_preview"] = json!(false);
        response["data"]["allow_add_new_option"] = json!(true);
        response["data"]["joined"] = json!(false);
        response["data"]["options"][0]["voted"] = json!(false);
        response["data"]["options"][1]["voted"] = json!(false);
        assert!(option_add_allowed(&response, &group, 91));
        let previous = detail(&response, &group, 91, 100).unwrap();
        let mut latest = previous.clone();
        latest.options.push(PollOption {
            option_id: 99,
            text: "Thứ Bảy".into(),
            votes: Some(0),
            voted: false,
        });
        assert!(confirms_option_add(&previous, &latest, " Thứ Bảy "));
        let mut duplicate = latest.clone();
        duplicate.options.push(PollOption {
            option_id: 100,
            text: "Thứ Bảy".into(),
            votes: Some(0),
            voted: false,
        });
        assert!(!confirms_option_add(&previous, &duplicate, "Thứ Bảy"));
        latest.options[0].voted = true;
        assert!(!confirms_option_add(&previous, &latest, "Thứ Bảy"));
        response["data"]["is_hide_vote_preview"] = json!(true);
        assert!(!option_add_allowed(&response, &group, 91));
    }

    #[test]
    fn poll_creation_draft_uses_source_input_limits_and_exact_reply_scope() {
        let mut draft = PollDraft {
            question: format!(" {} ", "😀".repeat(100)),
            options: vec![" Một ".into(), "Hai".into()],
            allow_multi_choices: true,
            anonymous: false,
            hide_vote_preview: false,
            allow_add_new_option: false,
            pin_on_create: false,
            closes_at_ms: None,
        };
        let target = Target::from_thread("g:22").unwrap();
        let canonical = draft.validated().unwrap();
        assert_eq!(canonical.options, ["Một", "Hai"]);
        let request = create_parameters(&target, &draft, "device").unwrap();
        assert_eq!(request["question"], canonical.question);
        assert_eq!(request["options"], json!(["Một", "Hai"]));
        assert_eq!(request["expired_time"], 0);
        assert_eq!(request["is_hide_vote_preview"], false);
        assert_eq!(request["pinAct"], false);
        let original_digest = draft.digest();
        draft.pin_on_create = true;
        assert!(draft.validated().unwrap().pin_on_create);
        assert_ne!(draft.digest(), original_digest);
        assert_eq!(
            create_parameters(&target, &draft, "device").unwrap()["pinAct"],
            true
        );
        draft.pin_on_create = false;
        assert_eq!(draft.digest(), original_digest);
        draft.hide_vote_preview = true;
        let hidden = create_parameters(&target, &draft, "device").unwrap();
        assert_eq!(hidden["is_hide_vote_preview"], true);
        assert_eq!(hidden["allow_add_new_option"], false);
        draft.question.push('a');
        assert!(draft.validated().is_err());
        draft.question = "Chọn".into();
        draft.options[1] = "Một".into();
        assert!(draft.validated().is_err());
        draft.options[1] = "😀".repeat(60);
        assert!(draft.validated().is_ok());
        draft.options[1].push('a');
        assert!(draft.validated().is_err());
        assert!(!format!("{canonical:?}").contains("Một"));

        let mut reply = json!({"error_code":0,"data":{"poll_id":"71"}});
        assert_eq!(created_id(&reply, &target), Ok(71));
        reply["data"]["group_id"] = json!(22);
        assert_eq!(created_id(&reply, &target), Ok(71));
        for invalid in [json!(23), json!(null), json!("g:22")] {
            reply["data"]["group_id"] = invalid;
            assert_eq!(created_id(&reply, &target), Err(WireError::Invalid));
        }
        reply["data"]["group_id"] = json!("22");
        for invalid in [json!(0), json!(71.5), json!(MAX_POLL_ID + 1), json!(null)] {
            reply["data"]["poll_id"] = invalid;
            assert_eq!(created_id(&reply, &target), Err(WireError::Invalid));
        }
    }

    #[test]
    fn adding_options_has_its_own_guard_and_is_disabled_for_hidden_results() {
        let target = Target::from_thread("g:22").unwrap();
        let mut draft = PollDraft {
            question: "Chọn ngày".into(),
            options: vec!["Thứ hai".into(), "Thứ ba".into()],
            allow_multi_choices: false,
            anonymous: false,
            hide_vote_preview: false,
            allow_add_new_option: false,
            pin_on_create: false,
            closes_at_ms: None,
        };
        for deadline in [None, Some(1_900_000_000_000)] {
            draft.closes_at_ms = deadline;
            draft.allow_add_new_option = false;
            let original = draft.digest();
            draft.allow_add_new_option = true;
            assert_ne!(draft.digest(), original);
            assert_eq!(
                create_parameters(&target, &draft, "device").unwrap()["allow_add_new_option"],
                true
            );
            draft.hide_vote_preview = true;
            let normalized = draft.validated().unwrap();
            assert!(!normalized.allow_add_new_option);
            assert_eq!(draft.digest(), normalized.digest());
            assert_eq!(
                create_parameters(&target, &draft, "device").unwrap()["allow_add_new_option"],
                false
            );
            draft.hide_vote_preview = false;
        }
    }

    #[test]
    fn poll_creation_deadline_preserves_legacy_guard_and_sends_exact_milliseconds() {
        let mut draft = PollDraft {
            question: "Chọn".into(),
            options: vec!["Một".into(), "Hai".into()],
            allow_multi_choices: true,
            anonymous: false,
            hide_vote_preview: false,
            allow_add_new_option: false,
            pin_on_create: false,
            closes_at_ms: None,
        };
        let target = Target::from_thread("g:22").unwrap();
        let now_ms = 1_799_991_234_567;
        assert!(draft.deadline_is_future(now_ms));
        let legacy_digest = draft.digest();
        assert_eq!(
            legacy_digest,
            [
                0xd9, 0xce, 0xc4, 0xe2, 0x08, 0x84, 0xb7, 0x43, 0x13, 0x1b, 0x1d, 0xfb, 0xba, 0x03,
                0xc9, 0x5c, 0x98, 0xd7, 0xed, 0x90, 0xbd, 0x51, 0x68, 0x50, 0x58, 0x27, 0xcf, 0x8a,
                0x4f, 0xe7, 0xa0, 0xc3,
            ]
        );

        let closes_at_ms = now_ms + 15 * 60_000;
        draft.closes_at_ms = Some(closes_at_ms);
        let request = create_parameters(&target, &draft, "device").unwrap();
        assert_eq!(request["expired_time"], closes_at_ms);
        assert!(draft.deadline_is_future(closes_at_ms - 1));
        assert!(!draft.deadline_is_future(closes_at_ms));
        assert!(!draft.deadline_is_future(closes_at_ms + 1));
        let scheduled_digest = draft.digest();
        assert_eq!(
            scheduled_digest,
            [
                0x45, 0x19, 0xc0, 0xe7, 0x8d, 0x63, 0xdd, 0x4e, 0xae, 0x72, 0x03, 0x20, 0xe2, 0x0c,
                0x15, 0x47, 0x99, 0x01, 0x18, 0x9a, 0x1c, 0xc5, 0xdd, 0xed, 0xd7, 0xe1, 0x69, 0xb1,
                0xbc, 0x9e, 0x8b, 0x5c,
            ]
        );
        draft.closes_at_ms = Some(closes_at_ms + 1);
        assert_ne!(scheduled_digest, draft.digest());

        draft.hide_vote_preview = true;
        draft.closes_at_ms = Some(closes_at_ms);
        let scheduled_hidden_digest = draft.digest();
        assert_eq!(
            scheduled_hidden_digest,
            [
                0x83, 0x6f, 0x6b, 0x75, 0x7b, 0x2d, 0xdd, 0x0c, 0xbd, 0x09, 0xf4, 0x35, 0xba, 0x05,
                0x2d, 0xfb, 0x0b, 0x79, 0x45, 0xce, 0xdd, 0x07, 0x2a, 0x84, 0x75, 0xd3, 0x2f, 0xa1,
                0xb0, 0x44, 0xed, 0xc0,
            ]
        );
        draft.closes_at_ms = Some(closes_at_ms + 1);
        assert_ne!(scheduled_hidden_digest, draft.digest());
        draft.closes_at_ms = None;
        assert_ne!(legacy_digest, draft.digest());
        assert_ne!(scheduled_hidden_digest, draft.digest());

        for invalid in [-1, 0, MAX_POLL_ID as i64 + 1] {
            draft.closes_at_ms = Some(invalid);
            assert!(!draft.deadline_is_future(-2));
            assert_eq!(
                create_parameters(&target, &draft, "device"),
                Err(WireError::Invalid)
            );
        }
    }

    fn poll_control(group_id: Value, action: &str, params: Value) -> Value {
        json!({"content":{"act_type":"poll","idTo":group_id,"content":{
            "action":action,"params":params
        }}})
    }

    #[test]
    fn push_poll_hints_validate_and_deduplicate_scope() {
        let poll_id = json!("{\"pollId\":71,\"title\":\"ignored\"}");
        let mut reaction = poll_control(json!("22"), "vote", poll_id.clone());
        reaction["content"]["act_type"] = json!("reaction");
        let mut frame = json!({"error_code":0,"data":{"controls":[
            poll_control(json!("22"), "vote", poll_id.clone()),
            poll_control(json!(22), "update", poll_id.clone()),
            poll_control(json!("g23"), "close", poll_id.clone()),
            poll_control(json!(22), "share", json!("{\"pollId\":\"72\"}")),
            poll_control(json!(22), "create", json!("{\"pollId\":73}")),
            poll_control(json!(22), "unknown", json!("{\"pollId\":74}")),
            poll_control(json!("g:24"), "vote", poll_id),
            poll_control(json!(22), "vote", json!({"pollId":75})),
            poll_control(json!(22), "vote", json!("{\"pollId\":0}")),
            poll_control(json!(22), "vote", json!("{\"pollId\":")),
            poll_control(json!(22), "vote",
                json!(format!("{{\"pollId\":76}}{}", " ".repeat(MAX_POLL_NOTICE_BYTES)))),
            reaction,
            null
        ]}});
        assert_eq!(
            control_hints(&frame),
            [("g:22", 71), ("g:22", 72), ("g:22", 73), ("g:23", 71)]
                .map(|(thread, poll_id)| (thread.into(), poll_id))
                .into()
        );
        frame["error_code"] = json!(1);
        assert!(control_hints(&frame).is_empty());
        frame["error_code"] = json!(0);
        frame["data"]["controls"] = Value::Array(vec![
            poll_control(
                json!(22),
                "vote",
                json!("{\"pollId\":71}")
            );
            wire::MAX_BATCH + 1
        ]);
        assert!(control_hints(&frame).is_empty());
    }

    fn payload() -> Value {
        json!({"error_code":0,"data":{"poll_id":91,"group_id":"22","question":"Đi ngày nào?",
            "closed":false,"is_anonymous":true,"is_hide_vote_preview":false,"joined":false,
            "options":[{"option_id":1,"content":"Thứ hai","votes":0,"voters":["private"]},
                {"option_id":"2","content":"Thứ sáu","votes":8}]}})
    }

    #[test]
    fn closure_requires_bound_group_poll_and_explicit_server_state() {
        let group = Target::from_thread("g:22").unwrap();
        let direct = Target::from_thread("d:22").unwrap();
        let mut reply = payload();
        reply["data"]["creator"] = json!(11);
        reply["data"]["expired_time"] = json!(99);
        assert!(detail(&reply, &group, 91, 100).unwrap().closed);
        let expired = close_evidence(&reply, &group, 91).unwrap();
        assert_eq!(expired.creator.as_deref(), Some("11"));
        assert!(!expired.closed);

        reply["data"]["closed"] = json!(true);
        assert!(close_evidence(&reply, &group, 91).unwrap().closed);
        assert!(close_evidence(&reply, &group, 92).is_none());
        assert!(close_evidence(&reply, &direct, 91).is_none());
        for id in [json!("23"), Value::Null] {
            reply["data"]["group_id"] = id;
            assert!(close_evidence(&reply, &group, 91).is_none());
        }
        reply["data"]["group_id"] = json!("22");
        reply["data"]["creator"] = json!("11 ");
        assert!(close_evidence(&reply, &group, 91)
            .unwrap()
            .creator
            .is_none());
        reply["data"]["closed"] = json!(1);
        assert!(close_evidence(&reply, &group, 91).is_none());
    }

    #[test]
    fn exact_scope_and_no_inferred_results_for_hidden_poll() {
        let group = Target::from_thread("g:22").unwrap();
        let mut response = payload();
        let shown = detail(&response, &group, 91, 100).unwrap();
        assert!(shown.anonymous);
        assert_eq!(shown.options[0].votes, Some(0));
        assert_eq!(shown.options[1].votes, Some(8));
        assert_eq!(detail(&response, &group, 92, 100), Err(WireError::Invalid));
        response["data"]["group_id"] = json!(23);
        assert_eq!(detail(&response, &group, 91, 100), Err(WireError::Invalid));
        response["data"]["group_id"] = Value::Null;
        for hide in [json!(true), Value::Null] {
            response["data"]["is_hide_vote_preview"] = hide;
            let hidden = detail(&response, &group, 91, 100).unwrap();
            assert_eq!(
                hidden.results_withheld,
                response["data"]["is_hide_vote_preview"] == json!(true)
            );
            assert!(hidden.options.iter().all(|option| option.votes.is_none()));
        }
        response["data"]["is_hide_vote_preview"] = json!(true);
        response["data"]["joined"] = Value::Null;
        response["data"]["expired_time"] = json!(0);
        response["data"]["allow_multi_choices"] = json!(false);
        let unknown = detail(&response, &group, 91, 100).unwrap();
        assert!(unknown.results_withheld);
        assert!(!unknown.can_vote);
        assert!(unknown.options.iter().all(|option| option.votes.is_none()));
        response["data"]["joined"] = json!(false);
        let unjoined = detail(&response, &group, 91, 100).unwrap();
        assert!(unjoined.results_withheld);
        assert!(unjoined.can_vote);
        assert!(unjoined.options.iter().all(|option| option.votes.is_none()));

        response["data"]["joined"] = json!(true);
        response["data"]["options"][0]["voted"] = json!(true);
        response["data"]["options"][1]["voted"] = json!(false);
        let joined = detail(&response, &group, 91, 100).unwrap();
        assert!(!joined.results_withheld);
        assert_eq!(joined.joined, Some(true));
        assert_eq!(joined.options[0].votes, Some(0));
        assert_eq!(joined.options[1].votes, Some(8));
        assert!(joined.matches_votes(&[(1, "Thứ hai".into())]));
        assert!(!joined.can_edit_vote);
    }

    #[test]
    fn detail_rejects_duplicate_options_and_non_exact_fields() {
        let group = Target::from_thread("g:22").unwrap();
        let mut response = payload();
        response["data"]["options"][1]["option_id"] = json!("1");
        assert_eq!(detail(&response, &group, 91, 100), Err(WireError::Invalid));
        response["data"]["options"][1]["option_id"] = json!(2);
        response["data"]["options"][1]["votes"] = json!(-1);
        assert_eq!(detail(&response, &group, 91, 100), Err(WireError::Invalid));
        response["data"]["options"][1]["votes"] = Value::Null;
        assert!(detail(&response, &group, 91, 100).unwrap().options[1]
            .votes
            .is_none());
        response["data"]["closed"] = json!("false");
        assert_eq!(detail(&response, &group, 91, 100), Err(WireError::Invalid));
        assert_eq!(parameters(0, "imei"), Err(WireError::Invalid));
        assert_eq!(parameters(MAX_POLL_ID + 1, "imei"), Err(WireError::Invalid));
    }

    #[test]
    fn first_vote_requires_explicit_open_choice_mode_and_unjoined_fields() {
        let group = Target::from_thread("g:22").unwrap();
        let mut response = payload();
        let unspecified = detail(&response, &group, 91, 100).unwrap();
        assert!(!unspecified.can_vote);
        assert!(!unspecified.closed);
        assert_eq!(unspecified.closes_at_ms, None);
        response["data"]["expired_time"] = json!(0);
        assert!(!detail(&response, &group, 91, 100).unwrap().can_vote);
        for multi in [false, true] {
            response["data"]["allow_multi_choices"] = json!(multi);
            for expiry in [0, 101] {
                response["data"]["expired_time"] = json!(expiry);
                let available = detail(&response, &group, 91, 100).unwrap();
                assert!(available.can_vote);
                assert_eq!(available.allow_multi_choices, multi);
                assert_eq!(available.closes_at_ms, (expiry > 0).then_some(expiry));
                assert!(!available.closed);
            }
        }
        response["data"]["allow_multi_choices"] = json!("true");
        assert!(!detail(&response, &group, 91, 100).unwrap().can_vote);
        response["data"]["allow_multi_choices"] = json!(true);
        response["data"]["expired_time"] = json!(100);
        let expired = detail(&response, &group, 91, 100).unwrap();
        assert!(!expired.can_vote);
        assert!(expired.closed);
        assert_eq!(expired.closes_at_ms, Some(100));
        response["data"]["expired_time"] = json!(101);
        response["data"]["closed"] = json!(true);
        let closed_early = detail(&response, &group, 91, 100).unwrap();
        assert!(!closed_early.can_vote);
        assert!(closed_early.closed);
        assert_eq!(closed_early.closes_at_ms, Some(101));
        response["data"]["expired_time"] = json!(0);
        response["data"]["closed"] = json!(false);
        response["data"]["options"][0]["voted"] = json!(true);
        let detail = detail(&response, &group, 91, 100).unwrap();
        assert!(!detail.can_vote);
        assert!(detail.options[0].voted);
    }

    #[test]
    fn vote_parameters_preserve_source_choice_array_and_reject_invalid_ids() {
        for choices in [&[][..], &[2][..], &[2, 1][..]] {
            assert_eq!(
                vote_parameters(91, choices, "imei"),
                Ok(json!({"poll_id":91,"option_ids":choices,"imei":"imei"}))
            );
        }
        for invalid in [&[0][..], &[2, 2], &[MAX_POLL_ID + 1]] {
            assert_eq!(
                vote_parameters(91, invalid, "imei"),
                Err(WireError::Invalid)
            );
        }
    }

    #[test]
    fn editing_and_confirmation_require_public_exact_vote_flags() {
        let target = Target::from_thread("g:22").unwrap();
        let mut payload = payload();
        payload["data"]["joined"] = json!(true);
        payload["data"]["expired_time"] = json!(0);
        payload["data"]["allow_multi_choices"] = json!(false);
        payload["data"]["options"][0]["voted"] = json!(true);
        let check = |value: &Value| {
            let details = detail(value, &target, 91, 100).unwrap();
            (
                details.can_edit_vote,
                confirmed_vote_selection(value, &details),
            )
        };
        assert_eq!(check(&payload), (false, None));
        payload["data"]["options"][1]["voted"] = json!(false);
        assert_eq!(
            check(&payload),
            (
                true,
                Some((vote_selection_digest(&[(1, "Thứ hai".into())]), false))
            )
        );
        payload["data"]["options"][1]["voted"] = json!(true);
        assert_eq!(check(&payload), (false, None));
        payload["data"]["allow_multi_choices"] = json!(true);
        let both = vote_selection_digest(&[(2, "Thứ sáu".into()), (1, "Thứ hai".into())]);
        assert_eq!(check(&payload), (true, Some((both, false))));
        payload["data"]["is_hide_vote_preview"] = json!(true);
        assert_eq!(check(&payload), (false, None));
        payload["data"]["is_hide_vote_preview"] = json!(false);
        payload["data"]["joined"] = json!(false);
        assert_eq!(check(&payload), (false, None));
        payload["data"]["options"][0]["voted"] = json!(false);
        payload["data"]["options"][1]["voted"] = json!(false);
        assert_eq!(
            check(&payload),
            (false, Some((vote_selection_digest(&[]), true)))
        );
    }
}

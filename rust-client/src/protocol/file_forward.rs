//! Ordinary direct-source FILE reupload followed by the distinct single forward.
use super::{
    client::ClientType,
    forward::ForwardReference,
    messaging::{self, numeric_id, SendAck, Target, ThreadKind, WireError},
    upload,
};
use crate::domain::{MediaKind, MediaMessageContent, MAX_DIRECT_FILE_BYTES};
use serde_json::{json, Value};
use url::Url;

const MAX_CLIENT_ID: u64 = 9_007_199_254_740_991;
pub(crate) const PATH: &str = "/api/message/forward";
pub(crate) const GROUP_PATH: &str = "/api/group/forward";

/// A checked projection of immutable stored source metadata. The source proof
/// separately binds the complete raw content, account and authenticated IDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileSource {
    pub file_name: String,
    pub extension: String,
    pub size: u64,
    pub checksum: String,
    pub url: String,
    params: Value,
}

impl FileSource {
    pub(crate) fn from_media(raw: &MediaMessageContent) -> Result<Self, WireError> {
        if raw.kind() != MediaKind::File {
            return Err(WireError::Unsupported);
        }
        let value: Value = serde_json::from_str(raw.as_json()).map_err(|_| WireError::Invalid)?;
        let object = value.as_object().ok_or(WireError::Invalid)?;
        if object.keys().any(|key| {
            !matches!(
                key.as_str(),
                "title" | "description" | "href" | "params" | "thumb" | "fileId"
            )
        }) || ["description", "thumb"].iter().any(|name| {
            object
                .get(*name)
                .is_some_and(|v| !v.is_null() && v.as_str() != Some(""))
        }) {
            return Err(WireError::Unsupported);
        }
        // The original FILE reupload builder never reads the top-level ID.
        // Validate known metadata without copying that source-resource identity
        // into the new resource. The source proof binds the complete raw object.
        if let Some(id) = object.get("fileId") {
            upload::file_id(id)?;
        }
        let name = object
            .get("title")
            .and_then(Value::as_str)
            .filter(|name| valid_name(name))
            .ok_or(WireError::Unsupported)?;
        let file_name = upload::normalized_file_name(name);
        if !valid_name(&file_name) {
            return Err(WireError::Unsupported);
        }
        let url = object
            .get("href")
            .and_then(Value::as_str)
            .ok_or(WireError::Unsupported)?;
        upload::resource_url(url)?;
        let raw_params = object.get("params").ok_or(WireError::Unsupported)?;
        let params = if let Some(text) = raw_params.as_str() {
            if text.len() > 16384 {
                return Err(WireError::Oversize);
            }
            serde_json::from_str(text).map_err(|_| WireError::Invalid)?
        } else {
            raw_params.clone()
        };
        let fields = params.as_object().ok_or(WireError::Unsupported)?;
        if fields.keys().any(|key| {
            !matches!(
                key.as_str(),
                "fileSize" | "checksum" | "checksumSha" | "fileExt" | "fType" | "fdata" | "fileId"
            )
        }) || fields.get("fType").is_some_and(|v| v.as_u64() != Some(1))
            || fields
                .get("checksumSha")
                .is_some_and(|v| v.as_str() != Some(""))
            || fields
                .get("fdata")
                .is_some_and(|v| v.as_str() != Some("{}"))
        {
            return Err(WireError::Unsupported);
        }
        if let Some(id) = fields.get("fileId") {
            upload::file_id(id)?;
        }
        let size = bounded_size(fields.get("fileSize").ok_or(WireError::Unsupported)?)?;
        let checksum = fields
            .get("checksum")
            .and_then(Value::as_str)
            .filter(|hash| {
                hash.len() == 32
                    && hash
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            })
            .ok_or(WireError::Unsupported)?
            .to_owned();
        let extension = match fields.get("fileExt") {
            Some(Value::String(extension)) if !extension.is_empty() => extension.clone(),
            None | Some(Value::String(_)) => upload::source_extension(name),
            _ => return Err(WireError::Unsupported),
        };
        if extension.len() > 128
            || extension.contains(['/', '\\'])
            || extension.chars().any(char::is_control)
        {
            return Err(WireError::Unsupported);
        }
        Ok(FileSource {
            file_name,
            extension,
            size,
            checksum,
            url: url.into(),
            params,
        })
    }

    /// Original params identity is preserved by FILE forwarding; it is not the
    /// fresh upload identity returned by the resource-only request.
    pub(crate) fn params_file_id(&self) -> Option<&Value> {
        self.params.get("fileId")
    }
}

fn bounded_size(value: &Value) -> Result<u64, WireError> {
    let size = value.as_u64().or_else(|| {
        let text = value.as_str()?;
        let parsed = text.parse::<u64>().ok()?;
        (parsed.to_string() == text).then_some(parsed)
    });
    size.filter(|size| (1..=MAX_DIRECT_FILE_BYTES).contains(size))
        .ok_or(WireError::Unsupported)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}

pub(crate) fn source(raw: &MediaMessageContent) -> Result<FileSource, WireError> {
    FileSource::from_media(raw)
}

pub(crate) fn endpoint(root: &str, client: ClientType, kind: ThreadKind) -> Result<Url, WireError> {
    let mut url = Url::parse(root).map_err(|_| WireError::Invalid)?;
    messaging::validate_origin(&url, "https")?;
    if !client.supports_native_session() {
        return Err(WireError::Unsupported);
    }
    url.set_path(match kind {
        ThreadKind::Direct => PATH,
        ThreadKind::Group => GROUP_PATH,
    });
    url.query_pairs_mut()
        .append_pair("zpw_ver", messaging::API_VERSION)
        .append_pair("zpw_type", client.api_type());
    Ok(url)
}

pub(crate) fn parameters(
    target: &Target,
    client_id: u64,
    imei: &str,
    source: &FileSource,
    fresh_url: &str,
    reference: &ForwardReference,
    visibility: Option<u64>,
) -> Result<Value, WireError> {
    // Group callers must supply freshly verified ordinary visibility.
    if !matches!(
        (target.kind, visibility),
        (ThreadKind::Direct, None) | (ThreadKind::Group, Some(0))
    ) {
        return Err(WireError::Unsupported);
    }
    numeric_id(&target.remote_id)?;
    if !(1..=MAX_CLIENT_ID).contains(&client_id)
        || (target.kind == ThreadKind::Direct && imei.is_empty())
        || imei.len() > 256
    {
        return Err(WireError::Invalid);
    }
    content(source, fresh_url)?;
    let raw_ref = serde_json::to_value(reference).map_err(|_| WireError::Invalid)?;
    let wire_ref =
        json!({"type":3,"data":serde_json::to_string(reference).map_err(|_|WireError::Invalid)?});
    if ForwardReference::from_wire(&wire_ref)?.as_ref() != Some(reference)
        || raw_ref["fwLvl"] != 1
        || raw_ref["rootMsgRef"]
            != json!({"id":raw_ref["id"],"ts":raw_ref["ts"],"logSrcType":raw_ref["logSrcType"]})
    {
        return Err(WireError::Unsupported);
    }
    let log = json!({"st":raw_ref["logSrcType"],"ts":raw_ref["ts"],"id":raw_ref["id"]});
    let mut info = json!({"url":fresh_url,"fileName":source.file_name,"extension":source.extension,
        "checksum":source.checksum,"size":source.params["fileSize"],
        "fType":source.params.get("fType").unwrap_or(&json!(1)),
        "params":source.params.to_string(),"reference":wire_ref.to_string()});
    if let Some(fdata) = source.params.get("fdata") {
        info["fdata"] = fdata.clone();
    }
    let mut params = match target.kind {
        ThreadKind::Direct => json!({"toId":target.remote_id,"imei":imei}),
        ThreadKind::Group => json!({"grid":target.remote_id,"visibility":visibility}),
    };
    params.as_object_mut().ok_or(WireError::Invalid)?.extend(
        json!({"ttl":0,"msgType":1,
        "clientId":client_id.to_string(),"msgInfo":info.to_string(),
        "decorLog":json!({"fw":{"pmsg":log,"rmsg":log,"fwLvl":1}}).to_string()})
        .as_object()
        .ok_or(WireError::Invalid)?
        .clone(),
    );
    Ok(params)
}

pub(crate) fn content(
    source: &FileSource,
    fresh_url: &str,
) -> Result<MediaMessageContent, WireError> {
    upload::resource_url(fresh_url)?;
    let raw = MediaMessageContent::new(
        MediaKind::File,
        &json!({
            "title":source.file_name,"description":"","href":fresh_url,"params":source.params,
        }),
    )
    .map_err(|_| WireError::Invalid)?;
    let mut expected = source.clone();
    expected.url = fresh_url.into();
    if self::source(&raw)? != expected {
        return Err(WireError::Invalid);
    }
    Ok(raw)
}

pub(crate) fn validate_stored(
    stored: &Value,
    target: &Target,
    client_id: u64,
    reference: &ForwardReference,
    media: &MediaMessageContent,
) -> Result<(), WireError> {
    let source = self::source(media)?;
    let (imei, visibility) = match target.kind {
        ThreadKind::Direct => (
            stored
                .get("imei")
                .and_then(Value::as_str)
                .ok_or(WireError::Invalid)?,
            None,
        ),
        ThreadKind::Group => (
            "",
            Some(
                stored
                    .get("visibility")
                    .and_then(Value::as_u64)
                    .filter(|value| *value == 0)
                    .ok_or(WireError::Unsupported)?,
            ),
        ),
    };
    if *stored
        != parameters(
            target,
            client_id,
            imei,
            &source,
            &source.url,
            reference,
            visibility,
        )?
        || media.as_json() != content(&source, &source.url)?.as_json()
    {
        return Err(WireError::Invalid);
    }
    Ok(())
}

pub(crate) fn ack(payload: &Value, target: &Target, client_id: u64) -> Result<SendAck, WireError> {
    super::forward::single_media_ack(payload, target, client_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Message;

    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../tests/fixtures/messaging/file_forward.json"
        ))
        .unwrap()
    }

    fn raw(case: &Value) -> MediaMessageContent {
        MediaMessageContent::new(MediaKind::File, &case["original"]["message"]).unwrap()
    }

    fn original(case: &Value) -> Message {
        let raw = raw(case);
        Message {
            account_id: "11".into(),
            thread_id: "d:22".into(),
            id: "9001".into(),
            sender: "22".into(),
            text: "Tệp thử tổng hợp".into(),
            source_client_id: Some("8001".into()),
            mentions: Vec::new(),
            reply_blocked: true,
            recalled: false,
            quote: None,
            sticker: None,
            media: Some(raw.descriptor().clone()),
            sent_at_ms: 1700000000123,
            expires_at_ms: None,
        }
    }

    fn expand(value: Value) -> Value {
        match value {
            Value::Array(values) => Value::Array(values.into_iter().map(expand).collect()),
            Value::Object(fields) => Value::Object(
                fields
                    .into_iter()
                    .map(|(key, mut value)| {
                        if matches!(
                            key.as_str(),
                            "msgInfo" | "params" | "decorLog" | "reference" | "data"
                        ) {
                            if let Some(text) = value.as_str().filter(|text| text.starts_with('{'))
                            {
                                value = serde_json::from_str(text).unwrap();
                            }
                        }
                        (key, expand(value))
                    })
                    .collect(),
            ),
            other => other,
        }
    }

    #[test]
    fn ordinary_file_reupload_matches_original_source_without_inventing_params() {
        let fixture = fixture();
        let target = Target::new(ThreadKind::Direct, "33").unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let raw = raw(case);
            let source = FileSource::from_media(&raw).unwrap();
            let message = original(case);
            let reference = ForwardReference::from_file_source(&message).unwrap();
            let fresh = case["upload"]["urlRes"]["fileAsync"]["fileUrl"]
                .as_str()
                .unwrap();
            let params = parameters(
                &target,
                7001,
                "synthetic-device",
                &source,
                fresh,
                &reference,
                None,
            )
            .unwrap();
            assert_eq!(
                expand(params.clone()),
                expand(case["wire"]["payload"].clone()),
                "{}",
                case["name"]
            );
            let media = content(&source, fresh).unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(media.as_json()).unwrap(),
                case["canonical"]
            );
            let original_params = &case["original"]["message"]["params"];
            let original_params: Value = original_params
                .as_str()
                .map(|text| serde_json::from_str(text).unwrap())
                .unwrap_or_else(|| original_params.clone());
            assert_eq!(source.params_file_id(), original_params.get("fileId"));
            assert_eq!(
                self::source(&media).unwrap().params_file_id(),
                source.params_file_id()
            );
            assert!(serde_json::from_str::<Value>(media.as_json())
                .unwrap()
                .get("fileId")
                .is_none());
            validate_stored(&params, &target, 7001, &reference, &media).unwrap();
            assert!(
                ForwardReference::from_source(&message).is_err(),
                "FILE IDs must never enable text forwarding/replies"
            );
            assert!(ForwardReference::from_photo_source(&message).is_err());
        }
        assert_eq!(
            endpoint(
                "https://wpa.zaloapp.com",
                ClientType::PcLinux24,
                ThreadKind::Direct
            )
            .unwrap()
            .as_str(),
            "https://wpa.zaloapp.com/api/message/forward?zpw_ver=681&zpw_type=24"
        );
    }

    #[test]
    fn group_file_builder_matches_source_and_requires_explicit_ordinary_visibility() {
        let target = Target::new(ThreadKind::Group, "44").unwrap();
        for case in fixture()["cases"].as_array().unwrap() {
            let source = source(&raw(case)).unwrap();
            let reference = ForwardReference::from_file_source(&original(case)).unwrap();
            let fresh = case["upload"]["urlRes"]["fileAsync"]["fileUrl"]
                .as_str()
                .unwrap();
            let build =
                |visibility| parameters(&target, 7001, "", &source, fresh, &reference, visibility);
            let params = build(Some(0)).unwrap();
            assert_eq!(
                expand(params.clone()),
                expand(case["groupWire"]["payload"].clone()),
                "{}",
                case["name"]
            );
            assert_eq!(case["groupWire"]["endpoint"]["path"], GROUP_PATH);
            assert_eq!(case["groupWire"]["endpoint"]["domainType"], "file");
            assert!(params.get("imei").is_none());
            assert!(params.get("toId").is_none());
            let media = content(&source, fresh).unwrap();
            validate_stored(&params, &target, 7001, &reference, &media).unwrap();
            for visibility in [None, Some(1), Some(2), Some(u64::MAX)] {
                assert!(build(visibility).is_err());
            }
            for (key, value) in [
                ("grid", json!("55")),
                ("grid", json!(44)),
                ("visibility", Value::Null),
                ("visibility", json!(1)),
                ("visibility", json!("0")),
                ("imei", json!("device")),
                ("toId", json!("44")),
                ("clientId", json!("7002")),
                ("msgType", json!(2)),
                ("ttl", json!(1)),
            ] {
                let mut bad = params.clone();
                bad[key] = value;
                assert!(
                    validate_stored(&bad, &target, 7001, &reference, &media).is_err(),
                    "{key}"
                );
            }
            let mut bad = params.clone();
            bad.as_object_mut().unwrap().remove("visibility");
            assert!(validate_stored(&bad, &target, 7001, &reference, &media).is_err());
            assert!(validate_stored(
                &params,
                &Target::new(ThreadKind::Direct, "44").unwrap(),
                7001,
                &reference,
                &media
            )
            .is_err());
            assert!(parameters(
                &Target::new(ThreadKind::Direct, "33").unwrap(),
                7001,
                "device",
                &source,
                fresh,
                &reference,
                Some(0)
            )
            .is_err());
        }
        assert_eq!(
            endpoint(
                "https://wpa.zaloapp.com",
                ClientType::PcLinux24,
                ThreadKind::Group
            )
            .unwrap()
            .as_str(),
            "https://wpa.zaloapp.com/api/group/forward?zpw_ver=681&zpw_type=24"
        );
    }

    #[test]
    fn source_file_ids_are_bounded_and_top_level_identity_is_not_forwarded() {
        let baseline = fixture()["cases"][0]["original"]["message"].clone();
        for invalid in [
            Value::Null,
            json!(true),
            json!(-1),
            json!(1.5),
            json!([]),
            json!({}),
            json!(""),
            json!("bad/id"),
            json!("spaced id"),
            json!("tệp"),
            json!("x".repeat(129)),
        ] {
            for top_level in [false, true] {
                for string_params in [false, true] {
                    let mut changed = baseline.clone();
                    if top_level {
                        changed["fileId"] = invalid.clone();
                    } else {
                        changed["params"]["fileId"] = invalid.clone();
                    }
                    if string_params {
                        changed["params"] = json!(changed["params"].to_string());
                    }
                    let raw = MediaMessageContent::new(MediaKind::File, &changed).unwrap();
                    assert!(
                        source(&raw).is_err(),
                        "{top_level}/{string_params}: {invalid}"
                    );
                }
            }
        }
        for valid in [
            json!(0),
            json!(u64::MAX),
            json!("source-ID_1"),
            json!("x".repeat(128)),
        ] {
            let mut changed = baseline.clone();
            changed["fileId"] = valid.clone();
            let top_only =
                source(&MediaMessageContent::new(MediaKind::File, &changed).unwrap()).unwrap();
            assert_eq!(
                top_only,
                source(&MediaMessageContent::new(MediaKind::File, &baseline).unwrap()).unwrap()
            );
            changed["params"]["fileId"] = valid.clone();
            let checked =
                source(&MediaMessageContent::new(MediaKind::File, &changed).unwrap()).unwrap();
            let forwarded = content(&checked, "https://synthetic.zdn.vn/fresh").unwrap();
            let canonical: Value = serde_json::from_str(forwarded.as_json()).unwrap();
            assert_eq!(canonical["params"]["fileId"], valid);
            assert!(canonical.get("fileId").is_none());
        }
    }

    #[test]
    fn source_rejects_encryption_cloud_folder_unknown_metadata_and_unbounded_identity() {
        let case = fixture()["cases"][0].clone();
        let baseline = case["original"]["message"].clone();
        for (key, value) in [
            ("fType", json!(2)),
            ("fType", json!("1")),
            ("secureKey", json!("synthetic-key")),
            ("cloudId", json!("123")),
            ("thumb", json!("https://synthetic.zdn.vn/thumb")),
            ("fdata", json!("{\"count\":1}")),
            ("checksumSha", json!("unknown")),
            ("checksum", json!("00")),
            ("checksum", json!("A".repeat(32))),
            ("fileSize", json!(0)),
            ("fileSize", json!(MAX_DIRECT_FILE_BYTES + 1)),
            ("fileSize", json!("0001")),
            ("fileExt", json!("../txt")),
        ] {
            let mut changed = baseline.clone();
            changed["params"][key] = value;
            let raw = MediaMessageContent::new(MediaKind::File, &changed).unwrap();
            assert!(source(&raw).is_err(), "{key}: {changed}");
        }
        for (key, value) in [
            ("title", json!("../unsafe.txt")),
            ("title", json!("x".repeat(256))),
            ("description", json!("unsupported caption")),
            ("thumb", json!("https://synthetic.zdn.vn/thumb")),
            ("reference", json!({"type":3,"data":"{}"})),
            ("href", json!("http://synthetic.zdn.vn/source")),
            ("href", json!("https://user:pass@synthetic.zdn.vn/source")),
        ] {
            let mut changed = baseline.clone();
            changed[key] = value;
            let raw = MediaMessageContent::new(MediaKind::File, &changed).unwrap();
            assert!(source(&raw).is_err(), "{key}");
        }
        let mut missing = baseline;
        missing["params"]
            .as_object_mut()
            .unwrap()
            .remove("checksum");
        assert!(source(&MediaMessageContent::new(MediaKind::File, &missing).unwrap()).is_err());
    }

    #[test]
    fn file_forward_intent_rebuild_binds_fresh_resource_metadata_reference_and_recipient() {
        let case = fixture()["cases"][0].clone();
        let source = source(&raw(&case)).unwrap();
        let reference = ForwardReference::from_file_source(&original(&case)).unwrap();
        let target = Target::new(ThreadKind::Direct, "33").unwrap();
        let fresh = "https://synthetic.zdn.vn/fresh-file";
        let params = parameters(&target, 7001, "device", &source, fresh, &reference, None).unwrap();
        let media = content(&source, fresh).unwrap();
        for key in [
            "url",
            "fileName",
            "size",
            "checksum",
            "params",
            "reference",
            "isClone",
        ] {
            let mut changed = params.clone();
            let mut info: Value =
                serde_json::from_str(changed["msgInfo"].as_str().unwrap()).unwrap();
            info[key] = if key == "size" {
                json!(1)
            } else {
                json!("tampered")
            };
            changed["msgInfo"] = json!(info.to_string());
            assert!(
                validate_stored(&changed, &target, 7001, &reference, &media).is_err(),
                "{key}"
            );
        }
        let mut changed = params.clone();
        changed["toId"] = json!("44");
        assert!(validate_stored(&changed, &target, 7001, &reference, &media).is_err());
        assert!(validate_stored(&params, &target, 7002, &reference, &media).is_err());
        assert!(validate_stored(
            &params,
            &target,
            7001,
            &reference,
            &content(&source, &source.url).unwrap()
        )
        .is_err());
        assert!(parameters(
            &Target::new(ThreadKind::Group, "33").unwrap(),
            7001,
            "device",
            &source,
            fresh,
            &reference,
            None,
        )
        .is_err());
        let mut changed_source = source.clone();
        changed_source.checksum = "a".repeat(32);
        assert!(
            content(&changed_source, fresh).is_err(),
            "public fields cannot contradict preserved params"
        );
        for changed in ["group", "self", "client", "expired", "recalled", "sender"] {
            let mut message = original(&case);
            match changed {
                "group" => message.thread_id = "g:22".into(),
                "self" => message.thread_id = "d:11".into(),
                "client" => message.source_client_id = None,
                "expired" => message.expires_at_ms = Some(message.sent_at_ms + 1000),
                "recalled" => message.recalled = true,
                "sender" => message.sender = "44".into(),
                _ => unreachable!(),
            }
            assert!(
                ForwardReference::from_file_source(&message).is_err(),
                "{changed}"
            );
        }
    }

    #[test]
    fn file_receipts_refuse_ambiguous_cross_target_or_nonordinary_results() {
        let fixture = fixture();
        let target = Target::new(ThreadKind::Direct, "33").unwrap();
        let receipt = json!({"error_code":0,"data":fixture["receipt"]});
        assert_eq!(ack(&receipt, &target, 7001).unwrap().server_id, "9901");
        for (key, value) in [
            ("toId", json!("44")),
            ("grid", json!("33")),
            ("cliMsgId", json!("7002")),
            ("minGlobalMsgId", json!("9901")),
            ("success", json!([])),
            ("ts", json!(0)),
        ] {
            let mut changed = receipt.clone();
            changed["data"][key] = value;
            assert!(ack(&changed, &target, 7001).is_err(), "{key}");
        }
        let mut unbound = receipt;
        unbound["data"].as_object_mut().unwrap().remove("ts");
        assert!(ack(&unbound, &target, 7001).is_err());
        assert!(ack(
            &fixture["receipt"],
            &Target::new(ThreadKind::Group, "33").unwrap(),
            7001
        )
        .is_err());
    }

    #[test]
    fn group_file_receipts_bind_ordinary_ids_and_reject_wrong_kind_or_ambiguous_aliases() {
        let target = Target::new(ThreadKind::Group, "44").unwrap();
        let fixture = fixture();
        for case in fixture["ordinaryResponses"].as_array().unwrap() {
            let payload = json!({"error_code":0,"data":case["data"]});
            let result = ack(&payload, &target, 7001);
            if case["name"] == "e2ee_id_not_normalized_by_ordinary_reader" {
                assert!(result.is_err());
            } else {
                assert_eq!(result.unwrap().server_id, "9901");
            }
        }
        let receipt = json!({"error_code":0,"data":fixture["ordinaryResponses"][0]["data"]});
        for (key, value) in [
            ("grid", json!("55")),
            ("toId", json!("44")),
            ("toid", json!("44")),
            ("toUid", json!("44")),
            ("idTo", json!("44")),
            ("clientId", json!("7002")),
            ("cliMsgId", json!("7002")),
            ("minGlobalMsgId", json!("9901")),
            ("success", json!([])),
            ("ts", json!(0)),
        ] {
            let mut changed = receipt.clone();
            changed["data"][key] = value;
            assert!(ack(&changed, &target, 7001).is_err(), "{key}");
        }
        assert!(ack(
            &receipt,
            &Target::new(ThreadKind::Direct, "44").unwrap(),
            7001
        )
        .is_err());
    }
}

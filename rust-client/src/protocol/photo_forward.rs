//! One ordinary direct-photo reupload followed by the FILE single-forward request.
use super::{
    client::ClientType,
    forward::ForwardReference,
    messaging::{self, id_string, numeric_id, SendAck, Target, ThreadKind, WireError},
    photo::PhotoUrls,
    upload,
};
use crate::domain::{MediaKind, MediaMessageContent, MAX_TEXT_BYTES};
use serde_json::{json, Value};
use url::Url;
const MAX_CLIENT_ID: u64 = 9_007_199_254_740_991;
pub(crate) const PATH: &str = "/api/message/forward";

pub(crate) fn endpoint(root: &str, client: ClientType) -> Result<Url, WireError> {
    let mut url = Url::parse(root).map_err(|_| WireError::Invalid)?;
    messaging::validate_origin(&url, "https")?;
    if !client.supports_native_session() {
        return Err(WireError::Unsupported);
    }
    url.set_path(PATH);
    url.query_pairs_mut()
        .append_pair("zpw_ver", messaging::API_VERSION)
        .append_pair("zpw_type", client.api_type());
    Ok(url)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn parameters(
    target: &Target,
    client_id: u64,
    imei: &str,
    title: &str,
    width: u32,
    height: u32,
    urls: &PhotoUrls,
    reference: &ForwardReference,
) -> Result<Value, WireError> {
    if target.kind != ThreadKind::Direct {
        return Err(WireError::Unsupported);
    }
    numeric_id(&target.remote_id)?;
    if !(1..=MAX_CLIENT_ID).contains(&client_id)
        || imei.is_empty()
        || imei.len() > 256
        || title.len() > MAX_TEXT_BYTES
        || title.chars().any(|c| matches!(c, '\0'..='\u{7}'))
        || width == 0
        || height == 0
        || width > 2560
        || height > 2560
    {
        return Err(WireError::Invalid);
    }
    for url in [&urls.org, &urls.thumb, &urls.hd] {
        upload::resource_url(url)?;
    }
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
    // Exact createContentForward ordinary reupload branch: primary raw/ori URL
    // wins over HD; when fresh upload has HD, that primary also fills hdUrl.
    // Missing source properties/previewThumb are omitted, never invented as null.
    let info = json!({"title":title,"oriUrl":urls.org,"normalUrl":urls.org,"thumbUrl":urls.thumb,
        "hdUrl":urls.org,"width":width,"height":height,"jcp":json!({"convertible":"jxl"}).to_string(),
        "reference":wire_ref.to_string()});
    Ok(
        json!({"toId":target.remote_id,"imei":imei,"ttl":0,"msgType":2,
        "clientId":client_id.to_string(),"msgInfo":info.to_string(),
        "decorLog":json!({"fw":{"pmsg":log,"rmsg":log,"fwLvl":1}}).to_string()}),
    )
}

/// Canonical media uses the same fresh primary URL as the forward request.
/// The forwarding reference is separately persisted by the scoped ledger.
pub(crate) fn content(
    title: &str,
    width: u32,
    height: u32,
    urls: &PhotoUrls,
) -> Result<MediaMessageContent, WireError> {
    for url in [&urls.org, &urls.thumb, &urls.hd] {
        upload::resource_url(url)?;
    }
    if title.len() > MAX_TEXT_BYTES || width == 0 || height == 0 || width > 2560 || height > 2560 {
        return Err(WireError::Invalid);
    }
    MediaMessageContent::new(MediaKind::Photo, &json!({"title":title,"description":title,"href":urls.org,
        "thumb":urls.thumb,"params":{"width":width,"height":height,"hd":urls.org,"rawUrl":urls.org}}))
        .map_err(|_| WireError::Invalid)
}

/// Rebuild an exact typed intent before it can move to durable dispatch.
pub(crate) fn validate_stored(
    stored: &Value,
    target: &Target,
    client_id: u64,
    reference: &ForwardReference,
    media: &MediaMessageContent,
) -> Result<(), WireError> {
    let encoded = stored
        .get("msgInfo")
        .and_then(Value::as_str)
        .filter(|v| v.len() <= 131072)
        .ok_or(WireError::Invalid)?;
    let info: Value = serde_json::from_str(encoded).map_err(|_| WireError::Invalid)?;
    let get = |name| {
        info.get(name)
            .and_then(Value::as_str)
            .ok_or(WireError::Invalid)
    };
    let title = get("title")?;
    let dimension = |name| {
        info.get(name)
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .ok_or(WireError::Invalid)
    };
    let width = dimension("width")?;
    let height = dimension("height")?;
    let urls = PhotoUrls::from_value(
        &json!({"org":get("oriUrl")?,"thumb":get("thumbUrl")?,"hd":get("hdUrl")?}),
    )?;
    let imei = stored
        .get("imei")
        .and_then(Value::as_str)
        .ok_or(WireError::Invalid)?;
    if *stored
        != parameters(
            target, client_id, imei, title, width, height, &urls, reference,
        )?
        || media.kind() != MediaKind::Photo
        || media.as_json() != content(title, width, height, &urls)?.as_json()
    {
        return Err(WireError::Invalid);
    }
    Ok(())
}

/// An authenticated ordinary receipt, not the mforward result array or E2EE ACK.
pub(crate) fn ack(payload: &Value, target: &Target, client_id: u64) -> Result<SendAck, WireError> {
    if target.kind != ThreadKind::Direct || !(1..=MAX_CLIENT_ID).contains(&client_id) {
        return Err(WireError::Invalid);
    }
    numeric_id(&target.remote_id)?;
    messaging::service_code(payload)?;
    let data = payload
        .get("data")
        .and_then(Value::as_object)
        .ok_or(WireError::Invalid)?;
    if [
        "grid",
        "grids",
        "toIds",
        "success",
        "failed",
        "minGlobalMsgId",
        "id",
        "globalMsgId",
        "messageId",
        "error",
    ]
    .iter()
    .any(|name| data.get(*name).is_some_and(|v| !v.is_null()))
    {
        return Err(WireError::Invalid);
    }
    for name in ["clientId", "cliMsgId"] {
        if let Some(value) = data.get(name) {
            if id_string(value)? != client_id.to_string() {
                return Err(WireError::Invalid);
            }
        }
    }
    for name in ["toId", "toid", "toUid", "idTo"] {
        if let Some(value) = data.get(name) {
            if id_string(value)? != target.remote_id {
                return Err(WireError::Invalid);
            }
        }
    }
    let result = messaging::send_ack(payload)?;
    if result
        .timestamp_ms
        .is_none_or(|ts| ts <= 0 || ts > MAX_CLIENT_ID as i64)
    {
        return Err(WireError::Invalid);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{MediaDescriptor, Message, PhotoDescriptor};
    fn original() -> Message {
        Message {
            account_id: "11".into(),
            thread_id: "d:22".into(),
            id: "9001".into(),
            sender: "22".into(),
            text: "[Hình ảnh]".into(),
            source_client_id: Some("8001".into()),
            mentions: vec![],
            reply_blocked: true,
            recalled: false,
            quote: None,
            sticker: None,
            sent_at_ms: 1700000000123,
            expires_at_ms: None,
            media: Some(MediaDescriptor::Photo(PhotoDescriptor {
                title: "".into(),
                caption: "Chú thích tiếng Việt".into(),
                thumbnail_url: Some("https://synthetic.zdn.vn/old-thumb.jpg".into()),
                original_url: Some("https://synthetic.zdn.vn/old.jpg".into()),
                width: Some(1200),
                height: Some(800),
                album: None,
            })),
        }
    }
    fn expand(mut value: Value) -> Value {
        let mut info: Value = serde_json::from_str(value["msgInfo"].as_str().unwrap()).unwrap();
        let mut reference: Value =
            serde_json::from_str(info["reference"].as_str().unwrap()).unwrap();
        reference["data"] = serde_json::from_str(reference["data"].as_str().unwrap()).unwrap();
        info["reference"] = reference;
        info["jcp"] = serde_json::from_str(info["jcp"].as_str().unwrap()).unwrap();
        value["msgInfo"] = info;
        value["decorLog"] = serde_json::from_str(value["decorLog"].as_str().unwrap()).unwrap();
        value
    }
    #[test]
    fn exact_source_reupload_builder_matches_fresh_primary_urls_and_forward_reference() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/messaging/photo_forward.json"
        ))
        .unwrap();
        let reference = ForwardReference::from_photo_source(&original()).unwrap();
        let urls=PhotoUrls::from_value(&json!({"org":fixture["upload"]["urlRes"]["fileAsync"]["rawUrl"],"thumb":fixture["upload"]["urlRes"]["fileAsync"]["thumbUrl"],"hd":fixture["upload"]["urlRes"]["fileAsync"]["hdUrl"]})).unwrap();
        let target = Target::new(ThreadKind::Direct, "33").unwrap();
        let params = parameters(
            &target,
            7001,
            "synthetic-device",
            "Chú thích tiếng Việt",
            600,
            400,
            &urls,
            &reference,
        )
        .unwrap();
        assert_eq!(expand(params), expand(fixture["wire"]["payload"].clone()));
        assert_eq!(fixture["wire"]["endpoint"]["path"], PATH);
        assert_eq!(fixture["wire"]["endpoint"]["domainType"], "file");
        assert_eq!(
            endpoint("https://wpa.zaloapp.com", ClientType::PcLinux24)
                .unwrap()
                .as_str(),
            "https://wpa.zaloapp.com/api/message/forward?zpw_ver=681&zpw_type=24"
        );
        // Photo support never changes the text-only reference constructor.
        assert!(ForwardReference::from_source(&original()).is_err());
    }
    #[test]
    fn stored_resource_binds_exact_wire_and_media_and_rejects_invented_fields() {
        let reference = ForwardReference::from_photo_source(&original()).unwrap();
        let urls=PhotoUrls::from_value(&json!({"org":"https://synthetic.zdn.vn/fresh.jpg","thumb":"https://synthetic.zdn.vn/fresh-thumb.jpg","hd":"https://synthetic.zdn.vn/fresh-hd.jpg"})).unwrap();
        let target = Target::new(ThreadKind::Direct, "33").unwrap();
        let params = parameters(
            &target, 7001, "device", "caption", 60, 40, &urls, &reference,
        )
        .unwrap();
        let media = content("caption", 60, 40, &urls).unwrap();
        validate_stored(&params, &target, 7001, &reference, &media).unwrap();
        for index in 0..5 {
            let mut changed = params.clone();
            if index == 0 {
                changed["toId"] = json!("44");
            } else if index == 1 {
                changed["clientId"] = json!("7002");
            } else {
                let mut info: Value =
                    serde_json::from_str(changed["msgInfo"].as_str().unwrap()).unwrap();
                match index {
                    2 => info["properties"] = Value::Null,
                    3 => info["oriUrl"] = json!("https://synthetic.zdn.vn/old.jpg"),
                    _ => info["width"] = json!(61),
                };
                changed["msgInfo"] = json!(info.to_string());
            }
            assert!(
                validate_stored(&changed, &target, 7001, &reference, &media).is_err(),
                "{index}"
            );
        }
        assert!(validate_stored(
            &params,
            &target,
            7001,
            &reference,
            &content("different", 60, 40, &urls).unwrap()
        )
        .is_err());
    }

    #[test]
    fn receipt_binds_explicit_client_and_recipient_and_requires_ordinary_positive_timestamp() {
        let target = Target::new(ThreadKind::Direct, "33").unwrap();
        let good = json!({"error_code":0,"data":{"msgId":"9901","ts":1700000001000_i64,"clientId":"7001","toId":"33"}});
        assert_eq!(ack(&good, &target, 7001).unwrap().server_id, "9901");
        for (name, value) in [
            ("clientId", json!("7002")),
            ("cliMsgId", json!("7002")),
            ("toid", json!("44")),
            ("toId", json!("44")),
            ("grid", json!("33")),
            ("minGlobalMsgId", json!("9901")),
            ("id", json!("9902")),
            ("globalMsgId", json!("9902")),
            ("messageId", json!("9902")),
            ("ts", json!(0)),
            ("ts", json!(-1)),
            ("ts", Value::Null),
        ] {
            let mut bad = good.clone();
            bad["data"][name] = value;
            assert!(ack(&bad, &target, 7001).is_err(), "{name}");
        }
        assert!(ack(&json!({"error_code":0,"data":{"success":[{"clientId":"7001","msgId":"9901"}],"failed":[]}}),&target,7001).is_err());
        assert!(ack(
            &json!({"error_code":0,"data":{"minGlobalMsgId":"9901","ts":1700000001000_i64}}),
            &target,
            7001
        )
        .is_err());
        let mut rejected = good;
        rejected["error_code"] = json!(1234);
        assert!(ack(&rejected, &target, 7001).is_err());
    }
    #[test]
    fn photo_reference_rejects_missing_identity_recall_expiry_album_and_nonphoto_without_relaxing_replies(
    ) {
        let base = original();
        assert!(base.reply_reference().is_none());
        assert!(ForwardReference::from_photo_source(&base).is_ok());
        for index in 0..7 {
            let mut bad = base.clone();
            match index {
                0 => bad.source_client_id = None,
                1 => bad.recalled = true,
                2 => bad.expires_at_ms = Some(bad.sent_at_ms + 1000),
                3 => bad.media = None,
                4 => bad.thread_id = "g:22".into(),
                5 => bad.sent_at_ms = 0,
                _ => {
                    let Some(MediaDescriptor::Photo(photo)) = &mut bad.media else {
                        unreachable!()
                    };
                    photo.album = Some(crate::domain::PhotoAlbumMember::new(1, 0, 2).unwrap());
                }
            }
            assert!(
                ForwardReference::from_photo_source(&bad).is_err(),
                "{index}"
            );
        }
    }
}

//! GROUP create/v2 from the desktop ordinary-group path.
use super::messaging::{id_string, numeric_id, service_code, WireError};
use crate::domain::group_create::GroupDraft;
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub(crate) const PATH: &str = "/api/group/create/v2";
pub(crate) fn parameters(
    draft: &GroupDraft,
    account: &str,
    client_id: u64,
    imei: &str,
) -> Result<Value, WireError> {
    let draft = draft.validated(account).map_err(|_| WireError::Invalid)?;
    if !(1..=9_007_199_254_740_991).contains(&client_id) {
        return Err(WireError::Invalid);
    }
    if imei.is_empty() || imei.len() > 256 {
        return Err(WireError::Invalid);
    }
    Ok(
        json!({"clientId":client_id,"gname":draft.name,"gdesc":null,"members":draft.members,
        "memberTypes":vec![-1;draft.members.len()],"nameChanged":1,"createLink":1,"clientLang":"VN","imei":imei,"groupType":1}),
    )
}
pub(crate) fn created(
    payload: &Value,
    account: &str,
    draft: &GroupDraft,
) -> Result<(String, Option<usize>), WireError> {
    service_code(payload)?;
    let data = &payload["data"];
    let group_id = id_string(data.get("groupId").ok_or(WireError::Invalid)?)?;
    numeric_id(&group_id)?;
    let count = (|| {
        let rows = data.get("sucessMembers")?.as_array()?;
        if rows.len() > draft.members.len() + 1 {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut count = 0;
        for row in rows {
            let id = id_string(row).ok()?;
            if !seen.insert(id.clone()) || (id != account && !draft.members.contains(&id)) {
                return None;
            }
            if id != account {
                count += 1
            }
        }
        Some(count)
    })();
    Ok((group_id, count))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contract_and_canonical_guard_do_not_invent_members() {
        let draft = GroupDraft {
            name: " Nhóm thử ".into(),
            members: vec!["33".into(), "22".into()],
        }
        .validated("11")
        .unwrap();
        let params = parameters(&draft, "11", 991, "device").unwrap();
        assert_eq!(params["members"], json!(["22", "33"]));
        assert_eq!(params["memberTypes"], json!([-1, -1]));
        assert_eq!(params["groupType"], 1);
        assert_eq!(params["clientId"].as_u64(), Some(991));
        assert!(parameters(&draft, "11", 0, "device").is_err());
        assert!(parameters(&draft, "11", 9_007_199_254_740_992, "device").is_err());
        let cleaned = GroupDraft {
            name: " ~Nhóm! thử@ ".into(),
            members: draft.members.clone(),
        }
        .validated("11")
        .unwrap();
        assert_eq!(cleaned.name, "Nhóm thử");
        assert!(!format!("{draft:?}").contains("Nhóm"));
        let mut renamed = draft.clone();
        renamed.name = "Tên mới".into();
        renamed.members.reverse();
        renamed = renamed.validated("11").unwrap();
        assert_eq!(draft.member_digest(), renamed.member_digest());
        assert_ne!(draft.digest(), renamed.digest());
        let mut response =
            json!({"error_code":0,"data":{"groupId":"71","sucessMembers":["11","22"]}});
        assert_eq!(created(&response, "11", &draft), Ok(("71".into(), Some(1))));
        response["data"]["sucessMembers"] = json!(["22", "99"]);
        assert_eq!(created(&response, "11", &draft), Ok(("71".into(), None)));
        response["data"]["sucessMembers"] = json!(["22", "22"]);
        assert_eq!(created(&response, "11", &draft), Ok(("71".into(), None)));
        response["data"]["groupId"] = json!("g:71");
        assert!(created(&response, "11", &draft).is_err());
        let mut invalid = draft.clone();
        invalid.members[1] = "11".into();
        assert!(invalid.validated("11").is_err());
        invalid = draft.clone();
        invalid.name = "😀".repeat(26);
        assert!(invalid.validated("11").is_err());
    }
}

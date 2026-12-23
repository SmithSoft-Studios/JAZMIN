//! New keys for a file (spec 11.1, 7.6.6): what a caller gives made into what the core takes, and what the core made
//! given back. No key and no token is in the JSON: each new one is put in a set of secrets, and the JSON has its name.

use std::collections::HashMap;

use jazmin::{Error, Json, RotatedOwner};

use crate::request::{members, whole, wrong};

/// The rounds that make a new password into its key, from `{"kdfIterations": 1000}`; `None` when not given.
pub fn rounds(options: Option<&str>) -> Result<Option<u32>, Error> {
    let name = "options_json";
    let mut rounds = None;
    for (member, value) in members(name, options, &["kdfIterations"])? {
        let wanted = "a whole number from 1000 to 10000000";
        rounds = Some(u32::try_from(whole(name, &member, &value).map_err(|_| wrong(name, &member, wanted))?).map_err(|_| wrong(name, &member, wanted))?);
    }
    Ok(rounds)
}

/// Puts the new owner key, access keys and unlock tokens in `made` and gives the answer that names them:
/// `{"ownerKey": "ownerKey", "accessKeys": [{"previous", "keyId", "key": "accessKey.0", "label", "mode", "expires",
/// "unlockToken": "unlockToken.0"}]}`. The file is written by now and these are the only record of its keys, so
/// nothing here can fail: the secrets are put in the set first.
pub fn answer(done: RotatedOwner, made: &mut HashMap<String, String>) -> String {
    let text = |text: &str| Json::String(text.to_owned()).to_string();
    let mut keys = Vec::with_capacity(done.access_keys.len());
    made.insert("ownerKey".to_owned(), done.owner_key);
    for (n, key) in done.access_keys.into_iter().enumerate() {
        let id = jazmin::access_key_id(&key.key).ok();
        made.insert(format!("accessKey.{n}"), key.key);
        let online = key.unlock_token.is_some();
        if let Some(token) = key.unlock_token {
            made.insert(format!("unlockToken.{n}"), token);
        }
        keys.push((n, key.previous, id, key.label, online, key.expires));
    }
    let mut out = String::from("{\"ownerKey\":\"ownerKey\",\"accessKeys\":[");
    for (n, previous, id, label, online, expires) in keys {
        if n > 0 {
            out.push(',');
        }
        out.push_str(&format!("{{\"previous\":{}", text(&previous)));
        if let Some(id) = id {
            out.push_str(&format!(",\"keyId\":{}", text(&id)));
        }
        out.push_str(&format!(",\"key\":\"accessKey.{n}\""));
        if let Some(label) = label {
            out.push_str(&format!(",\"label\":{}", text(&label)));
        }
        out.push_str(if online { ",\"mode\":\"online\"" } else { ",\"mode\":\"offline\"" });
        if let Some(expires) = expires {
            out.push_str(&format!(",\"expires\":{}", text(&jazmin::datetime_text(expires))));
        }
        if online {
            out.push_str(&format!(",\"unlockToken\":\"unlockToken.{n}\""));
        }
        out.push('}');
    }
    out.push_str("]}");
    out
}

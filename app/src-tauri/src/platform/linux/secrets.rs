//! Secret Service storage through `keyring`. Sealed bytes are an opaque
//! reference to a keyring entry; plaintext never touches disk.

use crate::platform::keystore::KeyLifecycleError;

const SERVICE: &str = "charlie";
const TOKEN_PREFIX: &str = "charlie-keyring-v1:";

fn entry(user: &str) -> Result<keyring::Entry, KeyLifecycleError> {
    keyring::Entry::new(SERVICE, user).map_err(|error| KeyLifecycleError::Backend(error.to_string()))
}

pub(crate) fn protect(plaintext: &[u8]) -> Result<Vec<u8>, KeyLifecycleError> {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let entry = entry(&format!("secret-{id}"))?;
    entry
        .set_secret(plaintext)
        .map_err(|error| KeyLifecycleError::Backend(error.to_string()))?;
    Ok(format!("{TOKEN_PREFIX}{id}").into_bytes())
}

pub(crate) fn unprotect(sealed: &[u8]) -> Result<Vec<u8>, KeyLifecycleError> {
    let token = std::str::from_utf8(sealed)
        .ok()
        .and_then(|text| text.strip_prefix(TOKEN_PREFIX))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| KeyLifecycleError::Backend("sealed value is not a keyring reference".into()))?;
    let entry = entry(&format!("secret-{token}"))?;
    entry
        .get_secret()
        .map_err(|error| KeyLifecycleError::Backend(error.to_string()))
}

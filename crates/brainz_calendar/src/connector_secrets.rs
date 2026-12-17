use anyhow::{Context as _, Result, ensure};
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use sha2::{Digest as _, Sha256};
use std::{fs, path::Path};

const SERVICE: &str = "app.brainz.desktop.connectors";
const NOT_FOUND: i32 = -25300; // errSecItemNotFound

fn account(path: &Path) -> String {
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}

fn lookup(path: &Path) -> Result<Option<String>> {
    match get_generic_password(SERVICE, &account(path)) {
        Ok(bytes) => Ok(Some(String::from_utf8(bytes)?)),
        Err(error) if error.code() == NOT_FOUND => Ok(None),
        Err(error) => Err(error).context("Unlock your Mac keychain and retry"),
    }
}

fn remove_legacy(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

pub(super) fn save(path: &Path, token: &str) -> Result<()> {
    set_generic_password(SERVICE, &account(path), token.as_bytes())?;
    ensure!(
        lookup(path)?.as_deref() == Some(token),
        "Could not verify saved credential"
    );
    remove_legacy(path)
}

pub(super) fn load(path: &Path) -> Result<Option<String>> {
    if let Some(value) = lookup(path)? {
        remove_legacy(path)?;
        return Ok(Some(value));
    }
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        metadata.is_file() && metadata.len() <= 16384,
        "Invalid credential file"
    );
    let text = fs::read_to_string(path)?;
    let token = text.trim();
    if token.is_empty() {
        return Ok(None);
    }
    save(path, token)?;
    Ok(Some(token.to_owned()))
}

pub(super) fn forget(path: &Path) -> Result<()> {
    remove_legacy(path)?;
    match delete_generic_password(SERVICE, &account(path)) {
        Err(error) if error.code() != NOT_FOUND => Err(error.into()),
        _ => Ok(()),
    }
}

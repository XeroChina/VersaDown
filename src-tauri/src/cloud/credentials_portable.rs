//! Portable credential vault.
//!
//! When the portable marker is active, every credential that would otherwise
//! live in the OS keychain (Windows Credential Manager, macOS Keychain, Linux
//! Secret Service) is kept inside the portable `Data` tree instead:
//!
//! - `credentials.key` — a random 32-byte key, protected only by file access.
//! - `credentials.vault` — every entry encrypted with that key.
//!
//! This trades the OS-backed DPAPI/Keychain protection for portability: the
//! whole folder (including this key) moves with the application. Callers gate
//! this backend on `crate::portable::data_root()` so installed builds keep the
//! system store unchanged.

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand::{rngs::OsRng, RngCore};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
use zeroize::Zeroizing;

use crate::cloud::QuarkError;

const MAGIC: &[u8; 4] = b"VDS1";

/// Process-wide in-memory cache keyed by vault path. Several
/// `SystemCredentialStore` instances can share one root (for example the two
/// cloud-session stores), so they must read and write one shared map.
static VAULT_CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<BTreeMap<String, Vec<u8>>>>>>> =
    OnceLock::new();

fn shared_entries(vault_path: &Path) -> Arc<Mutex<BTreeMap<String, Vec<u8>>>> {
    let cache = VAULT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .entry(vault_path.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(BTreeMap::new())))
        .clone()
}

pub(super) struct PortableVault {
    vault_path: PathBuf,
    key: Zeroizing<Vec<u8>>,
    entries: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
}

impl Clone for PortableVault {
    fn clone(&self) -> Self {
        Self {
            vault_path: self.vault_path.clone(),
            key: Zeroizing::new(self.key.as_slice().to_vec()),
            entries: self.entries.clone(),
        }
    }
}

impl PortableVault {
    /// Opens (or creates) the vault under `root`. The directory must be the
    /// portable store root (`Data\ai-secrets`, `Data\cloud-sessions`, …).
    pub(super) fn open(root: &Path) -> Result<Self, QuarkError> {
        std::fs::create_dir_all(root).map_err(|_| QuarkError::Storage)?;
        let key_path = root.join("credentials.key");
        let vault_path = root.join("credentials.vault");
        let key = load_or_create_key(&key_path)?;
        let entries = shared_entries(&vault_path);
        if entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).is_empty() {
            load_from_disk(&vault_path, &key, &entries)?;
        }
        Ok(Self {
            vault_path,
            key,
            entries,
        })
    }

    pub(super) fn save(&self, key: &str, value: &[u8]) -> Result<(), QuarkError> {
        {
            let mut guard = self.entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.insert(key.to_owned(), value.to_vec());
        }
        let guard = self.entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        save_to_disk(&self.vault_path, &self.key, &guard)
    }

    pub(super) fn load(&self, key: &str) -> Result<Option<Vec<u8>>, QuarkError> {
        let guard = self.entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(guard.get(key).cloned())
    }

    pub(super) fn remove(&self, key: &str) -> Result<(), QuarkError> {
        {
            let mut guard = self.entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.remove(key);
        }
        let guard = self.entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        save_to_disk(&self.vault_path, &self.key, &guard)
    }
}

#[cfg(windows)]
pub(super) struct PortableMasterKeyStore<'a>(&'a PortableVault);

#[cfg(windows)]
impl super::credentials_windows::MasterKeyStore for PortableMasterKeyStore<'_> {
    fn read(&self) -> Result<Option<Vec<u8>>, QuarkError> {
        self.0.load(super::credentials_windows::MASTER_KEY_NAME)
    }

    fn write(&self, key: &[u8]) -> Result<(), QuarkError> {
        self.0.save(super::credentials_windows::MASTER_KEY_NAME, key)
    }
}

fn load_or_create_key(path: &Path) -> Result<Zeroizing<Vec<u8>>, QuarkError> {
    match std::fs::metadata(path) {
        Ok(_) => {
            let bytes = std::fs::read(path).map_err(|_| QuarkError::Storage)?;
            if bytes.len() != 32 {
                return Err(QuarkError::Storage);
            }
            Ok(Zeroizing::new(bytes))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut key = vec![0_u8; 32];
            OsRng.fill_bytes(&mut key);
            std::fs::write(path, &key).map_err(|_| QuarkError::Storage)?;
            Ok(Zeroizing::new(key))
        }
        Err(_) => Err(QuarkError::Storage),
    }
}

fn encrypt_entry(key: &[u8], name: &str, value: &[u8]) -> Result<Vec<u8>, QuarkError> {
    let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(|_| QuarkError::Storage)?;
    let mut nonce = XNonce::default();
    OsRng.fill_bytes(&mut nonce);
    let ciphertext = cipher
        .encrypt(&nonce, Payload {
            msg: value,
            aad: name.as_bytes(),
        })
        .map_err(|_| QuarkError::Storage)?;
    let mut record = nonce.to_vec();
    record.extend_from_slice(&ciphertext);
    Ok(record)
}

fn decrypt_entry(key: &[u8], name: &str, record: &[u8]) -> Result<Vec<u8>, QuarkError> {
    if record.len() < 24 {
        return Err(QuarkError::Storage);
    }
    let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(|_| QuarkError::Storage)?;
    let nonce = XNonce::try_from(&record[..24]).map_err(|_| QuarkError::Storage)?;
    cipher
        .decrypt(
            &nonce,
            Payload {
                msg: &record[24..],
                aad: name.as_bytes(),
            },
        )
        .map_err(|_| QuarkError::Storage)
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn read_u32(data: &[u8], pos: &mut usize) -> Result<u32, QuarkError> {
    if *pos + 4 > data.len() {
        return Err(QuarkError::Storage);
    }
    let bytes: [u8; 4] = data[*pos..*pos + 4].try_into().map_err(|_| QuarkError::Storage)?;
    *pos += 4;
    Ok(u32::from_le_bytes(bytes))
}

fn encode(entries: &BTreeMap<String, Vec<u8>>, key: &[u8]) -> Result<Vec<u8>, QuarkError> {
    let mut out = Vec::with_capacity(64 + entries.len() * 96);
    out.extend_from_slice(MAGIC);
    write_u32(&mut out, entries.len() as u32);
    for (name, value) in entries {
        let record = encrypt_entry(key, name, value)?;
        write_u32(&mut out, name.len() as u32);
        out.extend_from_slice(name.as_bytes());
        write_u32(&mut out, (record.len() - 24) as u32);
        out.extend_from_slice(&record);
    }
    Ok(out)
}

fn decode(data: &[u8], key: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, QuarkError> {
    if data.len() < 8 || &data[..4] != MAGIC {
        return Err(QuarkError::Storage);
    }
    let mut pos = 4;
    let count = read_u32(data, &mut pos)? as usize;
    let mut map = BTreeMap::new();
    for _ in 0..count {
        let name_len = read_u32(data, &mut pos)? as usize;
        if pos + name_len > data.len() {
            return Err(QuarkError::Storage);
        }
        let name = std::str::from_utf8(&data[pos..pos + name_len])
            .map_err(|_| QuarkError::Storage)?
            .to_owned();
        pos += name_len;
        let ct_len = read_u32(data, &mut pos)? as usize;
        let end = pos + 24 + ct_len;
        if end > data.len() {
            return Err(QuarkError::Storage);
        }
        let value = decrypt_entry(key, &name, &data[pos..end])?;
        pos = end;
        map.insert(name, value);
    }
    Ok(map)
}

fn load_from_disk(
    vault_path: &Path,
    key: &[u8],
    entries: &Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
) -> Result<(), QuarkError> {
    let data = match std::fs::read(vault_path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(QuarkError::Storage),
    };
    let map = decode(&data, key)?;
    *entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = map;
    Ok(())
}

fn save_to_disk(
    vault_path: &Path,
    key: &[u8],
    entries: &BTreeMap<String, Vec<u8>>,
) -> Result<(), QuarkError> {
    let data = encode(entries, key)?;
    let tmp = vault_path.with_extension("vault.tmp");
    std::fs::write(&tmp, &data).map_err(|_| QuarkError::Storage)?;
    std::fs::rename(&tmp, vault_path).map_err(|_| QuarkError::Storage)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::PortableVault;

    #[test]
    fn round_trips_save_load_and_remove() {
        let root = tempfile::tempdir().unwrap();
        let vault = PortableVault::open(root.path()).unwrap();
        assert_eq!(vault.load("ai-api-key").unwrap(), None);
        vault.save("ai-api-key", b"secret-1").unwrap();
        assert_eq!(vault.load("ai-api-key").unwrap().as_deref(), Some(&b"secret-1"[..]));
        vault.save("privacy-password", b"secret-2").unwrap();
        vault.remove("ai-api-key").unwrap();
        assert_eq!(vault.load("ai-api-key").unwrap(), None);
        assert_eq!(vault.load("privacy-password").unwrap().as_deref(), Some(&b"secret-2"[..]));
    }

    #[test]
    fn persists_across_reopen() {
        let root = tempfile::tempdir().unwrap();
        {
            let vault = PortableVault::open(root.path()).unwrap();
            vault.save("cloud-share-plans-v1", b"persisted").unwrap();
        }
        let vault = PortableVault::open(root.path()).unwrap();
        assert_eq!(vault.load("cloud-share-plans-v1").unwrap().as_deref(), Some(&b"persisted"[..]));
    }

    #[test]
    fn shared_root_uses_one_map_across_instances() {
        let root = tempfile::tempdir().unwrap();
        let first = PortableVault::open(root.path()).unwrap();
        first.save("shared-key", b"value").unwrap();
        let second = PortableVault::open(root.path()).unwrap();
        assert_eq!(second.load("shared-key").unwrap().as_deref(), Some(&b"value"[..]));
    }

    #[test]
    fn a_corrupted_key_file_fails_closed() {
        let root = tempfile::tempdir().unwrap();
        let vault = PortableVault::open(root.path()).unwrap();
        vault.save("ai-api-key", b"secret").unwrap();
        // Corrupt the key file length, then open a fresh vault at a new path
        // (a different cache key) so the on-disk key is actually validated.
        let fresh = tempfile::tempdir().unwrap();
        std::fs::write(fresh.path().join("credentials.key"), &[0_u8; 16]).unwrap();
        std::fs::copy(
            root.path().join("credentials.vault"),
            fresh.path().join("credentials.vault"),
        )
        .unwrap();
        assert!(PortableVault::open(fresh.path()).is_err());
    }
}

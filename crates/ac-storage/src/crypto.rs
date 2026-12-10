//! Opt-in authenticated encryption for exported configuration/dictionary bundles.
//!
//! Uses **Argon2id** for password-based key derivation and **ChaCha20-Poly1305**
//! (AEAD) with unique cryptographically secure 16-byte salts and 12-byte nonces.
//!
//! Security properties:
//! - Strictly validates KDF parameters BEFORE running Argon2id to prevent memory/CPU DoS.
//! - Zeroizes derived keys immediately on drop (`Zeroizing`).
//! - Never stores or logs the user's password.
//! - Uses versioned header (`magic = "ACENC1"`, `version = 1`) bound as AAD so
//!   header tampering fails AEAD authentication.

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{StorageError, StorageResult};

pub const ENVELOPE_MAGIC: &str = "ACENC1";
pub const ENVELOPE_VERSION: u32 = 1;

// Conservative, vetted Argon2id default parameters (64 MiB, 3 iterations, 1 lane)
pub const DEFAULT_M_COST_KIB: u32 = 65_536;
pub const DEFAULT_T_COST: u32 = 3;
pub const DEFAULT_P_COST: u32 = 1;

// Strict pre-KDF validation bounds to prevent DoS from maliciously crafted files
const MIN_M_COST_KIB: u32 = 8_192; // 8 MiB
const MAX_M_COST_KIB: u32 = 262_144; // 256 MiB
const MIN_T_COST: u32 = 1;
const MAX_T_COST: u32 = 10;
const MIN_P_COST: u32 = 1;
const MAX_P_COST: u32 = 4;

const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const MAX_PLAINTEXT_BYTES: usize = 16 * 1024 * 1024; // 16 MiB

/// KDF parameters embedded in the encrypted envelope header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    pub algorithm: String,
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            algorithm: "argon2id".to_string(),
            m_cost_kib: DEFAULT_M_COST_KIB,
            t_cost: DEFAULT_T_COST,
            p_cost: DEFAULT_P_COST,
        }
    }
}

impl KdfParams {
    pub fn validate(&self) -> StorageResult<()> {
        if self.algorithm != "argon2id" {
            return Err(StorageError::Crypto(format!(
                "Unsupported KDF algorithm '{}'",
                self.algorithm
            )));
        }
        if !(MIN_M_COST_KIB..=MAX_M_COST_KIB).contains(&self.m_cost_kib) {
            return Err(StorageError::Crypto(format!(
                "Argon2 m_cost_kib {} out of safe bounds [{}..={}]",
                self.m_cost_kib, MIN_M_COST_KIB, MAX_M_COST_KIB
            )));
        }
        if !(MIN_T_COST..=MAX_T_COST).contains(&self.t_cost) {
            return Err(StorageError::Crypto(format!(
                "Argon2 t_cost {} out of safe bounds [{}..={}]",
                self.t_cost, MIN_T_COST, MAX_T_COST
            )));
        }
        if !(MIN_P_COST..=MAX_P_COST).contains(&self.p_cost) {
            return Err(StorageError::Crypto(format!(
                "Argon2 p_cost {} out of safe bounds [{}..={}]",
                self.p_cost, MIN_P_COST, MAX_P_COST
            )));
        }
        Ok(())
    }
}

/// Self-describing encrypted export envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedEnvelope {
    pub magic: String,
    pub version: u32,
    pub cipher: String,
    pub kdf: KdfParams,
    pub salt_b64: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

impl EncryptedEnvelope {
    fn aad_bytes(&self) -> Vec<u8> {
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}",
            self.magic,
            self.version,
            self.cipher,
            self.kdf.algorithm,
            self.kdf.m_cost_kib,
            self.kdf.t_cost,
            self.kdf.p_cost,
            self.salt_b64
        )
        .into_bytes()
    }
}

/// Encrypts `plaintext` with `password` using Argon2id + ChaCha20-Poly1305.
pub fn encrypt_export(
    plaintext: &[u8],
    password: &str,
    kdf: KdfParams,
) -> StorageResult<EncryptedEnvelope> {
    if password.is_empty() {
        return Err(StorageError::Crypto(
            "Encryption password must not be empty.".into(),
        ));
    }
    if plaintext.len() > MAX_PLAINTEXT_BYTES {
        return Err(StorageError::PayloadTooLarge {
            actual: plaintext.len(),
            limit: MAX_PLAINTEXT_BYTES,
        });
    }
    kdf.validate()?;

    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    // OS CSPRNG; on failure we abort the export rather than ever use a predictable salt/nonce.
    getrandom::fill(&mut salt)
        .map_err(|e| StorageError::Crypto(format!("OS random source unavailable: {}", e)))?;
    getrandom::fill(&mut nonce_bytes)
        .map_err(|e| StorageError::Crypto(format!("OS random source unavailable: {}", e)))?;

    let key = derive_key(password.as_bytes(), &salt, &kdf)?;

    let mut env = EncryptedEnvelope {
        magic: ENVELOPE_MAGIC.to_string(),
        version: ENVELOPE_VERSION,
        cipher: "chacha20-poly1305".to_string(),
        kdf,
        salt_b64: B64.encode(salt),
        nonce_b64: B64.encode(nonce_bytes),
        ciphertext_b64: String::new(),
    };

    let aad = env.aad_bytes();
    let cipher = ChaCha20Poly1305::new_from_slice(&*key)
        .map_err(|e| StorageError::Crypto(format!("Cipher init failed: {}", e)))?;
    let nonce = Nonce::from(nonce_bytes);

    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| StorageError::Crypto("AEAD encryption failed.".into()))?;

    env.ciphertext_b64 = B64.encode(ciphertext);
    Ok(env)
}

/// Validates envelope metadata/KDF bounds and decrypts `env` using `password`.
pub fn decrypt_export(env: &EncryptedEnvelope, password: &str) -> StorageResult<Vec<u8>> {
    if password.is_empty() {
        return Err(StorageError::Crypto(
            "Decryption password must not be empty.".into(),
        ));
    }
    if env.magic != ENVELOPE_MAGIC {
        return Err(StorageError::Crypto(format!(
            "Unrecognized encrypted export magic '{}'",
            env.magic
        )));
    }
    if env.version != ENVELOPE_VERSION {
        return Err(StorageError::UnsupportedSchemaVersion {
            found: env.version,
            supported: ENVELOPE_VERSION,
        });
    }
    if env.cipher != "chacha20-poly1305" {
        return Err(StorageError::Crypto(format!(
            "Unsupported cipher '{}'",
            env.cipher
        )));
    }
    // Validate KDF parameters BEFORE running Argon2id
    env.kdf.validate()?;

    let salt = B64
        .decode(&env.salt_b64)
        .map_err(|_| StorageError::Crypto("Invalid base64 salt".into()))?;
    if salt.len() != SALT_LEN {
        return Err(StorageError::Crypto("Invalid salt length".into()));
    }

    let nonce_bytes = B64
        .decode(&env.nonce_b64)
        .map_err(|_| StorageError::Crypto("Invalid base64 nonce".into()))?;
    if nonce_bytes.len() != NONCE_LEN {
        return Err(StorageError::Crypto("Invalid nonce length".into()));
    }

    let ciphertext = B64
        .decode(&env.ciphertext_b64)
        .map_err(|_| StorageError::Crypto("Invalid base64 ciphertext".into()))?;
    if ciphertext.len() > MAX_PLAINTEXT_BYTES + 64 {
        return Err(StorageError::PayloadTooLarge {
            actual: ciphertext.len(),
            limit: MAX_PLAINTEXT_BYTES + 64,
        });
    }

    let key = derive_key(password.as_bytes(), &salt, &env.kdf)?;
    let cipher = ChaCha20Poly1305::new_from_slice(&*key)
        .map_err(|e| StorageError::Crypto(format!("Cipher init failed: {}", e)))?;
    let nonce = Nonce::try_from(nonce_bytes.as_slice())
        .map_err(|_| StorageError::Crypto("Nonce has an invalid length.".into()))?;
    let aad = env.aad_bytes();

    cipher
        .decrypt(
            &nonce,
            Payload {
                msg: &ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| {
            StorageError::Crypto(
                "Authentication failed: wrong password or corrupted export.".into(),
            )
        })
}

fn derive_key(password: &[u8], salt: &[u8], kdf: &KdfParams) -> StorageResult<Zeroizing<[u8; 32]>> {
    let params = Params::new(kdf.m_cost_kib, kdf.t_cost, kdf.p_cost, Some(32))
        .map_err(|e| StorageError::Crypto(format!("Invalid Argon2 parameters: {}", e)))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(password, salt, &mut *key)
        .map_err(|e| StorageError::Crypto(format!("Key derivation failed: {}", e)))?;
    Ok(key)
}

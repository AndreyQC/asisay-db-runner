//! Конфигурация подключения — формат db-pm (`connections/*.yaml`).
//!
//! Пароль — ТОЛЬКО `crypto__<ENV_VAR>__<fernet-ciphertext>` (решение TL
//! 2026-11-28, plaintext отвергнут): ключ берётся из переменной окружения,
//! указанной в префиксе. `ssh_tunnel` читается, но в v1 игнорируется.

use crate::error::RunnerError;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine as _;
use postgres::{Client, Config, NoTls};
use postgres_native_tls::MakeTlsConnector;
use serde::Deserialize;
use std::path::Path;

pub const CRYPTO_PREFIX: &str = "crypto__";

#[derive(Debug, Deserialize)]
pub struct ConnectionConfig {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub database: String,
    pub username: String,
    pub password: String,
    /// TLS-подключение (не из формата db-pm; по умолчанию — plain).
    #[serde(default)]
    pub ssl: bool,
    // --- поля формата db-pm: читаем, в v1 не применяем ---
    #[serde(default)]
    pub r#type: Option<String>,
    #[serde(default)]
    pub options: Option<serde_yaml::Value>,
    #[serde(default)]
    pub connection_type: Option<String>,
    #[serde(default)]
    pub ssh_tunnel: Option<serde_yaml::Value>,
    /// необязательный алиас подключения для артефакта
    #[serde(default)]
    pub name: Option<String>,
}

fn default_port() -> u16 {
    5432
}

impl ConnectionConfig {
    pub fn load(path: &Path) -> Result<Self, RunnerError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| RunnerError::Connection(format!("{}: {}", path.display(), e)))?;
        let cfg: ConnectionConfig = serde_yaml::from_str(&text)
            .map_err(|e| RunnerError::Connection(format!("{}: {}", path.display(), e)))?;
        Ok(cfg)
    }

    /// Алиас для meta-секции артефакта: `name`, иначе имя БД.
    pub fn alias(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.database)
    }

    /// Разбор `crypto__<ENV_VAR>__<token>` → (имя переменной, токен).
    pub fn parse_crypto_password(password: &str) -> Result<(String, String), RunnerError> {
        let rest = password
            .strip_prefix(CRYPTO_PREFIX)
            .ok_or_else(|| RunnerError::Connection(
                "пароль без префикса crypto__<ENV_VAR>__… отклонён (решение TL 2026-11-28; plaintext не поддерживается)".to_string(),
            ))?;
        let (env_var, token) = rest
            .split_once("__")
            .ok_or_else(|| RunnerError::Connection("битый crypto-префикс: нет разделителя __ после имени переменной".to_string()))?;
        if env_var.is_empty() || token.is_empty() {
            return Err(RunnerError::Connection(
                "битый crypto-префикс: пустое имя переменной или токен".to_string(),
            ));
        }
        Ok((env_var.to_string(), token.to_string()))
    }

    /// Fernet-расшифровка токена ключом из переменной окружения `env_var`.
    pub fn decrypt_token(env_var: &str, token: &str) -> Result<String, RunnerError> {
        let key = std::env::var(env_var).map_err(|_| {
            RunnerError::Connection(format!(
                "ключ '{}' не найден в переменных окружения",
                env_var
            ))
        })?;
        let plain = decrypt_fernet(&key, token)?;
        String::from_utf8(plain)
            .map_err(|_| RunnerError::Connection("расшифрованный пароль — не UTF-8".to_string()))
    }

    /// Пароль подключения: только crypto-паттерн.
    pub fn decrypted_password(&self) -> Result<String, RunnerError> {
        let (env_var, token) = Self::parse_crypto_password(&self.password)?;
        Self::decrypt_token(&env_var, &token)
    }

    /// Открыть соединение (TLS — только если `ssl: true`).
    pub fn open(&self) -> Result<Client, RunnerError> {
        let password = self.decrypted_password()?;
        let mut cfg = Config::new();
        cfg.host(&self.host)
            .port(self.port)
            .dbname(&self.database)
            .user(&self.username)
            .password(&password);
        if self.ssl {
            let connector = native_tls::TlsConnector::new()
                .map_err(|e| RunnerError::Connection(format!("TLS: {}", e)))?;
            Ok(cfg.connect(MakeTlsConnector::new(connector))?)
        } else {
            Ok(cfg.connect(NoTls)?)
        }
    }
}

// ---------------------------------------------------------------------------
// Fernet (спецификация https://cryptography.io/fernet/) — чистый Rust.
// Ключ 32 байта base64url: [0..16) signing (HMAC-SHA256), [16..32) encryption
// (AES-128-CBC, PKCS7). Токен: base64url(0x80 | ts u64 BE | iv 16 | ct | hmac 32).
// ---------------------------------------------------------------------------

fn b64decode(s: &str, what: &str) -> Result<Vec<u8>, RunnerError> {
    URL_SAFE
        .decode(s.trim())
        .or_else(|_| URL_SAFE_NO_PAD.decode(s.trim()))
        .map_err(|e| RunnerError::Connection(format!("{}: base64: {}", what, e)))
}

/// Расшифровка Fernet-токена ключом (base64url, 32 байта). TTL не проверяется.
pub fn decrypt_fernet(key: &str, token: &str) -> Result<Vec<u8>, RunnerError> {
    use aes::Aes128;
    use cbc::cipher::block_padding::Pkcs7;
    use cbc::cipher::{BlockDecryptMut, KeyIvInit};
    use cbc::Decryptor;
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    let key_bytes = b64decode(key, "ключ")?;
    if key_bytes.len() != 32 {
        return Err(RunnerError::Connection(format!(
            "ключ: ожидалось 32 байта, получено {}",
            key_bytes.len()
        )));
    }
    let data = b64decode(token, "токен")?;
    if data.len() < 1 + 8 + 16 + 32 || (data.len() - 1 - 8 - 16 - 32) % 16 != 0 {
        return Err(RunnerError::Connection(
            "токен: битая длина (не Fernet-формат)".to_string(),
        ));
    }
    if data[0] != 0x80 {
        return Err(RunnerError::Connection(format!(
            "токен: неизвестная версия 0x{:02x}",
            data[0]
        )));
    }
    let (payload, mac) = data.split_at(data.len() - 32);
    let mut mac_calc = Hmac::<Sha256>::new_from_slice(&key_bytes[..16])
        .map_err(|e| RunnerError::Connection(format!("hmac init: {}", e)))?;
    mac_calc.update(payload);
    let expected = mac_calc.finalize().into_bytes();
    if expected.as_slice() != mac {
        return Err(RunnerError::Connection(
            "токен: HMAC не сошёлся (ключ не от этого токена или токен повреждён)".to_string(),
        ));
    }
    let iv = &payload[9..25];
    let mut ciphertext = payload[25..].to_vec();
    let plain = Decryptor::<Aes128>::new_from_slices(&key_bytes[16..32], iv)
        .map_err(|e| RunnerError::Connection(format!("aes-cbc init: {}", e)))?
        .decrypt_padded_mut::<Pkcs7>(&mut ciphertext)
        .map_err(|_| RunnerError::Connection("токен: битый PKCS7-паддинг".to_string()))?
        .to_vec();
    Ok(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// валидный ключ: 32 байта → base64url с padding (44 символа)
    fn make_key(bytes: [u8; 32]) -> String {
        URL_SAFE.encode(bytes)
    }

    /// тестовый шифратор (только для roundtrip-тестов): IV фиксированный
    fn encrypt_fernet_test(key: &str, plaintext: &[u8], iv: [u8; 16]) -> String {
        use aes::Aes128;
        use cbc::cipher::block_padding::Pkcs7;
        use cbc::cipher::{BlockEncryptMut, KeyIvInit};
        use cbc::Encryptor;
        use hmac::{Hmac, Mac};
        use sha2::Sha256;

        let key_bytes = b64decode(key, "ключ").unwrap();
        let mut buf = vec![0u8; plaintext.len() + 16];
        buf[..plaintext.len()].copy_from_slice(plaintext);
        let ct = Encryptor::<Aes128>::new_from_slices(&key_bytes[16..32], &iv)
            .unwrap()
            .encrypt_padded_mut::<Pkcs7>(&mut buf, plaintext.len())
            .unwrap()
            .to_vec();
        let mut payload = vec![0x80u8];
        payload.extend_from_slice(&[0u8; 8]); // timestamp
        payload.extend_from_slice(&iv);
        payload.extend_from_slice(&ct);
        let mut mac_calc = Hmac::<Sha256>::new_from_slice(&key_bytes[..16]).unwrap();
        mac_calc.update(&payload);
        let mut token = payload;
        token.extend_from_slice(&mac_calc.finalize().into_bytes());
        URL_SAFE.encode(token)
    }

    #[test]
    fn parse_crypto_ok() {
        let (env, token) =
            ConnectionConfig::parse_crypto_password("crypto__ENVOS_CRYPTO_01__gAAAAAtest").unwrap();
        assert_eq!(env, "ENVOS_CRYPTO_01");
        assert_eq!(token, "gAAAAAtest");
    }

    #[test]
    fn parse_crypto_rejects_plaintext() {
        assert!(ConnectionConfig::parse_crypto_password("supersecret").is_err());
        assert!(ConnectionConfig::parse_crypto_password("crypto__NOSEP").is_err());
    }

    #[test]
    fn fernet_roundtrip() {
        let key = make_key([7u8; 32]);
        let token = encrypt_fernet_test(&key, "секрет".as_bytes(), [3u8; 16]);
        let plain = decrypt_fernet(&key, &token).unwrap();
        assert_eq!(plain, "секрет".as_bytes());
    }

    #[test]
    fn fernet_unpadded_key_also_works() {
        let padded = make_key([9u8; 32]);
        let key_no_pad = padded.trim_end_matches('=').to_string();
        let token = encrypt_fernet_test(&padded, b"abc", [5u8; 16]);
        assert_eq!(decrypt_fernet(&key_no_pad, &token).unwrap(), b"abc");
    }

    #[test]
    fn fernet_wrong_key_fails() {
        let key = make_key([7u8; 32]);
        let token = encrypt_fernet_test(&key, b"secret", [4u8; 16]);
        let other = make_key([8u8; 32]);
        assert!(decrypt_fernet(&other, &token).is_err());
    }
}

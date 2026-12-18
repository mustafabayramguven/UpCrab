use crate::error::{AppError, AppResult};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
pub struct Cipher {
    key: [u8; 32],
}

impl Cipher {
    pub fn from_secret_or_file(secret_opt: Option<&str>, db_path: &Path) -> AppResult<Self> {
        let raw_secret = if let Some(s) = secret_opt.map(str::trim).filter(|s| !s.is_empty()) {
            s.as_bytes().to_vec()
        } else {
            let parent = db_path.parent().unwrap_or_else(|| Path::new("."));
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    AppError::internal(format!("Veritabanı dizini oluşturulamadı: {e}"))
                })?;
            }
            let key_file = parent.join(".secret_key");
            if key_file.exists() {
                fs::read(&key_file).map_err(|e| {
                    AppError::internal(format!("Gizli anahtar dosyası okunamadı: {e}"))
                })?
            } else {
                let mut random = [0u8; 32];
                rand::thread_rng().fill_bytes(&mut random);
                let encoded = URL_SAFE_NO_PAD.encode(random);
                fs::write(&key_file, encoded.as_bytes()).map_err(|e| {
                    AppError::internal(format!("Gizli anahtar dosyası yazılamadı: {e}"))
                })?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&key_file, fs::Permissions::from_mode(0o600));
                }
                encoded.into_bytes()
            }
        };

        let mut hasher = Sha256::new();
        hasher.update(b"sosyalpulse-v1:");
        hasher.update(&raw_secret);
        let digest = hasher.finalize();
        let mut key = [0u8; 32];
        key.copy_from_slice(&digest);
        Ok(Self { key })
    }

    #[cfg(test)]
    pub fn from_test_secret(secret: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"sosyalpulse-test:");
        hasher.update(secret.as_bytes());
        let digest = hasher.finalize();
        let mut key = [0u8; 32];
        key.copy_from_slice(&digest);
        Self { key }
    }

    pub fn encrypt(&self, plaintext: &str) -> AppResult<String> {
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|e| AppError::internal(format!("AES anahtarı başlatılamadı: {e}")))?;
        let mut nonce_bytes = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|e| AppError::internal(format!("Şifreleme hatası: {e}")))?;
        Ok(format!(
            "v1:{}:{}",
            URL_SAFE_NO_PAD.encode(nonce_bytes),
            URL_SAFE_NO_PAD.encode(ciphertext)
        ))
    }

    pub fn decrypt(&self, encoded: &str) -> AppResult<String> {
        let mut parts = encoded.split(':');
        let version = parts.next().unwrap_or("");
        let nonce_b64 = parts.next().unwrap_or("");
        let cipher_b64 = parts.next().unwrap_or("");
        if version != "v1" || nonce_b64.is_empty() || cipher_b64.is_empty() || parts.next().is_some()
        {
            return Err(AppError::internal("Şifreli veri biçimi geçersiz"));
        }

        let nonce_bytes = URL_SAFE_NO_PAD
            .decode(nonce_b64)
            .map_err(|e| AppError::internal(format!("Nonce çözülemedi: {e}")))?;
        if nonce_bytes.len() != 12 {
            return Err(AppError::internal("Nonce uzunluğu geçersiz"));
        }
        let ciphertext = URL_SAFE_NO_PAD
            .decode(cipher_b64)
            .map_err(|e| AppError::internal(format!("Şifreli metin çözülemedi: {e}")))?;

        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|e| AppError::internal(format!("AES anahtarı başlatılamadı: {e}")))?;
        let plaintext = cipher
            .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext.as_slice())
            .map_err(|_| AppError::internal("Şifre çözme başarısız oldu (anahtar uyuşmuyor olabilir)"))?;
        String::from_utf8(plaintext)
            .map_err(|e| AppError::internal(format!("UTF-8 dönüşüm hatası: {e}")))
    }

    pub fn hmac_sign(&self, payload: &str) -> String {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.key).expect("HMAC key size");
        mac.update(payload.as_bytes());
        URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
    }

    pub fn hmac_verify(&self, payload: &str, sig_b64: &str) -> bool {
        let expected = self.hmac_sign(payload);
        constant_time_eq(expected.as_bytes(), sig_b64.as_bytes())
    }
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    bool::from(a.ct_eq(b))
}

pub fn generate_pkce_pair() -> (String, String) {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let verifier = URL_SAFE_NO_PAD.encode(bytes);
    let digest = Sha256::digest(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(digest);
    (verifier, challenge)
}

pub fn generate_random_token(len_bytes: usize) -> String {
    let mut buf = vec![0u8; len_bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

pub fn mask_secret(s: &str) -> String {
    let trimmed = s.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    if chars.len() <= 8 {
        return "••••".to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{head}••••{tail}")
}

pub fn is_masked_placeholder(s: &str) -> bool {
    s.contains("••••")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_aes_and_hmac() {
        let cipher = Cipher::from_test_secret("super-secret-oracle-vps");
        let secret = "AIzaSyD-example-youtube-key-12345";
        let encrypted = cipher.encrypt(secret).unwrap();
        assert_ne!(encrypted, secret);
        assert!(encrypted.starts_with("v1:"));
        let decrypted = cipher.decrypt(&encrypted).unwrap();
        assert_eq!(decrypted, secret);

        let sig = cipher.hmac_sign("session-payload");
        assert!(cipher.hmac_verify("session-payload", &sig));
        assert!(!cipher.hmac_verify("tampered", &sig));
    }

    #[test]
    fn pkce_challenge_matches_s256() {
        let (verifier, challenge) = generate_pkce_pair();
        assert!(verifier.len() >= 43);
        let expected = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        assert_eq!(challenge, expected);
    }

    #[test]
    fn secret_masking_works() {
        assert_eq!(mask_secret("AIzaSyD123456789xQ1"), "AIza••••9xQ1");
        assert_eq!(mask_secret("short"), "••••");
        assert!(is_masked_placeholder("AIza••••9xQ1"));
    }
}

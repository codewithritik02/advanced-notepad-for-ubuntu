use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use rand::rngs::OsRng;
use rand::RngCore;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

use crate::storage::crypto::metadata::{AEAD_TAG_LEN_BYTES, DEK_LEN_BYTES, NONCE_LEN_BYTES};
use crate::storage::crypto::secret::SecretBytes;
use crate::storage::errors::CryptoError;

use zeroize::Zeroize;

pub const ENVELOPE_VERSION_V1: u8 = 0x01;
pub const MIN_ENVELOPE_LEN: usize = 1 + NONCE_LEN_BYTES + AEAD_TAG_LEN_BYTES; // 29 bytes

/// Magic header identifying chunked streaming AEAD v2 attachment envelopes.
/// Format: `[ENVELOPE_V2_MAGIC (8B)] [ChunkSize u32 LE (4B)] [BaseNonce (12B)]`
/// followed by chunks: `[CiphertextWithTagLen u32 LE (4B)] [IsFinal u8 (1B)] [Ciphertext + Tag]`
pub const ENVELOPE_V2_MAGIC: &[u8; 8] = b"PNENC2\x00\x01";
pub const ENVELOPE_V2_HEADER_LEN: usize = 8 + 4 + NONCE_LEN_BYTES; // 24 bytes
pub const STREAM_CHUNK_SIZE: usize = 64 * 1024;
const MAX_STREAM_CHUNK_SIZE: u32 = 16 * 1024 * 1024;

/// Returns true when `header` starts with the v2 streaming envelope magic bytes.
pub fn is_v2_encrypted_file_header(header: &[u8]) -> bool {
    header.len() >= ENVELOPE_V2_MAGIC.len() && &header[..ENVELOPE_V2_MAGIC.len()] == ENVELOPE_V2_MAGIC
}

/// Computes the exact on-disk byte size of a streaming v2 encrypted file for `plaintext_len` bytes.
pub fn expected_v2_encrypted_file_size(plaintext_len: u64) -> u64 {
    let chunks = if plaintext_len == 0 {
        1
    } else {
        plaintext_len.div_ceil(STREAM_CHUNK_SIZE as u64)
    };
    ENVELOPE_V2_HEADER_LEN as u64
        + chunks * (4 + 1 + AEAD_TAG_LEN_BYTES as u64)
        + plaintext_len
}

fn is_disk_full(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::StorageFull || error.raw_os_error() == Some(28)
}

fn chunk_nonce(base_nonce: &[u8; NONCE_LEN_BYTES], chunk_index: u64) -> [u8; NONCE_LEN_BYTES] {
    let mut nonce = *base_nonce;
    let idx_bytes = chunk_index.to_le_bytes();
    for i in 0..8 {
        nonce[NONCE_LEN_BYTES - 8 + i] ^= idx_bytes[i];
    }
    nonce
}

fn chunk_aad(base_aad: &[u8], chunk_index: u64, is_final: u8) -> Vec<u8> {
    let mut aad = Vec::with_capacity(base_aad.len() + 9);
    aad.extend_from_slice(base_aad);
    aad.extend_from_slice(&chunk_index.to_le_bytes());
    aad.push(is_final);
    aad
}

/// Encrypts raw byte payload with AES-256-GCM using a unique 12-byte random nonce and Associated Data (Task 4, 9).
/// Output envelope structure: `[Version (1B)] + [Nonce (12B)] + [Ciphertext (NB)] + [Auth Tag (16B)]`.
pub fn encrypt_payload(
    plaintext: &[u8],
    dek: &SecretBytes,
    associated_data: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    if dek.len() != DEK_LEN_BYTES {
        return Err(CryptoError::KeyManagement(format!(
            "Invalid DEK length for encryption: {} bytes",
            dek.len()
        )));
    }

    let mut nonce_bytes = [0u8; NONCE_LEN_BYTES];
    OsRng.fill_bytes(&mut nonce_bytes);

    let cipher_key = Key::<Aes256Gcm>::from_slice(dek.as_slice());
    let cipher = Aes256Gcm::new(cipher_key);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let payload = Payload {
        msg: plaintext,
        aad: associated_data,
    };

    let ciphertext_with_tag = cipher.encrypt(nonce, payload).map_err(|e| {
        CryptoError::EncryptionFailed(format!("AES-256-GCM encryption failed: {e}"))
    })?;

    let mut envelope = Vec::with_capacity(1 + NONCE_LEN_BYTES + ciphertext_with_tag.len());
    envelope.push(ENVELOPE_VERSION_V1);
    envelope.extend_from_slice(&nonce_bytes);
    envelope.extend_from_slice(&ciphertext_with_tag);

    Ok(envelope)
}

/// Decrypts an authenticated envelope with AES-256-GCM and verifies the 16-byte authentication tag (Task 4, 9).
/// Strictly detects bit flips, payload truncation, or tampering before returning plaintext.
pub fn decrypt_payload(
    envelope: &[u8],
    dek: &SecretBytes,
    associated_data: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    if envelope.len() < MIN_ENVELOPE_LEN {
        crate::storage::crypto::record_security_event(
            crate::storage::crypto::SecurityEventCode::DataIntegrityFailure,
            crate::storage::crypto::SecurityLogLevel::Error,
            "Ciphertext envelope is truncated",
            None,
        );
        return Err(CryptoError::TamperedOrCorrupted(format!(
            "Ciphertext envelope is truncated (length {} bytes, minimum {})",
            envelope.len(),
            MIN_ENVELOPE_LEN
        )));
    }

    let version = envelope[0];
    if version != ENVELOPE_VERSION_V1 {
        crate::storage::crypto::record_security_event(
            crate::storage::crypto::SecurityEventCode::UnsupportedVersionEncountered,
            crate::storage::crypto::SecurityLogLevel::Error,
            "Unsupported ciphertext version encountered",
            Some(&format!("version={version}")),
        );
        return Err(CryptoError::UnsupportedFormatVersion {
            version: version as u32,
            max_supported: ENVELOPE_VERSION_V1 as u32,
        });
    }

    if dek.len() != DEK_LEN_BYTES {
        return Err(CryptoError::KeyManagement(format!(
            "Invalid DEK length for decryption: {} bytes",
            dek.len()
        )));
    }

    let nonce_bytes = &envelope[1..1 + NONCE_LEN_BYTES];
    let ciphertext_with_tag = &envelope[1 + NONCE_LEN_BYTES..];

    let cipher_key = Key::<Aes256Gcm>::from_slice(dek.as_slice());
    let cipher = Aes256Gcm::new(cipher_key);
    let nonce = Nonce::from_slice(nonce_bytes);

    let payload = Payload {
        msg: ciphertext_with_tag,
        aad: associated_data,
    };

    cipher.decrypt(nonce, payload).map_err(|_| {
        crate::storage::crypto::record_security_event(
            crate::storage::crypto::SecurityEventCode::DataIntegrityFailure,
            crate::storage::crypto::SecurityLogLevel::Critical,
            "Authentication tag verification failed: payload has been modified or incorrect key was used",
            None,
        );
        CryptoError::TamperedOrCorrupted(
            "Authentication tag verification failed: payload has been modified or incorrect key was used".to_string(),
        )
    })
}

pub const ENCRYPTED_PREFIX_V1: &str = "ENC$v1$";

/// Returns true if the string begins with the canonical encrypted prefix (Task 9).
pub fn is_encrypted_string(value: &str) -> bool {
    value.starts_with(ENCRYPTED_PREFIX_V1)
}

/// Encrypts a string into a versioned, prefixed, base64-encoded authenticated ciphertext envelope.
pub fn encrypt_string(
    plaintext: &str,
    dek: &SecretBytes,
    associated_data: &[u8],
) -> Result<String, CryptoError> {
    let envelope = encrypt_payload(plaintext.as_bytes(), dek, associated_data)?;
    Ok(format!(
        "{}{}",
        ENCRYPTED_PREFIX_V1,
        BASE64_STANDARD.encode(envelope)
    ))
}

/// Decrypts a base64-encoded authenticated ciphertext envelope (with or without prefix) into a validated UTF-8 string.
pub fn decrypt_string(
    ciphertext: &str,
    dek: &SecretBytes,
    associated_data: &[u8],
) -> Result<String, CryptoError> {
    let trimmed = ciphertext.trim();
    let raw_b64 = if let Some(stripped) = trimmed.strip_prefix(ENCRYPTED_PREFIX_V1) {
        stripped
    } else {
        trimmed
    };
    let envelope = BASE64_STANDARD
        .decode(raw_b64)
        .map_err(|e| CryptoError::TamperedOrCorrupted(format!("Invalid base64 ciphertext: {e}")))?;
    let decrypted_bytes = decrypt_payload(&envelope, dek, associated_data)?;
    String::from_utf8(decrypted_bytes).map_err(|e| {
        CryptoError::TamperedOrCorrupted(format!("Decrypted plaintext is not valid UTF-8: {e}"))
    })
}

/// Encrypts an attachment file on disk using streaming chunked AES-256-GCM (v2 envelope) so peak
/// RAM stays constant (~128 KiB) regardless of file size up to `MAX_ATTACHMENT_SIZE_BYTES`.
/// Plaintext chunk buffers are zeroized immediately after encryption.
pub fn encrypt_file_to_file(
    src_path: &Path,
    dst_path: &Path,
    dek: &SecretBytes,
    associated_data: &[u8],
) -> Result<(), CryptoError> {
    if dek.len() != DEK_LEN_BYTES {
        return Err(CryptoError::KeyManagement(format!(
            "Invalid DEK length for encryption: {} bytes",
            dek.len()
        )));
    }

    let mut in_file = BufReader::new(File::open(src_path).map_err(|e| {
        CryptoError::EncryptionFailed(format!("Failed to open source file for encryption: {e}"))
    })?);

    let file_len = in_file
        .get_ref()
        .metadata()
        .map_err(|e| {
            CryptoError::EncryptionFailed(format!("Failed to read source file metadata: {e}"))
        })?
        .len();

    if file_len > crate::storage::limits::MAX_ATTACHMENT_SIZE_BYTES {
        return Err(CryptoError::EncryptionFailed(format!(
            "File size ({} bytes) exceeds maximum permitted attachment size ({} bytes)",
            file_len,
            crate::storage::limits::MAX_ATTACHMENT_SIZE_BYTES
        )));
    }

    let cipher_key = Key::<Aes256Gcm>::from_slice(dek.as_slice());
    let cipher = Aes256Gcm::new(cipher_key);
    let mut base_nonce = [0u8; NONCE_LEN_BYTES];
    OsRng.fill_bytes(&mut base_nonce);

    let write_res = (|| -> Result<(), CryptoError> {
        let mut out_file = BufWriter::new(File::create(dst_path).map_err(|e| {
            if is_disk_full(&e) {
                CryptoError::EncryptionFailed(
                    "Insufficient disk space while creating encrypted file".to_string(),
                )
            } else {
                CryptoError::EncryptionFailed(format!(
                    "Failed to create destination file for encryption: {e}"
                ))
            }
        })?);

        let map_write_err = |e: std::io::Error| {
            if is_disk_full(&e) {
                CryptoError::EncryptionFailed(
                    "Insufficient disk space while writing encrypted payload to disk".to_string(),
                )
            } else {
                CryptoError::EncryptionFailed(format!(
                    "Failed to write encrypted payload to disk: {e}"
                ))
            }
        };

        out_file.write_all(ENVELOPE_V2_MAGIC).map_err(map_write_err)?;
        out_file
            .write_all(&(STREAM_CHUNK_SIZE as u32).to_le_bytes())
            .map_err(map_write_err)?;
        out_file.write_all(&base_nonce).map_err(map_write_err)?;

        let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
        let mut next_buf = vec![0u8; STREAM_CHUNK_SIZE];
        let mut chunk_index: u64 = 0;

        let mut current_len = read_full_chunk(&mut in_file, &mut buf).map_err(|e| {
            CryptoError::EncryptionFailed(format!("Failed to read source file: {e}"))
        })?;

        loop {
            let next_len = if current_len == STREAM_CHUNK_SIZE {
                read_full_chunk(&mut in_file, &mut next_buf).map_err(|e| {
                    CryptoError::EncryptionFailed(format!("Failed to read source file: {e}"))
                })?
            } else {
                0
            };
            let is_final: u8 = if next_len == 0 { 1 } else { 0 };
            let nonce_bytes = chunk_nonce(&base_nonce, chunk_index);
            let aad = chunk_aad(associated_data, chunk_index, is_final);
            let payload = Payload {
                msg: &buf[..current_len],
                aad: &aad,
            };
            let ct = cipher
                .encrypt(Nonce::from_slice(&nonce_bytes), payload)
                .map_err(|e| {
                    CryptoError::EncryptionFailed(format!("AES-256-GCM chunk encryption failed: {e}"))
                })?;

            buf[..current_len].zeroize();

            out_file
                .write_all(&(ct.len() as u32).to_le_bytes())
                .map_err(map_write_err)?;
            out_file.write_all(&[is_final]).map_err(map_write_err)?;
            out_file.write_all(&ct).map_err(map_write_err)?;

            if is_final == 1 {
                break;
            }
            std::mem::swap(&mut buf, &mut next_buf);
            current_len = next_len;
            chunk_index += 1;
        }

        buf.zeroize();
        next_buf.zeroize();

        out_file.flush().map_err(|e| {
            if is_disk_full(&e) {
                CryptoError::EncryptionFailed(
                    "Insufficient disk space while flushing encrypted payload to disk".to_string(),
                )
            } else {
                CryptoError::EncryptionFailed(format!(
                    "Failed to flush encrypted payload to disk: {e}"
                ))
            }
        })?;

        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(dst_path);
        return Err(err);
    }

    Ok(())
}

fn read_full_chunk<R: Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

fn decrypt_v2_stream<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    dek: &SecretBytes,
    associated_data: &[u8],
    header_prefix: &[u8],
) -> Result<(), CryptoError> {
    if dek.len() != DEK_LEN_BYTES {
        return Err(CryptoError::KeyManagement(format!(
            "Invalid DEK length for decryption: {} bytes",
            dek.len()
        )));
    }
    let mut header = [0u8; ENVELOPE_V2_HEADER_LEN];
    let prefix_len = header_prefix.len().min(ENVELOPE_V2_HEADER_LEN);
    header[..prefix_len].copy_from_slice(&header_prefix[..prefix_len]);
    if prefix_len < ENVELOPE_V2_HEADER_LEN {
        reader
            .read_exact(&mut header[prefix_len..])
            .map_err(|_| CryptoError::TamperedOrCorrupted("Truncated v2 encryption header".into()))?;
    }

    if &header[..8] != ENVELOPE_V2_MAGIC {
        return Err(CryptoError::TamperedOrCorrupted(
            "Invalid v2 encryption header magic".into(),
        ));
    }
    let chunk_size = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    if chunk_size == 0 || chunk_size > MAX_STREAM_CHUNK_SIZE {
        return Err(CryptoError::TamperedOrCorrupted(format!(
            "Invalid streaming chunk size: {chunk_size}"
        )));
    }
    let mut base_nonce = [0u8; NONCE_LEN_BYTES];
    base_nonce.copy_from_slice(&header[12..24]);

    let cipher_key = Key::<Aes256Gcm>::from_slice(dek.as_slice());
    let cipher = Aes256Gcm::new(cipher_key);
    let max_ct_len = chunk_size as usize + AEAD_TAG_LEN_BYTES;
    let mut chunk_index: u64 = 0;
    let mut total_written: u64 = 0;
    let mut saw_final = false;

    let mut len_buf = [0u8; 4];
    let mut final_flag = [0u8; 1];

    loop {
        let first_byte = loop {
            match reader.read(&mut len_buf[..1]) {
                Ok(n) => break n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    return Err(CryptoError::DecryptionFailed(format!(
                        "Failed to read encrypted chunk header: {e}"
                    )));
                }
            }
        };
        match first_byte {
            0 => break,
            1 => {
                reader.read_exact(&mut len_buf[1..]).map_err(|_| {
                    CryptoError::TamperedOrCorrupted("Truncated chunk length header".into())
                })?;
            }
            _ => unreachable!(),
        }
        if saw_final {
            return Err(CryptoError::TamperedOrCorrupted(
                "Unexpected trailing data after final encrypted chunk".into(),
            ));
        }
        reader
            .read_exact(&mut final_flag)
            .map_err(|_| CryptoError::TamperedOrCorrupted("Truncated chunk final flag".into()))?;
        let is_final = final_flag[0];
        if is_final > 1 {
            return Err(CryptoError::TamperedOrCorrupted(
                "Invalid chunk final flag".into(),
            ));
        }
        let ct_len = u32::from_le_bytes(len_buf) as usize;
        if ct_len < AEAD_TAG_LEN_BYTES || ct_len > max_ct_len {
            return Err(CryptoError::TamperedOrCorrupted(
                "Encrypted chunk length out of bounds".into(),
            ));
        }
        let mut ct = vec![0u8; ct_len];
        reader
            .read_exact(&mut ct)
            .map_err(|_| CryptoError::TamperedOrCorrupted("Truncated encrypted chunk body".into()))?;

        let nonce_bytes = chunk_nonce(&base_nonce, chunk_index);
        let aad = chunk_aad(associated_data, chunk_index, is_final);
        let payload = Payload {
            msg: &ct,
            aad: &aad,
        };
        let mut plaintext = cipher
            .decrypt(Nonce::from_slice(&nonce_bytes), payload)
            .map_err(|_| {
                crate::storage::crypto::record_security_event(
                    crate::storage::crypto::SecurityEventCode::DataIntegrityFailure,
                    crate::storage::crypto::SecurityLogLevel::Critical,
                    "Authentication tag verification failed for streaming attachment chunk",
                    None,
                );
                CryptoError::TamperedOrCorrupted(
                    "Authentication tag verification failed: payload has been modified or incorrect key was used".to_string(),
                )
            })?;

        total_written += plaintext.len() as u64;
        if total_written > crate::storage::limits::MAX_ATTACHMENT_SIZE_BYTES {
            plaintext.zeroize();
            return Err(CryptoError::DecryptionFailed(
                "Decrypted attachment exceeds maximum permitted size".into(),
            ));
        }

        let write_err = writer.write_all(&plaintext).err();
        plaintext.zeroize();
        if let Some(e) = write_err {
            return Err(if is_disk_full(&e) {
                CryptoError::DecryptionFailed(
                    "Insufficient disk space while writing decrypted payload".to_string(),
                )
            } else {
                CryptoError::DecryptionFailed(format!("Failed to write decrypted payload: {e}"))
            });
        }

        if is_final == 1 {
            saw_final = true;
        }
        chunk_index += 1;
    }

    if !saw_final {
        return Err(CryptoError::TamperedOrCorrupted(
            "Encrypted stream ended before final chunk (truncated)".into(),
        ));
    }

    Ok(())
}

/// Decrypts an encrypted attachment file entirely in memory, supporting both streaming v2 and
/// legacy v1 envelopes so plaintext never touches disk (used for in-app image previews).
pub fn decrypt_file_to_vec(
    src_path: &Path,
    dek: &SecretBytes,
    associated_data: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    let mut file = BufReader::new(File::open(src_path).map_err(|e| {
        CryptoError::DecryptionFailed(format!("Failed to open encrypted file for decryption: {e}"))
    })?);

    let file_len = file
        .get_ref()
        .metadata()
        .map_err(|e| {
            CryptoError::DecryptionFailed(format!("Failed to read encrypted file metadata: {e}"))
        })?
        .len();
    if file_len > crate::storage::limits::MAX_ATTACHMENT_SIZE_BYTES + 1024 * 1024 {
        return Err(CryptoError::DecryptionFailed(format!(
            "Encrypted file size ({file_len} bytes) exceeds maximum permitted attachment size"
        )));
    }

    let mut prefix = [0u8; 8];
    let n = read_full_chunk(&mut file, &mut prefix).map_err(|e| {
        CryptoError::DecryptionFailed(format!("Failed to read encrypted file: {e}"))
    })?;

    if n == 8 && is_v2_encrypted_file_header(&prefix) {
        let mut out = Vec::new();
        decrypt_v2_stream(&mut file, &mut out, dek, associated_data, &prefix)?;
        return Ok(out);
    }

    let mut envelope = Vec::with_capacity(file_len as usize);
    envelope.extend_from_slice(&prefix[..n]);
    file.read_to_end(&mut envelope).map_err(|e| {
        CryptoError::DecryptionFailed(format!("Failed to read encrypted file: {e}"))
    })?;

    decrypt_payload(&envelope, dek, associated_data)
}

/// Decrypts an attachment file on disk directly into a staging destination, supporting both
/// streaming v2 (constant RAM) and legacy v1 envelopes.
pub fn decrypt_file_to_file(
    src_path: &Path,
    dst_path: &Path,
    dek: &SecretBytes,
    associated_data: &[u8],
) -> Result<(), CryptoError> {
    let mut in_file = BufReader::new(File::open(src_path).map_err(|e| {
        CryptoError::DecryptionFailed(format!("Failed to open encrypted file for decryption: {e}"))
    })?);

    let file_len = in_file
        .get_ref()
        .metadata()
        .map_err(|e| {
            CryptoError::DecryptionFailed(format!("Failed to read encrypted file metadata: {e}"))
        })?
        .len();

    if file_len > crate::storage::limits::MAX_ATTACHMENT_SIZE_BYTES + 1024 * 1024 {
        return Err(CryptoError::DecryptionFailed(format!(
            "Encrypted file size ({file_len} bytes) exceeds maximum permitted attachment size"
        )));
    }

    let mut prefix = [0u8; 8];
    let n = read_full_chunk(&mut in_file, &mut prefix).map_err(|e| {
        CryptoError::DecryptionFailed(format!("Failed to read encrypted file: {e}"))
    })?;

    let write_res = (|| -> Result<(), CryptoError> {
        let mut out_file = BufWriter::new(File::create(dst_path).map_err(|e| {
            if is_disk_full(&e) {
                CryptoError::DecryptionFailed(
                    "Insufficient disk space while creating decrypted file".to_string(),
                )
            } else {
                CryptoError::DecryptionFailed(format!(
                    "Failed to create destination file for decryption: {e}"
                ))
            }
        })?);

        if n == 8 && is_v2_encrypted_file_header(&prefix) {
            decrypt_v2_stream(&mut in_file, &mut out_file, dek, associated_data, &prefix)?;
        } else {
            let mut envelope = Vec::with_capacity(file_len as usize);
            envelope.extend_from_slice(&prefix[..n]);
            in_file.read_to_end(&mut envelope).map_err(|e| {
                CryptoError::DecryptionFailed(format!("Failed to read encrypted file: {e}"))
            })?;
            let mut plaintext = decrypt_payload(&envelope, dek, associated_data)?;
            let err = out_file.write_all(&plaintext).err();
            plaintext.zeroize();
            if let Some(e) = err {
                return Err(if is_disk_full(&e) {
                    CryptoError::DecryptionFailed(
                        "Insufficient disk space while writing decrypted payload".to_string(),
                    )
                } else {
                    CryptoError::DecryptionFailed(format!("Failed to write decrypted payload: {e}"))
                });
            }
        }

        out_file.flush().map_err(|e| {
            if is_disk_full(&e) {
                CryptoError::DecryptionFailed(
                    "Insufficient disk space while flushing decrypted payload".to_string(),
                )
            } else {
                CryptoError::DecryptionFailed(format!("Failed to flush decrypted payload: {e}"))
            }
        })?;

        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(dst_path);
        return Err(err);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::crypto::kdf::generate_dek;

    #[test]
    fn test_payload_encryption_and_decryption_roundtrip() {
        let dek = generate_dek();
        let message = b"Confidential Personal Notepad Data 12345! \xf0\x9f\x94\x92";
        let ad = b"note:12345:body";

        let envelope = encrypt_payload(message, &dek, ad).expect("Encryption should succeed");
        assert!(envelope.len() > message.len());
        assert_eq!(envelope[0], ENVELOPE_VERSION_V1);

        // Decrypt with correct key & AD
        let decrypted = decrypt_payload(&envelope, &dek, ad).expect("Decryption should succeed");
        assert_eq!(message, decrypted.as_slice());

        // Decrypt with mismatching Associated Data -> MUST fail
        let wrong_ad_res = decrypt_payload(&envelope, &dek, b"note:99999:body");
        assert!(wrong_ad_res.is_err());

        // Decrypt with wrong key -> MUST fail
        let wrong_dek = generate_dek();
        let wrong_key_res = decrypt_payload(&envelope, &wrong_dek, ad);
        assert!(wrong_key_res.is_err());

        // Tampered ciphertext -> MUST fail
        let mut tampered = envelope.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        let tampered_res = decrypt_payload(&tampered, &dek, ad);
        assert!(tampered_res.is_err());
    }

    #[test]
    fn test_string_encryption_roundtrip() {
        let dek = generate_dek();
        let text = "आज की मीटिंग के नोट्स 📝 Hello World!";
        let ad = b"note:abc:title";

        let encrypted_b64 =
            encrypt_string(text, &dek, ad).expect("String encryption should succeed");
        assert_ne!(text, encrypted_b64);

        let decrypted =
            decrypt_string(&encrypted_b64, &dek, ad).expect("String decryption should succeed");
        assert_eq!(text, decrypted);
    }

    #[test]
    fn test_streaming_v2_multichunk_empty_tamper_and_legacy_v1_compat() {
        let temp_dir =
            std::env::temp_dir().join(format!("pn_test_stream_v2_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();
        let dek = generate_dek();
        let aad = b"attachments:n1:file.bin";

        // 1. Multi-chunk round-trip (2.5 chunks = 160 KiB)
        let data: Vec<u8> = (0..(STREAM_CHUNK_SIZE * 2 + 32_768))
            .map(|i| (i % 251) as u8)
            .collect();
        let src = temp_dir.join("src.bin");
        let enc = temp_dir.join("enc.bin");
        let dec = temp_dir.join("dec.bin");
        fs::write(&src, &data).unwrap();
        encrypt_file_to_file(&src, &enc, &dek, aad).unwrap();

        let enc_bytes = fs::read(&enc).unwrap();
        assert!(is_v2_encrypted_file_header(&enc_bytes));

        decrypt_file_to_file(&enc, &dec, &dek, aad).unwrap();
        assert_eq!(fs::read(&dec).unwrap(), data);
        assert_eq!(decrypt_file_to_vec(&enc, &dek, aad).unwrap(), data);

        // 2. Empty file round-trip
        let empty_src = temp_dir.join("empty.bin");
        let empty_enc = temp_dir.join("empty.enc");
        fs::write(&empty_src, b"").unwrap();
        encrypt_file_to_file(&empty_src, &empty_enc, &dek, aad).unwrap();
        assert_eq!(decrypt_file_to_vec(&empty_enc, &dek, aad).unwrap(), b"");

        // 3. Bit-flip tamper rejected
        let mut tampered = enc_bytes.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        let tamper_path = temp_dir.join("tamper.enc");
        fs::write(&tamper_path, &tampered).unwrap();
        assert!(decrypt_file_to_vec(&tamper_path, &dek, aad).is_err());

        // 4. Truncation (missing final chunk) rejected
        let trunc_path = temp_dir.join("trunc.enc");
        fs::write(&trunc_path, &enc_bytes[..enc_bytes.len() / 2]).unwrap();
        assert!(decrypt_file_to_vec(&trunc_path, &dek, aad).is_err());

        // 5. Trailing garbage rejected
        let mut trailing = enc_bytes.clone();
        trailing.extend_from_slice(b"junk");
        let trail_path = temp_dir.join("trail.enc");
        fs::write(&trail_path, &trailing).unwrap();
        assert!(decrypt_file_to_vec(&trail_path, &dek, aad).is_err());

        // 6. Legacy v1 file envelope remains readable
        let v1_bytes = encrypt_payload(b"legacy attachment bytes", &dek, aad).unwrap();
        let v1_path = temp_dir.join("legacy.enc");
        let v1_dec = temp_dir.join("legacy.dec");
        fs::write(&v1_path, &v1_bytes).unwrap();
        assert_eq!(
            decrypt_file_to_vec(&v1_path, &dek, aad).unwrap(),
            b"legacy attachment bytes"
        );
        decrypt_file_to_file(&v1_path, &v1_dec, &dek, aad).unwrap();
        assert_eq!(fs::read(&v1_dec).unwrap(), b"legacy attachment bytes");

        let _ = fs::remove_dir_all(&temp_dir);
    }
}

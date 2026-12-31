use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::storage::crypto::{
    ChangePasswordDto, CryptoSession, EncryptedSearchCache, SetupEncryptionDto, UnlockDto,
};
use crate::storage::{Database, StoragePaths};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptionStatusDto {
    pub enabled: bool,
    pub is_locked: bool,
    pub algorithm: Option<String>,
    pub kdf_algorithm: Option<String>,
    pub format_version: Option<u32>,
    pub created_at: Option<String>,
    pub migration_status: Option<String>,
    pub is_interrupted: bool,
    pub recovery_checkpoint_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptionSetupResult {
    pub success: bool,
    pub format_version: u32,
    pub algorithm: String,
    pub message: String,
}

#[tauri::command]
pub fn get_encryption_status(
    paths: State<'_, StoragePaths>,
    session: State<'_, CryptoSession>,
) -> Result<EncryptionStatusDto, String> {
    let enabled = session.is_encryption_enabled();
    let is_locked = session.is_locked();
    let is_interrupted = session.is_interrupted();
    let migration_status = session.get_migration_status().map(|s| format!("{:?}", s));

    let recovery_checkpoint_path = if is_interrupted {
        crate::storage::crypto::MigrationService::read_transition_marker(&paths)
            .ok()
            .flatten()
            .map(|m| m.checkpoint_path)
            .or_else(|| {
                crate::storage::services::RestoreService::list_recovery_checkpoints(&paths)
                    .ok()
                    .and_then(|list| list.into_iter().next().map(|c| c.file_path))
            })
    } else {
        None
    };

    Ok(EncryptionStatusDto {
        enabled,
        is_locked,
        algorithm: if enabled {
            Some("AES-256-GCM".to_string())
        } else {
            None
        },
        kdf_algorithm: if enabled {
            Some("argon2id".to_string())
        } else {
            None
        },
        format_version: if enabled { Some(1) } else { None },
        created_at: None,
        migration_status,
        is_interrupted,
        recovery_checkpoint_path,
    })
}

#[tauri::command]
pub async fn setup_encryption(
    app: AppHandle,
    dto: SetupEncryptionDto,
) -> Result<EncryptionSetupResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        let session = app.state::<CryptoSession>();
        let conn = db.conn.lock().map_err(|e| e.to_string())?;

        let meta = session
            .setup_encryption(&conn, &paths, dto)
            .map_err(|e| e.user_friendly_message())?;

        Ok(EncryptionSetupResult {
            success: true,
            format_version: meta.format_version,
            algorithm: meta.cipher_algorithm,
            message: "Encryption has been successfully enabled. A verified pre-migration backup checkpoint was saved."
                .to_string(),
        })
    })
    .await
    .map_err(|e| format!("Encryption setup task failed: {e}"))?
}

#[tauri::command]
pub async fn unlock_application(app: AppHandle, dto: UnlockDto) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let session = app.state::<CryptoSession>();
        session
            .unlock(dto)
            .map(|_| true)
            .map_err(|e| e.user_friendly_message())
    })
    .await
    .map_err(|e| format!("Unlock task failed: {e}"))?
}

#[tauri::command]
pub fn lock_application(
    paths: State<'_, StoragePaths>,
    session: State<'_, CryptoSession>,
    search_cache: State<'_, EncryptedSearchCache>,
) -> Result<bool, String> {
    search_cache.clear();
    session.lock();
    let storage = crate::storage::attachment_storage::AttachmentStorage::new((*paths).clone());
    let _ = storage.cleanup_decrypted_attachments();
    Ok(true)
}

#[tauri::command]
pub async fn change_encryption_password(
    app: AppHandle,
    dto: ChangePasswordDto,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app.state::<Database>();
        let session = app.state::<CryptoSession>();
        let conn = db.conn.lock().map_err(|e| e.to_string())?;

        session
            .change_password(&conn, dto)
            .map(|_| true)
            .map_err(|e| e.user_friendly_message())
    })
    .await
    .map_err(|e| format!("Password change task failed: {e}"))?
}

#[tauri::command]
pub async fn rollback_interrupted_migration(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        let session = app.state::<CryptoSession>();
        let mut conn = db.conn.lock().map_err(|e| e.to_string())?;
        let res = session
            .rollback_interrupted_migration(&mut conn, &paths)
            .map_err(|e| e.user_friendly_message())?;
        app.state::<EncryptedSearchCache>().clear();
        Ok(res)
    })
    .await
    .map_err(|e| format!("Migration rollback task failed: {e}"))?
}

#[tauri::command]
pub async fn resume_interrupted_migration(app: AppHandle, dto: UnlockDto) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        let session = app.state::<CryptoSession>();
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        session
            .resume_interrupted_migration(&conn, &paths, &dto.password)
            .map(|_| true)
            .map_err(|e| e.user_friendly_message())
    })
    .await
    .map_err(|e| format!("Migration resume task failed: {e}"))?
}

#[tauri::command]
pub async fn disable_encryption(app: AppHandle, dto: UnlockDto) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app.state::<Database>();
        let paths = app.state::<StoragePaths>();
        let session = app.state::<CryptoSession>();
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        session
            .disable_encryption(&conn, &paths, &dto.password)
            .map(|_| {
                app.state::<EncryptedSearchCache>().clear();
                true
            })
            .map_err(|e| e.user_friendly_message())
    })
    .await
    .map_err(|e| format!("Disable encryption task failed: {e}"))?
}

#[tauri::command]
pub fn get_security_diagnostics(
    limit: Option<usize>,
) -> Result<Vec<crate::storage::crypto::SecurityLogEntry>, String> {
    Ok(crate::storage::crypto::get_security_audit_log(
        limit.unwrap_or(50),
    ))
}

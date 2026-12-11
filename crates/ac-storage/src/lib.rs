//! `ac-storage`: Portable layout, atomic writes, backups, config validation,
//! encrypted import/export, and opt-in diagnostics.

pub mod atomic;
pub mod backup;
pub mod config;
pub mod crypto;
pub mod diagnostics;
pub mod error;
pub mod portable;
pub mod shortcuts;
pub mod transfer;

pub use atomic::{atomic_write, read_bounded};
pub use backup::{BackupManager, BackupManifest};
pub use config::{
    is_valid_exe_name, AppCompatMode, AppConfig, IntegrationsConfig, LearningConfig,
    ResourceConfig, ThemeMode, TrayLeftClickAction, UpdateConfig, CURRENT_CONFIG_SCHEMA,
};
pub use crypto::{decrypt_export, encrypt_export, EncryptedEnvelope, KdfParams};
pub use diagnostics::{DiagnosticCategory, DiagnosticEvent, DiagnosticSeverity, DiagnosticsLog};
pub use error::{StorageError, StorageResult};
pub use portable::{safe_join, PortablePaths};
pub use transfer::{
    preview_import, read_export_file, write_export_file, ExportBundle, ExportScope, ImportPreview,
};

#[cfg(test)]
mod tests {
    use super::*;
    use ac_core::CorrectionRule;
    use tempfile::tempdir;

    #[test]
    fn path_traversal_and_reserved_names_rejected() {
        let base = std::path::Path::new("/tmp/portable_root");
        for bad in [
            "../escape.json",
            "a/../../escape.json",
            "/etc/passwd",
            r"C:\Windows\System32\cmd.exe",
            r"\\server\share\file",
            "CON.json",
            "nul",
            "sub/COM1.txt",
            "bad\0name",
        ] {
            assert!(
                safe_join(base, bad).is_err(),
                "Should reject unsafe path: {}",
                bad
            );
        }
        assert!(safe_join(base, "Config/settings.json").is_ok());
    }

    #[test]
    fn atomic_write_and_config_roundtrip() {
        let dir = tempdir().expect("tempdir");
        let paths = PortablePaths::from_root(dir.path());
        paths.ensure_initialized().expect("init");

        let mut cfg = AppConfig::default();
        cfg.engine.suggestions_enabled = true;
        cfg.save_to_path(&paths.settings_file()).expect("save");

        let loaded = AppConfig::load_from_path(&paths.settings_file()).expect("load");
        assert_eq!(cfg, loaded);
    }

    #[test]
    fn encrypted_export_roundtrip_and_tamper_detection() {
        let payload = b"{\"test\":true}";
        let kdf = KdfParams {
            algorithm: "argon2id".into(),
            m_cost_kib: 8_192, // fast lower-bound for unit test
            t_cost: 1,
            p_cost: 1,
        };
        let mut env =
            encrypt_export(payload, "correct-horse-battery-staple", kdf).expect("encrypt");
        let dec = decrypt_export(&env, "correct-horse-battery-staple").expect("decrypt");
        assert_eq!(dec, payload);

        // Wrong password fails cleanly
        assert!(decrypt_export(&env, "wrong-password").is_err());

        // Header tamper fails AEAD authentication
        env.kdf.t_cost = 2;
        assert!(decrypt_export(&env, "correct-horse-battery-staple").is_err());
    }

    #[test]
    fn excessive_kdf_parameters_rejected_before_hashing() {
        let env = EncryptedEnvelope {
            magic: crypto::ENVELOPE_MAGIC.into(),
            version: crypto::ENVELOPE_VERSION,
            cipher: "chacha20-poly1305".into(),
            kdf: KdfParams {
                algorithm: "argon2id".into(),
                m_cost_kib: 999_999_999, // DoS attempt
                t_cost: 999,
                p_cost: 1,
            },
            salt_b64: "AAAAAAAAAAAAAAAAAAAAAA==".into(),
            nonce_b64: "AAAAAAAAAAAAAAAA".into(),
            ciphertext_b64: "AAAA".into(),
        };
        assert!(decrypt_export(&env, "pw").is_err());
    }

    #[test]
    fn backup_rotation_and_restore_work() {
        let dir = tempdir().expect("tempdir");
        let paths = PortablePaths::from_root(dir.path());
        paths.ensure_initialized().expect("init");

        let mut cfg = AppConfig::default();
        cfg.general.enabled = true;
        cfg.save_to_path(&paths.settings_file()).expect("save1");

        let bm = BackupManager::new(paths.clone(), 2);
        let b1 = bm.create_backup("first", false).expect("b1");

        cfg.general.enabled = false;
        cfg.save_to_path(&paths.settings_file()).expect("save2");
        let _b2 = bm.create_backup("second", false).expect("b2");
        let _b3 = bm.create_backup("third", false).expect("b3");

        // Rotation keeps at most 2 auto backups
        let list = bm.list_backups().expect("list");
        assert!(list.len() <= 2);

        // Manual backup is preserved and restorable
        let m1 = bm.create_backup("manual_checkpoint", true).expect("m1");
        cfg.general.enabled = true;
        cfg.save_to_path(&paths.settings_file()).expect("save3");
        bm.restore_backup(&m1.id).expect("restore");
        let restored = AppConfig::load_from_path(&paths.settings_file()).expect("reload");
        assert!(!restored.general.enabled);
        let _ = b1;
    }

    #[test]
    fn diagnostics_disabled_by_default_records_nothing() {
        let mut log = DiagnosticsLog::new(false, 100);
        log.record(
            DiagnosticSeverity::Error,
            DiagnosticCategory::Config,
            "E01",
            "test",
        );
        assert!(log.query(None).is_empty());

        log.set_enabled(true);
        log.record(
            DiagnosticSeverity::Warn,
            DiagnosticCategory::Config,
            "W01",
            "test",
        );
        assert_eq!(log.query(None).len(), 1);
    }

    #[test]
    fn import_preview_detects_conflicts_without_mutating() {
        let current = ac_core::build_default_dictionary();
        let incoming = ExportBundle {
            schema_version: CURRENT_CONFIG_SCHEMA,
            scope: ExportScope::default(),
            settings: None,
            user_words: vec!["customword".into()],
            user_rules: vec![
                CorrectionRule::new("r1", "xyz", "abc"),
                CorrectionRule::new("r2", "xyz", "def"),
            ],
            app_rules: vec![],
            user_exceptions: vec!["myexc".into()],
        };
        let preview = preview_import(&incoming, &current);
        assert_eq!(preview.new_words_count, 1);
        assert!(preview.conflict_report.has_errors());
        assert!(!current.is_user_accepted("customword"));
    }
}

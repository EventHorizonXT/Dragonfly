//! Typed player settings. Keep the existing keys and JSON representation so
//! queued UI writes and older installations share a single storage format.

use core_model::{AppError, DanmakuSettings, SubtitleStyleConfig};

use crate::Storage;

pub const KV_SUBTITLE_STYLE: &str = "player_subtitle_style";
pub const KV_DANMAKU_SETTINGS: &str = "player_danmaku_settings";

/// Encode for the caller's ordered preference-write queue.
pub fn encode_subtitle_style(style: &SubtitleStyleConfig) -> Result<String, AppError> {
    serde_json::to_string(style)
        .map_err(|_| AppError::Storage("Failed to encode subtitle style".into()))
}

/// Encode for the caller's ordered preference-write queue.
pub fn encode_danmaku_settings(settings: &DanmakuSettings) -> Result<String, AppError> {
    if ![
        settings.opacity,
        settings.font_scale,
        settings.area_fraction,
        settings.speed_scale,
    ]
    .into_iter()
    .all(f32::is_finite)
    {
        return Err(AppError::Storage("Invalid danmaku setting".into()));
    }
    serde_json::to_string(settings)
        .map_err(|_| AppError::Storage("Failed to encode danmaku settings".into()))
}

impl Storage {
    /// Missing or malformed preferences fall back to the model defaults.
    pub async fn load_subtitle_style(&self) -> Result<SubtitleStyleConfig, AppError> {
        self.load_player_setting(KV_SUBTITLE_STYLE).await
    }

    pub async fn load_danmaku_settings(&self) -> Result<DanmakuSettings, AppError> {
        self.load_player_setting(KV_DANMAKU_SETTINGS).await
    }

    async fn load_player_setting<T: serde::de::DeserializeOwned + Default>(
        &self,
        key: &str,
    ) -> Result<T, AppError> {
        Ok(self
            .get_kv(key)
            .await?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn player_settings_preserve_existing_json_and_default_missing_fields() {
        let db = Storage::open_in_memory().unwrap();
        assert_eq!(
            db.load_subtitle_style().await.unwrap(),
            SubtitleStyleConfig::default()
        );
        db.set_kv(
            "player_subtitle_style",
            r#"{"bold":false,"offset_ms":-1250}"#,
        )
        .await
        .unwrap();
        let style = SubtitleStyleConfig {
            bold: false,
            offset_ms: -1250,
            ..Default::default()
        };
        assert_eq!(db.load_subtitle_style().await.unwrap(), style);
        let settings = DanmakuSettings {
            enabled: false,
            opacity: 0.45,
            ..Default::default()
        };
        db.set_kv(KV_SUBTITLE_STYLE, encode_subtitle_style(&style).unwrap())
            .await
            .unwrap();
        db.set_kv(
            "player_danmaku_settings",
            encode_danmaku_settings(&settings).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(db.load_subtitle_style().await.unwrap(), style);
        assert_eq!(db.load_danmaku_settings().await.unwrap(), settings);
        db.set_kv(KV_DANMAKU_SETTINGS, "{").await.unwrap();
        assert_eq!(
            db.load_danmaku_settings().await.unwrap(),
            DanmakuSettings::default()
        );
        assert!(encode_danmaku_settings(&DanmakuSettings {
            opacity: f32::NAN,
            ..settings
        })
        .is_err());
    }
}

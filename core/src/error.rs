//! Erreurs internes du cœur et erreur exposée à Kotlin.

/// Internal error. Messages are translated (`crate::i18n`) because they may
/// be shown as-is in the user interface.
#[derive(Debug)]
pub enum CoreError {
    NotFound(String),
    Unsupported(String),
    Ffmpeg { context: String, message: String },
    MediaCodec(String),
    Output(String),
    Database(rusqlite::Error),
    Io(std::io::Error),
    Metadata(String),
    Image(String),
    Invalid(String),
    EngineStopped,
}

impl std::fmt::Display for CoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::i18n::tf;
        let s = match self {
            CoreError::NotFound(x) => tf("err_not_found", &[x]),
            CoreError::Unsupported(x) => tf("err_unsupported", &[x]),
            CoreError::Ffmpeg { context, message } => tf("err_ffmpeg", &[context, message]),
            CoreError::MediaCodec(x) => tf("err_mediacodec", &[x]),
            CoreError::Output(x) => tf("err_output", &[x]),
            CoreError::Database(e) => tf("err_database", &[e]),
            CoreError::Io(e) => tf("err_io", &[e]),
            CoreError::Metadata(x) => tf("err_metadata", &[x]),
            CoreError::Image(x) => tf("err_image", &[x]),
            CoreError::Invalid(x) => tf("err_invalid", &[x]),
            CoreError::EngineStopped => crate::i18n::t("err_engine_stopped").to_string(),
        };
        f.write_str(&s)
    }
}

impl std::error::Error for CoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CoreError::Database(e) => Some(e),
            CoreError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for CoreError {
    fn from(e: rusqlite::Error) -> Self {
        CoreError::Database(e)
    }
}

impl From<std::io::Error> for CoreError {
    fn from(e: std::io::Error) -> Self {
        CoreError::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;

impl From<lofty::error::LoftyError> for CoreError {
    fn from(e: lofty::error::LoftyError) -> Self {
        CoreError::Metadata(e.to_string())
    }
}

impl From<image::ImageError> for CoreError {
    fn from(e: image::ImageError) -> Self {
        CoreError::Image(e.to_string())
    }
}

/// Erreur traversant la frontière FFI (devient `EngineException` en Kotlin).
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum EngineError {
    #[error("{details}")]
    Failure { details: String },
}

impl From<CoreError> for EngineError {
    fn from(e: CoreError) -> Self {
        EngineError::Failure {
            details: e.to_string(),
        }
    }
}

impl From<rusqlite::Error> for EngineError {
    fn from(e: rusqlite::Error) -> Self {
        CoreError::from(e).into()
    }
}

impl From<std::io::Error> for EngineError {
    fn from(e: std::io::Error) -> Self {
        CoreError::from(e).into()
    }
}

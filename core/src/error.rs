//! Erreurs internes du cœur et erreur exposée à Kotlin.

/// Erreur interne. Les messages sont rédigés en français car ils peuvent être
/// affichés tels quels dans l'interface.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("Fichier introuvable : {0}")]
    NotFound(String),
    #[error("Format audio non pris en charge : {0}")]
    Unsupported(String),
    #[error("Erreur FFmpeg ({context}) : {message}")]
    Ffmpeg { context: String, message: String },
    #[error("Erreur du décodeur matériel : {0}")]
    MediaCodec(String),
    #[error("Erreur de sortie audio : {0}")]
    Output(String),
    #[error("Erreur de base de données : {0}")]
    Database(#[from] rusqlite::Error),
    #[error("Erreur d'entrée/sortie : {0}")]
    Io(#[from] std::io::Error),
    #[error("Métadonnées illisibles : {0}")]
    Metadata(String),
    #[error("Image illisible : {0}")]
    Image(String),
    #[error("Paramètre invalide : {0}")]
    Invalid(String),
    #[error("Le moteur de lecture est arrêté")]
    EngineStopped,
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

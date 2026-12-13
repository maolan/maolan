use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportBitDepth {
    Int16,
    Int24,
    Int32,
    Float32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Wav,
    Flac,
    Mp3,
    Ogg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportNormalizeMode {
    Peak,
    Loudness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportRenderMode {
    Mixdown,
    StemsPostFader,
    StemsPreFader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportRange {
    Session,
    Loop,
    Punch,
    All,
}

impl fmt::Display for ExportNormalizeMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportNormalizeMode::Peak => write!(f, "Peak"),
            ExportNormalizeMode::Loudness => write!(f, "Loudness"),
        }
    }
}

impl fmt::Display for ExportFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportFormat::Wav => write!(f, "WAV"),
            ExportFormat::Flac => write!(f, "FLAC"),
            ExportFormat::Mp3 => write!(f, "MP3"),
            ExportFormat::Ogg => write!(f, "OGG"),
        }
    }
}

impl fmt::Display for ExportRenderMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportRenderMode::Mixdown => write!(f, "Mixdown"),
            ExportRenderMode::StemsPostFader => write!(f, "Stems (Post-Fader)"),
            ExportRenderMode::StemsPreFader => write!(f, "Stems (Pre-Fader)"),
        }
    }
}

impl fmt::Display for ExportRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportRange::Session => write!(f, "Session"),
            ExportRange::Loop => write!(f, "Loop"),
            ExportRange::Punch => write!(f, "Punch"),
            ExportRange::All => write!(f, "All"),
        }
    }
}

impl fmt::Display for ExportBitDepth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportBitDepth::Int16 => write!(f, "16-bit PCM"),
            ExportBitDepth::Int24 => write!(f, "24-bit PCM"),
            ExportBitDepth::Int32 => write!(f, "32-bit PCM"),
            ExportBitDepth::Float32 => write!(f, "32-bit float"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportDither {
    None,
    Rectangular,
    Triangular,
}

impl fmt::Display for ExportDither {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportDither::None => write!(f, "None"),
            ExportDither::Rectangular => write!(f, "Rectangular"),
            ExportDither::Triangular => write!(f, "Triangular"),
        }
    }
}

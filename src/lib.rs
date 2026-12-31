#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

#[cfg(any(
    feature = "assessment-json",
    all(target_arch = "wasm32", target_os = "unknown")
))]
pub mod assessment;
pub mod calibration;
mod certificate;
pub mod decision;
pub mod dsi;
pub mod gum;
pub mod model;
pub mod monte_carlo;
mod reading;
mod reading_cbor;
pub mod schema;
pub mod schematron;
pub mod signatures;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod wasm;

pub use certificate::{DigitalCalibrationCertificate, Limits, SCHEMA_VERSION};
pub use metrological_cbor::{Decimal, Distribution, Measurement, Uncertainty};
pub use model::{mcbor, Certificate, Document};
pub use reading::Real;

/// Parse finite decimal text including a leading decimal point, without a float conversion.
pub fn parse_decimal(value: &str) -> Result<Decimal> {
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    if unsigned.starts_with('.') {
        let sign = &value[..value.len() - unsigned.len()];
        return Ok(Decimal::parse(&format!("{sign}0{unsigned}"))?);
    }
    // D-SI also permits a decimal point without fractional digits.
    if let Some((whole, rest)) = unsigned.split_once('.') {
        if !whole.is_empty()
            && whole.bytes().all(|c| c.is_ascii_digit())
            && (rest.is_empty() || rest.starts_with(['e', 'E']))
        {
            return Ok(Decimal::parse(&value.replacen('.', "", 1))?);
        }
    }
    Ok(Decimal::parse(value)?)
}

/// Errors distinguish malformed input from a feature outside the supported profile.
#[derive(Debug)]
pub enum Error {
    /// XML syntax, including prohibited DTDs or excessive node counts.
    Xml(roxmltree::Error),
    /// Schema compilation or validation failed.
    Schema(String),
    /// Malformed certificate or measurement.
    Invalid(&'static str),
    /// Validity cannot be inferred for an unsupported feature.
    Unsupported(&'static str),
    /// Configured or arithmetic resource bound exceeded.
    Limit(&'static str),
    /// Exact decimal, measurement or binary encoding error.
    Metrology(metrological_cbor::Error),
}

/// Result type for the DCC library.
pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Xml(e) => write!(f, "XML: {e}"),
            Self::Schema(s) => write!(f, "XSD: {s}"),
            Self::Invalid(s) => write!(f, "Invalid {s}"),
            Self::Unsupported(s) => write!(f, "Unsupported {s}"),
            Self::Limit(s) => write!(f, "Limit exceeded: {s}"),
            Self::Metrology(e) => write!(f, "Metrology: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// Stable resource category. Syntax, authentication and domain errors
    /// are never reported as exhausted budgets.
    pub fn limit_code(&self) -> Option<&'static str> {
        use metrological_cbor::ErrorCode as Code;
        match self {
            Self::Limit("XML signatures" | "COSE signatures" | "key attempts" | "public key") => {
                Some("ERR_SIGNATURE_LIMIT_EXCEEDED")
            }
            Self::Xml(roxmltree::Error::NodesLimitReached) => Some("ERR_XML_LIMIT_EXCEEDED"),
            Self::Limit("CBOR input") => Some("ERR_MCBOR_LIMIT_EXCEEDED"),
            Self::Metrology(e)
                if matches!(
                    e.code,
                    Code::Depth
                        | Code::Items
                        | Code::String
                        | Code::Array
                        | Code::Map
                        | Code::Input
                        | Code::Bignum
                ) =>
            {
                Some("ERR_MCBOR_LIMIT_EXCEEDED")
            }
            Self::Limit(s) if s.starts_with("XML") || *s == "canonical XML" => {
                Some("ERR_XML_LIMIT_EXCEEDED")
            }
            Self::Limit(_) => Some("ERR_METROLOGY_LIMIT_EXCEEDED"),
            _ => None,
        }
    }
}

impl From<metrological_cbor::Error> for Error {
    fn from(error: metrological_cbor::Error) -> Self {
        Self::Metrology(error)
    }
}

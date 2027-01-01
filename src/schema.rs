//! Offline XSD 1.0 validation using only the embedded PTB schema set.
use crate::{certificate::document, Error, Limits, Result, SCHEMA_VERSION};
use xsd_schema::{
    parse_schema_only, process_loaded_schemas,
    validation::{
        drive_quick_xml, SchemaValidator, SchemaValidity, ValidationError, ValidationFlags,
        ValidationSink, ValidationWarning,
    },
    SchemaSet,
};

/// Embedded DCC, D-SI and XMLDSig schema documents, in import order.
pub const SCHEMAS: [(&str, &[u8]); 3] = [
    (
        "https://www.ptb.de/dcc/v3.4.0-rc.4/dcc.xsd",
        include_bytes!("../schemas/dcc.xsd"),
    ),
    (
        "https://www.ptb.de/si/v2.3.0/SI_Format.xsd",
        include_bytes!("../schemas/SI_Format.xsd"),
    ),
    (
        "https://www.ptb.de/dcc/d-sig/xmldsig-core-schema.xsd",
        include_bytes!("../schemas/xmldsig-core-schema.xsd"),
    ),
];

// The validator borrows the schema and prepares content models and substitution
// groups. Keep them together for the lifetime of the thread, including on WASM.
self_cell::self_cell! {
    struct PreparedSchema {
        owner: SchemaSet,
        #[not_covariant]
        dependent: SchemaValidator,
    }
}

thread_local! {
    // SchemaSet interns names during validation and is not Sync.
    static SCHEMA: std::result::Result<PreparedSchema,String> = compile();
}

fn compile() -> std::result::Result<PreparedSchema, String> {
    let mut schemas = SchemaSet::new();
    for (uri, bytes) in SCHEMAS {
        parse_schema_only(bytes, uri, &mut schemas).map_err(|e| e.to_string())?;
    }
    process_loaded_schemas(&mut schemas).map_err(|e| e.to_string())?;
    Ok(PreparedSchema::new(schemas, |set| {
        SchemaValidator::new(set, ValidationFlags::empty())
    }))
}

/// Validate a DCC offline. This does not check signatures or metrological rules.
pub fn validate(xml: &str) -> Result<()> {
    validate_with_limits(xml, Limits::default())
}

/// Apply XML size, node and depth limits before checking the pinned DCC schema.
pub fn validate_with_limits(xml: &str, limits: Limits) -> Result<()> {
    checked_document(xml, limits).map(drop)
}

pub(crate) fn checked_document(xml: &str, limits: Limits) -> Result<roxmltree::Document<'_>> {
    let doc = document(xml, limits)?;
    let root = doc.root_element();
    if !root.has_tag_name(("https://ptb.de/dcc", "digitalCalibrationCertificate")) {
        return Err(Error::Invalid("DCC root"));
    }
    if root.attribute("schemaVersion") != Some(SCHEMA_VERSION) {
        return Err(Error::Unsupported("DCC schema version"));
    }
    SCHEMA.with(|entry| {
        entry
            .as_ref()
            .map_err(|e| Error::Schema(e.clone()))?
            .with_dependent(|schema, validator| check(xml, schema, validator))
    })?;
    Ok(doc)
}

// A malformed list can produce a diagnostic per item. Keep just the first.
struct FirstError<'a>(&'a mut Option<ValidationError>);

impl ValidationSink for FirstError<'_> {
    fn on_error(&mut self, error: ValidationError) {
        self.0.get_or_insert(error);
    }

    fn on_warning(&mut self, _: ValidationWarning) {}
}

fn check(xml: &str, schema: &SchemaSet, validator: &SchemaValidator<'_>) -> Result<()> {
    // Never share per-document state, errors or ID/IDREF tables.
    let mut error = None;
    let mut runtime = validator.start_run(FirstError(&mut error));
    let outcome = drive_quick_xml(xml.as_bytes(), &mut runtime, schema)
        .map_err(|e| Error::Schema(e.to_string()))?;
    drop(runtime);
    if let Some(first) = error {
        let path = first
            .instance_path()
            .map(|p| p.to_string())
            .unwrap_or_default();
        return Err(Error::Schema(format!("{path} {first}")));
    }
    if outcome.root_validity != Some(SchemaValidity::Valid) {
        return Err(Error::Schema("unvalidated document".into()));
    }
    Ok(())
}

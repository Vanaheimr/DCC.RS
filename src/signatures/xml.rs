//! Enveloped XMLDSig with exclusive C14N and a fixed co-signing transform.
use super::{canonical::canonical, Algorithm, Checks, Options, Report, SigningKey};
use crate::{certificate::document, mcbor, schema, Error, Limits, Result, SCHEMA_VERSION};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use roxmltree::Node;

pub(super) const DS: &str = "http://www.w3.org/2000/09/xmldsig#";
const DS11: &str = "http://www.w3.org/2009/xmldsig11#";
const EXC: &str = "http://www.w3.org/2001/10/xml-exc-c14n#";
const FILTER: &str = "http://www.w3.org/2002/06/xmldsig-filter2";
const BAD: Error = Error::Invalid("XML signature profile");

fn single<'a, 'b>(node: Node<'a, 'b>, ns: &str, name: &str) -> Result<Node<'a, 'b>> {
    let mut children = node.children().filter(|n| n.has_tag_name((ns, name)));
    let value = children.next().ok_or(BAD)?;
    if children.next().is_some() {
        return Err(BAD);
    }
    Ok(value)
}
fn decode(node: Node<'_, '_>) -> Result<Vec<u8>> {
    if node.children().any(|n| n.is_element()) {
        return Err(BAD);
    }
    let s: String = node
        .children()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .collect();
    B64.decode(s).map_err(|_| BAD)
}

fn blocks<'a, 'b>(root: Node<'a, 'b>, max: usize) -> Result<Vec<Node<'a, 'b>>> {
    if !root.has_tag_name(("https://ptb.de/dcc", "digitalCalibrationCertificate"))
        || root.attribute("schemaVersion") != Some(SCHEMA_VERSION)
    {
        return Err(BAD);
    }
    let mut signatures = Vec::new();
    for n in root.document().descendants() {
        if n.is_pi() {
            return Err(Error::Unsupported("XML processing instruction"));
        }
        if n.has_tag_name((DS, "Signature")) {
            if n.parent() != Some(root) {
                return Err(Error::Invalid("nested signature"));
            }
            if signatures.len() >= max {
                return Err(Error::Limit("XML signatures"));
            }
            signatures.push(n);
        }
    }
    Ok(signatures)
}

/// Exclusive C14N of the unsigned DCC node set used to compute DigestValue.
pub fn reference(xml: &str, limits: Limits) -> Result<String> {
    let doc = document(xml, limits)?;
    let root = doc.root_element();
    blocks(root, mcbor::Options::default().signatures)?;
    canonical(root, true, limits.bytes)
}

fn info(a: Algorithm, multi: bool, payload: &str) -> Result<String> {
    let transform = if multi {
        format!(
            r#"<Transform Algorithm="{FILTER}"><dsig-xpath:XPath xmlns:dsig-xpath="{FILTER}" xmlns:ds="{DS}" Filter="subtract">/*/ds:Signature</dsig-xpath:XPath></Transform>"#
        )
    } else {
        format!(r#"<Transform Algorithm="{DS}enveloped-signature"/>"#)
    };
    let uri = a.uri();
    let hash = a.digest().uri();
    let digest = B64.encode(a.digest().digest(payload.as_bytes()));
    let xml = format!(
        r#"<SignedInfo xmlns="{DS}"><CanonicalizationMethod Algorithm="{EXC}"/><SignatureMethod Algorithm="{uri}"/><Reference URI=""><Transforms>{transform}<Transform Algorithm="{EXC}"/></Transforms><DigestMethod Algorithm="{hash}"/><DigestValue>{digest}</DigestValue></Reference></SignedInfo>"#
    );
    canonical(
        document(&xml, Limits::default())?.root_element(),
        false,
        4096,
    )
}
fn multiple(info: Node<'_, '_>) -> Result<bool> {
    let transforms = single(single(info, DS, "Reference")?, DS, "Transforms")?;
    let first = transforms
        .children()
        .find(|n| n.has_tag_name((DS, "Transform")))
        .ok_or(BAD)?;
    if first.attribute("Algorithm") != Some(FILTER) {
        return Ok(false);
    }
    if single(first, FILTER, "XPath")?.lookup_namespace_uri(Some("ds")) != Some(DS) {
        return Err(BAD);
    }
    Ok(true)
}

/// Sign an XSD-valid certificate. Set co_sign from the first signature onward
/// to allow more signers. Appending does not authenticate previous signers.
pub fn sign(xml: &str, key: &SigningKey, co_sign: bool) -> Result<String> {
    sign_with_limits(xml, key, co_sign, mcbor::Options::default())
}
/// Sign with explicit XML and signature bounds.
pub fn sign_with_limits(
    xml: &str,
    key: &SigningKey,
    co_sign: bool,
    limits: mcbor::Options,
) -> Result<String> {
    let doc = schema::checked_document(xml, limits.xml)?;
    let root = doc.root_element();
    let present = blocks(root, limits.signatures)?;
    if present.len() >= limits.signatures {
        return Err(Error::Limit("XML signatures"));
    }
    for block in &present {
        if !co_sign || !multiple(single(*block, DS, "SignedInfo")?)? {
            return Err(BAD);
        }
    }
    let payload = canonical(root, true, limits.xml.bytes)?;
    let signed = info(key.verification_key().algorithm(), co_sign, &payload)?;
    let value = B64.encode(key.sign(signed.as_bytes(), &[])?);
    let pk = B64.encode(key.verification_key().spki());
    // The prefix in XPath character data is not visibly utilized by exclusive C14N.
    let markup = signed.replace(
        "<dsig-xpath:XPath ",
        &format!("<dsig-xpath:XPath xmlns:ds=\"{DS}\" "),
    );
    let block = format!(
        r#"<Signature xmlns="{DS}">{markup}<SignatureValue>{value}</SignatureValue><KeyInfo><dsig11:DEREncodedKeyValue xmlns:dsig11="{DS11}">{pk}</dsig11:DEREncodedKeyValue></KeyInfo></Signature>"#
    );
    let pos = root.range().start + xml[root.range()].rfind("</").ok_or(BAD)?;
    let result = [&xml[..pos], &block, &xml[pos..]].concat();
    let checked = schema::checked_document(&result, limits.xml)?;
    if blocks(checked.root_element(), limits.signatures)?.len() != present.len() + 1
        || canonical(checked.root_element(), true, limits.xml.bytes)? != payload
    {
        return Err(BAD);
    }
    Ok(result)
}

/// Check every direct signature against the original XML. No URI resolution or general XPath.
pub fn verify(xml: &str, options: Options<'_>) -> Result<Report> {
    let checks = evidence(xml, options, false)?;
    let valid = match schema::validate_with_limits(xml, options.limits.xml) {
        Ok(()) => true,
        Err(Error::Schema(_)) => false,
        Err(e) => return Err(e),
    };
    Ok(checks.finish(valid))
}

pub(super) fn evidence<'a>(
    xml: &str,
    options: Options<'a>,
    allow_missing: bool,
) -> Result<Checks<'a>> {
    let limits = options.limits;
    let doc = document(xml, limits.xml)?;
    let root = doc.root_element();
    let present = blocks(root, limits.signatures)?;
    let payload = canonical(root, true, limits.xml.bytes)?;
    let mut checks = Checks::new(options);
    for &block in &present {
        let signed = single(block, DS, "SignedInfo")?;
        let method = single(signed, DS, "SignatureMethod")?
            .attribute("Algorithm")
            .ok_or(BAD)?;
        let algorithm = Algorithm::ALL
            .iter()
            .copied()
            .find(|a| a.uri() == method)
            .ok_or(Error::Unsupported("SignatureMethod"))?;
        let multi = multiple(signed)?;
        if !multi && present.len() != 1 {
            return Err(BAD);
        }
        let actual = canonical(signed, false, 4096)?;
        let expected = info(algorithm, multi, &payload)?;
        let value = decode(single(block, DS, "SignatureValue")?)?;
        let embedded = if matches!(options.trust, super::Trust::Embedded) {
            if allow_missing && !block.children().any(|n| n.has_tag_name((DS, "KeyInfo"))) {
                checks.unavailable(algorithm);
                continue;
            }
            Some(decode(single(
                single(block, DS, "KeyInfo")?,
                DS11,
                "DEREncodedKeyValue",
            )?)?)
        } else {
            None
        };
        checks.check(
            algorithm,
            actual.as_bytes(),
            &value,
            embedded.as_deref(),
            None,
            actual == expected,
        )?;
    }
    Ok(checks)
}

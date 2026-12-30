//! Compile the pinned DCC grammar into owned records and ordered content enums.
//! XSD enforces facets and alternatives on import and export. Simple values
//! retain their XML spelling, including decimal scale and date/time offsets.
use heck::{ToSnakeCase, ToUpperCamelCase};
use roxmltree::{Document, Node};
use std::{env, fs, path::PathBuf};

type Decl<'a> = Node<'a, 'a>;

fn children(n: Decl<'_>) -> impl Iterator<Item = Decl<'_>> {
    n.children()
        .filter(|e| e.is_element() && e.tag_name().name() != "annotation")
}

fn field(name: &str) -> String {
    match name {
        "type" => "r#type".into(),
        "ref" => "reference".into(),
        _ => name.to_snake_case(),
    }
}

fn lookup<'a>(node: Decl<'a>, kind: &str, name: &str) -> Option<Decl<'a>> {
    children(node.document().root_element())
        .find(|e| e.tag_name().name() == kind && e.attribute("name") == Some(name))
}

fn record_name(n: Decl<'_>) -> String {
    match n.attribute("name") {
        Some("digitalCalibrationCertificateType") => "Certificate".into(),
        Some("resultType") => "ResultItem".into(),
        Some("xmlType") => "CustomXml".into(),
        Some(name) => name.strip_suffix("Type").unwrap().to_upper_camel_case(),
        None => n
            .parent_element()
            .unwrap()
            .attribute("name")
            .unwrap()
            .to_upper_camel_case(),
    }
}

fn element<'a>(n: Decl<'a>) -> (&'static str, &'a str, String) {
    if let Some(name) = n.attribute("ref").and_then(|s| s.strip_prefix("si:")) {
        let ty = match name {
            "real" | "realInterval" | "hybrid" | "complex" | "constant" | "realListXMLList"
            | "complexListXMLList" | "list" => "SiContent",
            _ => "String",
        };
        return ("si", name, ty.into());
    }
    let ty = match n.attribute("type") {
        Some("si:realQuantityType" | "si:realListXMLListType") => "SiContent".into(),
        Some(name) => name
            .strip_prefix("dcc:")
            .and_then(|s| lookup(n, "complexType", s))
            .map(record_name)
            .unwrap_or_else(|| "String".into()),
        None => children(n)
            .find(|c| c.tag_name().name() == "complexType")
            .map(record_name)
            .unwrap_or_else(|| "String".into()),
    };
    ("dcc", n.attribute("name").unwrap(), ty)
}

#[derive(Default)]
struct Record {
    binary: String,
    alternatives: String,
    fields: String,
    read: String,
    attrs: String,
    write: String,
    enums: String,
}

impl Record {
    fn add(&mut self, field: &str, ty: &str, read: &str, doc: &str) {
        self.fields += &format!("/// {doc}\npub {field}: {ty},\n");
        self.read += &format!("{field}: {read},\n");
    }

    // A vector per alternative would lose the order of e.g. text/list/text.
    fn ordered(&mut self, group: Decl<'_>, owner: &str) {
        let ty = format!("{owner}Entry");
        self.binary += "entries: \"entries\",";
        self.alternatives += &format!("ordered!({ty} {{");
        let (mut variants, mut read, mut write) = (String::new(), String::new(), String::new());
        for item in children(group) {
            assert_eq!(item.tag_name().name(), "element");
            let (ns, name, inner) = element(item);
            let variant = name.to_upper_camel_case();
            self.alternatives += &format!("{variant}: {name:?},");
            variants += &format!("/// `{ns}:{name}`.\n{variant}(Box<{inner}>),\n");
            read += &format!(
                "(Some({}),{name:?}) => Some({ty}::{variant}(Box::new(Xml::read(c)?))),\n",
                ns.to_uppercase()
            );
            write += &format!("{ty}::{variant}(value) => value.write(w, \"{ns}:{name}\")?,\n");
        }
        self.alternatives += "});\n";
        self.enums+=&format!("/// Ordered children of [{owner}].\n#[derive(Debug,Clone,PartialEq,Eq)] pub enum {ty} {{ {variants} }}\n");
        self.add("entries",&format!("Vec<{ty}>"),&format!("{{let mut entries=Vec::new();for c in n.children().filter(Node::is_element) {{
            if let Some(value) = match (c.tag_name().namespace(),c.tag_name().name()) {{ {read} _=>None }} {{entries.push(value);}}
        }} entries}}"),"Repeated group, preserving interleaved alternatives.");
        self.write += &format!("for item in &self.entries {{ match item {{ {write} }} }}\n");
    }

    fn expand(&mut self, parent: Decl<'_>, owner: &str, optional: bool) {
        for n in children(parent) {
            let many = n.attribute("maxOccurs").unwrap_or("1") != "1";
            let optional = optional || n.attribute("minOccurs") == Some("0");
            match n.tag_name().name() {
                "simpleContent" => {
                    self.binary += "value: \"value\",";
                    self.add("value", "String", "text(n)", "Lexical value.");
                    self.write += "w.text(&self.value)?;\n";
                    self.expand(n, owner, optional);
                }
                "group" | "attributeGroup" => {
                    let name = n.attribute("ref").unwrap().strip_prefix("dcc:").unwrap();
                    self.expand(
                        lookup(n, n.tag_name().name(), name).unwrap(),
                        owner,
                        optional,
                    );
                }
                "sequence" | "choice" if many => self.ordered(n, owner),
                "extension" | "all" | "sequence" | "choice" => {
                    self.expand(n, owner, optional || n.tag_name().name() == "choice")
                }
                "attribute" => {
                    let name = n.attribute("name").unwrap();
                    let f = field(name);
                    self.binary += &format!("{f}: {name:?},");
                    if n.attribute("use") == Some("required") {
                        self.add(
                            &f,
                            "String",
                            &format!(
                                "n.attribute({name:?}).ok_or(Error::Invalid({name:?}))?.into()"
                            ),
                            &format!("Required @{name}."),
                        );
                        self.attrs += &format!("w.attr({name:?},&self.{f})?;\n");
                    } else {
                        self.add(
                            &f,
                            "Option<String>",
                            &format!("n.attribute({name:?}).map(str::to_owned)"),
                            &format!("Optional @{name}."),
                        );
                        self.attrs +=
                            &format!("if let Some(v)=&self.{f} {{w.attr({name:?},v)?;}}\n");
                    }
                }
                "any" => {
                    self.binary += "extensions: \"extensions\",";
                    self.add("extensions","Vec<Extension>","n.children().filter(Node::is_element).map(Extension::read).collect::<Result<_>>()?","Wildcard XML in document order.");
                    self.write +=
                        "for fragment in &self.extensions { w.raw(fragment.as_xml())?; }\n";
                }
                // Signatures belong to the immutable source document, outside the editable body.
                "element" if n.attribute("ref") == Some("ds:Signature") => (),
                "element" => {
                    let (ns, name, ty) = element(n);
                    let f = field(name);
                    self.binary += &format!("{f}: {name:?},");
                    let doc = format!("XML element `{ns}:{name}`.");
                    let nodes = format!(
                        "n.children().{}(|c| c.has_tag_name(({}, {name:?})))",
                        if many { "filter" } else { "find" },
                        ns.to_uppercase()
                    );
                    let tag = format!("\"{ns}:{name}\"");
                    let (field_type, read, write) = if many {
                        (
                            format!("Vec<{ty}>"),
                            format!("{nodes}.map(Xml::read).collect::<Result<_>>()?"),
                            format!("for v in &self.{f} {{v.write(w,{tag})?;}}"),
                        )
                    } else if optional {
                        let (ty, wrap) = if ty == "String" {
                            (ty, "")
                        } else {
                            (format!("Box<{ty}>"), ".map(Box::new)")
                        };
                        (
                            format!("Option<{ty}>"),
                            format!("{nodes}.map(Xml::read).transpose()?{wrap}"),
                            format!("if let Some(v)=&self.{f} {{v.write(w,{tag})?;}}"),
                        )
                    } else {
                        (
                            ty,
                            format!("Xml::read({nodes}.ok_or(Error::Invalid({name:?}))?)?"),
                            format!("self.{f}.write(w,{tag})?;"),
                        )
                    };
                    self.add(&f, &field_type, &read, &doc);
                    self.write += &write;
                    self.write.push('\n');
                }
                kind => panic!("unhandled DCC particle {kind}"),
            }
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=schemas/dcc.xsd");
    let schema = Document::parse(include_str!("schemas/dcc.xsd")).unwrap();
    let mut output = String::new();
    let mut bindings = String::new();
    for node in schema
        .descendants()
        .filter(|e| e.tag_name().name() == "complexType")
    {
        let name = record_name(node);
        let mut r = Record::default();
        if name == "Certificate" {
            r.binary += "schema_location: \"schemaLocation\",";
            r.add(
                "schema_location",
                "Option<String>",
                "n.attribute((XSI,\"schemaLocation\")).map(str::to_owned)",
                "Optional schema hint, never dereferenced.",
            );
            r.attrs += "w.root_namespaces(self.schema_location.as_deref())?;\n";
        }
        r.expand(node, &name, false);
        let Record {
            binary,
            alternatives,
            fields,
            read,
            attrs,
            write,
            enums,
        } = r;
        bindings += &format!("{alternatives}record!({name} {{ {binary} }});\n");
        output+=&format!("{enums}/// DCC `{}`.\n#[derive(Debug,Clone,Default,PartialEq,Eq)] pub struct {name} {{\n{fields}}}
            impl Xml for {name} {{
                fn read(n:Node<'_, '_>)->Result<Self>{{Ok(Self{{{read}}})}}
                fn write(&self,w:&mut Writer,tag:&str)->Result<()> {{
                    w.begin(tag)?;
                    {attrs}
                    let start=w.open()?;
                    {write}
                    w.end(tag,start)
                }}
            }}\n",node.attribute("name").unwrap_or(&name));
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("binary.rs"),
        bindings,
    )
    .unwrap();
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("model.rs"),
        output,
    )
    .unwrap();
}

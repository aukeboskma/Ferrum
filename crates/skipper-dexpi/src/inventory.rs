//! Read a DEXPI 2.0 XML file into a flat [`Inventory`] of the things an automation
//! engineer cares about: tagged equipment, instrumentation functions and named piping
//! components (valves). Piping topology and graphics are not needed for that and are skipped.

use std::collections::HashMap;

use roxmltree::{Document, Node};
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DexpiError {
    #[error("XML: {0}")]
    Xml(#[from] roxmltree::Error),
    #[error("this looks like Proteus XML (DEXPI 1.x); Skipper reads DEXPI 2.0")]
    Proteus,
    #[error("not a DEXPI 2.0 model: {0}")]
    NotDexpi(String),
}

/// A tagged item: equipment or a named piping component.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    /// DEXPI object id, kept for traceability.
    pub id: String,
    /// DEXPI class without package, e.g. `Tank`, `CentrifugalPump`, `OperatedValve`.
    pub class: String,
    pub tag: String,
    pub description: String,
}

/// A process instrumentation function (an instrument loop on the P&ID), e.g. `TT-110303`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Instrument {
    pub id: String,
    pub number: String,
    /// ISA letter code from the number, e.g. `TT`, `LSHH`.
    pub letters: String,
    /// `Field`, `CentralRoom`, ... from DEXPI's location classification, if given.
    pub location: Option<String>,
    /// Tag of the equipment it measures on, when its sensing location is a nozzle of
    /// tagged equipment.
    pub equipment: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Inventory {
    /// The model's name attribute (e.g. the plant name).
    pub name: String,
    /// DEXPI version from the imports, e.g. `2.0.1`.
    pub version: Option<String>,
    pub equipment: Vec<Item>,
    pub instruments: Vec<Instrument>,
    /// Named piping components: valves, strainers, ...
    pub components: Vec<Item>,
    /// Items on the drawing without a tag; they cannot become objects.
    pub untagged_equipment: usize,
    pub untagged_instruments: usize,
    /// Piping components whose name is a description (`vlinderklep`), not a tag.
    pub untagged_components: usize,
}

/// Whether a P&ID name is a usable tag: letters, optionally `-`, then a number, e.g.
/// `PU-110310`, `LSHH-494005`, `YV-110311A`, `YV110311`. Descriptions and generated
/// placeholders are not.
pub fn looks_like_tag(s: &str) -> bool {
    let (pre, num) = match s.split_once('-') {
        Some(x) => x,
        None => s.split_at(s.find(|c: char| c.is_ascii_digit()).unwrap_or(s.len())),
    };
    !pre.is_empty()
        && pre.chars().all(|c| c.is_ascii_alphabetic())
        && num.starts_with(|c: char| c.is_ascii_digit())
        && num
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// `Plant/ProcessEquipment.Tank` -> `Tank`; `/UnclassifiedEquipment` -> `UnclassifiedEquipment`.
pub fn class_name(ty: &str) -> &str {
    let last = ty.rsplit('/').next().unwrap_or(ty);
    last.rsplit('.').next().unwrap_or(last)
}

fn is_object(n: &Node) -> bool {
    n.is_element() && n.has_tag_name("Object")
}

/// Child `<Components property=...>` element.
fn components<'a, 'i>(n: Node<'a, 'i>, property: &str) -> impl Iterator<Item = Node<'a, 'i>> {
    let property = property.to_string();
    n.children()
        .filter(move |c| {
            c.is_element()
                && c.has_tag_name("Components")
                && c.attribute("property") == Some(&*property)
        })
        .flat_map(|c| c.children().filter(is_object))
}

/// Text of `<Data property=...><String>text</String></Data>` directly below `n`.
fn data_string(n: Node, property: &str) -> Option<String> {
    n.children()
        .find(|c| {
            c.is_element() && c.has_tag_name("Data") && c.attribute("property") == Some(property)
        })
        .and_then(|d| d.descendants().find(|s| s.has_tag_name("String")))
        .and_then(|s| s.text())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// Last segment of a `<DataReference data=...>` enumeration value.
fn data_enum(n: Node, property: &str) -> Option<String> {
    n.children()
        .find(|c| {
            c.is_element() && c.has_tag_name("Data") && c.attribute("property") == Some(property)
        })
        .and_then(|d| d.children().find(|r| r.has_tag_name("DataReference")))
        .and_then(|r| r.attribute("data"))
        .map(|v| v.rsplit('.').next().unwrap_or(v).to_string())
}

/// First single-language value of a `MultiLanguageString` property.
fn multi_lang(n: Node, property: &str) -> Option<String> {
    let d = n.children().find(|c| {
        c.is_element() && c.has_tag_name("Data") && c.attribute("property") == Some(property)
    })?;
    d.descendants()
        .find(|v| v.has_tag_name("Data") && v.attribute("property") == Some("Value"))
        .and_then(|v| v.descendants().find(|s| s.has_tag_name("String")))
        .and_then(|s| s.text())
        .map(|t| t.trim().to_string())
}

/// ISA letters from an instrument number: `LSHH-110105` -> `LSHH`.
pub fn letters_of(number: &str) -> String {
    number
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_uppercase()
}

impl Inventory {
    pub fn parse(xml: &str) -> Result<Inventory, DexpiError> {
        let doc = Document::parse_with_options(
            xml,
            roxmltree::ParsingOptions {
                allow_dtd: false,
                nodes_limit: u32::MAX,
                ..Default::default()
            },
        )?;
        let root = doc.root_element();
        if root.has_tag_name("PlantModel") {
            return Err(DexpiError::Proteus);
        }
        if !root.has_tag_name("Model") {
            return Err(DexpiError::NotDexpi(format!(
                "root element is <{}>",
                root.tag_name().name()
            )));
        }
        let mut inv = Inventory {
            name: root.attribute("name").unwrap_or_default().to_string(),
            version: root
                .children()
                .filter(|c| c.has_tag_name("Import"))
                .filter_map(|c| c.attribute("source"))
                .find_map(|s| {
                    let i = s.find("/models/")? + "/models/".len();
                    s[i..].split('/').next().map(str::to_string)
                }),
            ..Default::default()
        };
        let plant = root
            .descendants()
            .find(|n| {
                is_object(n)
                    && n.attribute("type")
                        .is_some_and(|t| t.ends_with("PlantModel"))
            })
            .ok_or_else(|| DexpiError::NotDexpi("no PlantModel object".into()))?;

        // Equipment, and which object ids (nozzles) belong to which equipment tag.
        let mut owner: HashMap<&str, String> = HashMap::new();
        for eq in components(plant, "TaggedPlantItems") {
            let Some(tag) = data_string(eq, "TagName").filter(|t| looks_like_tag(t)) else {
                inv.untagged_equipment += 1;
                continue;
            };
            for d in eq.descendants().filter(is_object) {
                if let Some(id) = d.attribute("id") {
                    owner.insert(id, tag.clone());
                }
            }
            inv.equipment.push(Item {
                id: eq.attribute("id").unwrap_or_default().to_string(),
                class: class_name(eq.attribute("type").unwrap_or_default()).to_string(),
                tag,
                description: multi_lang(eq, "EquipmentDescription").unwrap_or_default(),
            });
        }

        for f in components(plant, "ProcessInstrumentationFunctions") {
            let number = data_string(f, "ProcessInstrumentationFunctionNumber");
            let Some(number) = number.filter(|n| looks_like_tag(n)) else {
                inv.untagged_instruments += 1;
                continue;
            };
            let equipment = f
                .descendants()
                .filter(|r| {
                    r.has_tag_name("References")
                        && r.attribute("property") == Some("SensingLocation")
                })
                .filter_map(|r| r.attribute("objects"))
                .flat_map(str::split_whitespace)
                .find_map(|o| owner.get(o.trim_start_matches('#')).cloned());
            inv.instruments.push(Instrument {
                id: f.attribute("id").unwrap_or_default().to_string(),
                letters: letters_of(&number),
                number,
                location: data_enum(f, "Location"),
                equipment,
            });
        }

        for sys in components(plant, "PipingNetworkSystems") {
            for c in sys.descendants().filter(is_object) {
                if let Some(tag) = data_string(c, "PipingComponentName") {
                    if !looks_like_tag(&tag) {
                        inv.untagged_components += 1;
                        continue;
                    }
                    inv.components.push(Item {
                        id: c.attribute("id").unwrap_or_default().to_string(),
                        class: class_name(c.attribute("type").unwrap_or_default()).to_string(),
                        tag,
                        description: String::new(),
                    });
                }
            }
        }
        Ok(inv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_names() {
        assert_eq!(class_name("Plant/ProcessEquipment.Tank"), "Tank");
        assert_eq!(
            class_name("/UnclassifiedEquipment"),
            "UnclassifiedEquipment"
        );
        assert_eq!(class_name("Plant/Piping.OperatedValve"), "OperatedValve");
    }

    #[test]
    fn tags() {
        for t in [
            "PU-110310",
            "LSHH-494005",
            "YV-110311A",
            "TA-12.3",
            "YV110311",
        ] {
            assert!(looks_like_tag(t), "{t}");
        }
        for t in [
            "vlinderklep",
            "PT (untagged)",
            "P03.1201:UNTAGGED_42179",
            "-12",
            "AB-x1",
            "dubbel klep-1",
        ] {
            assert!(!looks_like_tag(t), "{t}");
        }
    }

    #[test]
    fn letters() {
        assert_eq!(letters_of("LSHH-110105"), "LSHH");
        assert_eq!(letters_of("tt-1"), "TT");
    }

    #[test]
    fn proteus_is_recognised() {
        let e = Inventory::parse("<PlantModel/>");
        assert!(matches!(e, Err(DexpiError::Proteus)));
    }
}

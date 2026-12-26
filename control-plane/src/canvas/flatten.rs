//! The nested answer an agent writes through `show`, made into A2UI's flat
//! messages, which is what goes on the wire and into the drawer. Models
//! write nested JSON most reliably, so the catalog nests for them and the
//! server flattens for the protocol.
//!
//! The ids are made here, so an agent never invents or links them, and they
//! are deterministic: one block is `root`; several go under a `Section`
//! called `root` with an empty title; every other block is its name in
//! lower case, an underscore and a count of the blocks of that name so far,
//! in reading order, a parent counted before its children.

use serde_json::{Map, Value, json};

/// The catalog the messages belong to.
pub const CATALOG_ID: &str = "https://agentfellows.dev/canvas/catalogs/results/v2/catalog.json";

/// The A2UI version the messages are written in.
pub const A2UI_VERSION: &str = "v1.0";

/// The surface a canvas is built on when the caller names none.
pub const DEFAULT_SURFACE_ID: &str = "answer";

/// A block is an object that names its kind.
fn is_block(value: &Value) -> bool {
    value["component"].is_string()
}

/// The items of a property that should be a list: none when it is not one.
fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Makes the flat list of components for a nested answer, keeping a count
/// of the ids it has made for each kind of block.
struct Flattener {
    components: Vec<Value>,
    counts: Vec<(String, usize)>,
}

impl Flattener {
    /// A fresh id such as `table_2`: the block's name in lower case and a count.
    fn next_id(&mut self, name: &str) -> String {
        let count = match self.counts.iter_mut().find(|(known, _)| known == name) {
            Some((_, count)) => {
                *count += 1;
                *count
            }
            None => {
                self.counts.push((name.to_string(), 1));
                1
            }
        };
        let base: String = name
            .to_lowercase()
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        // A2UI wants an id to start with a letter or an underscore.
        if base.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') {
            format!("{base}_{count}")
        } else {
            format!("b_{base}_{count}")
        }
    }

    /// Adds a block under `id`, and its children after it.
    fn add(&mut self, block: &Value, id: &str) {
        // `children` is replaced by a list of ids, and dropped from any block
        // but a section.
        let mut component = Map::new();
        component.insert("id".to_string(), Value::String(id.to_string()));
        if let Some(properties) = block.as_object() {
            for (key, value) in properties.iter().filter(|(key, _)| *key != "children") {
                component.insert(key.clone(), value.clone());
            }
        }
        // Reserve the block's place first, so a parent comes before its children.
        let place = self.components.len();
        self.components.push(Value::Null);
        if block["component"] == "Section" {
            let mut child_ids = Vec::new();
            for child in list(&block["children"])
                .iter()
                .filter(|child| is_block(child))
            {
                let child_id = self.next_id(child["component"].as_str().unwrap_or(""));
                self.add(child, &child_id);
                child_ids.push(Value::String(child_id));
            }
            component.insert("children".to_string(), Value::Array(child_ids));
        }
        self.components[place] = Value::Object(component);
    }
}

/// The flat list of components for a nested answer (`{ "blocks": [...] }`).
pub fn flatten_components(show: &Value) -> Vec<Value> {
    let blocks: Vec<&Value> = list(&show["blocks"])
        .iter()
        .filter(|b| is_block(b))
        .collect();
    let mut flattener = Flattener {
        components: Vec::new(),
        counts: Vec::new(),
    };
    if let [only] = blocks.as_slice() {
        flattener.add(only, "root");
    } else {
        // A2UI starts from one root, so several blocks go under an untitled section.
        flattener.components.push(Value::Null);
        let mut children = Vec::new();
        for block in blocks {
            let id = flattener.next_id(block["component"].as_str().unwrap_or(""));
            flattener.add(block, &id);
            children.push(Value::String(id));
        }
        flattener.components[0] =
            json!({ "id": "root", "component": "Section", "title": "", "children": children });
    }
    flattener.components
}

/// The A2UI messages for a nested answer: create the surface, then send its
/// components. `flatten` is defined for answers that [`super::check`] accepts.
pub fn flatten(show: &Value, surface_id: &str) -> Vec<Value> {
    vec![
        json!({ "version": A2UI_VERSION, "createSurface": { "surfaceId": surface_id, "catalogId": CATALOG_ID } }),
        json!({
            "version": A2UI_VERSION,
            "updateComponents": { "surfaceId": surface_id, "components": flatten_components(show) },
        }),
    ]
}

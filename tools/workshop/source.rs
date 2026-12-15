//! Splice only the requested value. toml_edit supplies key and value spans;
//! preserve comments, other tables and developer declarations byte for byte.
use toml_edit::{Document, Item};

pub(super) fn quote(text: &str) -> String {
    serde_json::to_string(text)
        .unwrap()
        .replace('\u{7f}', "\\u007f")
}

pub(super) fn replace(
    source: &str,
    id: &str,
    property: bool,
    key: &str,
    value: &str,
) -> Result<String, &'static str> {
    let doc = Document::parse(source).map_err(|_| "Invalid project")?;
    let record = doc
        .as_table()
        .get("scene")
        .and_then(|s| s.get("records"))
        .and_then(|r| r.get(id))
        .ok_or("Unknown record")?;
    let mut parent = record;
    let mut name = quote(key);
    if property {
        if let Some(properties) = record.get("properties") {
            parent = properties;
        } else {
            name = format!("properties.{}", name);
        }
    }
    let mut result = source.to_owned();
    if let Some(span) = parent
        .get(key)
        .filter(|_| !property || record.get("properties").is_some())
        .and_then(Item::span)
    {
        if !property && key == "mesh" && value.is_empty() {
            let table = parent
                .as_table()
                .filter(|t| !t.is_dotted())
                .ok_or("Detach requires a record table")?;
            let start = table
                .key(key)
                .and_then(|k| k.span())
                .ok_or("Missing mesh key")?
                .start;
            result.replace_range(start..span.end, "");
        } else {
            result.replace_range(span, value);
        }
    } else if let Some(inline) = parent.as_inline_table() {
        let pos = inline.span().ok_or("Missing inline table")?.start + 1;
        result.insert_str(
            pos,
            &format!(
                "{name} = {value}{}",
                if inline.is_empty() { "" } else { ", " }
            ),
        );
    } else {
        let table = parent.as_table().ok_or("Missing table")?;
        let pos = table
            .iter()
            .find_map(|(k, v)| v.is_value().then(|| table.key(k)?.span()).flatten())
            .ok_or("No editable field in table")?
            .start;
        result.insert_str(pos, &format!("{name} = {value}\n"));
    }
    Ok(result)
}

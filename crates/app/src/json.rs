//! Reads what other programs write as JSON.

use windows::core::HSTRING;
use windows::Data::Json::{IJsonValue, JsonArray, JsonObject, JsonValueType};

pub fn object(bytes: &[u8]) -> Option<JsonObject> {
    let text = std::str::from_utf8(bytes).ok()?;
    let text = text.trim_start_matches('\u{feff}');
    JsonObject::Parse(&HSTRING::from(text)).ok()
}

fn value(object: &JsonObject, name: &str) -> Option<IJsonValue> {
    let name = HSTRING::from(name);
    // Asking for a name that isn't there would be an error with a long trail.
    (object.HasKey(&name) == Ok(true))
        .then(|| object.GetNamedValue(&name).ok())
        .flatten()
        .map(Into::into)
}

pub fn inside(object: &JsonObject, name: &str) -> Option<JsonObject> {
    let value = value(object, name)?;
    (value.ValueType().ok()? == JsonValueType::Object).then(|| value.GetObject().ok())?
}

pub fn list(object: &JsonObject, name: &str) -> Option<JsonArray> {
    let value = value(object, name)?;
    (value.ValueType().ok()? == JsonValueType::Array).then(|| value.GetArray().ok())?
}

pub fn text(object: &JsonObject, name: &str) -> Option<String> {
    let value = value(object, name)?;
    (value.ValueType().ok()? == JsonValueType::String)
        .then(|| value.GetString().ok().map(|text| text.to_string_lossy()))?
}

pub fn number(object: &JsonObject, name: &str) -> Option<f64> {
    let value = value(object, name)?;
    (value.ValueType().ok()? == JsonValueType::Number).then(|| value.GetNumber().ok())?
}

pub fn flag(object: &JsonObject, name: &str) -> Option<bool> {
    let value = value(object, name)?;
    (value.ValueType().ok()? == JsonValueType::Boolean).then(|| value.GetBoolean().ok())?
}

/// Every object of a list.
pub fn objects(list: &JsonArray) -> Vec<JsonObject> {
    let count = list.Size().unwrap_or(0);
    (0..count)
        .filter_map(|i| list.GetObjectAt(i).ok())
        .collect()
}

/// Text as JSON writes it, with quotes.
pub fn quote(text: &str) -> String {
    let mut result = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => result += "\\\"",
            '\\' => result += "\\\\",
            '\n' => result += "\\n",
            c if c < ' ' => result += &format!("\\u{:04x}", c as u32),
            c => result.push(c),
        }
    }
    result + "\""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_what_has_the_right_type() {
        let text_in = "a \"quote\", a \\ and\na line";
        let all = format!(
            r#"{{"text": {}, "number": 4.5, "yes": true, "none": null, "list": [{{"a": 1}}, {{}}]}}"#,
            quote(text_in)
        );
        let all = object(all.as_bytes()).unwrap();
        assert_eq!(text(&all, "text").as_deref(), Some(text_in));
        assert_eq!(number(&all, "number"), Some(4.5));
        assert_eq!(flag(&all, "yes"), Some(true));
        assert_eq!(number(&all, "text"), None);
        assert_eq!(text(&all, "none"), None);
        assert_eq!(text(&all, "missing"), None);
        let list = objects(&list(&all, "list").unwrap());
        assert_eq!(list.len(), 2);
        assert_eq!(number(&list[0], "a"), Some(1.0));
        assert!(object(b"not json").is_none());
    }
}

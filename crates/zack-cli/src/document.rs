//! Reads a whole config file with a full parser of its format. Our edits splice text. These
//! values tell whether everything else in the file still means the same.
use serde_json::{Map, Value, json};
use yaml_rust2::{Yaml, YamlLoader};

type Parsed = Result<Value, String>;

/// JSON has no such value, so it stands as its text, apart from every string.
fn other(text: impl ToString) -> Value {
    json!({"\0": text.to_string()})
}

pub fn json(text: &str) -> Parsed {
    match text.trim() {
        "" => Ok(Value::Null),
        _ => crate::jsonc::read(text),
    }
}

/// JSON as most tools read it: no comments, no trailing commas.
pub fn strict_json(text: &str) -> Parsed {
    if !text.trim().is_empty() {
        serde_json::from_str::<serde::de::IgnoredAny>(text).map_err(|e| e.to_string())?;
    }
    json(text)
}

pub fn toml(text: &str) -> Parsed {
    fn value(v: toml::Value) -> Value {
        match v {
            toml::Value::String(s) => s.into(),
            toml::Value::Integer(n) => n.into(),
            toml::Value::Boolean(b) => b.into(),
            toml::Value::Float(f) => other(format!("{f:?}")),
            toml::Value::Datetime(d) => other(d),
            toml::Value::Array(items) => items.into_iter().map(value).collect(),
            toml::Value::Table(t) => table(t),
        }
    }
    fn table(t: toml::Table) -> Value {
        let members = t.into_iter().map(|(k, v)| (k, value(v)));
        Value::Object(members.collect())
    }
    text.parse().map(table).map_err(|e: toml::de::Error| {
        let line = e
            .span()
            .map_or(0, |s| text[..s.start].matches('\n').count())
            + 1;
        format!("{} on line {line}", e.message())
    })
}

pub fn yaml(text: &str) -> Parsed {
    fn value(v: &Yaml) -> Value {
        match v {
            Yaml::String(s) => s.as_str().into(),
            Yaml::Integer(n) => (*n).into(),
            Yaml::Boolean(b) => (*b).into(),
            Yaml::Array(items) => items.iter().map(value).collect(),
            Yaml::Hash(members) => {
                let mut map = Map::new();
                for (key, v) in members {
                    let key = match key {
                        Yaml::String(s) => s.clone(),
                        // A number is another key than the same digits in quotes.
                        key => format!("\0{key:?}"),
                    };
                    map.insert(key, value(v));
                }
                map.into()
            }
            Yaml::Null => Value::Null,
            v => other(format!("{v:?}")),
        }
    }
    let documents = YamlLoader::load_from_str(text).map_err(|e| e.to_string())?;
    match &documents[..] {
        [] => Ok(Value::Null),
        [one] => Ok(value(one)),
        _ => Err("the file holds more than one document".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn values_of_different_kinds_differ() {
        assert_eq!(
            toml("a = 1\nb = 1.0\nc = 1979-05-27\nd = ['1.0', true]").unwrap(),
            json!({"a":1,"b":{"\0":"1.0"},"c":{"\0":"1979-05-27"},"d":["1.0",true]})
        );
        assert_eq!(
            yaml("a: 1\n1: x\n\"1\": [~, 1.5, \"1.5\"]\n").unwrap(),
            json!({"a":1,"\0Integer(1)":"x","1":[null,{"\0":"Real(\"1.5\")"},"1.5"]})
        );
        assert!(toml("a = 1[b]").unwrap_err().contains("line 1"));
        for text in ["a: 1\na: 2\n", "a: 1\n---\nb: 1\n", "a: [\n"] {
            assert!(yaml(text).is_err(), "{text}");
        }
        assert!(json("{\"m\":{\"a\":1,\"a\":2}}").is_err());
        for text in ["{\"a\":1,}", "{\"a\":1 // b\n}", "{\"a\":1,\"a\":1}"] {
            assert!(strict_json(text).is_err(), "{text}");
        }
        assert_eq!((yaml(""), json(" ")), (Ok(Value::Null), Ok(Value::Null)));
    }
}

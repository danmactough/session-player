use std::{collections::BTreeMap, env, path::Path};
use serde_json::{json, Value};
use session_player_core::{index, parse};
use walkdir::WalkDir;

fn fields(value: &Value, path: &str, out: &mut BTreeMap<String, (usize, Value)>) {
    match value {
        Value::Object(map) if map.is_empty() && !path.is_empty() => { out.entry(path.to_string()).and_modify(|v| v.0 += 1).or_insert((1, json!({}))); },
        Value::Array(items) if items.is_empty() && !path.is_empty() => { out.entry(path.to_string()).and_modify(|v| v.0 += 1).or_insert((1, json!([]))); },
        Value::Object(map) => for (key, value) in map {
            let next = if path.is_empty() { key.to_string() } else { format!("{path}.{key}") };
            fields(value, &next, out);
        },
        Value::Array(items) => for item in items { fields(item, &format!("{path}[]"), out); },
        _ if !path.is_empty() => {
            let example = match value { Value::String(s) if s.len() > 300 => Value::String(format!("{}…", s.chars().take(300).collect::<String>())), _ => value.clone() };
            out.entry(path.to_string()).and_modify(|v| v.0 += 1).or_insert((1, example));
        },
        _ => {}
    }
}

fn main() -> anyhow::Result<()> {
    let root = env::args().nth(1).ok_or_else(|| anyhow::anyhow!("Directory required"))?;
    if !Path::new(&root).is_dir() { anyhow::bail!("Not a directory: {root}"); }
    let mut sessions = Vec::new();
    let mut errors = Vec::new();
    for entry in WalkDir::new(&root).follow_links(false) {
        let entry = match entry { Ok(e) => e, Err(e) => { errors.push(e.to_string()); continue; } };
        if !entry.file_type().is_file() || !parse::is_session_path(entry.path()) { continue; }
        let path = entry.path();
        let Some(source) = parse::detect(path) else { continue; };
        let result = (|| -> anyhow::Result<Value> {
            let parsed = parse::parse_file(path, source)?;
            let events = parsed.events.clone();
            let row = index::index_parsed(&path.to_string_lossy(), source, parsed).map(|(row, _)| row);
            let mut found = BTreeMap::new();
            parse::for_each_line(path, |line| { if let Ok(v) = serde_json::from_str::<Value>(line) { fields(&v, "", &mut found); } })?;
            let fields: Vec<_> = found.into_iter().map(|(path, (count, example))| json!({"path":path,"count":count,"example":example})).collect();
            Ok(json!({"path":path.to_string_lossy(), "source":source.as_str(), "row":row, "events":events, "fields":fields}))
        })();
        match result { Ok(v) => sessions.push(v), Err(e) => errors.push(format!("{}: {e:#}", path.display())) }
    }
    println!("{}", json!({"sessions":sessions,"errors":errors}));
    Ok(())
}

//! Address search through OpenStreetMap's Nominatim.
//!
//! Only the text of the query leaves the machine, and only when the user
//! asks for a search. Nominatim's usage policy applies: at most one request
//! per second, an identifying User-Agent, and no bulk use. Results are cached
//! in memory for the life of the process.

use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const ENDPOINT: &str = "https://nominatim.openstreetmap.org/search";
const USER_AGENT: &str = concat!(
    "tametable/",
    env!("CARGO_PKG_VERSION"),
    " (local campaign tool)"
);
const MIN_INTERVAL: Duration = Duration::from_millis(1100);

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Hit {
    /// Full display name, e.g. "Musée du Louvre, Paris, France".
    pub label: String,
    pub lat: f64,
    pub lon: f64,
    /// OSM category, e.g. "tourism/museum".
    pub kind: String,
}

static LAST_CALL: Mutex<Option<Instant>> = Mutex::new(None);
static CACHE: Mutex<Option<HashMap<String, Vec<Hit>>>> = Mutex::new(None);

/// Turns the JSON array Nominatim returns into hits; entries without usable
/// coordinates are skipped.
pub fn parse(body: &str) -> Result<Vec<Hit>, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("bad geocoder reply: {e}"))?;
    let arr = v.as_array().ok_or("bad geocoder reply: not a list")?;
    Ok(arr
        .iter()
        .filter_map(|o| {
            let num = |k: &str| o.get(k)?.as_str()?.parse::<f64>().ok();
            let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("");
            Some(Hit {
                label: s("display_name").to_string(),
                lat: num("lat")?,
                lon: num("lon")?,
                kind: format!("{}/{}", s("category"), s("type")),
            })
        })
        .collect())
}

/// Blocking search (waits to respect the rate limit).
pub fn search_blocking(query: &str, limit: usize) -> Result<Vec<Hit>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(vec![]);
    }
    let key = format!("{limit}:{}", query.to_lowercase());
    if let Some(hit) = CACHE.lock().unwrap().as_ref().and_then(|c| c.get(&key)) {
        return Ok(hit.clone());
    }
    {
        let mut last = LAST_CALL.lock().unwrap();
        if let Some(t) = *last {
            let wait = MIN_INTERVAL.saturating_sub(t.elapsed());
            std::thread::sleep(wait);
        }
        *last = Some(Instant::now());
    }
    let mut res = ureq::get(ENDPOINT)
        .header("User-Agent", USER_AGENT)
        .query("q", query)
        .query("format", "jsonv2")
        .query("limit", limit.to_string())
        .call()
        .map_err(|e| format!("geocoder unreachable: {e}"))?;
    let body = res
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("geocoder reply unreadable: {e}"))?;
    let hits = parse(&body)?;
    CACHE
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(key, hits.clone());
    Ok(hits)
}

pub async fn search(query: String, limit: usize) -> Result<Vec<Hit>, String> {
    tokio::task::spawn_blocking(move || search_blocking(&query, limit))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nominatim_reply() {
        let body = r#"[{"lat":"48.8606","lon":"2.3376","display_name":"Musée du Louvre, Paris","category":"tourism","type":"museum"},
                       {"lat":"x","lon":"1","display_name":"bad"}]"#;
        let hits = parse(body).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].lat, 48.8606);
        assert_eq!(hits[0].kind, "tourism/museum");
        assert!(parse("{}").is_err());
    }
}

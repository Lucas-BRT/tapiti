//! Shareable `/lab` URL permalink encoder & decoder (`?size=&seed=&preset=&p=<base64url>&v=3d`).

use crate::format::{size_from_name, size_label};
use serde_json::{Map, Value};
use tapiti_core::params::{Params, Size, params_of_size};
use tapiti_mesh::MaterialBiome;

#[derive(Clone, Debug)]
pub struct PermalinkState {
    pub size: Size,
    pub seed: u32,
    pub preset: Option<String>,
    pub params: Params,
    pub view_3d: bool,
    pub biome: MaterialBiome,
    pub tint_3d: bool,
    pub walk: bool,
}

/// Encodes the query string (`size=...&seed=...[&preset=...][&p=...][&v=3d]`) without leading `?`.
#[must_use]
pub fn encode_query(state: &PermalinkState) -> String {
    let base_params = state
        .preset
        .as_deref()
        .and_then(|slug| tapiti_schema::preset_params(slug, state.size))
        .unwrap_or_else(|| params_of_size(state.size));
    let base = serde_json::to_value(&base_params).unwrap_or(Value::Null);
    let cur = serde_json::to_value(&state.params).unwrap_or(Value::Null);
    let diff = json_diff(&base, &cur);

    let mut q = format!(
        "size={}&seed={}",
        size_label(state.size).to_ascii_lowercase(),
        state.seed
    );
    if let Some(slug) = &state.preset {
        q.push_str("&preset=");
        q.push_str(slug);
    }
    if let Some(diff_val) = diff
        && let Ok(raw) = serde_json::to_vec(&diff_val)
    {
        q.push_str("&p=");
        q.push_str(&base64url_encode(&raw));
    }
    if state.view_3d {
        q.push_str("&v=3d");
    }
    if state.biome != MaterialBiome::StoneDungeon {
        q.push_str("&mat=");
        q.push_str(state.biome.slug());
    }
    if state.tint_3d {
        q.push_str("&tint=1");
    }
    if state.walk {
        q.push_str("&cam=walk");
    }
    q
}

/// Builds a full shareable `/lab` permalink URL.
#[must_use]
pub fn encode_url(base_url: &str, state: &PermalinkState) -> String {
    let trimmed = base_url.trim_end_matches('/');
    format!("{trimmed}/lab?{}", encode_query(state))
}

/// Parses a URL query string (with or without leading `?`) into a [`PermalinkState`].
#[must_use]
pub fn decode_query(query: &str) -> Option<PermalinkState> {
    let trimmed = query.trim().trim_start_matches('?');
    if trimmed.is_empty() {
        return None;
    }
    let mut size: Option<Size> = None;
    let mut seed: Option<u32> = None;
    let mut preset: Option<String> = None;
    let mut diff_b64: Option<String> = None;
    let mut view_3d = false;
    let mut biome: Option<MaterialBiome> = None;
    let mut tint_3d = false;
    let mut walk = false;

    for pair in trimmed.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        match k {
            "size" => size = size_from_name(v),
            "seed" => seed = v.parse::<u32>().ok(),
            "preset" if tapiti_schema::preset_by_slug(v).is_some() => {
                preset = Some(v.to_string());
            }
            "p" => diff_b64 = Some(v.to_string()),
            "v" => view_3d = v == "3d",
            "mat" => biome = MaterialBiome::from_slug(v),
            "tint" => tint_3d = v == "1" || v == "true",
            "cam" => walk = v == "walk",
            _ => {}
        }
    }

    let resolved_size = size.unwrap_or_else(|| {
        preset
            .as_deref()
            .and_then(tapiti_schema::preset_by_slug)
            .and_then(|p| size_from_name(p.default_size))
            .unwrap_or(Size::Small)
    });
    let mut params = preset
        .as_deref()
        .and_then(|slug| tapiti_schema::preset_params(slug, resolved_size))
        .unwrap_or_else(|| params_of_size(resolved_size));

    if let Some(encoded) = diff_b64
        && let Some(bytes) = base64url_decode(&encoded)
        && let Ok(patch) = serde_json::from_slice::<Value>(&bytes)
    {
        let mut merged = serde_json::to_value(&params).unwrap_or(Value::Null);
        json_merge(&mut merged, &patch);
        if let Ok(parsed) = serde_json::from_value::<Params>(merged)
            && parsed.validate().is_ok()
        {
            params = parsed;
        }
    }

    let resolved_biome = biome.unwrap_or_else(|| MaterialBiome::for_preset(preset.as_deref()));

    Some(PermalinkState {
        size: resolved_size,
        seed: seed.unwrap_or(1),
        preset,
        params,
        view_3d,
        biome: resolved_biome,
        tint_3d,
        walk,
    })
}

fn json_diff(base: &Value, cur: &Value) -> Option<Value> {
    if base == cur {
        return None;
    }
    if let (Value::Object(b), Value::Object(c)) = (base, cur) {
        let mut out = Map::new();
        for (k, cv) in c {
            match b.get(k) {
                Some(bv) => {
                    if let Some(d) = json_diff(bv, cv) {
                        out.insert(k.clone(), d);
                    }
                }
                None => {
                    out.insert(k.clone(), cv.clone());
                }
            }
        }
        return if out.is_empty() {
            None
        } else {
            Some(Value::Object(out))
        };
    }
    Some(cur.clone())
}

fn json_merge(dst: &mut Value, patch: &Value) {
    if let (Value::Object(d), Value::Object(p)) = (&mut *dst, patch) {
        for (k, pv) in p {
            if let Some(dv) = d.get_mut(k) {
                json_merge(dv, pv);
            } else {
                d.insert(k.clone(), pv.clone());
            }
        }
    } else {
        *dst = patch.clone();
    }
}

fn base64url_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let (chunks, rem) = data.as_chunks::<3>();
    for c in chunks {
        let n = (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2]);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
    }
    match rem {
        [a] => {
            let n = u32::from(*a) << 16;
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
        }
        [a, b] => {
            let n = (u32::from(*a) << 16) | (u32::from(*b) << 8);
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        }
        _ => {}
    }
    out
}

fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    let val = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some(u32::from(b - b'A')),
            b'a'..=b'z' => Some(u32::from(b - b'a' + 26)),
            b'0'..=b'9' => Some(u32::from(b - b'0' + 52)),
            b'-' | b'+' => Some(62),
            b'_' | b'/' => Some(63),
            _ => None,
        }
    };
    let bytes: Vec<u8> = input.bytes().filter(|&b| b != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let (chunks, rem) = bytes.as_chunks::<4>();
    for c in chunks {
        let n = (val(c[0])? << 18) | (val(c[1])? << 12) | (val(c[2])? << 6) | val(c[3])?;
        out.push(((n >> 16) & 0xff) as u8);
        out.push(((n >> 8) & 0xff) as u8);
        out.push((n & 0xff) as u8);
    }
    match rem {
        [] => {}
        [a, b] => {
            let n = (val(*a)? << 18) | (val(*b)? << 12);
            out.push(((n >> 16) & 0xff) as u8);
        }
        [a, b, c] => {
            let n = (val(*a)? << 18) | (val(*b)? << 12) | (val(*c)? << 6);
            out.push(((n >> 16) & 0xff) as u8);
            out.push(((n >> 8) & 0xff) as u8);
        }
        _ => return None,
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permalink_roundtrip_preserves_diff_and_view() {
        let mut p = params_of_size(Size::Medium);
        p.delta = 0.72;
        p.progression.enabled = true;
        let state = PermalinkState {
            size: Size::Medium,
            seed: 99,
            preset: None,
            params: p,
            view_3d: true,
            biome: MaterialBiome::ObsidianKeep,
            tint_3d: true,
            walk: true,
        };
        let q = encode_query(&state);
        assert!(q.contains("size=medium&seed=99"));
        assert!(q.contains("&p="));
        assert!(q.contains("&v=3d"));
        assert!(q.contains("&mat=obsidian"));
        assert!(q.contains("&tint=1"));
        assert!(q.contains("&cam=walk"));

        let decoded = decode_query(&q).expect("decode");
        assert_eq!(decoded.size, Size::Medium);
        assert_eq!(decoded.seed, 99);
        assert!(decoded.view_3d);
        assert_eq!(decoded.biome, MaterialBiome::ObsidianKeep);
        assert!(decoded.tint_3d);
        assert!(decoded.walk);
        assert!((decoded.params.delta - 0.72).abs() < 1e-9);
        assert!(decoded.params.progression.enabled);
    }
}

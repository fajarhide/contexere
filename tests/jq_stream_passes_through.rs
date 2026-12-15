//! `jq 'a, b, c'` prints several pretty JSON values one after another, and `head`
//! may cut the last one. That stream was read as text, routed to the `curl` filter
//! and cut in half under `[Partial signal]` (#1260).

use contexere::hooks::post_tool::process_payload;
use contexere::store::sqlite::Store;
use std::sync::Arc;

fn jq_stream() -> String {
    let keys: Vec<String> = (0..15).map(|i| format!("  \"field_{i}\"")).collect();
    let tiers: Vec<String> = (0..20)
        .map(|i| format!("    \"event_{i}\": {{\n      \"price\": {i}.5\n    }},"))
        .collect();
    format!(
        "4242\n[\n{}\n]\n{{\n  \"runs\": 120,\n  \"users\": 33\n}}\n{{\n  \"model\": \"PAY_PER_EVENT\",\n  \"pricingPerEvent\": {{\n{}\n",
        keys.join(",\n"),
        tiers.join("\n")
    )
}

#[test]
fn a_cut_jq_stream_after_curl_passes_through() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Arc::new(Store::open_path(&dir.path().join("c.db")).expect("temp store"));
    let content = jq_stream();
    let payload = serde_json::json!({
        "tool_name": "Bash",
        "tool_input": { "command": "curl -s \"https://api.example.com/v2/store?limit=3\" | jq '.total, (.items[0]|keys), .stats, .pricing' | head -60" },
        "tool_response": { "content": content },
    })
    .to_string();

    let out = process_payload(&payload, Some(store.clone()), None);

    assert!(
        out.is_none(),
        "a jq stream must reach the agent as printed: {out:?}"
    );
    let rows = store.passthrough_reasons(0);
    assert!(
        rows.iter().any(|(reason, _)| reason == "structured:json"),
        "the format gate must claim it, got: {rows:?}"
    );
}

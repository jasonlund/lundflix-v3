use laravel::http::client::{self, FakeHandler, HttpFake};
use laravel::testing::prelude::*;

pub fn owned_server(relay_uri: &str) -> serde_json::Value {
    json!([{ "provides": "server", "owned": true, "connections": [{ "uri": relay_uri, "relay": true }] }])
}

pub fn fake_server(answer: impl Into<FakeHandler>) -> HttpFake {
    client::fake()
        .with("clients.plex.tv/*", owned_server("https://plex.test:32400"))
        .with("plex.test*", answer)
        .prevent_stray_requests()
}

pub fn fake_libraries() -> HttpFake {
    client::fake()
        .with("clients.plex.tv/*", owned_server("https://plex.test:32400"))
        .prevent_stray_requests()
}

pub fn libraries(libraries: &[(&str, &str)]) -> serde_json::Value {
    let directory: Vec<_> = libraries
        .iter()
        .map(|(key, kind)| json!({ "key": key, "type": kind }))
        .collect();

    json!({ "MediaContainer": { "Directory": directory } })
}

pub fn items(metadata: serde_json::Value) -> serde_json::Value {
    json!({ "MediaContainer": { "Metadata": metadata } })
}

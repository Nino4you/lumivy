use lumivy_core::{
    create_hydrated_resource, create_resource_with_initial, provide_ssr_data, signal, use_ssr_data,
    ResourceState, Scope, SsrData, SSR_DATA_SCRIPT_ID,
};
use std::cell::Cell;
use std::rc::Rc;

#[test]
fn ssr_data_json_roundtrip_escapes_script_and_unicode() {
    let data = SsrData::new();
    data.insert("greeting", "Hallo \"Welt\" \\\n\t</script><img onerror=1>&");
    data.insert("emoji_surrogate", "𝄞 ümlaut");

    let tag = data.to_script_tag();
    assert!(tag.starts_with(&format!(
        "<script id=\"{SSR_DATA_SCRIPT_ID}\" type=\"application/json\">"
    )));
    assert!(tag.ends_with("</script>"));
    // No unescaped `</script>` inside the JSON payload itself.
    let inner = &tag["<script id=\"__lumivy_ssr_data__\" type=\"application/json\">".len()
        ..tag.len() - "</script>".len()];
    assert!(!inner.contains("</script>"));
    assert!(!inner.contains('<'));
    assert!(!inner.contains('>'));
    assert!(!inner.contains('&'));

    let parsed = SsrData::from_json(inner).expect("valid JSON");
    assert_eq!(parsed.len(), 2);
    assert_eq!(
        parsed.get("greeting").as_deref(),
        Some("Hallo \"Welt\" \\\n\t</script><img onerror=1>&")
    );
    assert_eq!(parsed.get("emoji_surrogate").as_deref(), Some("𝄞 ümlaut"));
}

#[test]
fn resource_with_initial_skips_first_fetch_and_refetches_on_demand() {
    let fetches = Rc::new(Cell::new(0u32));
    let fetches_c = fetches.clone();
    let user_id = signal(1u32);

    let res = create_resource_with_initial(
        Some(Ok::<String, String>("preloaded-1".into())),
        move || user_id.get(),
        move |id, setter| {
            fetches_c.set(fetches_c.get() + 1);
            setter.resolve(format!("fetched-{id}"));
        },
    );

    assert_eq!(fetches.get(), 0);
    assert_eq!(res.state(), ResourceState::Ready("preloaded-1".into()));

    user_id.set(2);
    assert_eq!(fetches.get(), 1);
    assert_eq!(res.state(), ResourceState::Ready("fetched-2".into()));

    res.refetch();
    assert_eq!(fetches.get(), 2);
    assert_eq!(res.state(), ResourceState::Ready("fetched-2".into()));
}

#[test]
fn hydrated_resource_preserves_server_tag_and_consumes_client_payload() {
    // Server side: non-destructive read keeps entry intact for `to_script_tag`.
    let server_scope = Scope::new();
    let server_data = SsrData::new();
    server_data.insert("api_status", "SSR Ready");

    let tag = server_scope.run(|| {
        provide_ssr_data(server_data.clone());
        let fetches = Rc::new(Cell::new(0u32));
        let fetches_c = fetches.clone();
        let res = create_hydrated_resource::<_, _, String>(
            "api_status",
            || (),
            |s| Some(s.to_string()),
            move |_, setter| {
                fetches_c.set(fetches_c.get() + 1);
                setter.resolve("should-not-run".into());
            },
        );
        assert_eq!(fetches.get(), 0);
        assert_eq!(res.state(), ResourceState::Ready("SSR Ready".into()));
        server_data.to_script_tag()
    });
    server_scope.dispose();
    assert!(tag.contains("SSR Ready"));

    // Client side: `from_json` consumes entry once, skips initial fetch, runs on `refetch`.
    let json = &tag["<script id=\"__lumivy_ssr_data__\" type=\"application/json\">".len()
        ..tag.len() - "</script>".len()];
    let client_data = SsrData::from_json(json).expect("client parse");
    let client_scope = Scope::new();
    client_scope.run(|| {
        provide_ssr_data(client_data.clone());
        let fetches = Rc::new(Cell::new(0u32));
        let fetches_c = fetches.clone();
        let res = create_hydrated_resource::<_, _, String>(
            "api_status",
            || (),
            |s| Some(s.to_string()),
            move |_, setter| {
                let n = fetches_c.get() + 1;
                fetches_c.set(n);
                setter.resolve(format!("Client Fetch #{n}"));
            },
        );
        assert_eq!(fetches.get(), 0);
        assert_eq!(res.state(), ResourceState::Ready("SSR Ready".into()));
        assert!(use_ssr_data().unwrap().is_empty());

        res.refetch();
        assert_eq!(fetches.get(), 1);
        assert_eq!(res.state(), ResourceState::Ready("Client Fetch #1".into()));
    });
    client_scope.dispose();
}

#[test]
fn ssr_data_large_payload_roundtrip_with_unicode_and_escapes() {
    let data = SsrData::new();
    let n = if cfg!(miri) { 30 } else { 200 };
    for i in 0..n {
        let key = format!("k_{i:03}_café");
        let val = format!(
            "payload-{i}: \"quotes\" & <tag> \\ backslash \n newline \t tab 𝄞 ümlaut {}",
            "x".repeat(60)
        );
        data.insert(key, val);
    }
    let tag = data.to_script_tag();
    let prefix = format!("<script id=\"{SSR_DATA_SCRIPT_ID}\" type=\"application/json\">");
    assert!(tag.starts_with(&prefix));
    assert!(tag.ends_with("</script>"));
    let json = &tag[prefix.len()..tag.len() - "</script>".len()];
    assert!(json.len() > n * 100);
    assert!(!json.contains('<'));
    assert!(!json.contains('>'));
    assert!(!json.contains('&'));

    let parsed = SsrData::from_json(json).expect("large valid JSON");
    assert_eq!(parsed.len(), n);
    for i in 0..n {
        let key = format!("k_{i:03}_café");
        let expected = format!(
            "payload-{i}: \"quotes\" & <tag> \\ backslash \n newline \t tab 𝄞 ümlaut {}",
            "x".repeat(60)
        );
        assert_eq!(parsed.get(&key).as_deref(), Some(expected.as_str()));
    }
}

#[test]
fn ssr_data_overwrite_take_and_empty_json() {
    let empty = SsrData::from_json("  { }  ").expect("empty json");
    assert!(empty.is_empty());
    assert_eq!(empty.len(), 0);
    assert_eq!(empty.to_json(), "{}");
    assert_eq!(empty.to_script_tag(), "");

    let dup = SsrData::from_json(r#"{"a":"1","b":"2","a":"3"}"#).expect("dup keys");
    assert_eq!(dup.len(), 2);
    assert_eq!(dup.get("a").as_deref(), Some("3"));
    assert_eq!(dup.take("b").as_deref(), Some("2"));
    assert_eq!(dup.len(), 1);
    assert_eq!(dup.take("b"), None);

    let other = SsrData::new();
    other.insert("a", "3");
    assert_eq!(dup, other);
}

use lumivy_core::task::{block_on, run_until_stalled};
use lumivy_core::{spawn_local, transfer, Transfer};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

#[derive(Debug, Clone, PartialEq)]
struct Item {
    id: u64,
    name: String,
    price: f64,
    tags: Vec<String>,
    note: Option<String>,
    kind: Kind,
}
transfer!(Item {
    id,
    name,
    price,
    tags,
    note,
    kind
});

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Book,
    Game,
}
transfer!(
    enum Kind {
        Book,
        Game,
    }
);

#[test]
fn struct_roundtrip_skips_unknown_and_defaults_missing_options() {
    let item = Item {
        id: 9,
        name: "Quote \" and \\ and \n and </script> and \u{2028}".into(),
        price: 12.5,
        tags: vec!["a".into(), "ü".into()],
        note: Some("ok".into()),
        kind: Kind::Game,
    };
    let json = item.to_transfer();
    assert!(!json.contains("</script>"));
    assert!(!json.contains('\u{2028}'));
    assert_eq!(Item::from_transfer(&json), Some(item.clone()));

    let loose = r#" { "extra": {"x":[1,2,{"y":null}]}, "kind":"Book", "id": 1,
        "name":"n", "price": -1e3, "tags": [] } "#;
    let parsed = Item::from_transfer(loose).expect("parses");
    assert_eq!(parsed.note, None);
    assert_eq!(parsed.price, -1000.0);
    assert_eq!(parsed.kind, Kind::Book);
}

#[test]
fn rejects_bad_input() {
    assert_eq!(u8::from_transfer("300"), None);
    assert_eq!(String::from_transfer("\"open"), None);
    assert_eq!(Vec::<u32>::from_transfer("[1,2"), None);
    assert_eq!(u32::from_transfer("1 2"), None, "trailing data");
    assert_eq!(Kind::from_transfer("\"Movie\""), None);
    assert_eq!(Item::from_transfer(r#"{"id":1}"#), None, "missing field");
}

#[test]
fn std_types_roundtrip() {
    let v: (i32, bool, Option<char>) = (-4, true, Some('x'));
    assert_eq!(
        <(i32, bool, Option<char>)>::from_transfer(&v.to_transfer()),
        Some(v)
    );
    let mut map = BTreeMap::new();
    map.insert("k".to_string(), vec![1u8, 2]);
    assert_eq!(BTreeMap::from_transfer(&map.to_transfer()), Some(map));
    let ok: Result<u32, String> = Ok(3);
    let err: Result<u32, String> = Err("no".into());
    assert_eq!(ok.to_transfer(), r#"{"ok":3}"#);
    assert_eq!(Result::from_transfer(&err.to_transfer()), Some(err));
    assert_eq!(
        String::from_transfer(r#""\ud83d\ude00 \u00fc""#),
        Some("\u{1F600} ü".into())
    );
    assert!(f64::from_transfer(&f64::NAN.to_transfer())
        .unwrap()
        .is_nan());
}

struct Gate(Rc<Cell<bool>>, Rc<RefCell<Option<Waker>>>);

impl Future for Gate {
    type Output = ();
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.0.get() {
            Poll::Ready(())
        } else {
            *self.1.borrow_mut() = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

#[test]
fn spawn_runs_on_wake_and_abort_drops() {
    let open = Rc::new(Cell::new(false));
    let waker = Rc::new(RefCell::new(None));
    let done = Rc::new(Cell::new(0));

    let d = done.clone();
    let gate = Gate(open.clone(), waker.clone());
    let task = spawn_local(async move {
        gate.await;
        d.set(d.get() + 1);
    });
    run_until_stalled();
    assert!(task.is_pending());
    assert_eq!(done.get(), 0);

    open.set(true);
    waker.borrow_mut().take().unwrap().wake();
    run_until_stalled();
    assert_eq!(done.get(), 1);
    assert!(!task.is_pending());

    let d = done.clone();
    let gate = Gate(Rc::new(Cell::new(false)), Rc::new(RefCell::new(None)));
    let task = spawn_local(async move {
        gate.await;
        d.set(100);
    });
    run_until_stalled();
    task.abort();
    assert!(!task.is_pending());
    run_until_stalled();
    assert_eq!(done.get(), 1);
}

#[test]
fn nested_spawn_and_block_on() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let l = log.clone();
    spawn_local(async move {
        l.borrow_mut().push(1);
        let l2 = l.clone();
        spawn_local(async move { l2.borrow_mut().push(2) });
    });
    let v = block_on(async { 40 + 2 });
    run_until_stalled();
    assert_eq!(v, 42);
    assert_eq!(*log.borrow(), vec![1, 2]);
}

#[test]
fn deeply_nested_json_is_rejected_without_recursing() {
    for (open, close) in [("[", "]"), ("{\"a\":", "}")] {
        let nested = |n: usize| {
            format!(
                "{{\"unknown\":{}1{},\"x\":2}}",
                open.repeat(n),
                close.repeat(n)
            )
        };
        assert_eq!(Point::from_transfer(&nested(127)), Some(Point { x: 2 }));
        assert_eq!(Point::from_transfer(&nested(128)), None);
        assert_eq!(Point::from_transfer(&nested(1_000_000)), None);
        let unclosed = format!("{{\"unknown\":{}", open.repeat(100_000));
        assert_eq!(Point::from_transfer(&unclosed), None);
    }
    // Siblings do not add up.
    let flat = format!("[{}[1]]", "[1],".repeat(500));
    assert_eq!(Vec::<Vec<u8>>::from_transfer(&flat).unwrap().len(), 501);
    let pairs = format!("[{}[1,2]]", "[1,2],".repeat(500));
    assert_eq!(Vec::<(u8, u8)>::from_transfer(&pairs).unwrap().len(), 501);
}

#[derive(Debug, PartialEq)]
struct Tree {
    children: Vec<Tree>,
}
transfer!(Tree { children });

#[test]
fn recursive_types_stop_at_the_depth_limit() {
    let json = |n: usize| "{\"children\":[".repeat(n) + &"]}".repeat(n);
    assert!(Tree::from_transfer(&json(64)).is_some());
    assert_eq!(Tree::from_transfer(&json(65)), None);
    assert_eq!(Tree::from_transfer(&json(100_000)), None);
}

#[derive(Debug, PartialEq)]
struct Point {
    x: u32,
}
transfer!(Point { x });

#[test]
fn hash_maps_and_long_tuples_round_trip() {
    let map: std::collections::HashMap<String, u8> = [("b", 2), ("a", 1), ("c", 3)]
        .map(|(k, v)| (k.to_string(), v))
        .into();
    let json = map.to_transfer();
    assert_eq!(json, r#"{"a":1,"b":2,"c":3}"#);
    assert_eq!(Transfer::from_transfer(&json), Some(map));

    let eight = (1u8, true, 'x', 4i64, "s".to_string(), 6.5f64, (), Some(8u8));
    let json = eight.to_transfer();
    assert_eq!(json, r#"[1,true,"x",4,"s",6.5,null,8]"#);
    assert_eq!(Transfer::from_transfer(&json), Some(eight));
}

#[test]
fn batch_returns_the_result() {
    let n = lumivy_core::signal(1);
    let old = lumivy_core::batch(|| {
        let old = n.get_untracked();
        n.set(2);
        old
    });
    assert_eq!((old, n.get_untracked()), (1, 2));
}

#[derive(Clone, Debug, PartialEq)]
enum Reply {
    Empty,
    Text(String),
    Many(Vec<Reply>),
    Limit { max: u32, hint: Option<String> },
}
transfer!(
    enum Reply {
        Empty,
        Text(text),
        Many(items),
        Limit { max, hint },
    }
);

#[test]
fn enums_with_data_round_trip() {
    let all = Reply::Many(vec![
        Reply::Empty,
        Reply::Text("a \"b\" <c>".into()),
        Reply::Limit { max: 3, hint: None },
        Reply::Limit {
            max: 4,
            hint: Some("x".into()),
        },
    ]);
    let json = all.to_transfer();
    assert!(json.starts_with(r#"{"Many":["Empty",{"Text":"#), "{json}");
    assert_eq!(Reply::from_transfer(&json), Some(all));
    assert_eq!(
        Reply::from_transfer(r#"{"Limit":{"max":1,"new":[1]}}"#),
        Some(Reply::Limit { max: 1, hint: None })
    );
}

#[test]
fn enums_with_data_reject_the_wrong_shape() {
    for bad in [
        r#""Text""#,
        r#"{"Empty":null}"#,
        r#"{"Text":5}"#,
        r#"{"Limit":{"hint":"x"}}"#,
        r#"{"Nope":1}"#,
        "{}",
        "5",
        "",
    ] {
        assert_eq!(Reply::from_transfer(bad), None, "{bad}");
    }
}

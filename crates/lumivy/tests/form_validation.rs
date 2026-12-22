use lumivy::form::{rules, Form};
use lumivy::{signal, Effect, Scope};

#[test]
fn rules_run_in_order_and_errors_show_after_touch_or_submit() {
    Scope::new().run(|| {
        let form = Form::new();
        let name = form.field(
            String::new(),
            [
                rules::required("required"),
                rules::min_len(3, "short"),
                rules::max_len(5, "long"),
            ],
        );
        assert_eq!(name.error().as_deref(), Some("required"));
        assert_eq!(name.visible_error(), None, "untouched");
        assert!(!name.invalid());

        name.touch();
        assert_eq!(name.visible_error().as_deref(), Some("required"));
        name.value.set("ab".into());
        assert_eq!(name.visible_error().as_deref(), Some("short"));
        name.value.set("abcdef".into());
        assert_eq!(name.error().as_deref(), Some("long"));
        name.value.set("abcd".into());
        assert!(name.is_valid());

        name.reset(String::new());
        assert!(!name.touched.get());
        assert_eq!(name.visible_error(), None);
    });
}

#[test]
fn submit_reveals_all_errors_and_reports_validity() {
    Scope::new().run(|| {
        let form = Form::new();
        let email = form.field(String::new(), [rules::email("mail")]);
        let terms = form.field(false, [rules::checked("terms")]);
        let age = form.field(10u32, [rules::range(18, 130, "age")]);

        let valid_runs = signal(0);
        let _e = Effect::new(move || {
            let _ = form.is_valid();
            valid_runs.update(|n| *n += 1);
        });

        assert!(email.is_valid(), "empty passes email()");
        assert!(!form.submit());
        assert!(form.submitted());
        assert_eq!(terms.visible_error().as_deref(), Some("terms"));
        assert_eq!(age.visible_error().as_deref(), Some("age"));

        email.value.set("not mail".into());
        assert_eq!(email.visible_error().as_deref(), Some("mail"));
        email.value.set("a@b.de".into());
        terms.value.set(true);
        age.value.set(30);
        assert!(form.is_valid());
        assert!(form.submit());
        assert!(valid_runs.get_untracked() >= 2, "is_valid is reactive");

        form.reset_submitted();
        assert!(!form.submitted());
    });
}

#[test]
fn cross_field_and_server_errors() {
    Scope::new().run(|| {
        let form = Form::new();
        let pw = form.field(String::new(), [rules::min_len(8, "short")]);
        let repeat = form.field_with(String::new(), move |v: &String| {
            pw.value.with(|p| (p != v).then(|| "mismatch".to_string()))
        });
        pw.value.set("secret123".into());
        assert_eq!(repeat.error().as_deref(), Some("mismatch"));
        repeat.value.set("secret123".into());
        assert!(repeat.is_valid());
        pw.value.set("secret1234".into());
        assert_eq!(
            repeat.error().as_deref(),
            Some("mismatch"),
            "tracks other field"
        );

        let user = form.field(String::from("ada"), [rules::required("required")]);
        user.set_error("taken");
        assert_eq!(user.visible_error().as_deref(), Some("taken"));
        assert!(!form.is_valid());
        user.value.set("ada2".into());
        assert_eq!(user.error(), None, "server error cleared by a new value");
    });
}

#[test]
fn email_rule_edge_cases() {
    let rule = rules::email::<String>("bad");
    for ok in ["a@b.co", " x.y@sub.example.org "] {
        assert_eq!(rule(&ok.to_string()), None, "{ok}");
    }
    for bad in ["a@b", "@b.de", "a@.de", "a@b.de.", "a b@c.de", "a@b@c.de"] {
        assert_eq!(rule(&bad.to_string()).as_deref(), Some("bad"), "{bad}");
    }
    let custom = rules::custom(|v: &i32| v % 2 == 0, "odd");
    assert_eq!(custom(&3).as_deref(), Some("odd"));
}

#[test]
fn a_field_leaves_the_form_with_its_branch() {
    use lumivy::{show, testing::mount, view};

    let form = Form::new();
    let name = form.field("Ada".to_string(), [rules::required("name")]);
    let company = signal(false);
    let ui = mount(&show(
        move || company.get(),
        move || {
            let vat = form.field(String::new(), [rules::required("vat")]);
            view! { <input bind:value={vat.value} /> }
        },
    ));
    let seen = signal(Vec::new());
    let _e = Effect::new(move || {
        let valid = form.is_valid();
        seen.update(|s| s.push(valid));
    });
    assert!(form.submit());
    for _ in 0..3 {
        company.set(true);
        assert!(!form.submit(), "the open branch counts");
        company.set(false);
        assert!(form.submit(), "the closed branch does not");
    }
    assert!(seen.with_untracked(|s| s.len() >= 7 && s.last() == Some(&true)));
    name.value.set(String::new());
    assert!(!form.is_valid());
    drop(ui);
}

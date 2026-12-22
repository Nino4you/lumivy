//! WASM browser entry: hydrates the SSR-rendered DOM inside `#app` and
//! attaches browser history (`popstate`) to the `Scope`. On `/islands` it
//! hydrates only the islands.

pub mod app;
pub mod guestbook;
pub mod islands;
pub mod report;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    let path = web_sys::window()
        .and_then(|w| w.location().pathname().ok())
        .unwrap_or_else(|| "/".into());
    let probe = path == "/islands"
        && web_sys::window()
            .and_then(|w| w.location().search().ok())
            .is_some_and(|search| {
                search
                    .trim_start_matches('?')
                    .split('&')
                    .any(|part| part == "__resource_probe=1")
            });
    if probe {
        return;
    }
    // The islands page hydrates its islands only, not the whole app.
    if path == "/islands" {
        islands::registry().start();
        islands::handler_registry().start();
        return;
    }
    mount(
        lumivy::router::browser::current_path(),
        lumivy::read_ssr_data(),
    );
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
#[doc(hidden)]
pub fn __lumivy_resource_probe() -> u32 {
    use lumivy::{create_resource, signal, ResourceSetter, Scope};
    use std::cell::Cell;
    use std::rc::Rc;
    let scope = Scope::new();
    let source = signal(String::new());
    let cancels = Rc::new(Cell::new(0u32));
    let counts = Rc::clone(&cancels);
    let res = scope.run(|| {
        create_resource(
            move || source.get(),
            move |value: String, _setter: ResourceSetter<String, String>| {
                let counter = Rc::clone(&counts);
                let _inner = create_resource(
                    move || value.clone(),
                    move |_, setter: ResourceSetter<String, String>| {
                        let counter = Rc::clone(&counter);
                        setter.on_cancel(move || counter.set(counter.get() + 1));
                    },
                );
            },
        )
    });
    res.refetch();
    let after_refetch = cancels.get();
    scope.dispose_all();
    after_refetch * 100 + cancels.get()
}

#[cfg(target_arch = "wasm32")]
fn mount(path: String, ssr: lumivy::SsrData) {
    let path_for_build = path.clone();
    let build = move || {
        lumivy::provide_ssr_data(ssr);
        let (page, router, _) = app::build_app(&path_for_build, true);
        router.attach_popstate(lumivy::current_scope().expect("app scope"));
        page
    };
    let has_html = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("app"))
        .and_then(|root| root.first_element_child())
        .is_some();
    let mounted = if has_html {
        lumivy::hydrate_app_auto("app", build)
    } else {
        lumivy::mount_app("app", build)
    };
    mounted
        .unwrap_or_else(|message| panic!("{message}"))
        .forget();
}

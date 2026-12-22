use lumivy::server::{ServerFnError, ServerFnErrorKind, ServerFns};
use lumivy::task::block_on;
use lumivy::{server_fn, transfer, Transfer};
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq)]
pub struct Todo {
    pub id: u32,
    pub title: String,
    pub done: bool,
}
transfer!(Todo { id, title, done });

static TODOS: Mutex<Vec<Todo>> = Mutex::new(Vec::new());

server_fn! {
    /// Add a todo and return it with its id.
    pub async fn add_todo(title: String, done: Option<bool>) -> Result<Todo, ServerFnError> {
        if title.trim().is_empty() {
            return Err("title is empty".into());
        }
        let mut todos = TODOS.lock().unwrap();
        let todo = Todo { id: todos.len() as u32 + 1, title, done: done.unwrap_or(false) };
        todos.push(todo.clone());
        Ok(todo)
    }
}

server_fn! {
    async fn count() -> Result<usize, ServerFnError> {
        Ok(TODOS.lock().unwrap().len())
    }
}

fn fns() -> ServerFns {
    ServerFns::new()
        .with(add_todo::route())
        .with(count::route())
}

#[test]
fn routes_have_distinct_module_paths() {
    assert_eq!(add_todo::PATH, "/_lumivy/fn/server_fn::add_todo");
    assert_eq!(count::PATH, "/_lumivy/fn/server_fn::count");
    let paths: Vec<_> = fns().paths().collect();
    assert_eq!(paths, vec![add_todo::PATH, count::PATH]);
}

#[test]
fn calls_decode_args_and_encode_results() {
    let fns = fns();
    let reply = block_on(
        fns.call(add_todo::PATH, r#"{"title":"Milch <kaufen>"}"#.into())
            .unwrap(),
    );
    let parsed = Result::<Todo, ServerFnError>::from_transfer(&reply).unwrap();
    let todo = parsed.unwrap();
    assert_eq!(todo.title, "Milch <kaufen>");
    assert!(!todo.done, "missing Option argument is None");
    assert!(!reply.contains('<'));

    let reply = block_on(
        fns.call(add_todo::PATH, r#"{"title":"  "}"#.into())
            .unwrap(),
    );
    assert_eq!(reply, r#"{"err":"title is empty"}"#);

    let reply = block_on(fns.call(count::PATH, "{}".into()).unwrap());
    assert!(reply.starts_with(r#"{"ok":"#), "{reply}");
}

#[test]
fn bad_requests_get_errors_not_panics() {
    let fns = fns();
    let reply = block_on(fns.call(add_todo::PATH, r#"{"title":5}"#.into()).unwrap());
    assert_eq!(reply, r#"{"err":"invalid arguments"}"#);
    let reply = block_on(fns.call(add_todo::PATH, "not json".into()).unwrap());
    assert_eq!(reply, r#"{"err":"invalid arguments"}"#);
    assert!(fns.call("/_lumivy/fn/nope", "{}".into()).is_none());
}

#[test]
fn direct_calls_run_the_body_on_the_server() {
    let todo = block_on(add_todo("direkt".into(), Some(true))).unwrap();
    assert!(todo.done);
    assert!(block_on(count()).unwrap() >= 1);
}

#[derive(Clone, Debug, PartialEq)]
pub enum RenameError {
    NotFound,
    TooLong { max: u32 },
    Call(String),
}
transfer!(enum RenameError { NotFound, TooLong { max }, Call(message) });

impl From<ServerFnError> for RenameError {
    fn from(e: ServerFnError) -> Self {
        assert_eq!(e.kind(), ServerFnErrorKind::InvalidArguments);
        Self::Call(e.message)
    }
}

server_fn! {
    async fn rename(id: u32, title: String) -> Result<(), RenameError> {
        if id != 1 {
            return Err(RenameError::NotFound);
        }
        if title.len() > 5 {
            return Err(RenameError::TooLong { max: 5 });
        }
        Ok(())
    }
}

#[test]
fn own_error_types_travel_as_json() {
    let fns = ServerFns::new().with(rename::route());
    let call = |body: &str| block_on(fns.call(rename::PATH, body.into()).unwrap());

    assert_eq!(call(r#"{"id":1,"title":"ok"}"#), r#"{"ok":null}"#);
    assert_eq!(call(r#"{"id":2,"title":"ok"}"#), r#"{"err":"NotFound"}"#);
    let reply = call(r#"{"id":1,"title":"zu lang"}"#);
    assert_eq!(reply, r#"{"err":{"TooLong":{"max":5}}}"#);
    assert_eq!(
        Result::<(), RenameError>::from_transfer(&reply),
        Some(Err(RenameError::TooLong { max: 5 }))
    );
    assert_eq!(call("{}"), r#"{"err":{"Call":"invalid arguments"}}"#);
}

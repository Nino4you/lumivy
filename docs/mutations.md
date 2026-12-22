# Saving Data (`mutation`, `optimistic`)

A [`Resource`](reactivity.md#async-data-fetching-resourcet-e) loads data, a
mutation changes it. `mutation` runs the request and tracks whether it is
pending, its result and its error. `optimistic` shows the expected result until
the reply arrives and takes it back if the request fails.

```rust
use lumivy::server::ServerFnError;
use lumivy::{for_each, mutation, optimistic, server_fn, show, signal, transfer, view, View};

#[derive(Clone, Debug, PartialEq)]
struct Note {
    id: u64,
    text: String,
}
transfer!(Note { id, text });

server_fn! {
    async fn add_note(text: String) -> Result<Note, ServerFnError> {
        Ok(Note { id: 7, text })
    }
}

fn notes() -> View {
    let notes = signal(Vec::<Note>::new());
    let shown = optimistic(notes);
    let draft = signal(String::new());

    let add = mutation(add_note)
        .optimistic(shown, |list, text| {
            list.push(Note { id: u64::MAX - list.len() as u64, text: text.clone() });
        })
        .on_success(move |note, _| notes.update(|list| list.push(note.clone())))
        .on_error(move |_, text| draft.set(text.clone()));

    view! {
        <ul>{for_each(shown.as_signal(), |n| n.id, |n| view! { <li>{n.text}</li> })}</ul>
        <form on:submit={move || {
            add.run(draft.get_untracked());
            draft.set(String::new());
        }}>
            <input bind:value={draft} />
            <button>"Add"</button>
        </form>
        {show(move || add.error().is_some(), move || view! {
            <p role="alert">{move || add.error().map(|e| e.message).unwrap_or_default()}</p>
        })}
    }
}

fn main() {
    assert!(lumivy::render_app(notes).contains("<form"));
}
```

## `mutation`

`mutation(f)` takes an async function that returns a `Result`. It takes one
argument, so pass several as a tuple:
`mutation(|(id, title)| rename(id, title))`. The handle is `Copy`.

| Method | Meaning |
| --- | --- |
| `run(input)` | Start a run. Clears the last error. |
| `pending()` | At least one run waits for its reply (reactive). Use it for `disabled`. |
| `value()` | Result of the newest successful run (reactive). |
| `error()` | Last error since the newest run started (reactive). |
| `reset()` | Forget result and error. |
| `on_success(f)` | `f(&result, &input)` after a success. |
| `on_error(f)` | `f(&error, &input)` after each failure, once the change is taken back. |
| `refresh(resource)` | Reload a resource after a success. |
| `optimistic(shown, patch)` | Show a change right away. |

Runs may overlap, and `run` does not wait for the one before. The server can
receive overlapping requests in any order. Check `pending()` first if order
matters or a double click must not save twice.

A run goes on when the view that started it closes. Its hooks still run then.
Writes to signals of the closed view do nothing, but reads panic, so check
`Signal::is_alive` before you read one.

## `optimistic`

`optimistic(source)` gives a read-only view of a `Signal` or `Resource`. Show it
in place of the source: `get()`, `with(f)`, or `as_signal()` for `for_each` and
bindings. For a resource it holds a `ResourceState`, and patches apply while it
is `Ready`.

The source itself is never touched. Running changes are applied on top of its
current value, which has three effects:

- A failed run takes back only its own change. Other running changes and data
  that arrived meanwhile stay.
- The patch runs again whenever the source changes. It should depend only on
  its arguments.
- After a success the change goes away in the same update in which
  `on_success` writes the real value, so nothing flickers.

New list items need a key that no other item has.
`u64::MAX - list.len() as u64` works for numeric ids, also with several running
changes.

## Reloading instead of writing

With `refresh` the server's data replaces the change. The optimistic change
stays until the reload that contains it is done:

```rust,ignore
let notes = create_resource(|| (), |_, setter| {
    let task = spawn_local(async move {
        match list_notes().await {
            Ok(list) => setter.resolve(list),
            Err(e) => setter.reject(e.message),
        }
    });
    setter.on_cancel(move || task.abort());
});
let shown = optimistic(notes);
let add = mutation(add_note)
    .optimistic(shown, |list, text| list.push(Note::draft(list, text)))
    .refresh(notes);
```

`refresh` uses `Resource::revalidate()`, which keeps the current value on
screen while it loads. `Resource::refetch()` shows `Loading` instead. If the
reload fails, the resource shows its error.

When the resource switches to other data, for example another project, running
changes of the old data are not shown there.

## Testing

Native tests drive the request with `task::run_until_stalled()`:

```rust
use lumivy::{mutation, optimistic, signal, task};

let likes = signal(3);
let shown = optimistic(likes);
let like = mutation(|_: ()| async { Err::<(), _>("offline") }).optimistic(shown, |n, _| *n += 1);
like.run(());
assert_eq!(shown.get(), 4);
task::run_until_stalled();
assert_eq!((shown.get(), like.error()), (3, Some("offline")));
```

For forms that also work before or without WASM, see
[forms](forms.md#forms-without-wasm).

//! Run with `cargo run --example chat`, then open http://127.0.0.1:3000 in two
//! windows.

use tsunagi::{Error, Html, Params, Tsunagi, WebSocket, model};

#[model]
struct Message {
    #[t(min_length = 1, max_length = 20)]
    name: String,
    #[t(min_length = 1, max_length = 500)]
    text: String,
}

const PAGE: &str = r#"<!doctype html>
<meta charset="utf-8">
<title>tsunagi chat</title>
<style>
  body { font: 16px system-ui; max-width: 32rem; margin: 2rem auto; padding: 0 1rem }
  form { display: flex; gap: .5rem }
  input { font: inherit; padding: .4rem; min-width: 0 }
  [name=text] { flex: 1 }
</style>
<h1>tsunagi chat</h1>
<form>
  <input name="name" value="eel" size="8" aria-label="Name" required>
  <input name="text" placeholder="Say something" aria-label="Message" autofocus required>
</form>
<ul></ul>
<script>
  const socket = new WebSocket(`ws://${location.host}/rooms/lobby`)
  const show = ({ name, text }) => {
    const line = document.createElement('li')
    line.textContent = `${name}: ${text}`
    document.querySelector('ul').prepend(line)
  }
  socket.onmessage = (event) => show(JSON.parse(event.data))
  document.querySelector('form').onsubmit = (event) => {
    event.preventDefault()
    const message = Object.fromEntries(new FormData(event.target))
    socket.send(JSON.stringify(message))
    show(message)
    event.target.text.value = ''
  }
</script>
"#;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    tracing_subscriber::fmt().init();
    Tsunagi::new()
        .get("/", || Html(PAGE))
        .ws("/rooms/:room", |mut ws: WebSocket<Message>, room: Params<String>| async move {
            ws.subscribe(&*room);
            while let Some(message) = ws.recv().await? {
                ws.publish(&room, &message)?;
            }
            Ok::<_, Error>(())
        })
        .listen("127.0.0.1:3000")
        .await
}

# Wingsuit

Tell your PC what to do, and a model running on that same PC does it.

> "Yo, open Spotify and Notepad, then set the volume to 30%."

Wingsuit is an open, local take on [OpenAI's Skydive](https://openai.com/index/meet-skydive/), written in Rust.
It is an independent project, not affiliated with OpenAI or Thinking Machines.

![Wingsuit's home screen: a round attitude indicator above a message box](docs/home.png)

**Status: early.** It is being built in public, and it can click and type on your PC. Watch it while it works.

## What it does

- **Opens things without a model.** Plain requests such as "open this and that" run directly, with no model involved.
- **Works inside apps.** For anything else, the model reads the window as text through Windows UI Automation, then clicks, types and scrolls.
- **Talks and listens.** Type, or press `Ctrl+Shift+Space` and speak. Replies can be spoken.
- **Learns, if you let it.** It keeps facts you tell it, requests that worked and, only if you switch it on, which apps you use at which hour. You can see and delete all of it on the Memory page.
- **Steps aside.** While it works it shrinks to a small bar. Say or type something mid-task to change course.

## What keeps you in charge

The rules live in [plain Rust](crates/core/src/safety.rs), not in the prompt, so neither the model nor a web page it reads can argue with them.

- It asks before running a command, writing a file, or pressing a button that looks like it sends, deletes, buys or installs.
- It asks before unfamiliar key combinations, before `Enter` outside a search or document, and before opening any file that isn't a plain document.
- After it has read your screen or files, it asks before opening a link, because a link can carry data away.
- It refuses to type into password fields, read places that hold keys, or run a list of destructive commands.
- Moving your mouse while Wingsuit is using it stops the task. So does pressing `Esc` twice.
- It checks free memory before starting a model, and stops that model if the PC runs low.

![Wingsuit asking before it runs a command](docs/approve.png)

These checks work from labels, app names and word lists. They reduce risk; they cannot catch every harmful action. Don't leave it alone with anything you can't undo.

## Set it up

You need Windows 11, [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and a model server that speaks the OpenAI chat API with tool calling.

```powershell
git clone https://github.com/hi5ilay/wingsuit
cd wingsuit
cargo run --release -p wingsuit
```

The first launch walks you through the rest. Wingsuit looks for servers on the usual ports of llama.cpp (8080), LM Studio (1234), Ollama (11434) and Jan (1337).

It is designed around [Inkling 2 Mini](https://huggingface.co/thinkingmachines/Inkling-2-Mini). [Unsloth's guide](https://unsloth.ai/docs/models/inkling-2-mini) covers running it. A model that does not fit in your graphics memory uses system memory for the rest, and can starve other apps.

Voice files are optional and downloaded only when you press the button. Each is checked against a fixed SHA-256 before use.

| Part | Runs on | Download |
| --- | --- | --- |
| Listening | Moonshine and Silero, through sherpa-onnx | 112 MB |
| Speaking | The voice built into Windows | None |
| Natural voice | Supertonic, through sherpa-onnx | 85 MB |

## What is tested, and what is not

Tested on one Windows 11 PC:

- The unit tests, including the safety rules.
- A desktop test that reads, types into and clicks a real window.
- The app itself, from onboarding to approving a command, using a scripted stand-in for the model.

Not proven yet:

- A long task from start to finish with Inkling 2 Mini. It called tools correctly and opened an app, but the test PC ran out of memory before a full task finished.
- Listening and the natural voice with their real files.

## Limits

- Windows only.
- It cannot see pictures. Apps that expose no accessibility text, including many games, are out of reach.
- Listening understands English only. Typing works in any language your model knows.

## Your data

Everything is in `%APPDATA%\Wingsuit`. Wingsuit has no accounts and no analytics. What it reads goes to the model server you choose, and it warns you if that server is not on your PC.

## Work on it

```powershell
cargo test --workspace
cargo test -p wingsuit-core --test desktop -- --ignored   # takes over the keyboard for a few seconds
```

`crates/core` is the engine: safety, agent loop, memory and PC control. `crates/app` is the window and voice.

Licensed under [Apache 2.0](LICENSE).

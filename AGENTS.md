# Development rules

## Code

- Rust, no async runtime. Threads and channels where work runs in parallel.
- No plain `//` comments. Names explain the code. A one-line `///` or `//!` is fine for a public item or a module when the name is not enough.
- Full-word names: `context`, `arguments`, `directory`, `output`. No `ctx`, `args`, `dir`, `out`, and no one-letter names, closures included.
- No `unwrap`, `expect`, `panic` or `dbg!` outside tests. Errors are values with a message a person can act on.
- No `unsafe` outside small, named functions in the sandbox and process code.
- Files stay under 500 lines, functions under 60. Tests live in a `#[cfg(test)] mod tests` at the end of the file, or in a `tests.rs` next to it.
- Change only what the task needs, in the style of the code around it.

## Crates

Dependencies point down this list only:

```
wick       binary: command line, interface, config
plugins    hooks, MCP, plugin processes
tools      tools the model can call
agent      agent loop, permissions, sessions
wire       model protocols, streaming, HTTP
protocol   plugin protocol types
```

Add a third-party crate only when the same code by hand would be larger or riskier. Check the size of the release binary before and after.

## Checks

Run before every commit:

```sh
cargo xtask check
```

It runs formatting, clippy with warnings as errors, tests, the crate graph, line limits, the code style rules and the package limit. A change goes in only when everything is green.

New behaviour gets a test. Tool and agent tests run against temporary folders and a fake model server, never against a real provider.

## Commits

- One logical change per commit.
- Subject in the imperative, under 60 characters, no trailing period: `Add idle timeout to the stream reader`.
- A short body only when the reason is not obvious from the diff.
- No emoji, no tool or assistant attribution.

## Prompts

The system prompt lives in `crates/agent/src/prompt.md`. Keep it short and stable: the start of the prompt must not change between turns, so local servers can reuse their cache.

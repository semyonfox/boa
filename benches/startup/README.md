# Startup benchmark

Measures the work done on a script before its first instruction runs. The `scripts` benchmark
only times execution, so it can't see any of this.

```sh
benches/startup/fetch-corpus.sh                       # once, downloads the real scripts
cargo bench -p boa_benches --bench startup            # everything
cargo bench -p boa_benches --bench startup -- bundle  # cases whose name contains "bundle"
```

| Option | Meaning |
| --- | --- |
| `--real` | only the real scripts |
| `--phase NAME` | only `parse`, `scope`, `compile` or `total` |
| `--budget-ms N` | how long to repeat each phase, 400 by default |
| `--json PATH` | also write the results as JSON |
| `--no-fingerprint` | skip the bytecode hash |

## Phases

- `parse`: source text to AST, without scope analysis
- `scope`: working out which scope every name belongs to
- `compile`: AST to bytecode, including freeing the AST
- `total`: `Script::parse` then `Script::codeblock`, which is what an embedder pays

Each number is the best of all runs. Compare `Minstr` (millions of user space instructions)
first, because it barely moves between runs. It needs Linux with
`kernel.perf_event_paranoid` at 2 or lower. Instructions don't capture cache misses, so check
`ms` on a quiet machine before believing a win.

The `bytecode` line is a hash of the compiled output, nested functions included. A change that
only makes compilation faster must leave it alone.

## Cases

| Case | What it stresses |
| --- | --- |
| `globals` | many functions and variables at the top level |
| `bundle` | the same inside one wrapper function, like most bundler output |
| `modules` | many small scopes, guards against slowing those down |
| `nested` | long scope chains |
| `locals` | one function with many register allocated variables |
| `real` | `earley-boyer` from this repo, plus lodash, react-dom, three.js and TypeScript |

Generated cases run at `n` and `4n`. If the cost is linear, the second row is about four times
the first. If it is quadratic, it is about sixteen times.

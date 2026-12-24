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

## Results

`ddee16f3` (main) against this branch, on an 8 core cloud machine. The scripts from `jquery` down were
only measured once the tuning was done. All of them compile to the same bytecode.

`Minstr` is `total` from this benchmark. The time is for the first load in a fresh process and the
memory is what that load adds to the peak, both the median of three runs that alternate between the
two builds.

| Script | Minstr, main | branch | ms, main | branch | MB, main | branch |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| earley-boyer | 186 | 78.6 | 37.5 | 15.0 | 12.6 | 6.5 |
| lodash | 427 | 102 | 136 | 36.3 | 15.8 | 7.4 |
| react-dom | 1,422 | 288 | 273 | 64.4 | 44.8 | 16.9 |
| three | 1,552 | 526 | 284 | 119 | 59.6 | 32.7 |
| typescript | 26,187 | 3,000 | 4,511 | 763 | 414 | 156 |
| jquery | 187 | 79.1 | 39.4 | 24.9 | 9.8 | 6.0 |
| vue | 508 | 153 | 119 | 26.1 | 24.6 | 10.1 |
| chart | 481 | 180 | 111 | 43.6 | 26.6 | 11.8 |
| corejs | 571 | 271 | 95.8 | 53.6 | 23.8 | 14.3 |
| d3 | 1,294 | 287 | 263 | 54.4 | 41.2 | 16.9 |
| moment | 534 | 189 | 74.6 | 23.1 | 24.3 | 11.4 |
| echarts | 4,787 | 925 | 953 | 226 | 133 | 49.1 |
| mermaid | 25,990 | 2,043 | 4,051 | 390 | 325 | 106 |
| babel | 11,650 | 1,483 | 2,009 | 327 | 219 | 80.7 |
| plotly | 10,605 | 3,673 | 2,341 | 654 | 601 | 189 |

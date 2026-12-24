//! Benchmarks everything that happens to a script before its first instruction runs.
//!
//! See `benches/startup/README.md` for how to run it and read the output.
#![allow(unused_crate_dependencies, missing_docs)]
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::format_push_string
)]

use boa_engine::{
    Context, Source, ast::scope::Scope, interner::Interner, parser::Parser, script::Script,
    vm::CodeBlock,
};
use std::{
    alloc::{GlobalAlloc, Layout},
    collections::hash_map::DefaultHasher,
    fmt::Write,
    hash::{Hash, Hasher},
    hint::black_box,
    path::Path,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::{Duration, Instant},
};

#[cfg(all(target_arch = "x86_64", target_os = "linux", target_env = "gnu"))]
type Inner = tikv_jemallocator::Jemalloc;
#[cfg(all(target_arch = "x86_64", target_os = "linux", target_env = "gnu"))]
const INNER: Inner = tikv_jemallocator::Jemalloc;
#[cfg(not(all(target_arch = "x86_64", target_os = "linux", target_env = "gnu")))]
type Inner = std::alloc::System;
#[cfg(not(all(target_arch = "x86_64", target_os = "linux", target_env = "gnu")))]
const INNER: Inner = std::alloc::System;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

/// Counts allocations. Everything runs on one thread, so a plain load and store is enough and
/// costs far less than a locked add.
struct Counting(Inner);

#[global_allocator]
static ALLOC: Counting = Counting(INNER);

// SAFETY: every call is forwarded unchanged to the inner allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.store(ALLOCATIONS.load(Relaxed) + 1, Relaxed);
        // SAFETY: upheld by the caller.
        unsafe { self.0.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.store(ALLOCATIONS.load(Relaxed) + 1, Relaxed);
        // SAFETY: upheld by the caller.
        unsafe { self.0.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.store(ALLOCATIONS.load(Relaxed) + 1, Relaxed);
        // SAFETY: upheld by the caller.
        unsafe { self.0.realloc(ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: upheld by the caller.
        unsafe { self.0.dealloc(ptr, layout) }
    }
}

/// User space instructions retired, which barely moves between runs, unlike time.
struct Instructions {
    #[cfg(all(target_arch = "x86_64", target_os = "linux", target_env = "gnu"))]
    counter: Option<perf_event::Counter>,
}

impl Instructions {
    #[cfg(all(target_arch = "x86_64", target_os = "linux", target_env = "gnu"))]
    fn new() -> Self {
        let counter = perf_event::Builder::new(perf_event::events::Hardware::INSTRUCTIONS)
            .build()
            .ok();
        Self { counter }
    }
    #[cfg(not(all(target_arch = "x86_64", target_os = "linux", target_env = "gnu")))]
    fn new() -> Self {
        Self {}
    }

    fn start(&mut self) {
        #[cfg(all(target_arch = "x86_64", target_os = "linux", target_env = "gnu"))]
        if let Some(counter) = &mut self.counter {
            counter.reset().expect("could not reset the counter");
            counter.enable().expect("could not enable the counter");
        }
    }

    #[allow(clippy::unnecessary_wraps)]
    fn stop(&mut self) -> Option<u64> {
        #[cfg(all(target_arch = "x86_64", target_os = "linux", target_env = "gnu"))]
        if let Some(counter) = &mut self.counter {
            counter.disable().expect("could not disable the counter");
            return Some(counter.read().expect("could not read the counter"));
        }
        None
    }
}

#[derive(Clone, Copy)]
enum Phase {
    /// Source text to AST, with no scope analysis.
    Parse,
    /// Working out which scope every name belongs to.
    Scope,
    /// AST to bytecode, including freeing the AST.
    Compile,
    /// What an embedder pays: `Script::parse` followed by `Script::codeblock`.
    Total,
}

const PHASES: [(Phase, &str); 4] = [
    (Phase::Parse, "parse"),
    (Phase::Scope, "scope"),
    (Phase::Compile, "compile"),
    (Phase::Total, "total"),
];

struct Sample {
    time: Duration,
    instructions: Option<u64>,
    allocations: u64,
}

struct Bench {
    instructions: Instructions,
}

impl Bench {
    fn measure<T>(&mut self, f: impl FnOnce() -> T) -> (T, Sample) {
        let allocations = ALLOCATIONS.load(Relaxed);
        let start = Instant::now();
        self.instructions.start();
        let out = black_box(f());
        let instructions = self.instructions.stop();
        let time = start.elapsed();
        let allocations = ALLOCATIONS.load(Relaxed) - allocations;
        (
            out,
            Sample {
                time,
                instructions,
                allocations,
            },
        )
    }

    fn run(&mut self, phase: Phase, code: &str) -> Sample {
        match phase {
            Phase::Parse => {
                let mut interner = Interner::default();
                let mut parser = Parser::new(Source::from_bytes(code));
                // an indirect eval parses exactly like a script but skips scope analysis
                let (ast, sample) = self.measure(|| parser.parse_eval(false, &mut interner));
                ast.expect("script should parse");
                sample
            }
            Phase::Scope => {
                let mut interner = Interner::default();
                let (mut ast, _source) = Parser::new(Source::from_bytes(code))
                    .parse_eval(false, &mut interner)
                    .expect("script should parse");
                let scope = Scope::new_global();
                let (result, sample) = self.measure(|| ast.analyze_scope(&scope, &interner));
                result.expect("scopes should be valid");
                sample
            }
            Phase::Compile => {
                let context = &mut Context::default();
                let script = Script::parse(Source::from_bytes(code), None, context)
                    .expect("script should parse");
                let (result, sample) = self.measure(|| script.codeblock(context));
                result.expect("script should compile");
                sample
            }
            Phase::Total => {
                let context = &mut Context::default();
                let (result, sample) = self.measure(|| {
                    Script::parse(Source::from_bytes(code), None, context)?.codeblock(context)
                });
                result.expect("script should compile");
                sample
            }
        }
    }

    /// Repeats a phase and keeps the best of each number, since noise only ever adds.
    fn best(&mut self, phase: Phase, code: &str, budget: Duration) -> Sample {
        let start = Instant::now();
        let mut best = self.run(phase, code);
        let mut runs = 1;
        while runs < 2 || (start.elapsed() < budget && runs < 200) {
            let next = self.run(phase, code);
            best.time = best.time.min(next.time);
            best.instructions = best.instructions.min(next.instructions);
            best.allocations = best.allocations.min(next.allocations);
            runs += 1;
        }
        best
    }
}

/// Hash of the bytecode of a script and every function in it.
///
/// A change that is only meant to make compilation faster must not change this.
fn fingerprint(code: &str) -> u64 {
    fn visit(code: &CodeBlock, out: &mut String, hasher: &mut DefaultHasher) {
        out.clear();
        write!(out, "{code}").expect("writing to a string cannot fail");
        for line in out.lines() {
            // anonymous functions are printed with a process wide id
            if !line.contains("Compiled Output: [anon#") {
                line.hash(hasher);
            }
        }
        for function in code.nested_functions() {
            visit(function, out, hasher);
        }
    }
    let context = &mut Context::default();
    let code = Script::parse(Source::from_bytes(code), None, context)
        .and_then(|script| script.codeblock(context))
        .expect("script should compile");
    let mut hasher = DefaultHasher::new();
    visit(&code, &mut String::new(), &mut hasher);
    hasher.finish()
}

/// `n` functions and variables at the top level, each using a few of the others.
fn globals(n: usize) -> String {
    let mut out = String::new();
    for i in 0..n {
        let (a, b) = ((i * 7919 + 13) % n, (i * 104_729 + 7) % n);
        let _ = writeln!(out, "var v{i} = {i};");
        let _ = writeln!(out, "function f{i}(x) {{ return f{a}(x) + v{b}; }}");
    }
    out
}

/// The same inside one wrapper function, which is what most bundlers emit.
fn bundle(n: usize) -> String {
    format!("(function () {{\n{}}})();\n", globals(n))
}

/// `n` small modules with a handful of locals each, so no scope is ever large.
///
/// Guards against making small scopes slower to help large ones.
fn modules(n: usize) -> String {
    let mut out = String::from("var modules = {\n");
    for i in 0..n {
        let _ = writeln!(
            out,
            "{i}: function (module, exports, require) {{\n\
             var a = require({i}), b = a.b, c = b + 1;\n\
             function helper(x, y) {{ var z = x * y; return z + c; }}\n\
             for (var i = 0; i < c; i++) {{ let t = helper(i, b); exports[i] = t; }}\n\
             module.exports = {{ a: a, b: b, run: function (k) {{ return helper(k, c); }} }};\n\
             }},"
        );
    }
    out.push_str("};\n");
    out
}

/// Functions nested `n` deep, each reading names from the outermost one and its parent.
fn nested(n: usize) -> String {
    let mut out = String::from("function outer(root) {\n");
    for i in 0..n {
        let _ = writeln!(
            out,
            "var a{i} = root; function g{i}(p{i}) {{ root(p{i}, a{i});"
        );
    }
    for _ in 0..n {
        out.push('}');
    }
    out.push_str("}\n");
    out
}

/// One function with `n` locals that never leave it, so they all live in registers.
fn locals(n: usize) -> String {
    let mut out = String::from("function big(p) {\n");
    for i in 0..n {
        let prev = i.saturating_sub(1);
        if i == 0 {
            out.push_str("let x0 = p;\n");
        } else {
            let _ = writeln!(out, "let x{i} = x{prev} + p * {i};");
        }
    }
    out.push_str("}\n");
    out
}

struct Case {
    name: String,
    code: String,
}

type Generator = (&'static str, fn(usize) -> String, usize);

/// Each one runs at `n` and `4n`, which shows how the cost grows.
const GENERATED: [Generator; 5] = [
    ("globals", globals, 1_000),
    ("bundle", bundle, 1_000),
    ("modules", modules, 1_000),
    ("nested", nested, 50),
    ("locals", locals, 1_000),
];

fn cases(corpus_only: bool) -> Vec<Case> {
    let mut cases = Vec::new();
    if !corpus_only {
        for (name, generate, n) in GENERATED {
            for n in [n, n * 4] {
                cases.push(Case {
                    name: format!("{name}/{n}"),
                    code: generate(n),
                });
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![root.join("scripts/v8-benches/earley-boyer.js")];
    if let Ok(dir) = std::fs::read_dir(root.join("startup/corpus")) {
        let mut corpus: Vec<_> = dir
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "js"))
            .collect();
        corpus.sort();
        files.extend(corpus);
    } else {
        eprintln!("no corpus found, run benches/startup/fetch-corpus.sh to add real scripts");
    }
    for path in files {
        let name = path.file_stem().expect("a file").to_string_lossy();
        cases.push(Case {
            name: format!("real/{name}"),
            code: std::fs::read_to_string(&path).expect("script should be readable"),
        });
    }
    cases
}

fn run() {
    let mut filter = None;
    let mut json = None;
    let mut corpus_only = false;
    let mut fingerprints = true;
    let mut only_phase = None;
    let mut budget = Duration::from_millis(400);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = Some(args.next().expect("--json needs a path")),
            "--phase" => only_phase = Some(args.next().expect("--phase needs a name")),
            "--budget-ms" => {
                let ms = args.next().and_then(|ms| ms.parse().ok());
                budget = Duration::from_millis(ms.expect("--budget-ms needs a number"));
            }
            "--real" => corpus_only = true,
            "--no-fingerprint" => fingerprints = false,
            // passed by `cargo bench` and `cargo test`
            "--bench" | "--test" => {}
            _ => filter = Some(arg),
        }
    }

    let mut bench = Bench {
        instructions: Instructions::new(),
    };
    if bench.instructions.stop().is_none() {
        eprintln!("no instruction counter here, lower kernel.perf_event_paranoid to get one");
    }

    println!(
        "{:<18} {:<8} {:>10} {:>12} {:>12} {:>8}",
        "case", "phase", "ms", "Minstr", "allocs", "ns/byte"
    );
    let mut rows = Vec::new();
    for case in cases(corpus_only) {
        if filter.as_ref().is_some_and(|f| !case.name.contains(f)) {
            continue;
        }
        for (phase, phase_name) in PHASES {
            if only_phase.as_ref().is_some_and(|p| p != phase_name) {
                continue;
            }
            let sample = bench.best(phase, &case.code, budget);
            let ms = sample.time.as_secs_f64() * 1e3;
            println!(
                "{:<18} {phase_name:<8} {ms:>10.3} {:>12} {:>12} {:>8.1}",
                case.name,
                sample
                    .instructions
                    .map_or_else(|| "-".into(), |i| format!("{:.3}", i as f64 / 1e6)),
                sample.allocations,
                sample.time.as_nanos() as f64 / case.code.len() as f64,
            );
            rows.push(format!(
                "{{\"case\":\"{}\",\"phase\":\"{phase_name}\",\"bytes\":{},\"ms\":{ms:.4},\"instructions\":{},\"allocations\":{}}}",
                case.name,
                case.code.len(),
                sample.instructions.map_or_else(|| "null".into(), |i| i.to_string()),
                sample.allocations,
            ));
        }
        if fingerprints {
            let hash = fingerprint(&case.code);
            println!("{:<18} bytecode {hash:016x}", case.name);
            rows.push(format!(
                "{{\"case\":\"{}\",\"phase\":\"bytecode\",\"hash\":\"{hash:016x}\"}}",
                case.name
            ));
        }
    }
    if let Some(path) = json {
        std::fs::write(&path, format!("[\n{}\n]\n", rows.join(",\n")))
            .unwrap_or_else(|err| panic!("could not write {path}: {err}"));
    }
}

fn main() {
    // the parser and compiler recurse, and real bundles nest deeper than the default stack allows
    std::thread::Builder::new()
        .stack_size(512 * 1024 * 1024)
        .spawn(run)
        .expect("could not start the benchmark thread")
        .join()
        .expect("the benchmark thread panicked");
}

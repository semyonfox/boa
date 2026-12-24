//! Boa's implementation of ECMAScript's Scripts.
//!
//! This module contains the [`Script`] type, which represents a [**Script Record**][script].
//!
//! More information:
//!  - [ECMAScript reference][spec]
//!
//! [spec]: https://tc39.es/ecma262/#sec-scripts
//! [script]: https://tc39.es/ecma262/#sec-script-records

use std::path::{Path, PathBuf};

use rustc_hash::FxHashMap;

use boa_gc::{Finalize, Gc, GcRefCell, Trace};
use boa_parser::{Parser, Source, source::ReadChar};

use crate::{
    Context, HostDefined, JsResult, JsString, JsValue, Module, SpannedSourceText,
    bytecompiler::{ByteCompiler, Names, global_declaration_instantiation_context},
    environments::EnvironmentStack,
    js_string,
    realm::Realm,
    spanned_source_text::SourceText,
    vm::{ActiveRunnable, CallFrame, CallFrameFlags, CodeBlock},
};

/// ECMAScript's [**Script Record**][spec].
///
/// [spec]: https://tc39.es/ecma262/#sec-script-records
#[derive(Clone, Trace, Finalize)]
pub struct Script {
    inner: Gc<Inner>,
}

impl std::fmt::Debug for Script {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Script")
            .field("realm", &self.inner.realm.addr())
            .field("phase", &self.inner.phase.borrow())
            .field("loaded_modules", &self.inner.loaded_modules)
            .finish()
    }
}

// TODO: address size differences on the AST
#[allow(variant_size_differences)]
#[derive(Trace, Debug, Finalize)]
enum ScriptPhase {
    Ast {
        #[unsafe_ignore_trace]
        code: boa_ast::Script,
        /// Whether the scopes of `code` have been analyzed.
        analyzed: bool,
    },
    Codeblock(Gc<CodeBlock>),
}

#[derive(Trace, Finalize)]
struct Inner {
    realm: Realm,
    phase: GcRefCell<ScriptPhase>,
    source_text: SourceText,
    loaded_modules: GcRefCell<FxHashMap<JsString, Module>>,
    host_defined: HostDefined,
    path: Option<PathBuf>,
}

impl Script {
    /// Gets the realm of this script.
    #[must_use]
    pub fn realm(&self) -> &Realm {
        &self.inner.realm
    }

    /// Returns the [`ECMAScript specification`][spec] defined [`\[\[HostDefined\]\]`][`HostDefined`] field of the [`Module`].
    ///
    /// [spec]: https://tc39.es/ecma262/#script-record
    #[must_use]
    pub fn host_defined(&self) -> &HostDefined {
        &self.inner.host_defined
    }

    /// Gets the loaded modules of this script.
    pub(crate) fn loaded_modules(&self) -> &GcRefCell<FxHashMap<JsString, Module>> {
        &self.inner.loaded_modules
    }

    /// Abstract operation [`ParseScript ( sourceText, realm, hostDefined )`][spec].
    ///
    /// Parses the provided `src` as an ECMAScript script and analyzes its scopes, returning an
    /// error if any of the two steps fails.
    ///
    /// This is equivalent to calling [`Script::parse_without_scope_analysis`] followed by
    /// [`Script::analyze_scope`].
    ///
    /// [spec]: https://tc39.es/ecma262/#sec-parse-script
    pub fn parse<R: ReadChar>(
        src: Source<'_, R>,
        realm: Option<Realm>,
        context: &mut Context,
    ) -> JsResult<Self> {
        let script = Self::parse_without_scope_analysis(src, realm, context)?;
        script.analyze_scope(context)?;
        Ok(script)
    }

    /// Parses the provided `src` as an ECMAScript script, returning an error if parsing fails.
    ///
    /// Unlike [`Script::parse`], this doesn't analyze the scopes of the script. The analysis runs
    /// on the first call to [`Script::analyze_scope`], [`Script::codeblock`] or
    /// [`Script::evaluate`], so this only matters for callers that want to run the parsing and
    /// the scope analysis phases separately, e.g. to time each of them.
    pub fn parse_without_scope_analysis<R: ReadChar>(
        src: Source<'_, R>,
        realm: Option<Realm>,
        context: &mut Context,
    ) -> JsResult<Self> {
        let path = src.path().map(Path::to_path_buf);
        let mut parser = Parser::new(src);
        parser.set_identifier(context.next_parser_identifier());
        if context.is_strict() {
            parser.set_strict();
        }
        let (code, source) = parser.parse_script_without_scope_analysis(context.interner_mut())?;

        let source_text = SourceText::new(source);

        Ok(Self {
            inner: Gc::new(Inner {
                realm: realm.unwrap_or_else(|| context.realm().clone()),
                phase: GcRefCell::new(ScriptPhase::Ast {
                    code,
                    analyzed: false,
                }),
                source_text,
                loaded_modules: GcRefCell::default(),
                host_defined: HostDefined::default(),
                path,
            }),
        })
    }

    /// Analyzes the scopes of this script, returning an error if the analysis fails.
    ///
    /// This is a no-op if the scopes have already been analyzed, which is always the case for
    /// scripts created with [`Script::parse`].
    pub fn analyze_scope(&self, context: &mut Context) -> JsResult<()> {
        let mut phase = self.inner.phase.borrow_mut();
        let ScriptPhase::Ast { code, analyzed } = &mut *phase else {
            return Ok(());
        };
        if *analyzed {
            return Ok(());
        }

        code.analyze_scope(context.realm().scope(), context.interner())
            .map_err(|err| boa_parser::Error::ScopeAnalysis { err })?;
        *analyzed = true;

        if !context.optimizer_options().is_empty() {
            context.optimize_statement_list(code.statements_mut());
        }

        Ok(())
    }

    /// Compiles the codeblock of this script.
    ///
    /// This is a no-op if this has been called previously.
    pub fn codeblock(&self, context: &mut Context) -> JsResult<Gc<CodeBlock>> {
        self.analyze_scope(context)?;

        let cb = {
            let phase = self.inner.phase.borrow();
            let source = match &*phase {
                ScriptPhase::Codeblock(codeblock) => return Ok(codeblock.clone()),
                ScriptPhase::Ast { code, .. } => code,
            };

            let mut annex_b_function_names = Vec::new();

            global_declaration_instantiation_context(
                &mut annex_b_function_names,
                source,
                self.inner.realm.scope(),
                context,
            )?;

            let spanned_source_text = SpannedSourceText::new_source_only(self.get_source());

            let names = Names::new(context.interner());
            let mut compiler = ByteCompiler::new(
                js_string!("<main>"),
                source.strict(),
                false,
                self.inner.realm.scope().clone(),
                self.inner.realm.scope().clone(),
                false,
                false,
                &names,
                false,
                spanned_source_text,
                self.path().map(Path::to_owned).into(),
            );

            #[cfg(feature = "annex-b")]
            {
                compiler.annex_b_function_names = annex_b_function_names;
            }

            compiler.global_declaration_instantiation(source);
            compiler.compile_statement_list(source.statements(), true, false);

            Gc::new(compiler.finish())
        };

        *self.inner.phase.borrow_mut() = ScriptPhase::Codeblock(cb.clone());

        Ok(cb)
    }

    /// Evaluates this script and returns its result.
    ///
    /// Note that this won't run any scheduled promise jobs; you need to call [`Context::run_jobs`]
    /// on the context or [`JobExecutor::run_jobs`] on the provided queue to run them.
    ///
    /// [`JobExecutor::run_jobs`]: crate::job::JobExecutor::run_jobs
    pub fn evaluate(&self, context: &mut Context) -> JsResult<JsValue> {
        self.prepare_run(context)?;
        let record = context.run();

        context.vm.pop_frame();

        record.consume()
    }

    /// Evaluates this script and returns its result, periodically yielding to the executor
    /// in order to avoid blocking the current thread.
    ///
    /// This uses an implementation defined amount of "clock cycles" that need to pass before
    /// execution is suspended. See [`Script::evaluate_async_with_budget`] if you want to also
    /// customize this parameter.
    #[allow(clippy::future_not_send)]
    pub async fn evaluate_async(&self, context: &mut Context) -> JsResult<JsValue> {
        self.evaluate_async_with_budget(context, 256).await
    }

    /// Evaluates this script and returns its result, yielding to the executor each time `budget`
    /// number of "clock cycles" pass.
    ///
    /// Note that "clock cycle" is in quotation marks because we can't determine exactly how many
    /// CPU clock cycles a VM instruction will take, but all instructions have a "cost" associated
    /// with them that depends on their individual complexity. We'd recommend benchmarking with
    /// different budget sizes in order to find the ideal yielding time for your application.
    #[allow(clippy::future_not_send)]
    pub async fn evaluate_async_with_budget(
        &self,
        context: &mut Context,
        budget: u32,
    ) -> JsResult<JsValue> {
        self.prepare_run(context)?;

        let record = context.run_async_with_budget(budget).await;

        context.vm.pop_frame();

        record.consume()
    }

    fn prepare_run(&self, context: &mut Context) -> JsResult<()> {
        let codeblock = self.codeblock(context)?;

        let global_env = EnvironmentStack::new();
        context.vm.push_frame_with_stack(
            CallFrame::new(
                codeblock.clone(),
                Some(ActiveRunnable::Script(self.clone())),
                global_env,
                self.inner.realm.clone(),
            )
            .with_env_fp(0)
            .with_flags(CallFrameFlags::EXIT_EARLY),
            JsValue::undefined(),
            JsValue::null(),
        );

        self.realm().resize_global_env();

        context
            .global_declaration_instantiation(&codeblock)
            .inspect_err(|_| {
                if let Some(frame) = context.vm.pop_frame() {
                    context.vm.stack.truncate_to_frame(&frame);
                }
            })?;

        Ok(())
    }

    pub(super) fn path(&self) -> Option<&Path> {
        self.inner.path.as_deref()
    }

    pub(super) fn get_source(&self) -> SourceText {
        self.inner.source_text.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::Script;
    use crate::{Context, JsNativeErrorKind, JsValue, Source};

    #[test]
    fn scope_analysis_as_a_separate_phase() {
        let context = &mut Context::default();
        let script = Script::parse_without_scope_analysis(
            Source::from_bytes("let a = 1; function f() { return a + 1; } f()"),
            None,
            context,
        )
        .unwrap();

        script.analyze_scope(context).unwrap();
        // Analyzing again is a no-op.
        script.analyze_scope(context).unwrap();

        assert_eq!(script.evaluate(context).unwrap(), JsValue::from(2));
    }

    #[test]
    fn scope_analysis_runs_before_compilation() {
        let context = &mut Context::default();
        let script = Script::parse_without_scope_analysis(
            Source::from_bytes("let b = 40; b + 2"),
            None,
            context,
        )
        .unwrap();

        assert_eq!(script.evaluate(context).unwrap(), JsValue::from(42));
    }

    #[test]
    fn scope_analysis_errors() {
        let context = &mut Context::default();
        context.eval(Source::from_bytes("let c = 1;")).unwrap();

        let script =
            Script::parse_without_scope_analysis(Source::from_bytes("let c = 2;"), None, context)
                .unwrap();
        let error = script.analyze_scope(context).unwrap_err();
        let error = error.try_native(context).unwrap();

        assert_eq!(error.kind(), &JsNativeErrorKind::Syntax);
        assert_eq!(
            error.message(),
            "invalid scope analysis: duplicate lexical declaration"
        );
    }
}

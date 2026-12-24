//! This module implements the binding scope for various AST nodes.
//!
//! Scopes are used to track the bindings of identifiers in the AST.

use bitflags::bitflags;
use boa_interner::{Interner, Sym};
use boa_string::{JsStr, JsString};
use indexmap::{Equivalent, IndexMap, map::Entry};
use rustc_hash::FxHasher;
use std::{
    cell::{Cell, RefCell},
    fmt::Debug,
    hash::{BuildHasherDefault, Hash, Hasher},
    rc::Rc,
};

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct BindingFlags: u8 {
        const MUTABLE  = 1 << 0;
        const LEX      = 1 << 1;
        const STRICT   = 1 << 2;
        const ESCAPES  = 1 << 3;
        const ACCESSED = 1 << 4;
        const IMPORT   = 1 << 5;
    }
}

impl BindingFlags {
    fn is_mutable(self) -> bool {
        self.contains(BindingFlags::MUTABLE)
    }
    fn is_lex(self) -> bool {
        self.contains(BindingFlags::LEX)
    }
    fn is_strict(self) -> bool {
        self.contains(BindingFlags::STRICT)
    }
    fn escapes(self) -> bool {
        self.contains(BindingFlags::ESCAPES)
    }
    fn is_accessed(self) -> bool {
        self.contains(BindingFlags::ACCESSED)
    }
    fn is_import(self) -> bool {
        self.contains(BindingFlags::IMPORT)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Binding {
    index: u32,
    flags: BindingFlags,
}

/// A borrowed binding name together with its hash.
///
/// Resolving a name walks up the scope chain, so hashing it once up front saves hashing it again in
/// every scope on the way.
#[derive(Clone, Copy, Debug)]
pub struct NameRef<'a> {
    name: JsStr<'a>,
    hash: u32,
}

impl<'a> NameRef<'a> {
    /// Creates a new name reference.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn new(name: JsStr<'a>) -> Self {
        // `JsStr` hashes the same for both encodings
        let mut hasher = FxHasher::default();
        name.hash(&mut hasher);
        Self {
            name,
            hash: hasher.finish() as u32,
        }
    }

    /// Creates the name reference of an interned identifier, without allocating a string for it.
    #[must_use]
    pub fn from_sym(sym: Sym, interner: &'a Interner) -> Self {
        let name = interner.resolve_expect(sym);
        let utf16 = name.utf16();
        Self::new(match name.utf8() {
            // only ASCII has the same length in both encodings
            Some(utf8) if utf8.len() == utf16.len() => JsStr::latin1(utf8.as_bytes()),
            _ => JsStr::utf16(utf16),
        })
    }
}

impl<'a> From<&'a JsString> for NameRef<'a> {
    fn from(name: &'a JsString) -> Self {
        Self::new(name.as_str())
    }
}

impl<'a> From<&'a BindingLocator> for NameRef<'a> {
    fn from(locator: &'a BindingLocator) -> Self {
        Self {
            name: locator.name.as_str(),
            hash: locator.name_hash,
        }
    }
}

impl Hash for NameRef<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u32(self.hash);
    }
}

impl Equivalent<Name> for NameRef<'_> {
    fn equivalent(&self, key: &Name) -> bool {
        self.hash == key.hash && self.name == key.name.as_str()
    }
}

/// The name of a binding together with its hash.
#[derive(Clone, PartialEq, Eq)]
struct Name {
    hash: u32,
    name: JsString,
}

impl Name {
    fn new(name: JsString) -> Self {
        Self {
            hash: NameRef::from(&name).hash,
            name,
        }
    }
}

impl Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.name.fmt(f)
    }
}

impl Hash for Name {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u32(self.hash);
    }
}

/// The bit in [`Inner::name_filter`] for a name with the given hash.
const fn filter_bit(hash: u32) -> u64 {
    1 << (hash % 64)
}

/// The bindings of a scope, in declaration order, indexed by name.
type Bindings = IndexMap<Name, Binding, BuildHasherDefault<FxHasher>>;

impl Binding {
    fn is_mutable(&self) -> bool {
        self.flags.is_mutable()
    }
    fn is_lex(&self) -> bool {
        self.flags.is_lex()
    }
    fn is_strict(&self) -> bool {
        self.flags.is_strict()
    }
    fn escapes(&self) -> bool {
        self.flags.escapes()
    }
    fn is_accessed(&self) -> bool {
        self.flags.is_accessed()
    }
    fn is_import(&self) -> bool {
        self.flags.is_import()
    }
}

/// A scope maps bound identifiers to their binding positions.
///
/// It can be either a global scope or a function scope or a declarative scope.
#[derive(Clone, PartialEq)]
pub struct Scope {
    inner: Rc<Inner>,
}

impl Debug for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scope")
            .field("outer", &self.inner.outer)
            .field("index", &self.inner.index)
            .field("bindings", &self.inner.bindings)
            .field("function", &self.inner.function)
            .finish()
    }
}

impl Default for Scope {
    fn default() -> Self {
        Self::new_global()
    }
}

#[cfg(feature = "arbitrary")]
impl<'a> arbitrary::Arbitrary<'a> for Scope {
    fn arbitrary(_u: &mut arbitrary::Unstructured<'a>) -> arbitrary::Result<Self> {
        Ok(Self::new_global())
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct Inner {
    unique_id: u32,
    outer: Option<Scope>,
    index: Cell<u32>,
    bindings: RefCell<Bindings>,
    // One bit for each name in `bindings`, to rule out most of the lookups that find nothing.
    name_filter: Cell<u64>,
    function: bool,
    // Has the `this` been accessed/escaped outside the function environment boundary.
    this_escaped: Cell<bool>,
    // Is an environment needed for this scope at runtime. Only set by the scope analysis.
    required: Cell<bool>,

    context: Rc<ScopeContext>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // a loop, as evals and functions can nest scopes without a limit
        let mut outer = self.outer.take();
        while let Some(mut scope) = outer {
            outer = Rc::get_mut(&mut scope.inner).and_then(|inner| inner.outer.take());
        }
    }
}

impl Scope {
    /// Creates a new global scope.
    #[must_use]
    pub fn new_global() -> Self {
        Self {
            inner: Rc::new(Inner {
                unique_id: 0,
                outer: None,
                index: Cell::default(),
                bindings: RefCell::default(),
                name_filter: Cell::new(0),
                function: true,
                this_escaped: Cell::new(false),
                required: Cell::new(false),
                context: Rc::default(),
            }),
        }
    }

    /// Creates a new scope.
    #[must_use]
    pub fn new(parent: Self, function: bool) -> Self {
        Self {
            inner: Rc::new(Inner {
                unique_id: parent.inner.context.next_unique_id(),
                index: Cell::new(parent.inner.index.get() + 1),
                bindings: RefCell::default(),
                name_filter: Cell::new(0),
                function,
                this_escaped: Cell::new(false),
                required: Cell::new(false),
                context: parent.inner.context.clone(),
                outer: Some(parent),
            }),
        }
    }

    /// Checks if the scope has only local bindings.
    #[must_use]
    pub fn all_bindings_local(&self) -> bool {
        // if self.inner.function && self.inn
        self.inner
            .bindings
            .borrow()
            .values()
            .all(|binding| !binding.escapes())
    }

    /// Marks all bindings in this scope as escaping.
    pub fn escape_all_bindings(&self) {
        for binding in self.inner.bindings.borrow_mut().values_mut() {
            binding.flags.insert(BindingFlags::ESCAPES);
        }
    }

    /// Has this binding escaped.
    #[must_use]
    pub fn escaped_this(&self) -> bool {
        self.inner.this_escaped.get()
    }

    /// Check if the scope has a lexical binding with the given name.
    #[must_use]
    pub fn has_lex_binding<'a>(&self, name: impl Into<NameRef<'a>>) -> bool {
        self.inner
            .bindings
            .borrow()
            .get(&name.into())
            .is_some_and(Binding::is_lex)
    }

    /// Check if the scope has a binding with the given name.
    #[must_use]
    pub fn has_binding<'a>(&self, name: impl Into<NameRef<'a>>) -> bool {
        self.inner.bindings.borrow().contains_key(&name.into())
    }

    /// Creates the locator for a binding of this scope.
    fn locator(&self, name: &Name, binding: &Binding) -> BindingLocator {
        BindingLocator {
            name: name.name.clone(),
            name_hash: name.hash,
            scope: self.inner.index.get() + 1,
            binding_index: binding.index,
            unique_scope_id: self.inner.unique_id,
        }
    }

    /// Creates the reference to a binding of this scope.
    fn reference(&self, name: &Name, binding: &Binding) -> IdentifierReference {
        IdentifierReference {
            locator: self.locator(name, binding),
            lexical: binding.is_lex(),
            escapes: binding.escapes(),
        }
    }

    /// Returns `false` if this scope has no binding with the given name.
    fn may_contain(&self, name: NameRef<'_>) -> bool {
        self.inner.name_filter.get() & filter_bit(name.hash) != 0
    }

    fn add_to_filter(&self, name: &Name) {
        let filter = &self.inner.name_filter;
        filter.set(filter.get() | filter_bit(name.hash));
    }

    /// Iterates over this scope and all of its outer scopes.
    fn chain(&self) -> impl Iterator<Item = &Self> {
        std::iter::successors(Some(self), |scope| scope.outer())
    }

    /// Get the binding locator for a binding with the given name.
    /// Fall back to the global scope if the binding is not found.
    #[must_use]
    pub fn get_identifier_reference<'a>(
        &self,
        name: impl Into<NameRef<'a>>,
    ) -> IdentifierReference {
        let name = name.into();
        for scope in self.chain() {
            if scope.may_contain(name)
                && let Some((_, name, binding)) = scope.inner.bindings.borrow().get_full(&name)
            {
                return scope.reference(name, binding);
            }
        }
        IdentifierReference::global(name)
    }

    /// Returns the number of bindings in this scope.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn num_bindings(&self) -> u32 {
        self.inner.bindings.borrow().len() as u32
    }

    /// Returns the number of bindings in this scope that are not local.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn num_bindings_non_local(&self) -> u32 {
        self.inner
            .bindings
            .borrow()
            .values()
            .filter(|binding| binding.escapes())
            .count() as u32
    }

    /// Adjust the binding indices to exclude local bindings.
    pub(crate) fn reorder_binding_indices(&self) {
        let mut bindings = self.inner.bindings.borrow_mut();
        let mut index = 0;
        for binding in bindings.values_mut() {
            if !binding.escapes() {
                binding.index = 0;
                continue;
            }
            binding.index = index;
            index += 1;
        }
    }

    /// Returns the index of this scope.
    #[must_use]
    pub fn scope_index(&self) -> u32 {
        self.inner.index.get()
    }

    /// Set the index of this scope.
    pub(crate) fn set_index(&self, index: u32) {
        self.inner.index.set(index);
    }

    /// Check if the scope is a function scope.
    #[must_use]
    pub fn is_function(&self) -> bool {
        self.inner.function
    }

    /// Check if the scope is a global scope.
    #[must_use]
    pub fn is_global(&self) -> bool {
        self.inner.outer.is_none()
    }

    /// Check if a binding with the given name is mutable.
    ///
    /// Returns `Some(true)` for mutable bindings (`let`, `var`),
    /// `Some(false)` for immutable bindings (`const`),
    /// or `None` if the binding is not found in this or any outer scope.
    #[must_use]
    pub fn is_binding_mutable<'a>(&self, name: impl Into<NameRef<'a>>) -> Option<bool> {
        let name = name.into();
        self.chain()
            .find_map(|scope| Some(scope.inner.bindings.borrow().get(&name)?.is_mutable()))
    }

    /// Check if the given name refers to an import of a module.
    #[must_use]
    pub fn is_import_binding<'a>(&self, name: impl Into<NameRef<'a>>) -> bool {
        let name = name.into();
        self.chain()
            .find_map(|scope| Some(scope.inner.bindings.borrow().get(&name)?.is_import()))
            .unwrap_or(false)
    }

    /// Get the locator for a binding name.
    #[must_use]
    pub fn get_binding<'a>(&self, name: impl Into<NameRef<'a>>) -> Option<BindingLocator> {
        let bindings = self.inner.bindings.borrow();
        let (_, name, binding) = bindings.get_full(&name.into())?;
        Some(self.locator(name, binding))
    }

    /// Get the locator for a binding name.
    #[must_use]
    pub fn get_binding_reference<'a>(
        &self,
        name: impl Into<NameRef<'a>>,
    ) -> Option<IdentifierReference> {
        let bindings = self.inner.bindings.borrow();
        let (_, name, binding) = bindings.get_full(&name.into())?;
        Some(self.reference(name, binding))
    }

    /// Simulate a binding access.
    ///
    /// - If the binding access crosses a function border, the binding is marked as escaping.
    /// - If the binding access is in an eval or with scope, the binding is marked as escaping.
    pub fn access_binding<'a>(&self, name: impl Into<NameRef<'a>>, eval_or_with: bool) {
        let name = name.into();
        let mut crossed_function_border = false;
        let mut current = self;
        loop {
            if current.may_contain(name)
                && let Some(binding) = current.inner.bindings.borrow_mut().get_mut(&name)
            {
                binding.flags.insert(BindingFlags::ACCESSED);
                if crossed_function_border || eval_or_with {
                    binding.flags.insert(BindingFlags::ESCAPES);
                }
                return;
            }
            if let Some(outer) = &current.inner.outer {
                if current.inner.function {
                    crossed_function_border = true;
                }
                current = outer;
            } else {
                return;
            }
        }
    }

    /// Escape enclosing function environment's `this`.
    pub fn escape_this_in_enclosing_function_scope(&self) {
        let mut current = self;
        let mut crossed_function_border = false;

        loop {
            if crossed_function_border && current.is_function() {
                current.inner.this_escaped.set(true);
                return;
            }
            if let Some(outer) = &current.inner.outer {
                if current.is_function() {
                    crossed_function_border = true;
                }
                current = outer;
            } else {
                return;
            }
        }
    }

    pub(crate) fn set_required(&self, required: bool) {
        self.inner.required.set(required);
    }

    /// Creates a mutable binding.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn create_mutable_binding(&self, name: JsString, function_scope: bool) -> BindingLocator {
        let mut bindings = self.inner.bindings.borrow_mut();
        let mut flags = BindingFlags::MUTABLE;
        flags.set(BindingFlags::LEX, !function_scope);
        flags.set(BindingFlags::ESCAPES, self.is_global());
        let index = bindings.len() as u32;
        let name = Name::new(name);
        self.add_to_filter(&name);
        let entry = bindings.entry(name);
        let name = entry.key().clone();
        self.locator(&name, entry.or_insert(Binding { index, flags }))
    }

    /// Crate an immutable binding.
    #[allow(clippy::cast_possible_truncation)]
    pub(crate) fn create_immutable_binding(&self, name: JsString, strict: bool) {
        let mut bindings = self.inner.bindings.borrow_mut();
        let index = bindings.len() as u32;
        let name = Name::new(name);
        self.add_to_filter(&name);
        if let Entry::Vacant(entry) = bindings.entry(name) {
            let mut flags = BindingFlags::LEX;
            flags.set(BindingFlags::STRICT, strict);
            flags.set(BindingFlags::ESCAPES, self.is_global());
            entry.insert(Binding { index, flags });
        }
    }

    /// Create an immutable binding for an import of a module.
    pub(crate) fn create_import_binding(&self, name: &JsString) {
        self.create_immutable_binding(name.clone(), true);
        if let Some(binding) = self
            .inner
            .bindings
            .borrow_mut()
            .get_mut(&NameRef::from(name))
        {
            binding.flags.insert(BindingFlags::IMPORT);
        }
    }

    /// Return the binding locator for a mutable binding.
    ///
    /// # Errors
    /// Returns an error if the binding is not mutable or does not exist.
    pub fn set_mutable_binding<'a>(
        &self,
        name: impl Into<NameRef<'a>>,
    ) -> Result<IdentifierReference, BindingLocatorError> {
        Self::find_mutable_binding(self.chain(), name.into())
    }

    #[cfg(feature = "annex-b")]
    /// Return the binding locator for a set operation on an existing var binding.
    ///
    /// # Errors
    /// Returns an error if the binding is not mutable or does not exist.
    pub fn set_mutable_binding_var<'a>(
        &self,
        name: impl Into<NameRef<'a>>,
    ) -> Result<IdentifierReference, BindingLocatorError> {
        Self::find_mutable_binding(
            self.chain().filter(|scope| scope.is_function()),
            name.into(),
        )
    }

    fn find_mutable_binding<'s>(
        scopes: impl Iterator<Item = &'s Self>,
        name: NameRef<'_>,
    ) -> Result<IdentifierReference, BindingLocatorError> {
        for scope in scopes {
            if scope.may_contain(name)
                && let Some((_, name, binding)) = scope.inner.bindings.borrow().get_full(&name)
            {
                return if binding.is_mutable() {
                    Ok(scope.reference(name, binding))
                } else if binding.is_strict() {
                    Err(BindingLocatorError::MutateImmutable)
                } else {
                    Err(BindingLocatorError::Silent)
                };
            }
        }
        Ok(IdentifierReference::global(name))
    }

    /// Gets the outer scope of this scope.
    #[must_use]
    pub fn outer(&self) -> Option<&Self> {
        self.inner.outer.as_ref()
    }

    /// Returns the unique ID of this scope.
    #[must_use]
    pub fn unique_id(&self) -> u32 {
        self.inner.unique_id
    }
}

/// Additional state that all Scopes of a single AST share for bookkeeping.
#[derive(Debug, PartialEq, Default)]
struct ScopeContext {
    /// A counter for unique IDs for Scopes generated as part of this scope tree.
    ///
    /// The value is the highest unique ID assigned so far (initialized with 0
    /// which is also the unique ID of the global scope).
    ///
    /// Only used in the root scope.
    unique_id_ctr: Cell<u32>,
}

impl ScopeContext {
    /// Returns the next unique ID for a scope in this scope tree.
    fn next_unique_id(&self) -> u32 {
        let id = self.unique_id_ctr.get() + 1;
        self.unique_id_ctr.set(id);
        id
    }
}

/// A reference to an identifier in a scope.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IdentifierReference {
    locator: BindingLocator,
    lexical: bool,
    escapes: bool,
}

impl IdentifierReference {
    /// Create a new identifier reference.
    pub(crate) const fn new(locator: BindingLocator, lexical: bool, escapes: bool) -> Self {
        Self {
            locator,
            lexical,
            escapes,
        }
    }

    /// Creates the reference to a name on the global object.
    fn global(name: NameRef<'_>) -> Self {
        Self {
            locator: BindingLocator {
                name: name.name.into(),
                name_hash: name.hash,
                scope: 0,
                binding_index: 0,
                unique_scope_id: 0,
            },
            lexical: false,
            escapes: true,
        }
    }

    /// Get the binding locator for this identifier reference.
    #[must_use]
    pub const fn locator(&self) -> &BindingLocator {
        &self.locator
    }

    /// Returns if the binding can be function local.
    #[must_use]
    pub fn local(&self) -> bool {
        self.locator.scope > 0 && !self.escapes
    }

    /// Returns if the binding is on the global object.
    #[must_use]
    pub fn is_global_object(&self) -> bool {
        self.locator.scope == 0
    }

    /// Check if this identifier reference is lexical.
    #[must_use]
    pub fn is_lexical(&self) -> bool {
        self.lexical
    }
}

/// A binding locator contains all information about a binding that is needed to resolve it at runtime.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BindingLocator {
    /// Hash of the name, compared first because it is the cheapest way to tell two locators apart.
    name_hash: u32,

    /// Name of the binding.
    name: JsString,

    /// Scope of the binding.
    /// - 0: Global object
    /// - 1: Global declarative scope
    /// - n: Stack scope at index n - 2
    scope: u32,

    /// Index of the binding in the scope.
    binding_index: u32,

    unique_scope_id: u32,
}

impl Hash for BindingLocator {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // the rest of the locator follows from the scope and the name
        state.write_u32(self.name_hash);
        state.write_u32(self.unique_scope_id);
    }
}

impl BindingLocator {
    /// Returns the name of the binding.
    #[must_use]
    pub const fn name(&self) -> &JsString {
        &self.name
    }

    /// Returns if the binding is located on the global object.
    #[must_use]
    pub const fn is_global(&self) -> bool {
        self.scope == 0
    }

    /// Returns the scope of the binding.
    #[must_use]
    pub fn scope(&self) -> BindingLocatorScope {
        match self.scope {
            0 => BindingLocatorScope::GlobalObject,
            1 => BindingLocatorScope::GlobalDeclarative,
            n => BindingLocatorScope::Stack(n - 2),
        }
    }

    /// Sets the scope of the binding.
    pub fn set_scope(&mut self, scope: BindingLocatorScope) {
        self.scope = match scope {
            BindingLocatorScope::GlobalObject => 0,
            BindingLocatorScope::GlobalDeclarative => 1,
            BindingLocatorScope::Stack(index) => index + 2,
        };
    }

    /// Returns the binding index of the binding.
    #[must_use]
    pub const fn binding_index(&self) -> u32 {
        self.binding_index
    }

    /// Sets the binding index of the binding.
    pub fn set_binding_index(&mut self, index: u32) {
        self.binding_index = index;
    }

    /// Returns the unique scope ID of the binding.
    #[must_use]
    pub fn unique_scope_id(&self) -> u32 {
        self.unique_scope_id
    }
}

/// Action that is returned when a fallible binding operation.
#[derive(Copy, Clone, Debug)]
pub enum BindingLocatorError {
    /// Trying to mutate immutable binding,
    MutateImmutable,

    /// Indicates that any action is silently ignored.
    Silent,
}

/// The scope in which a binding is located.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingLocatorScope {
    /// The binding is located on the global object.
    GlobalObject,

    /// The binding is located in the global declarative scope.
    GlobalDeclarative,

    /// The binding is located in the scope stack at the given index.
    Stack(u32),
}

/// A collection of function scopes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FunctionScopes {
    pub(crate) function_scope: Scope,
    pub(crate) parameters_eval_scope: Option<Scope>,
    pub(crate) parameters_scope: Option<Scope>,
    pub(crate) lexical_scope: Option<Scope>,
    pub(crate) mapped_arguments_object: bool,
}

impl FunctionScopes {
    /// Returns the function scope for this function.
    #[must_use]
    pub fn function_scope(&self) -> &Scope {
        &self.function_scope
    }

    /// Returns if the arguments object is accessed in this function.
    #[must_use]
    pub fn arguments_object_accessed(&self) -> bool {
        if self
            .function_scope
            .inner
            .bindings
            .borrow()
            .first()
            .is_some_and(|(name, b)| name.name == "arguments" && b.is_accessed())
        {
            return true;
        }

        if let Some(scope) = &self.parameters_eval_scope
            && scope
                .inner
                .bindings
                .borrow()
                .first()
                .is_some_and(|(name, b)| name.name == "arguments" && b.is_accessed())
        {
            return true;
        }

        false
    }

    /// Check if the creation of the function scope is required.
    #[must_use]
    pub fn requires_function_scope(&self) -> bool {
        self.function_scope.inner.required.get()
    }

    /// Returns the parameters eval scope for this function.
    #[must_use]
    pub fn parameters_eval_scope(&self) -> Option<&Scope> {
        self.parameters_eval_scope.as_ref()
    }

    /// Returns the parameters scope for this function.
    #[must_use]
    pub fn parameters_scope(&self) -> Option<&Scope> {
        self.parameters_scope.as_ref()
    }

    /// Returns the lexical scope for this function.
    #[must_use]
    pub fn lexical_scope(&self) -> Option<&Scope> {
        self.lexical_scope.as_ref()
    }

    /// Returns the effective parameter scope for this function.
    #[must_use]
    pub fn parameter_scope(&self) -> Scope {
        if let Some(parameters_eval_scope) = &self.parameters_eval_scope {
            return parameters_eval_scope.clone();
        }
        self.function_scope.clone()
    }

    /// Returns the effective body scope for this function.
    pub(crate) fn body_scope(&self) -> Scope {
        if let Some(lexical_scope) = &self.lexical_scope {
            return lexical_scope.clone();
        }
        if let Some(parameters_scope) = &self.parameters_scope {
            return parameters_scope.clone();
        }
        if let Some(parameters_eval_scope) = &self.parameters_eval_scope {
            return parameters_eval_scope.clone();
        }
        self.function_scope.clone()
    }

    /// Marks all bindings in all scopes as escaping.
    pub(crate) fn escape_all_bindings(&self) {
        self.function_scope.escape_all_bindings();
        if let Some(parameters_eval_scope) = &self.parameters_eval_scope {
            parameters_eval_scope.escape_all_bindings();
        }
        if let Some(parameters_scope) = &self.parameters_scope {
            parameters_scope.escape_all_bindings();
        }
        if let Some(lexical_scope) = &self.lexical_scope {
            lexical_scope.escape_all_bindings();
        }
    }

    pub(crate) fn reorder_binding_indices(&self) {
        self.function_scope.reorder_binding_indices();
        if let Some(parameters_eval_scope) = &self.parameters_eval_scope {
            parameters_eval_scope.reorder_binding_indices();
        }
        if let Some(parameters_scope) = &self.parameters_scope {
            parameters_scope.reorder_binding_indices();
        }
        if let Some(lexical_scope) = &self.lexical_scope {
            lexical_scope.reorder_binding_indices();
        }
    }
}

#[cfg(feature = "arbitrary")]
impl<'a> arbitrary::Arbitrary<'a> for FunctionScopes {
    fn arbitrary(_u: &mut arbitrary::Unstructured<'a>) -> arbitrary::Result<Self> {
        Ok(Self {
            function_scope: Scope::new_global(),
            parameters_eval_scope: None,
            parameters_scope: None,
            lexical_scope: None,
            mapped_arguments_object: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Scope;
    use boa_string::JsString;

    #[test]
    fn bindings_keep_declaration_order() {
        let scope = Scope::new(Scope::new_global(), true);
        let names: Vec<JsString> = (0..100).map(|i| JsString::from(format!("v{i}"))).collect();

        for name in &names {
            drop(scope.create_mutable_binding(name.clone(), true));
        }
        assert_eq!(scope.num_bindings(), 100);

        for (i, name) in names.iter().enumerate() {
            assert!(scope.has_binding(name));
            let locator = scope.get_binding(name).expect("binding must exist");
            assert_eq!(
                locator.binding_index(),
                u32::try_from(i).expect("small index")
            );
        }

        // Declaring an existing name returns the existing binding.
        let locator = scope.create_mutable_binding(names[3].clone(), true);
        assert_eq!(locator.binding_index(), 3);
        assert_eq!(scope.num_bindings(), 100);

        assert!(!scope.has_binding(&JsString::from("missing")));
        assert!(scope.get_binding(&JsString::from("missing")).is_none());
    }

    #[test]
    fn access_marks_escaping_bindings() {
        let function = Scope::new(Scope::new_global(), true);
        let block = Scope::new(function.clone(), false);
        let inner_function = Scope::new(block.clone(), true);

        drop(function.create_mutable_binding(JsString::from("local"), true));
        drop(function.create_mutable_binding(JsString::from("captured"), true));

        block.access_binding(&JsString::from("local"), false);
        inner_function.access_binding(&JsString::from("captured"), false);

        assert!(!function.all_bindings_local());
        assert_eq!(function.num_bindings_non_local(), 1);

        let local = function
            .get_binding_reference(&JsString::from("local"))
            .expect("binding must exist");
        assert!(local.local());
        let captured = function
            .get_binding_reference(&JsString::from("captured"))
            .expect("binding must exist");
        assert!(!captured.local());
    }
}

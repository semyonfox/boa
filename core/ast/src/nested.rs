//! Drops nodes of any nesting depth without overflowing the stack.

use crate::{
    Expression, Position, Statement,
    expression::{
        This,
        access::{PropertyAccess, PropertyAccessField},
    },
    stack::grow,
    statement::LabelledItem,
};
use std::mem;

/// Implements [`Drop`] for a node by clearing the children that can contain more of the same node
/// when the stack is almost used up.
macro_rules! drop_nested {
    ($node:ty, $($child:ident),+) => {
        impl Drop for $node {
            fn drop(&mut self) {
                use $crate::nested::Nested as _;
                // the normal drop does the rest, and checks again for every node.
                // wasm never knows, but the loop over long chains helps there too
                if cfg!(target_family = "wasm") || $crate::stack::is_low() {
                    $(self.$child.clear();)+
                }
            }
        }
    };
}
pub(crate) use drop_nested;

/// A child of a node that can contain more of the same node.
pub(crate) trait Nested {
    /// Drops the content, on more stack if needed.
    fn clear(&mut self);
}

impl Expression {
    /// An expression that is free to create and to drop, to leave behind when another is moved out.
    #[inline]
    pub(crate) fn placeholder() -> Self {
        Self::This(This::new(Position::new(1, 1).into()))
    }

    /// Moves the expression out of a node that can't be taken apart because it implements [`Drop`].
    #[inline]
    pub(crate) fn take(&mut self) -> Self {
        mem::replace(self, Self::placeholder())
    }

    /// The left side of the nodes that the parser nests in a loop, so without a limit on the depth.
    #[inline]
    fn chained(&mut self) -> Option<&mut Self> {
        match self {
            Self::Binary(binary) => Some(binary.lhs_mut()),
            Self::Call(call) => Some(&mut call.function),
            Self::PropertyAccess(PropertyAccess::Simple(access)) => Some(&mut access.target),
            Self::PropertyAccess(PropertyAccess::Private(access)) => Some(&mut access.target),
            Self::TaggedTemplate(template) => Some(&mut template.tag),
            _ => None,
        }
    }

    #[inline]
    fn is_leaf(&self) -> bool {
        matches!(
            self,
            Self::This(_)
                | Self::Identifier(_)
                | Self::Literal(_)
                | Self::RegExpLiteral(_)
                | Self::NewTarget(_)
                | Self::ImportMeta(_)
        )
    }

    /// Whether the expression has a child that isn't checked again when it's dropped.
    #[inline]
    fn needs_check(&self) -> bool {
        match self {
            Self::Binary(binary) => !binary.rhs().is_leaf(),
            Self::PropertyAccess(PropertyAccess::Simple(access)) => {
                matches!(access.field(), PropertyAccessField::Expr(_))
            }
            // everything in these is a list, or on the left side of a chain
            Self::ArrayLiteral(_)
            | Self::ObjectLiteral(_)
            | Self::TemplateLiteral(_)
            | Self::FunctionExpression(_)
            | Self::ArrowFunction(_)
            | Self::AsyncArrowFunction(_)
            | Self::GeneratorExpression(_)
            | Self::AsyncFunctionExpression(_)
            | Self::AsyncGeneratorExpression(_)
            | Self::ClassExpression(_)
            | Self::Call(_)
            | Self::SuperCall(_)
            | Self::TaggedTemplate(_)
            | Self::PropertyAccess(PropertyAccess::Private(_)) => false,
            _ => !self.is_leaf(),
        }
    }
}

impl<T> Nested for Box<[T]> {
    fn clear(&mut self) {
        if !self.is_empty() {
            grow(|| drop(mem::take(self)));
        }
    }
}

impl<T> Nested for Option<T> {
    fn clear(&mut self) {
        if self.is_some() {
            grow(|| drop(self.take()));
        }
    }
}

impl Nested for Expression {
    fn clear(&mut self) {
        while let Some(next) = self.chained()
            && next.chained().is_some_and(|left| !left.is_leaf())
        {
            let next = next.take();
            // this drops the rest of the old node, that can be deep too
            if self.needs_check() {
                grow(|| *self = next);
            } else {
                *self = next;
            }
        }
        if self.needs_check() {
            grow(|| drop(self.take()));
        }
    }
}

impl Nested for PropertyAccessField {
    fn clear(&mut self) {
        if let Self::Expr(expression) = self {
            expression.clear();
        }
    }
}

impl Statement {
    /// Whether this can be the parent of another statement.
    #[inline]
    pub(crate) fn contains_statements(&self) -> bool {
        !matches!(
            self,
            Self::Var(_)
                | Self::Empty
                | Self::Expression(_)
                | Self::Continue(_)
                | Self::Break(_)
                | Self::Return(_)
                | Self::Throw(_)
                | Self::Debugger
        )
    }
}

impl Nested for Statement {
    fn clear(&mut self) {
        if self.contains_statements() {
            grow(|| drop(mem::replace(self, Self::Empty)));
        }
    }
}

impl Nested for LabelledItem {
    fn clear(&mut self) {
        if let Self::Statement(statement) = self {
            statement.clear();
        }
    }
}

use boa_interner::{Interner, Sym};

use crate::{
    Expression, Position, Span, Spanned, Statement,
    expression::{
        Call, Identifier, NewTarget, Parenthesized, This,
        access::{PropertyAccess, SimplePropertyAccess},
        literal::ArrayLiteral,
        operator::{Binary, binary::BinaryOp},
    },
    operations::{ContainsSymbol, contains, var_declared_names},
    statement::{If, With},
};

fn empty_span() -> Span {
    Span::new(Position::new(1, 1), Position::new(1, 1))
}

#[test]
fn check_contains_this_in_with_statement_expression() {
    let node = With::new(This::new(empty_span()).into(), Statement::Empty);
    assert!(contains(&node, ContainsSymbol::This));
}

#[test]
fn check_contains_new_target_in_with_statement_expression() {
    let node = With::new(NewTarget::new(empty_span()).into(), Statement::Empty);
    assert!(contains(&node, ContainsSymbol::NewTarget));
}

#[test]
fn check_contains_new_target_in_call_function_position() {
    let node = Call::new(
        NewTarget::new(empty_span()).into(),
        Box::default(),
        empty_span(),
    );
    assert!(contains(&node, ContainsSymbol::NewTarget));
}

#[test]
fn check_contains_this_in_call_argument_position() {
    let mut interner = Interner::new();
    let function_name = Identifier::new(interner.get_or_intern("func"), Span::new((1, 1), (1, 5)));
    let node = Call::new(
        function_name.into(),
        vec![This::new(empty_span()).into()].into_boxed_slice(),
        empty_span(),
    );

    assert!(contains(&node, ContainsSymbol::This));
}

#[test]
fn check_contains_new_target_in_call_argument_position() {
    let mut interner = Interner::new();
    let function_name = Identifier::new(interner.get_or_intern("func"), Span::new((1, 1), (1, 5)));
    let node = Call::new(
        function_name.into(),
        vec![NewTarget::new(empty_span()).into()].into_boxed_slice(),
        empty_span(),
    );

    assert!(contains(&node, ContainsSymbol::NewTarget));
}

#[test]
fn deep_trees_do_not_overflow_the_stack() {
    const WRAPPERS: [fn(Expression) -> Expression; 5] = [
        |inner| {
            let name = Identifier::new(Sym::EVAL, empty_span());
            let access = PropertyAccess::from(SimplePropertyAccess::new(inner, name));
            Call::new(access.into(), Box::default(), empty_span()).into()
        },
        |inner| {
            let name = Identifier::new(Sym::EVAL, empty_span());
            let target = SimplePropertyAccess::new(This::new(empty_span()).into(), name);
            let target = SimplePropertyAccess::new(PropertyAccess::from(target).into(), name);
            let target = PropertyAccess::from(target).into();
            PropertyAccess::from(SimplePropertyAccess::new(target, inner)).into()
        },
        |inner| Binary::new(BinaryOp::Comma, inner, This::new(empty_span()).into()).into(),
        |inner| Parenthesized::new(inner, empty_span()).into(),
        |inner| ArrayLiteral::new([Some(inner)], false, empty_span()).into(),
    ];

    for wrap in WRAPPERS {
        let tree = (0..50_000).fold(This::new(empty_span()).into(), |inner, _| wrap(inner));
        assert!(!contains(&tree, ContainsSymbol::Super));
        assert_eq!(tree.span(), empty_span());
    }

    let tree = (0..50_000).fold(Statement::Empty, |body, _| {
        If::new(This::new(empty_span()).into(), body, None).into()
    });
    assert!(var_declared_names(&tree).is_empty());
}

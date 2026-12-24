use crate::{JsNativeErrorKind, TestAction, error::RuntimeLimitError, run_test_actions};
use indoc::indoc;

#[test]
fn proxy_cannot_report_non_configurable_as_configurable() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const target = {};
            Object.defineProperty(target, 'foo', { value: 1, configurable: false });

            const proxy = new Proxy(target, {
              getOwnPropertyDescriptor() {
                return { value: 1, configurable: true };
              }
            });

            Object.getOwnPropertyDescriptor(proxy, 'foo');
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap returned unexpected property",
    )]);
}

#[test]
fn proxy_cannot_hide_non_configurable_property() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const target = {};
            Object.defineProperty(target, 'foo', { value: 1, configurable: false });

            const proxy = new Proxy(target, {
              has() { return false; }
            });

            'foo' in proxy;
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap returned unexpected property",
    )]);
}

#[test]
fn proxy_cannot_report_extensible_as_non_extensible() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const proxy = new Proxy({}, {
              isExtensible() { return false; }
            });

            Object.isExtensible(proxy);
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap returned unexpected extensible value",
    )]);
}

#[test]
fn proxy_cannot_report_non_extensible_as_extensible() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const target = Object.preventExtensions({});

            const proxy = new Proxy(target, {
              isExtensible() { return true; }
            });

            Object.isExtensible(proxy);
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap returned unexpected extensible value",
    )]);
}

#[test]
fn proxy_ownkeys_must_include_non_configurable_keys() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const target = {};
            Object.defineProperty(target, 'foo', { value: 1, configurable: false });

            const proxy = new Proxy(target, {
              ownKeys() { return []; }
            });

            Object.keys(proxy);
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap failed to return all non-configurable property keys",
    )]);
}

#[test]
fn proxy_ownkeys_cannot_report_duplicate_keys() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const proxy = new Proxy({}, {
              ownKeys() { return ['a','a']; }
            });

            Object.keys(proxy);
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap result contains duplicate string property keys",
    )]);
}

#[test]
fn proxy_defineproperty_respects_target_invariants() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const target = Object.preventExtensions({});

            const proxy = new Proxy(target, {
              defineProperty() { return true; }
            });

            Object.defineProperty(proxy, 'foo', { value: 1 });
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap failed to set property",
    )]);
}

#[test]
fn proxy_getprototypeof_invariant() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const target = Object.preventExtensions({});

            const proxy = new Proxy(target, {
              getPrototypeOf() { return Array.prototype; }
            });

            Object.getPrototypeOf(proxy);
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap returned unexpected prototype",
    )]);
}

#[test]
fn proxy_setprototypeof_invariant() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const target = Object.preventExtensions({});

            const proxy = new Proxy(target, {
              setPrototypeOf() { return true; }
            });

            Object.setPrototypeOf(proxy, Array.prototype);
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap failed to set prototype",
    )]);
}

#[test]
fn proxy_preventextensions_invariant() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const proxy = new Proxy({}, {
              preventExtensions() { return true; }
            });

            Object.preventExtensions(proxy);
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap failed to set extensible",
    )]);
}

#[test]
fn proxy_ownkeys_symbol_invariant() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const sym = Symbol("a");

            const target = {};
            Object.defineProperty(target, sym, {
              value: 1,
              configurable: false
            });

            const proxy = new Proxy(target, {
              ownKeys() { return []; }
            });

            Reflect.ownKeys(proxy);
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap failed to return all non-configurable property keys",
    )]);
}

#[test]
fn proxy_ownkeys_non_extensible_invariant() {
    run_test_actions([TestAction::assert_native_error(
        indoc! {r#"
            const target = Object.preventExtensions({ a: 1 });

            const proxy = new Proxy(target, {
              ownKeys() { return []; }
            });

            Object.keys(proxy);
        "#},
        JsNativeErrorKind::Type,
        "Proxy trap failed to return all configurable property keys",
    )]);
}

#[test]
fn recursion_through_prototypes_and_proxies_is_limited() {
    // the prototype of the target is its own proxy
    const CYCLE: &str = "var t = {}, p = new Proxy(t, {}); Object.setPrototypeOf(t, p);";
    run_test_actions(["t.x", "'x' in t", "t.x = 1", "with (t) x"].map(|code| {
        TestAction::assert_runtime_limit_error(
            format!("{CYCLE} {code}"),
            RuntimeLimitError::Recursion,
        )
    }));

    // the getter of the trap is the proxy, so only built-in functions run
    run_test_actions([TestAction::assert_runtime_limit_error(
        indoc! {r"
            var h = {}, p = new Proxy(function () {}, h);
            Object.defineProperty(h, 'apply', { get: p });
            p();
        "},
        RuntimeLimitError::Recursion,
    )]);
}

#[test]
fn deeply_nested_proxies_and_bound_functions() {
    run_test_actions([
        TestAction::run(
            "var a = [], f = function () {};
            for (var i = 0; i < 20000; i++) {
                a = new Proxy(a, {});
                f = Object.defineProperty(f.bind(), 'name', { value: '' });
            }",
        ),
        TestAction::assert("Array.isArray(a)"),
        TestAction::assert("Reflect.construct(Date, [], f) instanceof Date"),
    ]);
}

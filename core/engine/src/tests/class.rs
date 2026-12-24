use crate::{TestAction, run_test_actions};
use boa_macros::js_str;
use indoc::indoc;

#[test]
fn class_field_initializer_name_static() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class C {
                static a = function() {};
                static ["b"] = function() {};
                static #c = function() {};
                static c = this.#c
            }
        "#}),
        TestAction::assert_eq("C.a.name", js_str!("a")),
        TestAction::assert_eq("C.b.name", js_str!("b")),
        TestAction::assert_eq("C.c.name", js_str!("#c")),
    ]);
}

#[test]
fn class_field_initializer_name() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class C {
                a = function() {};
                ["b"] = function() {};
                #c = function() {};
                c = this.#c
            }
            let c = new C();
        "#}),
        TestAction::assert_eq("c.a.name", js_str!("a")),
        TestAction::assert_eq("c.b.name", js_str!("b")),
        TestAction::assert_eq("c.c.name", js_str!("#c")),
    ]);
}

#[test]
fn class_superclass_from_regex_error() {
    run_test_actions([TestAction::assert_native_error(
        "class A extends /=/ {}",
        crate::JsNativeErrorKind::Type,
        "superclass must be a constructor",
    )]);
}

// https://github.com/boa-dev/boa/issues/3055
#[test]
fn class_can_access_super_from_static_initializer() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class a {
                static field = "super field";
            }

            class b extends a {
                static #field = super.field;
                static get field() {
                    return this.#field;
                }
            }

            class c extends a {
                static field = super.field;
            }

        "#}),
        TestAction::assert_eq("a.field", js_str!("super field")),
        TestAction::assert_eq("b.field", js_str!("super field")),
        TestAction::assert_eq("c.field", js_str!("super field")),
    ]);
}

// https://github.com/boa-dev/boa/issues/4400
#[test]
fn class_in_constructor() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class C {
                constructor() {
                    class D {}
                    this.v = D.name.toString()
                }
            }
            let c = new C()

        "#}),
        TestAction::assert_eq("c.v", js_str!("D")),
    ]);
}

// https://github.com/boa-dev/boa/issues/4555
#[test]
fn nested_class_in_class_expression_constructor() {
    run_test_actions([TestAction::run(
        "new (class { constructor() { class D {} } })();",
    )]);
}

// https://github.com/boa-dev/boa/issues/4555
#[test]
fn nested_class_in_static_block() {
    run_test_actions([TestAction::run("(class { static { class D {} } });")]);
}

#[test]
fn property_initializer_reference_escaped_variable() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function run() {
                const x = "D";
                class C {
                    a = x;
                    static b = x;
                    #c = x;
                    static #d = x;

                    getC() { return this.#c }
                    static getD() { return C.#d }
                }
                return C
            }
            var Z = run();
            var z = new Z();
        "#}),
        TestAction::assert_eq("z.a", js_str!("D")),
        TestAction::assert_eq("Z.b", js_str!("D")),
        TestAction::assert_eq("z.getC()", js_str!("D")),
        TestAction::assert_eq("Z.getD()", js_str!("D")),
    ]);
}

#[test]
fn private_field_initializer_reference_non_escaped_variable() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function outer() {
                let x = 1;
                class C {
                    #p = x;
                    m() { return this.#p; }
                }
                return new C().m();
            }
        "#}),
        TestAction::assert_eq("outer()", 1),
    ]);
}

// https://github.com/boa-dev/boa/issues/4605
#[test]
fn class_boolean_literal_method_names() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class A {
                true() { return 1; }
                false() { return 2; }
                null() { return 3; }
            }
            var a = new A();
        "#}),
        TestAction::assert_eq("a.true()", 1),
        TestAction::assert_eq("a.false()", 2),
        TestAction::assert_eq("a.null()", 3),
    ]);
}

// https://github.com/boa-dev/boa/issues/4605
#[test]
fn class_boolean_literal_static_method_names() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class B {
                static true() { return 10; }
                static false() { return 20; }
            }
        "#}),
        TestAction::assert_eq("B.true()", 10),
        TestAction::assert_eq("B.false()", 20),
    ]);
}

// https://github.com/boa-dev/boa/issues/4605
#[test]
fn class_boolean_literal_getter_setter_names() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class C {
                get true() { return this._true; }
                set true(v) { this._true = v; }
                get false() { return this._false; }
                set false(v) { this._false = v; }
            }
            var c = new C();
            c.true = 42;
            c.false = 84;
        "#}),
        TestAction::assert_eq("c.true", 42),
        TestAction::assert_eq("c.false", 84),
    ]);
}

// the key of a method belongs to the function around the class
#[test]
fn class_method_key_uses_function_environment() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function F() {
                class A { [new.target === F ? "yes" : "no"]() {} }
                return A.prototype;
            }
            var parent = { key: "inherited" };
            var child = {
                __proto__: parent,
                method() {
                    class A { [super.key]() {} }
                    return A.prototype;
                },
            };
        "#}),
        TestAction::assert("Object.hasOwn(new F(), 'yes')"),
        TestAction::assert("Object.hasOwn(child.method(), 'inherited')"),
    ]);
}

#[test]
fn class_method_key_with_own_scopes() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function make(prefix) {
                let count = 0;
                const next = () => prefix + ++count;
                return class Outer {
                    [(function () { let key = next(); return (() => key)(); })()]() { return "function"; }
                    static [class Inner { static key = next() + Inner.name; }.key]() { return "class"; }
                    get [eval("let key = next(); (() => key)()")]() { return "eval"; }
                };
            }
            var C = make("k");
            var error;
            try { class D { [(() => D)()]() {} } } catch (e) { error = e; }
        "#}),
        TestAction::assert_eq("new C().k1()", js_str!("function")),
        TestAction::assert_eq("C.k2Inner()", js_str!("class")),
        TestAction::assert_eq("new C().k3", js_str!("eval")),
        TestAction::assert("error instanceof ReferenceError"),
    ]);
}

#[test]
fn class_field_keys_are_evaluated_in_order() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var log = [];
            var key = (name) => ({ toString() { log.push(name); return name; } });
            class C {
                static [key("a")] = log.push("init a");
                [key("b")] = 0;
                static [key("c")] = log.push("init c");
                [key("d")]() {}
            }
        "#}),
        TestAction::assert_eq("log.join()", js_str!("a,b,c,d,init a,init c")),
    ]);
}

#[test]
fn eval_in_methods_uses_outer_bindings() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            function f() {
                let x = "x";
                class C {
                    [eval("x")]() { return eval("x + 1"); }
                    field = eval("x + 2");
                    static #secret = eval("x + 3");
                    static { this.block = eval("x + 4") + C.#secret; }
                }
                let object = { get [eval("x")]() { return eval("x + 5"); } };
                return [new C().x(), new C().field, C.block, object.x].join();
            }
        "#}),
        TestAction::assert_eq("f()", js_str!("x1,x2,x4x3,x5")),
    ]);
}

#[test]
fn super_in_field_initializers() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            class B {
                get q() { return "bq"; }
                static get q() { return "static bq"; }
            }
            class A extends B {
                get q() { return "aq"; }
                field = super.q;
                ["computed"] = super.q;
                arrow = () => super.q;
                #secret = super.q;
                #secretArrow = () => super.q;
                static field = super.q;
                all() {
                    return [this.field, this.computed, this.arrow(), this.#secret, this.#secretArrow()].join();
                }
            }
            class Base { field = super.toString; }
            class P extends B {
                get q() { return "pq"; }
                static get q() { return "static pq"; }
                get #x() { return super.q; }
                set #x(v) { this.set = super.q + v; }
                static #m() { return super.q; }
                // eval, as a plain `super` without a home object falls back to `this`
                static get #y() { return eval("super.q"); }
                static set #y(v) { this.set = eval("super.q") + v; }
                all() {
                    this.#x = 1;
                    return [this.#x, this.set].join();
                }
                static all() {
                    this.#y = 1;
                    return [this.#m.call({}), this.#y, this.set].join();
                }
            }
        "#}),
        TestAction::assert_eq("new A().all()", js_str!("bq,bq,bq,bq,bq")),
        TestAction::assert_eq("A.field", js_str!("static bq")),
        TestAction::assert("new Base().field === Object.prototype.toString"),
        TestAction::assert_eq("new P().all()", js_str!("bq,bq1")),
        TestAction::assert_eq("P.all()", js_str!("static bq,static bq,static bq1")),
    ]);
}

#[test]
fn keys_and_heritage_are_strict_in_sloppy_code() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var frozen = Object.freeze({ a: 1 });
            function error(f) {
                try { f(); } catch (e) { return e.name; }
            }
            function* g() {
                try {
                    class C { [(yield 1, undeclared = 1)]() {} }
                } catch (e) {
                    sloppy = e.name;
                }
            }
        "#}),
        TestAction::assert_eq(
            indoc! {r#"
                [
                    () => class { [undeclared = 1]() {} },
                    () => class { [undeclared = 1]; },
                    () => class { static [undeclared = 1]; },
                    () => class extends (undeclared = Object) {},
                    () => class { [[undeclared] = [1]]() {} },
                    () => class { [eval("undeclared = 1")]() {} },
                    () => class { [frozen.a = 2]() {} },
                    () => class { [frozen["a"] = 2]() {} },
                    () => class { [delete frozen.a]() {} },
                    () => class { [delete frozen["a"]]() {} },
                    function f() { class C { [f = 1]() {} } },
                    function f() { class C { [f += 1]() {} } },
                    function f() { class C { [f++]() {} } },
                    function f() { class C { [eval("f = 1")]() {} } },
                ].map(error).join()
            "#},
            js_str!(
                "ReferenceError,ReferenceError,ReferenceError,ReferenceError,ReferenceError,ReferenceError,\
                TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError"
            ),
        ),
        TestAction::run("var i = g(); i.next(); i.next();"),
        TestAction::assert_eq("sloppy", js_str!("ReferenceError")),
        TestAction::run("class C { [eval('var q = 5; q')]() {} }"),
        TestAction::assert_eq("typeof q", js_str!("undefined")),
        // the code around it stays sloppy
        TestAction::assert_eq(
            indoc! {r#"
                function assign() { callee = 1; return "k"; }
                class D extends (0, Object) { [assign()]() {} }
                frozen.a = 2;
                after = 1;
                callee + after
            "#},
            2,
        ),
    ]);
}

#[test]
fn private_names_of_a_failed_class() {
    run_test_actions([TestAction::assert_eq(
        indoc! {r#"
            class Outer {
                #x = 1;
                get() {
                    try {
                        class Inner { #x; [missing]() {} }
                    } catch {}
                    return this.#x;
                }
            }
            new Outer().get()
        "#},
        1,
    )]);
}

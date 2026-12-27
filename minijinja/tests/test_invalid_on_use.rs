//! `Environment::set_invalid_raises_on_use` and `Environment::set_call_guard`.
#![cfg(feature = "builtins")]

use minijinja::value::{Value, ValueKind};
use minijinja::{CallKind, Environment, Error, ErrorKind, UndefinedBehavior};

fn poison() -> Value {
    Value::from(Error::new(ErrorKind::InvalidOperation, "poisoned"))
}

fn render(env: &Environment, source: &str) -> Result<String, Error> {
    env.render_str(source, minijinja::context! { secret => poison(), n => 2 })
}

fn failed(result: Result<String, Error>) -> bool {
    result.is_err_and(|err| err.to_string().contains("poisoned"))
}

fn on_use() -> Environment<'static> {
    let mut env = Environment::new();
    env.set_invalid_raises_on_use(true);
    env
}

#[test]
fn by_default_an_invalid_value_raises_when_loaded() {
    let env = Environment::new();
    assert!(failed(render(&env, "{{ [secret] | length }}")));
    // A branch that is never evaluated never loads it, in either mode.
    assert_eq!(render(&env, "{{ true or secret }}").unwrap(), "True");
}

#[test]
fn on_use_a_container_can_hold_one() {
    let env = on_use();
    assert_eq!(render(&env, "{{ [secret] | length }}").unwrap(), "1");
    assert_eq!(render(&env, "{{ [secret, 1] | length }}").unwrap(), "2");
    assert_eq!(render(&env, "{{ {'a': secret} | length }}").unwrap(), "1");
    assert_eq!(render(&env, "{% set x = secret %}ok").unwrap(), "ok");
    assert_eq!(render(&env, "{{ true or secret }}").unwrap(), "True");
}

#[test]
fn on_use_reading_one_out_of_a_container_holds_it_too() {
    let env = on_use();
    assert_eq!(render(&env, "{{ [[secret][0]] | length }}").unwrap(), "1");
    assert_eq!(
        render(&env, "{{ [{'a': secret}.a] | length }}").unwrap(),
        "1"
    );
}

#[test]
fn on_use_using_one_raises() {
    let env = on_use();
    for source in [
        "{{ secret }}",
        "{{ secret == 1 }}",
        "{{ secret != 1 }}",
        "{{ secret < 1 }}",
        "{{ secret + 1 }}",
        "{{ -secret }}",
        "{{ not secret }}",
        "{{ secret ~ 'a' }}",
        "{{ secret in [1] }}",
        "{{ 1 in secret }}",
        "{{ 1 in [secret] }}",
        "{{ 1 not in [2, secret] }}",
        "{{ 'y' if secret else 'n' }}",
        "{{ secret and 1 }}",
        "{{ secret or 1 }}",
        "{% for x in secret %}{% endfor %}",
        "{{ secret.attr }}",
        "{{ secret['key'] }}",
        "{{ secret[1:] }}",
        "{{ secret.upper() }}",
        "{{ secret() }}",
        "{% set a, b = secret %}",
        "{{ [secret] | first }}",
        "{{ 1 < secret < 3 }}",
    ] {
        assert!(failed(render(&env, source)), "{source} should raise");
    }
}

/// A containment check compares in order, so a match before the invalid item
/// ends it, and a mapping is checked by its keys.
#[test]
fn on_use_a_containment_check_uses_only_what_it_compares() {
    let env = on_use();
    assert_eq!(render(&env, "{{ 1 in [1, secret] }}").unwrap(), "True");
    assert_eq!(render(&env, "{{ 'a' in {'a': secret} }}").unwrap(), "True");
}

/// An operator raises for an element it reaches, in the order Python walks
/// containers, and answers when it decides before one. Every row measured on
/// ansible-core 2.19.13, an undefined and a failing element alike.
///
/// `[X] == [X]` is not a row: for a failing element read twice from one
/// variable Python answers true by identity, and here it raises.
#[test]
fn on_use_an_operator_raises_for_the_element_it_reaches() {
    let mut env = on_use();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    for (source, answer) in [
        ("[1, X] == [1, 2]", None),
        ("[2, X] == [1, 2]", Some("False")),
        ("[X, 1] == [1, 2]", None),
        ("[1, X] == [1]", Some("False")),
        ("[1, X] == 5", Some("False")),
        ("[1, X] != [1, 2]", None),
        ("[1, 2] == [1, X]", None),
        ("{'a': 1, 'b': X} == {'a': 1}", Some("False")),
        ("{'a': 1, 'b': X} == {'a': 2, 'b': 2}", Some("False")),
        ("{'a': 1, 'b': X} == {'a': 1, 'b': 2}", None),
        ("{'a': 1, 'b': X} == {'a': 1, 'c': 2}", Some("False")),
        ("{'a': 1, 'b': 2} != {'a': 1, 'b': X}", None),
        ("[1, X] < [1, 2]", None),
        ("[1, X] < [2, 2]", Some("True")),
        ("[1, X] <= [1]", Some("False")),
        ("0 < 1 == 1", Some("True")),
        ("[1, X] == [1, 2] == true", None),
        ("[1, 2] < [1, X] < [3]", None),
        ("1 in [1, X]", Some("True")),
        ("5 in [1, X]", None),
        ("5 not in [1, X]", None),
        ("5 in [[1, X]]", Some("False")),
        ("[1, 2] in [[1, X]]", None),
        ("[2, 2] in [[1, X]]", Some("False")),
        ("{'a': X} in [{'a': 1}]", None),
        ("{'a': X} in [{'b': 1}]", Some("False")),
        ("'a' in {'a': X}", Some("True")),
        ("'x' ~ [1]", Some("x[1]")),
        ("'x' ~ [X]", None),
        ("[X] ~ 'x'", None),
        ("'x' ~ {'a': {'b': [X]}}", None),
        ("'x' ~ ([1, X] + [2])", None),
        ("([1] + [X]) == [1, 2]", None),
        ("5 in ([1, X] + [2])", None),
        ("[3] > [2, X] > [2, 0]", None),
        ("[3] >= [1, X] >= [0]", Some("True")),
        ("[1, X] >= [1, 2] >= [0]", None),
        ("[1] <= [1, X] <= [1, 5]", None),
        ("[3] == [3] != [X]", None),
        ("[1] != [2] in [[X]]", None),
        ("[1] not in [[X]] != 1", None),
        ("[[1, X]] < [[1, 2]]", None),
        ("[[1, X]] < [[2, 2]]", Some("True")),
        ("[1, X] > [1, 2]", None),
        ("[1, X] >= [1, 2]", None),
        ("[1, X] <= [1, 2]", None),
        ("{X: 1}", None),
        ("{'a': 1}[X]", None),
        ("{'a': 1}[X] is undefined", None),
        ("{'a': X} < {'a': 1}", None),
    ] {
        let undefined = env.render_str(
            &format!("{{{{ {} }}}}", source.replace('X', "nope")),
            minijinja::context! {},
        );
        let invalid = render(
            &env,
            &format!("{{{{ {} }}}}", source.replace('X', "secret")),
        );
        match answer {
            Some(answer) => {
                assert_eq!(undefined.unwrap(), answer, "{source}");
                assert_eq!(invalid.unwrap(), answer, "{source}");
            }
            None => {
                let kind = undefined.expect_err(source).kind();
                assert_eq!(kind, ErrorKind::UndefinedError, "{source}");
                assert!(failed(invalid), "{source}");
            }
        }
    }
}

/// A one-shot iterator yields its items once, so the check and the comparison
/// share the one pass: the answers are those without the switch.
#[test]
fn on_use_a_comparison_reads_a_one_shot_iterator_once() {
    let mut plain = Environment::new();
    let mut checked = on_use();
    for env in [&mut plain, &mut checked] {
        env.set_undefined_behavior(UndefinedBehavior::Strict);
        env.add_function("once", || {
            Value::make_one_shot_iterator([1, 2, 3].into_iter())
        });
    }
    for (source, answer) in [
        ("[once()] < [range(1, 3)]", "False"),
        ("[once()] > [range(1, 3)]", "True"),
        ("[once()] >= [range(1, 4)]", "True"),
        ("[once()] == [range(1, 4)]", "True"),
        ("once() == [1, 2, 3]", "True"),
        ("once() == [1, 2]", "False"),
        ("once()[::-1] == [3, 2, 1]", "True"),
        ("[once()[::-1]] == [[3, 2, 1]]", "True"),
        // A slice and a list are of two kinds here, ordered as such.
        ("once()[::-1] < [3, 2, 2]", "False"),
        ("[3, 2, 1] in [once()[::-1]]", "True"),
        ("{'a': once()} < {'a': range(1, 5)}", "True"),
        ("[1] < [1, 2]", "True"),
        ("[1, 2] <= [1]", "False"),
        ("[1] < [1] + [2]", "True"),
    ] {
        let source = format!("{{{{ {source} }}}}");
        let ctx = minijinja::context! {};
        assert_eq!(plain.render_str(&source, &ctx).unwrap(), answer, "{source}");
        assert_eq!(
            checked.render_str(&source, &ctx).unwrap(),
            answer,
            "{source}"
        );
    }
}

/// An object with a text of its own shows no element, so `~` raises for none:
/// `loop` holds an undefined `previtem`, a module whatever it sets.
#[test]
fn on_use_a_concatenation_raises_only_for_what_it_prints() {
    let mut env = on_use();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.add_template("m", "{% set b = secret %}hello").unwrap();
    assert_eq!(
        render(&env, "{% for i in [1, 2] %}{{ 'x' ~ loop }} {% endfor %}").unwrap(),
        "x<loop 0/2> x<loop 1/2> "
    );
    #[cfg(feature = "multi_template")]
    assert_eq!(
        render(&env, "{% import 'm' as m %}{{ 'x' ~ m }}").unwrap(),
        "xhello"
    );
    // The check ends with the concatenation.
    assert!(render(&env, "{{ 'x' ~ [nope] }}").is_err());
    assert_eq!(
        Value::from(vec![Value::UNDEFINED]).to_string(),
        "[undefined]"
    );
}

/// An undefined container answers any key with itself where undefined chains,
/// so the key is not used. Measured on ansible-core 2.19.13.
#[test]
fn on_use_an_undefined_container_leaves_its_key_unread() {
    let mut env = on_use();
    env.set_undefined_behavior(UndefinedBehavior::StrictChainable);
    let chained = "{{ nope[nope2] | default('D') }}";
    assert_eq!(render(&env, chained).unwrap(), "D");
    assert!(render(&env, "{{ {'a': 1}[nope] | default('D') }}").is_err());
}

/// An element that renders a template as it is read: what that render prints
/// is not part of the text `~` writes.
#[test]
fn on_use_a_nested_render_is_not_part_of_what_is_written() {
    #[derive(Debug)]
    struct Lazy(&'static str);
    impl minijinja::value::Object for Lazy {
        fn repr(self: &std::sync::Arc<Self>) -> minijinja::value::ObjectRepr {
            minijinja::value::ObjectRepr::Seq
        }
        fn get_value(self: &std::sync::Arc<Self>, key: &Value) -> Option<Value> {
            let rendered = on_use().render_str(self.0, ()).ok().map(Value::from);
            rendered.filter(|_| key.as_usize() == Some(0))
        }
        fn enumerate(self: &std::sync::Arc<Self>) -> minijinja::value::Enumerator {
            minijinja::value::Enumerator::Seq(1)
        }
    }
    let mut env = on_use();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.add_global(
        "lazy",
        Value::from_object(Lazy("{{ [nope] | string | length }}")),
    );
    let answer = render(&env, "{{ 'x' ~ lazy }}").unwrap();
    assert_eq!(answer, "x['11']");
    assert!(render(&env, "{{ 'x' ~ [lazy, nope] }}").is_err());
}

/// A parameter's default stands for an argument that was not given; an
/// undefined one was. Measured on ansible-core 2.19.13.
#[test]
#[cfg(feature = "macros")]
fn on_use_a_macro_default_does_not_replace_an_undefined_argument() {
    let macros = "{% macro srv(n, port=80) %}{{ n }}:{{ port }}{% endmacro %}\
         {% macro soft(b=2) %}{{ b | default('D') }}{% endmacro %}\
         {% macro on(b) %}{{ soft(b) }}{% endmacro %}\
         {% macro truth(b) %}{% if b %}y{% endif %}{% endmacro %}";
    let mut env = on_use();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    for (call, answer) in [
        ("srv()", None),
        ("srv() ~ ''", None),
        ("truth()", None),
        ("srv('w')", Some("w:80")),
        ("srv('w', 1)", Some("w:1")),
        ("srv('w', nope)", None),
        ("srv('w', port=nope)", None),
        ("srv('w', 1 if false)", Some("w:")),
        ("srv('w', port=(1 if false))", Some("w:")),
        ("soft()", Some("2")),
        ("soft(nope)", Some("D")),
        ("soft(b=nope)", Some("D")),
        ("on()", Some("D")),
    ] {
        let rendered = render(&env, &format!("{macros}{{{{ {call} }}}}"));
        match answer {
            Some(answer) => assert_eq!(rendered.unwrap(), answer, "{call}"),
            None => assert!(rendered.is_err(), "{call}"),
        }
    }
    // Without the switch the default applies to both, as it always did, and a
    // missing `else` is as silent.
    let mut strict = Environment::new();
    strict.set_undefined_behavior(UndefinedBehavior::Strict);
    let silent = "{% macro m(a) %}[{{ a }}]{% endmacro %}{{ m('x' if false) }}";
    assert_eq!(render(&strict, silent).unwrap(), "[]");
    let env = Environment::new();
    let source = format!("{macros}{{{{ srv('w', nope) }}}}");
    assert_eq!(render(&env, &source).unwrap(), "w:80");
}

/// Without the switch the operators answer as they always did.
#[test]
fn by_default_an_operator_compares_an_undefined_element() {
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    let ctx = minijinja::context! {};
    assert_eq!(
        env.render_str("{{ [nope] == [1] }} {{ 1 in [nope] }}", &ctx)
            .unwrap(),
        "False False"
    );
    let source =
        "{{ [nope] < [1] }} {{ 0 < 1 != [nope] }} {{ 'x' ~ [nope] }} {{ {nope: 1} | length }}";
    assert_eq!(
        env.render_str(source, &ctx).unwrap(),
        "True True x[undefined] 1"
    );
}

/// An undefined element fails only where the undefined behavior is strict; an
/// invalid one always does.
#[test]
fn on_use_a_lenient_environment_compares_an_undefined_element() {
    let env = on_use();
    for (source, answer) in [
        ("[X] == [1]", "False"),
        ("5 in [X]", "False"),
        ("[X] < [1]", "True"),
        ("'x' ~ [X]", "x[undefined]"),
        ("{X: 1} | length", "1"),
    ] {
        let source = format!("{{{{ {source} }}}}");
        let undefined = render(&env, &source.replace('X', "nope"));
        assert_eq!(undefined.unwrap(), answer, "{source}");
        assert!(
            failed(render(&env, &source.replace('X', "secret"))),
            "{source}"
        );
    }
}

#[test]
fn a_guard_can_hand_back_a_value_for_a_filter_or_a_test() {
    let mut env = on_use();
    env.add_filter("kind", |_: Value| "plain");
    env.set_call_guard(|_, kind, name, args| {
        let held = args
            .first()
            .is_some_and(|arg| arg.kind() == ValueKind::Invalid);
        Ok(match (kind, name) {
            (CallKind::Filter, "kind") if held => Some(Value::from("sealed")),
            (CallKind::Filter | CallKind::Test, _) if held => args.first().cloned(),
            _ => None,
        })
    });
    assert_eq!(render(&env, "{{ secret | kind }}").unwrap(), "sealed");
    // The guard's value carries on: the test yields the invalid value itself,
    // and the filter after it names it.
    assert_eq!(
        render(&env, "{{ (secret is defined) | kind }}").unwrap(),
        "sealed"
    );
    assert!(failed(render(&env, "{{ secret | upper }}")));
    assert!(failed(render(&env, "{{ 'y' if secret is defined }}")));
    assert_eq!(render(&env, "{{ n | upper }}").unwrap(), "2");
}

#[test]
fn a_guard_sees_filters_applied_through_the_state() {
    let mut env = on_use();
    env.set_call_guard(|_, kind, name, args| {
        if kind == CallKind::Filter
            && name == "upper"
            && args.iter().any(|arg| arg.kind() == ValueKind::Invalid)
        {
            return Err(Error::new(ErrorKind::InvalidOperation, "guarded"));
        }
        Ok(None)
    });
    let result = render(&env, "{{ [secret] | map('upper') | list }}");
    assert!(result.is_err_and(|err| err.to_string().contains("guarded")));
}

#[test]
fn a_guard_can_refuse_a_function_or_a_method() {
    let mut env = on_use();
    env.set_call_guard(|_, kind, name, _| {
        Ok(match (kind, name) {
            (CallKind::Function, "range") => Some(Value::from("no range")),
            (CallKind::Method, "items") => Some(Value::from("no items")),
            _ => None,
        })
    });
    assert_eq!(render(&env, "{{ range(3) }}").unwrap(), "no range");
    assert_eq!(render(&env, "{{ {'a': 1}.items() }}").unwrap(), "no items");
}

/// Every place a held value is used raises, the parts of an expression
/// included: an item key, a slice bound, an autoescape mode.
#[test]
fn on_use_the_parts_of_an_expression_are_used_too() {
    let env = on_use();
    for source in [
        "{{ {'a': 1}[secret] }}",
        "{{ [1, 2][secret] }}",
        "{{ [1, 2][secret:] }}",
        "{{ [1, 2][:secret] }}",
        "{{ [1, 2][::secret] }}",
        "{% autoescape secret %}{{ '<' }}{% endautoescape %}",
    ] {
        assert!(failed(render(&env, source)), "{source} should raise");
    }
}

/// A containment check reads an iterable once: one that yields its items only
/// once still answers.
#[test]
fn on_use_a_containment_check_reads_an_iterable_once() {
    let env = on_use();
    let once = Value::make_one_shot_iterator([1, 2, 3].into_iter().map(Value::from));
    let rv = env
        .render_str(
            "{{ 2 in it }}|{{ 2 not in it2 }}",
            minijinja::context! {
                it => once,
                it2 => Value::make_one_shot_iterator([1, 2].into_iter().map(Value::from)),
            },
        )
        .unwrap();
    assert_eq!(rv, "True|False");
}

/// A call of a value with no name is guarded too, as an object call.
#[test]
fn a_guard_sees_a_call_with_no_name() {
    let mut env = on_use();
    env.add_function("make", || Value::from_function(|| "called"));
    env.set_call_guard(|_, kind, name, _| {
        Ok((kind == CallKind::Object && name.is_empty()).then(|| Value::from("guarded")))
    });
    assert_eq!(render(&env, "{{ (make())() }}").unwrap(), "guarded");
}

/// The guard is asked only about a filter or test that exists, on every path.
#[test]
fn an_unknown_name_fails_as_unknown_before_the_guard() {
    let mut env = on_use();
    env.set_call_guard(|_, _, name, _| Ok((name == "nope").then(|| Value::from("guarded"))));
    for source in [
        "{{ 1 | nope }}",
        "{{ [1] | map('nope') | list }}",
        "{{ 1 is nope }}",
    ] {
        let err = render(&env, source).expect_err(source);
        assert!(
            matches!(
                err.kind(),
                ErrorKind::UnknownFilter | ErrorKind::UnknownTest
            ),
            "{source}: {err}"
        );
    }
}

//! Operators on containers that hold an invalid or an undefined value, where
//! [`set_invalid_raises_on_use`](crate::Environment::set_invalid_raises_on_use)
//! is on.
//!
//! Comparing with an element uses it, so the operator raises -- but only for
//! an element the comparison reaches, in the order Python walks containers.
//! Measured on ansible-core 2.19.13, with `u` undefined:
//!
//! ```text
//! [2, u] == [1, 2]     False      [1, u] == [1, 2]      raises
//! [1, u] == [1]        False      {'a': u} == {'b': 1}  False
//! [1, u] < [2, 2]      True       [1, u] < [1, 2]       raises
//! 1 in [1, u]          True       5 in [1, u]           raises
//! 'x' ~ [1, u]         raises     [1, 2] in [[1, u]]    raises
//! ```

use crate::error::Error;
use crate::utils::UndefinedBehavior;
use crate::value::{ops, DynObject, ObjectRepr, Value, ValueRepr};

/// How deep a container is walked; one nested further is compared as it is
/// without the feature, whose own recursion is not bounded either.
const MAX_DEPTH: usize = 128;

/// Whether `object` is a list, `a + b` included: a sequence of known length,
/// the test its text is written by. Anything else that iterates may yield its
/// items only once.
fn is_list(object: &DynObject) -> bool {
    matches!(object.repr(), ObjectRepr::Seq | ObjectRepr::Iterable)
        && object.enumerator_len().is_some()
}

/// Raise for `value` itself: it is about to be used.
fn usable(value: &Value, undefined: UndefinedBehavior) -> Result<(), Error> {
    if let ValueRepr::Invalid(_) = value.0 {
        value.clone().validate()?;
    }
    undefined.assert_value_not_undefined(value)
}

/// Whether two elements are equal, each used by the question.
fn elements_eq(
    a: &Value,
    b: &Value,
    undefined: UndefinedBehavior,
    depth: usize,
) -> Result<bool, Error> {
    usable(a, undefined)?;
    usable(b, undefined)?;
    eq_at(a, b, undefined, depth + 1)
}

/// `a == b`, raising for the first unusable element the comparison reaches.
pub(super) fn eq(a: &Value, b: &Value, undefined: UndefinedBehavior) -> Result<bool, Error> {
    eq_at(a, b, undefined, 0)
}

fn eq_at(a: &Value, b: &Value, undefined: UndefinedBehavior, depth: usize) -> Result<bool, Error> {
    let (ValueRepr::Object(left), ValueRepr::Object(right)) = (&a.0, &b.0) else {
        return Ok(a == b);
    };
    if depth > MAX_DEPTH || left.is_same_object(right) {
        return Ok(a == b);
    }
    if left.is_same_object_type(right) && left.custom_cmp(right).is_some() {
        return Ok(a == b);
    }
    if is_list(left) && is_list(right) {
        if left.enumerator_len() != right.enumerator_len() {
            return Ok(false);
        }
        let (Some(ours), Some(theirs)) = (left.try_iter(), right.try_iter()) else {
            return Ok(false);
        };
        for (x, y) in ours.zip(theirs) {
            if !elements_eq(&x, &y, undefined, depth)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    if !matches!(
        (left.repr(), right.repr()),
        (ObjectRepr::Map, ObjectRepr::Map)
    ) {
        return Ok(a == b);
    }
    match (left.enumerator_len(), right.enumerator_len()) {
        (Some(ours), Some(theirs)) if ours == theirs => {}
        _ => return Ok(a == b),
    }
    for (key, x) in left.try_iter_pairs().into_iter().flatten() {
        let Some(y) = right.get_value(&key) else {
            return Ok(false);
        };
        if !elements_eq(&x, &y, undefined, depth)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Raise for the first unusable element ordering `a` and `b` reaches: two
/// sequences are ordered by the first elements that differ.
pub(super) fn assert_orderable(
    a: &Value,
    b: &Value,
    undefined: UndefinedBehavior,
) -> Result<(), Error> {
    let (ValueRepr::Object(left), ValueRepr::Object(right)) = (&a.0, &b.0) else {
        return Ok(());
    };
    if !(is_list(left) && is_list(right)) || left.is_same_object(right) {
        return Ok(());
    }
    let (Some(ours), Some(theirs)) = (left.try_iter(), right.try_iter()) else {
        return Ok(());
    };
    for (x, y) in ours.zip(theirs) {
        if !elements_eq(&x, &y, undefined, 0)? {
            return assert_orderable(&x, &y, undefined);
        }
    }
    Ok(())
}

/// Raise when the text of `value` would show an unusable element.
///
/// An iterator is left alone: reading it would consume it.
pub(super) fn assert_printable(value: &Value, undefined: UndefinedBehavior) -> Result<(), Error> {
    printable_at(value, undefined, 0)
}

fn printable_at(value: &Value, undefined: UndefinedBehavior, depth: usize) -> Result<(), Error> {
    let ValueRepr::Object(object) = &value.0 else {
        return Ok(());
    };
    if depth > MAX_DEPTH {
        return Ok(());
    }
    let shown = |element: &Value| {
        usable(element, undefined)?;
        printable_at(element, undefined, depth + 1)
    };
    if is_list(object) {
        object
            .try_iter()
            .into_iter()
            .flatten()
            .try_for_each(|element| shown(&element))
    } else if object.repr() == ObjectRepr::Map {
        object
            .try_iter_pairs()
            .into_iter()
            .flatten()
            .try_for_each(|(_, element)| shown(&element))
    } else {
        Ok(())
    }
}

/// Whether `container` holds `needle`, as the `in` operator asks it.
///
/// The items are compared in order, in one pass, and a match before an
/// unusable one ends the check. A mapping is checked by its keys, and a string
/// by its text, so neither reads a value. One pass matters: an iterable may
/// yield its items only once.
pub(super) fn contains(
    container: &Value,
    needle: &Value,
    undefined: UndefinedBehavior,
) -> Result<Value, Error> {
    if let ValueRepr::Object(ref object) = container.0 {
        if matches!(object.repr(), ObjectRepr::Seq | ObjectRepr::Iterable) {
            for item in object.try_iter().into_iter().flatten() {
                if elements_eq(&item, needle, undefined, 0)? {
                    return Ok(Value::from(true));
                }
            }
            return Ok(Value::from(false));
        }
    }
    ops::contains(container, needle)
}

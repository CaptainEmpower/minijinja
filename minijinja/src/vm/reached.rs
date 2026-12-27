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

//!
//! Each operator checks an element as it compares it, in one pass: an iterator
//! may yield its items only once, so a check before the comparison would leave
//! it nothing to compare.
//!
//! There is no tuple type here, so `(1, u) == [1, 2]` raises where Python, which
//! tells the two apart by type, answers false.

use std::cmp::Ordering;

use crate::error::Error;
use crate::utils::UndefinedBehavior;
use crate::value::{ops, printed, DynObject, ObjectRepr, Value, ValueRepr};

/// How deep a container is walked; one nested further is compared as it is
/// without the feature, whose own recursion is not bounded either.
const MAX_DEPTH: usize = 128;

fn is_sequence(object: &DynObject) -> bool {
    matches!(object.repr(), ObjectRepr::Seq | ObjectRepr::Iterable)
}

/// The two objects to walk, or none where the plain comparison decides
/// without reading an element: scalars, one object twice, or a type with a
/// comparison of its own.
fn walked<'a>(a: &'a Value, b: &'a Value, depth: usize) -> Option<(&'a DynObject, &'a DynObject)> {
    let (ValueRepr::Object(left), ValueRepr::Object(right)) = (&a.0, &b.0) else {
        return None;
    };
    if depth > MAX_DEPTH
        || left.is_same_object(right)
        || (left.is_same_object_type(right) && left.custom_cmp(right).is_some())
    {
        return None;
    }
    Some((left, right))
}

/// Raise for either of two elements: the question is about to use them.
fn both_usable(a: &Value, b: &Value, undefined: UndefinedBehavior) -> Result<(), Error> {
    a.assert_usable(undefined)?;
    b.assert_usable(undefined)
}

/// The number of items left in `iter`, if it knows.
fn exact_len(iter: &impl Iterator) -> Option<usize> {
    match iter.size_hint() {
        (low, Some(high)) if low == high => Some(low),
        _ => None,
    }
}

/// `a == b`, raising for the first unusable element the comparison reaches.
pub(super) fn eq(a: &Value, b: &Value, undefined: UndefinedBehavior) -> Result<bool, Error> {
    eq_at(a, b, undefined, 0)
}

fn eq_at(a: &Value, b: &Value, undefined: UndefinedBehavior, depth: usize) -> Result<bool, Error> {
    let Some((left, right)) = walked(a, b, depth) else {
        return Ok(a == b);
    };
    if is_sequence(left) && is_sequence(right) {
        let (Some(mut ours), Some(mut theirs)) = (left.try_iter(), right.try_iter()) else {
            return Ok(false);
        };
        // Lists of different lengths differ before an element is read.
        if let (Some(ours), Some(theirs)) = (exact_len(&ours), exact_len(&theirs)) {
            if ours != theirs {
                return Ok(false);
            }
        }
        loop {
            let (x, y) = match (ours.next(), theirs.next()) {
                (Some(x), Some(y)) => (x, y),
                (None, None) => return Ok(true),
                _ => return Ok(false),
            };
            both_usable(&x, &y, undefined)?;
            if !eq_at(&x, &y, undefined, depth + 1)? {
                return Ok(false);
            }
        }
    }
    if (left.repr(), right.repr()) != (ObjectRepr::Map, ObjectRepr::Map) {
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
        both_usable(&x, &y, undefined)?;
        if !eq_at(&x, &y, undefined, depth + 1)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// How `a` and `b` are ordered, raising for the first unusable element that
/// reaches: two sequences are ordered by the first elements that differ, two
/// mappings by their first differing pairs.
pub(super) fn cmp(a: &Value, b: &Value, undefined: UndefinedBehavior) -> Result<Ordering, Error> {
    cmp_at(a, b, undefined, 0)
}

fn cmp_at(
    a: &Value,
    b: &Value,
    undefined: UndefinedBehavior,
    depth: usize,
) -> Result<Ordering, Error> {
    let Some((left, right)) = walked(a, b, depth) else {
        return Ok(a.cmp(b));
    };
    let by_elements = if is_sequence(left) && is_sequence(right) {
        let (Some(ours), Some(theirs)) = (left.try_iter(), right.try_iter()) else {
            return Ok(a.cmp(b));
        };
        cmp_items(ours, theirs, |x, y| {
            both_usable(x, y, undefined)?;
            cmp_at(x, y, undefined, depth + 1)
        })?
    } else if (left.repr(), right.repr()) == (ObjectRepr::Map, ObjectRepr::Map) {
        let (Some(ours), Some(theirs)) = (left.try_iter_pairs(), right.try_iter_pairs()) else {
            return Ok(a.cmp(b));
        };
        cmp_items(ours, theirs, |(key, x), (other, y)| {
            match cmp_at(key, other, undefined, depth + 1)? {
                Ordering::Equal => {
                    both_usable(x, y, undefined)?;
                    cmp_at(x, y, undefined, depth + 1)
                }
                decided => Ok(decided),
            }
        })?
    } else {
        return Ok(a.cmp(b));
    };
    // A list and `a + b` are of different kinds, which the plain comparison
    // orders without reading either.
    Ok(a.kind().cmp(&b.kind()).then(by_elements))
}

/// The order of the first items that differ, or of the lengths.
fn cmp_items<T>(
    mut ours: impl Iterator<Item = T>,
    mut theirs: impl Iterator<Item = T>,
    order: impl Fn(&T, &T) -> Result<Ordering, Error>,
) -> Result<Ordering, Error> {
    loop {
        match (ours.next(), theirs.next()) {
            (Some(x), Some(y)) => match order(&x, &y)? {
                Ordering::Equal => {}
                decided => return Ok(decided),
            },
            (Some(_), None) => return Ok(Ordering::Greater),
            (None, Some(_)) => return Ok(Ordering::Less),
            (None, None) => return Ok(Ordering::Equal),
        }
    }
}

/// `a ~ b`, raising where the text would show an unusable element.
///
/// The writer of a container's text reports one as it writes it, so an object
/// with a text of its own (`loop`, a module) is asked for nothing it does not
/// print.
pub(super) fn concat(a: Value, b: &Value, undefined: UndefinedBehavior) -> Result<Value, Error> {
    printed::checked(undefined, || ops::string_concat(a, b))
}

/// Whether `container` holds `needle`, as the `in` operator asks it.
///
/// The items are compared in order, in one pass, and a match before an
/// unusable one ends the check. A mapping is checked by its keys, and a string
/// by its text, so neither reads a value.
pub(super) fn contains(
    container: &Value,
    needle: &Value,
    undefined: UndefinedBehavior,
) -> Result<Value, Error> {
    if let ValueRepr::Object(ref object) = container.0 {
        if is_sequence(object) {
            for item in object.try_iter().into_iter().flatten() {
                both_usable(&item, needle, undefined)?;
                if eq_at(&item, needle, undefined, 1)? {
                    return Ok(Value::from(true));
                }
            }
            return Ok(Value::from(false));
        }
    }
    ops::contains(container, needle)
}

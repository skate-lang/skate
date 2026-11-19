//! `@skate.i18n`'s natives. The checker reads a translator's chain when
//! the program is compiled and lowers each call to one of the private
//! natives here (`make`, `addCatalogs`, `bindLocale`) with what it read,
//! so the public ones' bodies never run.
//!
//! A translator is held as three values: the default language, the
//! fallback map, and every catalog's messages, by language and then by
//! key (the names code reads a message by, joined with `.`). Each
//! message is the template the checker built for it.

use indexmap::IndexMap;
use skate_bytecode::TypeDesc;
use skate_vm::{Args, Key, Trap, Value, Vm};

use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.i18n.Translator.create", lowered),
    ("@skate.i18n.Translator.addMessages", lowered),
    ("@skate.i18n.Translator.matchLocale", lowered),
    ("@skate.i18n.make", make),
    ("@skate.i18n.addCatalogs", add_catalogs),
    ("@skate.i18n.bindLocale", bind_locale),
];

fn lowered(_: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    Err(wrong(
        "a translator's call the compiler works out ran as itself",
    ))
}

/// A translator's parts.
struct Translator {
    default: String,
    fallback: IndexMap<Key, Value>,
    catalogs: IndexMap<Key, Value>,
}

impl Translator {
    fn read(value: &Value) -> Result<Translator, Trap> {
        let Value::Array(parts) = value else {
            return Err(wrong("a `Translator` that isn't one"));
        };
        let (Some(default), Some(Value::Map(fallback)), Some(Value::Map(catalogs))) =
            (parts.first(), parts.get(1), parts.get(2))
        else {
            return Err(wrong("a `Translator` that isn't one"));
        };
        Ok(Translator {
            default: default.as_str().to_string(),
            fallback: (***fallback).clone(),
            catalogs: (***catalogs).clone(),
        })
    }

    fn write(self) -> Value {
        Value::array(vec![
            Value::str(self.default),
            Value::map(self.fallback),
            Value::map(self.catalogs),
        ])
    }

    /// The served locale `tag` names, as its catalogs write it, case
    /// aside.
    fn find_served(&self, tag: &str) -> Option<String> {
        self.catalogs
            .keys()
            .map(|key| key.0.as_str())
            .find(|served| served.eq_ignore_ascii_case(tag))
            .map(str::to_string)
    }

    /// The message `key` in `locale`, else in the default language.
    fn find_message(&self, locale: &str, key: &str) -> Option<Value> {
        [locale, self.default.as_str()]
            .into_iter()
            .find_map(|locale| {
                let Value::Map(messages) = self.catalogs.get(&Key(Value::str(locale)))? else {
                    return None;
                };
                messages.get(&Key(Value::str(key))).cloned()
            })
    }
}

/// The items of an array argument.
fn items(value: &Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items.iter().cloned().collect(),
        _ => Vec::new(),
    }
}

fn make(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let default = vm.arg(args, 0).as_str().to_string();
    let fallback = items(vm.arg(args, 1))
        .into_iter()
        .zip(items(vm.arg(args, 2)))
        .map(|(from, to)| (Key(from), to))
        .collect();
    Ok(Translator {
        default,
        fallback,
        catalogs: IndexMap::new(),
    }
    .write())
}

fn add_catalogs(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let mut translator = Translator::read(vm.arg(args, 0))?;
    let locales = items(vm.arg(args, 1));
    let keys = items(vm.arg(args, 2));
    let messages = items(vm.arg(args, 3));
    for ((locale, keys), messages) in locales.into_iter().zip(keys).zip(messages) {
        let entry = translator
            .catalogs
            .entry(Key(locale))
            .or_insert_with(|| Value::map(IndexMap::new()));
        let Value::Map(catalog) = entry else {
            return Err(wrong("a `Translator` that isn't one"));
        };
        let mut catalog = (***catalog).clone();
        for (key, message) in items(&keys).into_iter().zip(items(&messages)) {
            catalog.insert(Key(key), message);
        }
        *entry = Value::map(catalog);
    }
    Ok(translator.write())
}

fn bind_locale(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let translator = Translator::read(vm.arg(args, 0))?;
    let preferred = match vm.arg(args, 2) {
        Value::Null => None,
        tag => Some(tag.as_str().to_string()),
    };
    let Value::Type(bound) = vm.arg(args, 3).clone() else {
        return Err(wrong("a bound translator without its type"));
    };
    let locale = preferred
        .and_then(|tag| translator.find_served(&tag))
        .unwrap_or_else(|| translator.default.clone());
    build(vm, &translator, &locale, &bound, "")
}

/// A record of `ty`'s shape, each field the message of its key (`prefix`
/// and the field's name), or a record of its own for a section; the
/// top-level `locale` is the locale bound.
fn build(
    vm: &Vm<'_>,
    translator: &Translator,
    locale: &str,
    ty: &TypeDesc,
    prefix: &str,
) -> Result<Value, Trap> {
    let TypeDesc::Record { tag, .. } = ty else {
        return Err(wrong("a bound translator whose type isn't a record"));
    };
    let code = vm.code();
    let layout = &code.layouts[usize::from(tag.0)];
    let mut fields = Vec::with_capacity(layout.fields.len());
    for (id, field_ty) in layout.fields.iter().zip(&layout.field_types) {
        let name = &code.fields[usize::from(id.0)];
        let key = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        let value = match field_ty {
            TypeDesc::Record { .. } => build(vm, translator, locale, field_ty, &key)?,
            _ if prefix.is_empty() && name == "locale" => Value::str(locale),
            _ => translator.find_message(locale, &key).ok_or_else(|| {
                wrong(&format!("no message `{key}` in `{locale}` or the default"))
            })?,
        };
        fields.push(value);
    }
    Ok(Value::record(tag.0, fields))
}

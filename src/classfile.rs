//! A reader for Java class files, with only what the dependency index needs: the classes a class mentions,
//! its source file, whether it declares a constant other classes copy, whether it has test methods, and the
//! `$i$f$name` markers Kotlin leaves in a method that inlined a function, and the calls that load classes in ways no
//! class file shows (reflection, `ServiceLoader`). The format is small and stable.

use crate::util::sha256_hex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClassInfo {
    /// Internal name, such as `sample/core/Pricing`.
    pub name: String,
    pub hash: String,
    pub source_file: Option<String>,
    pub super_name: Option<String>,
    pub is_abstract: bool,
    /// Every class name this class mentions anywhere: class constants, descriptors, generic signatures, and text that
    /// looks like a class name (`Class.forName("a.B")`). Names of classes outside the project are filtered out later.
    pub refs: Vec<String>,
    pub has_test_methods: bool,
    /// A non-private `static final` field with a constant value: other classes copy that value into their own code.
    pub declares_constant: bool,
    /// The names of those fields.
    #[serde(default)]
    pub constants: Vec<String>,
    /// Names of inline functions this class called, from the `$i$f$name` local variables Kotlin leaves behind.
    pub inline_calls: Vec<String>,
    /// The calls this class makes that can reach classes no class file names: `Class.forName`, `ServiceLoader.load`, ...
    #[serde(default)]
    pub dynamic_loading: Vec<String>,
    /// The JUnit `@Tag` values on the class and its methods (also inside `@Tags`, or on an annotation class: its meta-tags).
    #[serde(default)]
    pub tags: Vec<String>,
    /// The internal names of the annotations on the class and its methods. One of them may carry tags of its own.
    #[serde(default)]
    pub annotations: Vec<String>,
    /// The interfaces the class implements, by internal name. JUnit gives a class the tags of its interfaces.
    #[serde(default)]
    pub interfaces: Vec<String>,
}

const TEST_ANNOTATIONS: [&str; 6] = [
    "Lorg/junit/Test;",
    "Lorg/junit/jupiter/api/Test;",
    "Lorg/junit/jupiter/params/ParameterizedTest;",
    "Lorg/junit/jupiter/api/RepeatedTest;",
    "Lorg/junit/jupiter/api/TestFactory;",
    "Lorg/junit/jupiter/api/TestTemplate;",
];

const ACC_PRIVATE: u16 = 0x0002;
const ACC_STATIC: u16 = 0x0008;
const ACC_FINAL: u16 = 0x0010;
const ACC_ABSTRACT: u16 = 0x0400;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(count).filter(|end| *end <= self.data.len()).ok_or("class file ends too early")?;
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u1(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u2(&mut self) -> Result<u16, String> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u4(&mut self) -> Result<u32, String> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn skip(&mut self, count: usize) -> Result<(), String> {
        self.take(count).map(|_| ())
    }
}

enum Constant {
    Utf8(String),
    Class(u16),
    /// A field, method or interface method reference: its class and its name and type.
    Member(u16, u16),
    /// A name and a descriptor.
    NameAndType(u16, u16),
    Other,
}

struct Pool(Vec<Constant>);

impl Pool {
    fn utf8(&self, index: u16) -> Option<&str> {
        match self.0.get(index as usize) {
            Some(Constant::Utf8(text)) => Some(text),
            _ => None,
        }
    }

    fn class_name(&self, index: u16) -> Option<&str> {
        match self.0.get(index as usize) {
            Some(Constant::Class(name)) => self.utf8(*name),
            _ => None,
        }
    }
}

/// Reads one class file. An error means the bytes are not a class file this reader understands.
pub fn parse(bytes: &[u8]) -> Result<ClassInfo, String> {
    let mut reader = Reader { data: bytes, pos: 0 };
    if reader.u4()? != 0xCAFE_BABE {
        return Err("not a class file".into());
    }
    reader.skip(4)?; // minor and major version
    let pool = read_pool(&mut reader)?;
    let access = reader.u2()?;
    let this_class = reader.u2()?;
    let super_class = reader.u2()?;
    let name = pool.class_name(this_class).ok_or("class has no name")?.to_string();
    let super_name = if super_class == 0 { None } else { pool.class_name(super_class).map(str::to_string) };
    let mut interfaces = Vec::new();
    for _ in 0..reader.u2()? {
        interfaces.extend(pool.class_name(reader.u2()?).map(str::to_string));
    }

    let mut constants = Vec::new();
    for _ in 0..reader.u2()? {
        let field_access = reader.u2()?;
        let field_name = reader.u2()?;
        reader.skip(2)?; // descriptor
        for _ in 0..reader.u2()? {
            let attribute = attribute_header(&mut reader, &pool)?;
            if attribute.name == "ConstantValue" && field_access & ACC_STATIC != 0 && field_access & ACC_FINAL != 0 && field_access & ACC_PRIVATE == 0 {
                constants.push(pool.utf8(field_name).unwrap_or("?").to_string());
            }
            reader.skip(attribute.length)?;
        }
    }

    let mut has_test_methods = false;
    let mut annotations = Annotations::default();
    let mut inline_calls = BTreeSet::new();
    for _ in 0..reader.u2()? {
        reader.skip(6)?; // access, name, descriptor
        for _ in 0..reader.u2()? {
            let attribute = attribute_header(&mut reader, &pool)?;
            let body = reader.take(attribute.length)?;
            match attribute.name.as_str() {
                "RuntimeVisibleAnnotations" => {
                    let mut on_method = Annotations::default();
                    read_annotations(body, &pool, &mut on_method)?;
                    has_test_methods |= on_method.types.iter().any(|name| TEST_ANNOTATIONS.contains(&format!("L{name};").as_str()));
                    annotations.add(on_method);
                }
                "Code" => inline_calls.extend(inline_markers(body, &pool)?),
                _ => {}
            }
        }
    }

    let mut source_file = None;
    for _ in 0..reader.u2()? {
        let attribute = attribute_header(&mut reader, &pool)?;
        let body = reader.take(attribute.length)?;
        if attribute.name == "SourceFile" && body.len() >= 2 {
            source_file = pool.utf8(u16::from_be_bytes([body[0], body[1]])).map(str::to_string);
        }
        if attribute.name == "RuntimeVisibleAnnotations" {
            read_annotations(body, &pool, &mut annotations)?;
        }
    }

    let mut refs = referenced_names(&pool);
    refs.remove(&name);
    let dynamic_loading = dynamic_loading(&pool);
    Ok(ClassInfo {
        name,
        hash: sha256_hex(bytes),
        source_file,
        super_name,
        is_abstract: access & ACC_ABSTRACT != 0,
        refs: refs.into_iter().collect(),
        has_test_methods,
        declares_constant: !constants.is_empty(),
        constants,
        inline_calls: inline_calls.into_iter().collect(),
        dynamic_loading,
        tags: annotations.tags.into_iter().collect(),
        annotations: annotations.types.into_iter().collect(),
        interfaces,
    })
}

/// The calls in the constant pool that load or reach classes by a name or a registry made at run time, by a readable name.
/// Only calls count, not a mere mention: every lambda names `MethodHandles$Lookup` in its bootstrap method, and that loads nothing.
fn dynamic_loading(pool: &Pool) -> Vec<String> {
    let mut found = BTreeSet::new();
    for constant in &pool.0 {
        let Constant::Member(class, name_and_type) = constant else { continue };
        let Some(Constant::NameAndType(name, descriptor)) = pool.0.get(*name_and_type as usize) else { continue };
        let (Some(class), Some(name), Some(descriptor)) = (pool.class_name(*class), pool.utf8(*name), pool.utf8(*descriptor)) else { continue };
        if let Some(kind) = dynamic_call(class, name, descriptor) {
            found.insert(kind.to_string());
        }
    }
    found.into_iter().collect()
}

fn dynamic_call(class: &str, name: &str, descriptor: &str) -> Option<&'static str> {
    match (class, name) {
        ("java/lang/Class", "forName") => Some("Class.forName"),
        // Any class loader, whatever type the call names: `loadClass(String)` and `loadClass(String, boolean)`.
        (_, "loadClass") if descriptor.starts_with("(Ljava/lang/String;") => Some("ClassLoader.loadClass"),
        ("java/util/ServiceLoader", _) => Some("ServiceLoader"),
        ("java/lang/invoke/MethodHandles", "lookup" | "publicLookup" | "privateLookupIn") => Some("MethodHandles.lookup"),
        ("java/lang/invoke/MethodHandles$Lookup", _) if name.starts_with("find") || name.starts_with("unreflect") => Some("MethodHandles.Lookup"),
        ("java/lang/reflect/Proxy", "newProxyInstance" | "getProxyClass") => Some("Proxy"),
        (class, _) if class.starts_with("kotlin/reflect/full/") => Some("kotlin.reflect.full"),
        _ => None,
    }
}

fn read_pool(reader: &mut Reader) -> Result<Pool, String> {
    let count = reader.u2()? as usize;
    let mut constants = Vec::with_capacity(count);
    constants.push(Constant::Other); // index 0 is not used
    while constants.len() < count {
        let tag = reader.u1()?;
        let constant = match tag {
            1 => {
                let length = reader.u2()? as usize;
                Constant::Utf8(String::from_utf8_lossy(reader.take(length)?).into_owned())
            }
            7 => Constant::Class(reader.u2()?),
            9..=11 => Constant::Member(reader.u2()?, reader.u2()?),
            12 => Constant::NameAndType(reader.u2()?, reader.u2()?),
            3 | 4 | 17 | 18 => {
                reader.skip(4)?;
                Constant::Other
            }
            5 | 6 => {
                reader.skip(8)?;
                constants.push(Constant::Other); // a long or double takes two slots
                Constant::Other
            }
            8 | 16 | 19 | 20 => {
                reader.skip(2)?;
                Constant::Other
            }
            15 => {
                reader.skip(3)?;
                Constant::Other
            }
            other => return Err(format!("unknown constant pool tag {other}")),
        };
        constants.push(constant);
    }
    Ok(Pool(constants))
}

struct AttributeHeader {
    name: String,
    length: usize,
}

fn attribute_header(reader: &mut Reader, pool: &Pool) -> Result<AttributeHeader, String> {
    let name = pool.utf8(reader.u2()?).unwrap_or("").to_string();
    let length = reader.u4()? as usize;
    Ok(AttributeHeader { name, length })
}

/// The inline functions a method body called: Kotlin names a local variable `$i$f$<function>` where it inlined one.
fn inline_markers(code: &[u8], pool: &Pool) -> Result<Vec<String>, String> {
    let mut reader = Reader { data: code, pos: 0 };
    reader.skip(4)?; // max stack and max locals
    let code_length = reader.u4()? as usize;
    reader.skip(code_length)?;
    for _ in 0..reader.u2()? {
        reader.skip(8)?; // exception table entry
    }
    let mut names = Vec::new();
    for _ in 0..reader.u2()? {
        let attribute = attribute_header(&mut reader, pool)?;
        let body = reader.take(attribute.length)?;
        if attribute.name != "LocalVariableTable" || body.len() < 2 {
            continue;
        }
        let entries = u16::from_be_bytes([body[0], body[1]]) as usize;
        for entry in 0..entries {
            let at = 2 + entry * 10;
            let Some(slice) = body.get(at..at + 10) else { break };
            let name_index = u16::from_be_bytes([slice[4], slice[5]]);
            if let Some(name) = pool.utf8(name_index).and_then(|n| n.strip_prefix("$i$f$")) {
                names.push(name.to_string());
            }
        }
    }
    Ok(names)
}

/// The annotations found on a class or its methods: their types, and the values of every JUnit `@Tag` among them.
#[derive(Default)]
struct Annotations {
    types: BTreeSet<String>,
    tags: BTreeSet<String>,
}

impl Annotations {
    fn add(&mut self, other: Annotations) {
        self.types.extend(other.types);
        self.tags.extend(other.tags);
    }
}

const TAG: &str = "org/junit/jupiter/api/Tag";

/// Reads a `RuntimeVisibleAnnotations` attribute.
fn read_annotations(body: &[u8], pool: &Pool, found: &mut Annotations) -> Result<(), String> {
    let mut reader = Reader { data: body, pos: 0 };
    for _ in 0..reader.u2()? {
        let name = read_annotation(&mut reader, pool, found)?;
        found.types.insert(name);
    }
    Ok(())
}

/// One annotation (its type and its elements); a `@Tag` anywhere inside, as in `@Tags({@Tag("a"), @Tag("b")})`, is noted.
fn read_annotation(reader: &mut Reader, pool: &Pool, found: &mut Annotations) -> Result<String, String> {
    let descriptor = pool.utf8(reader.u2()?).unwrap_or("");
    let name = descriptor.strip_prefix('L').and_then(|d| d.strip_suffix(';')).unwrap_or(descriptor).to_string();
    for _ in 0..reader.u2()? {
        let element = pool.utf8(reader.u2()?).unwrap_or("");
        let text = read_element_value(reader, pool, found)?;
        if name == TAG && element == "value" {
            found.tags.extend(text.map(|tag| tag.trim().to_string()));
        }
    }
    Ok(name)
}

/// An element value; the text of a string constant is returned, anything else is read past.
fn read_element_value(reader: &mut Reader, pool: &Pool, found: &mut Annotations) -> Result<Option<String>, String> {
    match reader.u1()? {
        b's' => Ok(pool.utf8(reader.u2()?).map(str::to_string)),
        b'e' => reader.skip(4).map(|_| None),
        b'@' => read_annotation(reader, pool, found).map(|_| None),
        b'[' => {
            for _ in 0..reader.u2()? {
                read_element_value(reader, pool, found)?;
            }
            Ok(None)
        }
        _ => reader.skip(2).map(|_| None),
    }
}

/// Every name in the constant pool that could be a class: class constants, the class names inside descriptors and
/// generic signatures, and any text shaped like a class name.
fn referenced_names(pool: &Pool) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for constant in &pool.0 {
        match constant {
            Constant::Class(index) => {
                // An array class constant starts with '[' and is a descriptor, which the Utf8 pass below reads.
                if let Some(name) = pool.utf8(*index).filter(|name| !name.starts_with('[')) {
                    names.insert(name.to_string());
                }
            }
            Constant::Utf8(text) => {
                names.extend(descriptor_classes(text));
                if let Some(name) = class_like(text) {
                    names.insert(name);
                }
            }
            Constant::Member(..) | Constant::NameAndType(..) | Constant::Other => {}
        }
    }
    names
}

/// The class names written as `Lpkg/Name;` or `Lpkg/Name<` inside a descriptor or a generic signature.
fn descriptor_classes(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let starts_type = bytes[i] == b'L' && (i == 0 || b"[(;)<>+-*:^".contains(&bytes[i - 1]));
        if starts_type {
            let end = bytes[i + 1..].iter().position(|b| !(b.is_ascii_alphanumeric() || *b == b'/' || *b == b'_' || *b == b'$'));
            if let Some(length) = end {
                if length > 0 && matches!(bytes[i + 1 + length], b';' | b'<') {
                    found.push(text[i + 1..i + 1 + length].to_string());
                }
                i += length;
            }
        }
        i += 1;
    }
    found
}

/// `a.b.C` or `a/b/C` as the internal name `a/b/C`; anything else is not class-like.
fn class_like(text: &str) -> Option<String> {
    let separator = if text.contains('/') && !text.contains('.') { '/' } else { '.' };
    let parts: Vec<&str> = text.split(separator).collect();
    let valid = parts.len() >= 2 && !parts[0].starts_with(|c: char| c.is_ascii_digit()) && parts.iter().all(|part| !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$'));
    valid.then(|| parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_classes_in_descriptors_and_signatures() {
        assert_eq!(descriptor_classes("(Lsample/core/Pricing;I)Ljava/lang/String;"), vec!["sample/core/Pricing", "java/lang/String"]);
        assert_eq!(descriptor_classes("Ljava/util/List<Lsample/Item;>;"), vec!["java/util/List", "sample/Item"]);
        assert!(descriptor_classes("toString").is_empty());
        assert!(descriptor_classes("Lorem ipsum;").is_empty());
    }

    #[test]
    fn class_like_text_is_turned_into_an_internal_name() {
        assert_eq!(class_like("sample.core.Plugin").as_deref(), Some("sample/core/Plugin"));
        assert_eq!(class_like("sample/core/Plugin").as_deref(), Some("sample/core/Plugin"));
        assert_eq!(class_like("hello world"), None);
        assert_eq!(class_like("Plugin"), None);
        assert_eq!(class_like("1.5"), None);
    }

    #[test]
    fn calls_that_load_classes_at_run_time_are_recognised_and_lambdas_are_not() {
        assert_eq!(dynamic_call("java/lang/Class", "forName", "(Ljava/lang/String;)Ljava/lang/Class;"), Some("Class.forName"));
        assert_eq!(dynamic_call("java/net/URLClassLoader", "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;"), Some("ClassLoader.loadClass"));
        assert_eq!(dynamic_call("java/util/ServiceLoader", "load", "(Ljava/lang/Class;)Ljava/util/ServiceLoader;"), Some("ServiceLoader"));
        assert_eq!(dynamic_call("java/lang/invoke/MethodHandles", "lookup", "()Ljava/lang/invoke/MethodHandles$Lookup;"), Some("MethodHandles.lookup"));
        assert_eq!(dynamic_call("java/lang/invoke/MethodHandles$Lookup", "findVirtual", "(...)"), Some("MethodHandles.Lookup"));
        assert_eq!(dynamic_call("java/lang/reflect/Proxy", "newProxyInstance", "(...)"), Some("Proxy"));
        assert_eq!(dynamic_call("kotlin/reflect/full/KClasses", "getMemberFunctions", "(...)"), Some("kotlin.reflect.full"));
        // What every lambda and string concatenation carries, and ordinary calls: none of them loads a class by a name.
        assert_eq!(dynamic_call("java/lang/invoke/LambdaMetafactory", "metafactory", "(Ljava/lang/invoke/MethodHandles$Lookup;)V"), None);
        assert_eq!(dynamic_call("java/lang/invoke/StringConcatFactory", "makeConcatWithConstants", "(Ljava/lang/invoke/MethodHandles$Lookup;)V"), None);
        assert_eq!(dynamic_call("java/lang/Class", "getName", "()Ljava/lang/String;"), None);
        assert_eq!(dynamic_call("sample/Cache", "loadClass", "(I)V"), None);
    }

    /// A class file with the given annotations on the class, built by hand: no compiler is needed to read one.
    fn class_with_annotations(annotations: &[(&str, &[&str])]) -> Vec<u8> {
        let mut pool: Vec<Vec<u8>> = Vec::new();
        let utf8 = |pool: &mut Vec<Vec<u8>>, text: &str| -> u16 {
            let mut entry = vec![1u8];
            entry.extend((text.len() as u16).to_be_bytes());
            entry.extend(text.as_bytes());
            pool.push(entry);
            pool.len() as u16
        };
        let this_name = utf8(&mut pool, "p/Tagged");
        pool.push(vec![7, (this_name >> 8) as u8, this_name as u8]);
        let this_class = pool.len() as u16;
        let attribute_name = utf8(&mut pool, "RuntimeVisibleAnnotations");
        let value = utf8(&mut pool, "value");
        let mut body = (annotations.len() as u16).to_be_bytes().to_vec();
        for (kind, tags) in annotations {
            let kind = utf8(&mut pool, &format!("L{kind};"));
            body.extend(kind.to_be_bytes());
            if tags.is_empty() {
                body.extend(0u16.to_be_bytes());
                continue;
            }
            body.extend(1u16.to_be_bytes());
            body.extend(value.to_be_bytes());
            // `@Tags({@Tag("a"), ...})`: an array of nested annotations.
            body.push(b'[');
            body.extend((tags.len() as u16).to_be_bytes());
            for tag in *tags {
                let tag_type = utf8(&mut pool, &format!("L{TAG};"));
                let text = utf8(&mut pool, tag);
                body.push(b'@');
                body.extend(tag_type.to_be_bytes());
                body.extend(1u16.to_be_bytes());
                body.extend(value.to_be_bytes());
                body.push(b's');
                body.extend(text.to_be_bytes());
            }
        }
        let mut bytes = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 61];
        bytes.extend((pool.len() as u16 + 1).to_be_bytes());
        pool.iter().for_each(|entry| bytes.extend(entry));
        bytes.extend(0x0021u16.to_be_bytes()); // public super
        bytes.extend(this_class.to_be_bytes());
        bytes.extend(0u16.to_be_bytes()); // no superclass
        bytes.extend([0, 0, 0, 0, 0, 0]); // no interfaces, fields or methods
        bytes.extend(1u16.to_be_bytes());
        bytes.extend(attribute_name.to_be_bytes());
        bytes.extend((body.len() as u32).to_be_bytes());
        bytes.extend(body);
        bytes
    }

    #[test]
    fn reads_tags_inside_tags_and_the_types_of_annotations() {
        let info = parse(&class_with_annotations(&[("org/junit/jupiter/api/Tags", &["heavy", " slow "]), ("p/Slow", &[])])).unwrap();
        assert_eq!(info.name, "p/Tagged");
        assert_eq!(info.tags, vec!["heavy", "slow"]);
        assert_eq!(info.annotations, vec!["org/junit/jupiter/api/Tags", "p/Slow"]);
    }

    #[test]
    fn rejects_bytes_that_are_not_a_class() {
        assert!(parse(b"hello").is_err());
        assert!(parse(&[0xCA, 0xFE, 0xBA, 0xBE, 0, 0]).is_err());
    }
}

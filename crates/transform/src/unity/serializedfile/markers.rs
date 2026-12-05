// TODO(ai-review): review for style and correctness
//! Wire-format markers shared between the JSON dump (backend) and the
//! preview HTML rewriter (frontend `markers.ts`).
//!
//! Every marker rides through the dump as a JSON *string* of the form
//!
//! ```text
//! __MARK__<type>␞<payload>
//! ```
//!
//! `␞` (U+241E) is a printable codepoint JSON.stringify passes through
//! unescaped, so shiki sees the whole sentinel as one string token —
//! one regex on the frontend reliably picks it back up. `<type>` is a
//! short lower-case tag the frontend switches on; `<payload>` is
//! marker-specific (can itself contain `␞`-separated fields).
//!
//! Adding a new marker means three places:
//! - new type tag + format helper here,
//! - one arm in the [`super::dump_value::simplify_for_dump`] walker,
//! - matching case in `markers.ts`'s `renderMarker`.
//!
//! Currently shipped markers:
//!
//! - `pptr` — `__MARK__pptr␞<ref>␞<target>␞<type>␞<file>` (Unity PPtr)
//! - `classref` — `__MARK__classref␞<ref>␞<name>␞<file>` (a managed
//!   class reference, e.g. a `MonoScript`'s `m_ClassName` linking into
//!   the decompiled `Managed/<Assembly>.dll`; `<ref>` is a `type:<FQN>`
//!   hash the dll structured-view jumps to)
//! - `color` — `__MARK__color␞#rrggbbaa` (rgba color)
//! - `enum` — `__MARK__enum␞<label>␞<value>␞<ref>␞<file>` (enum field,
//!   `<label>` empty without a matching literal)

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use rabex_env::rabex::objects::pptr::{FileId, PPtr, PathId};
use serde_value::Value;

/// Prefix every marker starts with. Picked to be conspicuous in a JSON
/// dump (no real Unity field starts with `__`) so accidental matches
/// are unlikely.
pub const MARK_PREFIX: &str = "__MARK__";
/// Field separator inside a marker's payload. `␞` (U+241E SYMBOL FOR
/// RECORD SEPARATOR) is printable, JSON.stringify-stable, and outside
/// any plausible user content.
pub const MARK_SEP: char = '\u{241e}';

pub const MARK_TYPE_PPTR: &str = "pptr";
pub const MARK_TYPE_CLASSREF: &str = "classref";
pub const MARK_TYPE_COLOR: &str = "color";
pub const MARK_TYPE_SHAPE: &str = "shape";
pub const MARK_TYPE_ENUM: &str = "enum";

/// Build a `shape` marker for a 2D outline (a list of polygons, each a
/// list of points). Payload: polygons `|`-joined, points `;`-joined,
/// each point `x,y`. The frontend renders it as a small inline SVG.
pub fn shape_marker(polygons: &[Vec<(f32, f32)>]) -> String {
    let body = polygons
        .iter()
        .map(|poly| {
            poly.iter()
                .map(|(x, y)| format!("{x},{y}"))
                .collect::<Vec<_>>()
                .join(";")
        })
        .collect::<Vec<_>>()
        .join("|");
    format!("{MARK_PREFIX}{MARK_TYPE_SHAPE}{MARK_SEP}{body}")
}

/// Build a `pptr` marker. Empty fields are allowed (a null pptr lands
/// in a map key as the all-empty variant; see the walker).
///
/// Inside a diff dump both sides emit byte-identical markers — the
/// frontend recovers per-line side from the unified-diff `+`/`-`
/// gutter, so we don't bake a side field into the wire shape.
pub fn pptr_marker(ref_: &str, target: &str, type_id: &str, file: &str) -> String {
    let file = marker_file_path(file);
    let mut out = String::with_capacity(
        MARK_PREFIX.len() + 6 + ref_.len() + target.len() + type_id.len() + file.len(),
    );
    let _ = write!(
        &mut out,
        "{MARK_PREFIX}{MARK_TYPE_PPTR}{MARK_SEP}{ref_}{MARK_SEP}{target}{MARK_SEP}{type_id}{MARK_SEP}{file}",
    );
    out
}

/// `text` with every pptr marker's `ref` blanked, so two dumps compare equal when their
/// pptrs differ only in path id; the label, type and file still tell the targets apart.
pub fn without_pptr_refs(text: &str) -> Cow<'_, str> {
    let prefix = format!("{MARK_PREFIX}{MARK_TYPE_PPTR}{MARK_SEP}");
    if !text.contains(&prefix) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(&prefix) {
        let after_prefix = start + prefix.len();
        out.push_str(&rest[..after_prefix]);
        rest = &rest[after_prefix..];
        let ref_len = rest
            .find(MARK_SEP)
            .expect("a pptr marker has fields after its ref");
        rest = &rest[ref_len..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Build a `classref` marker — a managed class reference rendered as a
/// link into a decompiled assembly. `ref_` is the structured-view hash
/// to jump to (a `type:<FQN>`), `name` the on-screen label, `file` the
/// depot-relative path of the assembly (`<DataDir>/Managed/<X>.dll`).
pub fn classref_marker(ref_: &str, name: &str, file: &str) -> String {
    let file = marker_file_path(file);
    let mut out = String::with_capacity(
        MARK_PREFIX.len() + MARK_TYPE_CLASSREF.len() + 3 + ref_.len() + name.len() + file.len(),
    );
    let _ = write!(
        &mut out,
        "{MARK_PREFIX}{MARK_TYPE_CLASSREF}{MARK_SEP}{ref_}{MARK_SEP}{name}{MARK_SEP}{file}",
    );
    out
}

pub fn enum_marker(label: &str, value: i64, ref_: &str, file: &str) -> String {
    let file = marker_file_path(file);
    format!(
        "{MARK_PREFIX}{MARK_TYPE_ENUM}{MARK_SEP}{label}{MARK_SEP}{value}{MARK_SEP}{ref_}{MARK_SEP}{file}"
    )
}

/// Normalize a depot path for the marker wire format: payloads live
/// inside JSON strings that the frontend runs through shiki before
/// swapping markers for links, and a `\` would become a JSON escape
/// that splits the shiki token and mangles the swap. Depot paths are
/// `/`-separated anyway; `Path::display` on Windows yields `\`, so
/// fold it here at the wire boundary.
fn marker_file_path(file: &str) -> String {
    file.replace('\\', "/")
}

/// Build a `color` marker. `hex` should already include the leading
/// `#` and be exactly 8 lower-case hex chars (`#rrggbbaa`); the
/// frontend regex is uniform on that shape.
pub fn color_marker(hex: &str) -> String {
    format!("{MARK_PREFIX}{MARK_TYPE_COLOR}{MARK_SEP}{hex}")
}

/// Detect a PPtr-shaped map (`{m_FileID: i32, m_PathID: i64}`).
pub fn pptr_from_map(map: &BTreeMap<Value, Value>) -> Option<PPtr> {
    if map.len() != 2 {
        return None;
    }
    let file_v = map.get(&Value::String("m_FileID".to_string()))?;
    let path_v = map.get(&Value::String("m_PathID".to_string()))?;
    Some(PPtr::new(as_file_id(file_v)?, as_path_id(path_v)?))
}

/// Detect a color-shaped map (`{r,g,b,a}` of floats) and return the
/// `#rrggbbaa` payload. HDR components above 1.0 clamp to `ff` — the
/// swatch is a visual hint, not a faithful reproduction.
pub fn color_hex_from_map(map: &BTreeMap<Value, Value>) -> Option<String> {
    if map.len() != 4 {
        return None;
    }
    let r = as_unit_float(map.get(&Value::String("r".to_string()))?)?;
    let g = as_unit_float(map.get(&Value::String("g".to_string()))?)?;
    let b = as_unit_float(map.get(&Value::String("b".to_string()))?)?;
    let a = as_unit_float(map.get(&Value::String("a".to_string()))?)?;
    let to_u8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        to_u8(r),
        to_u8(g),
        to_u8(b),
        to_u8(a),
    ))
}

fn as_unit_float(v: &Value) -> Option<f64> {
    match v {
        Value::F32(x) => Some(*x as f64),
        Value::F64(x) => Some(*x),
        _ => None,
    }
}

/// PPtr fields in the typetree are `int m_FileID; SInt64 m_PathID;` so
/// the deserialiser always emits I32 + I64 — no need to handle the
/// other integer widths.
pub fn as_file_id(v: &Value) -> Option<FileId> {
    match v {
        Value::I32(x) => Some(FileId::new(*x)),
        _ => None,
    }
}

pub fn as_path_id(v: &Value) -> Option<PathId> {
    match v {
        Value::I64(x) => Some(*x),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(s: &str) -> Value {
        Value::String(s.to_string())
    }

    #[test]
    fn pptr_marker_round_trip() {
        let m = pptr_marker("obj:5", "Player/Camera", "Camera", "depot.dll");
        // Wire shape: prefix + "pptr" + 4 sep-delimited fields.
        assert_eq!(
            m,
            format!(
                "{MARK_PREFIX}pptr{MARK_SEP}obj:5{MARK_SEP}Player/Camera{MARK_SEP}Camera{MARK_SEP}depot.dll",
            )
        );
    }

    #[test]
    fn without_pptr_refs_blanks_only_the_ref() {
        let text = format!(
            "{{\"a\": \"{}\",\n\"b\": \"{}\", \"c\": \"{}\"}}\n",
            pptr_marker("obj:5", "Player", "Transform", ""),
            pptr_marker("archive:X/obj:-7", "Hand", "SpriteRenderer", "a/b.bundle"),
            classref_marker("type:Foo", "Foo", "Managed/A.dll"),
        );
        assert_eq!(
            without_pptr_refs(&text),
            format!(
                "{{\"a\": \"{}\",\n\"b\": \"{}\", \"c\": \"{}\"}}\n",
                pptr_marker("", "Player", "Transform", ""),
                pptr_marker("", "Hand", "SpriteRenderer", "a/b.bundle"),
                classref_marker("type:Foo", "Foo", "Managed/A.dll"),
            )
        );
        assert!(matches!(without_pptr_refs("{}\n"), Cow::Borrowed("{}\n")));
    }

    #[test]
    fn classref_marker_round_trip() {
        let m = classref_marker(
            "type:SceneManager",
            "SceneManager",
            "hollow_knight_Data/Managed/Assembly-CSharp.dll",
        );
        assert_eq!(
            m,
            format!(
                "{MARK_PREFIX}classref{MARK_SEP}type:SceneManager{MARK_SEP}SceneManager{MARK_SEP}hollow_knight_Data/Managed/Assembly-CSharp.dll",
            )
        );
    }

    #[test]
    fn marker_file_paths_are_forward_slashed() {
        // A Windows `Path::display` path must not leak into the payload:
        // shiki splits the JSON string token at the escaped backslash
        // and the frontend's post-shiki swap mangles the markup.
        let m = pptr_marker(
            "obj:5",
            "Player",
            "Camera",
            "Data\\StreamingAssets\\x.bundle",
        );
        assert!(m.ends_with("Data/StreamingAssets/x.bundle"));
        assert!(!m.contains('\\'));
        let c = classref_marker("type:Foo", "Foo", "Data\\Managed\\Assembly-CSharp.dll");
        assert!(c.ends_with("Data/Managed/Assembly-CSharp.dll"));
    }

    #[test]
    fn color_marker_uses_hex_payload() {
        assert_eq!(
            color_marker("#ff8800ff"),
            format!("{MARK_PREFIX}color{MARK_SEP}#ff8800ff"),
        );
    }

    #[test]
    fn shape_marker_encodes_polygons() {
        let m = shape_marker(&[vec![(0.0, 1.0), (2.5, -3.0)], vec![(4.0, 5.0)]]);
        assert_eq!(m, format!("{MARK_PREFIX}shape{MARK_SEP}0,1;2.5,-3|4,5"));
    }

    #[test]
    fn pptr_from_map_detects_canonical_shape() {
        let mut map = BTreeMap::new();
        map.insert(s("m_FileID"), Value::I32(0));
        map.insert(s("m_PathID"), Value::I64(42));
        let pptr = pptr_from_map(&map).unwrap();
        assert_eq!(pptr.m_PathID, 42);
    }

    #[test]
    fn pptr_from_map_rejects_other_shapes() {
        let mut map = BTreeMap::new();
        map.insert(s("m_FileID"), Value::I32(0));
        // Missing m_PathID.
        assert!(pptr_from_map(&map).is_none());

        // Wrong types for m_FileID / m_PathID.
        let mut map = BTreeMap::new();
        map.insert(s("m_FileID"), Value::I64(0));
        map.insert(s("m_PathID"), Value::I64(1));
        assert!(pptr_from_map(&map).is_none());
    }

    #[test]
    fn color_hex_from_map_canonical_and_clamping() {
        // 1.0 → ff per channel; 0.0 → 00; mid → 80-ish.
        let mut map = BTreeMap::new();
        map.insert(s("r"), Value::F32(1.0));
        map.insert(s("g"), Value::F32(0.0));
        map.insert(s("b"), Value::F32(0.5));
        map.insert(s("a"), Value::F32(1.0));
        assert_eq!(color_hex_from_map(&map).as_deref(), Some("#ff0080ff"));

        // HDR > 1.0 clamps to ff (visual hint, not faithful).
        let mut map = BTreeMap::new();
        map.insert(s("r"), Value::F32(3.5));
        map.insert(s("g"), Value::F32(1.0));
        map.insert(s("b"), Value::F32(1.0));
        map.insert(s("a"), Value::F32(1.0));
        assert_eq!(color_hex_from_map(&map).as_deref(), Some("#ffffffff"));
    }

    #[test]
    fn color_hex_from_map_rejects_wrong_shape() {
        // Three components — not a color.
        let mut map = BTreeMap::new();
        map.insert(s("r"), Value::F32(1.0));
        map.insert(s("g"), Value::F32(0.0));
        map.insert(s("b"), Value::F32(0.0));
        assert!(color_hex_from_map(&map).is_none());
    }
}

// TODO(ai-review): review for style and correctness
//! Render a `PlayMakerFSM` component as pseudocode instead of dumping its
//! typetree.
//!
//! Object-valued parameters come out as version-stable component paths, so the
//! dump doubles as the diff body: a moved or renamed target shows up as a
//! changed line instead of a changed `m_PathID`.

use std::path::Path;

use anyhow::{Context as _, Result};
use playmakerfsm::component::ComponentFsm;
use playmakerfsm::model::{Action, FsmModel, ParamValue, StrValue};
use rabex_env::Environment;
use rabex_env::handle::SerializedFileHandle;
use rabex_env::rabex::objects::ClassId;
use rabex_env::rabex::objects::pptr::PathId;
use rabex_env::rabex::typetree::TypeTreeProvider;
use rabex_env::resolver::EnvResolver;
use rabex_env::unity::types::MonoBehaviour;
use rabex_env::unity_typetree_gen::{FieldDefault, FieldDefaults};
use serde_value::Value;

use super::DumpedPair;
use crate::unity::serializedfile::diff::one_sided;
use crate::unity::serializedfile::dump_value::{DumpOptions, ReadObject};

use playmakerfsm::component::SCRIPT_NAME;

pub use playmakerfsm::context::GameContext;

/// MIME type of the pseudocode body. The frontend maps it to its bundled
/// custom shiki grammar (`frontend/src/lib/playmakerfsmGrammar.ts`).
const MIME: &str = "text/x-playmaker-fsm";

/// Read what this game knows beyond its FSM data, out of its managed
/// assemblies. `Assembly-CSharp.dll` holds all but a handful of a game's
/// action classes, and every further assembly is another download, so the
/// viewer settles for it: an action class it misses keeps its enum params
/// numeric.
pub fn read_game_context<R: EnvResolver, P: TypeTreeProvider>(
    env: &Environment<R, P>,
) -> Result<GameContext> {
    let read = |name: &str| {
        env.game_files
            .read_path(&Path::new("Managed").join(name))
            .with_context(|| format!("Managed/{name}"))
    };
    let playmaker = read("PlayMaker.dll")?;
    let assembly_csharp = read("Assembly-CSharp.dll")?;
    GameContext::new(
        playmaker.as_ref(),
        &[("Assembly-CSharp.dll", assembly_csharp.as_ref())],
        playmakerfsm::context::layer_names(env)?,
    )
}

/// Supplies the name tables on demand. Reading them parses the managed
/// assemblies in full, so a dump only pays that cost — and only fails on
/// a game that has no such assemblies — once it actually renders an FSM.
pub trait GameContextSource {
    fn game_context(&self) -> Result<&GameContext>;
}

#[derive(serde::Deserialize, Default)]
#[allow(non_snake_case)]
struct FsmNameOnly {
    #[serde(default)]
    fsm: FsmName,
}

#[derive(serde::Deserialize, Default)]
struct FsmName {
    #[serde(default)]
    name: String,
}

fn is_fsm<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    path_id: PathId,
) -> Result<bool> {
    let script = file.object_at::<MonoBehaviour>(path_id)?.mono_script()?;
    Ok(script.is_some_and(|s| s.full_name() == SCRIPT_NAME))
}

pub fn monobehaviour_name<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    script_name: &str,
    path_id: PathId,
) -> Option<String> {
    if script_name != SCRIPT_NAME {
        return None;
    }
    let name = file
        .object_at::<FsmNameOnly>(path_id)
        .ok()?
        .read()
        .ok()?
        .fsm
        .name;
    (!name.is_empty()).then_some(name)
}

/// Whether both objects are equal `PlayMakerFSM`s. Skips the name
/// tables: they change what the text says, not whether the two agree.
pub fn objects_equal<R: EnvResolver, P: TypeTreeProvider>(
    base_file: &SerializedFileHandle<'_, R, P>,
    base_path_id: PathId,
    target_file: &SerializedFileHandle<'_, R, P>,
    target_path_id: PathId,
    class_id: ClassId,
) -> Option<bool> {
    if class_id != ClassId::MonoBehaviour {
        return None;
    }
    if !is_fsm(base_file, base_path_id).ok()? || !is_fsm(target_file, target_path_id).ok()? {
        return None;
    }
    let (base, target) = dump_pseudocode_pair(
        FsmSide {
            file: base_file,
            path_id: base_path_id,
            game: None,
        },
        FsmSide {
            file: target_file,
            path_id: target_path_id,
            game: None,
        },
    )
    .ok()?;
    Some(base == target)
}

/// Both objects as pseudocode if both are `PlayMakerFSM`s, `None` for anything else.
pub fn try_dump_pair<R: EnvResolver, P: TypeTreeProvider>(
    base: &ReadObject<'_, R, P>,
    base_opts: DumpOptions<'_>,
    target: &ReadObject<'_, R, P>,
    target_opts: DumpOptions<'_>,
) -> Result<Option<DumpedPair>> {
    for object in [base, target] {
        if object.class_id() != ClassId::MonoBehaviour || !is_fsm(object.file(), object.path_id())?
        {
            return Ok(None);
        }
    }
    let (base, target) = dump_pseudocode_pair(
        FsmSide {
            file: base.file(),
            path_id: base.path_id(),
            game: base_opts.playmaker_game,
        },
        FsmSide {
            file: target.file(),
            path_id: target.path_id(),
            game: target_opts.playmaker_game,
        },
    )?;
    Ok(Some(DumpedPair {
        mime: MIME,
        base,
        target,
    }))
}

/// One FSM to render, with the game context naming its enum params.
struct FsmSide<'a, 'env, R: EnvResolver, P: TypeTreeProvider> {
    file: &'a SerializedFileHandle<'env, R, P>,
    path_id: PathId,
    game: Option<&'a dyn GameContextSource>,
}

/// Both FSMs as pseudocode, without the parameters [`strip_default_params`] drops.
fn dump_pseudocode_pair<R: EnvResolver, P: TypeTreeProvider>(
    base_side: FsmSide<'_, '_, R, P>,
    target_side: FsmSide<'_, '_, R, P>,
) -> Result<(String, String)> {
    let base_component = ComponentFsm::read(base_side.file, base_side.path_id)?;
    let target_component = ComponentFsm::read(target_side.file, target_side.path_id)?;
    let mut base = base_component.decode(base_side.file)?;
    let mut target = target_component.decode(target_side.file)?;

    // before the game context turns enum params into names, which the defaults don't know
    strip_default_params(base_side.file, &mut base, target_side.file, &mut target)?;
    for (model, game) in [(&mut base, base_side.game), (&mut target, target_side.game)] {
        if let Some(game) = game {
            game.game_context()?.apply(model);
        }
    }
    Ok((
        playmakerfsm::pseudo::render(&base),
        playmakerfsm::pseudo::render(&target),
    ))
}

/// Drops the parameters only one side's action has where they hold the value PlayMaker gives a
/// parameter an FSM didn't save: it runs the action's `Reset()` before loading the saved ones.
/// Actions pair by state name, position and class.
fn strip_default_params<R: EnvResolver, P: TypeTreeProvider>(
    base_file: &SerializedFileHandle<'_, R, P>,
    base: &mut FsmModel<'_>,
    target_file: &SerializedFileHandle<'_, R, P>,
    target: &mut FsmModel<'_>,
) -> Result<()> {
    for base_state in &mut base.states {
        let Some(target_state) = target
            .states
            .iter_mut()
            .find(|state| state.name == base_state.name)
        else {
            continue;
        };
        for (base_action, target_action) in
            base_state.actions.iter_mut().zip(&mut target_state.actions)
        {
            let same_names = base_action.params.len() == target_action.params.len()
                && base_action
                    .params
                    .iter()
                    .zip(&target_action.params)
                    .all(|(b, t)| b.name == t.name);
            if base_action.class != target_action.class || same_names {
                continue;
            }
            let base_names = param_names(base_action);
            let target_names = param_names(target_action);
            strip_one_sided_defaults(base_file, base_action, &target_names)?;
            strip_one_sided_defaults(target_file, target_action, &base_names)?;
        }
    }
    Ok(())
}

fn param_names(action: &Action<'_>) -> Vec<String> {
    action.params.iter().map(|p| p.name.to_string()).collect()
}

fn strip_one_sided_defaults<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    action: &mut Action<'_>,
    other_names: &[String],
) -> Result<()> {
    let one_sided = |name: &str| !name.is_empty() && !other_names.iter().any(|n| n == name);
    if !action.params.iter().any(|param| one_sided(&param.name)) {
        return Ok(());
    }
    let Some(defaults) = action_defaults(file, &action.class)? else {
        return Ok(());
    };
    action.params.retain(|param| {
        !(one_sided(&param.name) && is_default(&param.value, defaults.0.get(param.name.as_ref())))
    });
    Ok(())
}

/// The fields of `class` after `new` and `Reset()`; `None` if `Assembly-CSharp.dll` lacks the class.
fn action_defaults<'env, R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'env, R, P>,
    class: &str,
) -> Result<Option<&'env FieldDefaults>> {
    file.env
        .field_defaults_after("Assembly-CSharp.dll", class, "Reset")
}

/// Whether `value` is `default`; `FsmFloat` and the other wrappers default through their `value`.
fn is_default(value: &ParamValue<'_>, default: Option<&FieldDefault>) -> bool {
    let default = match default {
        Some(FieldDefault::Fields(wrapper)) => wrapper.0.get("value"),
        other => other,
    };
    let value = match value {
        ParamValue::Bool(b) => Value::Bool(*b),
        ParamValue::Int(n) => Value::I32(*n),
        ParamValue::Float(f) => Value::F32(*f),
        ParamValue::Str(s) => Value::String(s.to_string()),
        ParamValue::FsmString(StrValue::Literal(s)) => Value::String(s.clone()),
        _ => return false,
    };
    one_sided::is_default(&value, default)
}

/// Dump the object at `path_id` as pseudocode if it is a `PlayMakerFSM`,
/// `None` for anything else.
pub fn try_dump<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    class_id: ClassId,
    path_id: PathId,
    opts: DumpOptions<'_>,
) -> Result<Option<(&'static str, String)>> {
    if class_id != ClassId::MonoBehaviour || !is_fsm(file, path_id)? {
        return Ok(None);
    }
    let pseudo = dump_pseudocode(file, path_id, opts.playmaker_game)?;
    Ok(Some((MIME, pseudo)))
}

/// Decode the `PlayMakerFSM` at `path_id` and render it as pseudocode.
/// Without a `game`, enum and layer params stay bare integers.
pub fn dump_pseudocode<R: EnvResolver, P: TypeTreeProvider>(
    file: &SerializedFileHandle<'_, R, P>,
    path_id: PathId,
    game: Option<&dyn GameContextSource>,
) -> Result<String> {
    let component = ComponentFsm::read(file, path_id)?;
    let mut model = component.decode(file)?;
    if let Some(game) = game {
        game.game_context()?.apply(&mut model);
    }
    Ok(playmakerfsm::pseudo::render(&model))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(entries: &[(&str, FieldDefault)]) -> FieldDefault {
        FieldDefault::Fields(FieldDefaults(
            entries
                .iter()
                .map(|(name, value)| (name.to_string(), value.clone()))
                .collect(),
        ))
    }

    #[test]
    fn one_sided_params_at_their_reset_value_are_defaults() {
        let fresh_fsm_bool = fields(&[
            ("name", FieldDefault::String(String::new())),
            ("tooltip", FieldDefault::String(String::new())),
        ]);
        let implicit_fsm_float = fields(&[("value", FieldDefault::Float(0.0))]);

        // RotateTo.noSnapping, a bool Reset() leaves alone
        assert!(is_default(&ParamValue::Bool(false), None));
        // ReceivedDamage.allowLinecasterLure, an FsmBool Reset() sets to null
        assert!(is_default(&ParamValue::Bool(false), Some(&fresh_fsm_bool)));
        // FadeAudioV2.StartDelay = 0f through FsmFloat.op_Implicit
        assert!(is_default(
            &ParamValue::Float(0.0),
            Some(&implicit_fsm_float)
        ));
        assert!(is_default(&ParamValue::Int(3), Some(&FieldDefault::Int(3))));

        assert!(!is_default(&ParamValue::Bool(true), Some(&fresh_fsm_bool)));
        assert!(!is_default(
            &ParamValue::Float(1.0),
            Some(&implicit_fsm_float)
        ));
        assert!(!is_default(
            &ParamValue::Bool(false),
            Some(&FieldDefault::Unknown)
        ));
        assert!(!is_default(&ParamValue::PackedVar(None), None));
    }
}

// TODO(ai-review): review for style and correctness
//
// Shiki grammar for the `text/x-playmaker-fsm` pseudocode rendered by the backend's
// `playmakerfsm::pseudo::render`:
//
//   fsm Bell Shrine {
//     start Init
//     on RESET → Init  // from any state
//
//     state Init {
//       SetBoolValue(boolVariable=var "Activated", boolValue=true)
//       on FINISHED → Idle
//     }
//
//     var On: bool = false
//   }

import type { LanguageRegistration } from "shiki/core";

const grammar: LanguageRegistration = {
  name: "playmakerfsm",
  displayName: "PlayMaker FSM",
  scopeName: "source.playmakerfsm",

  patterns: [
    // Anchored to the line start, so a param named `start` stays plain.
    { include: "#fsm-header" },
    { include: "#state-header" },
    { include: "#start-line" },
    { include: "#transition-line" },
    { include: "#var-decl" },
    { include: "#action-line" },
    // Order matters: each rule must come before the rules its lookalikes would match.
    { include: "#comment" },
    { include: "#string" },
    { include: "#deleted-action" },
    { include: "#missing-value" },
    { include: "#raw-bytes" },
    { include: "#null-ref" },
    { include: "#type-arg" },
    { include: "#loose-ref" },
    { include: "#vector" },
    { include: "#file-suffix" },
    { include: "#number" },
    { include: "#boolean" },
    { include: "#property-member" },
    { include: "#event-target" },
    { include: "#enum-value" },
    { include: "#template-label" },
    { include: "#list-label" },
    { include: "#var-keyword" },
    { include: "#enum-keyword" },
    { include: "#binding" },
    { include: "#param-label" },
    { include: "#generic-call" },
    { include: "#arrow" },
    { include: "#on-keyword" },
  ],

  repository: {
    /// `fsm Bell Shrine {`.
    "fsm-header": {
      match: "^\\s*(fsm)\\s+(.+?)\\s*(\\{)\\s*$",
      captures: {
        "1": { name: "keyword.other.playmakerfsm" },
        "2": { name: "entity.name.type.playmakerfsm" },
        "3": { name: "punctuation.section.block.begin.playmakerfsm" },
      },
    },

    /// `state Init {` and `sequence state Init {`.
    "state-header": {
      match: "^\\s*(sequence\\s+)?(state)\\s+(.+?)\\s*(\\{)\\s*$",
      captures: {
        "1": { name: "keyword.other.playmakerfsm" },
        "2": { name: "keyword.other.playmakerfsm" },
        "3": { name: "entity.name.tag.state.playmakerfsm" },
        "4": { name: "punctuation.section.block.begin.playmakerfsm" },
      },
    },

    "start-line": {
      match: "^\\s*(start)\\s+(.+?)\\s*$",
      captures: {
        "1": { name: "keyword.other.playmakerfsm" },
        "2": { name: "entity.name.tag.state.playmakerfsm" },
      },
    },

    /// `on RESET → Init`; names may contain spaces, a trailing comment is left to `#comment`.
    "transition-line": {
      match: "^\\s*(on)\\s+(.+?)\\s+(→)\\s+(.+?)\\s*(?=//|$)",
      captures: {
        "1": { name: "keyword.other.playmakerfsm" },
        "2": { name: "constant.language.event.playmakerfsm" },
        "3": { name: "keyword.operator.arrow.playmakerfsm" },
        "4": { name: "entity.name.tag.state.playmakerfsm" },
      },
    },

    /// `var On: bool =`; the value is left to the value rules.
    "var-decl": {
      match: "^\\s*(var)\\s+(.+?)\\s*:\\s*([A-Za-z_]\\w*)\\s*(=)",
      captures: {
        "1": { name: "keyword.other.playmakerfsm" },
        "2": { name: "variable.parameter.playmakerfsm" },
        "3": { name: "storage.type.playmakerfsm" },
        "4": { name: "keyword.operator.assignment.playmakerfsm" },
      },
    },

    "action-line": {
      match: "^\\s*([A-Za-z_]\\w*)\\s*\\(",
      captures: { "1": { name: "entity.name.function.playmakerfsm" } },
    },

    comment: {
      match: "//.*",
      name: "comment.line.double-slash.playmakerfsm",
    },

    /// JSON-escaped.
    string: {
      begin: '"',
      beginCaptures: { "0": { name: "punctuation.definition.string.begin.playmakerfsm" } },
      end: '"',
      endCaptures: { "0": { name: "punctuation.definition.string.end.playmakerfsm" } },
      name: "string.quoted.double.playmakerfsm",
      patterns: [
        {
          match: '\\\\(?:["\\\\/bfnrt]|u[0-9a-fA-F]{4})',
          name: "constant.character.escape.playmakerfsm",
        },
      ],
    },

    /// An action whose script class is gone from the build.
    "deleted-action": {
      match: "<deleted action>",
      name: "invalid.deprecated.playmakerfsm",
    },

    /// Before `#var-keyword`, which would claim the `var` in `(unset var)`.
    "missing-value": {
      match: "\\((?:unset var|unset|unused|none)\\)",
      name: "constant.language.missing.playmakerfsm",
    },

    /// Params the decoder couldn't slice, kept as their byte length.
    "raw-bytes": {
      match: "\\(\\d+B\\)",
      name: "invalid.deprecated.playmakerfsm",
    },

    "null-ref": {
      match: "<null>",
      name: "constant.language.null.playmakerfsm",
    },

    /// `Fn(<TypeName>)`: a declared parameter the decoder couldn't read.
    "type-arg": {
      match: "<([A-Za-z_][\\w.]*)>",
      captures: { "1": { name: "support.type.playmakerfsm" } },
    },

    /// An object resolvable to a path id but not a name.
    "loose-ref": {
      match: "\\bloose:\\d+",
      name: "invalid.deprecated.playmakerfsm",
    },

    /// `(1, 0.5, 0)`; digits only, so it never claims a `(file)` suffix.
    vector: {
      match: "\\([0-9.,\t -]+\\)",
      name: "constant.numeric.playmakerfsm",
    },

    /// The `(sharedassets1.assets)` of `Some/Path (sharedassets1.assets)`.
    "file-suffix": {
      match: "(?<= )\\([^()\\n]*[A-Za-z][^()\\n]*\\)",
      name: "comment.playmakerfsm",
    },

    number: {
      match: "(?<![\\w.])-?(?:\\d+(?:\\.\\d+)?|Infinity|NaN)(?![\\w.])",
      name: "constant.numeric.playmakerfsm",
    },

    boolean: {
      match: "\\b(?:true|false)\\b",
      name: "constant.language.boolean.playmakerfsm",
    },

    /// The `Transform.position` of `Transform.position on var "Target"`.
    "property-member": {
      match: "\\b([A-Za-z_][\\w.]*)\\s+(?=on\\b)",
      captures: { "1": { name: "entity.other.attribute-name.playmakerfsm" } },
    },

    /// Event-target kinds; preceded by a word char, `/` or `:` it is an object path segment.
    "event-target": {
      match:
        "(?<![\\w./:])(?:Self|GameObjectFSM|GameObject|FSMComponent|BroadcastAll|HostFSM|SubFSMs)(?=[\\s(),\\]]|$)",
      name: "support.constant.playmakerfsm",
    },

    /// Enum and layer values, `SomeEnum(2)`. Indistinguishable from a call with an int argument.
    "enum-value": {
      match: "\\b([A-Za-z_]\\w*)\\((\\d+)\\)",
      captures: {
        "1": { name: "support.type.playmakerfsm" },
        "2": { name: "constant.numeric.playmakerfsm" },
      },
    },

    /// `template=bell_shrine`; must precede `#param-label`.
    "template-label": {
      match: "\\b(template)(=)",
      captures: {
        "1": { name: "keyword.other.playmakerfsm" },
        "2": { name: "keyword.operator.assignment.playmakerfsm" },
      },
    },

    "list-label": {
      match: "\\b(?:in|out|vars|events)(?=\\[)",
      name: "keyword.other.playmakerfsm",
    },

    /// `var "Activated"`.
    "var-keyword": {
      match: "\\bvar\\b",
      name: "keyword.other.playmakerfsm",
    },

    /// `enum(3)`: an enum-valued variable default.
    "enum-keyword": {
      match: "\\benum(?=\\()",
      name: "keyword.other.playmakerfsm",
    },

    /// The `Bell` of `Bell <- var "On"`; names may contain spaces.
    binding: {
      match: "([A-Za-z_][\\w ]*?)(?=\\s*(?:<-|->))",
      captures: { "1": { name: "variable.parameter.playmakerfsm" } },
    },

    /// `boolVariable=`.
    "param-label": {
      match: "([A-Za-z_][\\w ]*?)(=)",
      captures: {
        "1": { name: "variable.parameter.playmakerfsm" },
        "2": { name: "keyword.operator.assignment.playmakerfsm" },
      },
    },

    "generic-call": {
      match: "\\b([A-Za-z_]\\w*)(?=\\()",
      captures: { "1": { name: "entity.name.function.playmakerfsm" } },
    },

    /// Event params (`→"FINISHED"`) and template binding arrows.
    arrow: {
      match: "→|<-|->",
      name: "keyword.operator.arrow.playmakerfsm",
    },

    "on-keyword": {
      match: "\\bon\\b",
      name: "keyword.other.playmakerfsm",
    },
  },
};

export default grammar;

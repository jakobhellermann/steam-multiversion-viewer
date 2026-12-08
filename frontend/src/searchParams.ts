// TODO(ai-review): review for style and correctness
import { parseSearchWith, stringifySearchWith } from "@tanstack/react-router";

/// Search params stay plain strings: manifest IDs exceed `Number.MAX_SAFE_INTEGER`,
/// and the router's default JSON quoting makes URLs unreadable.
export const parseSearch = parseSearchWith((search) => search);
export const stringifySearch = stringifySearchWith((value) =>
  typeof value === "string" ? value : String(value),
);

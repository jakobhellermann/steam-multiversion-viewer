// TODO(ai-review): review for style and correctness
/// A file inside a specific manifest.
export type FileLocator = {
  appid: number;
  depotId: number;
  manifestId: string;
  branch: string;
  path: string;
};

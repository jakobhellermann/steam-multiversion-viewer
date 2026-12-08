// TODO(ai-review): review for style and correctness

/// `app_id`/`depot_id` are only set by formats that name them (depotdownloader, steam console).
export type ParsedExtra = {
  manifest_id: string;
  branch: string;
  app_id: number | null;
  depot_id: number | null;
};

const BRANCH_TOKEN_RE = /[A-Za-z0-9_.-]+/g;

// Steam allows arbitrary branch names; only reject numbers and stray punctuation.
function looksLikeBranchToken(v: string): boolean {
  if (/^\d+$/.test(v)) return false;
  if (v.length < 2) return false;
  return true;
}

// Manifest IDs are u64s, app/depot IDs fit in u32; the length windows keep them apart.
const MANIFEST_ID_RE = /\b\d{15,20}\b/;
const SMALL_ID_RE = /\b\d{1,10}\b/g;

/// Whether the paste contains SteamDB's sign-in notice, i.e. a history truncated for logged-out visitors.
export function steamDbSignInGated(text: string): boolean {
  return /sign in via steam to view more/i.test(text);
}

/// Manifest entries from pasted SteamDB history rows, depotdownloader or download_depot commands, or bare IDs.
export function parseSteamDbPaste(text: string): ParsedExtra[] {
  const out: ParsedExtra[] = [];
  const seen = new Set<string>();
  for (const rawLine of text.split(/\r?\n/)) {
    const entry = parseLine(rawLine);
    if (!entry) continue;
    // SteamDB's marker for manifests on no branch; without a branch they can't be fetched.
    if (entry.branch === "_steamdb_external_") continue;
    if (seen.has(entry.manifest_id)) continue;
    seen.add(entry.manifest_id);
    out.push(entry);
  }
  return out;
}

function parseLine(line: string): ParsedExtra | null {
  // depotdownloader: `-app N -depot N -manifest N [-beta BRANCH]`, flags in any order.
  const dd = parseDepotDownloaderFlags(line);
  if (dd) return dd;

  // Steam console: `download_depot <app> <depot> <manifest> [<branch>]`.
  const dc = parseDownloadDepotCommand(line);
  if (dc) return dc;

  // SteamDB row `<date> <relative> <manifest_id> [branch]`, or a bare manifest id.
  const idMatch = line.match(MANIFEST_ID_RE);
  if (!idMatch) return null;
  const id = idMatch[0];
  const after = line.slice((idMatch.index ?? 0) + id.length);
  let branch = "public";
  for (const tok of after.matchAll(BRANCH_TOKEN_RE)) {
    if (looksLikeBranchToken(tok[0])) {
      branch = tok[0];
      break;
    }
  }
  return { manifest_id: id, branch, app_id: null, depot_id: null };
}

function parseDepotDownloaderFlags(line: string): ParsedExtra | null {
  if (!/-manifest\s+\d+/.test(line)) return null;
  const manifestM = line.match(/-manifest\s+(\d+)/);
  if (!manifestM) return null;
  const manifest_id = manifestM[1];
  if (manifest_id.length < 15) return null;
  const appM = line.match(/-app\s+(\d+)/);
  const depotM = line.match(/-depot\s+(\d+)/);
  const betaM = line.match(/-beta\s+([A-Za-z0-9_.-]+)/);
  return {
    manifest_id,
    branch: betaM ? betaM[1] : "public",
    app_id: appM ? Number(appM[1]) : null,
    depot_id: depotM ? Number(depotM[1]) : null,
  };
}

function parseDownloadDepotCommand(line: string): ParsedExtra | null {
  const m = line.match(/\bdownload_depot\b\s+(.*)$/i);
  if (!m) return null;
  const args = m[1];
  const small = [...args.matchAll(SMALL_ID_RE)].map((x) => x[0]);
  const big = args.match(MANIFEST_ID_RE);
  if (!big) return null;
  const manifest_id = big[0];
  const beforeManifest = args.slice(0, big.index ?? 0);
  const beforeSmall = [...beforeManifest.matchAll(SMALL_ID_RE)].map((x) => x[0]);
  const app_id = beforeSmall[0] ? Number(beforeSmall[0]) : small[0] ? Number(small[0]) : null;
  const depot_id = beforeSmall[1] ? Number(beforeSmall[1]) : small[1] ? Number(small[1]) : null;
  const after = args.slice((big.index ?? 0) + manifest_id.length);
  let branch = "public";
  for (const tok of after.matchAll(BRANCH_TOKEN_RE)) {
    if (looksLikeBranchToken(tok[0])) {
      branch = tok[0];
      break;
    }
  }
  return { manifest_id, branch, app_id, depot_id };
}

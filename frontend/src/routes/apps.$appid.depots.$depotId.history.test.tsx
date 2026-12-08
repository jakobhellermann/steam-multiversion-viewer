// TODO(ai-review): review for style and correctness
import { describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { http, HttpResponse } from "msw";
import type { ManifestDiffEntry } from "../data/api";
import { server } from "../../test/msw/server";
import { renderRoute } from "../../test/renderRoute";

// Stub root-level siblings so the history route is what's being tested.
vi.mock("../components/DownloadsDrawer", () => ({ DownloadsDrawer: () => null }));
vi.mock("../components/MountToggle", () => ({ MountToggle: () => null }));

const APPID = 480;
const DEPOT = 100;

/// History rows as `[changes, href]`. Secondary cells are `aria-hidden`, so each row exposes exactly one link.
function readRows(): Array<[string, string]> {
  return screen
    .getAllByRole("row")
    .slice(1)
    .map((row) => {
      const links = within(row).getAllByRole("link");
      expect(links).toHaveLength(1);
      const cells = row.querySelectorAll("td");
      return [cells[2].textContent ?? "", links[0].getAttribute("href") ?? ""];
    });
}

/// One depot with the given `[branch, manifest_id]` manifests, each a unity game.
function mockApp(manifests: Array<[string, string]>) {
  server.use(
    http.get(`/api/apps/${APPID}`, () =>
      HttpResponse.json({
        appid: APPID,
        name: "TestApp",
        type: "game",
        developer: null,
        publisher: null,
        homepage: null,
        logo_url: null,
        icon_url: "",
        branches: [],
        private_branches: false,
        depots: [
          {
            depot_id: DEPOT,
            oslist: null,
            osarch: null,
            language: null,
            from_app_id: null,
            manifests: manifests.map(([branch, manifest_id]) => ({
              branch,
              manifest_id,
              size: 0,
              download_size: 0,
            })),
          },
        ],
      }),
    ),
    http.get(`/api/apps/${APPID}/extra_manifests`, () => HttpResponse.json([])),
    http.get(`/api/apps/${APPID}/depots/${DEPOT}/manifests/:manifestId/game_info`, () =>
      HttpResponse.json({
        engine: { engine: "unity", data: { version: "2022.3", bundle_version: "9.9.9" } },
      }),
    ),
  );
}

describe("depot history route", () => {
  it("renders one row per version with transition counts, linking changed rows to the compare view", async () => {
    mockApp([
      ["public", "200"],
      ["public", "150"],
      ["public", "100"],
    ]);
    let requestBody: unknown;
    server.use(
      http.post(`/api/apps/${APPID}/manifests/history`, async ({ request }) => {
        requestBody = await request.json();
        return HttpResponse.json([
          {
            depot_id: DEPOT,
            manifest_id: "200",
            branch: "public",
            creation_time: 3000,
            previous: { depot_id: DEPOT, manifest_id: "150", branch: "public" },
            added: 2,
            removed: 1,
            changed: 3,
          },
          {
            depot_id: DEPOT,
            manifest_id: "150",
            branch: "public",
            creation_time: 2000,
            previous: { depot_id: DEPOT, manifest_id: "100", branch: "public" },
            added: 0,
            removed: 0,
            changed: 0,
          },
          {
            depot_id: DEPOT,
            manifest_id: "100",
            branch: "public",
            creation_time: 1000,
            added: 0,
            removed: 0,
            changed: 0,
          },
        ]);
      }),
    );

    renderRoute({ initialEntries: [`/apps/${APPID}/depots/${DEPOT}/history`] });

    await screen.findByText("TestApp");
    await screen.findByText("+2");

    // Newest first, wire fields only.
    expect(requestBody).toEqual({
      manifests: [
        { depot_id: DEPOT, manifest_id: "200", branch: "public" },
        { depot_id: DEPOT, manifest_id: "150", branch: "public" },
        { depot_id: DEPOT, manifest_id: "100", branch: "public" },
      ],
    });
    // Only changed rows compare against the previous version.
    expect(readRows()).toEqual([
      ["3 +2 −1", `/apps/${APPID}/depots/${DEPOT}/manifests/200?compare_to=150`],
      ["unchanged", `/apps/${APPID}/depots/${DEPOT}/manifests/150`],
      ["initial", `/apps/${APPID}/depots/${DEPOT}/manifests/100`],
    ]);
    expect(screen.getAllByText("v9.9.9")).toHaveLength(3);
  });

  it("keeps a version that both branch heads point at under the public-only default filter", async () => {
    mockApp([
      ["public", "200"],
      ["public-beta", "200"],
      ["public", "100"],
    ]);
    let requestBody: unknown;
    server.use(
      http.post(`/api/apps/${APPID}/manifests/history`, async ({ request }) => {
        requestBody = await request.json();
        return HttpResponse.json([
          {
            depot_id: DEPOT,
            manifest_id: "200",
            branch: "public",
            creation_time: 3000,
            previous: { depot_id: DEPOT, manifest_id: "100", branch: "public" },
            added: 1,
            removed: 0,
            changed: 0,
          },
          {
            depot_id: DEPOT,
            manifest_id: "100",
            branch: "public",
            creation_time: 1000,
            added: 0,
            removed: 0,
            changed: 0,
          },
        ]);
      }),
    );

    renderRoute({ initialEntries: [`/apps/${APPID}/depots/${DEPOT}/history`] });

    await screen.findByText("+1");

    // 200 heads both public and beta; with beta hidden it is still sent via public.
    expect(requestBody).toEqual({
      manifests: [
        { depot_id: DEPOT, manifest_id: "200", branch: "public" },
        { depot_id: DEPOT, manifest_id: "100", branch: "public" },
      ],
    });
    expect(readRows()).toEqual([
      ["+1", `/apps/${APPID}/depots/${DEPOT}/manifests/200?compare_to=100`],
      ["initial", `/apps/${APPID}/depots/${DEPOT}/manifests/100`],
    ]);
  });

  /// Refinable transitions 400→300 and 200→100; 300→200 has no fingerprint changes.
  /// Pair responses wait on gates so tests can observe the sweep's sequencing.
  function mockDeepHistory() {
    mockApp([
      ["public", "400"],
      ["public", "300"],
      ["public", "200"],
      ["public", "100"],
    ]);
    server.use(
      http.post(`/api/apps/${APPID}/manifests/history`, () =>
        HttpResponse.json([
          {
            depot_id: DEPOT,
            manifest_id: "400",
            branch: "public",
            creation_time: 4000,
            previous: { depot_id: DEPOT, manifest_id: "300", branch: "public" },
            added: 0,
            removed: 0,
            changed: 2,
          },
          {
            depot_id: DEPOT,
            manifest_id: "300",
            branch: "public",
            creation_time: 3000,
            previous: { depot_id: DEPOT, manifest_id: "200", branch: "public" },
            added: 0,
            removed: 0,
            changed: 0,
          },
          {
            depot_id: DEPOT,
            manifest_id: "200",
            branch: "public",
            creation_time: 2000,
            previous: { depot_id: DEPOT, manifest_id: "100", branch: "public" },
            added: 0,
            removed: 0,
            changed: 1,
          },
          {
            depot_id: DEPOT,
            manifest_id: "100",
            branch: "public",
            creation_time: 1000,
            added: 0,
            removed: 0,
            changed: 0,
          },
        ]),
      ),
    );
  }

  /// Deep-sweep requests as `base→target`, plus a gate resolver per response.
  function mockDeepSweep(): {
    requested: string[];
    gates: Array<(entries: ManifestDiffEntry[]) => void>;
  } {
    const requested: string[] = [];
    const gates: Array<(entries: ManifestDiffEntry[]) => void> = [];
    const pending: Array<Promise<{ entries: ManifestDiffEntry[] }>> = [];
    const pushGate = () =>
      pending.push(new Promise((resolve) => gates.push((entries) => resolve({ entries }))));
    pushGate();
    pushGate();
    server.use(
      http.get(
        `/api/apps/${APPID}/depots/${DEPOT}/manifests/:manifestId/structured-diff-filter`,
        ({ params, request }) => {
          const target = new URL(request.url).searchParams.get("target_manifest_id");
          requested.push(`${params.manifestId}→${target}`);
          return pending[requested.length - 1].then((body) => HttpResponse.json(body));
        },
      ),
    );
    return { requested, gates };
  }

  it("deep compare refines changed counts one transition at a time, arming the links", async () => {
    mockDeepHistory();
    const { requested, gates } = mockDeepSweep();

    renderRoute({ initialEntries: [`/apps/${APPID}/depots/${DEPOT}/history`] });
    await screen.findByText("Deep compare");
    expect(readRows().map((r) => r[0])).toEqual(["2", "unchanged", "1", "initial"]);

    fireEvent.click(screen.getByRole("checkbox"));

    // Newest first; 300→200 is never requested.
    await waitFor(() => expect(requested).toEqual(["400→300"]));
    // 400→300 in flight, 200→100 queued: both show a spinner.
    const spinnerCells = () =>
      screen
        .getAllByRole("row")
        .slice(1)
        .map((row) => row.querySelectorAll("td")[2].querySelector("svg") != null);
    expect(spinnerCells()).toEqual([true, false, true, false]);

    // Deep result for 400→300: one of the two changes was noise.
    gates[0]([{ path: "a.unity3d", status: "changed" }]);
    await waitFor(() => expect(requested).toEqual(["400→300", "200→100"]));
    await waitFor(() => expect(readRows()[0][0]).toBe("1"));

    // Deep result for 200→100: the single change was noise, so it becomes `unchanged`.
    gates[1]([]);
    await waitFor(() =>
      expect(readRows().map((r) => r[0])).toEqual(["1", "unchanged", "unchanged", "initial"]),
    );
    expect(spinnerCells()).toEqual([false, false, false, false]);

    // The unchanged middle row has no compare target but keeps the toggle state.
    const rows = readRows();
    expect(rows[0][1]).toContain("compare_to=300");
    expect(rows[0][1]).toContain("deep=true");
    expect(rows[2][1]).toContain("deep=true");
    expect(rows[1][1]).not.toContain("compare_to");
    expect(rows[1][1]).toContain("deep=true");
  });

  it("toggles deep compare off and back on instantly, without refetching warm pairs", async () => {
    mockDeepHistory();
    const { requested, gates } = mockDeepSweep();

    renderRoute({ initialEntries: [`/apps/${APPID}/depots/${DEPOT}/history`] });
    await screen.findByText("Deep compare");
    fireEvent.click(screen.getByRole("checkbox"));
    gates[0]([{ path: "a.unity3d", status: "changed" }]);
    gates[1]([]);
    await waitFor(() =>
      expect(readRows().map((r) => r[0])).toEqual(["1", "unchanged", "unchanged", "initial"]),
    );

    // The router applies the search change asynchronously.
    fireEvent.click(screen.getByRole("checkbox"));
    await waitFor(() =>
      expect(readRows().map((r) => r[0])).toEqual(["2", "unchanged", "1", "initial"]),
    );
    expect(readRows()[0][1]).not.toContain("deep=true");

    // The pair keys are still warm, so nothing is requested again.
    fireEvent.click(screen.getByRole("checkbox"));
    await waitFor(() =>
      expect(readRows().map((r) => r[0])).toEqual(["1", "unchanged", "unchanged", "initial"]),
    );
    expect(requested).toEqual(["400→300", "200→100"]);
  });

  it("cancels the in-flight transition on toggle-off and re-runs it on toggle-on", async () => {
    mockDeepHistory();
    const { requested, gates } = mockDeepSweep();

    renderRoute({ initialEntries: [`/apps/${APPID}/depots/${DEPOT}/history`] });
    await screen.findByText("Deep compare");
    fireEvent.click(screen.getByRole("checkbox"));
    await waitFor(() => expect(requested).toEqual(["400→300"]));

    // Turning off aborts the in-flight 400→300, so releasing its gate changes nothing.
    fireEvent.click(screen.getByRole("checkbox"));
    gates[0]([{ path: "a.unity3d", status: "changed" }]);
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(requested).toEqual(["400→300"]);
    expect(readRows()[0][0]).toBe("2");

    // The cancelled pair is cold, so it is requested again.
    fireEvent.click(screen.getByRole("checkbox"));
    await waitFor(() => expect(requested).toEqual(["400→300", "400→300"]));
  });

  it("arms deep compare from the URL", async () => {
    mockDeepHistory();
    const { requested, gates } = mockDeepSweep();

    renderRoute({
      initialEntries: [`/apps/${APPID}/depots/${DEPOT}/history?deep=true`],
    });
    gates[0]([{ path: "a.unity3d", status: "changed" }]);
    gates[1]([]);
    await waitFor(() =>
      expect(readRows().map((r) => r[0])).toEqual(["1", "unchanged", "unchanged", "initial"]),
    );
    expect(requested).toEqual(["400→300", "200→100"]);
  });
});

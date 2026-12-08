import ReactDOM from "react-dom/client";
import { RouterProvider, createRouter } from "@tanstack/react-router";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { libraryQuery } from "./data/library";
import { applyPreload, leaveInitialPage } from "./data/preload";
import { createQueryClient } from "./data/queryClient";
import { routeTree } from "./routeTree.gen";
import { parseSearch, stringifySearch } from "./searchParams";

const queryClient = createQueryClient();
applyPreload(queryClient);

void queryClient.prefetchQuery(libraryQuery);

const router = createRouter({
  routeTree,
  defaultPreload: "intent",
  defaultPreloadDelay: 100,
  defaultPreloadStaleTime: Infinity,
  scrollRestoration: true,
  parseSearch,
  stringifySearch,
  context: { queryClient } as { queryClient: QueryClient },
});

router.subscribe("onBeforeNavigate", (event) => {
  if (event.fromLocation && event.hrefChanged) leaveInitialPage();
});

declare module "@tanstack/react-router" {
  // eslint-disable-next-line @typescript-eslint/consistent-type-definitions -- augmentation needs interface merging
  interface Register {
    router: typeof router;
  }
}

// Lets the native macOS menu bar navigate without a full page reload.
declare global {
  // eslint-disable-next-line @typescript-eslint/consistent-type-definitions -- augmentation needs interface merging
  interface Window {
    __navigate?: (to: string) => void;
  }
}

window.__navigate = (to) => {
  void router.navigate({ to: to as never });
};

const rootElement = document.getElementById("app")!;

if (!rootElement.innerHTML) {
  const root = ReactDOM.createRoot(rootElement);
  root.render(
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
}

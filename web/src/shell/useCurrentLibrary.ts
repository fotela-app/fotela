import { useRouterState } from "@tanstack/react-router";
import { useEffect } from "react";
import { useLibraries } from "../api/queries";
import type { Library } from "../api/shapes";

// The library last shown, so that a screen without a library in its address still has one.
let lastShown: string | undefined;

/** The slug in the address, if there is one. */
function useAddressSlug(): string | undefined {
  return useRouterState({
    select: (state) => {
      const params = state.matches.at(-1)?.params as Record<string, unknown> | undefined;
      const slug = params?.["slug"];
      return typeof slug === "string" ? slug : undefined;
    },
  });
}

/** The `?library=` of the address, if there is one. */
function useAddressLibrary(): string | undefined {
  return useRouterState({
    select: (state) => {
      const library = (state.location.search as Record<string, unknown>)["library"];
      return typeof library === "string" ? library : undefined;
    },
  });
}

/** Whether the address is one of the no-date timeline. */
export function useUndated(): boolean {
  return useRouterState({ select: (state) => state.location.pathname.startsWith("/no-date") });
}

/**
 * The library of the address, else of `?library=`, else the last one shown,
 * else the first. A slug in the address that no library has gives nothing.
 */
export function useCurrentLibrary(): Library | undefined {
  const libraries = useLibraries().data;
  const slug = useAddressSlug();
  const asked = useAddressLibrary();
  const named = libraries?.find((library) => library.slug === (slug ?? asked));
  const found =
    slug !== undefined
      ? named
      : (named ?? libraries?.find((library) => library.slug === lastShown) ?? libraries?.[0]);
  const shown = slug !== undefined || asked !== undefined ? named?.slug : undefined;
  useEffect(() => {
    if (shown !== undefined) lastShown = shown;
  }, [shown]);
  return found;
}

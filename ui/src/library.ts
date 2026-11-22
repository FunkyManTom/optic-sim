// Persistent library of imported parts (browser localStorage).
import type { ElementKindData } from "./types";

export interface LibraryPart {
  key: string;
  label: string;
  hint: string;
  data: ElementKindData;
  /** materials the part relies on (e.g. glass with imported absorption data) */
  materials: unknown[];
}

const KEY = "optic-sim-library-v1";

export function loadLibrary(): LibraryPart[] {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? "[]");
  } catch {
    return [];
  }
}

export function saveLibrary(parts: LibraryPart[]): string | null {
  try {
    localStorage.setItem(KEY, JSON.stringify(parts));
    return null;
  } catch (e) {
    return `Could not save the part library (${e}); browser storage may be full.`;
  }
}

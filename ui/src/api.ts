import type { MaterialInfo, Scene, SimResult, Spectrum, ThermalMaterialInfo, Coating, CoatingLibrary, TabulatedCoating } from "./types";

// JSON has no Infinity: flat surfaces are sent as |R| = 1e30 (the engine treats |R| > 1e12 as plane).
export function toJson(v: unknown): string {
  return JSON.stringify(v, (_k, x) => (x === Infinity ? 1e30 : x === -Infinity ? -1e30 : x));
}
export function fromJson<T>(s: string): T {
  return JSON.parse(s, (_k, x) => (typeof x === "number" && Math.abs(x) >= 1e29 ? (x > 0 ? Infinity : -Infinity) : x));
}

/** Identifies this browser tab to the server, so that tabs do not cancel each other's runs. */
export const CLIENT_ID = (() => {
  try {
    let id = sessionStorage.getItem("optic-sim-client");
    if (!id) { id = Math.random().toString(36).slice(2) + Date.now().toString(36); sessionStorage.setItem("optic-sim-client", id); }
    return id;
  } catch { return Math.random().toString(36).slice(2); }
})();

async function post<T>(url: string, body: unknown, signal?: AbortSignal): Promise<T> {
  const r = await fetch(url, { method: "POST", headers: { "Content-Type": "application/json", "x-client-id": CLIENT_ID }, body: toJson(body), signal });
  if (!r.ok) throw new Error(await r.text());
  return (await r.json()) as T;
}

export const api = {
  simulate: (scene: Scene, signal?: AbortSignal) => post<SimResult>("/api/simulate", scene, signal),
  materials: async (): Promise<{ optical: MaterialInfo[]; thermal: ThermalMaterialInfo[] }> => (await fetch("/api/materials")).json(),
  materialCurve: (name: string, min_nm: number, max_nm: number, materials: unknown[] = []) =>
    post<{ rows: [number, number, number, number | null, number][]; source: string; range_um: [number, number] | null }>("/api/material_curve", { name, min_nm, max_nm, materials }),
  coatingCurve: (coating: Coating, substrate: string, aoi_deg: number, min_nm: number, max_nm: number, ambient = "Air") =>
    post<{ rows: [number, number, number, number, number][] }>("/api/coating_curve", { coating, substrate, aoi_deg, min_nm, max_nm, ambient }),
  coatings: async (): Promise<CoatingLibrary> => { const r = await fetch("/api/coatings"); if (!r.ok) throw new Error(await r.text()); return r.json(); },
  coating: async (id: string): Promise<TabulatedCoating> => { const r = await fetch(`/api/coatings/${encodeURIComponent(id)}`); if (!r.ok) throw new Error(await r.text()); return r.json(); },
  downloadCoatings: () => post<CoatingLibrary>("/api/coatings/download", {}),
  spectrum: (s: Spectrum) => post<{ wl_nm: number[]; power: number[]; mean_nm: number; coherence_length_mm: number | null }>("/api/spectrum", s),
};

/** Refractive index at a wavelength (via the engine, so UI helpers use exactly the same data). */
export async function indexAt(material: string, wl_nm: number): Promise<{ n: number; ne: number | null }> {
  const r = await api.materialCurve(material, wl_nm, wl_nm + 1e-6);
  return { n: r.rows[0][1], ne: r.rows[0][3] };
}

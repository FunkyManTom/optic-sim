// Left sidebar: searchable, collapsible component palette + imported-part library + scene list.
import { useEffect, useState } from "react";
import type { Element } from "./types";
import { KIND_LABEL, PRESETS, type Preset } from "./presets";
import type { LibraryPart } from "./library";

const ICON: Record<string, string> = {
  Sources: "✺",
  Lenses: "◖◗",
  "Mirrors & splitters": "◩",
  "Dispersion & polarisation": "△",
  "Stops & detection": "◉",
  "My parts": "★",
  "In this setup": "≡",
};

function load(): Record<string, boolean> {
  try {
    return JSON.parse(localStorage.getItem("optic-sim-palette") ?? "{}");
  } catch {
    return {};
  }
}

export default function Palette(p: {
  elements: Element[];
  selected: string | null;
  onSelect: (id: string) => void;
  onAdd: (preset: Preset) => void;
  onDragPreset: (preset: Preset) => void;
  onToggle: (id: string) => void;
  library: LibraryPart[];
  onAddLibrary: (part: LibraryPart) => void;
  onDeleteLibrary: (part: LibraryPart) => void;
  onImport: () => void;
  onCollapse: () => void;
}) {
  const [open, setOpen] = useState<Record<string, boolean>>(() => ({ Sources: true, "In this setup": true, ...load() }));
  const [q, setQ] = useState("");
  useEffect(() => {
    try { localStorage.setItem("optic-sim-palette", JSON.stringify(open)); } catch { /* ignore */ }
  }, [open]);
  const query = q.trim().toLowerCase();
  const match = (s: string) => !query || s.toLowerCase().includes(query);
  const cats = [...new Set(PRESETS.map((x) => x.category))];
  const libAsPresets = p.library.filter((l) => match(`${l.label} ${l.hint}`));

  const Section = ({ name, count, children }: { name: string; count: number; children: React.ReactNode }) => {
    const isOpen = query ? count > 0 : !!open[name];
    return (
      <div className="pal-sec">
        <button className="pal-head" onClick={() => setOpen((o) => ({ ...o, [name]: !o[name] }))} aria-expanded={isOpen}>
          <span className="chev">{isOpen ? "▾" : "▸"}</span>
          <span className="ico">{ICON[name] ?? "•"}</span>
          <span className="nm">{name}</span>
          <span className="cnt">{count}</span>
        </button>
        {isOpen && <div className="pal-body">{children}</div>}
      </div>
    );
  };

  return (
    <aside className="palette">
      <div className="pal-top">
        <input placeholder="Search components…" value={q} onChange={(e) => setQ(e.target.value)} />
        <button title="Collapse sidebar" onClick={p.onCollapse}>«</button>
      </div>
      <div className="pal-actions">
        <button className="import" onClick={p.onImport} title="Import Thorlabs / Zemax / STEP files">⇪ Import part…</button>
        <button className="mini" onClick={() => setOpen(Object.fromEntries([...cats, "My parts", "In this setup"].map((c) => [c, false])))}>collapse all</button>
      </div>
      {cats.map((c) => {
        const items = PRESETS.filter((x) => x.category === c && match(`${x.label} ${x.hint}`));
        if (query && !items.length) return null;
        return (
          <Section key={c} name={c} count={items.length}>
            {items.map((x) => (
              <button key={x.label} className="item" draggable onClick={() => p.onAdd(x)} onDragStart={() => p.onDragPreset(x)} title="Click to add, or drag onto the table">
                <b>{x.label}</b>
                {x.hint && <small>{x.hint}</small>}
              </button>
            ))}
          </Section>
        );
      })}
      {(!query || libAsPresets.length > 0) && (
        <Section name="My parts" count={libAsPresets.length}>
          {libAsPresets.length === 0 && <div className="muted small pad-s">Imported parts appear here. Use “Import part…”.</div>}
          {libAsPresets.map((l) => (
            <div key={l.key} className="lib-row">
              <button className="item" draggable onClick={() => p.onAddLibrary(l)}
                onDragStart={() => p.onDragPreset({ category: "My parts", label: l.label, hint: l.hint, make: () => structuredClone(l.data) })}>
                <b>{l.label}</b>
                <small>{l.hint}</small>
              </button>
              <button className="mini danger" title="Remove from library" onClick={() => p.onDeleteLibrary(l)}>✕</button>
            </div>
          ))}
        </Section>
      )}
      {!query && (
        <Section name="In this setup" count={p.elements.length}>
          {p.elements.map((e) => (
            <div key={e.id} className={`setup-row ${e.id === p.selected ? "on" : ""} ${e.enabled ? "" : "dim"}`}>
              <input type="checkbox" checked={e.enabled} title="Enabled" onChange={() => p.onToggle(e.id)} />
              <button onClick={() => p.onSelect(e.id)}>
                {e.name} <small>{KIND_LABEL[e.kind]}</small>
              </button>
            </div>
          ))}
        </Section>
      )}
    </aside>
  );
}

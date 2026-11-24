// 3D view (three.js): element solids + traced rays. World: table X/Y, Z up (mm).
import { useEffect, useRef, useState } from "react";
import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import type { Element, SimResult } from "./types";
import { halfHeight, isRound, outline, rotation, tubeGeometry, wavelengthRGB } from "./geom";

interface Props {
  elements: Element[];
  result: SimResult | null;
  selected: string | null;
  showGhosts: boolean;
  theme?: "dark" | "light";
}

const MATS: Record<string, () => THREE.Material> = {
  glass: () => new THREE.MeshPhysicalMaterial({ color: 0x9cc8ff, transparent: true, opacity: 0.35, roughness: 0.05, metalness: 0, side: THREE.DoubleSide, depthWrite: false }),
  optic: () => new THREE.MeshPhysicalMaterial({ color: 0xc8a0ff, transparent: true, opacity: 0.4, roughness: 0.1, side: THREE.DoubleSide, depthWrite: false }),
  metal: () => new THREE.MeshStandardMaterial({ color: 0xd8d8e0, metalness: 0.9, roughness: 0.2 }),
  absorber: () => new THREE.MeshStandardMaterial({ color: 0x151515, roughness: 0.9 }),
  detector: () => new THREE.MeshStandardMaterial({ color: 0x2f9e5f, roughness: 0.6 }),
  line: () => new THREE.MeshStandardMaterial({ color: 0x2f9e5f, transparent: true, opacity: 0.25, side: THREE.DoubleSide, depthWrite: false }),
  source: () => new THREE.MeshStandardMaterial({ color: 0xf0a040, roughness: 0.5 }),
  tube: () => new THREE.MeshStandardMaterial({ color: 0x3a3f4a, roughness: 0.45, metalness: 0.5, transparent: true, opacity: 0.55, side: THREE.DoubleSide, depthWrite: false }),
  mount: () => new THREE.MeshStandardMaterial({ color: 0x2a2a30, roughness: 0.55, metalness: 0.3 }),
};

function elementObject(e: Element): THREE.Object3D {
  const group = new THREE.Group();
  // imported meshes are drawn as-is (exact CAD geometry); the hulls in outline() are 2D only
  if (e.kind === "assembly") {
    for (const m of e.meshes) {
      const geo = new THREE.BufferGeometry();
      geo.setAttribute("position", new THREE.BufferAttribute(new Float32Array(m.positions), 3));
      geo.setIndex(m.indices);
      geo.computeVertexNormals();
      const mat = m.role === "absorber" ? MATS.mount() : MATS.glass();
      group.add(new THREE.Mesh(geo, mat));
    }
  }
  if (e.kind === "aperture") {
    // square plate in the local x–y plane with the real opening (round iris or rectangular slit)
    const o = e.outer_mm / 2, t = 1;
    const plate = new THREE.Shape([new THREE.Vector2(-o, -o), new THREE.Vector2(o, -o), new THREE.Vector2(o, o), new THREE.Vector2(-o, o)]);
    const hole = new THREE.Path();
    if (e.hole.type === "circle") hole.absarc(0, 0, e.hole.diameter_mm / 2, 0, 2 * Math.PI, true);
    else {
      const w = e.hole.width_mm / 2, h = e.hole.height_mm / 2;
      hole.moveTo(-w, -h); hole.lineTo(-w, h); hole.lineTo(w, h); hole.lineTo(w, -h); hole.closePath();
    }
    plate.holes.push(hole);
    const geo = new THREE.ExtrudeGeometry(plate, { depth: t, bevelEnabled: false, curveSegments: 64 });
    geo.translate(0, 0, -t / 2);
    group.add(new THREE.Mesh(geo, MATS.absorber()));
  } else if (e.kind === "beam_tube") {
    const g = tubeGeometry(e);
    const geo = new THREE.BufferGeometry();
    geo.setAttribute("position", new THREE.BufferAttribute(g.positions, 3));
    geo.setIndex(g.indices);
    geo.computeVertexNormals();
    group.add(new THREE.Mesh(geo, MATS.tube()));
  }
  const polys = (e.kind === "aperture" || e.kind === "beam_tube" ? [] : outline(e)).filter((p) => p.closed && p.role !== "mount" && !(e.kind === "assembly" && p.role === "line"));
  for (const poly of polys) {
    let geo: THREE.BufferGeometry;
    if (isRound(e)) {
      // lathe the right half (x ≥ 0) of the cross-section about local z
      const half = poly.pts.filter(([x]) => x >= -1e-9);
      const pts = half.map(([x, z]) => new THREE.Vector2(Math.max(x, 0), z));
      geo = new THREE.LatheGeometry(pts, 48);
      // Lathe revolves around +Y; map lathe Y → local z
      geo.rotateX(Math.PI / 2);
    } else {
      const shape = new THREE.Shape(poly.pts.map(([x, z]) => new THREE.Vector2(x, z)));
      const h = halfHeight(e);
      geo = new THREE.ExtrudeGeometry(shape, { depth: 2 * h, bevelEnabled: false });
      // extrusion along +Z of (x, z-as-y) → want local (x, y, z): swap axes
      geo.translate(0, 0, -h);
      const m = new THREE.Matrix4().set(1, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 1);
      geo.applyMatrix4(m);
    }
    const mesh = new THREE.Mesh(geo, (MATS[poly.role] ?? MATS.glass)());
    group.add(mesh);
  }
  const r = rotation(e);
  const m = new THREE.Matrix4().set(r[0][0], r[0][1], r[0][2], e.position[0], r[1][0], r[1][1], r[1][2], e.position[1], r[2][0], r[2][1], r[2][2], e.position[2], 0, 0, 0, 1);
  group.applyMatrix4(m);
  group.userData.id = e.id;
  return group;
}

export default function View3D({ elements, result, selected, showGhosts, theme = "dark" }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const three = useRef<{ renderer: THREE.WebGLRenderer; scene: THREE.Scene; camera: THREE.PerspectiveCamera; controls: OrbitControls; content: THREE.Group } | null>(null);

  const [glError, setGlError] = useState<string | null>(null);

  useEffect(() => {
    const el = host.current!;
    let renderer: THREE.WebGLRenderer;
    try {
      renderer = new THREE.WebGLRenderer({ antialias: true, preserveDrawingBuffer: true });
    } catch (e) {
      setGlError(String(e));
      return;
    }
    renderer.setPixelRatio(window.devicePixelRatio);
    renderer.setClearColor(theme === "light" ? 0xffffff : 0x0d1117);
    el.appendChild(renderer.domElement);
    const scene = new THREE.Scene();
    const camera = new THREE.PerspectiveCamera(45, 1, 0.5, 20000);
    camera.up.set(0, 0, 1);
    camera.position.set(-150, -350, 250);
    const controls = new OrbitControls(camera, renderer.domElement);
    controls.target.set(150, 0, 0);
    controls.update();
    scene.add(new THREE.AmbientLight(0xffffff, 0.6));
    const dl = new THREE.DirectionalLight(0xffffff, 1.2);
    dl.position.set(200, -300, 500);
    scene.add(dl);
    const grid = theme === "light" ? new THREE.GridHelper(2000, 80, 0xb0b8c1, 0xdde3e9) : new THREE.GridHelper(2000, 80, 0x30363d, 0x1c2128);
    grid.rotateX(Math.PI / 2);
    grid.position.z = -40;
    scene.add(grid);
    const content = new THREE.Group();
    scene.add(content);
    three.current = { renderer, scene, camera, controls, content };
    const resize = () => {
      const w = el.clientWidth, h = el.clientHeight;
      renderer.setSize(w, h);
      camera.aspect = w / Math.max(h, 1);
      camera.updateProjectionMatrix();
    };
    const ro = new ResizeObserver(resize);
    ro.observe(el);
    resize();
    let raf = 0;
    const loop = () => {
      controls.update();
      renderer.render(scene, camera);
      raf = requestAnimationFrame(loop);
    };
    loop();
    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
      renderer.dispose();
      el.removeChild(renderer.domElement);
    };
  }, []);

  useEffect(() => {
    const t = three.current;
    if (!t) return;
    t.content.traverse((o) => {
      const m = o as THREE.Mesh;
      m.geometry?.dispose?.();
    });
    t.content.clear();
    for (const e of elements) {
      if (!e.enabled) continue;
      const obj = elementObject(e);
      if (e.id === selected) {
        const box = new THREE.BoxHelper(obj, 0x58a6ff);
        t.content.add(box);
      }
      t.content.add(obj);
    }
    if (result) {
      const segs = result.segments.filter((s) => showGhosts || s[9] === 0);
      const pos = new Float32Array(segs.length * 6);
      const col = new Float32Array(segs.length * 6);
      segs.forEach((s, i) => {
        pos.set([s[0], s[1], s[2], s[3], s[4], s[5]], i * 6);
        const [r, g, b] = wavelengthRGB(s[7]);
        const a = Math.min(1, 0.08 + 0.9 * Math.sqrt(Math.max(s[6], 0)));
        col.set([r * a, g * a, b * a, r * a, g * a, b * a], i * 6);
      });
      const geo = new THREE.BufferGeometry();
      geo.setAttribute("position", new THREE.BufferAttribute(pos, 3));
      geo.setAttribute("color", new THREE.BufferAttribute(col, 3));
      const lines = new THREE.LineSegments(geo, new THREE.LineBasicMaterial({ vertexColors: true, transparent: true, blending: THREE.AdditiveBlending, depthWrite: false }));
      t.content.add(lines);
    }
  }, [elements, result, selected, showGhosts]);

  return (
    <div ref={host} style={{ width: "100%", height: "100%" }} title="Left-drag orbit, right-drag pan, wheel zoom">
      {glError && <div className="pad muted">3D view unavailable: this browser could not create a WebGL context ({glError}). Enable hardware acceleration / WebGL, or use the 2D table view.</div>}
    </div>
  );
}

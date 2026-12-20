import * as THREE from "three";
import { describe, expect, it } from "vitest";
import { MAX_REAL_MODEL_BYTES, anchorLabels, modelCreditLine, realModelQuery, validateModelBuffer } from "../src/annotate/real3dMeta";
import { prepareRealModel } from "../src/annotate/real3d";

function glbBytes(json: string): ArrayBuffer {
  const jsonBytes = new TextEncoder().encode(json);
  const buffer = new ArrayBuffer(12 + 8 + jsonBytes.byteLength);
  const view = new DataView(buffer);
  view.setUint32(0, 0x46546c67, true);
  view.setUint32(4, 2, true);
  view.setUint32(8, buffer.byteLength, true);
  view.setUint32(12, jsonBytes.byteLength, true);
  view.setUint32(16, 0x4e4f534a, true);
  new Uint8Array(buffer, 20).set(jsonBytes);
  return buffer;
}

describe("real 3D model loading safeguards", () => {
  it("accepts embedded glTF 2 and rejects external URIs or malformed GLB", () => {
    const embedded = '{"asset":{"version":"2.0"},"meshes":[{}],"buffers":[{"uri":"data:application/octet-stream;base64,AA=="}]}';
    expect(validateModelBuffer(glbBytes(embedded), "glb")).toBe(true);
    expect(validateModelBuffer(new TextEncoder().encode(embedded).buffer, "gltf")).toBe(true);

    const external = '{"asset":{"version":"2.0"},"meshes":[{}],"buffers":[{"uri":"https://example.com/model.bin"}]}';
    expect(validateModelBuffer(glbBytes(external), "glb")).toBe(false);
    expect(validateModelBuffer(new TextEncoder().encode(external).buffer, "gltf")).toBe(false);

    const scripted = '{"asset":{"version":"2.0"},"meshes":[{}],"images":[{"uri":"data:image/svg+xml;base64,PHN2Zz4="}]}';
    expect(validateModelBuffer(new TextEncoder().encode(scripted).buffer, "gltf")).toBe(false);

    const empty = '{"asset":{"version":"2.0"}}';
    expect(validateModelBuffer(new TextEncoder().encode(empty).buffer, "gltf")).toBe(false);
    const broken = glbBytes(embedded);
    new Uint8Array(broken)[0] = 0;
    expect(validateModelBuffer(broken, "glb")).toBe(false);
  });

  it("re-anchors labels by mesh name or nearest position and fails when it cannot", () => {
    const meshes = [
      { name: "Base", position: [0, 0, 0] as [number, number, number], top: 0.4 },
      { name: "Gear Wheel", position: [1.2, 0.5, 0] as [number, number, number], top: 1.2 },
    ];
    const byName = anchorLabels([{ text: "gear", part: 1 }], meshes, [[0, 0, 0]]);
    expect(byName?.[0].position).toEqual([1.2, 1.38, 0]);

    const byPosition = anchorLabels([{ text: "Handle", pos: [0.2, 0.1, 0] }], meshes);
    expect(byPosition?.[0].position[0]).toBe(0);
    expect(byPosition?.[0].position[1]).toBeCloseTo(0.58, 6);
    expect(byPosition?.[0].position[2]).toBe(0);

    expect(anchorLabels([], meshes)).toEqual([]);
    expect(anchorLabels([{ text: "Missing" }], [])).toBeNull();
    expect(anchorLabels([{ text: "Far away", pos: [30, 0, 0] }], meshes)).toBeNull();
  });

  it("normalizes a downloaded model, strips cameras and keeps mesh anchors", () => {
    const root = new THREE.Group();
    const mesh = new THREE.Mesh(new THREE.BoxGeometry(2, 2, 2), new THREE.MeshStandardMaterial());
    mesh.name = "Rocket";
    root.add(mesh, new THREE.PerspectiveCamera());
    const prepared = prepareRealModel(root);
    expect(prepared).not.toBeNull();
    if (!prepared) return;
    expect(prepared.meshes).toHaveLength(1);
    expect(prepared.meshes[0].name).toBe("Rocket");
    expect(prepared.bounds.max.y - prepared.bounds.min.y).toBeCloseTo(2.4, 3);
    expect(prepared.bounds.min.y).toBeCloseTo(0, 3);
    expect(prepareRealModel(new THREE.Group())).toBeNull();
  });

  it("names the object query and formats the short credit label", () => {
    expect(realModelQuery({ title: "Saturn V" }, "3D")).toBe("Saturn V");
    expect(realModelQuery({ labels: [{ text: "Gear", part: 0 }] }, "3D")).toBe("Gear");
    expect(realModelQuery({}, "3D")).toBe("");
    expect(modelCreditLine({ name: "Gear", license: "CC0-1.0", credit: "Poly Haven" })).toBe("Gear · CC0-1.0 · Poly Haven");
  });

  it("rejects malformed or oversized model buffers and unsafe URI shapes", () => {
    const embedded = '{"asset":{"version":"2.0"},"meshes":[{}]}';
    const valid = glbBytes(embedded);
    for (const cut of [0, 4, 12, 16, 19]) {
      expect(validateModelBuffer(valid.slice(0, cut), "glb"), `truncated ${cut}`).toBe(false);
    }
    const wrongMagic = valid.slice(0);
    new DataView(wrongMagic).setUint32(0, 0x12345678, true);
    expect(validateModelBuffer(wrongMagic, "glb")).toBe(false);
    const wrongVersion = valid.slice(0);
    new DataView(wrongVersion).setUint32(4, 1, true);
    expect(validateModelBuffer(wrongVersion, "glb")).toBe(false);
    const wrongLength = valid.slice(0);
    new DataView(wrongLength).setUint32(8, valid.byteLength + 1, true);
    expect(validateModelBuffer(wrongLength, "glb")).toBe(false);
    const wrongChunk = valid.slice(0);
    new DataView(wrongChunk).setUint32(16, 0xdeadbeef, true);
    expect(validateModelBuffer(wrongChunk, "glb")).toBe(false);
    const hugeChunk = valid.slice(0);
    new DataView(hugeChunk).setUint32(12, 0xffffffff, true);
    expect(validateModelBuffer(hugeChunk, "glb")).toBe(false);
    const encoder = new TextEncoder();
    for (const bad of [
      "{bad json",
      "[]",
      "null",
      '{"asset":{"version":"1.0"},"meshes":[{}]}',
      '{"asset":{"version":"2.0"},"meshes":[]}',
      '{"asset":{"version":"2.0"}}',
      '{"asset":{"version":"2.0"},"meshes":[{}],"buffers":[{"uri":"buffer.bin"}]}',
      '{"asset":{"version":"2.0"},"meshes":[{}],"images":[{"uri":"DATA:IMAGE/SVG+XML;base64,PHN2Zz4="}]}',
      '{"asset":{"version":"2.0"},"meshes":[{}],"extras":[[{"uri":"JavaScript:alert(1)"}]]}',
    ]) {
      expect(validateModelBuffer(encoder.encode(bad).buffer, "gltf"), bad).toBe(false);
    }
    for (const ok of [
      '{"asset":{"version":"2.0"},"meshes":[{}],"buffers":[{"uri":""},{"uri":"data:image/png;base64,AA=="},{"uri":5}]}',
      '{"asset":{"version":"2.1"},"meshes":[{}]}',
    ]) {
      expect(validateModelBuffer(encoder.encode(ok).buffer, "gltf"), ok).toBe(true);
    }
    const oversized = new ArrayBuffer(MAX_REAL_MODEL_BYTES + 1);
    expect(validateModelBuffer(oversized, "gltf")).toBe(false);
  });

  it("anchors labels by exact or partial name, nearest position within bounds, or a single mesh", () => {
    const meshes = [
      { name: "Gear Wheel", position: [2, 0, 0] as [number, number, number], top: 1 },
      { name: "Gear", position: [0, 0, 0] as [number, number, number], top: 0.5 },
      { name: "", position: [1, 1, 1] as [number, number, number], top: 2 },
    ];
    const exact = anchorLabels([{ text: "  gear ", say: "this", part: 0 }], meshes, [[0, 0, 0]]);
    expect(exact?.[0].position[0]).toBeCloseTo(0, 6);
    expect(exact?.[0].position[1]).toBeCloseTo(0.68, 6);
    expect(exact?.[0].position[2]).toBeCloseTo(0, 6);
    expect(exact?.[0].say).toBe("this");
    expect(exact?.[0].part).toBe(0);
    const namedBeforePosition = anchorLabels([{ text: "Gear", pos: [2, 0, 0] }], meshes);
    expect(namedBeforePosition?.[0].position[0]).toBeCloseTo(0, 6);
    expect(namedBeforePosition?.[0].position[1]).toBeCloseTo(0.68, 6);
    const singleMesh = [{ name: "Only", position: [0, 0, 0] as [number, number, number], top: 0 }];
    expect(anchorLabels([{ text: "Missing", pos: [8, 0, 0] }], singleMesh)).not.toBeNull();
    expect(anchorLabels([{ text: "Missing", pos: [8.01, 0, 0] }], singleMesh)).toBeNull();
    expect(anchorLabels([{ text: "Missing" }], meshes)).toBeNull();
    expect(anchorLabels([{ text: "Anything" }], [meshes[0]])).not.toBeNull();
    expect(anchorLabels([], [])).toEqual([]);
    const two = [
      { name: "A", position: [0, 0, 0] as [number, number, number], top: 0 },
      { name: "B", position: [4, 0, 0] as [number, number, number], top: 1 },
    ];
    const byPart = anchorLabels([{ text: "Missing", part: 1 }], two, [[10, 10, 10], [4, 2, 0]]);
    expect(byPart?.[0].position[0]).toBeCloseTo(4, 6);
    expect(byPart?.[0].position[1]).toBeCloseTo(1.18, 6);
    expect(byPart?.[0].position[2]).toBeCloseTo(0, 6);
    expect(anchorLabels([{ text: "Missing", part: 1 }], two, [[10, 10, 10], [30, 30, 30]])).toBeNull();
  });

  it("normalizes models, removes lights and cameras, reports no-mesh failures and strips credit labels", () => {
    const root = new THREE.Group();
    const mesh = new THREE.Mesh(new THREE.BoxGeometry(1, 2, 4), new THREE.MeshStandardMaterial());
    mesh.position.set(3, 1, -2);
    mesh.name = "Wheel";
    const parent = new THREE.Group();
    parent.name = "Vehicle";
    const nested = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshStandardMaterial());
    parent.add(nested);
    root.add(mesh, parent, new THREE.AmbientLight(), new THREE.DirectionalLight(), new THREE.PerspectiveCamera());
    const prepared = prepareRealModel(root);
    expect(prepared).not.toBeNull();
    if (!prepared) return;
    expect(prepared.meshes.map((entry) => entry.name)).toEqual(["Wheel", "Vehicle"]);
    expect(prepared.root.children.some((child) => (child as THREE.Light).isLight || (child as THREE.Camera).isCamera)).toBe(false);
    const size = prepared.bounds.getSize(new THREE.Vector3());
    expect(Math.max(size.x, size.y, size.z)).toBeCloseTo(2.4, 4);
    expect(prepared.bounds.min.y).toBeCloseTo(0, 4);
    expect(prepareRealModel(new THREE.Group())).toBeNull();
    expect(prepareRealModel(new THREE.Mesh())).toBeNull();
    expect(prepareRealModel(new THREE.Object3D())).toBeNull();

    expect(modelCreditLine({ name: "  ", license: " CC0 ", credit: "" })).toBe("CC0");
    expect(modelCreditLine({ name: "", license: "", credit: "" })).toBe("");
    const long = modelCreditLine({ name: "N".repeat(100), license: "CC-BY-4.0", credit: "C".repeat(100) });
    expect(long.length).toBe(140);
    expect(long.endsWith("…")).toBe(true);
    expect(realModelQuery({ title: "  " + "Title".repeat(30) }, "Fallback")).toBe("Title".repeat(16));
    expect(realModelQuery({ labels: ["String Label", { text: "Object Label" }] }, "Fallback")).toBe("String Label");
    expect(realModelQuery({ labels: [{ text: "  " }, { text: "Object Label" }] }, "Fallback")).toBe("Object Label");
    expect(realModelQuery({ labels: [5, null, { text: 7 }] }, "Fallback Title")).toBe("Fallback Title");
    expect(realModelQuery({}, "3D")).toBe("");
    expect(realModelQuery({}, "  ")).toBe("");
  });
});

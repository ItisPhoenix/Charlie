import * as THREE from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { validateModelBuffer, type MeshAnchor } from "./real3dMeta";

const MODEL_STAGE_SIZE = 2.4;

export interface PreparedRealModel {
  root: THREE.Group;
  meshes: MeshAnchor[];
  bounds: THREE.Box3;
}

/** Loads a validated GLB/glTF through GLTFLoader only; no scripts, no external resources. */
export async function parseRealModel(buffer: ArrayBuffer, format: "glb" | "gltf"): Promise<THREE.Group | null> {
  if (!validateModelBuffer(buffer, format)) return null;
  const loader = new GLTFLoader();
  try {
    const gltf = await loader.parseAsync(buffer, "");
    return gltf.scene;
  } catch {
    return null;
  }
}

/** Normalizes a downloaded model to the stage size, strips cameras/lights and records mesh anchors. */
export function prepareRealModel(rawRoot: THREE.Object3D): PreparedRealModel | null {
  const toRemove: THREE.Object3D[] = [];
  let meshCount = 0;
  rawRoot.traverse((child) => {
    if ((child as THREE.Light).isLight || (child as THREE.Camera).isCamera) {
      toRemove.push(child);
      return;
    }
    if ((child as THREE.Mesh).isMesh) {
      meshCount += 1;
      child.castShadow = true;
      child.receiveShadow = true;
    }
  });
  for (const child of toRemove) child.removeFromParent();
  if (meshCount === 0) return null;

  rawRoot.updateMatrixWorld(true);
  const initial = new THREE.Box3().setFromObject(rawRoot);
  if (initial.isEmpty()) return null;
  const size = initial.getSize(new THREE.Vector3());
  const longest = Math.max(size.x, size.y, size.z);
  if (!Number.isFinite(longest) || longest <= 0) return null;
  rawRoot.scale.multiplyScalar(MODEL_STAGE_SIZE / longest);
  rawRoot.updateMatrixWorld(true);
  const scaled = new THREE.Box3().setFromObject(rawRoot);
  const center = scaled.getCenter(new THREE.Vector3());
  rawRoot.position.x -= center.x;
  rawRoot.position.z -= center.z;
  rawRoot.position.y -= scaled.min.y;
  rawRoot.updateMatrixWorld(true);

  const container = new THREE.Group();
  container.add(rawRoot);
  container.updateMatrixWorld(true);
  const bounds = new THREE.Box3().setFromObject(container);
  const meshes: MeshAnchor[] = [];
  rawRoot.traverse((child) => {
    if (!(child as THREE.Mesh).isMesh) return;
    const world = new THREE.Vector3();
    child.getWorldPosition(world);
    const box = new THREE.Box3().setFromObject(child);
    const name = child.name || child.parent?.name || "";
    meshes.push({ name, position: [world.x, world.y, world.z], top: box.max.y });
  });
  if (meshes.length === 0) return null;
  return { root: container, meshes, bounds };
}

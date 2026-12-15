// Only the parts of three.js the MacBot component uses. Bundled (and
// tree-shaken) by design/robot/build.sh into brand/robot/three.bundle.js.
export {
  WebGLRenderer, Scene, PerspectiveCamera, AnimationMixer, LoopOnce, LoopRepeat,
  CanvasTexture, SRGBColorSpace, NeutralToneMapping, Clock, Box3, Vector3, Color,
  DirectionalLight, HemisphereLight, Sprite, SpriteMaterial, AdditiveBlending,
  NormalBlending, PMREMGenerator, Mesh, PlaneGeometry, MeshBasicMaterial, Group,
  MathUtils,
} from 'three';
export { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js';
export { MeshoptDecoder } from 'three/examples/jsm/libs/meshopt_decoder.module.js';
export { RoomEnvironment } from 'three/examples/jsm/environments/RoomEnvironment.js';

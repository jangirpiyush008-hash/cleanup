// MacBot — the Mac Cleaner mascot, live in three.js.
//
//   import { MacBot } from './brand/robot/robot.js';
//   const bot = await MacBot.mount(el, { state: 'idle' });
//   bot.setState('scanning');      // persistent pose + face
//   bot.react('discovering');      // one-shot, then back to the state
//   bot.dispose();
//
// The model (macbot.glb) is built in Blender by design/robot/build.sh and
// carries ten baked animation clips. Faces are drawn live onto the visor
// from faces.js. Everything is loaded from local files — no network.
//
// Without WebGL (or if the model fails to load) the component falls back
// to a static rendered poster, and still exposes the same API.

import {
  WebGLRenderer, Scene, PerspectiveCamera, AnimationMixer, LoopOnce, LoopRepeat,
  CanvasTexture, SRGBColorSpace, NeutralToneMapping, Clock, Box3, Vector3, Color,
  DirectionalLight, HemisphereLight, Sprite, SpriteMaterial, AdditiveBlending,
  NormalBlending, PMREMGenerator, Mesh, PlaneGeometry, MeshBasicMaterial, MathUtils,
  GLTFLoader, MeshoptDecoder, RoomEnvironment,
} from './three.bundle.js';
import { drawFace, EXPRESSIONS } from './faces.js';

export { EXPRESSIONS };

/** Robot states: the clip it plays and the face it shows. `once` states
 *  play a single time and then return to the current persistent state. */
export const STATES = {
  idle:        { clip: 'idle',      face: 'happy' },
  greeting:    { clip: 'wave',      face: 'happy',     once: true },
  scanning:    { clip: 'scan',      face: 'scanning' },
  discovering: { clip: 'discover',  face: 'excited',   once: true },
  inspecting:  { clip: 'inspect',   face: 'focused' },
  duplicates:  { clip: 'discover',  face: 'surprised', once: true },
  thinking:    { clip: 'think',     face: 'thinking' },
  awaiting:    { clip: 'think',     face: 'thinking' },
  protected:   { clip: 'protect',   face: 'warning',   once: true },
  cleaning:    { clip: 'cleanup',   face: 'focused' },
  celebrating: { clip: 'celebrate', face: 'success',   once: true },
  happy:       { clip: 'idle',      face: 'happy' },
  error:       { clip: 'protect',   face: 'error' },
  sleeping:    { clip: 'sleep',     face: 'sleeping' },
};

/** App event → robot state. The UI calls `bot.event(name)` with these. */
export const EVENT_MAP = {
  'app-start':          'greeting',
  'scan-started':       'scanning',
  'files-discovered':   'discovering',
  'large-files-found':  'inspecting',
  'duplicates-found':   'duplicates',
  'protected-found':    'protected',
  'cleanup-review':     'awaiting',
  'cleanup-running':    'cleaning',
  'cleanup-succeeded':  'celebrating',   // only after the backend confirms
  'scan-complete':      'happy',
  'scan-failed':        'error',
  'idle':               'idle',
};

const HERE = new URL('.', import.meta.url);
const prefersReducedMotion = () =>
  typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;

let webglOk = null;
function webglAvailable() {
  if (webglOk !== null) return webglOk;
  try {
    const c = document.createElement('canvas');
    const gl = c.getContext('webgl2') || c.getContext('webgl');
    webglOk = !!gl;
    gl?.getExtension('WEBGL_lose_context')?.loseContext();   // free the probe context
  } catch { webglOk = false; }
  return webglOk;
}

function radialSprite(inner, outer, size = 128) {
  const c = document.createElement('canvas');
  c.width = c.height = size;
  const g = c.getContext('2d');
  const grd = g.createRadialGradient(size / 2, size / 2, 0, size / 2, size / 2, size / 2);
  grd.addColorStop(0, inner);
  grd.addColorStop(1, outer);
  g.fillStyle = grd;
  g.fillRect(0, 0, size, size);
  const t = new CanvasTexture(c);
  t.colorSpace = SRGBColorSpace;
  return t;
}

let gltfCache = null;
function loadModel(url) {
  if (!gltfCache) {
    const loader = new GLTFLoader();
    loader.setMeshoptDecoder(MeshoptDecoder);
    gltfCache = loader.loadAsync(url);
  }
  return gltfCache;
}

export class MacBot {
  /** Mount a robot into `el`. Resolves once it is visible (3D or poster). */
  static async mount(el, opts = {}) {
    const bot = new MacBot(el, opts);
    await bot._init();
    return bot;
  }

  constructor(el, opts) {
    this.el = el;
    this.opts = {
      state: 'idle',
      interactive: true,        // head follows the pointer
      sleepAfterMs: 120000,     // dozes off when nothing happens
      model: new URL('macbot.glb', HERE).href,
      poster: new URL('macbot-poster.webp', HERE).href,
      camera: 'portrait',       // 'portrait' (full body) | 'bust'
      ...opts,
    };
    this.state = this.opts.state;
    this.mode = 'pending';
    this.reduced = prefersReducedMotion();
    this._listeners = [];
  }

  async _init() {
    this.el.classList.add('macbot');
    this.el.setAttribute('role', 'img');
    this.el.setAttribute('aria-label', 'MacBot, the Mac Cleaner assistant');
    if (!webglAvailable()) return this._poster();
    try {
      await this._initGL();
      this.mode = 'webgl';
    } catch (err) {
      console.warn('MacBot: 3D unavailable, using poster', err);
      this._poster();
    }
    this.el.dataset.state = this.state;
  }

  _poster() {
    this.mode = 'poster';
    this.el.innerHTML = '';
    const img = document.createElement('img');
    img.src = this.opts.poster;
    img.alt = '';
    img.className = 'macbot-poster';
    img.decoding = 'async';
    this.el.appendChild(img);
  }

  async _initGL() {
    const gltf = await loadModel(this.opts.model);
    const model = gltf.scene.clone(true);   // each mount gets its own pose
    const renderer = new WebGLRenderer({ antialias: true, alpha: true, powerPreference: 'low-power' });
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    renderer.outputColorSpace = SRGBColorSpace;
    renderer.toneMapping = NeutralToneMapping;
    renderer.toneMappingExposure = 1.05;
    renderer.domElement.className = 'macbot-canvas';
    Object.assign(renderer.domElement.style, { width: '100%', height: '100%', display: 'block' });
    this.el.innerHTML = '';
    this.el.appendChild(renderer.domElement);

    const scene = new Scene();
    const pmrem = new PMREMGenerator(renderer);
    scene.environment = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
    scene.environmentIntensity = 0.55;
    pmrem.dispose();

    const key = new DirectionalLight(0xffffff, 2.1);
    key.position.set(-1.6, 2.4, 2.6);
    const rim = new DirectionalLight(new Color('#FFC67A'), 1.6);
    rim.position.set(1.8, 1.4, -2.2);
    const fill = new HemisphereLight(0xf4f6ff, 0x1f1f23, 0.7);
    scene.add(key, rim, fill);
    scene.add(model);

    // Per-instance materials so two robots on one page can wear different faces.
    const faceCanvas = document.createElement('canvas');
    faceCanvas.width = 384; faceCanvas.height = 256;
    const faceTex = new CanvasTexture(faceCanvas);
    faceTex.colorSpace = SRGBColorSpace;
    faceTex.flipY = false;          // glTF UV convention
    faceTex.anisotropy = 4;
    model.traverse((o) => {
      if (!o.isMesh) return;
      o.material = o.material.clone();
      const m = o.material;
      if (o.name === 'Visor') {
        m.emissiveMap = faceTex;
        m.emissive = new Color(0xffffff);
        m.emissiveIntensity = 1.5;
        m.roughness = 0.06;
        m.envMapIntensity = 0.35;     // keep reflections from washing out the face
      } else if (m.name === 'Amber') {
        // Brand amber #FF8A00: lit from within, no specular sheen.
        m.color = new Color('#2a1400');
        m.emissive = new Color('#FF8A00');
        m.emissiveIntensity = 1.0;       // >1 desaturates toward white under tone mapping
        m.roughness = 0.9;
        m.metalness = 0;
        m.envMapIntensity = 0;
      } else if (m.name === 'Glow') {
        m.emissiveIntensity = 2.0;
        m.envMapIntensity = 0;
      }
    });

    // Soft glow under the thruster and a contact shadow, as sprites (no
    // post-processing, so it stays cheap on integrated GPUs).
    const glow = new Sprite(new SpriteMaterial({
      map: radialSprite('rgba(255,170,60,0.9)', 'rgba(255,138,0,0)'),
      blending: AdditiveBlending, depthWrite: false, transparent: true,
    }));
    const shadow = new Mesh(new PlaneGeometry(1, 1), new MeshBasicMaterial({
      map: radialSprite('rgba(0,0,0,0.38)', 'rgba(0,0,0,0)'), transparent: true, depthWrite: false,
      blending: NormalBlending,
    }));
    shadow.rotation.x = -Math.PI / 2;
    scene.add(glow, shadow);

    // Frame the rest pose.
    const box = new Box3().setFromObject(model);
    const size = box.getSize(new Vector3());
    const centre = box.getCenter(new Vector3());
    const camera = new PerspectiveCamera(24, 1, 0.05, 50);
    const bust = this.opts.camera === 'bust';
    const target = bust ? new Vector3(centre.x, box.max.y - size.y * 0.33, centre.z) : centre.clone();
    const span = bust ? size.y * 0.62 : size.y * 1.12;
    const dist = span / (2 * Math.tan(MathUtils.degToRad(camera.fov / 2)));
    camera.position.set(target.x, target.y + size.y * 0.06, target.z + dist);
    camera.lookAt(target);
    shadow.position.set(centre.x, box.min.y - size.y * 0.02, centre.z);
    shadow.scale.setScalar(size.x * 0.9);

    const mixer = new AnimationMixer(model);
    const actions = {};
    for (const clip of gltf.animations) actions[clip.name] = mixer.clipAction(clip, model);
    mixer.addEventListener('finished', () => this._onceFinished());

    const nodes = {};
    model.traverse((o) => { nodes[o.name] = o; });

    Object.assign(this, { renderer, scene, camera, model, mixer, actions, nodes, glow, shadow, faceCanvas, faceTex, box, size });
    this.clock = new Clock();
    this.t = 0;
    this.look = { x: 0, y: 0, tx: 0, ty: 0 };
    this.face = STATES[this.state]?.face || 'happy';
    this.lastActivity = performance.now();

    this._resize();
    const ro = new ResizeObserver(() => this._resize());
    ro.observe(this.el);
    this._listeners.push(() => ro.disconnect());

    if (this.opts.interactive) {
      const onMove = (e) => {
        const r = this.el.getBoundingClientRect();
        this.look.tx = MathUtils.clamp((e.clientX - (r.left + r.width / 2)) / (window.innerWidth / 2), -1, 1);
        this.look.ty = MathUtils.clamp((e.clientY - (r.top + r.height * 0.3)) / (window.innerHeight / 2), -1, 1);
        this.poke();
      };
      window.addEventListener('pointermove', onMove, { passive: true });
      this._listeners.push(() => window.removeEventListener('pointermove', onMove));
    }

    // Only render while visible.
    this.visible = true;
    const io = new IntersectionObserver(([e]) => { this.visible = e.isIntersecting; this._kick(); });
    io.observe(this.el);
    this._listeners.push(() => io.disconnect());
    const onVis = () => this._kick();
    document.addEventListener('visibilitychange', onVis);
    this._listeners.push(() => document.removeEventListener('visibilitychange', onVis));
    const mq = typeof matchMedia === 'function' ? matchMedia('(prefers-reduced-motion: reduce)') : null;
    if (mq) {
      const onMq = () => { this.reduced = mq.matches; this._kick(); };
      mq.addEventListener?.('change', onMq);
      this._listeners.push(() => mq.removeEventListener?.('change', onMq));
    }

    this._play(STATES[this.state] || STATES.idle, true);
    this._kick();
  }

  // ─── public API ──────────────────────────────────────────────────
  /** Persistent state (scanning, idle, awaiting …). */
  setState(name) {
    const st = STATES[name];
    if (!st) return;
    this.poke();
    if (st.once) return this.react(name);
    this.state = name;
    this.el.dataset.state = name;
    if (this.mode === 'webgl') this._play(st);
  }

  /** One-shot reaction; returns to the current persistent state. */
  react(name) {
    const st = STATES[name];
    if (!st) return;
    this.poke();
    this.el.dataset.reaction = name;
    if (this.mode !== 'webgl') return;
    this._play({ ...st, once: true });
  }

  /** Map an app event (see EVENT_MAP) to a state or reaction. */
  event(evt) {
    const name = EVENT_MAP[evt];
    if (name) this.setState(name);
  }

  /** Override just the face, keeping the current motion. */
  setExpression(face) {
    if (EXPRESSIONS.includes(face)) { this.face = face; this._kick(); }
  }

  /** Mark user activity (wakes the robot if it dozed off). */
  poke() {
    this.lastActivity = performance.now();
    if (this.dozing) {
      this.dozing = false;
      if (this.mode === 'webgl') this._play(STATES[this.state] || STATES.idle);
    }
  }

  dispose() {
    this.disposed = true;
    cancelAnimationFrame(this.raf);
    this._listeners.forEach((f) => f());
    if (this.renderer) {
      this.renderer.dispose();
      this.faceTex.dispose();
      this.renderer.domElement.remove();
    }
  }

  // ─── internals ───────────────────────────────────────────────────
  _play(st, immediate = false) {
    const next = this.actions[st.clip];
    this.face = st.face;
    this.once = !!st.once;
    if (!next) return this._kick();
    next.reset();
    next.setLoop(st.once ? LoopOnce : LoopRepeat, Infinity);
    next.clampWhenFinished = !!st.once;
    if (this.current && this.current !== next) {
      next.crossFadeFrom(this.current, immediate ? 0 : 0.35, false);
    }
    next.play();
    this.current = next;
    this._kick();
  }

  _onceFinished() {
    if (!this.once) return;
    delete this.el.dataset.reaction;
    this._play(STATES[this.state] || STATES.idle);
  }

  _resize() {
    if (!this.renderer) return;
    const w = Math.max(1, this.el.clientWidth), h = Math.max(1, this.el.clientHeight);
    this.renderer.setSize(w, h, false);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    this._kick();
  }

  _kick() {
    if (this.disposed || this.mode !== 'webgl') return;
    if (!this.raf) this.raf = requestAnimationFrame(() => this._frame());
  }

  _frame() {
    this.raf = 0;
    if (this.disposed) return;
    const dt = Math.min(this.clock.getDelta(), 0.1);
    const running = this.visible && document.visibilityState !== 'hidden';
    if (!running) return;

    // Reduced motion: hold the first frame of each pose, no blink/float.
    const animate = !this.reduced;
    if (animate) {
      this.t += dt;
      this.mixer.update(dt);
    } else {
      this.mixer.update(0);
    }

    if (animate && this.state === 'idle' && !this.dozing &&
        performance.now() - this.lastActivity > this.opts.sleepAfterMs) {
      this.dozing = true;
      this._play(STATES.sleeping);
    }

    // Gaze follows the pointer, layered on top of the clip pose.
    this.look.x += (this.look.tx - this.look.x) * Math.min(1, dt * 4);
    this.look.y += (this.look.ty - this.look.y) * Math.min(1, dt * 4);
    const head = this.nodes.Head;
    if (head && this.opts.interactive && !this.dozing && animate) {
      head.rotation.y += this.look.x * 0.32;
      head.rotation.x += this.look.y * 0.16;
    }

    // Visor face.
    const ctx = this.faceCanvas.getContext('2d');
    drawFace(ctx, this.faceCanvas.width, this.faceCanvas.height, this.face, this.t,
      animate ? { look: { x: this.look.x, y: this.look.y } } : { blink: 0 });
    this.faceTex.needsUpdate = true;

    // Thruster glow follows the flame; shadow tightens as the bot rises.
    const flame = this.nodes.Flame;
    if (flame) {
      const p = new Vector3();
      flame.getWorldPosition(p);
      const k = flame.scale.y;
      this.glow.position.set(p.x, p.y - this.size.y * 0.04 * k, p.z + 0.02);
      this.glow.scale.setScalar(this.size.y * (0.22 + 0.08 * k) * (animate ? 1 + 0.05 * Math.sin(this.t * 18) : 1));
      const lift = p.y - this.box.min.y;
      this.shadow.material.opacity = MathUtils.clamp(1.15 - lift * 1.5, 0.35, 1);
    }

    this.renderer.render(this.scene, this.camera);
    if (animate) this._kick();
  }
}

/** Mount every `[data-macbot]` element on the page. */
export async function mountAll(root = document) {
  const els = [...root.querySelectorAll('[data-macbot]')];
  return Promise.all(els.map((el) => MacBot.mount(el, {
    state: el.dataset.macbot || 'idle',
    camera: el.dataset.camera || 'portrait',
    interactive: el.dataset.interactive !== 'false',
  })));
}

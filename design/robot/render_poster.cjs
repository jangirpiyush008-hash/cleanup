// Captures the live three.js robot as a transparent PNG fallback.
// Needs the repo root served on :8765 (python3 -m http.server 8765).
const { chromium } = require('playwright');
const path = require('path');
(async () => {
  const b = await chromium.launch({ args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'] });
  const p = await b.newPage({ viewport: { width: 360, height: 440 }, deviceScaleFactor: 2 });
  await p.goto('http://127.0.0.1:8765/design/robot/poster.html');
  await p.waitForFunction(() => window.READY === 'webgl', null, { timeout: 60000 });
  await p.locator('#b').screenshot({ path: path.join(__dirname, '../../brand/robot/macbot-poster.png'), omitBackground: true });
  await b.close();
})();

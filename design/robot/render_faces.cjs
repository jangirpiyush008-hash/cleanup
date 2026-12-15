// Renders every visor expression from brand/robot/faces.js to PNG
// (768x512). Used for the GLB's default face texture and as documentation.
// Run: node design/robot/render_faces.cjs
const { chromium } = require('playwright');
const fs = require('fs');
const path = require('path');
(async () => {
  const src = fs.readFileSync(path.join(__dirname, '../../brand/robot/faces.js'), 'utf8').replace(/^export /gm, '');
  const out = path.join(__dirname, 'textures');
  const browser = await chromium.launch();
  const page = await browser.newPage();
  await page.setContent(`<canvas id=c width=768 height=512></canvas><script>${src}; window.EXPR = EXPRESSIONS; window.drawFace = drawFace;</script>`);
  const exprs = await page.evaluate(() => window.EXPR);
  for (const e of exprs) {
    const data = await page.evaluate((e) => {
      const c = document.getElementById('c'); const ctx = c.getContext('2d');
      ctx.clearRect(0, 0, 768, 512);
      drawFace(ctx, 768, 512, e, 0.6, { blink: 0 });
      return c.toDataURL('image/png');
    }, e);
    fs.writeFileSync(path.join(out, `face-${e}.png`), Buffer.from(data.split(',')[1], 'base64'));
  }
  // Contact sheet
  await page.setContent(`<body style="margin:0;background:#111;display:grid;grid-template-columns:repeat(5,256px);gap:8px;padding:8px;font:12px sans-serif;color:#ccc">${exprs.map(e => `<div><img src="data:image/png;base64,${fs.readFileSync(path.join(out, `face-${e}.png`)).toString('base64')}" width=256><div>${e}</div></div>`).join('')}</body>`);
  await page.setViewportSize({ width: 1340, height: 420 });
  await page.screenshot({ path: path.join(__dirname, 'previews-faces.png') });
  await browser.close();
  console.log('rendered', exprs.length);
})();

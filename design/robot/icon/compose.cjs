// node design/robot/icon/compose.cjs <out.png> [amber|charcoal] [flat]
const { chromium } = require('playwright');
const path = require('path');
(async () => {
  const [out, bg = 'amber', flat] = process.argv.slice(2);
  const b = await chromium.launch();
  const p = await b.newPage({ viewport: { width: 1024, height: 1024 }, deviceScaleFactor: 1 });
  await p.goto('file://' + path.join(__dirname, 'compose.html') + `?bg=${bg}&flat=${flat ? 1 : 0}`);
  await p.waitForFunction(() => window.READY && [...document.images].every((i) => i.complete));
  await p.waitForTimeout(300);
  await p.locator('#i').screenshot({ path: out, omitBackground: true });
  await b.close();
})();

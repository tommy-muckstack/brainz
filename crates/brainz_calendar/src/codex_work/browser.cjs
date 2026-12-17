// Run in a disposable profile, with no model-supplied JavaScript or selectors.
const { chromium } = require(process.argv[1]);
const { url, steps } = JSON.parse(require('node:fs').readFileSync(0, 'utf8'));
(async () => {
  const browser = await chromium.launch({headless: true, channel: 'chrome', chromiumSandbox: true});
  try {
    const origin = new URL(url).origin;
    const context = await browser.newContext({serviceWorkers: 'block', acceptDownloads: false});
    await context.route('**/*', async route => {
      const target = new URL(route.request().url());
      if (target.origin !== origin) return route.abort();
      // Chromium can follow a redirect without invoking the route handler again.
      try {
        const response = await route.fetch({maxRedirects: 0, timeout: 10000});
        if (response.status() >= 300 && response.status() < 400) return route.abort();
        return route.fulfill({response});
      } catch {
        return route.abort();
      }
    });
    await context.routeWebSocket('**/*', socket => socket.close());
    const page = await context.newPage();
    page.setDefaultTimeout(4500);
    const response = await page.goto(url, {waitUntil: 'domcontentloaded', timeout: 15000});
    if (!response?.ok()) throw new Error('Page unavailable');
    let completed = 0;
    for (const step of steps) {
      try {
        const element = page.getByText(step.click ?? step.expect, {exact:true});
        if (step.click) await element.click();
        else await element.waitFor({state:'visible'});
        completed++;
      } catch { break; }
    }
    process.stdout.write(JSON.stringify({completed,passed: completed === steps.length}));
  } finally {
    await browser.close();
  }
})().catch(() => { process.exitCode = 1; });

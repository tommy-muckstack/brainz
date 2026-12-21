// Run from the repository root after script/brainz-whiteboard-build.
const { chromium } = require('../../whiteboard/brainz/node_modules/playwright');
const assert = require('node:assert/strict');
const path = require('node:path');
async function test(browser) {
  const page = await browser.newPage({ viewport: { width: 1100, height: 700 }, reducedMotion: 'reduce' });
  page.setDefaultTimeout(3500);
  const errors = [];
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(m.text());
  });
  page.on('pageerror', (e) => {
    errors.push(e.message);
    console.error(e);
  });
  await page.route('**/*', (route) => {
    const name = new URL(route.request().url()).pathname.slice(1);
    if (!['paper.html', 'paper.js', 'paper-font.ttf'].includes(name)) return route.abort();
    return route.fulfill({ path: path.resolve('whiteboard/brainz/dist', name) });
  });
  await page.addInitScript(() => {
    window.messages = [];
    window.send = (detail) => dispatchEvent(new CustomEvent('brainz', { detail }));
    window.ipc = {
      postMessage(data) {
        const m = JSON.parse(data);
        messages.push(m);
        if (m.type === 'ready')
          send({
            type: 'load',
            boardId: 'test',
            document: JSON.parse(localStorage.getItem('board')),
            baseHash: localStorage.getItem('hash'),
            agentEnabled: true,
          });
        if (m.type === 'save') {
          if (m.baseHash !== localStorage.getItem('hash')) throw Error('Stale base hash');
          localStorage.setItem('board', JSON.stringify(m.document));
          const baseHash = 'saved-' + m.revision;
          localStorage.setItem('hash', baseHash);
          setTimeout(() => send({ type: 'saved', revision: m.revision, baseHash }), 5);
        }
      },
    };
  });
  await page.goto('http://paper.test/paper.html');
  const boxes = page.locator('.box'),
    lines = page.locator('.hit');
  const key = (k) => page.keyboard.press(k),
    click = (s) => page.locator(s).click();
  const saved = async () => {
    await page.waitForTimeout(270);
    return page.evaluate(() => JSON.parse(localStorage.board));
  };
  const drag = async (x, y, x1, y1) => {
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x1, y1, { steps: 8 });
    await page.mouse.up();
  };
  const center = async (locator) => {
    const r = await locator.boundingBox();
    return [r.x + r.width / 2, r.y + r.height / 2];
  };
  const send = (m) => page.evaluate((m) => send(m), m);
  const type = async (t) => {
    await page.keyboard.insertText(t);
    await key('Escape');
  };
  await page.mouse.dblclick(240, 350);
  await type('Start');
  assert.equal(await boxes.count(), 1);
  assert.equal(await boxes.locator('.rh').count(), 8);
  await click('#colorbtn');
  await click('button[title=lime]');
  await click('#add');
  await type('Review');
  await click('#colorbtn');
  await click('button[title=blue]');
  const initial = await saved();
  assert.deepEqual(
    initial.boxes.map((b) => b.c),
    [3, 4],
  );
  assert.equal(initial.boxes[0].text, 'Start');
  await boxes.first().click();
  await drag(...(await center(boxes.first().locator('.dt.r'))), ...(await center(boxes.last())));
  assert.equal(await lines.count(), 1);
  await click('#arrow');
  assert.equal((await saved()).lines[0].arrow, false);
  await click('#arrow');
  await boxes.last().click();
  await drag(...(await center(boxes.last().locator('.dt.r'))), 864, 350);
  await type('Ship');
  await click('#colorbtn');
  await click('button[title=gold]');
  assert.equal(await boxes.count(), 3);
  assert.equal(await lines.count(), 2);
  await page.locator('#title').fill('Launch flow');
  await key('Enter');
  await page.mouse.click(950, 540);
  assert.equal((await saved()).title, 'Launch flow');
  const [cx, cy] = await center(boxes.nth(1));
  const [left, row] = await center(boxes.first()),
    [right] = await center(boxes.last());
  const countSaves = () => page.evaluate(() => messages.filter((m) => m.type === 'save').length);
  const before = await countSaves();
  await page.mouse.move(cx, cy);
  await page.mouse.down();
  await page.mouse.move((left + right) / 2, row, { steps: 6 });
  assert.equal(await page.locator('#svg text').count(), 2);
  assert.ok((await page.locator('#svg path[stroke-dasharray="2 5"]').count()) > 0);
  await page.waitForTimeout(250);
  assert.equal(await countSaves(), before);
  await page.mouse.up();
  await page.mouse.click(960, 550);
  await page.screenshot({ path: 'target/paper-preview.png' });
  await drag(50, 170, 1040, 480);
  assert.equal(await page.locator('.msel').count(), 3);
  await click('#colorbtn');
  await page.locator('#sw input').evaluate((e) => {
    e.value = '#ab00ef';
    e.dispatchEvent(new Event('input'));
  });
  await key('Escape');
  assert.ok((await saved()).boxes.every((b) => b.fc === '#AB00EF'));
  await key('Control+z');
  await key('Control+c');
  await page.evaluate(() => {
    window.dispatchEvent(new Event('blur'));
    const data = new DataTransfer();
    data.setData('text/plain', 'unrelated');
    document.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true }));
  });
  assert.equal(await boxes.count(), 6);
  assert.equal(await lines.count(), 4);
  await key('Backspace');
  assert.equal(await boxes.count(), 3);
  await key('Control+z');
  assert.equal(await boxes.count(), 6);
  await key('Control+Shift+z');
  assert.equal(await boxes.count(), 3);
  await boxes.first().click({ button: 'right' });
  await page.getByText('Bring to front').click();
  assert.equal(await boxes.last().textContent(), 'Start');
  await key('Control+z');
  assert.equal(await boxes.first().textContent(), 'Start');
  await boxes.first().click();
  const [x, y] = await center(boxes.first().locator('.rh.se'));
  await drag(x, y, x + 32, y + 24);
  assert.equal((await saved()).boxes[0].w, 200);
  await page.mouse.dblclick(240, 350);
  await key('Control+a');
  await page.keyboard.insertText(
    'A much longer text to check how the font shrinks when the content is too long for the box and must wrap onto more than two lines.',
  );
  assert.ok((await saved()).boxes[0].text.startsWith('A much longer'));
  assert.ok(
    await boxes
      .first()
      .locator('.txt')
      .evaluate((e) => parseFloat(e.style.fontSize) < 17),
  );
  await key('Escape');
  await page.evaluate(async () => {
    const c = document.createElement('canvas');
    c.width = 48;
    c.height = 40;
    const blob = await new Promise((r) => c.toBlob(r));
    const data = new DataTransfer();
    data.items.add(new File([blob], 'image.png', { type: 'image/png' }));
    document.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true }));
  });
  await page.waitForSelector('.pic img');
  await click('#zin');
  await page.mouse.move(800, 550);
  await page.mouse.wheel(44, 70);
  const d = await saved();
  assert.equal(d.view.z, 1.2);
  assert.ok(d.boxes.at(-1).img.startsWith('data:image/png;base64,'));
  await page.reload();
  await page.waitForSelector('.pic img');
  assert.deepEqual(await saved(), d);
  assert.equal(await boxes.count(), 4);
  assert.equal(await lines.count(), 2);
  const ops = [
    { op: 'create', at: [40, 40], ref: 'one', text: 'One' },
    { op: 'create', at: [340, 40], ref: 'two', text: 'Two' },
    { op: 'connect', from: '$one', to: '$two' },
  ];
  await send({ type: 'ops', batch: { batchId: 'sample', ops, actor: 'agent:test' } });
  assert.equal(await boxes.count(), 4);
  await click('#apply');
  assert.equal((await saved()).boxes.length, 6);
  assert.ok(await page.evaluate(() => messages.some((m) => m.result?.status === 'applied')));
  await send({ type: 'canvasRequest', requestId: 'read', request: { kind: 'read' } });
  await send({ type: 'canvasRequest', requestId: 'shot', request: { kind: 'screenshot' } });
  await page.waitForFunction(() => messages.some((m) => m.result?.png));
  assert.equal(
    await page.evaluate(() => messages.find((m) => m.requestId === 'read').result.context.objects.length),
    6,
  );
  await send({ type: 'ops', batch: { batchId: 'bad', ops: [...ops, { op: 'delete', ids: ['missing'] }] } });
  assert.equal(await boxes.count(), 6);
  assert.ok(await page.evaluate(() => messages.some((m) => m.result?.status === 'rejected')));
  await send({ type: 'ops', batch: { batchId: 'discard', ops } });
  await click('#discard');
  assert.equal(await boxes.count(), 6);
  const id = d.boxes[0].id;
  await send({
    type: 'ops',
    batch: {
      batchId: 'edit',
      ops: [
        { op: 'update', id, set: { text: 'Edited', x: 15, color: 'teal' } },
        { op: 'layout', ids: [id] },
        { op: 'delete', ids: [d.boxes[1].id] },
      ],
    },
  });
  await click('#apply');
  const edit = await saved();
  assert.equal(edit.boxes[0].x, 16);
  assert.equal(edit.boxes[0].c, 11);
  assert.equal(edit.lines.length, 1);
  await send({ type: 'focus', target: { object: id } });
  assert.equal(await page.locator('.sel').textContent(), 'Edited');
  await send({ type: 'external', baseHash: 'external', document: d });
  assert.ok(await page.evaluate(() => messages.some((m) => m.type === 'recover')));
  assert.deepEqual(errors, []);
  console.log('Paper Canvas interaction, storage, clipboard, screenshot and approval checks passed');
}
(async () => {
  const browser = await chromium.launch({ executablePath: process.env.BRAINZ_TEST_BROWSER });
  try {
    await test(browser);
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});

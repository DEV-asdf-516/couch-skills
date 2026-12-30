import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { chromium } from 'playwright-core';
import { loadRules } from './rules.mjs';

const VIEWPORTS = [320, 390, 1440];

function inspect({ size, maxWidth }) {
  const failures = [];
  const fail = (ruleId, message) => failures.push({ ruleId, message });
  const px = (value) => Number.parseFloat(value);
  const rgb = (color) => (color.match(/[\d.]+/g) ?? []).map(Number);
  const luminance = ([r, g, b]) => {
    const channel = (v) => {
      const c = v / 255;
      return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
    };
    return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
  };
  const background = (element) => {
    for (let node = element; node; node = node.parentElement) {
      const [r, g, b, a = 1] = rgb(getComputedStyle(node).backgroundColor);
      if (a > 0) return [r, g, b];
    }
    return [255, 255, 255];
  };
  const contrast = (a, b) => {
    const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
  };
  const describe = (element) => `${element.tagName.toLowerCase()} "${(element.textContent ?? '').trim().slice(0, 24)}"`;

  const root = document.documentElement;
  if (root.scrollWidth > window.innerWidth) fail('DESIGN-003', `page is ${root.scrollWidth}px wide in a ${window.innerWidth}px viewport`);
  for (const element of document.body.querySelectorAll('*')) {
    const style = getComputedStyle(element);
    if (/hidden|clip/.test(style.overflowX + style.overflowY) && (element.scrollWidth > element.clientWidth || element.scrollHeight > element.clientHeight)) {
      fail('DESIGN-003', `text clipped in ${describe(element)}`);
    }
  }

  for (const svg of document.querySelectorAll('svg')) {
    const box = svg.getBoundingClientRect();
    const labels = [...svg.querySelectorAll('text')].map((t) => ({ t, r: t.getBoundingClientRect() }));
    labels.forEach(({ t, r }, i) => {
      if (r.left < box.left - 0.5 || r.right > box.right + 0.5 || r.top < box.top - 0.5 || r.bottom > box.bottom + 0.5) fail('CHART-001', `chart label "${t.textContent}" leaves its SVG`);
      for (const other of labels.slice(i + 1)) {
        const o = other.r;
        if (r.left < o.right && o.left < r.right && r.top < o.bottom && o.top < r.bottom) fail('CHART-001', `chart labels "${t.textContent}" and "${other.t.textContent}" overlap`);
      }
    });
  }

  const faces = [...document.fonts].filter((f) => f.family.replace(/["']/g, '') === 'Noto Sans KR');
  if (!faces.some((f) => f.status === 'loaded') || faces.some((f) => f.status === 'error')) fail('DESIGN-001', 'embedded Noto Sans KR font is not loaded');
  if (!/^["']?Noto Sans KR/.test(getComputedStyle(document.body).fontFamily)) fail('DESIGN-001', 'body text does not use Noto Sans KR');

  const width = document.body.getBoundingClientRect().width;
  if (width > px(maxWidth)) fail('DESIGN-002', `body is ${width}px wide, above ${maxWidth}`);

  const sizes = [['body', size.body], ['h1', size.h1], ['h2', size.h2], ['h3', size.h3], ['.meta', size.meta], ['strong', size.key]];
  for (const [selector, expected] of sizes) {
    for (const element of document.querySelectorAll(selector)) {
      const actual = getComputedStyle(element).fontSize;
      if (px(actual) !== px(expected)) fail('DESIGN-006', `${describe(element)} is ${actual}, token ${expected}`);
    }
  }

  for (const strong of document.querySelectorAll('main strong')) {
    if (Number(getComputedStyle(strong).fontWeight) < 700) fail('DESIGN-005', `key metric ${describe(strong)} is not bold`);
  }

  for (const dl of document.querySelectorAll('dl')) {
    const s = getComputedStyle(dl);
    if (!(px(s.borderTopWidth) > 0 && px(s.borderLeftWidth) > 0)) fail('DESIGN-007', 'definition list has no outer row and column borders');
    for (const cell of dl.querySelectorAll(':scope > dt, :scope > dd')) {
      const c = getComputedStyle(cell);
      const bottom = cell.tagName === 'DD' ? px(c.borderBottomWidth) > 0 : true;
      if (!(px(c.borderRightWidth) > 0 && bottom)) fail('DESIGN-007', `${describe(cell)} has no row or column border`);
    }
  }

  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const seen = new Set();
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const element = node.parentElement;
    if (!node.textContent.trim() || seen.has(element) || !element.getClientRects().length) continue;
    seen.add(element);
    const style = getComputedStyle(element);
    const inSvg = element.closest('svg');
    const ink = rgb(inSvg ? style.fill : style.color);
    const large = px(style.fontSize) >= 24 || (px(style.fontSize) >= 18.66 && Number(style.fontWeight) >= 700);
    const ratio = contrast(ink, background(inSvg ?? element));
    if (ratio < (large ? 3 : 4.5)) fail('DESIGN-004', `${describe(element)} contrast ${ratio.toFixed(2)} is below WCAG AA`);
  }
  return failures;
}

export async function renderCheck(htmlPath, { themes, source }) {
  const { profile } = await loadRules();
  const items = [];
  let browser;
  try {
    browser = await chromium.launch();
    const version = browser.version();
    const page = await browser.newPage();
    await page.route('**/*', (route) => (route.request().url().startsWith('file:') ? route.continue() : route.abort()));
    for (const theme of themes) {
      for (const viewport of VIEWPORTS) {
        await page.setViewportSize({ width: viewport, height: 800 });
        if (source === undefined) await page.goto(pathToFileURL(resolve(htmlPath)).href);
        else await page.setContent(source);
        await page.evaluate((value) => document.documentElement.setAttribute('data-theme', value), theme);
        await page.evaluate(() => document.fonts.ready.then(() => true));
        const failures = await page.evaluate(inspect, { size: profile.tokens.size, maxWidth: profile.tokens.space.maxWidth });
        for (const failure of failures) items.push({ ...failure, theme, viewport });
      }
    }
    return { status: items.length ? 'FAIL' : 'PASS', items, browser: { name: 'chromium-headless-shell', version, viewports: VIEWPORTS, themes } };
  } catch (error) {
    return { status: 'INCOMPLETE', items: [{ ruleId: 'INPUT', message: `render check incomplete: ${error.message.split('\n')[0]}` }], browser: null };
  } finally {
    await browser?.close();
  }
}

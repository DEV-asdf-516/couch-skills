import { createRequire } from 'node:module';
import { chromium } from 'playwright-core';
import { diagramsOf } from './diagram.mjs';

const require = createRequire(import.meta.url);
const BUNDLE = require.resolve('mermaid/dist/mermaid.min.js');
const THEMES = { light: 'neutral', dark: 'dark' };
const FONT = '"Noto Sans KR", "Apple SD Gothic Neo", "Malgun Gothic", sans-serif';

export const mermaidDiagrams = (report) => diagramsOf(report).filter((d) => d.kind === 'mermaid');

async function draw({ id, source, theme, font }) {
  const engine = globalThis.mermaid;
  engine.initialize({ startOnLoad: false, theme, securityLevel: 'strict', fontFamily: font, htmlLabels: false, flowchart: { htmlLabels: false }, deterministicIds: true, deterministicIDSeed: id });
  const { svg } = await engine.render(`${id}-${theme}`, source);
  const doc = new DOMParser().parseFromString(svg, 'image/svg+xml');
  const root = doc.documentElement;
  const [, , width, height] = (root.getAttribute('viewBox') ?? '').split(/[\s,]+/).map(Number);
  if (width > 0 && height > 0) {
    root.setAttribute('width', String(Math.ceil(width)));
    root.setAttribute('height', String(Math.ceil(height)));
    root.style.removeProperty('max-width');
    root.style.removeProperty('width');
    root.style.removeProperty('height');
  }
  root.setAttribute('xmlns', 'http://www.w3.org/2000/svg');
  return new XMLSerializer().serializeToString(doc);
}

export async function renderMermaid(report) {
  const diagrams = mermaidDiagrams(report);
  const rendered = new Map();
  if (!diagrams.length) return { rendered, problems: [] };
  const problems = [];
  let browser;
  try {
    browser = await chromium.launch();
    const page = await browser.newPage();
    await page.route('**/*', (route) => route.abort());
    await page.setContent('<!DOCTYPE html><html><body></body></html>');
    await page.addScriptTag({ path: BUNDLE });
    for (const diagram of diagrams) {
      const index = diagramsOf(report).indexOf(diagram);
      try {
        const svgs = {};
        for (const [name, theme] of Object.entries(THEMES)) svgs[name] = await page.evaluate(draw, { id: diagram.id, source: diagram.source, theme, font: FONT });
        rendered.set(diagram.id, svgs);
      } catch (error) {
        problems.push({ pointer: `/diagrams/${index}/source`, message: `mermaid diagram ${diagram.id} does not render: ${error.message.split('\n')[0].replace(/^page\.evaluate: /, '')}`, field: 'source' });
      }
    }
    return { rendered, problems };
  } catch (error) {
    return { rendered, problems: [{ pointer: '/diagrams', message: `mermaid render incomplete: ${error.message.split('\n')[0]}`, field: 'diagrams' }] };
  } finally {
    await browser?.close();
  }
}

export const svgDataUri = (svg) => `data:image/svg+xml;base64,${Buffer.from(svg, 'utf8').toString('base64')}`;

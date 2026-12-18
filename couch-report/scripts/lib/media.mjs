import { readFileSync, statSync } from 'node:fs';
import { dirname, extname, resolve } from 'node:path';
import { renderMermaid } from './mermaid.mjs';

const MAX_IMAGE_BYTES = 5 * 1024 * 1024;
const MIME = { '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.gif': 'image/gif', '.webp': 'image/webp', '.svg': 'image/svg+xml' };

export const imagesOf = (report) => report.images ?? [];

export function loadImages(report, reportPath) {
  const images = new Map();
  const problems = [];
  imagesOf(report).forEach((image, i) => {
    const file = resolve(dirname(reportPath), image.file);
    const pointer = `/images/${i}/file`;
    let size;
    try {
      size = statSync(file).size;
    } catch {
      problems.push({ pointer, message: `image ${image.id} file ${image.file} not found next to report.json`, field: 'file' });
      return;
    }
    if (size > MAX_IMAGE_BYTES) {
      problems.push({ pointer, message: `image ${image.id} is ${size} bytes, above ${MAX_IMAGE_BYTES}; shrink or crop it`, field: 'file' });
      return;
    }
    const mime = MIME[extname(file).toLowerCase()];
    images.set(image.id, { file, uri: `data:${mime};base64,${readFileSync(file).toString('base64')}` });
  });
  return { images, problems };
}

export async function loadMedia(report, reportPath) {
  const { images, problems } = loadImages(report, reportPath);
  const mermaid = await renderMermaid(report);
  return { images, mermaid: mermaid.rendered, problems: [...problems, ...mermaid.problems] };
}

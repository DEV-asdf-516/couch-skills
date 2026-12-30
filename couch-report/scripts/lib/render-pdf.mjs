import { chromium } from 'playwright-core';

// Chromium writes the print time into the first metadata object. Blank only
// those two entries, preserving the byte offsets in the cross-reference table.
function withoutPrintTime(bytes) {
  const end = bytes.indexOf('\nendobj');
  if (end < 0 || !bytes.subarray(0, 5).equals(Buffer.from('%PDF-'))) throw new Error('Chromium returned an invalid PDF');
  const info = bytes.toString('latin1', 0, end);
  const stamp = /\/(?:CreationDate|ModDate) \(D:\d{14}(?:Z|[+-]\d\d'\d\d')?\)/g;
  for (const match of info.matchAll(stamp)) bytes.fill(0x20, match.index, match.index + match[0].length);
  return bytes;
}

// Only pass the fixed, self-contained renderer output here, never user HTML.
export async function printPdf(html) {
  const browser = await chromium.launch();
  try {
    // A4 minus 14 mm on each side, at 96 CSS pixels per inch.
    const viewport = { width: 688, height: 1016 };
    const page = await browser.newPage({ viewport, javaScriptEnabled: false });
    await page.route('**/*', route => route.abort());
    await page.emulateMedia({ media: 'print', colorScheme: 'light' });
    await page.setContent(html);
    const problem = await page.evaluate(async () => {
      document.documentElement.setAttribute('data-theme', 'light');
      await document.fonts.ready;
      if ([...document.fonts].some(face => face.status === 'error')) return 'a print font did not load';
      for (const img of document.images) {
        if (!img.naturalWidth) return 'an image did not load';
      }
      if (document.documentElement.scrollWidth > innerWidth) return 'content exceeds the A4 page width';
      return null;
    });
    if (problem) throw new Error(problem);
    const margin = { top: '14mm', bottom: '14mm', left: '14mm', right: '14mm' };
    return withoutPrintTime(await page.pdf({ format: 'A4', margin, printBackground: true, tagged: true, outline: true }));
  } finally {
    await browser.close();
  }
}

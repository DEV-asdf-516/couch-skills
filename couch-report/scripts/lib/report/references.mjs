import { diagramsOf } from '../diagram.mjs';
import { parseSentence, sentenceFields } from './sentences.mjs';

const TOKEN_TARGET = { metric: 'metric', calculation: 'calculation', entity: 'entity', link: 'source', quote: 'quote' };

const COLLECTIONS = [
  ['sources', 'source'],
  ['entities', 'entity'],
  ['metrics', 'metric'],
  ['calculations', 'calculation'],
  ['findings', 'finding'],
  ['actions', 'action'],
  ['tables', 'table'],
  ['charts', 'chart'],
  ['quotes', 'quote'],
  ['directives', 'directive'],
];

export function referenceGraph(report) {
  const ids = new Map();
  const duplicates = [];
  const refs = [];
  const declare = (id, kind, pointer) => {
    const first = ids.get(id);
    if (!first) return ids.set(id, { kind, pointer, kinds: [kind] });
    duplicates.push({ id, pointer, first });
    first.kinds.push(kind);
  };
  const ref = (pointer, id, kinds) => {
    if (id !== undefined) refs.push({ pointer, id, kinds });
  };
  const refList = (pointer, list, kinds) => (list ?? []).forEach((id, i) => ref(`${pointer}/${i}`, id, kinds));

  for (const [collection, kind] of COLLECTIONS) {
    report[collection].forEach((item, i) => declare(item.id, kind, `/${collection}/${i}`));
  }
  diagramsOf(report).forEach((d, i) => declare(d.id, 'diagram', `/diagrams/${i}`));
  (report.images ?? []).forEach((img, i) => declare(img.id, 'image', `/images/${i}`));
  report.sections.forEach((s, i) => {
    declare(s.id, 'section', `/sections/${i}`);
    s.subsections.forEach((sub, j) => {
      const p = `/sections/${i}/subsections/${j}`;
      declare(sub.id, 'subsection', p);
      refList(`${p}/findingRefs`, sub.findingRefs, ['finding']);
      ref(`${p}/actionRef`, sub.actionRef, ['action']);
      refList(`${p}/tableRefs`, sub.tableRefs, ['table']);
      refList(`${p}/chartRefs`, sub.chartRefs, ['chart']);
      refList(`${p}/diagramRefs`, sub.diagramRefs, ['diagram']);
      refList(`${p}/imageRefs`, sub.imageRefs, ['image']);
    });
  });

  report.entities.forEach((e, i) => ref(`/entities/${i}/sourceRef`, e.sourceRef, ['source']));
  const partOf = new Map();
  report.metrics.forEach((m, i) => {
    ref(`/metrics/${i}/subject`, m.subject, ['entity']);
    ref(`/metrics/${i}/sourceRef`, m.sourceRef, ['source']);
    ref(`/metrics/${i}/partOf`, m.partOf, ['metric']);
    if (m.partOf !== undefined) partOf.set(m.id, { to: [m.partOf], pointer: `/metrics/${i}/partOf` });
  });
  const calcDeps = new Map();
  report.calculations.forEach((c, i) => {
    const deps = [];
    const walk = (node, pointer) => {
      for (const key of ['inputs', 'weights']) {
        (node[key] ?? []).forEach((operand, j) => {
          if (typeof operand === 'string') {
            ref(`${pointer}/${key}/${j}`, operand, ['metric', 'calculation']);
            deps.push(operand);
          } else walk(operand, `${pointer}/${key}/${j}`);
        });
      }
    };
    walk(c, `/calculations/${i}`);
    calcDeps.set(c.id, { to: deps, pointer: `/calculations/${i}` });
  });
  report.findings.forEach((f, i) => {
    refList(`/findings/${i}/evidenceRefs`, f.evidenceRefs, ['metric', 'calculation', 'source', 'quote']);
    refList(`/findings/${i}/actionRefs`, f.actionRefs, ['action']);
  });
  report.actions.forEach((a, i) => {
    refList(`/actions/${i}/findingRefs`, a.findingRefs, ['finding']);
    refList(`/actions/${i}/entityRefs`, a.entityRefs, ['entity']);
  });
  report.summaryRefs.forEach((s, i) => ref(`/summaryRefs/${i}/ref`, s.ref, ['finding', 'metric']));
  refList('/recommendationRefs', report.recommendationRefs, ['action']);
  for (const collection of ['tables', 'charts']) {
    report[collection].forEach((t, i) => {
      refList(`/${collection}/${i}/findingRefs`, t.findingRefs, ['finding']);
      refList(`/${collection}/${i}/actionRefs`, t.actionRefs, ['action']);
    });
  }
  report.charts.forEach((c, i) =>
    c.items.forEach((item, j) => ref(`/charts/${i}/items/${j}/metricRef`, item.metricRef, ['metric', 'calculation'])),
  );
  diagramsOf(report).forEach((d, i) => {
    refList(`/diagrams/${i}/findingRefs`, d.findingRefs, ['finding']);
    refList(`/diagrams/${i}/actionRefs`, d.actionRefs, ['action']);
    (d.nodes ?? []).forEach((node, j) => ref(`/diagrams/${i}/nodes/${j}/entityRef`, node.entityRef, ['entity']));
  });
  (report.images ?? []).forEach((img, i) => ref(`/images/${i}/sourceRef`, img.sourceRef, ['source']));
  report.quotes.forEach((q, i) => ref(`/quotes/${i}/sourceRef`, q.sourceRef, ['source']));
  report.directives.forEach((d, i) => refList(`/directives/${i}/refs`, d.refs, null));
  for (const { pointer, text } of sentenceFields(report)) {
    for (const node of parseSentence(text)) {
      if (node.type !== 'text') ref(pointer, node.id, [TOKEN_TARGET[node.type]]);
    }
  }
  return { ids, duplicates, refs, partOf, calcDeps };
}

export function protectedFacts(report) {
  const sign = (value) => (value.startsWith('-') ? '-' : /^0(\.0+)?$/.test(value) ? '0' : '+');
  return {
    metrics: Object.fromEntries(
      report.metrics.map((m) => [
        m.id,
        { raw: m.raw, value: m.value, sign: sign(m.value), unit: m.unit, period: m.period, subject: m.subject, certainty: m.certainty },
      ]),
    ),
    entities: Object.fromEntries(report.entities.map((e) => [e.id, e.text])),
    findings: Object.fromEntries(report.findings.map((f) => [f.id, { certainty: f.certainty, conditions: [...f.conditions] }])),
  };
}

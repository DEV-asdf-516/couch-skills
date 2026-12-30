import assert from 'node:assert/strict';
import { test } from 'node:test';
import { attachParticle, finalSound } from '../scripts/lib/josa.mjs';
import { parseSentence, projectSentence } from '../scripts/lib/report.mjs';

test('finalSound reads the last spoken syllable of hangul, numbers, units and latin words', () => {
  const cases = {
    정산: 'other',
    배치: 'none',
    서울: 'rieul',
    '3건': 'other',
    '2개': 'none',
    1: 'rieul',
    2: 'none',
    3: 'other',
    6: 'other',
    7: 'rieul',
    8: 'rieul',
    9: 'none',
    0: 'other',
    10: 'other',
    100: 'other',
    1000: 'other',
    10000: 'other',
    '1,000': 'other',
    '1.5': 'none',
    '2.1': 'rieul',
    '25%': 'none',
    '3%p': 'none',
    '240ms': 'none',
    '12GB': 'none',
    '30min': 'other',
    API: 'none',
    URL: 'rieul',
    PostgreSQL: 'rieul',
    Slack: 'other',
    Redis: 'none',
    Spring: 'other',
    WAITING: 'other',
    PENDING: 'other',
    NG: 'none',
    Excel: 'rieul',
    'pay-api': 'none',
    S3: 'other',
    '(정산)': 'other',
    '“배치”': 'none',
    '…': null,
  };
  for (const [text, sound] of Object.entries(cases)) assert.equal(finalSound(text), sound, text);
});

test('attachParticle fixes notation and bare variable particles only at a word boundary', () => {
  const cases = [
    ['정산', '은(는) 늦다', '은 늦다'],
    ['배치', '은(는) 늦다', '는 늦다'],
    ['배치', '이(가)', '가'],
    ['정산', '를(을) 본다', '을 본다'],
    ['배치', '과(와) 비교', '와 비교'],
    ['정산', '(으)로 이동', '으로 이동'],
    ['서울', '(으)로 이동', '로 이동'],
    ['배치', '(으)로 이동', '로 이동'],
    ['정산', '는 늦다', '은 늦다'],
    ['배치', '이 늦다', '가 늦다'],
    ['180ms', '으로 감소', '로 감소'],
    ['3건', '로 감소', '으로 감소'],
    ['7', '으로부터', '로부터'],
    ['정산', '과도 같다', '과도 같다'],
    ['배치', '과도 같다', '와도 같다'],
    ['3건', '이상', '이상'],
    ['배치', '이번에', '이번에'],
    ['배치', '과제', '과제'],
    ['정산', '에서', '에서'],
    ['…', '은(는)', '은(는)'],
    ['…', '는 늦다', '는 늦다'],
    ['배치', '은(가)', '은(가)'],
  ];
  for (const [previous, text, expected] of cases) assert.equal(attachParticle(previous, text), expected, `${previous}|${text}`);
});

test('projectSentence picks particles after metric, entity and its reading hint', () => {
  const report = {
    metrics: [{ id: 'm1', value: '180', unit: 'ms' }, { id: 'm2', value: '3', unit: '건' }],
    entities: [
      { id: 'e1', text: '정산 배치', kind: 'name' },
      { id: 'e2', text: 'Bot', kind: 'name', reading: '봇' },
    ],
    sources: [],
    quotes: [],
  };
  const text = (sentence) =>
    projectSentence(parseSentence(sentence), report, () => '')
      .map((s) => s.text)
      .join('');
  assert.equal(text('{e:e1}은(는) {m:m1}으로 줄고 {m:m2}이(가) 남음'), '정산 배치는 180ms로 줄고 3건이 남음');
  assert.equal(text('{e:e2}가 응답'), 'Bot이 응답');
});

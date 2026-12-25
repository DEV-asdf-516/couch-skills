  // update 가 replyMap 을 키 단위로 병합하므로 답글 하나를 쓸 때 기존 답글을 보내지 않는다. 지운 답글은 null 로 남는다.
  function normalize(raw) {
    const legacy = Array.isArray(raw.replies) ? raw.replies.map((r, i) => ({ ...r, src: 'array', index: i, order: i })) : [];
    const mapped = Object.entries(raw.replyMap && typeof raw.replyMap === 'object' ? raw.replyMap : {})
      .map(([key, r], i) => ({ ...r, src: 'map', key, order: legacy.length + i }));
    const replies = [...legacy, ...mapped]
      .filter((r) => typeof r.body === 'string')
      .sort((a, b) => String(a.at || '').localeCompare(String(b.at || '')) || a.order - b.order);
    return { ...raw, raw, replies };
  }
  function withPatch(c, patch) {
    const raw = { ...c.raw, ...patch };
    if (patch.replyMap) raw.replyMap = { ...(c.raw.replyMap || {}) };
    for (const [key, r] of Object.entries(patch.replyMap || {})) raw.replyMap[key] = r === null ? null : { ...(c.raw.replyMap?.[key] || {}), ...r };
    return normalize(raw);
  }
  function replyPatch(c, r, change) {
    if (r.src === 'map') return { replyMap: { [r.key]: change } };
    const list = Array.isArray(c.raw.replies) ? c.raw.replies : [];
    return { replies: change === null ? list.filter((_, j) => j !== r.index) : list.map((x, j) => (j === r.index ? { ...x, ...change } : x)) };
  }
  const replyId = (r) => (r.src === 'map' ? `m:${r.key}` : `a:${r.index}`);
  const newReplyKey = () => 'u' + Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
  const turnOf = (c) => {
    if (c.done) return 'done';
    const last = c.replies.at(-1);
    return last && (last.by || 'Claude') === 'Claude' ? 'answered' : 'waiting';
  };

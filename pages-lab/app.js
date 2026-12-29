const el = id => document.getElementById(id);
const text = (tag, value, className) => {
  const node = document.createElement(tag);
  node.textContent = String(value ?? '—');
  if (className) node.className = className;
  return node;
};
const data = { payload: null, snapshot: 'before', selected: null };
const fixed = value => Number(value).toFixed(3);
function active() {
  const topic = data.payload.topics.find(t => t.key === el('topic').value);
  const snapshot = topic.series.find(s => s.name === data.snapshot);
  return { topic, snapshot, ranking: snapshot.rankings[el('rank').value] };
}
function receiptField(list, k, v) {
  list.append(text('dt', k), text('dd', v || '—'));
}
function drawDetail(snapshot, id) {
  const work = snapshot.works[id];
  const detail = el('detail');
  detail.replaceChildren();
  if (!work) { detail.append(text('p', 'No work selected.', 'empty')); return; }
  detail.append(text('p', work.id, 'code'));
  for (const member of work.members) {
    const card = text('div', '', 'receipt');
    card.append(text('strong', member.key), text('p', member.record.title));
    const fields = document.createElement('dl');
    const r = member.receipt;
    receiptField(fields, 'Provider', r.provider);
    receiptField(fields, 'Observed', r.observed_at);
    receiptField(fields, 'Effective', r.effective_at);
    receiptField(fields, 'Date basis', r.date_basis);
    receiptField(fields, 'Source hash', r.raw_sha256);
    receiptField(fields, 'Source', r.source);
    receiptField(fields, 'Reference count', String(member.record.references?.length ?? 0));
    card.append(fields);
    detail.append(card);
  }
}
function draw() {
  const { topic, snapshot, ranking } = active();
  for (const id of ['before','current']) el(id).setAttribute('aria-pressed', String(id === data.snapshot));
  el('query').textContent = topic.query + (snapshot.date ? ' · as of ' + snapshot.date : ' · latest pinned corpus');
  el('oldCount').textContent = topic.series[0].rankings[el('rank').value].total;
  el('newCount').textContent = topic.series[1].rankings[el('rank').value].total;
  const correction = snapshot.trail.some(e => e.from === topic.correction && e.to === topic.original && e.kind === 'corrects');
  el('change').textContent = correction ? 'Correction present' : 'Correction not yet in snapshot';
  el('status').textContent = ranking.total + ' works · native ' + ranking.rank;
  const results = el('results');
  results.replaceChildren();
  if (!ranking.hits.some(h => h.id === data.selected)) data.selected = ranking.hits[0]?.id ?? null;
  for (const hit of ranking.hits) {
    const b = text('button', '');
    b.type = 'button'; b.dataset.work = hit.id;
    b.setAttribute('aria-pressed', String(hit.id === data.selected));
    b.append(text('span', hit.title, 'title'),
      text('span', [hit.year, hit.venue, hit.kind].filter(Boolean).join(' · '), 'meta'),
      text('span', 'Score ' + fixed(hit.score) + ' · lexical ' + fixed(hit.lexical_score) +
        ' · citation ' + fixed(hit.citation_bonus) + ' · recency ' + fixed(hit.recency_bonus), 'score'),
      text('span', hit.sources.join(' · ') + ' · ' + hit.versions + ' source versions', 'meta'));
    b.addEventListener('click', () => {
      data.selected = hit.id;
      for (const candidate of results.querySelectorAll('button')) candidate.setAttribute('aria-pressed', String(candidate.dataset.work === hit.id));
      drawDetail(snapshot, data.selected);
    });
    results.append(b);
  }
  drawDetail(snapshot, data.selected);
  const edges = el('edges');
  edges.replaceChildren();
  el('edgeCount').textContent = snapshot.trail.length + ' native edges';
  const ordered = [...snapshot.trail].sort((a,b) => Number(b.kind === 'corrects') - Number(a.kind === 'corrects'));
  for (const e of ordered) {
    const row = text('div', '', 'edge' + (e.kind === 'corrects' ? ' corrects' : ''));
    row.dataset.kind = e.kind;
    row.append(text('span', e.from), text('span', e.kind, 'kind'), text('span', e.to),
      text('span', e.resolved ? 'resolved' : 'unresolved', 'flag'));
    row.title = 'Source records: ' + e.source_records.join(', ');
    edges.append(row);
  }
  if (!ordered.length) edges.append(text('p', 'No edges in this snapshot.', 'empty'));
}
function download(name, content, mime) {
  const url = URL.createObjectURL(new Blob([content], {type:mime}));
  const a = document.createElement('a');
  a.href = url; a.download = name;
  document.body.append(a); a.click(); a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
async function start() {
  try {
    const response = await fetch('./dataset.json');
    if (!response.ok) throw new Error('Native dataset unavailable');
    const payload = await response.json();
    if (payload.schema !== 1 || payload.topics.length !== 2) throw new Error('Unexpected dataset');
    data.payload = payload;
    document.body.dataset.revision = payload.revision;
    el('inserted').textContent = payload.inserted.toLocaleString('en-US');
    el('source').textContent = 'Source ' + payload.revision.slice(0,12) + ' · fixture ' + payload.fixtureSha256.slice(0,12);
    el('topic').replaceChildren();
    for (const topic of payload.topics) {
      const o = text('option', topic.title); o.value = topic.key; el('topic').append(o);
    }
    for (const id of ['topic','rank','before','current','json','bib']) el(id).disabled = false;
    el('topic').addEventListener('change', () => { data.selected = null; draw(); });
    el('rank').addEventListener('change', draw);
    for (const id of ['before','current']) el(id).addEventListener('click', () => { data.snapshot = id; draw(); });
    el('json').addEventListener('click', () => {
      const {topic,snapshot,ranking} = active();
      const value = {schema:1,revision:payload.revision,fixtureSha256:payload.fixtureSha256,
        query:topic.query,date:snapshot.date,ranking,works:snapshot.works,trail:snapshot.trail};
      download(topic.key + '-' + data.snapshot + '-' + el('rank').value + '.json', JSON.stringify(value,null,2) + '\n','application/json');
    });
    el('bib').addEventListener('click', () => {
      const {topic,snapshot} = active();
      download(topic.key + '-' + data.snapshot + '.bib',snapshot.bibtex,'application/x-bibtex');
    });
    draw();
  } catch (error) {
    el('status').classList.add('err'); el('status').textContent = error.message;
  }
}
start();
